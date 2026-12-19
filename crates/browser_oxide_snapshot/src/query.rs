//! CSS selector queries over a snapshot, using the engine's selector matcher.

use crate::css_selectors::{matches_selector, parse_selector_list, Element, SelectorParseError};
use crate::model::{DomSnapshot, NodeKind};

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum QueryError {
    #[error("invalid selector: {0}")]
    InvalidSelector(String),
}

/// A borrowed element of a snapshot.
#[derive(Debug, Clone, Copy)]
pub struct ElementRef<'a> {
    snapshot: &'a DomSnapshot,
    index: u32,
    /// Position in the parent's child list, so sibling steps need no search.
    pos: u32,
}

impl<'a> ElementRef<'a> {
    pub fn index(&self) -> u32 {
        self.index
    }

    fn is_element(snapshot: &DomSnapshot, index: u32) -> bool {
        snapshot
            .node(index)
            .is_some_and(|n| n.kind == NodeKind::Element)
    }

    /// The parent's child list.
    fn siblings(&self) -> &'a [u32] {
        self.snapshot
            .node(self.index)
            .and_then(|n| n.parent)
            .and_then(|p| self.snapshot.node(p))
            .map_or(&[], |p| p.children.as_slice())
    }

    /// The first element in `candidates`, given as (position, index) pairs.
    fn first_element(
        snapshot: &'a DomSnapshot,
        mut candidates: impl Iterator<Item = (usize, &'a u32)>,
    ) -> Option<Self> {
        candidates
            .find(|(_, c)| Self::is_element(snapshot, **c))
            .map(|(pos, c)| Self {
                snapshot,
                index: *c,
                pos: pos as u32,
            })
    }

    /// Count the element siblings before (or after) this one that pass
    /// `keep`, plus one: the 1-based index CSS uses.
    fn count_siblings(&self, after: bool, keep: impl Fn(&str) -> bool) -> i32 {
        let siblings = self.siblings();
        let pos = (self.pos as usize).min(siblings.len());
        let range = if after {
            siblings.get(pos + 1..).unwrap_or(&[])
        } else {
            &siblings[..pos]
        };
        1 + range
            .iter()
            .filter_map(|c| self.snapshot.node(*c))
            .filter(|n| n.kind == NodeKind::Element && keep(n.tag.as_deref().unwrap_or("")))
            .count() as i32
    }
}

impl Element for ElementRef<'_> {
    fn local_name(&self) -> &str {
        self.snapshot
            .node(self.index)
            .and_then(|n| n.tag.as_deref())
            .unwrap_or("")
    }

    fn namespace(&self) -> Option<&str> {
        self.snapshot.node(self.index).and_then(|n| n.ns.as_deref())
    }

    fn id(&self) -> Option<&str> {
        self.snapshot.attr(self.index, "id")
    }

    fn has_class(&self, name: &str) -> bool {
        self.snapshot
            .attr(self.index, "class")
            .is_some_and(|c| c.split_ascii_whitespace().any(|part| part == name))
    }

    fn has_attribute(&self, name: &str) -> bool {
        self.snapshot.attr(self.index, name).is_some()
    }

    fn attribute_value(&self, name: &str) -> Option<&str> {
        self.snapshot.attr(self.index, name)
    }

    fn parent_element(&self) -> Option<Self> {
        let parent = self.snapshot.node(self.index)?.parent?;
        self.snapshot.element(parent)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let siblings = self.siblings();
        let pos = (self.pos as usize).min(siblings.len());
        Self::first_element(self.snapshot, siblings[..pos].iter().enumerate().rev())
    }

    fn next_sibling_element(&self) -> Option<Self> {
        let start = self.pos as usize + 1;
        Self::first_element(
            self.snapshot,
            self.siblings().iter().enumerate().skip(start),
        )
    }

    fn first_child_element(&self) -> Option<Self> {
        let children = &self.snapshot.node(self.index)?.children;
        Self::first_element(self.snapshot, children.iter().enumerate())
    }

    fn last_child_element(&self) -> Option<Self> {
        let children = &self.snapshot.node(self.index)?.children;
        Self::first_element(self.snapshot, children.iter().enumerate().rev())
    }

    // One pass over the sibling list instead of the default step-by-step walk.
    fn sibling_index(&self) -> i32 {
        self.count_siblings(false, |_| true)
    }

    fn sibling_index_from_end(&self) -> i32 {
        self.count_siblings(true, |_| true)
    }

    fn sibling_type_index(&self) -> i32 {
        let name = self.local_name();
        self.count_siblings(false, |tag| tag.eq_ignore_ascii_case(name))
    }

    fn sibling_type_index_from_end(&self) -> i32 {
        let name = self.local_name();
        self.count_siblings(true, |tag| tag.eq_ignore_ascii_case(name))
    }

    fn is_empty(&self) -> bool {
        // `:empty` — no element children and no text.
        self.snapshot.node(self.index).is_none_or(|n| {
            n.children.iter().all(|c| {
                self.snapshot.node(*c).is_none_or(|child| match child.kind {
                    NodeKind::Element => false,
                    NodeKind::Text => child.text.as_deref().is_none_or(str::is_empty),
                    _ => true,
                })
            })
        })
    }

    fn is_link(&self) -> bool {
        matches!(self.local_name(), "a" | "area" | "link") && self.has_attribute("href")
    }

    fn is_disabled(&self) -> bool {
        self.has_attribute("disabled")
    }

    fn is_enabled(&self) -> bool {
        matches!(
            self.local_name(),
            "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
        ) && !self.has_attribute("disabled")
    }

    fn is_checked(&self) -> bool {
        self.has_attribute("checked") || self.has_attribute("selected")
    }

    fn is_required(&self) -> bool {
        self.has_attribute("required")
    }

    fn lang(&self) -> Option<&str> {
        let mut current = Some(*self);
        while let Some(el) = current {
            if let Some(lang) = el.snapshot.attr(el.index, "lang") {
                return Some(lang);
            }
            current = el.parent_element();
        }
        None
    }
}

