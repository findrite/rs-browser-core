//! Read a page with the cheapest backend that reads it fully.

use std::time::Instant;

use browser_oxide_fetch::{FetchError, FetchResult, Fetcher};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};
use serde::Serialize;

use crate::assess::{assess, Assessment};
use crate::inline::{InlineOptions, ScriptRecord};
use crate::tier::{Level, TierPolicy};

/// What the caller asks for.
#[derive(Debug, Clone)]
pub struct Request {
    pub url: String,
    /// `None`: let the pipeline decide. `Some(level)`: use exactly this
    /// level (after the static read every level starts from).
    pub level: Option<Level>,
    /// Ask for element boxes, which only Chromium measures.
    pub geometry: bool,
    /// Ask for a picture of the page (Chromium).
    pub screenshot: bool,
    pub snapshot: SnapshotOptions,
    pub inline: InlineOptions,
    /// Address of the host's OCR service, for level 4. Without one that
    /// level is unavailable.
    pub ocr_endpoint: Option<String>,
}

impl Request {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            level: None,
            geometry: false,
            screenshot: false,
            snapshot: SnapshotOptions::default(),
            inline: InlineOptions::default(),
            ocr_endpoint: None,
        }
    }

    pub fn at_level(mut self, level: Level) -> Self {
        self.level = Some(level);
        self
    }
}

/// How one level's turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    /// Its result is the one returned.
    Used,
    /// It ran, and a higher level was tried after it.
    Superseded,
    /// It ran and made no difference; the earlier result was kept.
    NoGain,
    /// This build or machine does not have the backend.
    Unavailable,
    /// The device tier does not allow it.
    NotAllowed,
    Failed,
}

/// One level's turn.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub level: Level,
    pub outcome: StepOutcome,
    pub detail: String,
    pub elapsed_ms: f64,
    /// Visible characters in the document this level produced.
    pub visible_text_chars: Option<usize>,
    pub nodes: Option<usize>,
}

/// Facts about the level-2 run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineReport {
    pub scripts: Vec<ScriptRecord>,
    pub inline_scripts: usize,
    pub fetched_script_bytes: usize,
    pub engine_ms: f64,
    pub heap_used_bytes: usize,
}

/// Facts about the level-3 run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChromiumReport {
    pub executable: String,
    pub user_agent: String,
    pub final_url: String,
    pub requests_allowed: usize,
    pub requests_blocked: usize,
    /// The first blocked requests: address, resource type and reason.
    pub blocked: Vec<serde_json::Value>,
    /// Elements the browser measured, and how many found their node.
    pub boxes: usize,
    pub boxes_matched: usize,
    pub boxes_truncated: bool,
    pub page_width: f64,
    pub page_height: f64,
    pub has_screenshot: bool,
}

/// The result of reading a page.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// The document that was kept.
    pub snapshot: DomSnapshot,
    /// Its HTML: the fetched text at level 1, the serialised DOM above it.
    pub html: String,
    pub level: Level,
    /// What the static read suggested.
    pub assessment: Assessment,
    pub steps: Vec<Step>,
    pub fetch: FetchResult,
    pub encoding: &'static str,
    pub engine: Option<EngineReport>,
    pub chromium: Option<ChromiumReport>,
    /// PNG of the page, when one was asked for and a browser took it.
    pub screenshot: Option<Vec<u8>>,
    /// What level 4 read from the picture.
    #[cfg(feature = "vision")]
    pub vision: Option<crate::vision::VisionRead>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineError {
    Fetch(FetchError),
    HttpStatus(u16),
    NotHtml(Option<String>),
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::Fetch(e) => write!(f, "{e}"),
            PipelineError::HttpStatus(status) => write!(f, "the server answered {status}"),
            PipelineError::NotHtml(kind) => write!(
                f,
                "the response is not an HTML document ({})",
                kind.as_deref().unwrap_or("no content type")
            ),
        }
    }
}

impl std::error::Error for PipelineError {}

