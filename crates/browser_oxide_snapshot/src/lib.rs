//! Backend-neutral DOM snapshot.
//!
//! Every backend (static fetch, the BrowserOxide engine, Chromium, vision)
//! produces one [`DomSnapshot`]; extraction, structure detection and
//! validation read only that type, so they behave the same at every level.
//!
//! This crate has no JavaScript engine, no network and no native code. It
//! compiles the engine's own HTML parser, DOM arena and selector matcher
//! from their source files (the `#[path]` modules below) instead of copying
//! them, so the static path and the engine parse HTML identically while the
//! static path stays free of V8, Skia and BoringSSL.

#[path = "../../browser_oxide/src/css_parser/mod.rs"]
pub mod css_parser;
#[path = "../../browser_oxide/src/css_selectors/mod.rs"]
pub mod css_selectors;
#[path = "../../browser_oxide/src/dom/mod.rs"]
pub mod dom;
#[path = "../../browser_oxide/src/html_parser/mod.rs"]
pub mod html_parser;

mod build;
mod hash;
mod model;
mod query;
mod serialize;

pub use build::{snapshot_from_dom, snapshot_from_html, SnapshotOptions};
pub use model::{
    Attr, BBox, Backend, DomSnapshot, NodeKind, SnapNode, SnapshotStats, Source, SNAPSHOT_VERSION,
};
pub use query::{ElementRef, QueryError};
