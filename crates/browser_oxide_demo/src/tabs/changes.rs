//! The Changes, Pagination and Crawl tabs.
//!
//! Library calls: `browser_oxide_crawl::{diff, find_pagination, crawl}`.
//!
//! The crawl goes through the demo's one `Fetcher`, so robots.txt, the
//! per-host rate limit, the address guard and the size cap apply as they do
//! to a single fetch. The demo keeps a crawl small: at most ten pages,
//! three levels deep, one minute.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::Json;
use browser_oxide_crawl::{CrawlOptions, Scope};
use browser_oxide_extract::extract_metadata;
use browser_oxide_snapshot::DomSnapshot;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{find_doc, timed};
use crate::{ApiError, AppState, Doc};

/// The demo's ceiling for one crawl.
pub const MAX_CRAWL_PAGES: usize = 10;
pub const MAX_CRAWL_DEPTH: u32 = 3;
pub const CRAWL_TIME_BUDGET: Duration = Duration::from_secs(60);

fn doc_line(doc: &Doc) -> Value {
    json!({
        "id": doc.id,
        "url": doc.snapshot.source.url,
        "title": extract_metadata(&doc.snapshot).title,
        "nodes": doc.snapshot.len(),
        "root_fingerprint": doc.snapshot.nodes.first().map(|n| n.fingerprint.as_str()),
    })
}

/// `GET /api/docs`: the loaded documents, oldest first.
pub async fn docs(State(state): State<Arc<AppState>>) -> Json<Value> {
    let docs: Vec<Value> = state.docs().iter().map(|d| doc_line(d)).collect();
    Json(json!({ "docs": docs }))
}

#[derive(Deserialize)]
pub struct DiffRequest {
    old: String,
    new: String,
}

/// `POST /api/diff {old, new}`
pub async fn diff(
    State(state): State<Arc<AppState>>,
    Json(request): Json<DiffRequest>,
) -> Result<Json<Value>, ApiError> {
    let old = find_doc(&state, &request.old)?;
    let new = find_doc(&state, &request.new)?;
    let (changes, elapsed_ms) = timed(|| browser_oxide_crawl::diff(&old.snapshot, &new.snapshot));
    Ok(Json(json!({
        "old": doc_line(&old),
        "new": doc_line(&new),
        "listed": changes.changes.len(),
        "changes": changes,
        "elapsed_ms": elapsed_ms,
    })))
}

/// `GET /api/doc/{id}/pagination`
pub async fn pagination(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = find_doc(&state, &id)?;
    let (found, elapsed_ms) = timed(|| browser_oxide_crawl::find_pagination(&doc.snapshot));
    Ok(Json(json!({
        "pagination": found,
        "has_url": doc.snapshot.source.url.is_some(),
        "elapsed_ms": elapsed_ms,
    })))
}

#[derive(Deserialize)]
pub struct CrawlRequest {
    url: String,
    #[serde(default)]
    max_pages: Option<usize>,
    #[serde(default)]
    max_depth: Option<u32>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    follow_pagination_only: bool,
}

/// The HTML of a snapshot, for the Source view of a crawled page.
fn snapshot_html(snapshot: &DomSnapshot) -> String {
    snapshot
        .node(DomSnapshot::ROOT)
        .map(|root| {
            root.children
                .iter()
                .map(|c| snapshot.outer_html(*c))
                .collect()
        })
        .unwrap_or_default()
}

/// `POST /api/crawl {url, max_pages, max_depth, scope, follow_pagination_only}`
pub async fn crawl(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CrawlRequest>,
) -> Result<Json<Value>, ApiError> {
    let scope = match request.scope.as_deref() {
        None | Some("same_host") => Scope::SameHost,
        Some("same_origin") => Scope::SameOrigin,
        Some("path_prefix") => Scope::PathPrefix,
        Some(other) => {
            return Err(ApiError::bad_request(
                "invalid_scope",
                format!("\"{other}\" is not a scope; use same_host, same_origin or path_prefix"),
            ))
        }
    };
    let options = CrawlOptions {
        max_pages: request.max_pages.unwrap_or(5).clamp(1, MAX_CRAWL_PAGES),
        max_depth: request.max_depth.unwrap_or(1).min(MAX_CRAWL_DEPTH),
        scope,
        follow_pagination_only: request.follow_pagination_only,
        time_budget: CRAWL_TIME_BUDGET,
        ..CrawlOptions::default()
    };

    // Every fetched page becomes a loaded document, so the other tabs work
    // on it.
    let mut stored: Vec<(String, String)> = Vec::new();
    let store = state.clone();
    let report = browser_oxide_crawl::crawl(
        &state.fetcher,
        &request.url,
        &options,
        |record, snapshot| {
            if let Some(snapshot) = snapshot {
                let id = store.new_id();
                store.store(Doc {
                    id: id.clone(),
                    html: snapshot_html(snapshot),
                    snapshot: snapshot.clone(),
                    encoding: "UTF-8".into(),
                    parse_ms: 0.0,
                    snapshot_ms: 0.0,
                });
                stored.push((record.url.clone(), id));
            }
        },
    )
    .await;

    let documents: Vec<Value> = stored
        .iter()
        .filter(|(_, id)| state.doc(id).is_some())
        .map(|(url, id)| json!({ "url": url, "doc_id": id }))
        .collect();
    Ok(Json(json!({
        "report": report,
        "documents": documents,
        "limits": {
            "max_pages": options.max_pages,
            "max_depth": options.max_depth,
            "time_budget_ms": CRAWL_TIME_BUDGET.as_millis() as u64,
        },
    })))
}