/// The levels this build can run.
pub fn available_levels() -> Vec<Level> {
    let mut levels = vec![Level::Static];
    if cfg!(feature = "engine") {
        levels.push(Level::Engine);
    }
    #[cfg(feature = "chromium")]
    if crate::chromium::find_browser().is_some() {
        levels.push(Level::Chromium);
        // Level 4 also needs the host to give an OCR service address.
        if cfg!(feature = "vision") {
            levels.push(Level::Vision);
        }
    }
    levels
}

fn visible_chars(snapshot: &DomSnapshot) -> usize {
    browser_oxide_extract::visible_text(snapshot, DomSnapshot::ROOT)
        .chars()
        .filter(|c| !c.is_whitespace())
        .count()
}

/// The pipeline: a fetcher and the policy of the device it runs on.
pub struct Pipeline {
    pub fetcher: Fetcher,
    pub policy: TierPolicy,
}

impl Pipeline {
    pub fn new(fetcher: Fetcher, policy: TierPolicy) -> Self {
        Self { fetcher, policy }
    }

    /// Read a page. Level 1 always runs: its document is what the higher
    /// levels start from and what the decision to use them is made on.
    pub async fn read(&self, request: &Request) -> Result<Outcome, PipelineError> {
        let started = Instant::now();
        let fetch = self
            .fetcher
            .fetch(&request.url)
            .await
            .map_err(PipelineError::Fetch)?;
        self.read_from(request, fetch, started).await
    }

    /// Read a page from a response the caller already fetched with this
    /// pipeline's [`Fetcher`].
    ///
    /// [`Pipeline::read`] is this method after a fetch. A caller that fetches
    /// first can look at the content type and keep the bytes of a PDF or
    /// office file for another engine, instead of receiving
    /// [`PipelineError::NotHtml`] after the body is gone, and can fetch each
    /// address once. The levels above the static read run exactly as they do
    /// in [`Pipeline::read`]; the static step's time covers parsing only.
    pub async fn read_fetched(
        &self,
        request: &Request,
        fetch: FetchResult,
    ) -> Result<Outcome, PipelineError> {
        self.read_from(request, fetch, Instant::now()).await
    }

    async fn read_from(
        &self,
        request: &Request,
        fetch: FetchResult,
        started: Instant,
    ) -> Result<Outcome, PipelineError> {
        if !(200..300).contains(&fetch.status) {
            return Err(PipelineError::HttpStatus(fetch.status));
        }
        if !fetch.is_html() {
            return Err(PipelineError::NotHtml(fetch.content_type.clone()));
        }
        let decoded = fetch.text();
        let snapshot = snapshot_from_html(&decoded.text, Some(&fetch.final_url), &request.snapshot);
        let assessment = assess(&snapshot);
        let static_chars = visible_chars(&snapshot);
        let mut steps = vec![Step {
            level: Level::Static,
            outcome: StepOutcome::Used,
            detail: format!("fetched and parsed; {} signal(s)", assessment.signals.len()),
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            visible_text_chars: Some(static_chars),
            nodes: Some(snapshot.len()),
        }];
        let mut outcome = Outcome {
            snapshot,
            html: decoded.text,
            level: Level::Static,
            assessment,
            steps: Vec::new(),
            fetch,
            encoding: decoded.encoding,
            engine: None,
            chromium: None,
            screenshot: None,
            #[cfg(feature = "vision")]
            vision: None,
        };

        let explicit = request.level;
        let allowed = match explicit {
            Some(_) => self.policy.explicit_max_level,
            None => self.policy.auto_max_level,
        };
        let needs_scripts = outcome.assessment.needs_scripts;

        // Level 2: when asked for by name, or when the page seems to need
        // scripts.
        if explicit == Some(Level::Engine) || (explicit.is_none() && needs_scripts) {
            self.engine_step(request, &mut outcome, &mut steps, allowed, static_chars)
                .await;
        }
        // Level 3: when asked for by name, when boxes or a picture are
        // wanted, or when scripts were needed and level 2 did not deliver.
        let wants_vision = explicit == Some(Level::Vision)
            || (explicit.is_none() && outcome.assessment.needs_vision);
        let vision_possible =
            cfg!(feature = "vision") && request.ocr_endpoint.is_some() && allowed >= Level::Vision;
        let wants_browser =
            request.geometry || request.screenshot || (wants_vision && vision_possible);
        let by_name = explicit.is_some_and(|l| l >= Level::Chromium);
        let fallback = explicit.is_none() && needs_scripts && outcome.level == Level::Static;
        if by_name || (explicit != Some(Level::Engine) && wants_browser) || fallback {
            self.chromium_step(
                request,
                &mut outcome,
                &mut steps,
                allowed,
                by_name || wants_browser,
            )
            .await;
        }
        if wants_vision {
            self.vision_step(
                request,
                &mut outcome,
                &mut steps,
                allowed,
                explicit.is_some(),
            )
            .await;
        }
        outcome.steps = steps;
        Ok(outcome)
    }

