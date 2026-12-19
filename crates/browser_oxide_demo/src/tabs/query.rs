//! "Query" tab: CSS selectors over the snapshot.
//!
//! Library calls: `DomSnapshot::query_all`, `DomSnapshot::text_content`.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Path, State};
use axum::Json;
use browser_oxide_snapshot::QueryError;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{node_view, shorten};
use crate::{ApiError, AppState};

/// Most matches listed in one answer; the count is always the full count.
const MAX_LISTED: usize = 500;

#[derive(Deserialize)]
pub struct QueryRequest {
    selector: String,
}

/// `POST /api/doc/{id}/query {selector}`
pub async fn query(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<QueryRequest>,
) -> Result<Json<Value>, ApiError> {
    let doc = state
        .doc(&id)
        .ok_or_else(|| ApiError::not_found("the document"))?;
    let selector = request.selector.trim();
    if selector.is_empty() {
        return Err(ApiError::bad_request(
            "invalid_selector",
            "enter a selector",
        ));
    }
    let snapshot = &doc.snapshot;
    let started = Instant::now();
    let hits = snapshot.query_all(selector).map_err(|e| match e {
        QueryError::InvalidSelector(message) => ApiError::bad_request("invalid_selector", message),
    })?;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    let matches: Vec<Value> = hits
        .iter()
        .take(MAX_LISTED)
        .filter_map(|index| {
            let view = node_view(snapshot, *index)?;
            let text = snapshot.text_content(*index);
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            Some(json!({ "node": view, "text": shorten(&text, 300) }))
        })
        .collect();
    Ok(Json(json!({
        "selector": selector,
        "count": hits.len(),
        "listed": matches.len(),
        "elapsed_ms": elapsed_ms,
        "matches": matches,
    })))
}
