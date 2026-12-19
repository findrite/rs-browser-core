//! The Universal Structure document of a web page (draft 0.1).
//!
//! [`build_structure`] reads a [`browser_oxide_snapshot::DomSnapshot`] and
//! returns a [`UniversalDocument`]: a flat list of typed nodes (sections,
//! headings, paragraphs, lists, tables, images, links, forms…) with the
//! semantics the page states, each tied to the DOM node it came from.
//!
//! The JSON shape follows the office `DocumentSnapshot` so one consumer can
//! read both. It is a draft for review; `schema/` holds its JSON Schema.
//!
//! Nothing is guessed: a node says what the markup says. What the structure
//! cannot know at this level is listed in `coverage`.

mod build;
mod model;

pub use build::{build_structure, StructureOptions};
pub use model::{
    Bounds, CoverageGap, DocumentSource, Metadata, Node, NodeKind, Semantics, SourceRef,
    UniversalDocument, ENGINE_VERSION, SCHEMA_VERSION,
};

/// The JSON Schema of the draft, as shipped in `schema/`.
pub const JSON_SCHEMA: &str = include_str!("../schema/universal-structure-0.1-draft.schema.json");
