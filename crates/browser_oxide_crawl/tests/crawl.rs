//! The crawl against a local server. Nothing here leaves the machine.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser_oxide_crawl::{crawl, CrawlOptions, Outcome, Scope, Stopped};
use browser_oxide_fetch::{FetchPolicy, Fetcher};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Log = Arc<Mutex<Vec<String>>>;

fn reply(status: &str, content_type: &str, extra: &[(&str, &str)], body: &str) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in extra {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(body);
    out.into_bytes()
}

fn html(body: &str) -> Vec<u8> {
    let page =
        format!("<!doctype html><html><head><title>T</title></head><body>{body}</body></html>");
    reply("200 OK", "text/html; charset=utf-8", &[], &page)
}

fn not_found() -> Vec<u8> {
    reply("404 Not Found", "text/html", &[], "<p>missing</p>")
}

/// Start a server; returns its base URL and the paths it was asked for.
async fn serve(route: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let log: Log = Arc::default();
    let route = Arc::new(route);
    let server_log = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let route = route.clone();
            let log = server_log.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 2048];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                log.lock().unwrap().push(path.clone());
                let _ = socket.write_all(&route(&path)).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (base, log)
}

fn fetcher() -> Fetcher {
    Fetcher::new(FetchPolicy {
        allow_private_addresses: true,
        min_delay: Duration::from_millis(1),
        timeout: Duration::from_secs(5),
        ..FetchPolicy::default()
    })
    .unwrap()
}

fn pages_asked(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|p| *p != "/robots.txt")
        .cloned()
        .collect()
}

/// A site where page N links to N+1 and N+2, without end.
fn endless(path: &str) -> Vec<u8> {
    if path == "/robots.txt" {
        return not_found();
    }
    let n: u32 = path.trim_start_matches("/p/").parse().unwrap_or(0);
    html(&format!(
        r#"<h1>Page {n}</h1><a href="/p/{}">a</a> <a href="/p/{}">b</a>"#,
        n + 1,
        n + 2
    ))
}

#[tokio::test]
async fn max_pages_stops_the_crawl() {
    let (base, log) = serve(endless).await;
    let options = CrawlOptions {
        max_pages: 4,
        max_depth: 50,
        ..CrawlOptions::default()
    };
    let mut seen = 0;
    let report = crawl(
        &fetcher(),
        &format!("{base}/p/0"),
        &options,
        |record, snapshot| {
            assert_eq!(record.outcome, Outcome::Fetched);
            assert!(snapshot.is_some());
            seen += 1;
        },
    )
    .await;
    assert_eq!(report.stopped, Stopped::MaxPages);
    assert_eq!(report.pages.len(), 4);
    assert_eq!(seen, 4);
    assert_eq!(report.totals.requested, 4);
    assert_eq!(report.totals.fetched, 4);
    assert!(report.totals.left_in_queue > 0);
    assert_eq!(
        pages_asked(&log),
        ["/p/0", "/p/1", "/p/2", "/p/3"],
        "breadth-first order"
    );
    assert_eq!(report.pages[0].title.as_deref(), Some("T"));
    assert_eq!(report.pages[0].links_found, 2);
    assert_eq!(report.pages[0].links_queued, 2);
    assert_eq!(report.pages[1].links_queued, 1, "/p/2 was already queued");
    assert!(report.totals.bytes > 0);
}

#[tokio::test]
async fn the_ceiling_caps_max_pages() {
    assert_eq!(browser_oxide_crawl::MAX_PAGES_CEILING, 500);
    let (base, _) = serve(|path| {
        if path == "/" {
            html("<p>only</p>")
        } else {
            not_found()
        }
    })
    .await;
    let options = CrawlOptions {
        max_pages: usize::MAX,
        ..CrawlOptions::default()
    };
    let report = crawl(&fetcher(), &base, &options, |_, _| {}).await;
    assert_eq!(report.stopped, Stopped::Completed);
    assert_eq!(report.pages.len(), 1);
}

#[tokio::test]
async fn max_depth_limits_the_hops() {
    let (base, log) = serve(endless).await;
    let options = CrawlOptions {
        max_pages: 100,
        max_depth: 2,
        ..CrawlOptions::default()
    };
    let report = crawl(&fetcher(), &format!("{base}/p/0"), &options, |_, _| {}).await;
    assert_eq!(report.stopped, Stopped::Completed);
    // depth 0: p0; depth 1: p1, p2; depth 2: p3, p4.
    assert_eq!(pages_asked(&log), ["/p/0", "/p/1", "/p/2", "/p/3", "/p/4"]);
    let depths: Vec<u32> = report.pages.iter().map(|p| p.depth).collect();
    assert_eq!(depths, [0, 1, 1, 2, 2]);
    assert!(report
        .pages
        .iter()
        .filter(|p| p.depth == 2)
        .all(|p| p.links_queued == 0 && p.links_found == 2));
}

