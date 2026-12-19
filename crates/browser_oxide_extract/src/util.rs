//! Helpers shared by the extractors.

use std::collections::HashMap;

use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::Serialize;
use url::Url;

/// Longest URL text kept as written; longer ones (usually `data:` URLs) are cut.
const MAX_URL_CHARS: usize = 2048;

/// Where an extracted item came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Loc {
    /// Index of the node in the snapshot.
    pub index: u32,
    /// Stable id of the node.
    pub id: String,
    /// Source path of the node.
    pub path: String,
}

pub(crate) fn loc(snapshot: &DomSnapshot, index: u32) -> Loc {
    match snapshot.node(index) {
        Some(node) => Loc {
            index,
            id: node.id.clone(),
            path: node.path.clone(),
        },
        None => Loc {
            index,
            id: String::new(),
            path: String::new(),
        },
    }
}

/// Local name of an HTML element; `None` for other nodes and for elements
/// in another namespace (SVG, MathML).
pub(crate) fn html_tag(snapshot: &DomSnapshot, index: u32) -> Option<&str> {
    let node = snapshot.node(index)?;
    if node.kind != NodeKind::Element || node.ns.is_some() {
        return None;
    }
    node.tag.as_deref()
}

/// Local name of an element in any namespace.
pub(crate) fn any_tag(snapshot: &DomSnapshot, index: u32) -> Option<&str> {
    let node = snapshot.node(index)?;
    if node.kind != NodeKind::Element {
        return None;
    }
    node.tag.as_deref()
}

pub(crate) fn is_tag(snapshot: &DomSnapshot, index: u32, name: &str) -> bool {
    html_tag(snapshot, index) == Some(name)
}

/// An attribute value, trimmed; `None` when missing or blank.
pub(crate) fn attr_text(snapshot: &DomSnapshot, index: u32, name: &str) -> Option<String> {
    let value = snapshot.attr(index, name)?.trim();
    if value.is_empty() {
        None
    } else {
        Some(clean(value))
    }
}

pub(crate) fn has_attr(snapshot: &DomSnapshot, index: u32, name: &str) -> bool {
    snapshot.attr(index, name).is_some()
}

/// Remove control characters other than white space.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect()
}

/// Element children of a node.
pub(crate) fn element_children(snapshot: &DomSnapshot, index: u32) -> Vec<u32> {
    snapshot
        .node(index)
        .map(|n| {
            n.children
                .iter()
                .copied()
                .filter(|c| any_tag(snapshot, *c).is_some())
                .collect()
        })
        .unwrap_or_default()
}

/// The nearest ancestor that is one of these HTML elements.
pub(crate) fn ancestor(snapshot: &DomSnapshot, index: u32, names: &[&str]) -> Option<u32> {
    let mut current = snapshot.node(index)?.parent;
    while let Some(i) = current {
        if let Some(tag) = html_tag(snapshot, i) {
            if names.contains(&tag) {
                return Some(i);
            }
        }
        current = snapshot.node(i)?.parent;
    }
    None
}

/// Every element in document order, as `(index, tag)`, HTML namespace only.
pub(crate) fn html_elements(snapshot: &DomSnapshot) -> impl Iterator<Item = (u32, &str)> {
    snapshot.nodes.iter().enumerate().filter_map(|(i, node)| {
        if node.kind == NodeKind::Element && node.ns.is_none() {
            node.tag.as_deref().map(|t| (i as u32, t))
        } else {
            None
        }
    })
}

/// `id` attribute → node index; the first element with an id wins, as in
/// `getElementById`.
pub(crate) fn id_map(snapshot: &DomSnapshot) -> HashMap<&str, u32> {
    let mut map = HashMap::new();
    for (i, node) in snapshot.nodes.iter().enumerate() {
        if node.kind != NodeKind::Element {
            continue;
        }
        if let Some(id) = node.attrs.iter().find(|a| a.name == "id") {
            if !id.value.is_empty() {
                map.entry(id.value.as_str()).or_insert(i as u32);
            }
        }
    }
    map
}

/// The URL that relative references resolve against: the document URL,
/// adjusted by the first `<base href>`.
pub fn document_base(snapshot: &DomSnapshot) -> Option<Url> {
    let document = snapshot
        .source
        .url
        .as_deref()
        .and_then(|u| Url::parse(u).ok());
    let base_href = html_elements(snapshot)
        .find(|(i, tag)| *tag == "base" && has_attr(snapshot, *i, "href"))
        .and_then(|(i, _)| snapshot.attr(i, "href"))
        .map(str::trim);
    // Only web addresses are a meaningful base.
    let web = |u: &Url| matches!(u.scheme(), "http" | "https");
    let stated = match (document.as_ref(), base_href) {
        (Some(doc), Some(href)) => doc.join(href).ok(),
        (None, Some(href)) => Url::parse(href).ok(),
        (_, None) => None,
    };
    // A base that is not a web address (`javascript:`, `data:`…) is ignored,
    // as if the page had none.
    stated.filter(web).or(document.filter(web))
}

/// A URL found in the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UrlRef {
    /// The reference as written (trimmed, cut at 2,048 characters).
    pub raw: String,
    /// True when `raw` was cut.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// The absolute `http`/`https` URL, when the reference resolves to one.
    /// Other schemes (`javascript:`, `data:`, `mailto:`…) are never resolved.
    pub resolved: Option<String>,
    /// Scheme of the reference: its own if it has one, otherwise the base's.
    pub scheme: Option<String>,
}

impl UrlRef {
    pub(crate) fn new(raw: &str, base: Option<&Url>) -> Self {
        let trimmed = raw.trim();
        let parsed = match Url::parse(trimmed) {
            Ok(url) => Some(url),
            Err(url::ParseError::RelativeUrlWithoutBase) => base.and_then(|b| b.join(trimmed).ok()),
            Err(_) => None,
        };
        let scheme = parsed.as_ref().map(|u| u.scheme().to_string());
        let resolved = parsed
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(String::from);
        let (text, cut) = match trimmed.char_indices().nth(MAX_URL_CHARS) {
            Some((end, _)) => (&trimmed[..end], true),
            None => (trimmed, false),
        };
        Self {
            raw: clean(text),
            cut,
            resolved,
            scheme,
        }
    }

    pub(crate) fn from_attr(
        snapshot: &DomSnapshot,
        index: u32,
        name: &str,
        base: Option<&Url>,
    ) -> Option<Self> {
        let value = snapshot.attr(index, name)?;
        if value.trim().is_empty() {
            return None;
        }
        Some(Self::new(value, base))
    }
}

/// The space-separated tokens of an attribute, lower-cased.
pub(crate) fn tokens(snapshot: &DomSnapshot, index: u32, name: &str) -> Vec<String> {
    snapshot
        .attr(index, name)
        .map(|v| {
            v.split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn attr_u32(snapshot: &DomSnapshot, index: u32, name: &str) -> Option<u32> {
    snapshot.attr(index, name)?.trim().parse().ok()
}
