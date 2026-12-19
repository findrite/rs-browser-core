//! The extraction tabs: Text, Metadata, Outline, Links, Media, Tables,
//! Lists and Forms.
//!
//! Library calls: `browser_oxide_extract::{visible_text, extract_main_content,
//! extract_metadata, extract_json_ld, extract_headings, extract_links,
//! extract_media, extract_tables, extract_lists, extract_forms}`.
//!
//! The handlers only time the call, count what came back and cut long
//! answers to a listable size; the counts always cover everything.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Path, State};
use axum::Json;
use browser_oxide_extract as extract;
use browser_oxide_snapshot::DomSnapshot;
use serde_json::{json, Value};

use super::shorten;
use crate::{ApiError, AppState, Doc};

/// Most items of one kind listed in an answer.
const MAX_LISTED: usize = 1000;
/// Most characters of text sent in one answer.
const MAX_TEXT_CHARS: usize = 200_000;
/// Most rows and columns of one table sent.
const MAX_TABLE_ROWS: usize = 200;
const MAX_TABLE_COLS: usize = 40;

fn doc(state: &AppState, id: &str) -> Result<Arc<Doc>, ApiError> {
    state
        .doc(id)
        .ok_or_else(|| ApiError::not_found("the document"))
}

/// Run a library call and report how long it took.
fn timed<T>(call: impl FnOnce() -> T) -> (T, f64) {
    let started = Instant::now();
    let value = call();
    (value, started.elapsed().as_secs_f64() * 1000.0)
}

fn cut(text: &str) -> Value {
    let shown = shorten(text, MAX_TEXT_CHARS);
    json!({
        "text": shown,
        "chars": text.chars().count(),
        "words": text.split_whitespace().count(),
        "lines": text.lines().filter(|l| !l.trim().is_empty()).count(),
        "cut": text.chars().count() > MAX_TEXT_CHARS,
    })
}

/// `GET /api/doc/{id}/text`
pub async fn text(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = doc(&state, &id)?;
    let snapshot = &doc.snapshot;
    let (all, text_ms) = timed(|| extract::visible_text(snapshot, DomSnapshot::ROOT));
    let (main, main_ms) = timed(|| extract::extract_main_content(snapshot));
    Ok(Json(json!({
        "all": cut(&all),
        "all_ms": text_ms,
        "main": {
            "method": main.method,
            "confidence": main.confidence,
            "link_density": main.link_density,
            "share_of_document": main.share_of_document,
            "loc": main.loc,
            "content": cut(&main.text),
        },
        "main_ms": main_ms,
    })))
}

/// `GET /api/doc/{id}/metadata`
pub async fn metadata(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = doc(&state, &id)?;
    let ((metadata, blocks), elapsed_ms) = timed(|| {
        (
            extract::extract_metadata(&doc.snapshot),
            extract::extract_json_ld(&doc.snapshot),
        )
    });
    let json_ld: Vec<Value> = blocks
        .iter()
        .map(|block| {
            let pretty = block
                .value
                .as_ref()
                .and_then(|v| serde_json::to_string_pretty(v).ok())
                .map(|p| shorten(&p, 20_000));
            json!({
                "loc": block.loc,
                "bytes": block.bytes,
                "types": block.types,
                "pretty": pretty,
                "error": block.error,
            })
        })
        .collect();
    Ok(Json(json!({
        "metadata": metadata,
        "json_ld": json_ld,
        "elapsed_ms": elapsed_ms,
    })))
}

/// `GET /api/doc/{id}/outline`
pub async fn outline(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = doc(&state, &id)?;
    let (headings, elapsed_ms) = timed(|| extract::extract_headings(&doc.snapshot));
    Ok(Json(json!({
        "count": headings.len(),
        "h1_count": headings.iter().filter(|h| h.level == 1).count(),
        "jump_count": headings.iter().filter(|h| h.level_jump).count(),
        "empty_count": headings.iter().filter(|h| h.text.is_empty()).count(),
        "listed": headings.len().min(MAX_LISTED),
        "headings": &headings[..headings.len().min(MAX_LISTED)],
        "elapsed_ms": elapsed_ms,
    })))
}