#[tokio::test]
async fn a_link_cycle_ends() {
    let (base, log) = serve(|path| match path {
        "/a" => html(r#"<a href="/b">b</a> <a href="/a#top">self</a>"#),
        "/b" => html(r#"<a href="/c">c</a> <a href="/a">a</a>"#),
        "/c" => html(r#"<a href="/a">a</a> <a href="/b#x">b</a> <a href="/c">c</a>"#),
        _ => not_found(),
    })
    .await;
    let options = CrawlOptions {
        max_pages: 100,
        max_depth: 100,
        ..CrawlOptions::default()
    };
    let report = crawl(&fetcher(), &format!("{base}/a"), &options, |_, _| {}).await;
    assert_eq!(report.stopped, Stopped::Completed);
    assert_eq!(pages_asked(&log), ["/a", "/b", "/c"]);
    assert_eq!(report.totals.fetched, 3);
}

#[tokio::test]
async fn scope_keeps_the_crawl_under_the_seed_directory() {
    let (base, log) = serve(|path| match path {
        "/docs/index.html" => html(
            r#"<a href="/docs/a.html">in</a> <a href="/blog/x.html">out</a> <a href="https://example.com/">other host</a> <a href="mailto:a@example.com">mail</a> <a href="javascript:void(0)">js</a>"#,
        ),
        "/docs/a.html" => html(r#"<a href="../blog/y.html">out</a> <a href="/docs/deep/b.html?print=1">print</a> <a href="/docs/deep/b.html">deep</a>"#),
        "/docs/deep/b.html" => html("<p>end</p>"),
        "/robots.txt" => not_found(),
        _ => html("<p>should not be fetched</p>"),
    })
    .await;
    let options = CrawlOptions {
        scope: Scope::PathPrefix,
        exclude: vec!["print=1".into()],
        max_depth: 5,
        ..CrawlOptions::default()
    };
    let report = crawl(
        &fetcher(),
        &format!("{base}/docs/index.html"),
        &options,
        |_, _| {},
    )
    .await;
    assert_eq!(
        pages_asked(&log),
        ["/docs/index.html", "/docs/a.html", "/docs/deep/b.html"]
    );
    assert_eq!(report.pages[0].links_found, 3, "web links only");
    assert_eq!(report.pages[0].links_queued, 1);
}

#[tokio::test]
async fn same_host_scope_does_not_leave_the_host() {
    // The other server stands for another site: same address, another port
    // is the same host, so use a name that is a different host.
    let (base, log) = serve(|path| match path {
        "/" => {
            html(r#"<a href="http://localhost:9/elsewhere">other host</a> <a href="/in">in</a>"#)
        }
        "/in" => html("<p>in</p>"),
        _ => not_found(),
    })
    .await;
    let report = crawl(&fetcher(), &base, &CrawlOptions::default(), |_, _| {}).await;
    assert_eq!(pages_asked(&log), ["/", "/in"]);
    assert_eq!(report.pages.len(), 2);
}

#[tokio::test]
async fn robots_disallow_is_respected() {
    let (base, log) = serve(|path| match path {
        "/robots.txt" => reply(
            "200 OK",
            "text/plain",
            &[],
            "User-agent: *\nDisallow: /private/\n",
        ),
        "/" => html(r#"<a href="/private/secret">secret</a> <a href="/open">open</a>"#),
        "/open" => html("<p>open</p>"),
        _ => html("<p>secret</p>"),
    })
    .await;
    let mut calls = Vec::new();
    let report = crawl(
        &fetcher(),
        &base,
        &CrawlOptions::default(),
        |record, snapshot| {
            calls.push((record.url.clone(), snapshot.is_some()));
        },
    )
    .await;
    assert_eq!(
        pages_asked(&log),
        ["/", "/open"],
        "the disallowed page was never requested"
    );
    let skipped = report
        .pages
        .iter()
        .find(|p| p.url.ends_with("/private/secret"))
        .unwrap();
    assert_eq!(skipped.outcome, Outcome::SkippedRobots);
    assert_eq!(skipped.status, None);
    assert_eq!(report.totals.skipped_robots, 1);
    assert_eq!(report.totals.fetched, 2);
    assert_eq!(calls.iter().filter(|c| !c.1).count(), 1);
}

#[tokio::test]
async fn a_disallowed_seed_fetches_nothing() {
    let (base, log) = serve(|path| match path {
        "/robots.txt" => reply("200 OK", "text/plain", &[], "User-agent: *\nDisallow: /\n"),
        _ => html("<p>x</p>"),
    })
    .await;
    let report = crawl(&fetcher(), &base, &CrawlOptions::default(), |_, _| {}).await;
    assert!(pages_asked(&log).is_empty());
    assert_eq!(report.pages.len(), 1);
    assert_eq!(report.pages[0].outcome, Outcome::SkippedRobots);
}

#[tokio::test]
async fn nofollow_is_honoured() {
    let (base, log) = serve(|path| match path {
        "/" => html(r#"<a href="/meta">meta</a> <a rel="nofollow" href="/rel">rel</a> <a href="/header">header</a> <a href="/file.zip" download>zip</a>"#),
        "/meta" => reply(
            "200 OK",
            "text/html",
            &[],
            r#"<html><head><meta name="robots" content="noindex, nofollow"><title>M</title></head><body><a href="/from-meta">x</a></body></html>"#,
        ),
        "/header" => reply("200 OK", "text/html", &[("X-Robots-Tag", "nofollow")], r#"<html><body><a href="/from-header">x</a></body></html>"#),
        "/robots.txt" => not_found(),
        _ => html("<p>should not be fetched</p>"),
    })
    .await;
    let report = crawl(&fetcher(), &base, &CrawlOptions::default(), |_, _| {}).await;
    assert_eq!(pages_asked(&log), ["/", "/meta", "/header"]);
    assert_eq!(report.pages[0].links_found, 4);
    assert_eq!(report.pages[0].links_queued, 2);
    assert_eq!(report.pages[1].robots.as_deref(), Some("noindex, nofollow"));
    assert_eq!(report.pages[1].links_queued, 0);
    assert_eq!(report.pages[2].robots.as_deref(), Some("nofollow"));
    assert_eq!(report.pages[2].links_queued, 0);
}

#[tokio::test]
async fn the_same_content_under_two_addresses_is_a_duplicate() {
    let (base, log) = serve(|path| match path {
        "/" => html(r#"<a href="/one">1</a> <a href="/two?utm=x">2</a> <a href="/moved">3</a>"#),
        "/one" | "/two?utm=x" => html(r#"<h1>Same</h1><a href="/only-once">x</a>"#),
        "/moved" => reply("302 Found", "text/html", &[("Location", "/one")], ""),
        "/only-once" => html("<p>leaf</p>"),
        _ => not_found(),
    })
    .await;
    let mut snapshots = 0;
    let report = crawl(&fetcher(), &base, &CrawlOptions::default(), |_, s| {
        snapshots += usize::from(s.is_some())
    })
    .await;
    let by = |suffix: &str| {
        report
            .pages
            .iter()
            .find(|p| p.url.ends_with(suffix))
            .unwrap()
    };
    assert_eq!(by("/one").outcome, Outcome::Fetched);
    assert_eq!(
        by("/two?utm=x").outcome,
        Outcome::Duplicate {
            of: format!("{base}/one")
        }
    );
    assert_eq!(
        by("/two?utm=x").root_fingerprint,
        by("/one").root_fingerprint
    );
    assert_eq!(
        by("/moved").outcome,
        Outcome::Duplicate {
            of: format!("{base}/one")
        }
    );
    assert_eq!(
        by("/moved").final_url.as_deref(),
        Some(format!("{base}/one").as_str())
    );
    assert_eq!(report.totals.duplicates, 2);
    assert_eq!(report.totals.fetched, 3);
    assert_eq!(snapshots, 3);
    assert_eq!(
        pages_asked(&log)
            .iter()
            .filter(|p| *p == "/only-once")
            .count(),
        1
    );
}

#[tokio::test]
async fn non_html_and_errors_are_recorded_and_not_followed() {
    let (base, _) = serve(|path| match path {
        "/" => html(r#"<a href="/data.json">j</a> <a href="/gone">g</a> <a href="/img.png">i</a>"#),
        "/data.json" => reply(
            "200 OK",
            "application/json",
            &[],
            r#"{"a":"<a href='/from-json'>x</a>"}"#,
        ),
        "/img.png" => reply("200 OK", "image/png", &[], "PNG"),
        _ => not_found(),
    })
    .await;
    let report = crawl(
        &fetcher(),
        &base,
        &CrawlOptions::default(),
        |record, snapshot| {
            if record.outcome != Outcome::Fetched {
                assert!(snapshot.is_none());
            }
        },
    )
    .await;
    let by = |suffix: &str| {
        report
            .pages
            .iter()
            .find(|p| p.url.ends_with(suffix))
            .unwrap()
    };
    assert_eq!(by("/data.json").outcome, Outcome::NotHtml);
    assert_eq!(
        by("/data.json").content_type.as_deref(),
        Some("application/json")
    );
    assert_eq!(by("/img.png").outcome, Outcome::NotHtml);
    assert!(matches!(&by("/gone").outcome, Outcome::Failed { kind, .. } if kind == "http_status"));
    assert_eq!(by("/gone").status, Some(404));
    assert_eq!(report.pages.len(), 4);
    assert_eq!(
        (
            report.totals.not_html,
            report.totals.failed,
            report.totals.fetched
        ),
        (2, 1, 1)
    );
}

#[tokio::test]
async fn pagination_only_follows_the_next_page() {
    let (base, log) = serve(|path| match path {
        "/list" => html(r#"<a href="/item/1">item</a><nav><a rel="next" href="/list?page=2">Next</a></nav>"#),
        "/list?page=2" => html(r#"<a href="/item/2">item</a><nav><a href="/list">Previous</a> <a href="/list?page=3">Next</a></nav>"#),
        "/list?page=3" => html(r#"<a href="/item/3">item</a><nav><a href="/list?page=2">Previous</a></nav>"#),
        _ => not_found(),
    })
    .await;
    let options = CrawlOptions {
        follow_pagination_only: true,
        max_depth: 10,
        ..CrawlOptions::default()
    };
    let report = crawl(&fetcher(), &format!("{base}/list"), &options, |_, _| {}).await;
    assert_eq!(pages_asked(&log), ["/list", "/list?page=2", "/list?page=3"]);
    assert_eq!(report.stopped, Stopped::Completed);
}

#[tokio::test]
async fn byte_and_time_budgets_stop_the_crawl() {
    let (base, _) = serve(endless).await;
    let bytes = CrawlOptions {
        max_total_bytes: 1,
        max_pages: 50,
        max_depth: 50,
        ..CrawlOptions::default()
    };
    let report = crawl(&fetcher(), &format!("{base}/p/0"), &bytes, |_, _| {}).await;
    assert_eq!(report.stopped, Stopped::MaxBytes);
    assert_eq!(report.pages.len(), 1);

    let time = CrawlOptions {
        time_budget: Duration::ZERO,
        ..CrawlOptions::default()
    };
    let report = crawl(&fetcher(), &format!("{base}/p/0"), &time, |_, _| {}).await;
    assert_eq!(report.stopped, Stopped::TimeBudget);
    assert!(report.pages.is_empty());
    assert_eq!(report.totals.left_in_queue, 1);
}

#[tokio::test]
async fn a_bad_seed_and_a_private_address_fail_without_a_request() {
    let report = crawl(
        &fetcher(),
        "javascript:alert(1)",
        &CrawlOptions::default(),
        |_, _| {},
    )
    .await;
    assert!(
        matches!(&report.pages[0].outcome, Outcome::Failed { kind, .. } if kind == "invalid_url")
    );

    // With the default policy the guard refuses loopback: the crawl cannot
    // be used to reach local services.
    let (base, log) = serve(|_| html("<p>internal</p>")).await;
    let guarded = Fetcher::new(FetchPolicy::default()).unwrap();
    let report = crawl(&guarded, &base, &CrawlOptions::default(), |_, _| {}).await;
    assert!(
        matches!(&report.pages[0].outcome, Outcome::Failed { kind, .. } if kind == "private_address"),
        "{:?}",
        report.pages[0].outcome
    );
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_redirect_out_of_scope_is_not_read() {
    let (other, other_log) = serve(|_| html(r#"<a href="/more">more</a>"#)).await;
    let other_for_route = other.replace("127.0.0.1", "localhost");
    let (base, _) = serve(move |path| match path {
        "/" => html(r#"<a href="/away">away</a>"#),
        "/away" => reply(
            "302 Found",
            "text/html",
            &[("Location", &format!("{other_for_route}/landing"))],
            "",
        ),
        _ => not_found(),
    })
    .await;
    let report = crawl(&fetcher(), &base, &CrawlOptions::default(), |_, _| {}).await;
    let away = report
        .pages
        .iter()
        .find(|p| p.url.ends_with("/away"))
        .unwrap();
    assert_eq!(away.outcome, Outcome::SkippedScope);
    assert_eq!(away.links_queued, 0);
    assert_eq!(report.totals.skipped_scope, 1);
    assert!(!pages_asked(&other_log).contains(&"/more".to_string()));
}

#[tokio::test]
async fn the_report_serialises() {
    let (base, _) = serve(|path| {
        if path == "/" {
            html("<p>x</p>")
        } else {
            not_found()
        }
    })
    .await;
    let report = crawl(&fetcher(), &base, &CrawlOptions::default(), |_, _| {}).await;
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["stopped"], "completed");
    assert_eq!(json["pages"][0]["outcome"]["type"], "fetched");
    assert_eq!(json["totals"]["fetched"], 1);
}
