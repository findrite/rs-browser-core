//! What changed between two snapshots of a document.
//!
//! The walk goes top-down over pairs of matched nodes and never enters a
//! subtree whose fingerprint is the same on both sides, so the cost follows
//! the size of the change, not the size of the document.
//!
//! A node's id comes from its path, and an insertion shifts the paths of the
//! siblings after it. Children are therefore matched by subtree fingerprint
//! first (longest common subsequence), and only what is left over is paired
//! by element name. One inserted paragraph is reported as one `added`, not
//! as a run of text changes.
//!
//! A moved subtree is reported as one `removed` and one `added`: telling a
//! move from a deletion plus an equal insertion needs a global match that
//! this module does not attempt.

use std::collections::{HashMap, VecDeque};

use browser_oxide_extract::visible_text;
use browser_oxide_snapshot::{DomSnapshot, NodeKind, SnapNode};
use serde::Serialize;

use crate::shorten;

/// Largest table (old children × new children, after equal prefixes and
/// suffixes are set aside) for which children are aligned with an exact
/// longest common subsequence. Larger child lists are aligned with a
/// one-pass greedy match, which is linear but can miss some matches when
/// equal subtrees were reordered.
pub const LCS_CELL_BUDGET: usize = 250_000;

/// Limits for a diff.
#[derive(Debug, Clone)]
pub struct DiffOptions {
    /// Most changes listed. The counts always cover every change.
    pub max_changes: usize,
    /// Most characters of old and new text kept per change.
    pub max_text_chars: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            max_changes: 1000,
            max_text_chars: 200,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    /// A node (with everything under it) that only the new snapshot has.
    Added,
    /// A node (with everything under it) that only the old snapshot has.
    Removed,
    /// A text or comment node whose characters changed.
    TextChanged,
    /// An element whose attributes changed.
    AttrsChanged,
}

/// One attribute that differs. `old` is `None` for an added attribute and
/// `new` is `None` for a removed one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttrChange {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
    /// True for the `value` of a password or hidden field: the change is
    /// reported, the values are not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub kind: ChangeKind,
    /// Path of the node: in the old snapshot for `removed`, otherwise in
    /// the new one.
    pub path: String,
    /// Stable id of the node, in the same snapshot as `path`.
    pub id: String,
    /// Path the node had in the old snapshot, when it differs from `path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub node_kind: NodeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Old text: of the node for `text_changed`, of the subtree for `removed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_text: Option<String>,
    /// New text: of the node for `text_changed`, of the subtree for `added`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<AttrChange>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ChangeCounts {
    pub added: usize,
    pub removed: usize,
    pub text_changed: usize,
    pub attrs_changed: usize,
}

