//! The edit contracts: what is asked for and what became of it.

use browser_oxide_snapshot::DomSnapshot;
use serde::{Deserialize, Serialize};

/// Edits to make to one document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangeSet {
    /// Fingerprint of the document node the edits were written against.
    /// When it is given and the document no longer has it, every operation
    /// is refused as stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_fingerprint: Option<String>,
    pub operations: Vec<Operation>,
}

/// The node an operation is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Stable id of the node in the snapshot the edits were written against.
    pub id: String,
    /// Fingerprint the node had in that snapshot. When given, the operation
    /// is refused if the node's fingerprint differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// One edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
    pub target: Target,
    pub op: Op,
}

/// What to do to the target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Op {
    SetAttribute {
        name: String,
        value: String,
    },
    RemoveAttribute {
        name: String,
    },
    /// Replace the children of an element with one text node, or the data
    /// of a text node.
    SetText {
        text: String,
    },
    RemoveNode,
    /// Alternative text of an `img`, `area` or `input type=image`.
    SetAlt {
        text: String,
    },
    /// Language of the target element, or of `<html>` when the target is
    /// the document node.
    SetLang {
        lang: String,
    },
    /// Text of the document's `<title>`, created in `<head>` when missing.
    /// The target only has to exist.
    SetTitle {
        text: String,
    },
}

impl Op {
    /// The wire name of the operation kind.
    pub fn kind(&self) -> &'static str {
        match self {
            Op::SetAttribute { .. } => "set_attribute",
            Op::RemoveAttribute { .. } => "remove_attribute",
            Op::SetText { .. } => "set_text",
            Op::RemoveNode => "remove_node",
            Op::SetAlt { .. } => "set_alt",
            Op::SetLang { .. } => "set_lang",
            Op::SetTitle { .. } => "set_title",
        }
    }
}

/// Why an operation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    /// The document is not the one the change set was written against.
    Stale,
    UnknownTarget,
    FingerprintMismatch,
    /// An earlier operation of the same change set removed the target.
    TargetRemoved,
    /// The operation does not apply to this kind of node.
    WrongTarget,
    InvalidAttributeName,
    /// `on*` attributes run script.
    EventHandler,
    /// The attribute can load or run content (`srcdoc`, `http-equiv`, a
    /// `style` that fetches or evaluates).
    UnsafeAttribute,
    /// The URL does not use `http`, `https`, `mailto` or `tel` and is not
    /// a relative reference.
    UnsafeUrl,
    /// The document, `html`, `head` and `body` nodes cannot be removed.
    ProtectedNode,
    /// The text of `script`, `style` and other raw-text elements is not
    /// written.
    RawTextElement,
    /// The target is a `script` or `style` element or inside one.
    InsideScriptOrStyle,
    /// The target is inside a shadow root, which is not serialised.
    NotSerialised,
    InvalidLang,
    /// The value contains a character that cannot be written.
    InvalidValue,
}

/// An operation that was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedOp {
    /// Position of the operation in the change set.
    pub index: usize,
    pub kind: String,
    /// Id of the target, as given.
    pub target: String,
    /// The value before the edit: the attribute value, the text, or for a
    /// removed node its HTML (cut at 2,000 characters). `None` when there
    /// was nothing.
    pub before: Option<String>,
    /// The value after the edit; `None` when it is gone.
    pub after: Option<String>,
}

/// An operation that was not written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedOp {
    pub index: usize,
    pub kind: String,
    pub target: String,
    pub reason_code: ReasonCode,
    pub reason: String,
}

/// What a fresh parse of the result shows for one applied operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub index: usize,
    /// True when the fresh parse holds what the edit wrote. False when the
    /// HTML parser moved or changed it.
    pub ok: bool,
    pub detail: String,
}

/// The outcome of [`apply`](crate::apply).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatchResult {
    pub applied: Vec<AppliedOp>,
    pub refused: Vec<RefusedOp>,
    /// The edited document as HTML.
    pub html: String,
    /// A fresh parse of `html`. Node ids are derived from paths, so nodes
    /// after a removed one have new ids here.
    pub snapshot: DomSnapshot,
    /// One entry per applied operation, in the same order.
    pub verified: Vec<Verification>,
}

impl PatchResult {
    /// True when every applied operation was found in the fresh parse.
    pub fn all_verified(&self) -> bool {
        self.verified.iter().all(|v| v.ok)
    }
}
