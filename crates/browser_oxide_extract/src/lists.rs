//! Lists: `ul`, `ol`, `menu` and `dl`, with nesting.

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

use crate::text::inline_text_without;
use crate::util::{ancestor, element_children, has_attr, html_tag, loc, Loc};

/// Deepest nesting that is followed; lists below it are left out and the
/// item is marked `truncated`.
pub const MAX_LIST_DEPTH: usize = 32;

const LIST_TAGS: &[&str] = &["ul", "ol", "menu", "dl"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Unordered,
    Ordered,
    Description,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemRole {
    /// `<li>`
    Item,
    /// `<dt>`
    Term,
    /// `<dd>`
    Description,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListItem {
    pub role: ItemRole,
    /// Number of an ordered-list item, following `start`, `reversed` and `value`.
    pub number: Option<i64>,
    /// The item's own text, without the text of lists nested in it.
    pub text: String,
    /// Lists nested in this item.
    pub lists: Vec<List>,
    /// True when deeper lists were left out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    pub loc: Loc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct List {
    pub kind: ListKind,
    pub items: Vec<ListItem>,
    pub loc: Loc,
}

fn is_list(snapshot: &DomSnapshot, index: u32) -> bool {
    html_tag(snapshot, index).is_some_and(|t| LIST_TAGS.contains(&t))
}

/// Lists under `root` that are not inside another list under `root`.
fn outer_lists(snapshot: &DomSnapshot, root: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut stack: Vec<u32> = snapshot
        .node(root)
        .map(|n| n.children.iter().rev().copied().collect())
        .unwrap_or_default();
    while let Some(index) = stack.pop() {
        if is_list(snapshot, index) {
            out.push(index);
            continue;
        }
        if let Some(node) = snapshot.node(index) {
            stack.extend(node.children.iter().rev());
        }
    }
    out
}

fn build(snapshot: &DomSnapshot, list: u32, depth: usize) -> List {
    let tag = html_tag(snapshot, list).unwrap_or("ul");
    let kind = match tag {
        "ol" => ListKind::Ordered,
        "dl" => ListKind::Description,
        _ => ListKind::Unordered,
    };
    // A <dl> may group its terms in <div> elements.
    let mut entries = Vec::new();
    for child in element_children(snapshot, list) {
        match html_tag(snapshot, child) {
            Some("li" | "dt" | "dd") => entries.push(child),
            Some("div") if kind == ListKind::Description => entries.extend(
                element_children(snapshot, child)
                    .into_iter()
                    .filter(|c| matches!(html_tag(snapshot, *c), Some("dt" | "dd"))),
            ),
            _ => {}
        }
    }

    let reversed = has_attr(snapshot, list, "reversed");
    let start: Option<i64> = snapshot
        .attr(list, "start")
        .and_then(|s| s.trim().parse().ok());
    let mut next = match (kind, reversed) {
        (ListKind::Ordered, false) => start.unwrap_or(1),
        (ListKind::Ordered, true) => start.unwrap_or(entries.len() as i64),
        _ => 0,
    };

    let items = entries
        .into_iter()
        .map(|item| {
            let role = match html_tag(snapshot, item) {
                Some("dt") => ItemRole::Term,
                Some("dd") => ItemRole::Description,
                _ => ItemRole::Item,
            };
            let number = (kind == ListKind::Ordered).then(|| {
                if let Some(value) = snapshot
                    .attr(item, "value")
                    .and_then(|v| v.trim().parse::<i64>().ok())
                {
                    next = value;
                }
                let n = next;
                next += if reversed { -1 } else { 1 };
                n
            });
            let nested = outer_lists(snapshot, item);
            let truncated = depth + 1 >= MAX_LIST_DEPTH && !nested.is_empty();
            ListItem {
                role,
                number,
                text: inline_text_without(snapshot, item, &|i| is_list(snapshot, i)),
                lists: if truncated {
                    Vec::new()
                } else {
                    nested
                        .into_iter()
                        .map(|l| build(snapshot, l, depth + 1))
                        .collect()
                },
                truncated,
                loc: loc(snapshot, item),
            }
        })
        .collect();
    List {
        kind,
        items,
        loc: loc(snapshot, list),
    }
}

/// Top-level lists in document order; nested lists are under their items.
pub fn extract_lists(snapshot: &DomSnapshot) -> Vec<List> {
    // Lists nested deeper than the limit are not reported as top-level.
    outer_lists(snapshot, DomSnapshot::ROOT)
        .into_iter()
        .filter(|l| ancestor(snapshot, *l, LIST_TAGS).is_none())
        .map(|l| build(snapshot, l, 0))
        .collect()
}