impl ChangeCounts {
    pub fn total(&self) -> usize {
        self.added + self.removed + self.text_changed + self.attrs_changed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeSet {
    /// True when the two documents are equal node for node.
    pub identical: bool,
    /// True when the text a reader sees differs.
    pub text_changed: bool,
    pub counts: ChangeCounts,
    /// The changes in document order, at most `max_changes` of them.
    pub changes: Vec<Change>,
    /// True when there were more changes than were listed.
    pub truncated: bool,
}

/// Compare two snapshots with the default limits.
pub fn diff(old: &DomSnapshot, new: &DomSnapshot) -> ChangeSet {
    diff_with(old, new, &DiffOptions::default())
}

enum Step {
    Pair(u32, u32),
    Added(u32),
    Removed(u32),
}

struct Walk<'a> {
    old: &'a DomSnapshot,
    new: &'a DomSnapshot,
    options: &'a DiffOptions,
    counts: ChangeCounts,
    changes: Vec<Change>,
}

/// Compare two snapshots.
pub fn diff_with(old: &DomSnapshot, new: &DomSnapshot, options: &DiffOptions) -> ChangeSet {
    let roots = (old.node(DomSnapshot::ROOT), new.node(DomSnapshot::ROOT));
    if let (Some(a), Some(b)) = roots {
        if a.fingerprint == b.fingerprint {
            return ChangeSet {
                identical: true,
                text_changed: false,
                counts: ChangeCounts::default(),
                changes: Vec::new(),
                truncated: false,
            };
        }
    }
    let mut walk = Walk {
        old,
        new,
        options,
        counts: ChangeCounts::default(),
        changes: Vec::new(),
    };
    let mut stack = match roots {
        (Some(_), Some(_)) => vec![Step::Pair(DomSnapshot::ROOT, DomSnapshot::ROOT)],
        (Some(_), None) => vec![Step::Removed(DomSnapshot::ROOT)],
        (None, Some(_)) => vec![Step::Added(DomSnapshot::ROOT)],
        (None, None) => Vec::new(),
    };
    while let Some(step) = stack.pop() {
        match step {
            Step::Added(n) => walk.added(n),
            Step::Removed(o) => walk.removed(o),
            Step::Pair(o, n) => walk.pair(o, n, &mut stack),
        }
    }
    let total = walk.counts.total();
    ChangeSet {
        identical: total == 0,
        text_changed: visible_text(old, DomSnapshot::ROOT) != visible_text(new, DomSnapshot::ROOT),
        counts: walk.counts,
        truncated: total > walk.changes.len(),
        changes: walk.changes,
    }
}

fn same_shape(a: &SnapNode, b: &SnapNode) -> bool {
    a.kind == b.kind && a.tag == b.tag && a.ns == b.ns
}

/// True for an input whose value must not be shown.
fn is_secret_input(node: &SnapNode) -> bool {
    node.tag.as_deref() == Some("input")
        && node.attrs.iter().any(|a| {
            a.name.eq_ignore_ascii_case("type")
                && (a.value.trim().eq_ignore_ascii_case("password")
                    || a.value.trim().eq_ignore_ascii_case("hidden"))
        })
}

fn attr_changes(old: &SnapNode, new: &SnapNode, max_chars: usize) -> Vec<AttrChange> {
    let secret = is_secret_input(old) || is_secret_input(new);
    let new_map: HashMap<&str, &str> = new
        .attrs
        .iter()
        .map(|a| (a.name.as_str(), a.value.as_str()))
        .collect();
    let old_map: HashMap<&str, &str> = old
        .attrs
        .iter()
        .map(|a| (a.name.as_str(), a.value.as_str()))
        .collect();
    let make = |name: &str, before: Option<&str>, after: Option<&str>| {
        let redacted = secret && name.eq_ignore_ascii_case("value");
        let show = |v: Option<&str>| {
            if redacted {
                None
            } else {
                v.map(|v| shorten(v, max_chars))
            }
        };
        AttrChange {
            name: name.to_string(),
            old: show(before),
            new: show(after),
            redacted,
        }
    };
    let mut out = Vec::new();
    for a in &old.attrs {
        match new_map.get(a.name.as_str()) {
            None => out.push(make(&a.name, Some(&a.value), None)),
            Some(v) if *v != a.value => out.push(make(&a.name, Some(&a.value), Some(v))),
            Some(_) => {}
        }
    }
    for a in &new.attrs {
        if !old_map.contains_key(a.name.as_str()) {
            out.push(make(&a.name, None, Some(&a.value)));
        }
    }
    out
}

impl Walk<'_> {
    fn listing(&self) -> bool {
        self.changes.len() < self.options.max_changes
    }

    fn subtree_text(&self, snapshot: &DomSnapshot, index: u32) -> Option<String> {
        let node = snapshot.node(index)?;
        let text = match node.kind {
            NodeKind::Text | NodeKind::Comment => node.text.clone().unwrap_or_default(),
            _ => visible_text(snapshot, index),
        };
        let text = text.trim();
        if text.is_empty() {
            None
        } else {
            Some(shorten(text, self.options.max_text_chars))
        }
    }

    fn added(&mut self, n: u32) {
        self.counts.added += 1;
        if !self.listing() {
            return;
        }
        let Some(node) = self.new.node(n) else { return };
        self.changes.push(Change {
            kind: ChangeKind::Added,
            path: node.path.clone(),
            id: node.id.clone(),
            old_path: None,
            node_kind: node.kind,
            tag: node.tag.clone(),
            old_text: None,
            new_text: self.subtree_text(self.new, n),
            attrs: Vec::new(),
        });
    }

    fn removed(&mut self, o: u32) {
        self.counts.removed += 1;
        if !self.listing() {
            return;
        }
        let Some(node) = self.old.node(o) else { return };
        self.changes.push(Change {
            kind: ChangeKind::Removed,
            path: node.path.clone(),
            id: node.id.clone(),
            old_path: None,
            node_kind: node.kind,
            tag: node.tag.clone(),
            old_text: self.subtree_text(self.old, o),
            new_text: None,
            attrs: Vec::new(),
        });
    }

