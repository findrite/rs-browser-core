//! Pipeline tests against a server on this machine. Nothing here touches
//! the public network.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser_oxide_fetch::{FetchPolicy, Fetcher};
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};
use browser_oxide_universal::{
    available_levels, inline_scripts, DeviceTier, InlineOptions, Level, Pipeline, PipelineError,
    Request, ScriptOutcome, StepOutcome, INLINED_FROM,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Routes = HashMap<&'static str, (u16, &'static str, String)>;

struct Server {
    base: String,
    hits: Arc<Mutex<Vec<String>>>,
    agents: Arc<Mutex<Vec<String>>>,
    count: Arc<AtomicUsize>,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn agents(&self) -> Vec<String> {
        self.agents.lock().map(|a| a.clone()).unwrap_or_default()
    }

    fn hits(&self) -> Vec<String> {
        self.hits.lock().map(|h| h.clone()).unwrap_or_default()
    }
}

async fn serve(routes: Routes) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let hits = Arc::new(Mutex::new(Vec::new()));
    let count = Arc::new(AtomicUsize::new(0));
    let agents = Arc::new(Mutex::new(Vec::new()));
    let (log, counter, agent_log) = (hits.clone(), count.clone(), agents.clone());
    let routes = Arc::new(routes);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let (routes, log, counter) = (routes.clone(), log.clone(), counter.clone());
            let agent_log = agent_log.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 8192];
                let mut read = 0;
                while read < buffer.len() {
                    match socket.read(&mut buffer[read..]).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => read += n,
                    }
                    if buffer[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buffer[..read]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                counter.fetch_add(1, Ordering::SeqCst);
                let agent = head
                    .lines()
                    .find_map(|l| {
                        let (name, value) = l.split_once(':')?;
                        name.eq_ignore_ascii_case("user-agent")
                            .then(|| value.trim().to_string())
                    })
                    .unwrap_or_default();
                if let Ok(mut agents) = agent_log.lock() {
                    agents.push(agent);
                }
                if let Ok(mut log) = log.lock() {
                    log.push(path.clone());
                }
                let (status, kind, body) = routes.get(path.as_str()).cloned().unwrap_or((
                    404,
                    "text/plain",
                    "not found".into(),
                ));
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n\
                     connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    Server {
        base,
        hits,
        agents,
        count,
    }
}

fn fetcher() -> Fetcher {
    Fetcher::new(FetchPolicy {
        allow_private_addresses: true,
        min_delay: Duration::ZERO,
        ..FetchPolicy::default()
    })
    .expect("fetcher")
}

fn pipeline(tier: DeviceTier) -> Pipeline {
    Pipeline::new(fetcher(), tier.policy())
}

/// Tests that start a browser take turns: the slot counter is shared.
#[cfg(feature = "chromium")]
static BROWSER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "application/javascript";

fn article() -> String {
    format!(
        "<html><head><title>A</title></head><body><main><h1>Title</h1><p>{}</p></main>\
         <script>window.x = 1</script></body></html>",
        "Words that were written on the server. ".repeat(10)
    )
}

const SHELL: &str = "<html><head><title>App</title></head><body><div id=root></div>\
     <noscript>Please enable JavaScript.</noscript><script src='/app.js'></script></body></html>";

const APP_JS: &str = "var p = document.createElement('p'); p.id = 'made';\
     p.textContent = 'Rendered by script: ' + (6 * 7) + ' and the closing tag </script> stays text. \
     This sentence is long enough that the page clearly has more visible text than before.';\
     document.getElementById('root').appendChild(p);";

#[tokio::test]
async fn a_written_page_is_read_at_level_one() {
    let server = serve(HashMap::from([("/", (200, HTML, article()))])).await;
    let outcome = pipeline(DeviceTier::Gb16)
        .read(&Request::new(server.url("/")))
        .await
        .expect("read");
    assert_eq!(outcome.level, Level::Static);
    assert_eq!(outcome.assessment.recommended, Level::Static);
    assert_eq!(outcome.steps.len(), 1);
    assert_eq!(outcome.steps[0].outcome, StepOutcome::Used);
    assert!(outcome.engine.is_none());
    assert!(outcome.html.contains("written on the server"));
    // robots.txt and the page: nothing else was asked for.
    assert_eq!(server.hits(), ["/robots.txt", "/"]);
    // Both requests name this client truthfully.
    let agent = FetchPolicy::default().user_agent;
    assert_eq!(server.agents(), [agent.clone(), agent]);
}

