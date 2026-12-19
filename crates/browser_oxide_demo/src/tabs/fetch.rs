//! "Fetch & Parse" tab: get a document by URL or from pasted HTML, parse
//! it, and report what happened.
//!
//! Library calls: `browser_oxide_fetch::Fetcher::fetch`,
//! `browser_oxide_fetch::decode_html`,
//! `browser_oxide_snapshot::html_parser::parse_html`,
//! `browser_oxide_snapshot::snapshot_from_dom`, `DomSnapshot::stats`.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use browser_oxide_fetch::{decode_html, FetchError};
use browser_oxide_snapshot::{
    html_parser::parse_html, snapshot_from_dom, Backend, SnapshotOptions, Source,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{ApiError, AppState, Doc, MAX_HTML_BYTES};

#[derive(Deserialize)]
pub struct FetchRequest {
    url: String,
}

#[derive(Deserialize)]
pub struct LoadRequest {
    html: String,
    #[serde(default)]
    url: Option<String>,
}

/// The fetch policy in force, so the page can show it.
pub async fn policy(State(state): State<Arc<AppState>>) -> Json<Value> {
    let p = state.fetcher.policy();
    Json(json!({
        "user_agent": p.user_agent,
        "robots_token": p.robots_token,
        "respect_robots": p.respect_robots,
        "min_delay_ms": p.min_delay.as_millis() as u64,
        "timeout_ms": p.timeout.as_millis() as u64,
        "max_body_bytes": p.max_body_bytes,
        "max_redirects": p.max_redirects,
        "allow_private_addresses": p.allow_private_addresses,
    }))
}

pub(crate) fn fetch_error(e: FetchError) -> ApiError {
    let status = match e {
        FetchError::InvalidUrl(_)
        | FetchError::SchemeNotAllowed(_)
        | FetchError::CredentialsInUrl
        | FetchError::PrivateAddress(_) => StatusCode::BAD_REQUEST,
        FetchError::RobotsDisallowed(_) => StatusCode::FORBIDDEN,
        FetchError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
        FetchError::TooLarge { .. } | FetchError::TooManyRedirects(_) | FetchError::Http(_) => {
            StatusCode::BAD_GATEWAY
        }
    };
    ApiError::new(status, e.kind(), e.to_string())
}

/// Parse and snapshot off the async threads, then store the document.
async fn build_doc(
    state: &Arc<AppState>,
    html: String,
    url: Option<String>,
    encoding: String,
) -> Result<Arc<Doc>, ApiError> {
    let id = state.new_id();
    let doc = tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        let dom = parse_html(&html);
        let parse_ms = started.elapsed().as_secs_f64() * 1000.0;

        let started = Instant::now();
        let snapshot = snapshot_from_dom(
            &dom,
            Source {
                url,
                backend: Backend::Static,
                frame: None,
            },
            &SnapshotOptions::default(),
        );
        let snapshot_ms = started.elapsed().as_secs_f64() * 1000.0;
        Doc {
            id,
            html,
            snapshot,
            encoding,
            parse_ms,
            snapshot_ms,
        }
    })
    .await
    .map_err(|e| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "parse_failed",
            e.to_string(),
        )
    })?;
    Ok(state.store(doc))
}

pub(crate) fn doc_json(doc: &Doc) -> Value {
    json!({
        "id": doc.id,
        "url": doc.snapshot.source.url,
        "backend": doc.snapshot.source.backend,
        "snapshot_version": doc.snapshot.version,
        "encoding": doc.encoding,
        "html_chars": doc.html.chars().count(),
        "parse_ms": doc.parse_ms,
        "snapshot_ms": doc.snapshot_ms,
        "root_fingerprint": doc.snapshot.nodes.first().map(|n| n.fingerprint.as_str()),
        "stats": doc.snapshot.stats(),
    })
}

/// `POST /api/fetch {url}`
pub async fn fetch(
    State(state): State<Arc<AppState>>,
    Json(request): Json<FetchRequest>,
) -> Result<Json<Value>, ApiError> {
    let result = state
        .fetcher
        .fetch(&request.url)
        .await
        .map_err(fetch_error)?;

    // Only HTML is parsed. Anything else is reported and left alone.
    let looks_like_html = result.is_html()
        || (result.content_type.is_none() && result.body.trim_ascii_start().starts_with(b"<"));
    if !looks_like_html {
        return Ok(Json(json!({ "fetch": result, "doc": null })));
    }
    let decoded = result.text();
    let doc = build_doc(
        &state,
        decoded.text,
        Some(result.final_url.clone()),
        decoded.encoding.to_string(),
    )
    .await?;
    Ok(Json(json!({ "fetch": result, "doc": doc_json(&doc) })))
}

/// `POST /api/load {html, url?}`: pasted or uploaded HTML; no network.
pub async fn load(
    State(state): State<Arc<AppState>>,
    Json(request): Json<LoadRequest>,
) -> Result<Json<Value>, ApiError> {
    if request.html.len() > MAX_HTML_BYTES {
        return Err(ApiError::bad_request(
            "too_large",
            format!("the HTML is larger than {MAX_HTML_BYTES} bytes"),
        ));
    }
    // The bytes are already text here; decoding only reports the encoding.
    let encoding = decode_html(request.html.as_bytes(), Some("text/html; charset=utf-8")).encoding;
    let url = request.url.filter(|u| !u.trim().is_empty());
    let doc = build_doc(&state, request.html, url, encoding.to_string()).await?;
    Ok(Json(json!({ "fetch": null, "doc": doc_json(&doc) })))
}

/// `GET /api/doc/{id}`
pub async fn summary(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = state
        .doc(&id)
        .ok_or_else(|| ApiError::not_found("the document"))?;
    Ok(Json(doc_json(&doc)))
}

/// `GET /api/doc/{id}/source`: the HTML that was parsed, as plain text.
pub async fn source(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let doc = state
        .doc(&id)
        .ok_or_else(|| ApiError::not_found("the document"))?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        doc.html.clone(),
    )
        .into_response())
}
