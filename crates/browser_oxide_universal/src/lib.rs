//! The resource-adaptive document pipeline.
//!
//! A page is read at the cheapest level that reads it fully:
//!
//! 1. **Static** — the polite fetcher and the HTML parser. Always runs.
//! 2. **Engine** — the BrowserOxide engine runs the page's scripts
//!    (feature `engine`).
//! 3. **Chromium** — an installed Chrome or Edge, for pages the engine
//!    cannot run and for real geometry (feature `chromium`).
//! 4. **Vision** — a picture of the page read by the host's OCR service
//!    (feature `vision`).
//!
//! A build without a level reports it as unavailable rather than
//! pretending.
//!
//! [`assess`] decides from the static read whether a higher level is
//! needed and says why; [`DeviceTier`] bounds what the device may run;
//! [`Pipeline::read`] does the work and reports every step it took.
//!
//! Every network request, at every level, is made by
//! [`browser_oxide_fetch::Fetcher`]: one identity, one robots.txt policy,
//! one rate limit, one address guard.

mod assess;
#[cfg(feature = "chromium")]
mod chromium;
#[cfg(feature = "engine")]
mod engine;
mod inline;
mod pipeline;
mod tier;
#[cfg(feature = "vision")]
mod vision;

pub use assess::{assess, Assessment, Signal};
#[cfg(feature = "chromium")]
pub use chromium::{
    apply_boxes, find_browser, render, Blocked, ChromiumError, ChromiumOptions, ChromiumRun,
    MeasuredBox, RequestLog,
};
#[cfg(feature = "engine")]
pub use engine::{run_scripts, EngineError, EngineRun};
pub use inline::{
    inline_scripts, InlineOptions, Inlined, ScriptOutcome, ScriptRecord, INLINED_FROM,
};
pub use pipeline::{
    available_levels, ChromiumReport, EngineReport, Outcome, Pipeline, PipelineError, Request,
    Step, StepOutcome,
};
pub use tier::{installed_memory_gb, DeviceTier, Level, TierPolicy};
#[cfg(feature = "vision")]
pub use vision::{
    read_picture, vision_snapshot, VisionError, VisionLine, VisionOptions, VisionRead,
};