#[tokio::test]
async fn errors_are_reported_not_parsed() {
    let server = serve(HashMap::from([
        ("/json", (200, "application/json", "{}".to_string())),
        ("/gone", (410, HTML, "<p>gone</p>".to_string())),
        (
            "/robots.txt",
            (
                200,
                "text/plain",
                "User-agent: *\nDisallow: /private".to_string(),
            ),
        ),
        ("/private", (200, HTML, "<p>secret</p>".to_string())),
    ]))
    .await;
    let pipeline = pipeline(DeviceTier::Gb8);
    let not_html = pipeline.read(&Request::new(server.url("/json"))).await;
    assert!(matches!(not_html, Err(PipelineError::NotHtml(_))));
    let gone = pipeline.read(&Request::new(server.url("/gone"))).await;
    assert_eq!(gone.err(), Some(PipelineError::HttpStatus(410)));
    let private = pipeline.read(&Request::new(server.url("/private"))).await;
    assert!(matches!(private, Err(PipelineError::Fetch(e)) if e.kind() == "robots_disallowed"));
    assert!(!server.hits().contains(&"/private".to_string()));
    let scheme = pipeline.read(&Request::new("file:///etc/passwd")).await;
    assert!(matches!(scheme, Err(PipelineError::Fetch(e)) if e.kind() == "scheme_not_allowed"));
}

#[tokio::test]
async fn a_caller_fetch_is_read_once_and_other_documents_keep_their_bytes() {
    let pdf = "%PDF-1.7 fixture bytes".to_string();
    let server = serve(HashMap::from([
        ("/", (200, HTML, article())),
        ("/paper.pdf", (200, "application/pdf", pdf.clone())),
    ]))
    .await;
    let pipeline = pipeline(DeviceTier::Gb8);

    // The caller fetches, sees a PDF and keeps its bytes for another engine.
    let fetched = pipeline
        .fetcher
        .fetch(&server.url("/paper.pdf"))
        .await
        .expect("fetch");
    assert!(!fetched.is_html());
    assert_eq!(fetched.body, pdf.as_bytes());
    let refused = pipeline
        .read_fetched(&Request::new(server.url("/paper.pdf")), fetched.clone())
        .await;
    assert!(matches!(refused, Err(PipelineError::NotHtml(Some(kind))) if kind == "application/pdf"));

    // An HTML response is read without fetching it a second time.
    let fetched = pipeline
        .fetcher
        .fetch(&server.url("/"))
        .await
        .expect("fetch");
    let before = server.hits().len();
    let outcome = pipeline
        .read_fetched(&Request::new(server.url("/")), fetched)
        .await
        .expect("read");
    assert_eq!(server.hits().len(), before, "no second request");
    assert_eq!(outcome.level, Level::Static);
    assert!(outcome.html.contains("written on the server"));

    // `read` gives the same document as fetch + `read_fetched`.
    let direct = pipeline
        .read(&Request::new(server.url("/")))
        .await
        .expect("read");
    assert_eq!(direct.snapshot.nodes.len(), outcome.snapshot.nodes.len());
    assert_eq!(
        direct.snapshot.nodes[0].fingerprint,
        outcome.snapshot.nodes[0].fingerprint
    );
}

