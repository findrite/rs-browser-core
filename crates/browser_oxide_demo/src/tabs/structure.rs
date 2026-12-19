//! The Structure tab.
//!
//! Library calls: `browser_oxide_structure::build_structure` and
//! `UniversalDocument::check`.
//!
//! The handlers time the call, count nodes by kind and cut the node list
//! to a listable size. The download is the document exactly as built.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use browser_oxide_structure::{build_structure, StructureOptions};
use serde_json::{json, Value};

use super::{find_doc, shorten, timed};
use crate::{ApiError, AppState};

/// Most nodes listed in one answer.
const MAX_NODES: usize = 2000;
/// Most characters of one node's text sent.
const MAX_NODE_TEXT: usize = 200;

/// `GET /api/doc/{id}/structure`
pub async fn structure(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let (document, elapsed_ms) =
        timed(|| build_structure(&doc.snapshot, &StructureOptions::default()));
    let (problems, check_ms) = timed(|| document.check());

    // Counts by kind, most frequent first. Nodes are listed parents first,
    // so one pass also gives every node its depth.
    let mut kinds: Vec<(String, usize)> = Vec::new();
    let mut depths: HashMap<&str, usize> = HashMap::with_capacity(document.nodes.len());
    let mut nodes = Vec::new();
    for node in &document.nodes {
        let kind = serde_json::to_value(node.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        match kinds.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((kind.clone(), 1)),
        }
        let depth = node
            .parent
            .as_deref()
            .and_then(|p| depths.get(p))
            .map_or(0, |d| d + 1);
        depths.insert(node.id.as_str(), depth);
        if nodes.len() < MAX_NODES {
            nodes.push(json!({
                "id": node.id,
                "kind": kind,
                "depth": depth,
                "text": node.text.as_deref().map(|t| shorten(t, MAX_NODE_TEXT)),
                "text_length": node.text_length,
                "semantics": node.semantics,
                "props": node.props,
                "locator": node.source.locator,
                "bbox": node.bbox,
            }));
        }
    }
    kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    Ok(Json(json!({
        "schema_version": document.schema_version,
        "engine_version": document.engine_version,
        "document_id": document.document_id,
        "format": document.format,
        "source": document.source,
        "content_hash": document.content_hash,
        "metadata": document.metadata,
        "node_count": document.nodes.len(),
        "listed": nodes.len(),
        "kinds": kinds,
        "reading_order_count": document.reading_order.len(),
        "coverage": document.coverage,
        "problems": problems,
        "nodes": nodes,
        "elapsed_ms": elapsed_ms,
        "check_ms": check_ms,
    })))
}

/// `GET /api/doc/{id}/structure.json`: the whole Universal Structure
/// document, as a file.
pub async fn structure_json(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let doc = find_doc(&state, &id)?;
    let document = build_structure(&doc.snapshot, &StructureOptions::default());
    let body = serde_json::to_vec_pretty(&document).map_err(|e| {
        ApiError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "serialise_failed",
            e.to_string(),
        )
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"universal-structure.json\"",
            ),
        ],
        body,
    )
        .into_response())
}
