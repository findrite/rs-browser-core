//! The Universal Structure document, draft 0.1.
//!
//! Field names are camelCase on the wire and every document carries
//! `schemaVersion`. The shape follows the office `DocumentSnapshot`
//! (`schemaVersion`, `engineVersion`, `documentId`, `format`, a flat `nodes`
//! list with `source`, `semantics` and `props`, and `coverage`), with the
//! web-specific parts added: `source` of the document, `readingOrder` and
//! per-node `bbox`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Version of the draft. It is a draft: the schema is for review and may
/// change without notice until it is agreed.
pub const SCHEMA_VERSION: &str = "0.1-draft";

/// Version of the code that builds the document.
pub const ENGINE_VERSION: &str = concat!("browser-oxide-structure/", env!("CARGO_PKG_VERSION"));

fn is_false(b: &bool) -> bool {
    !*b
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    Document,
    /// A landmark or sectioning element; `semantics.role` says which.
    Section,
    Heading,
    Paragraph,
    /// Text that sits directly in a generic container (`div`, `span`…).
    Text,
    List,
    ListItem,
    Table,
    TableRow,
    TableCell,
    Caption,
    Figure,
    Image,
    Link,
    Blockquote,
    /// Preformatted text.
    Code,
    Separator,
    Form,
    Control,
    /// Audio or video.
    Media,
    /// An embedded document or plug-in (`iframe`, `embed`, `object`).
    Frame,
}

impl NodeKind {
    /// Kinds that only group other nodes and never carry text of their own.
    pub fn is_structural(self) -> bool {
        matches!(
            self,
            NodeKind::Document | NodeKind::List | NodeKind::Table | NodeKind::TableRow
        )
    }
}

/// Where a node lives in the source document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    /// Always `dom` for a web document; a frame path once frames are read.
    pub part: String,
    /// Path of the element from the document root, for example
    /// `/html[1]/body[1]/main[1]/p[2]`. Valid for this revision only.
    pub locator: String,
    /// The element's `id` attribute, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_id: Option<String>,
    /// False when several elements of the document share `nativeId`.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub native_id_unique: bool,
    /// Hash of the element and everything under it.
    pub fingerprint: String,
    /// Index of the element in the DOM snapshot the document was built from.
    pub snapshot_index: u32,
}

/// The semantics the page itself states for a node. Nothing here is guessed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Semantics {
    /// Landmark or ARIA role: `main`, `navigation`, `banner`, `columnHeader`…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Heading level, 1 to 6 (or the `aria-level` given).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// How the level is stated: `tag` or `ariaLevel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// True for an image with an empty `alt` or `role=presentation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decorative: Option<bool>,
    /// Accessible name stated by `aria-label`, or a control's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// True for an ordered list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordered: Option<bool>,
    /// True for a row inside `thead` or a row made only of header cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_row: Option<bool>,
    /// Absolute `http`/`https` target of a link, image or frame. Other
    /// schemes are never copied here; `props.hrefScheme` names them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_target: Option<String>,
}

/// A box in CSS pixels from the top-left of the document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Backend that measured it: `chromium` boxes come from a real layout,
    /// `engine` boxes are approximations.
    pub from: String,
    /// 1.0 for a real layout, lower for an approximation.
    pub confidence: f32,
}

/// One node of the structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    /// Stable id: the id of the DOM snapshot node it was read from.
    pub id: String,
    pub kind: NodeKind,
    pub source: SourceRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    /// Text of the node without the text of its block children. Long text
    /// is cut; `textLength` is the full length in UTF-16 code units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_length: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub text_cut: bool,
    #[serde(default)]
    pub semantics: Semantics,
    /// Other stated properties: `tag`, `colspan`, `rowspan`, `scope`,
    /// `start`, `type`, `required`, `hrefScheme`…
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub props: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<Bounds>,
}

/// Where the document came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `static`, `engine`, `chromium` or `vision`.
    pub backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
}

/// Document-level metadata the page states.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}

/// Something the structure does not cover, said out loud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageGap {
    pub area: String,
    pub detail: String,
}

/// The Universal Structure document for one revision of a web page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniversalDocument {
    pub schema_version: String,
    pub engine_version: String,
    /// Stable for a URL; derived from the content when there is no URL.
    pub document_id: String,
    /// Always `html`.
    pub format: String,
    pub source: DocumentSource,
    /// Fingerprint of the whole DOM the structure was read from.
    pub content_hash: String,
    /// Counts edits applied by the host; a freshly read document is 0.
    pub revision: u64,
    /// Set by a host that lays the revision out; null otherwise.
    pub layout_revision: Option<u64>,
    pub metadata: Metadata,
    pub roots: Vec<String>,
    /// Every node, parents before children, in document order.
    pub nodes: Vec<Node>,
    /// Ids of the nodes that carry content (text, images, controls, media),
    /// in the order of the source. A layout backend may reorder this.
    pub reading_order: Vec<String>,
    pub coverage: Vec<CoverageGap>,
}

impl UniversalDocument {
    /// Find a node by id.
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Check the document against its own rules: unique ids, parents and
    /// children that agree, parents listed before children, roots and
    /// reading order that point at real nodes. Returns every problem found.
    pub fn check(&self) -> Vec<String> {
        use std::collections::HashMap;
        let mut problems = Vec::new();
        let mut position: HashMap<&str, usize> = HashMap::with_capacity(self.nodes.len());
        for (i, node) in self.nodes.iter().enumerate() {
            if position.insert(node.id.as_str(), i).is_some() {
                problems.push(format!("id {} is used more than once", node.id));
            }
        }
        for (i, node) in self.nodes.iter().enumerate() {
            match &node.parent {
                None => {
                    if !self.roots.contains(&node.id) {
                        problems.push(format!("{} has no parent and is not a root", node.id));
                    }
                }
                Some(parent) => match position.get(parent.as_str()) {
                    None => problems.push(format!("{} names a missing parent", node.id)),
                    Some(p) if *p >= i => {
                        problems.push(format!("{} is listed before its parent", node.id));
                    }
                    Some(p) => {
                        if !self.nodes[*p].children.contains(&node.id) {
                            problems
                                .push(format!("{} is not among its parent's children", node.id));
                        }
                    }
                },
            }
            for child in &node.children {
                match position.get(child.as_str()) {
                    None => problems.push(format!("{} names a missing child", node.id)),
                    Some(c) => {
                        if self.nodes[*c].parent.as_deref() != Some(node.id.as_str()) {
                            problems.push(format!("{child} does not name {} as parent", node.id));
                        }
                    }
                }
            }
            if node.kind.is_structural() && node.text.is_some() {
                problems.push(format!("{} is structural but carries text", node.id));
            }
            if let Some(level) = node.semantics.level {
                if level == 0 {
                    problems.push(format!("{} has heading level 0", node.id));
                }
            }
        }
        for id in self.roots.iter().chain(&self.reading_order) {
            if !position.contains_key(id.as_str()) {
                problems.push(format!("{id} is referenced but is not a node"));
            }
        }
        problems
    }
}