#[tokio::test]
async fn the_default_fetch_policy_refuses_this_machine() {
    let server = serve(HashMap::from([("/", (200, HTML, article()))])).await;
    let guarded = Pipeline::new(
        Fetcher::new(FetchPolicy::default()).expect("fetcher"),
        DeviceTier::Gb8.policy(),
    );
    let refused = guarded.read(&Request::new(server.url("/"))).await;
    assert!(matches!(refused, Err(PipelineError::Fetch(e)) if e.kind() == "private_address"));
    assert_eq!(server.count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn scripts_are_inlined_through_the_fetcher() {
    let page = "<html><head><base href='/assets/'></head><body>\
         <script src='a.js' defer integrity='sha-x'></script>\
         <script src='/blocked/b.js'></script><script src='/missing.js'></script>\
         <script src='data:text/javascript,1'></script><script>inline()</script>\
         <script type='application/ld+json'>{\"a\":1}</script>\
         <script src='/second.js'></script></body></html>";
    let server = serve(HashMap::from([
        ("/", (200, HTML, page.to_string())),
        (
            "/robots.txt",
            (
                200,
                "text/plain",
                "User-agent: *\nDisallow: /blocked".to_string(),
            ),
        ),
        (
            "/assets/a.js",
            (
                200,
                JS,
                "var s = '</script><img src=x onerror=1>'; a<!--b;".to_string(),
            ),
        ),
        ("/blocked/b.js", (200, JS, "blocked()".to_string())),
        ("/second.js", (200, JS, "second()".to_string())),
    ]))
    .await;
    let fetcher = fetcher();
    let url = server.url("/");
    let snapshot = snapshot_from_html(page, Some(&url), &SnapshotOptions::default());
    let options = InlineOptions {
        max_scripts: 3,
        ..InlineOptions::default()
    };
    let inlined = inline_scripts(&fetcher, &snapshot, &options).await;

    let outcomes: Vec<&ScriptOutcome> = inlined.scripts.iter().map(|s| &s.outcome).collect();
    assert_eq!(outcomes[0], &ScriptOutcome::Inlined);
    assert!(
        matches!(outcomes[1], ScriptOutcome::Failed { kind, .. } if kind == "robots_disallowed")
    );
    assert_eq!(outcomes[2], &ScriptOutcome::HttpStatus { status: 404 });
    assert_eq!(outcomes[3], &ScriptOutcome::SkippedAddress);
    // The limit of three fetches was used up by the first three.
    assert_eq!(outcomes[4], &ScriptOutcome::SkippedLimit);
    assert_eq!(inlined.inline_scripts, 1);
    assert!(!server.hits().contains(&"/blocked/b.js".to_string()));
    assert!(!server.hits().contains(&"/second.js".to_string()));

    // Parsed again, the document has the same seven script elements and no
    // element that the script text could have smuggled in.
    let again = snapshot_from_html(&inlined.html, Some(&url), &SnapshotOptions::default());
    let scripts = again.query_all("script").expect("query");
    assert_eq!(scripts.len(), 7);
    assert!(again.query_all("img").expect("query").is_empty());
    let first = scripts[0];
    assert_eq!(again.attr(first, "src"), None);
    assert_eq!(again.attr(first, "integrity"), None);
    assert_eq!(
        again.attr(first, INLINED_FROM),
        Some(server.url("/assets/a.js").as_str())
    );
    assert!(again.text_content(first).contains("onerror"));
    // Scripts that were not inlined keep their address.
    assert_eq!(again.attr(scripts[1], "src"), Some("/blocked/b.js"));
    assert_eq!(again.text_content(scripts[5]), "{\"a\":1}");
}

#[cfg(not(any(feature = "engine", feature = "chromium")))]
#[tokio::test]
async fn without_the_engine_the_need_is_reported_not_hidden() {
    let server = serve(HashMap::from([
        ("/", (200, HTML, SHELL.to_string())),
        ("/app.js", (200, JS, APP_JS.to_string())),
    ]))
    .await;
    assert_eq!(available_levels(), [Level::Static]);
    let outcome = pipeline(DeviceTier::Gb16)
        .read(&Request::new(server.url("/")))
        .await
        .expect("read");
    assert_eq!(outcome.level, Level::Static);
    assert!(outcome.assessment.needs_scripts);
    assert_eq!(outcome.assessment.recommended, Level::Engine);
    assert_eq!(outcome.steps.len(), 3);
    assert_eq!(outcome.steps[1].level, Level::Engine);
    assert_eq!(outcome.steps[1].outcome, StepOutcome::Unavailable);
    assert_eq!(outcome.steps[2].level, Level::Chromium);
    assert_eq!(outcome.steps[2].outcome, StepOutcome::Unavailable);
    // No script was fetched for a backend that is not there.
    assert!(!server.hits().contains(&"/app.js".to_string()));

    let asked = pipeline(DeviceTier::Gb4)
        .read(&Request::new(server.url("/")).at_level(Level::Vision))
        .await
        .expect("read");
    let last = asked.steps.last().expect("steps");
    assert_eq!(
        (last.level, last.outcome),
        (Level::Vision, StepOutcome::NotAllowed)
    );
}

#[cfg(feature = "engine")]
mod engine {
    use super::*;

    // One test: the engine is single-threaded and the network switch is
    // process-wide, so the cases run in sequence.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_engine_runs_scripts_without_a_network_of_its_own() {
        assert!(available_levels().starts_with(&[Level::Static, Level::Engine]));
        let calls = "<html><body><div id=app></div><script>\
             document.getElementById('app').textContent = 'Shown by an inline script, with enough \
             words in the sentence to be more visible text than the page had when it was served.';\
             fetch('/api/data').catch(function () {});\
             var x = new XMLHttpRequest(); x.open('GET', '/api/xhr'); try { x.send(); } catch (e) {}\
             try { new WebSocket('ws://' + location.host + '/ws'); } catch (e) {}\
             var i = new Image(); i.src = '/pixel.gif';\
             </script></body></html>";
        let blanks = format!(
            "<html><body><main id=m><p>{}</p></main><script>\
             document.getElementById('m').innerHTML = '';</script></body></html>",
            "Served text. ".repeat(40)
        );
        let server = serve(HashMap::from([
            ("/", (200, HTML, SHELL.to_string())),
            ("/app.js", (200, JS, APP_JS.to_string())),
            ("/calls", (200, HTML, calls.to_string())),
            ("/blanks", (200, HTML, blanks)),
            ("/article", (200, HTML, article())),
        ]))
        .await;
        let pipeline = pipeline(DeviceTier::Gb16);

        // 1. An app shell: escalated on its own, and the script's output is there.
        let outcome = pipeline
            .read(&Request::new(server.url("/")))
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Engine, "{:?}", outcome.steps);
        assert_eq!(outcome.steps[0].outcome, StepOutcome::Superseded);
        assert_eq!(outcome.steps[1].outcome, StepOutcome::Used);
        let snapshot = &outcome.snapshot;
        assert_eq!(
            snapshot.source.backend,
            browser_oxide_snapshot::Backend::Engine
        );
        let made = snapshot
            .query_first("#made")
            .expect("query")
            .expect("#made");
        let text = snapshot.text_content(made);
        assert!(text.starts_with("Rendered by script: 42"), "{text}");
        assert!(text.contains("</script> stays text"));
        // The script element is described as the page had it.
        let script = snapshot
            .query_first("script")
            .expect("query")
            .expect("script");
        assert_eq!(
            snapshot.attr(script, "src"),
            Some(server.url("/app.js").as_str())
        );
        assert_eq!(snapshot.attr(script, INLINED_FROM), None);
        assert_eq!(snapshot.text_content(script), "");
        let report = outcome.engine.expect("engine report");
        assert_eq!(report.scripts.len(), 1);
        assert_eq!(report.scripts[0].outcome, ScriptOutcome::Inlined);
        assert!(report.heap_used_bytes > 0);
        assert_eq!(server.hits(), ["/robots.txt", "/", "/app.js"]);

        // 2. Script-made requests never leave the engine.
        let before = server.count.load(Ordering::SeqCst);
        let outcome = pipeline
            .read(&Request::new(server.url("/calls")).at_level(Level::Engine))
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Engine, "{:?}", outcome.steps);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            server.count.load(Ordering::SeqCst) - before,
            1,
            "only the page itself may be requested: {:?}",
            server.hits()
        );

        // 3. A script that removes the text does not replace the served page.
        let outcome = pipeline
            .read(&Request::new(server.url("/blanks")).at_level(Level::Engine))
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Static);
        assert_eq!(outcome.steps[1].outcome, StepOutcome::NoGain);
        assert!(outcome.html.contains("Served text."));

        // 4. A page that needs nothing is not sent to the engine.
        let outcome = pipeline
            .read(&Request::new(server.url("/article")))
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Static);
        assert_eq!(outcome.steps.len(), 1);

        // 5. The 4 GB tier refuses a document over its script limit.
        let mut small = DeviceTier::Gb4.policy();
        small.max_script_html_bytes = 100;
        let outcome = Pipeline::new(fetcher(), small)
            .read(&Request::new(server.url("/")))
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Static);
        assert_eq!(outcome.steps[1].outcome, StepOutcome::NotAllowed);
    }
}

