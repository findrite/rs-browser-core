//! Measure what each level costs on this machine.
//!
//! ```text
//! cargo run --release -p browser_oxide_universal --example level_bench \
//!     --features engine,vision -- [runs]
//! ```
//!
//! Pages are served from this process, so the numbers are the cost of
//! reading a page, not of the network. Memory is sampled with `ps` five
//! times a second: the resident size of this process, and of the browser's
//! processes (found by the throw-away profile directory in their command
//! line). On Windows memory is not sampled.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use browser_oxide_fetch::{FetchPolicy, Fetcher};
use browser_oxide_universal::{
    available_levels, installed_memory_gb, DeviceTier, Level, Pipeline, Request,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn pages() -> HashMap<&'static str, (&'static str, String)> {
    let article = format!(
        "<html lang=en><head><title>Article</title></head><body><main><h1>Article</h1>{}</main>\
         </body></html>",
        (0..400)
            .map(|i| format!(
                "<h2>Section {i}</h2><p>{}</p>",
                "Words of an ordinary paragraph of text. ".repeat(8)
            ))
            .collect::<String>()
    );
    let table = format!(
        "<html><head><title>Table</title></head><body><table><thead><tr><th>A</th><th>B</th>\
         <th>C</th></tr></thead><tbody>{}</tbody></table></body></html>",
        (0..5000)
            .map(|i| format!("<tr><td>{i}</td><td>row {i}</td><td>{}</td></tr>", i * 7))
            .collect::<String>()
    );
    let app = "<html><head><title>App</title></head><body><div id=root></div>\
         <noscript>Enable JavaScript.</noscript><script src='/app.js'></script></body></html>"
        .to_string();
    let app_js = "var root = document.getElementById('root');\
         for (var i = 0; i < 500; i++) { var p = document.createElement('p');\
         p.textContent = 'Item ' + i + ' rendered by script with some words after it.';\
         root.appendChild(p); }"
        .to_string();
    HashMap::from([
        ("/article", ("text/html", article)),
        ("/table", ("text/html", table)),
        ("/app", ("text/html", app)),
        ("/app.js", ("application/javascript", app_js)),
    ])
}

async fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let pages = Arc::new(pages());
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let pages = pages.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 8192];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let (status, kind, body) = match pages.get(path) {
                    Some((kind, body)) => ("200 OK", *kind, body.as_str()),
                    None => ("404 Not Found", "text/plain", "not found"),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n\
                     connection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    base
}

/// Resident memory in KiB: (this process, the browser's processes).
fn sample_memory() -> (u64, u64) {
    if cfg!(windows) {
        return (0, 0);
    }
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,rss=,command="])
        .output()
    else {
        return (0, 0);
    };
    let own = std::process::id().to_string();
    let marker = format!("bo-chromium-{own}-");
    let (mut me, mut browser) = (0, 0);
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid), Some(rss)) = (parts.next(), parts.next()) else {
            continue;
        };
        let rss: u64 = rss.parse().unwrap_or(0);
        if pid == own {
            me = rss;
        } else if line.contains(&marker) {
            browser += rss;
        }
    }
    (me, browser)
}

struct Sampler {
    stop: Arc<AtomicBool>,
    own_peak: Arc<AtomicU64>,
    browser_peak: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Sampler {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let own_peak = Arc::new(AtomicU64::new(0));
        let browser_peak = Arc::new(AtomicU64::new(0));
        let (s, o, b) = (stop.clone(), own_peak.clone(), browser_peak.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                let (own, browser) = sample_memory();
                o.fetch_max(own, Ordering::SeqCst);
                b.fetch_max(browser, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        Self {
            stop,
            own_peak,
            browser_peak,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> (u64, u64) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        (
            self.own_peak.load(Ordering::SeqCst),
            self.browser_peak.load(Ordering::SeqCst),
        )
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let runs: usize = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(5)
        .max(1);
    let base = serve().await;
    let fetcher = Fetcher::new(FetchPolicy {
        allow_private_addresses: true,
        min_delay: Duration::ZERO,
        ..FetchPolicy::default()
    })
    .expect("fetcher");
    // The largest tier, so that no level is refused: this measures cost,
    // it does not apply a policy.
    let pipeline = Pipeline::new(fetcher, DeviceTier::Gb32.policy());
    let levels: Vec<Level> = available_levels()
        .into_iter()
        .filter(|l| *l != Level::Vision)
        .collect();

    println!(
        "machine: {:.1} GB installed, tier {:?}; build: {}; runs per cell: {runs}",
        installed_memory_gb().unwrap_or(0.0),
        DeviceTier::detect(),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
    );
    println!("levels in this build: {levels:?}\n");
    println!("| Page | Level asked | Level kept | Median ms | Min ms | Max ms | Nodes | Text chars | Own RSS peak MB | Browser RSS peak MB |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let (baseline, _) = sample_memory();
    for page in ["/article", "/table", "/app"] {
        for level in &levels {
            let mut times = Vec::new();
            let mut kept = Level::Static;
            let (mut nodes, mut chars) = (0, 0);
            let mut failure = None;
            let sampler = Sampler::start();
            for _ in 0..runs {
                let request = Request::new(format!("{base}{page}")).at_level(*level);
                let started = Instant::now();
                match pipeline.read(&request).await {
                    Ok(outcome) => {
                        times.push(started.elapsed().as_secs_f64() * 1000.0);
                        kept = outcome.level;
                        nodes = outcome.snapshot.len();
                        chars = outcome
                            .steps
                            .iter()
                            .rev()
                            .find_map(|s| s.visible_text_chars)
                            .unwrap_or(0);
                        if let Some(step) = outcome.steps.iter().find(|s| {
                            s.level == *level
                                && matches!(
                                    s.outcome,
                                    browser_oxide_universal::StepOutcome::Failed
                                        | browser_oxide_universal::StepOutcome::Unavailable
                                )
                        }) {
                            failure = Some(step.detail.clone());
                        }
                    }
                    Err(e) => failure = Some(e.to_string()),
                }
            }
            let (own, browser) = sampler.finish();
            let (min, max) = (
                times.iter().copied().fold(f64::INFINITY, f64::min),
                times.iter().copied().fold(0.0, f64::max),
            );
            println!(
                "| {page} | {level:?} | {kept:?} | {:.0} | {min:.0} | {max:.0} | {nodes} | {chars} | {:.0} | {:.0} |{}",
                median(&mut times),
                own as f64 / 1024.0,
                browser as f64 / 1024.0,
                failure.map(|f| format!(" {f}")).unwrap_or_default(),
            );
        }
    }
    println!(
        "\nown RSS before the first read: {:.0} MB",
        baseline as f64 / 1024.0
    );
}
