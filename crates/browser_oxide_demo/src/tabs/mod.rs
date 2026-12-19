//! One module per demo tab.

pub mod changes;
pub mod dom;
pub mod edit;
pub mod extract;
pub mod fetch;
pub mod levels;
pub mod query;
pub mod structure;
pub mod validate;

use std::sync::Arc;
use std::time::Instant;

use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::Serialize;

use crate::{ApiError, AppState, Doc};

/// The loaded document with this id, or a 404 answer.
pub fn find_doc(state: &AppState, id: &str) -> Result<Arc<Doc>, ApiError> {
    state
        .doc(id)
        .ok_or_else(|| ApiError::not_found("the document"))
}

/// Run a library call and report how long it took, in milliseconds.
pub fn timed<T>(call: impl FnOnce() -> T) -> (T, f64) {
    let started = Instant::now();
    let value = call();
    (value, started.elapsed().as_secs_f64() * 1000.0)
}

/// A node as the front end lists it.
#[derive(Serialize)]
pub struct NodeView<'a> {
    pub index: u32,
    pub id: &'a str,
    pub kind: NodeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ns: Option<&'a str>,
    pub attrs: Vec<(&'a str, String)>,
    /// Text of a text or comment node, shortened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub child_count: usize,
    pub path: &'a str,
}

/// At most `max` characters, with an ellipsis when cut.
pub fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        None => text.to_string(),
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}

pub fn node_view(snapshot: &DomSnapshot, index: u32) -> Option<NodeView<'_>> {
    let node = snapshot.node(index)?;
    Some(NodeView {
        index,
        id: &node.id,
        kind: node.kind,
        tag: node.tag.as_deref(),
        ns: node.ns.as_deref(),
        attrs: node
            .attrs
            .iter()
            .map(|a| (a.name.as_str(), shorten(&a.value, 200)))
            .collect(),
        text: node.text.as_deref().map(|t| shorten(t, 200)),
        child_count: node.children.len(),
        path: &node.path,
    })
}

#[cfg(test)]
mod tests {
    use super::shorten;

    #[test]
    fn shorten_counts_characters_not_bytes() {
        assert_eq!(shorten("héllo", 10), "héllo");
        assert_eq!(shorten("héllo", 2), "hé…");
        assert_eq!(shorten("日本語テキスト", 3), "日本語…");
        assert_eq!(shorten("", 3), "");
    }
}