#[cfg(feature = "chromium")]
mod chromium {
    use browser_oxide_universal::{find_browser, render, ChromiumError, ChromiumOptions};

    use super::*;

    const DATA_PAGE: &str = "<html><head><title>Data</title><style>h1{margin:0;height:50px}\
         #box{width:300px;height:120px}</style></head><body><h1 id=t>Heading</h1><div id=box></div>\
         <div id=root></div><img src='/blocked/pixel.png'><script>\
         fetch('/api/data').then(function (r) { return r.text(); }).then(function (t) {\
           document.getElementById('root').textContent = 'Loaded over the network: ' + t; });\
         fetch('/blocked/data').catch(function () {});\
         </script></body></html>";

    // One test: each case starts a browser, and they share the slot counter.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_browser_renders_measures_and_obeys_the_policy() {
        let _turn = BROWSER.lock().await;
        assert!(
            find_browser().is_some(),
            "these tests need Chrome, Edge or Chromium (or FINDRITE_CHROME_PATH)"
        );
        let server = serve(HashMap::from([
            ("/", (200, HTML, DATA_PAGE.to_string())),
            ("/api/data", (200, "text/plain", "forty-two".to_string())),
            ("/blocked/data", (200, "text/plain", "no".to_string())),
            ("/blocked/pixel.png", (200, "image/png", "x".to_string())),
            ("/blocked/page", (200, HTML, "<p>no</p>".to_string())),
            (
                "/robots.txt",
                (
                    200,
                    "text/plain",
                    "User-agent: *\nDisallow: /blocked".to_string(),
                ),
            ),
            ("/shell", (200, HTML, SHELL.to_string())),
            ("/app.js", (200, JS, APP_JS.to_string())),
        ]))
        .await;
        let fetcher = fetcher();

