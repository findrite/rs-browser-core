//! Level 3: an installed Chrome or Edge, driven over the DevTools protocol.
//!
//! Used for pages the engine cannot run and whenever real geometry is
//! wanted. The browser runs headless with a throw-away profile, its
//! sandbox on and downloads refused. It identifies itself: the user agent
//! is the browser's own (which says `HeadlessChrome`) followed by this
//! client's token, and nothing is done to look like a person's browser.
//!
//! Every request the page makes is paused and held to the fetcher's
//! policy ([`Fetcher::check`]): scheme, private and local addresses and
//! robots.txt. The address check is a lookup made when the request is
//! paused; the browser resolves the name again when it connects.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use browser_oxide_fetch::{FetchError, Fetcher};
use browser_oxide_snapshot::{BBox, Backend, DomSnapshot};
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::browser::{
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EventRequestPaused, FailRequestParams,
};
use chromiumoxide::cdp::browser_protocol::network::{ErrorReason, ResourceType};
use chromiumoxide::page::ScreenshotParams;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

/// Browser pages open right now.
static OPEN: AtomicUsize = AtomicUsize::new(0);
static PROFILE_SEQUENCE: AtomicUsize = AtomicUsize::new(0);
/// Blocked requests listed in a report; the count covers all of them.
const MAX_LISTED_BLOCKED: usize = 50;
/// Pages taller than this are captured at the viewport only.
const MAX_FULL_PAGE_HEIGHT: f64 = 20_000.0;

#[derive(Debug, Clone)]
pub struct ChromiumOptions {
    /// Browser to run. `None`: [`find_browser`].
    pub executable: Option<PathBuf>,
    /// Longest one page may take, launch included.
    pub timeout: Duration,
    pub viewport: (u32, u32),
    pub screenshot: bool,
    /// Requests one page may make before the rest are refused.
    pub max_requests: usize,
    /// Elements measured.
    pub max_boxes: usize,
}

impl Default for ChromiumOptions {
    fn default() -> Self {
        Self {
            executable: None,
            timeout: Duration::from_secs(45),
            viewport: (1280, 800),
            screenshot: false,
            max_requests: 500,
            max_boxes: 50_000,
        }
    }
}

/// A request the page made that was not let through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blocked {
    pub url: String,
    pub resource: String,
    /// The fetcher's error kind, or `request_limit` / `media`.
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RequestLog {
    pub allowed: usize,
    pub blocked: usize,
    pub blocked_listed: Vec<Blocked>,
}

/// One measured element: its path and box in CSS pixels from the top-left
/// of the document.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MeasuredBox(pub String, pub f64, pub f64, pub f64, pub f64);

#[derive(Debug, Clone)]
pub struct ChromiumRun {
    pub html: String,
    pub final_url: String,
    pub boxes: Vec<MeasuredBox>,
    pub boxes_truncated: bool,
    pub page_width: f64,
    pub page_height: f64,
    /// PNG.
    pub screenshot: Option<Vec<u8>>,
    pub requests: RequestLog,
    pub user_agent: String,
    pub executable: PathBuf,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromiumError {
    /// No Chrome, Edge or Chromium was found on this machine.
    NotFound,
    /// As many pages as the tier allows are open.
    Busy,
    /// The policy does not allow the page itself.
    Refused(FetchError),
    Timeout(u64),
    Failed(String),
}

impl std::fmt::Display for ChromiumError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChromiumError::NotFound => write!(
                f,
                "no Chrome, Edge or Chromium was found; set FINDRITE_CHROME_PATH"
            ),
            ChromiumError::Busy => write!(f, "every browser slot is in use"),
            ChromiumError::Refused(e) => write!(f, "{e}"),
            ChromiumError::Timeout(ms) => write!(f, "the page was not ready in {ms} ms"),
            ChromiumError::Failed(message) => write!(f, "the browser failed: {message}"),
        }
    }
}

