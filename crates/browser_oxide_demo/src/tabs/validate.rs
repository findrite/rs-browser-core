//! The Validate tab.
//!
//! Library call: `browser_oxide_validate::validate`.
//!
//! The handler times the call and cuts the findings list to a listable
//! size; the summary always covers every finding.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;
use serde_json::{json, Value};

use super::{find_doc, timed};
use crate::{ApiError, AppState};

/// Most findings listed in one answer.
const MAX_FINDINGS: usize = 1000;

/// `GET /api/doc/{id}/validate`
pub async fn validate(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let (report, elapsed_ms) = timed(|| browser_oxide_validate::validate(&doc.snapshot));
    let total = report.findings.len();
    Ok(Json(json!({
        "schema_version": report.schema_version,
        "engine_version": report.engine_version,
        "rules": report.rules,
        "summary": report.summary,
        "findings_total": total,
        "listed": total.min(MAX_FINDINGS),
        "findings": &report.findings[..total.min(MAX_FINDINGS)],
        "elapsed_ms": elapsed_ms,
    })))
}