/// (index, position) pairs for a child list.
fn with_positions(children: &[u32]) -> impl DoubleEndedIterator<Item = (u32, u32)> + '_ {
    children.iter().enumerate().map(|(pos, c)| (*c, pos as u32))
}

impl DomSnapshot {
    /// The element at `index`, if that node is an element.
    pub fn element(&self, index: u32) -> Option<ElementRef<'_>> {
        let node = self.node(index)?;
        if node.kind != NodeKind::Element {
            return None;
        }
        let pos = node
            .parent
            .and_then(|p| self.node(p))
            .and_then(|p| p.children.iter().position(|c| *c == index))
            .unwrap_or(0);
        Some(ElementRef {
            snapshot: self,
            index,
            pos: pos as u32,
        })
    }

    /// Indexes of every element matching a CSS selector list, in document
    /// order.
    pub fn query_all(&self, selector: &str) -> Result<Vec<u32>, QueryError> {
        self.query_within(Self::ROOT, selector)
    }

    /// Like [`DomSnapshot::query_all`], limited to the descendants of `root`.
    pub fn query_within(&self, root: u32, selector: &str) -> Result<Vec<u32>, QueryError> {
        let selectors = parse_selector_list(selector).map_err(|e| {
            QueryError::InvalidSelector(match e {
                // The parser's location is not filled in for selectors, so
                // only the reason is kept.
                SelectorParseError::UnexpectedToken { message, .. } => message,
                other => other.to_string(),
            })
        })?;
        let mut out = Vec::new();
        // Walk in document order, carrying each node's position among its
        // siblings so no element has to search for itself.
        let mut stack: Vec<(u32, u32)> = self
            .node(root)
            .map(|n| with_positions(&n.children).rev().collect())
            .unwrap_or_default();
        while let Some((index, pos)) = stack.pop() {
            let Some(node) = self.node(index) else {
                continue;
            };
            if node.kind == NodeKind::Element {
                let el = ElementRef {
                    snapshot: self,
                    index,
                    pos,
                };
                if selectors.iter().any(|s| matches_selector(&el, s)) {
                    out.push(index);
                }
            }
            stack.extend(with_positions(&node.children).rev());
        }
        Ok(out)
    }

    /// First element matching a CSS selector list.
    pub fn query_first(&self, selector: &str) -> Result<Option<u32>, QueryError> {
        Ok(self.query_all(selector)?.into_iter().next())
    }
}