/// The browser this machine has: `FINDRITE_CHROME_PATH` if set, otherwise
/// the usual install places of Chrome, Edge and Chromium.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("FINDRITE_CHROME_PATH").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        for app in [
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "Chromium.app/Contents/MacOS/Chromium",
        ] {
            candidates.push(PathBuf::from("/Applications").join(app));
            if let Some(home) = std::env::var_os("HOME") {
                candidates.push(PathBuf::from(home).join("Applications").join(app));
            }
        }
    } else if cfg!(target_os = "windows") {
        for root in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(root) = std::env::var_os(root).map(PathBuf::from) {
                candidates.push(root.join("Google/Chrome/Application/chrome.exe"));
                candidates.push(root.join("Microsoft/Edge/Application/msedge.exe"));
                candidates.push(root.join("Chromium/Application/chrome.exe"));
            }
        }
    } else if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in [
                "google-chrome",
                "google-chrome-stable",
                "microsoft-edge",
                "chromium",
                "chromium-browser",
            ] {
                candidates.push(dir.join(name));
            }
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A profile directory that is removed when the run ends.
struct Profile(PathBuf);

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn shorten(url: &str) -> String {
    match url.char_indices().nth(300) {
        Some((end, _)) => format!("{}…", &url[..end]),
        None => url.to_string(),
    }
}

/// JavaScript that measures every element and names it by the same path
/// the DOM snapshot uses.
fn measure_script(max: usize) -> String {
    format!(
        "(() => {{\
           const out = []; const max = {max}; let truncated = false;\
           const sx = window.scrollX, sy = window.scrollY;\
           const stack = [[document.documentElement, '/html[1]']];\
           while (stack.length) {{\
             const [el, path] = stack.pop();\
             if (out.length >= max) {{ truncated = true; break; }}\
             const r = el.getBoundingClientRect();\
             out.push([path, r.x + sx, r.y + sy, r.width, r.height]);\
             const counts = {{}}; const kids = [];\
             for (const c of el.children) {{\
               const n = c.localName; counts[n] = (counts[n] || 0) + 1;\
               kids.push([c, path + '/' + n + '[' + counts[n] + ']']);\
             }}\
             for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);\
           }}\
           const de = document.documentElement;\
           return JSON.stringify({{ boxes: out, truncated, width: de.scrollWidth,\
             height: de.scrollHeight, url: location.href }});\
         }})()"
    )
}

#[derive(Deserialize)]
struct Measured {
    boxes: Vec<MeasuredBox>,
    truncated: bool,
    width: f64,
    height: f64,
    url: String,
}

fn failed(e: impl std::fmt::Display) -> ChromiumError {
    ChromiumError::Failed(e.to_string())
}

/// Open `url` in the browser and return its document, boxes and,
/// when asked, a picture of it.
pub async fn render(
    fetcher: &Fetcher,
    url: &str,
    options: &ChromiumOptions,
    max_pages: usize,
) -> Result<ChromiumRun, ChromiumError> {
    let executable = match &options.executable {
        Some(path) => path.clone(),
        None => find_browser().ok_or(ChromiumError::NotFound)?,
    };
    // The page itself is checked, and takes its turn, before a browser starts.
    let robots = fetcher.check(url).await.map_err(ChromiumError::Refused)?;
    fetcher
        .wait_turn(url, &robots)
        .await
        .map_err(ChromiumError::Refused)?;

    if OPEN.fetch_add(1, Ordering::SeqCst) >= max_pages.max(1) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
        return Err(ChromiumError::Busy);
    }
    let _slot = Slot;
    let started = Instant::now();
    let work = run(fetcher, url, options, executable, started);
    match tokio::time::timeout(options.timeout, work).await {
        Ok(result) => result,
        Err(_) => Err(ChromiumError::Timeout(options.timeout.as_millis() as u64)),
    }
}