    #[cfg(not(feature = "vision"))]
    async fn vision_step(
        &self,
        _request: &Request,
        _outcome: &mut Outcome,
        steps: &mut Vec<Step>,
        allowed: Level,
        _keep_always: bool,
    ) {
        let not_allowed = Level::Vision > allowed;
        steps.push(Step {
            level: Level::Vision,
            outcome: if not_allowed {
                StepOutcome::NotAllowed
            } else {
                StepOutcome::Unavailable
            },
            detail: if not_allowed {
                format!("the {:?} tier does not run this level", self.policy.tier)
            } else {
                "this build does not include the picture reader (feature `vision`)".into()
            },
            elapsed_ms: 0.0,
            visible_text_chars: None,
            nodes: None,
        });
    }

    #[cfg(feature = "vision")]
    async fn vision_step(
        &self,
        request: &Request,
        outcome: &mut Outcome,
        steps: &mut Vec<Step>,
        allowed: Level,
        keep_always: bool,
    ) {
        use crate::vision::{read_picture, vision_snapshot, VisionOptions};
        let started = Instant::now();
        let mut step = Step {
            level: Level::Vision,
            outcome: StepOutcome::Unavailable,
            detail: String::new(),
            elapsed_ms: 0.0,
            visible_text_chars: None,
            nodes: None,
        };
        if allowed < Level::Vision {
            step.outcome = StepOutcome::NotAllowed;
            step.detail = format!("the {:?} tier does not run this level", self.policy.tier);
            steps.push(step);
            return;
        }
        let Some(endpoint) = &request.ocr_endpoint else {
            step.detail = "no OCR service address was given".into();
            steps.push(step);
            return;
        };
        let (Some(picture), Some(report)) = (&outcome.screenshot, &outcome.chromium) else {
            step.detail = "there is no picture of the page: the browser level did not run".into();
            steps.push(step);
            return;
        };
        let read = read_picture(picture, report.page_width, &VisionOptions::local(endpoint)).await;
        step.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        match read {
            Err(e) => {
                step.outcome = StepOutcome::Failed;
                step.detail = e.to_string();
            }
            Ok(read) => {
                let title = browser_oxide_extract::extract_metadata(&outcome.snapshot).title;
                let (snapshot, html) =
                    vision_snapshot(&read, Some(&outcome.fetch.final_url), title.as_deref());
                let chars = visible_chars(&snapshot);
                let kept_chars = visible_chars(&outcome.snapshot);
                step.visible_text_chars = Some(chars);
                step.nodes = Some(snapshot.len());
                // Text a model read from a picture replaces text the page
                // states only when it was asked for by name, or when there
                // is more of it.
                if keep_always || chars > kept_chars {
                    step.outcome = StepOutcome::Used;
                    step.detail = format!(
                        "{} line(s) read from the picture, {} box(es) not read",
                        read.lines.len(),
                        read.unread
                    );
                    for earlier in steps.iter_mut() {
                        if earlier.outcome == StepOutcome::Used {
                            earlier.outcome = StepOutcome::Superseded;
                        }
                    }
                    outcome.snapshot = snapshot;
                    outcome.html = html;
                    outcome.level = Level::Vision;
                } else {
                    step.outcome = StepOutcome::NoGain;
                    step.detail = format!(
                        "the picture gave {chars} characters, no more than the {kept_chars} the \
                         page states; the page's own text was kept"
                    );
                }
                outcome.vision = Some(read);
            }
        }
        steps.push(step);
    }

