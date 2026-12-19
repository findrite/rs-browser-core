//! The demo server. Each tab has a module under [`tabs`] whose handlers
//! call the library crates and return what they produced; no handler
//! computes results of its own.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use browser_oxide_fetch::{FetchPolicy, Fetcher};
use browser_oxide_snapshot::DomSnapshot;
use serde_json::json;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

pub mod tabs;

/// How many documents the demo keeps; the oldest is dropped first.
pub const MAX_DOCS: usize = 24;
/// How many page pictures are kept.
const MAX_PICTURES: usize = 4;
/// Largest HTML accepted by paste or upload.
pub const MAX_HTML_BYTES: usize = 32 * 1024 * 1024;

/// A loaded document.
pub struct Doc {
    pub id: String,
    /// The decoded HTML text that was parsed.
    pub html: String,
    pub snapshot: DomSnapshot,
    pub encoding: String,
    pub parse_ms: f64,
    pub snapshot_ms: f64,
}

pub struct AppState {
    pub fetcher: Fetcher,
    docs: Mutex<VecDeque<Arc<Doc>>>,
    next_id: Mutex<u64>,
    /// Pictures of documents the browser level took, newest last.
    pictures: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
}

impl AppState {
    pub fn new() -> Result<Arc<Self>, String> {
        Self::with_policy(FetchPolicy::default())
    }

    pub fn with_policy(policy: FetchPolicy) -> Result<Arc<Self>, String> {
        let fetcher = Fetcher::new(policy).map_err(|e| e.to_string())?;
        Ok(Arc::new(Self {
            fetcher,
            docs: Mutex::new(VecDeque::new()),
            next_id: Mutex::new(0),
            pictures: Mutex::new(VecDeque::new()),
        }))
    }

    pub fn doc(&self, id: &str) -> Option<Arc<Doc>> {
        let docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        docs.iter().find(|d| d.id == id).cloned()
    }

    /// Every loaded document, oldest first.
    pub fn docs(&self) -> Vec<Arc<Doc>> {
        let docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        docs.iter().cloned().collect()
    }

    /// Keep the picture of a document; only the newest few are kept.
    pub fn store_picture(&self, id: &str, png: Vec<u8>) {
        let mut pictures = self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        if pictures.len() >= MAX_PICTURES {
            pictures.pop_front();
        }
        pictures.push_back((id.to_string(), Arc::new(png)));
    }

    pub fn picture(&self, id: &str) -> Option<Arc<Vec<u8>>> {
        let pictures = self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        pictures
            .iter()
            .find(|(doc, _)| doc == id)
            .map(|(_, png)| png.clone())
    }

    pub fn new_id(&self) -> String {
        let mut next = self.next_id.lock().unwrap_or_else(|e| e.into_inner());
        *next += 1;
        format!("d{}", *next)
    }

    pub fn store(&self, doc: Doc) -> Arc<Doc> {
        let doc = Arc::new(doc);
        let mut docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        if docs.len() >= MAX_DOCS {
            docs.pop_front();
        }
        docs.push_back(doc.clone());
        doc
    }
}

/// An error answer: `{"error": {"kind": …, "message": …}}`.
pub struct ApiError {
    status: StatusCode,
    kind: String,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, kind: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            kind: kind.to_string(),
            message: message.into(),
        }
    }

    pub fn not_found(what: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("{what} was not found"),
        )
    }

    pub fn bad_request(kind: &str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, kind, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "error": { "kind": self.kind, "message": self.message } })),
        )
            .into_response()
    }
}

/// The whole application: API routes and the static front end.
pub fn app(state: Arc<AppState>, static_dir: &Path) -> Router {
    Router::new()
        .route("/api/policy", get(tabs::fetch::policy))
        .route("/api/fetch", post(tabs::fetch::fetch))
        .route("/api/load", post(tabs::fetch::load))
        .route("/api/doc/{id}", get(tabs::fetch::summary))
        .route("/api/doc/{id}/source", get(tabs::fetch::source))
        .route("/api/doc/{id}/nodes", get(tabs::dom::children))
        .route("/api/doc/{id}/node/{index}", get(tabs::dom::node))
        .route("/api/doc/{id}/query", post(tabs::query::query))
        .route("/api/doc/{id}/text", get(tabs::extract::text))
        .route("/api/doc/{id}/metadata", get(tabs::extract::metadata))
        .route("/api/doc/{id}/outline", get(tabs::extract::outline))
        .route("/api/doc/{id}/links", get(tabs::extract::links))
        .route("/api/doc/{id}/media", get(tabs::extract::media))
        .route("/api/doc/{id}/tables", get(tabs::extract::tables))
        .route("/api/doc/{id}/lists", get(tabs::extract::lists))
        .route("/api/doc/{id}/forms", get(tabs::extract::forms))
        .route("/api/doc/{id}/structure", get(tabs::structure::structure))
        .route(
            "/api/doc/{id}/structure.json",
            get(tabs::structure::structure_json),
        )
        .route("/api/doc/{id}/validate", get(tabs::validate::validate))
        .route("/api/docs", get(tabs::changes::docs))
        .route("/api/diff", post(tabs::changes::diff))
        .route("/api/doc/{id}/pagination", get(tabs::changes::pagination))
        .route("/api/crawl", post(tabs::changes::crawl))
        .route("/api/levels", get(tabs::levels::levels))
        .route("/api/read", post(tabs::levels::read))
        .route("/api/doc/{id}/picture", get(tabs::levels::picture))
        .route("/api/doc/{id}/boxes", get(tabs::levels::boxes))
        .route("/api/doc/{id}/edit", post(tabs::edit::edit))
        .route("/api/doc/{id}/markdown", get(tabs::edit::markdown))
        .route("/api/doc/{id}/sanitized", get(tabs::edit::sanitized))
        .with_state(state)
        .fallback_service(ServeDir::new(static_dir))
        .layer(DefaultBodyLimit::max(MAX_HTML_BYTES + 64 * 1024))
        // The pages show text taken from arbitrary websites. Nothing from a
        // fetched document is ever run or framed.
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}