        // 1. A page that loads its content with fetch().
        let options = ChromiumOptions {
            screenshot: true,
            ..ChromiumOptions::default()
        };
        let run = render(&fetcher, &server.url("/"), &options, 1)
            .await
            .expect("render");
        assert!(
            run.html.contains("Loaded over the network: forty-two"),
            "{}",
            run.html
        );
        assert_eq!(run.final_url, server.url("/"));
        // It says what it is.
        assert!(
            run.user_agent.contains("HeadlessChrome"),
            "{}",
            run.user_agent
        );
        assert!(run.user_agent.ends_with(&fetcher.policy().user_agent));
        let page_agent = server
            .hits()
            .iter()
            .zip(server.agents())
            .find(|(path, _)| path.as_str() == "/api/data")
            .map(|(_, agent)| agent)
            .expect("the data request");
        assert_eq!(page_agent, run.user_agent);
        // robots.txt held for the page's own requests.
        let hits = server.hits();
        assert!(hits.contains(&"/api/data".to_string()));
        assert!(!hits.iter().any(|h| h.starts_with("/blocked")), "{hits:?}");
        assert_eq!(run.requests.blocked, 2, "{:?}", run.requests);
        assert!(run
            .requests
            .blocked_listed
            .iter()
            .all(|b| b.reason == "robots_disallowed"));
        // Boxes come from a real layout.
        let mut snapshot =
            snapshot_from_html(&run.html, Some(&run.final_url), &SnapshotOptions::default());
        let matched = browser_oxide_universal::apply_boxes(&mut snapshot, &run.boxes);
        assert_eq!(
            matched,
            run.boxes.len(),
            "every measured element has a node"
        );
        let heading = snapshot.query_first("#t").expect("query").expect("#t");
        let bbox = snapshot.node(heading).and_then(|n| n.bbox).expect("bbox");
        assert_eq!(bbox.height, 50.0);
        assert_eq!(bbox.from, browser_oxide_snapshot::Backend::Chromium);
        let sized = snapshot.query_first("#box").expect("query").expect("#box");
        let bbox = snapshot.node(sized).and_then(|n| n.bbox).expect("bbox");
        assert_eq!((bbox.width, bbox.height), (300.0, 120.0));
        assert!(bbox.y >= 50.0);
        // A PNG picture of the page.
        let png = run.screenshot.expect("screenshot");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // The throw-away profile is gone.
        let leftovers = std::fs::read_dir(std::env::temp_dir())
            .map(|d| {
                d.filter_map(Result::ok)
                    .filter(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .starts_with(&format!("bo-chromium-{}-", std::process::id()))
                    })
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(leftovers, 0);

        // 2. A page robots.txt disallows: refused before any browser starts.
        let before = server.count.load(Ordering::SeqCst);
        let refused = render(
            &fetcher,
            &server.url("/blocked/page"),
            &ChromiumOptions::default(),
            1,
        )
        .await;
        assert!(
            matches!(refused, Err(ChromiumError::Refused(e)) if e.kind() == "robots_disallowed")
        );
        assert_eq!(server.count.load(Ordering::SeqCst), before);

        // 3. The default policy does not let the browser reach this machine.
        let guarded = Fetcher::new(FetchPolicy::default()).expect("fetcher");
        let refused = render(&guarded, &server.url("/"), &ChromiumOptions::default(), 1).await;
        assert!(matches!(refused, Err(ChromiumError::Refused(e)) if e.kind() == "private_address"));
        assert_eq!(server.count.load(Ordering::SeqCst), before);

        // 4. The pipeline reaches for the browser when asked for boxes…
        let mut request = Request::new(server.url("/"));
        request.geometry = true;
        let outcome = pipeline(DeviceTier::Gb8)
            .read(&request)
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Chromium, "{:?}", outcome.steps);
        let report = outcome.chromium.expect("report");
        assert_eq!(report.boxes_matched, report.boxes);
        assert!(outcome.snapshot.nodes.iter().any(|n| n.bbox.is_some()));
        assert!(available_levels().contains(&Level::Chromium));

