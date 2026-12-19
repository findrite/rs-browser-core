//! Level 2: run a page's scripts in the BrowserOxide engine.
//!
//! The engine gets the document and its scripts from the caller and has
//! its own network switched off ([`browser_oxide::net::gate`]), so the only
//! requests a page causes are the ones the polite fetcher made. A page
//! that loads data with `fetch` or XHR after start-up will therefore not
//! get it here; that is a job for a later level.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use browser_oxide::net::gate::{set_network_mode, NetworkMode};

use crate::inline::INLINED_FROM;

/// Engine jobs that are running, including any that overran their time.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// What the engine produced.
#[derive(Debug, Clone)]
pub struct EngineRun {
    /// The document after its scripts ran.
    pub html: String,
    pub elapsed_ms: f64,
    pub heap_used_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// As many engine pages as the tier allows are already running. A page
    /// whose script never returns keeps its slot until the process ends.
    Busy,
    Timeout(u64),
    Failed(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::Busy => write!(f, "every engine slot is in use"),
            EngineError::Timeout(ms) => write!(f, "the page's scripts did not settle in {ms} ms"),
            EngineError::Failed(message) => write!(f, "the engine failed: {message}"),
        }
    }
}

struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
    }
}

fn run_page(html: &str, url: &str) -> Result<EngineRun, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    runtime.block_on(async {
        // The profile only shapes what scripts see inside the page
        // (`navigator` and the like). With the network off it is never
        // presented to a server.
        let profile = browser_oxide::stealth::presets::chrome_148_macos();
        let mut page = browser_oxide::Page::from_html_with_url(html, url, Some(profile))
            .await
            .map_err(|e| e.to_string())?;
        // Give inlined scripts their address back and drop their text, so
        // the result describes the page rather than our preparation of it.
        let restore = format!(
            "document.querySelectorAll('script[{INLINED_FROM}]').forEach(function (s) {{\
               s.textContent = ''; s.setAttribute('src', s.getAttribute('{INLINED_FROM}'));\
               s.removeAttribute('{INLINED_FROM}'); }}); ''"
        );
        page.evaluate(&restore).map_err(|e| e.to_string())?;
        let content = page.content();
        if content.is_empty() {
            return Err("the engine returned an empty document".to_string());
        }
        Ok(EngineRun {
            html: format!("<!DOCTYPE html>{content}"),
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            heap_used_bytes: page.v8_heap_used_bytes(),
        })
    })
}

/// Run `html` as the document at `url` and return the document afterwards.
///
/// The work happens on a thread of its own, because a JavaScript isolate
/// belongs to one thread. `max_pages` bounds how many run at once.
pub async fn run_scripts(
    html: String,
    url: String,
    timeout: Duration,
    max_pages: usize,
) -> Result<EngineRun, EngineError> {
    if RUNNING.fetch_add(1, Ordering::SeqCst) >= max_pages.max(1) {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        return Err(EngineError::Busy);
    }
    let slot = Slot;
    // Process-wide and never switched back on: this pipeline never uses the
    // engine's own network.
    set_network_mode(NetworkMode::Offline);

    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("bo-engine-page".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let _slot = slot;
            let result = std::panic::catch_unwind(|| run_page(&html, &url))
                .unwrap_or_else(|_| Err("the engine panicked".to_string()));
            let _ = sender.send(result);
        });
    if let Err(e) = spawned {
        return Err(EngineError::Failed(e.to_string()));
    }
    let waited = tokio::task::spawn_blocking(move || receiver.recv_timeout(timeout)).await;
    match waited {
        Ok(Ok(Ok(run))) => Ok(run),
        Ok(Ok(Err(message))) => Err(EngineError::Failed(message)),
        Ok(Err(mpsc::RecvTimeoutError::Timeout)) => {
            Err(EngineError::Timeout(timeout.as_millis() as u64))
        }
        Ok(Err(mpsc::RecvTimeoutError::Disconnected)) => {
            Err(EngineError::Failed("the engine thread ended early".into()))
        }
        Err(e) => Err(EngineError::Failed(e.to_string())),
    }
}