    fn pair(&mut self, o: u32, n: u32, stack: &mut Vec<Step>) {
        let (Some(a), Some(b)) = (self.old.node(o), self.new.node(n)) else {
            return;
        };
        if a.fingerprint == b.fingerprint {
            return;
        }
        let old_path = (a.path != b.path).then(|| a.path.clone());
        if a.text != b.text {
            self.counts.text_changed += 1;
            if self.listing() {
                let max = self.options.max_text_chars;
                self.changes.push(Change {
                    kind: ChangeKind::TextChanged,
                    path: b.path.clone(),
                    id: b.id.clone(),
                    old_path: old_path.clone(),
                    node_kind: b.kind,
                    tag: b.tag.clone(),
                    old_text: a.text.as_deref().map(|t| shorten(t, max)),
                    new_text: b.text.as_deref().map(|t| shorten(t, max)),
                    attrs: Vec::new(),
                });
            }
        }
        if a.attrs != b.attrs {
            let attrs = attr_changes(a, b, self.options.max_text_chars);
            // Attributes in another order are not a change.
            if !attrs.is_empty() {
                self.counts.attrs_changed += 1;
                if self.listing() {
                    self.changes.push(Change {
                        kind: ChangeKind::AttrsChanged,
                        path: b.path.clone(),
                        id: b.id.clone(),
                        old_path,
                        node_kind: b.kind,
                        tag: b.tag.clone(),
                        old_text: None,
                        new_text: None,
                        attrs,
                    });
                }
            }
        }
        let mut steps = self.align(&a.children, &b.children);
        steps.reverse();
        stack.extend(steps);
    }

    fn fingerprint(snapshot: &DomSnapshot, index: u32) -> &str {
        snapshot.node(index).map_or("", |n| n.fingerprint.as_str())
    }

    /// Steps for the children of a matched pair, in document order. Equal
    /// subtrees produce no step.
    fn align(&self, old: &[u32], new: &[u32]) -> Vec<Step> {
        let fp_old = |i: usize| Self::fingerprint(self.old, old[i]);
        let fp_new = |j: usize| Self::fingerprint(self.new, new[j]);
        let mut start = 0;
        while start < old.len() && start < new.len() && fp_old(start) == fp_new(start) {
            start += 1;
        }
        let (mut end_old, mut end_new) = (old.len(), new.len());
        while end_old > start && end_new > start && fp_old(end_old - 1) == fp_new(end_new - 1) {
            end_old -= 1;
            end_new -= 1;
        }
        let a = &old[start..end_old];
        let b = &new[start..end_new];
        let anchors = if a.is_empty() || b.is_empty() {
            Vec::new()
        } else if a.len().saturating_mul(b.len()) <= LCS_CELL_BUDGET {
            self.lcs(a, b)
        } else {
            self.greedy(a, b)
        };
        let mut steps = Vec::new();
        let (mut i, mut j) = (0, 0);
        for (ai, bj) in anchors
            .into_iter()
            .chain(std::iter::once((a.len(), b.len())))
        {
            self.gap(&a[i..ai], &b[j..bj], &mut steps);
            i = ai + 1;
            j = bj + 1;
            if ai == a.len() {
                break;
            }
        }
        steps
    }

