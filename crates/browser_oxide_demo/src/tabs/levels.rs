//! The Levels tab: read a page through the resource-adaptive pipeline.
//!
//! Library calls: `browser_oxide_universal::{Pipeline::read, DeviceTier,
//! available_levels, installed_memory_gb}`.
//!
//! The handler chooses nothing: the pipeline decides the level, and the
//! answer lists every step it took with the reasons it gave.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use browser_oxide_universal::{
    available_levels, installed_memory_gb, DeviceTier, Level, Pipeline, PipelineError, Request,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::fetch::doc_json;
use super::find_doc;
use crate::{ApiError, AppState, Doc};

/// Most boxes sent for the overlay.
const MAX_BOXES: usize = 3000;

#[derive(Deserialize)]
pub struct ReadRequest {
    url: String,
    /// `static`, `engine`, `chromium`, `vision`, or absent for automatic.
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    geometry: bool,
    #[serde(default)]
    screenshot: bool,
    /// `gb4`, `gb8`, `gb16`, `gb32`, or absent for this machine.
    #[serde(default)]
    tier: Option<String>,
}

fn tier_from(name: Option<&str>) -> Result<DeviceTier, ApiError> {
    Ok(match name {
        None | Some("") | Some("auto") => DeviceTier::detect(),
        Some("gb4") => DeviceTier::Gb4,
        Some("gb8") => DeviceTier::Gb8,
        Some("gb16") => DeviceTier::Gb16,
        Some("gb32") => DeviceTier::Gb32,
        Some(other) => {
            return Err(ApiError::bad_request(
                "invalid_tier",
                format!("'{other}' is not gb4, gb8, gb16 or gb32"),
            ))
        }
    })
}

fn level_from(name: Option<&str>) -> Result<Option<Level>, ApiError> {
    Ok(match name {
        None | Some("") | Some("auto") => None,
        Some("static") => Some(Level::Static),
        Some("engine") => Some(Level::Engine),
        Some("chromium") => Some(Level::Chromium),
        Some("vision") => Some(Level::Vision),
        Some(other) => {
            return Err(ApiError::bad_request(
                "invalid_level",
                format!("'{other}' is not static, engine, chromium or vision"),
            ))
        }
    })
}

/// Address of the host's OCR service, when the host gave one.
fn ocr_endpoint() -> Option<String> {
    std::env::var("BROWSER_OXIDE_OCR_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
}

/// `GET /api/levels`: what this build and machine can run.
pub async fn levels() -> Json<Value> {
    let tier = DeviceTier::detect();
    let tiers: Vec<Value> = [
        DeviceTier::Gb4,
        DeviceTier::Gb8,
        DeviceTier::Gb16,
        DeviceTier::Gb32,
    ]
    .iter()
    .map(|t| json!(t.policy()))
    .collect();
    Json(json!({
        "installed_memory_gb": installed_memory_gb(),
        "tier": tier,
        "policy": tier.policy(),
        "tiers": tiers,
        "available": available_levels(),
        "ocr_service_configured": ocr_endpoint().is_some(),
    }))
}

fn pipeline_error(e: PipelineError) -> ApiError {
    match e {
        PipelineError::Fetch(e) => super::fetch::fetch_error(e),
        PipelineError::HttpStatus(status) => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "http_status",
            format!("the server answered {status}"),
        ),
        other @ PipelineError::NotHtml(_) => ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_html",
            other.to_string(),
        ),
    }
}

/// `POST /api/read {url, level?, geometry?, screenshot?, tier?}`
pub async fn read(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ReadRequest>,
) -> Result<Json<Value>, ApiError> {
    let tier = tier_from(body.tier.as_deref())?;
    let mut request = Request::new(body.url);
    request.level = level_from(body.level.as_deref())?;
    request.geometry = body.geometry;
    request.screenshot = body.screenshot;
    request.ocr_endpoint = ocr_endpoint();

    let pipeline = Pipeline::new(state.fetcher.clone(), tier.policy());
    let outcome = pipeline.read(&request).await.map_err(pipeline_error)?;

    #[cfg(feature = "vision")]
    let vision = json!(outcome.vision);
    #[cfg(not(feature = "vision"))]
    let vision = Value::Null;

    let boxes = outcome
        .snapshot
        .nodes
        .iter()
        .filter(|n| n.bbox.is_some())
        .count();
    let id = state.new_id();
    if let Some(png) = outcome.screenshot {
        state.store_picture(&id, png);
    }
    let has_picture = state.picture(&id).is_some();
    let doc = state.store(Doc {
        id,
        html: outcome.html,
        snapshot: outcome.snapshot,
        encoding: outcome.encoding.to_string(),
        parse_ms: 0.0,
        snapshot_ms: 0.0,
    });
    Ok(Json(json!({
        "level": outcome.level,
        "level_number": outcome.level.number(),
        "tier": tier,
        "policy": tier.policy(),
        "assessment": outcome.assessment,
        "steps": outcome.steps,
        "engine": outcome.engine,
        "chromium": outcome.chromium,
        "vision": vision,
        "boxes": boxes,
        "has_picture": has_picture,
        "final_url": outcome.fetch.final_url,
        "user_agent": outcome.fetch.user_agent,
        "doc": doc_json(&doc),
    })))
}

/// `GET /api/doc/{id}/picture`: the PNG the browser level took.
pub async fn picture(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let png = state
        .picture(&id)
        .ok_or_else(|| ApiError::not_found("a picture of the document"))?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png.as_ref().clone()).into_response())
}

/// `GET /api/doc/{id}/boxes`: the measured boxes of the document's elements.
pub async fn boxes(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let mut total = 0usize;
    let mut listed = Vec::new();
    let (mut width, mut height) = (0f64, 0f64);
    for (index, node) in doc.snapshot.nodes.iter().enumerate() {
        let Some(b) = node.bbox else { continue };
        total += 1;
        width = width.max(b.x + b.width);
        height = height.max(b.y + b.height);
        // Boxes with no area are counted but not drawn.
        if listed.len() < MAX_BOXES && b.width > 0.0 && b.height > 0.0 {
            listed.push(json!({
                "index": index,
                "tag": node.tag,
                "x": b.x, "y": b.y, "width": b.width, "height": b.height,
                "from": b.from,
            }));
        }
    }
    Ok(Json(json!({
        "count": total,
        "listed": listed.len(),
        "extent": { "width": width, "height": height },
        "boxes": listed,
    })))
}
