//! Typed edits, safe HTML output and Markdown rendering for a
//! [`DomSnapshot`](browser_oxide_snapshot::DomSnapshot).
//!
//! * [`apply`] writes a [`ChangeSet`] of typed operations to a copy of the
//!   document, refuses the ones that are unsafe or do not fit, serialises
//!   the result, parses it again and checks every applied operation against
//!   that fresh parse.
//! * [`sanitize_html`] writes a subtree as HTML through an allow list:
//!   nothing that can run, load or submit survives.
//! * [`to_markdown`] renders a subtree as Markdown, with page text escaped
//!   so it cannot add Markdown structure or raw HTML.
//!
//! The input snapshot is never changed by any of them.

mod apply;
mod markdown;
mod model;
mod sanitize;
mod util;

pub use apply::{apply, apply_with};
pub use markdown::{to_markdown, MarkdownOptions};
pub use model::{
    AppliedOp, ChangeSet, Op, Operation, PatchResult, ReasonCode, RefusedOp, Target, Verification,
};
pub use sanitize::{sanitize_html, Removed, SanitizeOptions, Sanitized};