async fn run(
    fetcher: &Fetcher,
    url: &str,
    options: &ChromiumOptions,
    executable: PathBuf,
    started: Instant,
) -> Result<ChromiumRun, ChromiumError> {
    let profile = Profile(std::env::temp_dir().join(format!(
        "bo-chromium-{}-{}",
        std::process::id(),
        PROFILE_SEQUENCE.fetch_add(1, Ordering::SeqCst)
    )));
    std::fs::create_dir_all(&profile.0).map_err(failed)?;

    // The sandbox stays on and nothing hides that this is automation.
    let config = BrowserConfig::builder()
        .chrome_executable(&executable)
        .new_headless_mode()
        .user_data_dir(&profile.0)
        .incognito()
        .respect_https_errors()
        .enable_request_intercept()
        .window_size(options.viewport.0, options.viewport.1)
        .viewport(chromiumoxide::handler::viewport::Viewport {
            width: options.viewport.0,
            height: options.viewport.1,
            device_scale_factor: Some(1.0),
            emulating_mobile: false,
            is_landscape: false,
            has_touch: false,
        })
        .launch_timeout(Duration::from_secs(20))
        .args([
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-default-apps",
            "--disable-sync",
            "--no-first-run",
            "--no-default-browser-check",
            "--mute-audio",
        ])
        .build()
        .map_err(ChromiumError::Failed)?;
    let (mut browser, mut handler) = Browser::launch(config).await.map_err(failed)?;
    let events = tokio::spawn(async move {
        while let Some(event) = handler.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    let result = drive(fetcher, url, options, &browser).await;

    let _ = browser.close().await;
    let _ = browser.wait().await;
    events.abort();
    let mut run = result?;
    run.executable = executable;
    run.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(run)
}

async fn drive(
    fetcher: &Fetcher,
    url: &str,
    options: &ChromiumOptions,
    browser: &Browser,
) -> Result<ChromiumRun, ChromiumError> {
    let _ = browser
        .execute(SetDownloadBehaviorParams::new(
            SetDownloadBehaviorBehavior::Deny,
        ))
        .await;
    let own_agent = browser.user_agent().await.map_err(failed)?;
    let user_agent = format!("{own_agent} {}", fetcher.policy().user_agent);

    let page = Arc::new(browser.new_page("about:blank").await.map_err(failed)?);
    page.set_user_agent(user_agent.as_str())
        .await
        .map_err(failed)?;

    let log = Arc::new(Mutex::new(RequestLog::default()));
    let document_refusal: Arc<Mutex<Option<FetchError>>> = Arc::new(Mutex::new(None));
    let mut paused = page
        .event_listener::<EventRequestPaused>()
        .await
        .map_err(failed)?;
    let gate = {
        let (page, fetcher, log, refusal) = (
            page.clone(),
            fetcher.clone(),
            log.clone(),
            document_refusal.clone(),
        );
        let max_requests = options.max_requests;
        tokio::spawn(async move {
            let mut seen = 0usize;
            // Robots and address answers for this page, by origin and path.
            let mut verdicts: HashMap<String, Result<(), FetchError>> = HashMap::new();
            while let Some(event) = paused.next().await {
                let request_url = event.request.url.clone();
                let web = request_url.starts_with("http://") || request_url.starts_with("https://");
                let reason: Option<(String, Option<FetchError>)> = if !web {
                    None
                } else if event.resource_type == ResourceType::Media {
                    Some(("media".into(), None))
                } else if seen >= max_requests {
                    Some(("request_limit".into(), None))
                } else {
                    seen += 1;
                    let verdict = match verdicts.get(&request_url) {
                        Some(v) => v.clone(),
                        None => {
                            let v = fetcher.check(&request_url).await.map(|_| ());
                            verdicts.insert(request_url.clone(), v.clone());
                            v
                        }
                    };
                    verdict.err().map(|e| (e.kind().to_string(), Some(e)))
                };
                match reason {
                    None => {
                        if web {
                            if let Ok(mut log) = log.lock() {
                                log.allowed += 1;
                            }
                        }
                        let _ = page
                            .execute(ContinueRequestParams::new(event.request_id.clone()))
                            .await;
                    }
                    Some((reason, error)) => {
                        if event.resource_type == ResourceType::Document {
                            if let (Ok(mut slot), Some(error)) = (refusal.lock(), error) {
                                slot.get_or_insert(error);
                            }
                        }
                        if let Ok(mut log) = log.lock() {
                            log.blocked += 1;
                            if log.blocked_listed.len() < MAX_LISTED_BLOCKED {
                                log.blocked_listed.push(Blocked {
                                    url: shorten(&request_url),
                                    resource: format!("{:?}", event.resource_type).to_lowercase(),
                                    reason,
                                });
                            }
                        }
                        let _ = page
                            .execute(FailRequestParams::new(
                                event.request_id.clone(),
                                ErrorReason::BlockedByClient,
                            ))
                            .await;
                    }
                }
            }
        })
    };

    let navigated = async {
        page.goto(url).await?;
        page.wait_for_navigation().await?;
        Ok::<(), chromiumoxide::error::CdpError>(())
    }
    .await;
    if let Err(e) = navigated {
        gate.abort();
        // A redirect to a place the policy refuses ends the navigation.
        let refusal = document_refusal.lock().ok().and_then(|mut r| r.take());
        return Err(match refusal {
            Some(error) => ChromiumError::Refused(error),
            None => failed(e),
        });
    }

    // Let the page finish: loaded, then a short quiet spell for scripts
    // that render after load.
    for _ in 0..40 {
        let ready = page
            .evaluate("document.readyState")
            .await
            .ok()
            .and_then(|r| r.into_value::<String>().ok());
        if ready.as_deref() == Some("complete") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let mut last_allowed = usize::MAX;
    for _ in 0..12 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let allowed = log.lock().map(|l| l.allowed).unwrap_or(0);
        if allowed == last_allowed {
            break;
        }
        last_allowed = allowed;
    }

    let html = page.content().await.map_err(failed)?;
    let measured: Measured = page
        .evaluate(measure_script(options.max_boxes))
        .await
        .map_err(failed)?
        .into_value::<String>()
        .map_err(failed)
        .and_then(|json| serde_json::from_str(&json).map_err(failed))?;
    let screenshot = if options.screenshot {
        let full_page = measured.height <= MAX_FULL_PAGE_HEIGHT;
        page.screenshot(ScreenshotParams::builder().full_page(full_page).build())
            .await
            .ok()
    } else {
        None
    };
    gate.abort();
    let requests = log.lock().map(|l| l.clone()).unwrap_or_default();
    Ok(ChromiumRun {
        html: format!("<!DOCTYPE html>{html}"),
        final_url: measured.url,
        boxes: measured.boxes,
        boxes_truncated: measured.truncated,
        page_width: measured.width,
        page_height: measured.height,
        screenshot,
        requests,
        user_agent,
        executable: PathBuf::new(),
        elapsed_ms: 0.0,
    })
}

/// Write measured boxes onto the snapshot's nodes, matched by path.
/// Returns how many boxes found their node.
pub fn apply_boxes(snapshot: &mut DomSnapshot, boxes: &[MeasuredBox]) -> usize {
    let by_path: HashMap<&str, &MeasuredBox> = boxes.iter().map(|b| (b.0.as_str(), b)).collect();
    let mut matched = 0;
    for node in &mut snapshot.nodes {
        if let Some(b) = by_path.get(node.path.as_str()) {
            if [b.1, b.2, b.3, b.4].iter().all(|v| v.is_finite()) {
                node.bbox = Some(BBox {
                    x: b.1,
                    y: b.2,
                    width: b.3,
                    height: b.4,
                    from: Backend::Chromium,
                });
                matched += 1;
            }
        }
    }
    matched
}
