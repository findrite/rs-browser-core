//! The Edit and Export tabs.
//!
//! Library calls: `browser_oxide_edit::{apply, to_markdown, sanitize_html}`.
//!
//! An edit never changes the loaded document: the patched result is stored
//! as a new document. Exports are sent as text; the page shows them as
//! text and never inserts them as markup.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::Json;
use browser_oxide_edit::{ChangeSet, MarkdownOptions, SanitizeOptions};
use browser_oxide_snapshot::DomSnapshot;
use serde::Deserialize;
use serde_json::{json, Value};

use super::fetch::doc_json;
use super::{find_doc, shorten, timed};
use crate::{ApiError, AppState, Doc};

/// Most operations accepted in one request.
const MAX_OPERATIONS: usize = 100;
/// Most characters of exported text sent in one answer.
const MAX_EXPORT_CHARS: usize = 200_000;

/// `POST /api/doc/{id}/edit {operations, base_fingerprint?}`
pub async fn edit(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let mut changes: ChangeSet = serde_json::from_value(body)
        .map_err(|e| ApiError::bad_request("invalid_operations", e.to_string()))?;
    if changes.operations.is_empty() {
        return Err(ApiError::bad_request(
            "no_operations",
            "the request has no operations",
        ));
    }
    if changes.operations.len() > MAX_OPERATIONS {
        return Err(ApiError::bad_request(
            "too_many_operations",
            format!("at most {MAX_OPERATIONS} operations in one request"),
        ));
    }
    if changes.base_fingerprint.is_none() {
        changes.base_fingerprint = doc.snapshot.nodes.first().map(|n| n.fingerprint.clone());
    }

    let (result, elapsed_ms) = timed(|| browser_oxide_edit::apply(&doc.snapshot, &changes));
    let all_verified = result.all_verified();
    let applied = serde_json::to_value(&result.applied).unwrap_or(Value::Null);
    let refused = serde_json::to_value(&result.refused).unwrap_or(Value::Null);
    let verified = serde_json::to_value(&result.verified).unwrap_or(Value::Null);
    // Nothing applied: there is no new document to keep.
    let new_doc = if result.applied.is_empty() {
        Value::Null
    } else {
        let stored = state.store(Doc {
            id: state.new_id(),
            html: result.html,
            snapshot: result.snapshot,
            encoding: "UTF-8".into(),
            parse_ms: 0.0,
            snapshot_ms: 0.0,
        });
        doc_json(&stored)
    };
    Ok(Json(json!({
        "base": id,
        "applied": applied,
        "refused": refused,
        "verified": verified,
        "all_verified": all_verified,
        "new_doc": new_doc,
        "elapsed_ms": elapsed_ms,
    })))
}

fn cut(text: &str) -> Value {
    let chars = text.chars().count();
    json!({
        "text": shorten(text, MAX_EXPORT_CHARS),
        "chars": chars,
        "cut": chars > MAX_EXPORT_CHARS,
    })
}

#[derive(Deserialize)]
pub struct MarkdownQuery {
    #[serde(default)]
    main: bool,
}

/// `GET /api/doc/{id}/markdown?main=true|false`
pub async fn markdown(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<MarkdownQuery>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let options = MarkdownOptions {
        main_content_only: query.main,
        ..MarkdownOptions::default()
    };
    let (text, elapsed_ms) =
        timed(|| browser_oxide_edit::to_markdown(&doc.snapshot, DomSnapshot::ROOT, &options));
    Ok(Json(json!({
        "markdown": cut(&text),
        "main_content_only": query.main,
        "elapsed_ms": elapsed_ms,
    })))
}

/// `GET /api/doc/{id}/sanitized`
pub async fn sanitized(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let (result, elapsed_ms) = timed(|| {
        browser_oxide_edit::sanitize_html(
            &doc.snapshot,
            DomSnapshot::ROOT,
            &SanitizeOptions::default(),
        )
    });
    let removed_total: usize = result.removed.iter().map(|r| r.count).sum();
    Ok(Json(json!({
        "html": cut(&result.html),
        "removed": result.removed,
        "removed_total": removed_total,
        "elapsed_ms": elapsed_ms,
    })))
}