    #[cfg(not(feature = "chromium"))]
    async fn chromium_step(
        &self,
        _request: &Request,
        _outcome: &mut Outcome,
        steps: &mut Vec<Step>,
        allowed: Level,
        _keep_always: bool,
    ) {
        steps.push(Step {
            level: Level::Chromium,
            outcome: if allowed < Level::Chromium {
                StepOutcome::NotAllowed
            } else {
                StepOutcome::Unavailable
            },
            detail: "this build does not include the browser backend (feature `chromium`)".into(),
            elapsed_ms: 0.0,
            visible_text_chars: None,
            nodes: None,
        });
    }

    #[cfg(feature = "chromium")]
    async fn chromium_step(
        &self,
        request: &Request,
        outcome: &mut Outcome,
        steps: &mut Vec<Step>,
        allowed: Level,
        keep_always: bool,
    ) {
        use crate::chromium::{apply_boxes, render, ChromiumError, ChromiumOptions};
        let started = Instant::now();
        let mut step = Step {
            level: Level::Chromium,
            outcome: StepOutcome::Failed,
            detail: String::new(),
            elapsed_ms: 0.0,
            visible_text_chars: None,
            nodes: None,
        };
        if allowed < Level::Chromium {
            step.outcome = StepOutcome::NotAllowed;
            step.detail = format!("the {:?} tier does not run this level", self.policy.tier);
            steps.push(step);
            return;
        }
        let options = ChromiumOptions {
            screenshot: request.screenshot
                || (cfg!(feature = "vision") && request.ocr_endpoint.is_some()),
            timeout: self.policy.script_timeout + std::time::Duration::from_secs(15),
            ..ChromiumOptions::default()
        };
        let run = render(
            &self.fetcher,
            &outcome.fetch.final_url,
            &options,
            self.policy.chromium_pages,
        )
        .await;
        step.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        match run {
            Err(e) => {
                if e == ChromiumError::NotFound {
                    step.outcome = StepOutcome::Unavailable;
                }
                step.detail = e.to_string();
            }
            Ok(run) => {
                let mut snapshot =
                    snapshot_from_html(&run.html, Some(&run.final_url), &request.snapshot);
                snapshot.source.backend = browser_oxide_snapshot::Backend::Chromium;
                let matched = apply_boxes(&mut snapshot, &run.boxes);
                let chars = visible_chars(&snapshot);
                let kept_chars = visible_chars(&outcome.snapshot);
                step.visible_text_chars = Some(chars);
                step.nodes = Some(snapshot.len());
                let report = ChromiumReport {
                    executable: run.executable.display().to_string(),
                    user_agent: run.user_agent,
                    final_url: run.final_url,
                    requests_allowed: run.requests.allowed,
                    requests_blocked: run.requests.blocked,
                    blocked: run
                        .requests
                        .blocked_listed
                        .iter()
                        .filter_map(|b| serde_json::to_value(b).ok())
                        .collect(),
                    boxes: run.boxes.len(),
                    boxes_matched: matched,
                    boxes_truncated: run.boxes_truncated,
                    page_width: run.page_width,
                    page_height: run.page_height,
                    has_screenshot: run.screenshot.is_some(),
                };
                if keep_always || chars >= kept_chars {
                    step.outcome = StepOutcome::Used;
                    step.detail = format!(
                        "the browser rendered the page; {chars} visible characters, {matched} of \
                         {} boxes placed, {} request(s) blocked by policy",
                        report.boxes, report.requests_blocked
                    );
                    for earlier in steps.iter_mut() {
                        if earlier.outcome == StepOutcome::Used {
                            earlier.outcome = StepOutcome::Superseded;
                        }
                    }
                    outcome.snapshot = snapshot;
                    outcome.html = run.html;
                    outcome.level = Level::Chromium;
                } else {
                    step.outcome = StepOutcome::NoGain;
                    step.detail = format!(
                        "the browser's document has {chars} visible characters, fewer than the \
                         {kept_chars} already read; the earlier document was kept"
                    );
                }
                outcome.screenshot = run.screenshot;
                outcome.chromium = Some(report);
            }
        }
        steps.push(step);
    }