        // …and not on a 4 GB device unless it is named.
        let outcome = pipeline(DeviceTier::Gb4)
            .read(&request)
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Static);
        let last = outcome.steps.last().expect("steps");
        assert_eq!(
            (last.level, last.outcome),
            (Level::Chromium, StepOutcome::NotAllowed)
        );
        let named = Request::new(server.url("/")).at_level(Level::Chromium);
        let outcome = pipeline(DeviceTier::Gb4).read(&named).await.expect("read");
        assert_eq!(outcome.level, Level::Chromium, "{:?}", outcome.steps);

        // 5. Without the engine, an app shell falls through to the browser.
        #[cfg(not(feature = "engine"))]
        {
            let outcome = pipeline(DeviceTier::Gb8)
                .read(&Request::new(server.url("/shell")))
                .await
                .expect("read");
            assert_eq!(outcome.level, Level::Chromium, "{:?}", outcome.steps);
            let made = outcome
                .snapshot
                .query_first("#made")
                .expect("query")
                .expect("#made");
            assert!(outcome
                .snapshot
                .text_content(made)
                .starts_with("Rendered by script: 42"));
        }
    }
}

#[cfg(feature = "vision")]
mod vision {
    use super::*;

    const SCAN: &str = "<html><head><title>Scan</title></head><body style='margin:0'>\
         <canvas id=c width=600 height=200></canvas><script>\
         var x = document.getElementById('c').getContext('2d');\
         x.fillStyle = '#fff'; x.fillRect(0, 0, 600, 200); x.fillStyle = '#000';\
         x.font = '32px Arial'; x.fillText('Invoice number 42', 20, 60);\
         x.fillText('Total due today', 20, 130);</script></body></html>";