/// `GET /api/doc/{id}/links`
pub async fn links(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = doc(&state, &id)?;
    let (links, elapsed_ms) = timed(|| extract::extract_links(&doc.snapshot));
    // Counts by kind, in a fixed order.
    let mut kinds: Vec<(String, usize)> = Vec::new();
    for link in &links {
        let name = serde_json::to_value(link.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        match kinds.iter_mut().find(|(k, _)| *k == name) {
            Some((_, n)) => *n += 1,
            None => kinds.push((name, 1)),
        }
    }
    kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(Json(json!({
        "count": links.len(),
        "kinds": kinds,
        "nofollow_count": links.iter().filter(|l| l.nofollow).count(),
        "unnamed_count": links.iter().filter(|l| l.text.is_empty()).count(),
        "listed": links.len().min(MAX_LISTED),
        "links": &links[..links.len().min(MAX_LISTED)],
        "elapsed_ms": elapsed_ms,
    })))
}

/// `GET /api/doc/{id}/media`
pub async fn media(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = doc(&state, &id)?;
    let (media, elapsed_ms) = timed(|| extract::extract_media(&doc.snapshot));
    let alt =
        |state: extract::AltState| media.images.iter().filter(|i| i.alt_state == state).count();
    Ok(Json(json!({
        "image_count": media.images.len(),
        "alt_missing": alt(extract::AltState::Missing),
        "alt_empty": alt(extract::AltState::Empty),
        "alt_present": alt(extract::AltState::Present),
        "av_count": media.av.len(),
        "frame_count": media.frames.len(),
        "svg_count": media.svgs.len(),
        "images": &media.images[..media.images.len().min(MAX_LISTED)],
        "av": &media.av[..media.av.len().min(MAX_LISTED)],
        "frames": &media.frames[..media.frames.len().min(MAX_LISTED)],
        "svgs": &media.svgs[..media.svgs.len().min(MAX_LISTED)],
        "elapsed_ms": elapsed_ms,
    })))
}

/// One table as rows of cells for display: every grid slot says which cell
/// covers it and whether it is that cell's first slot.
fn table_view(table: &extract::Table) -> Value {
    let rows: Vec<Vec<Value>> = table
        .grid
        .iter()
        .take(MAX_TABLE_ROWS)
        .enumerate()
        .map(|(y, row)| {
            row.iter()
                .take(MAX_TABLE_COLS)
                .enumerate()
                .map(|(x, slot)| match slot.and_then(|i| table.cells.get(i)) {
                    Some(cell) => json!({
                        "text": shorten(&cell.text, 300),
                        "header": cell.header,
                        "start": cell.row == y && cell.col == x,
                        "rowspan": cell.rowspan,
                        "colspan": cell.colspan,
                    }),
                    None => Value::Null,
                })
                .collect()
        })
        .collect();
    json!({
        "loc": table.loc,
        "caption": table.caption,
        "purpose": table.purpose,
        "rows": table.rows,
        "cols": table.cols,
        "head_rows": table.head_rows,
        "cell_count": table.cells.len(),
        "header_count": table.cells.iter().filter(|c| c.header).count(),
        "spanning_count": table.cells.iter().filter(|c| c.rowspan > 1 || c.colspan > 1).count(),
        "nested": table.nested,
        "truncated": table.truncated,
        "shown_rows": table.rows.min(MAX_TABLE_ROWS),
        "shown_cols": table.cols.min(MAX_TABLE_COLS),
        "view": rows,
    })
}

/// `GET /api/doc/{id}/tables`
pub async fn tables(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    const MAX_TABLES: usize = 50;
    let doc = doc(&state, &id)?;
    let (tables, elapsed_ms) = timed(|| extract::extract_tables(&doc.snapshot));
    let views: Vec<Value> = tables.iter().take(MAX_TABLES).map(table_view).collect();
    Ok(Json(json!({
        "count": tables.len(),
        "listed": views.len(),
        "tables": views,
        "elapsed_ms": elapsed_ms,
    })))
}

fn count_lists(lists: &[extract::List]) -> (usize, usize, usize) {
    let mut total = (0, 0, 0);
    for list in lists {
        total.0 += 1;
        total.1 += list.items.len();
        for item in &list.items {
            let inner = count_lists(&item.lists);
            total.0 += inner.0;
            total.1 += inner.1;
            total.2 = total.2.max(inner.2);
        }
    }
    if !lists.is_empty() {
        total.2 += 1;
    }
    total
}

/// `GET /api/doc/{id}/lists`
pub async fn lists(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    const MAX_LISTS: usize = 200;
    let doc = doc(&state, &id)?;
    let (lists, elapsed_ms) = timed(|| extract::extract_lists(&doc.snapshot));
    let (list_count, item_count, max_depth) = count_lists(&lists);
    Ok(Json(json!({
        "top_level_count": lists.len(),
        "list_count": list_count,
        "item_count": item_count,
        "max_depth": max_depth,
        "listed": lists.len().min(MAX_LISTS),
        "lists": &lists[..lists.len().min(MAX_LISTS)],
        "elapsed_ms": elapsed_ms,
    })))
}

/// `GET /api/doc/{id}/forms`
pub async fn forms(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let doc = doc(&state, &id)?;
    let (forms, elapsed_ms) = timed(|| extract::extract_forms(&doc.snapshot));
    let controls = || forms.iter().flat_map(|f| f.controls.iter());
    Ok(Json(json!({
        "form_count": forms.iter().filter(|f| f.loc.is_some()).count(),
        "control_count": controls().count(),
        "unlabelled_count": controls()
            .filter(|c| c.needs_label() && c.label.is_none())
            .count(),
        "placeholder_only_count": controls()
            .filter(|c| c.label_source == Some(extract::LabelSource::Placeholder))
            .count(),
        "redacted_count": controls().filter(|c| c.value_redacted).count(),
        "forms": &forms[..forms.len().min(MAX_LISTED)],
        "elapsed_ms": elapsed_ms,
    })))
}