    #[cfg(not(feature = "engine"))]
    async fn engine_step(
        &self,
        _request: &Request,
        _outcome: &mut Outcome,
        steps: &mut Vec<Step>,
        allowed: Level,
        _static_chars: usize,
    ) {
        steps.push(Step {
            level: Level::Engine,
            outcome: if allowed < Level::Engine {
                StepOutcome::NotAllowed
            } else {
                StepOutcome::Unavailable
            },
            detail: "this build does not include the engine (feature `engine`)".into(),
            elapsed_ms: 0.0,
            visible_text_chars: None,
            nodes: None,
        });
    }

    #[cfg(feature = "engine")]
    async fn engine_step(
        &self,
        request: &Request,
        outcome: &mut Outcome,
        steps: &mut Vec<Step>,
        allowed: Level,
        static_chars: usize,
    ) {
        let started = Instant::now();
        let mut step = Step {
            level: Level::Engine,
            outcome: StepOutcome::Failed,
            detail: String::new(),
            elapsed_ms: 0.0,
            visible_text_chars: None,
            nodes: None,
        };
        if allowed < Level::Engine {
            step.outcome = StepOutcome::NotAllowed;
            step.detail = format!("the {:?} tier does not run this level", self.policy.tier);
            steps.push(step);
            return;
        }
        if outcome.html.len() > self.policy.max_script_html_bytes {
            step.outcome = StepOutcome::NotAllowed;
            step.detail = format!(
                "the document is {} bytes; this tier runs scripts on at most {}",
                outcome.html.len(),
                self.policy.max_script_html_bytes
            );
            steps.push(step);
            return;
        }
        let inlined =
            crate::inline::inline_scripts(&self.fetcher, &outcome.snapshot, &request.inline).await;
        let run = crate::engine::run_scripts(
            inlined.html,
            outcome.fetch.final_url.clone(),
            self.policy.script_timeout,
            self.policy.engine_pages,
        )
        .await;
        step.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        match run {
            Err(e) => {
                step.detail = e.to_string();
            }
            Ok(run) => {
                let mut snapshot = snapshot_from_html(
                    &run.html,
                    Some(&outcome.fetch.final_url),
                    &request.snapshot,
                );
                snapshot.source.backend = browser_oxide_snapshot::Backend::Engine;
                let chars = visible_chars(&snapshot);
                step.visible_text_chars = Some(chars);
                step.nodes = Some(snapshot.len());
                let report = EngineReport {
                    scripts: inlined.scripts,
                    inline_scripts: inlined.inline_scripts,
                    fetched_script_bytes: inlined.fetched_bytes,
                    engine_ms: run.elapsed_ms,
                    heap_used_bytes: run.heap_used_bytes,
                };
                let changed = snapshot.nodes.first().map(|n| &n.fingerprint)
                    != outcome.snapshot.nodes.first().map(|n| &n.fingerprint);
                // Keep the engine's document unless scripts took text away:
                // a page that blanks itself when a request fails is better
                // read as it was served.
                if changed && chars >= static_chars {
                    step.outcome = StepOutcome::Used;
                    step.detail = format!(
                        "scripts ran; visible text went from {static_chars} to {chars} characters"
                    );
                    steps[0].outcome = StepOutcome::Superseded;
                    outcome.snapshot = snapshot;
                    outcome.html = run.html;
                    outcome.level = Level::Engine;
                } else {
                    step.outcome = StepOutcome::NoGain;
                    step.detail = if changed {
                        format!(
                            "scripts ran but visible text fell from {static_chars} to {chars} \
                             characters; the served document was kept"
                        )
                    } else {
                        "scripts ran and left the document as it was".into()
                    };
                }
                outcome.engine = Some(report);
            }
        }
        steps.push(step);
    }
}