    /// A stand-in for the host's OCR service: it checks that it was sent a
    /// PNG and answers with fixed lines in the service's own format.
    async fn stub_ocr() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        let pictures = Arc::new(AtomicUsize::new(0));
        let seen = pictures.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut buffer = vec![0u8; 65536];
                    let mut expected: Option<usize> = None;
                    loop {
                        match socket.read(&mut buffer).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => data.extend_from_slice(&buffer[..n]),
                        }
                        if let Some(head_end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&data[..head_end]).to_lowercase();
                            let length = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            expected = Some(head_end + 4 + length);
                        }
                        if expected.is_some_and(|e| data.len() >= e) {
                            break;
                        }
                    }
                    let head_end = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
                    let head = String::from_utf8_lossy(&data[..head_end]).to_string();
                    let body = &data[(head_end + 4).min(data.len())..];
                    let ok = head.starts_with("POST /ocr-detect?level=line&language=en")
                        && body.starts_with(b"\x89PNG");
                    if ok {
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    let answer = if ok {
                        "{\"image_width\":1280,\"image_height\":800,\"detection_model\":\"stub-det\",\
                          \"recognition_model\":\"stub-rec\",\"boxes\":[\
                          {\"left\":20,\"top\":30,\"width\":300,\"height\":40,\"score\":0.98,\
                           \"ocr_text\":\"Invoice number 42\",\"reading_order\":1},\
                          {\"left\":20,\"top\":100,\"width\":260,\"height\":40,\"score\":0.97,\
                           \"ocr_text\":\"Total due today\",\"reading_order\":2}]}"
                    } else {
                        "{\"error\":\"bad request\"}"
                    };
                    let status = if ok { "200 OK" } else { "400 Bad Request" };
                    let response = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (base, pictures)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_of_pictures_is_read_from_its_picture() {
        let _turn = BROWSER.lock().await;
        let server = serve(HashMap::from([
            ("/scan", (200, HTML, SCAN.to_string())),
            ("/article", (200, HTML, article())),
        ]))
        .await;
        let (ocr, pictures) = stub_ocr().await;

        // A canvas-only page on a 32 GB device: browser, then the picture.
        let mut request = Request::new(server.url("/scan"));
        request.ocr_endpoint = Some(ocr.clone());
        let outcome = pipeline(DeviceTier::Gb32)
            .read(&request)
            .await
            .expect("read");
        assert!(outcome.assessment.needs_vision);
        assert_eq!(outcome.level, Level::Vision, "{:?}", outcome.steps);
        assert_eq!(pictures.load(Ordering::SeqCst), 1);
        let snapshot = &outcome.snapshot;
        assert_eq!(
            snapshot.source.backend,
            browser_oxide_snapshot::Backend::Vision
        );
        let text = browser_oxide_extract::visible_text(snapshot, 0);
        assert!(
            text.contains("Invoice number 42") && text.contains("Total due today"),
            "{text}"
        );
        let line = snapshot.query_first("p").expect("query").expect("p");
        let bbox = snapshot.node(line).and_then(|n| n.bbox).expect("bbox");
        assert_eq!(bbox.from, browser_oxide_snapshot::Backend::Vision);
        assert_eq!((bbox.x, bbox.y), (20.0, 30.0));
        let read = outcome.vision.expect("vision read");
        assert_eq!(read.recognition_model.as_deref(), Some("stub-rec"));
        let levels: Vec<(Level, StepOutcome)> =
            outcome.steps.iter().map(|s| (s.level, s.outcome)).collect();
        assert_eq!(
            levels,
            [
                (Level::Static, StepOutcome::Superseded),
                (Level::Chromium, StepOutcome::Superseded),
                (Level::Vision, StepOutcome::Used),
            ]
        );

        // The same page on a 16 GB device is not sent to OCR on its own…
        let outcome = pipeline(DeviceTier::Gb16)
            .read(&request)
            .await
            .expect("read");
        assert_ne!(outcome.level, Level::Vision);
        let last = outcome.steps.last().expect("steps");
        assert_eq!(
            (last.level, last.outcome),
            (Level::Vision, StepOutcome::NotAllowed)
        );
        assert_eq!(pictures.load(Ordering::SeqCst), 1);

        // …and without a service address the level is unavailable, not faked.
        let outcome = pipeline(DeviceTier::Gb32)
            .read(&Request::new(server.url("/scan")))
            .await
            .expect("read");
        let last = outcome.steps.last().expect("steps");
        assert_eq!(
            (last.level, last.outcome),
            (Level::Vision, StepOutcome::Unavailable)
        );

        // A written page is never sent to OCR, even with a service at hand.
        let mut request = Request::new(server.url("/article"));
        request.ocr_endpoint = Some(ocr);
        let outcome = pipeline(DeviceTier::Gb32)
            .read(&request)
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Static);
        assert_eq!(pictures.load(Ordering::SeqCst), 1);
    }

    /// Against the real OCR service of the office demo, when it is running
    /// on this machine: `cargo test … -- --ignored`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the OCR service on 127.0.0.1:3101"]
    async fn the_real_ocr_service_reads_a_canvas_page() {
        let _turn = BROWSER.lock().await;
        let server = serve(HashMap::from([("/scan", (200, HTML, SCAN.to_string()))])).await;
        let mut request = Request::new(server.url("/scan")).at_level(Level::Vision);
        request.ocr_endpoint = Some("http://127.0.0.1:3101".into());
        let outcome = pipeline(DeviceTier::Gb32)
            .read(&request)
            .await
            .expect("read");
        assert_eq!(outcome.level, Level::Vision, "{:?}", outcome.steps);
        let text = browser_oxide_extract::visible_text(&outcome.snapshot, 0).to_lowercase();
        println!("OCR read: {text:?}");
        // A real model misreads now and then (it has dropped the capital I
        // of "Invoice"), so only words it reads reliably are asserted.
        assert!(
            text.contains("number 42") && text.contains("total due"),
            "{text}"
        );
    }
}
