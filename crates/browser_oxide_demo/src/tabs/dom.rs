//! "DOM Tree" tab: walk the snapshot one level at a time.
//!
//! Library calls: `DomSnapshot::node`, `DomSnapshot::text_content`,
//! `DomSnapshot::outer_html`, `DomSnapshot::depth`.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{node_view, shorten};
use crate::{ApiError, AppState};

/// Longest text or HTML sent for one node.
const DETAIL_CHARS: usize = 20_000;
/// Most children listed in one answer.
const PAGE: usize = 500;

#[derive(Deserialize)]
pub struct ChildrenQuery {
    #[serde(default)]
    parent: u32,
    #[serde(default)]
    offset: usize,
}

/// `GET /api/doc/{id}/nodes?parent=N&offset=K`
pub async fn children(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<ChildrenQuery>,
) -> Result<Json<Value>, ApiError> {
    let doc = state
        .doc(&id)
        .ok_or_else(|| ApiError::not_found("the document"))?;
    let snapshot = &doc.snapshot;
    let parent = snapshot
        .node(query.parent)
        .ok_or_else(|| ApiError::not_found("the node"))?;
    let children: Vec<_> = parent
        .children
        .iter()
        .skip(query.offset)
        .take(PAGE)
        .filter_map(|c| node_view(snapshot, *c))
        .collect();
    Ok(Json(json!({
        "parent": node_view(snapshot, query.parent),
        "offset": query.offset,
        "total": parent.children.len(),
        "children": children,
    })))
}

/// `GET /api/doc/{id}/node/{index}`
pub async fn node(
    State(state): State<Arc<AppState>>,
    Path((id, index)): Path<(String, u32)>,
) -> Result<Json<Value>, ApiError> {
    let doc = state
        .doc(&id)
        .ok_or_else(|| ApiError::not_found("the document"))?;
    let snapshot = &doc.snapshot;
    let node = snapshot
        .node(index)
        .ok_or_else(|| ApiError::not_found("the node"))?;
    let text = snapshot.text_content(index);
    let html = snapshot.outer_html(index);
    Ok(Json(json!({
        "node": node_view(snapshot, index),
        "attrs": node.attrs,
        "fingerprint": node.fingerprint,
        "depth": snapshot.depth(index),
        "parent": node.parent,
        "descendants": snapshot.descendants(index).len(),
        "text_chars": text.chars().count(),
        "text": shorten(&text, DETAIL_CHARS),
        "html_chars": html.chars().count(),
        "html": shorten(&html, DETAIL_CHARS),
    })))
}
