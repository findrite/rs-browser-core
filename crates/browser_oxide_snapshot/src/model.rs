//! The snapshot data model.

use serde::{Deserialize, Serialize};

/// Version of the snapshot format. Bump on any breaking change.
pub const SNAPSHOT_VERSION: &str = "0.1";

/// Which backend produced a snapshot (or one value inside it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    /// Level 1: HTTP fetch and HTML parser, no scripts run.
    Static,
    /// Level 2: the BrowserOxide engine.
    Engine,
    /// Level 3: Chromium over the DevTools protocol.
    Chromium,
    /// Level 4: OCR or a vision model.
    Vision,
}

/// Where the document came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// The document URL after redirects, when there is one.
    pub url: Option<String>,
    pub backend: Backend,
    /// Frame path for a document inside an iframe; `None` for the top frame.
    pub frame: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Document,
    Doctype,
    Element,
    Text,
    Comment,
    /// A shadow root, listed as the first child of its host element.
    ShadowRoot,
    /// A document fragment (for example `<template>` contents).
    Fragment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attr {
    pub name: String,
    pub value: String,
}

/// A box in CSS pixels, relative to the top-left of the document.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The backend that measured it. Only Chromium boxes come from a real
    /// layout; engine boxes are approximations.
    pub from: Backend,
}

/// One node. Nodes live in [`DomSnapshot::nodes`] in document order and
/// refer to each other by index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapNode {
    /// Stable id derived from [`SnapNode::path`]: the same node of the same
    /// document gets the same id on every run and on every backend.
    pub id: String,
    pub kind: NodeKind,
    /// Lower-case local name for elements; doctype name for a doctype.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tag: Option<String>,
    /// Namespace for elements outside HTML (`svg`, `mathml`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ns: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub attrs: Vec<Attr>,
    /// Character data of a text or comment node.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub parent: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub children: Vec<u32>,
    /// Source locator: a path from the document root such as
    /// `/html[1]/body[1]/div[2]/p[1]` or `/html[1]/body[1]/text()[3]`.
    /// The index counts same-named siblings, starting at 1. Past about 2,000
    /// characters the path is anchored on the parent's id instead of the
    /// root: `#n0123456789abcdef/div[1]`.
    pub path: String,
    /// Hash of this node and everything under it (name, attributes, text).
    /// Two snapshots share a fingerprint exactly when the subtree is equal.
    pub fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bbox: Option<BBox>,
}

/// A whole document. `nodes[0]` is always the document node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomSnapshot {
    pub version: String,
    pub source: Source,
    pub nodes: Vec<SnapNode>,
    /// True when the document had more nodes than the builder's limit and
    /// the rest were left out.
    #[serde(default)]
    pub truncated: bool,
}

/// Counts for a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotStats {
    pub nodes: usize,
    pub elements: usize,
    pub text_nodes: usize,
    pub comments: usize,
    pub max_depth: usize,
    pub text_chars: usize,
    /// Element counts by tag, most frequent first, ties by name.
    pub tags: Vec<(String, usize)>,
    pub truncated: bool,
}

impl DomSnapshot {
    pub const ROOT: u32 = 0;

    pub fn node(&self, index: u32) -> Option<&SnapNode> {
        self.nodes.get(index as usize)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Index of the node with this stable id.
    pub fn index_of(&self, id: &str) -> Option<u32> {
        self.nodes.iter().position(|n| n.id == id).map(|i| i as u32)
    }

    /// Value of an attribute (names are compared without case).
    pub fn attr(&self, index: u32, name: &str) -> Option<&str> {
        self.node(index)?
            .attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| a.value.as_str())
    }

    /// Number of ancestors of a node.
    pub fn depth(&self, index: u32) -> usize {
        let mut depth = 0;
        let mut current = self.node(index).and_then(|n| n.parent);
        while let Some(p) = current {
            depth += 1;
            current = self.node(p).and_then(|n| n.parent);
        }
        depth
    }

    /// All text under a node, in document order, exactly as in the source
    /// (no whitespace changes). Comments are left out.
    pub fn text_content(&self, index: u32) -> String {
        let mut out = String::new();
        let mut stack = vec![index];
        while let Some(i) = stack.pop() {
            let Some(node) = self.node(i) else { continue };
            if node.kind == NodeKind::Text {
                if let Some(t) = &node.text {
                    out.push_str(t);
                }
            }
            stack.extend(node.children.iter().rev());
        }
        out
    }

    /// Indexes of a node's descendants in document order.
    pub fn descendants(&self, index: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack: Vec<u32> = self
            .node(index)
            .map(|n| n.children.iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(i) = stack.pop() {
            out.push(i);
            if let Some(node) = self.node(i) {
                stack.extend(node.children.iter().rev());
            }
        }
        out
    }

    pub fn stats(&self) -> SnapshotStats {
        let mut elements = 0;
        let mut text_nodes = 0;
        let mut comments = 0;
        let mut text_chars = 0;
        let mut tags: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        // Nodes are stored parent-first, so one pass gives every depth.
        let mut depths = vec![0usize; self.nodes.len()];
        let mut max_depth = 0;
        for (i, node) in self.nodes.iter().enumerate() {
            if let Some(p) = node.parent {
                depths[i] = depths.get(p as usize).copied().unwrap_or(0) + 1;
                max_depth = max_depth.max(depths[i]);
            }
            match node.kind {
                NodeKind::Element => {
                    elements += 1;
                    if let Some(tag) = &node.tag {
                        *tags.entry(tag.as_str()).or_default() += 1;
                    }
                }
                NodeKind::Text => {
                    text_nodes += 1;
                    text_chars += node.text.as_deref().map_or(0, |t| t.chars().count());
                }
                NodeKind::Comment => comments += 1,
                _ => {}
            }
        }
        let mut tags: Vec<(String, usize)> =
            tags.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        SnapshotStats {
            nodes: self.nodes.len(),
            elements,
            text_nodes,
            comments,
            max_depth,
            text_chars,
            tags,
            truncated: self.truncated,
        }
    }
}