    /// Pairs `(i, j)` of equal subtrees, increasing in both, as long as
    /// possible.
    fn lcs(&self, a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
        let (n, m) = (a.len(), b.len());
        let width = m + 1;
        let mut table = vec![0u32; (n + 1) * width];
        let fa: Vec<&str> = a.iter().map(|i| Self::fingerprint(self.old, *i)).collect();
        let fb: Vec<&str> = b.iter().map(|j| Self::fingerprint(self.new, *j)).collect();
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i * width + j] = if fa[i] == fb[j] {
                    table[(i + 1) * width + j + 1] + 1
                } else {
                    table[(i + 1) * width + j].max(table[i * width + j + 1])
                };
            }
        }
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if fa[i] == fb[j] {
                out.push((i, j));
                i += 1;
                j += 1;
            } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        out
    }

    /// One pass: each old child takes the first equal new child after the
    /// last one taken.
    fn greedy(&self, a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
        let mut places: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (j, index) in b.iter().enumerate() {
            places
                .entry(Self::fingerprint(self.new, *index))
                .or_default()
                .push_back(j);
        }
        let mut out = Vec::new();
        let mut next_free = 0;
        for (i, index) in a.iter().enumerate() {
            let Some(queue) = places.get_mut(Self::fingerprint(self.old, *index)) else {
                continue;
            };
            while queue.front().is_some_and(|j| *j < next_free) {
                queue.pop_front();
            }
            if let Some(j) = queue.pop_front() {
                out.push((i, j));
                next_free = j + 1;
            }
        }
        out
    }

    /// Children between two anchors: pair the ones of the same kind and
    /// name in order; the rest were removed or added.
    fn gap(&self, a: &[u32], b: &[u32], steps: &mut Vec<Step>) {
        let mut j = 0;
        for o in a {
            let found = self.old.node(*o).and_then(|x| {
                b[j..]
                    .iter()
                    .position(|n| self.new.node(*n).is_some_and(|y| same_shape(x, y)))
            });
            match found {
                Some(offset) => {
                    steps.extend(b[j..j + offset].iter().map(|n| Step::Added(*n)));
                    steps.push(Step::Pair(*o, b[j + offset]));
                    j += offset + 1;
                }
                None => steps.push(Step::Removed(*o)),
            }
        }
        steps.extend(b[j..].iter().map(|n| Step::Added(*n)));
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

    use super::*;

    fn snap(html: &str) -> DomSnapshot {
        snapshot_from_html(html, None, &SnapshotOptions::default())
    }

    fn page(body: &str) -> DomSnapshot {
        snap(&format!(
            "<!doctype html><html><head><title>t</title></head><body>{body}</body></html>"
        ))
    }

    #[test]
    fn identical_documents() {
        let a = page("<p>one</p><p>two</p>");
        let b = page("<p>one</p><p>two</p>");
        let set = diff(&a, &b);
        assert!(set.identical);
        assert!(!set.text_changed);
        assert_eq!(set.counts.total(), 0);
        assert!(set.changes.is_empty());
        assert!(!set.truncated);
    }

    #[test]
    fn a_text_edit_is_one_change_at_the_text_node() {
        let a = page("<div><p>one</p><p>two</p></div>");
        let b = page("<div><p>one</p><p>2</p></div>");
        let set = diff(&a, &b);
        assert!(!set.identical);
        assert!(set.text_changed);
        assert_eq!(set.counts.total(), 1, "{:#?}", set.changes);
        let change = &set.changes[0];
        assert_eq!(change.kind, ChangeKind::TextChanged);
        assert_eq!(change.node_kind, NodeKind::Text);
        assert_eq!(change.old_text.as_deref(), Some("two"));
        assert_eq!(change.new_text.as_deref(), Some("2"));
        assert!(change.path.ends_with("/p[2]/text()[1]"), "{}", change.path);
        assert_eq!(
            b.index_of(&change.id).and_then(|i| b.node(i)).unwrap().path,
            change.path
        );
    }

    #[test]
    fn an_attribute_edit_lists_added_removed_and_changed() {
        let a = page(r#"<a href="/a" class="x" title="old">link</a>"#);
        let b = page(r#"<a href="/b" title="old" rel="nofollow">link</a>"#);
        let set = diff(&a, &b);
        assert_eq!(set.counts.attrs_changed, 1);
        assert_eq!(set.counts.total(), 1);
        assert!(!set.text_changed);
        let change = &set.changes[0];
        assert_eq!(change.kind, ChangeKind::AttrsChanged);
        assert_eq!(change.tag.as_deref(), Some("a"));
        let find = |name: &str| change.attrs.iter().find(|a| a.name == name).unwrap();
        assert_eq!(find("href").old.as_deref(), Some("/a"));
        assert_eq!(find("href").new.as_deref(), Some("/b"));
        assert_eq!(find("class").new, None);
        assert_eq!(find("rel").old, None);
        assert_eq!(find("rel").new.as_deref(), Some("nofollow"));
        assert_eq!(change.attrs.len(), 3);
    }

    #[test]
    fn attribute_order_alone_is_not_a_change() {
        let a = page(r#"<p id="x" class="y">t</p>"#);
        let b = page(r#"<p class="y" id="x">t</p>"#);
        let set = diff(&a, &b);
        assert_eq!(set.counts.total(), 0, "{:#?}", set.changes);
    }

    #[test]
    fn an_insertion_in_the_middle_is_one_added() {
        let a = page("<p>one</p><p>two</p><p>three</p><p>four</p>");
        let b = page("<p>one</p><p>two</p><p>new</p><p>three</p><p>four</p>");
        let set = diff(&a, &b);
        assert_eq!(set.counts.added, 1, "{:#?}", set.changes);
        assert_eq!(set.counts.total(), 1, "{:#?}", set.changes);
        let change = &set.changes[0];
        assert_eq!(change.kind, ChangeKind::Added);
        assert_eq!(change.tag.as_deref(), Some("p"));
        assert_eq!(change.new_text.as_deref(), Some("new"));
        assert!(change.path.ends_with("/body[1]/p[3]"), "{}", change.path);
        assert!(set.text_changed);
    }

    #[test]
    fn an_insertion_at_the_front_of_changed_siblings() {
        // The first old paragraph also changes: one added, one text change.
        let a = page("<p>one</p><p>two</p><p>three</p>");
        let b = page("<h2>head</h2><p>ONE</p><p>two</p><p>three</p>");
        let set = diff(&a, &b);
        assert_eq!(set.counts.added, 1, "{:#?}", set.changes);
        assert_eq!(set.counts.text_changed, 1, "{:#?}", set.changes);
        assert_eq!(set.counts.total(), 2);
        assert_eq!(set.changes[0].kind, ChangeKind::Added);
        assert_eq!(set.changes[1].kind, ChangeKind::TextChanged);
        assert_eq!(set.changes[1].old_text.as_deref(), Some("one"));
        assert_eq!(set.changes[1].old_path, None);
    }

    #[test]
    fn a_shifted_node_reports_its_old_path() {
        let a = page("<p>a</p><p>b</p>");
        let b = page("<p>new</p><p>a</p><p>B</p>");
        let set = diff(&a, &b);
        assert_eq!(set.counts.total(), 2, "{:#?}", set.changes);
        assert_eq!(set.changes[0].kind, ChangeKind::Added);
        let edit = &set.changes[1];
        assert_eq!(edit.kind, ChangeKind::TextChanged);
        assert!(edit.path.ends_with("/p[3]/text()[1]"), "{}", edit.path);
        assert!(edit
            .old_path
            .as_deref()
            .unwrap()
            .ends_with("/p[2]/text()[1]"));
    }

    #[test]
    fn a_removal_is_one_removed_with_the_old_path() {
        let a = page("<ul><li>a</li><li>b <b>bold</b></li><li>c</li></ul>");
        let b = page("<ul><li>a</li><li>c</li></ul>");
        let set = diff(&a, &b);
        assert_eq!(set.counts.removed, 1, "{:#?}", set.changes);
        assert_eq!(set.counts.total(), 1);
        let change = &set.changes[0];
        assert_eq!(change.kind, ChangeKind::Removed);
        assert_eq!(change.old_text.as_deref(), Some("b bold"));
        assert!(change.path.ends_with("/ul[1]/li[2]"), "{}", change.path);
        assert!(a.index_of(&change.id).is_some());
    }

    #[test]
    fn a_move_is_a_removal_and_an_addition() {
        let a = page("<p>one</p><p>two</p><p>three</p>");
        let b = page("<p>two</p><p>three</p><p>one</p>");
        let set = diff(&a, &b);
        assert_eq!((set.counts.added, set.counts.removed), (1, 1));
        assert_eq!(set.counts.total(), 2);
    }

    #[test]
    fn password_and_hidden_values_are_not_shown() {
        let a = page(
            r#"<input type="password" name="p" value="hunter2"><input type="hidden" name="t" value="tok-1"><input type="text" name="u" value="ann">"#,
        );
        let b = page(
            r#"<input type="password" name="p" value="correct horse"><input type="hidden" name="t" value="tok-2"><input type="text" name="u" value="bob">"#,
        );
        let set = diff(&a, &b);
        assert_eq!(set.counts.attrs_changed, 3);
        let json = serde_json::to_string(&set).unwrap();
        for secret in ["hunter2", "correct horse", "tok-1", "tok-2"] {
            assert!(!json.contains(secret), "{secret} leaked: {json}");
        }
        assert!(json.contains("ann") && json.contains("bob"));
        let redacted: Vec<&AttrChange> = set
            .changes
            .iter()
            .flat_map(|c| &c.attrs)
            .filter(|a| a.redacted)
            .collect();
        assert_eq!(redacted.len(), 2);
        assert!(redacted
            .iter()
            .all(|a| a.name == "value" && a.old.is_none() && a.new.is_none()));
    }

    #[test]
    fn a_field_that_becomes_a_password_field_is_redacted_too() {
        let a = page(r#"<input type="text" value="visible-secret">"#);
        let b = page(r#"<input type="password" value="other-secret">"#);
        let json = serde_json::to_string(&diff(&a, &b)).unwrap();
        assert!(
            !json.contains("visible-secret") && !json.contains("other-secret"),
            "{json}"
        );
    }

    #[test]
    fn the_cap_limits_the_list_but_not_the_counts() {
        let old: String = (0..50).map(|i| format!("<p>old {i}</p>")).collect();
        let new: String = (0..50).map(|i| format!("<p>new {i}</p>")).collect();
        let options = DiffOptions {
            max_changes: 7,
            max_text_chars: 5,
        };
        let set = diff_with(&page(&old), &page(&new), &options);
        assert_eq!(set.counts.text_changed, 50);
        assert_eq!(set.changes.len(), 7);
        assert!(set.truncated);
        assert_eq!(set.changes[0].new_text.as_deref(), Some("new 0"));
        let long = diff_with(
            &page("<p>aaaaaaaaaa</p>"),
            &page("<p>ééééééééé</p>"),
            &options,
        );
        assert_eq!(long.changes[0].new_text.as_deref(), Some("ééééé…"));
    }

    #[test]
    fn a_different_root_element_is_removed_and_added() {
        let a = snap("<p>x</p>");
        let b = snap("<p>x</p><!-- note -->");
        let set = diff(&a, &b);
        assert_eq!(set.counts.added, 1, "{:#?}", set.changes);
        assert_eq!(set.changes[0].node_kind, NodeKind::Comment);
        assert!(!set.text_changed);
    }

    fn big(rows: usize, edit: Option<usize>, insert: Option<usize>) -> DomSnapshot {
        let mut body = String::new();
        for i in 0..rows {
            if insert == Some(i) {
                body.push_str("<section><h2>inserted</h2><p>fresh</p></section>");
            }
            let text = if edit == Some(i) { "edited" } else { "same" };
            body.push_str(&format!(
                "<section id=\"s{i}\"><h2>Title {i}</h2><p>{text} <a href=\"/x/{i}\">link</a></p><ul><li>a</li><li>b</li></ul></section>"
            ));
        }
        page(&body)
    }

    #[test]
    fn a_large_document_with_a_small_change_is_fast() {
        let a = big(20_000, None, None);
        let b = big(20_000, Some(12_345), Some(700));
        assert!(a.len() > 200_000);
        let started = Instant::now();
        let set = diff(&a, &b);
        let took = started.elapsed();
        assert_eq!(set.counts.added, 1, "{:#?}", set.changes);
        assert_eq!(set.counts.text_changed, 1, "{:#?}", set.changes);
        assert_eq!(set.counts.total(), 2);
        println!("diff of {} nodes took {took:?}", a.len());
        assert!(took < Duration::from_secs(10), "took {took:?}");
    }

    #[test]
    fn many_children_past_the_lcs_budget_use_the_greedy_match() {
        // 1,200 changed children on each side: 1.44 M cells, over the budget.
        let old: String = (0..1200).map(|i| format!("<p>{i}</p>")).collect();
        let new: String = (0..1200)
            .map(|i| {
                if i % 2 == 0 {
                    format!("<p>{i}</p>")
                } else {
                    format!("<p>{i}!</p>")
                }
            })
            .collect();
        let a = page(&format!("<p>first</p>{old}"));
        let b = page(&format!("<p>FIRST</p>{new}<p>last</p>"));
        let set = diff_with(
            &a,
            &b,
            &DiffOptions {
                max_changes: 5000,
                max_text_chars: 20,
            },
        );
        assert_eq!(set.counts.text_changed, 601, "{:?}", set.counts);
        assert_eq!(set.counts.added, 1);
        assert_eq!(set.counts.removed, 0);
    }
}
