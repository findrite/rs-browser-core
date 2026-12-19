//! JSON-LD blocks (`<script type="application/ld+json">`).

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;
use serde_json::Value;

use crate::util::{html_elements, loc, Loc};

/// Largest block that is parsed.
pub const MAX_JSON_LD_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct JsonLdBlock {
    pub loc: Loc,
    pub bytes: usize,
    /// Every `@type` found at the top level and inside `@graph`.
    pub types: Vec<String>,
    /// The parsed data; `None` when the block did not parse.
    pub value: Option<Value>,
    /// Why the block was not parsed.
    pub error: Option<String>,
}

fn push_types(value: &Value, out: &mut Vec<String>) {
    let mut add = |t: &Value| match t {
        Value::String(s) if !out.contains(s) => out.push(s.clone()),
        Value::Array(items) => {
            for item in items {
                if let Value::String(s) = item {
                    if !out.contains(s) {
                        out.push(s.clone());
                    }
                }
            }
        }
        _ => {}
    };
    match value {
        Value::Object(map) => {
            if let Some(t) = map.get("@type") {
                add(t);
            }
            if let Some(Value::Array(graph)) = map.get("@graph") {
                for item in graph {
                    if let Some(t) = item.get("@type") {
                        add(t);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if let Some(t) = item.get("@type") {
                    add(t);
                }
            }
        }
        _ => {}
    }
}

pub fn extract_json_ld(snapshot: &DomSnapshot) -> Vec<JsonLdBlock> {
    let mut out = Vec::new();
    for (index, tag) in html_elements(snapshot) {
        if tag != "script" {
            continue;
        }
        let is_json_ld = snapshot.attr(index, "type").is_some_and(|t| {
            t.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/ld+json")
        });
        if !is_json_ld {
            continue;
        }
        let raw = snapshot.text_content(index);
        let bytes = raw.len();
        let (value, error) = if bytes > MAX_JSON_LD_BYTES {
            (None, Some(format!("larger than {MAX_JSON_LD_BYTES} bytes")))
        } else if raw.trim().is_empty() {
            (None, Some("empty".to_string()))
        } else {
            match serde_json::from_str::<Value>(raw.trim()) {
                Ok(v) => (Some(v), None),
                Err(e) => (None, Some(e.to_string())),
            }
        };
        let mut types = Vec::new();
        if let Some(v) = &value {
            push_types(v, &mut types);
        }
        out.push(JsonLdBlock {
            loc: loc(snapshot, index),
            bytes,
            types,
            value,
            error,
        });
    }
    out
}
