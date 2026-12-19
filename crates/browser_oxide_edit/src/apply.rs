//! Apply a [`ChangeSet`] to a copy of a document and check the result.

use std::collections::HashMap;

use browser_oxide_snapshot::{
    snapshot_from_html, Attr, DomSnapshot, NodeKind, SnapNode, SnapshotOptions,
};

use crate::model::{AppliedOp, ChangeSet, Op, PatchResult, ReasonCode, RefusedOp, Verification};
use crate::util::{browser_trim, url_is_safe, URL_ATTRS};

/// Longest `before`/`after` text kept in a result.
const MAX_RECORDED_CHARS: usize = 2000;
/// Must match the snapshot builder: past this length a path is anchored on
/// the parent's id.
const MAX_PATH_LEN: usize = 2048;

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
/// Elements whose text is never written.
const RAW_TEXT: &[&str] = &[
    "script",
    "style",
    "iframe",
    "noscript",
    "template",
    "xmp",
    "noembed",
    "noframes",
    "plaintext",
];
/// Attributes that load, run or loosen something and are never written.
const UNSAFE_ATTRS: &[&str] = &[
    "srcdoc",
    "http-equiv",
    "sandbox",
    "allow",
    "nonce",
    "integrity",
];

type Refusal = (ReasonCode, String);

fn refuse<T>(code: ReasonCode, reason: impl Into<String>) -> Result<T, Refusal> {
    Err((code, reason.into()))
}

/// What to look at in the fresh parse for one applied operation.
enum Check {
    Attr { node: u32, name: String },
    Text { node: u32 },
    Children { parent: u32 },
}

struct Done {
    before: Option<String>,
    after: Option<String>,
    check: Check,
}

fn record(text: &str) -> String {
    match text.char_indices().nth(MAX_RECORDED_CHARS) {
        None => text.to_string(),
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}

/// Line ends as the HTML parser will read them back.
fn normalise_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

struct Editor<'a> {
    original: &'a DomSnapshot,
    doc: DomSnapshot,
    /// Per node of `doc`: detached from the document.
    removed: Vec<bool>,
    ids: HashMap<&'a str, u32>,
}

impl<'a> Editor<'a> {
    fn new(original: &'a DomSnapshot) -> Self {
        let mut ids = HashMap::with_capacity(original.nodes.len());
        for (i, node) in original.nodes.iter().enumerate() {
            ids.entry(node.id.as_str()).or_insert(i as u32);
        }
        Self {
            original,
            doc: original.clone(),
            removed: vec![false; original.nodes.len()],
            ids,
        }
    }

    fn is_html(&self, index: u32, name: &str) -> bool {
        self.doc.node(index).is_some_and(|n| {
            n.kind == NodeKind::Element && n.ns.is_none() && n.tag.as_deref() == Some(name)
        })
    }

    fn is_html_element(&self, index: u32) -> bool {
        self.doc
            .node(index)
            .is_some_and(|n| n.kind == NodeKind::Element && n.ns.is_none())
    }

    fn kind(&self, index: u32) -> Option<NodeKind> {
        self.doc.node(index).map(|n| n.kind)
    }

    fn tag(&self, index: u32) -> &str {
        self.doc
            .node(index)
            .and_then(|n| n.tag.as_deref())
            .unwrap_or("")
    }

    /// The node and its ancestors, nearest first.
    fn chain(&self, index: u32) -> Vec<u32> {
        let mut out = vec![index];
        let mut current = self.doc.node(index).and_then(|n| n.parent);
        while let Some(p) = current {
            out.push(p);
            if out.len() > self.doc.nodes.len() {
                break;
            }
            current = self.doc.node(p).and_then(|n| n.parent);
        }
        out
    }

    fn detach_subtree(&mut self, index: u32) {
        let mut all = self.doc.descendants(index);
        all.push(index);
        for i in all {
            if let Some(flag) = self.removed.get_mut(i as usize) {
                *flag = true;
            }
        }
    }

    fn push_node(&mut self, node: SnapNode) -> u32 {
        let index = self.doc.nodes.len() as u32;
        self.doc.nodes.push(node);
        self.removed.push(false);
        index
    }

    fn new_text(&mut self, parent: u32, text: &str) -> u32 {
        self.push_node(SnapNode {
            id: String::new(),
            kind: NodeKind::Text,
            tag: None,
            ns: None,
            attrs: Vec::new(),
            text: Some(text.to_string()),
            parent: Some(parent),
            children: Vec::new(),
            path: String::new(),
            fingerprint: String::new(),
            bbox: None,
        })
    }

    /// Replace everything under an element with one text node (or nothing
    /// for empty text).
    fn replace_children(&mut self, element: u32, text: &str) {
        let children = self
            .doc
            .node(element)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        for c in children {
            self.detach_subtree(c);
        }
        let mut kids = Vec::new();
        if !text.is_empty() {
            kids.push(self.new_text(element, text));
        }
        if let Some(node) = self.doc.nodes.get_mut(element as usize) {
            node.children = kids;
        }
    }

    /// Take a node out of its parent, joining the text nodes it separated.
    fn remove_from_parent(&mut self, index: u32) -> Option<u32> {
        let parent = self.doc.node(index)?.parent?;
        self.detach_subtree(index);
        let siblings = self.doc.node(parent)?.children.clone();
        let at = siblings.iter().position(|c| *c == index)?;
        let before = at.checked_sub(1).and_then(|i| siblings.get(i)).copied();
        let after = siblings.get(at + 1).copied();
        let mut kept: Vec<u32> = siblings.iter().copied().filter(|c| *c != index).collect();
        if let (Some(b), Some(a)) = (before, after) {
            if self.kind(b) == Some(NodeKind::Text) && self.kind(a) == Some(NodeKind::Text) {
                let tail = self
                    .doc
                    .node(a)
                    .and_then(|n| n.text.clone())
                    .unwrap_or_default();
                if let Some(node) = self.doc.nodes.get_mut(b as usize) {
                    node.text.get_or_insert_with(String::new).push_str(&tail);
                }
                if let Some(flag) = self.removed.get_mut(a as usize) {
                    *flag = true;
                }
                kept.retain(|c| *c != a);
            }
        }
        if let Some(node) = self.doc.nodes.get_mut(parent as usize) {
            node.children = kept;
        }
        Some(parent)
    }

    fn set_attr(&mut self, index: u32, name: &str, value: &str) -> Option<String> {
        let node = self.doc.nodes.get_mut(index as usize)?;
        match node
            .attrs
            .iter_mut()
            .find(|a| a.name.eq_ignore_ascii_case(name))
        {
            Some(attr) => Some(std::mem::replace(&mut attr.value, value.to_string())),
            None => {
                node.attrs.push(Attr {
                    name: name.to_string(),
                    value: value.to_string(),
                });
                None
            }
        }
    }

    fn html_element(&self) -> Option<u32> {
        let root = self.doc.node(DomSnapshot::ROOT)?;
        root.children
            .iter()
            .copied()
            .find(|c| self.is_html(*c, "html"))
    }

    /// Find the target and run the checks every operation shares.
    fn locate(&self, target: &crate::model::Target, op: &Op) -> Result<u32, Refusal> {
        let Some(&index) = self.ids.get(target.id.as_str()) else {
            return refuse(
                ReasonCode::UnknownTarget,
                format!("no node has the id {:?}", record(&target.id)),
            );
        };
        if let Some(expected) = &target.fingerprint {
            let actual = self
                .original
                .node(index)
                .map(|n| n.fingerprint.as_str())
                .unwrap_or("");
            if expected != actual {
                return refuse(
                    ReasonCode::FingerprintMismatch,
                    "the node is not as it was when the edit was written",
                );
            }
        }
        if self.removed.get(index as usize).copied().unwrap_or(true) {
            return refuse(
                ReasonCode::TargetRemoved,
                "an earlier operation removed the target",
            );
        }
        let chain = self.chain(index);
        if chain
            .iter()
            .any(|i| self.kind(*i) == Some(NodeKind::ShadowRoot))
        {
            return refuse(
                ReasonCode::NotSerialised,
                "the target is in a shadow root, which is not written out",
            );
        }
        // SetTitle only needs the target to exist.
        if matches!(op, Op::SetTitle { .. }) {
            return Ok(index);
        }
        let scripty = |i: &u32| {
            self.kind(*i) == Some(NodeKind::Element) && matches!(self.tag(*i), "script" | "style")
        };
        let removing_the_element = matches!(op, Op::RemoveNode) && scripty(&index);
        let inside = if removing_the_element {
            chain.iter().skip(1).any(scripty)
        } else {
            chain.iter().any(scripty)
        };
        if inside {
            return refuse(
                ReasonCode::InsideScriptOrStyle,
                "script and style elements are not edited; they can only be removed whole",
            );
        }
        Ok(index)
    }

    fn check_attribute(&self, index: u32, name: &str, value: &str) -> Result<(), Refusal> {
        if name.starts_with("on") {
            return refuse(
                ReasonCode::EventHandler,
                format!("{name} is an event handler and would run script"),
            );
        }
        if UNSAFE_ATTRS.contains(&name) {
            return refuse(
                ReasonCode::UnsafeAttribute,
                format!("{name} can load or run content and is not written"),
            );
        }
        if name == "content"
            && self.is_html(index, "meta")
            && self.doc.attr(index, "http-equiv").is_some()
        {
            return refuse(
                ReasonCode::UnsafeAttribute,
                "the content of a meta http-equiv element is not written",
            );
        }
        if name == "style" {
            let compact: String = value
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let fetches = [
                "url(",
                "expression(",
                "@import",
                "javascript:",
                "behavior:",
                "-moz-binding",
                "image-set(",
                "\\",
                "/*",
            ]
            .iter()
            .any(|needle| compact.contains(needle));
            if fetches {
                return refuse(
                    ReasonCode::UnsafeAttribute,
                    "the style value can load or run content",
                );
            }
        }
        if URL_ATTRS.contains(&name) {
            let safe = match name {
                "srcset" => value.split(',').all(|candidate| {
                    candidate
                        .split_ascii_whitespace()
                        .next()
                        .is_none_or(url_is_safe)
                }),
                "ping" => value.split_ascii_whitespace().all(url_is_safe),
                _ => url_is_safe(value),
            };
            if !safe {
                return refuse(
                    ReasonCode::UnsafeUrl,
                    format!(
                        "{name} takes http, https, mailto, tel or a relative address, not {:?}",
                        record(&browser_trim(value))
                            .chars()
                            .take(40)
                            .collect::<String>()
                    ),
                );
            }
        }
        Ok(())
    }

    fn run(&mut self, index: u32, op: &Op) -> Result<Done, Refusal> {
        match op {
            Op::SetAttribute { name, value } => {
                if self.kind(index) != Some(NodeKind::Element) {
                    return refuse(ReasonCode::WrongTarget, "only elements have attributes");
                }
                let name = attribute_name(name)?;
                let value = text_value(value)?;
                self.check_attribute(index, &name, &value)?;
                let before = self.set_attr(index, &name, &value);
                Ok(Done {
                    before: before.as_deref().map(record),
                    after: Some(record(&value)),
                    check: Check::Attr { node: index, name },
                })
            }
            Op::RemoveAttribute { name } => {
                if self.kind(index) != Some(NodeKind::Element) {
                    return refuse(ReasonCode::WrongTarget, "only elements have attributes");
                }
                let name = attribute_name(name)?;
                let mut before = None;
                if let Some(node) = self.doc.nodes.get_mut(index as usize) {
                    if let Some(at) = node
                        .attrs
                        .iter()
                        .position(|a| a.name.eq_ignore_ascii_case(&name))
                    {
                        before = Some(node.attrs.remove(at).value);
                    }
                }
                Ok(Done {
                    before: before.as_deref().map(record),
                    after: None,
                    check: Check::Attr { node: index, name },
                })
            }
            Op::SetText { text } => self.set_text(index, text),
            Op::RemoveNode => self.remove_node(index),
            Op::SetAlt { text } => {
                let takes_alt = self.is_html(index, "img")
                    || self.is_html(index, "area")
                    || (self.is_html(index, "input")
                        && self
                            .doc
                            .attr(index, "type")
                            .is_some_and(|t| t.eq_ignore_ascii_case("image")));
                if !takes_alt {
                    return refuse(
                        ReasonCode::WrongTarget,
                        "alternative text goes on img, area and input type=image",
                    );
                }
                let value = text_value(text)?;
                let before = self.set_attr(index, "alt", &value);
                Ok(Done {
                    before: before.as_deref().map(record),
                    after: Some(record(&value)),
                    check: Check::Attr {
                        node: index,
                        name: "alt".to_string(),
                    },
                })
            }
            Op::SetLang { lang } => {
                let element = match self.kind(index) {
                    Some(NodeKind::Document) => self.html_element(),
                    Some(NodeKind::Element) => Some(index),
                    _ => None,
                };
                let Some(element) = element else {
                    return refuse(
                        ReasonCode::WrongTarget,
                        "a language goes on an element or on the document",
                    );
                };
                let lang = lang.trim();
                if !is_language_tag(lang) {
                    return refuse(
                        ReasonCode::InvalidLang,
                        format!(
                            "{:?} is not a language tag such as en or pt-BR",
                            record(lang)
                        ),
                    );
                }
                let before = self.set_attr(element, "lang", lang);
                Ok(Done {
                    before: before.as_deref().map(record),
                    after: Some(lang.to_string()),
                    check: Check::Attr {
                        node: element,
                        name: "lang".to_string(),
                    },
                })
            }
            Op::SetTitle { text } => self.set_title(text),
        }
    }

    fn set_text(&mut self, index: u32, text: &str) -> Result<Done, Refusal> {
        let text = text_value(text)?;
        match self.kind(index) {
            Some(NodeKind::Text) => {
                let parent = self.doc.node(index).and_then(|n| n.parent);
                if let Some(p) = parent {
                    if self.kind(p) == Some(NodeKind::Element) && RAW_TEXT.contains(&self.tag(p)) {
                        return refuse(
                            ReasonCode::RawTextElement,
                            format!("the text of {} is not written", self.tag(p)),
                        );
                    }
                }
                let before = self.doc.node(index).and_then(|n| n.text.clone());
                if text.is_empty() {
                    let Some(parent) = self.remove_from_parent(index) else {
                        return refuse(ReasonCode::WrongTarget, "the text node has no parent");
                    };
                    return Ok(Done {
                        before: before.as_deref().map(record),
                        after: None,
                        check: Check::Children { parent },
                    });
                }
                if let Some(node) = self.doc.nodes.get_mut(index as usize) {
                    node.text = Some(text.clone());
                }
                Ok(Done {
                    before: before.as_deref().map(record),
                    after: Some(record(&text)),
                    check: Check::Text { node: index },
                })
            }
            Some(NodeKind::Element) => {
                let tag = self.tag(index).to_string();
                let html = self.is_html_element(index);
                if RAW_TEXT.contains(&tag.as_str()) {
                    return refuse(
                        ReasonCode::RawTextElement,
                        format!("the text of {tag} is not written"),
                    );
                }
                if html && matches!(tag.as_str(), "html" | "head") {
                    return refuse(
                        ReasonCode::ProtectedNode,
                        format!("the content of {tag} cannot be replaced by text"),
                    );
                }
                if html && VOID.contains(&tag.as_str()) {
                    return refuse(
                        ReasonCode::WrongTarget,
                        format!("{tag} cannot have content"),
                    );
                }
                let before = self.doc.text_content(index);
                self.replace_children(index, &text);
                Ok(Done {
                    before: (!before.is_empty()).then(|| record(&before)),
                    after: (!text.is_empty()).then(|| record(&text)),
                    check: Check::Text { node: index },
                })
            }
            _ => refuse(
                ReasonCode::WrongTarget,
                "text can be set on an element or a text node",
            ),
        }
    }

    fn remove_node(&mut self, index: u32) -> Result<Done, Refusal> {
        match self.kind(index) {
            Some(NodeKind::Element) => {
                if self.is_html_element(index)
                    && matches!(self.tag(index), "html" | "head" | "body")
                {
                    return refuse(
                        ReasonCode::ProtectedNode,
                        format!("{} cannot be removed", self.tag(index)),
                    );
                }
            }
            Some(NodeKind::Text | NodeKind::Comment) => {}
            Some(NodeKind::Document | NodeKind::Doctype) => {
                return refuse(
                    ReasonCode::ProtectedNode,
                    "the document and its doctype cannot be removed",
                );
            }
            _ => {
                return refuse(ReasonCode::WrongTarget, "this kind of node is not removed");
            }
        }
        let before = self.doc.outer_html(index);
        let Some(parent) = self.remove_from_parent(index) else {
            return refuse(ReasonCode::WrongTarget, "the node has no parent");
        };
        Ok(Done {
            before: Some(record(&before)),
            after: None,
            check: Check::Children { parent },
        })
    }

    fn set_title(&mut self, text: &str) -> Result<Done, Refusal> {
        let text = text_value(text)?;
        let head = self.html_element().and_then(|html| {
            self.doc
                .node(html)?
                .children
                .iter()
                .copied()
                .find(|c| self.is_html(*c, "head"))
        });
        let Some(head) = head else {
            return refuse(ReasonCode::WrongTarget, "the document has no head element");
        };
        let existing = self.doc.node(head).and_then(|n| {
            n.children
                .iter()
                .copied()
                .find(|c| self.is_html(*c, "title"))
        });
        let (title, before) = match existing {
            Some(title) => (title, Some(self.doc.text_content(title))),
            None => {
                let title = self.push_node(SnapNode {
                    id: String::new(),
                    kind: NodeKind::Element,
                    tag: Some("title".to_string()),
                    ns: None,
                    attrs: Vec::new(),
                    text: None,
                    parent: Some(head),
                    children: Vec::new(),
                    path: String::new(),
                    fingerprint: String::new(),
                    bbox: None,
                });
                if let Some(node) = self.doc.nodes.get_mut(head as usize) {
                    node.children.push(title);
                }
                (title, None)
            }
        };
        self.replace_children(title, &text);
        Ok(Done {
            before: before.as_deref().map(record),
            after: Some(record(&text)),
            check: Check::Text { node: title },
        })
    }
}

fn attribute_name(name: &str) -> Result<String, Refusal> {
    let valid = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
        && name.len() <= 256;
    if !valid {
        return refuse(
            ReasonCode::InvalidAttributeName,
            format!(
                "{:?} is not an attribute name",
                record(name).chars().take(60).collect::<String>()
            ),
        );
    }
    Ok(name.to_ascii_lowercase())
}

fn text_value(text: &str) -> Result<String, Refusal> {
    if text.contains('\0') {
        return refuse(
            ReasonCode::InvalidValue,
            "the value contains a NUL character, which HTML cannot hold",
        );
    }
    Ok(normalise_newlines(text))
}

/// A well-formed language tag: letters first, then subtags of letters and
/// digits, each one to eight characters.
fn is_language_tag(lang: &str) -> bool {
    let mut parts = lang.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    let primary = (2..=8).contains(&first.len()) && first.chars().all(|c| c.is_ascii_alphabetic());
    let x_private = first.eq_ignore_ascii_case("x") || first.eq_ignore_ascii_case("i");
    if !(primary || x_private) {
        return false;
    }
    let mut rest = 0;
    for part in parts {
        rest += 1;
        if !(1..=8).contains(&part.len()) || !part.chars().all(|c| c.is_ascii_alphanumeric()) {
            return false;
        }
    }
    (primary || rest > 0) && lang.len() <= 64
}

// --- verification --------------------------------------------------------

fn fnv_id(path: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_bytes().iter().copied().chain(std::iter::once(0xff)) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("n{hash:016x}")
}

/// The path each live node of the edited copy will have once the result is
/// parsed again, by the snapshot builder's own rule.
fn expected_paths(editor: &Editor<'_>, keep_comments: bool) -> Vec<Option<String>> {
    let doc = &editor.doc;
    let mut paths: Vec<Option<String>> = vec![None; doc.nodes.len()];
    if doc.nodes.is_empty() {
        return paths;
    }
    paths[0] = Some(String::new());
    let mut stack = vec![DomSnapshot::ROOT];
    while let Some(parent) = stack.pop() {
        let Some(parent_path) = paths[parent as usize].clone() else {
            continue;
        };
        let Some(node) = doc.node(parent) else {
            continue;
        };
        let prefix = if parent_path.len() < MAX_PATH_LEN {
            parent_path
        } else {
            format!("#{}", fnv_id(&parent_path))
        };
        let mut counters: HashMap<String, u32> = HashMap::new();
        let mut previous_was_text = false;
        for &child in &node.children {
            let Some(c) = doc.node(child) else { continue };
            let step = match c.kind {
                NodeKind::Element => c.tag.clone().unwrap_or_default(),
                NodeKind::Text => "text()".to_string(),
                NodeKind::Comment => {
                    if !keep_comments {
                        continue;
                    }
                    "comment()".to_string()
                }
                NodeKind::Doctype => "doctype()".to_string(),
                // Not written out, so not in the fresh parse.
                NodeKind::ShadowRoot => continue,
                NodeKind::Fragment => "fragment()".to_string(),
                NodeKind::Document => "document()".to_string(),
            };
            // Text nodes that touch are one node after parsing.
            let is_text = c.kind == NodeKind::Text;
            if is_text && previous_was_text {
                continue;
            }
            previous_was_text = is_text;
            let n = counters.entry(step.clone()).or_insert(0);
            *n += 1;
            paths[child as usize] = Some(format!("{prefix}/{step}[{n}]"));
            stack.push(child);
        }
    }
    paths
}

/// The children of a node as `(kind, tag)`, with runs of text as one entry.
fn child_shape(doc: &DomSnapshot, index: u32, keep_comments: bool) -> Vec<(NodeKind, String)> {
    let mut out: Vec<(NodeKind, String)> = Vec::new();
    let Some(node) = doc.node(index) else {
        return out;
    };
    for &child in &node.children {
        let Some(c) = doc.node(child) else { continue };
        match c.kind {
            NodeKind::Comment if !keep_comments => continue,
            NodeKind::ShadowRoot => continue,
            NodeKind::Text if out.last().is_some_and(|l| l.0 == NodeKind::Text) => continue,
            _ => {}
        }
        out.push((c.kind, c.tag.clone().unwrap_or_default()));
    }
    out
}

fn verify(
    editor: &Editor<'_>,
    fresh: &DomSnapshot,
    paths: &[Option<String>],
    by_path: &HashMap<&str, u32>,
    keep_comments: bool,
    check: &Check,
) -> (bool, String) {
    let node = match check {
        Check::Attr { node, .. } | Check::Text { node } => *node,
        Check::Children { parent } => *parent,
    };
    if editor.removed.get(node as usize).copied().unwrap_or(true) {
        return (
            true,
            "a later operation removed this part of the document".to_string(),
        );
    }
    let found = paths
        .get(node as usize)
        .and_then(|p| p.as_deref())
        .and_then(|p| by_path.get(p).copied());
    let Some(found) = found else {
        return (
            false,
            "the parser did not keep the node where it was written".to_string(),
        );
    };
    let (Some(wrote), Some(read)) = (editor.doc.node(node), fresh.node(found)) else {
        return (false, "the node could not be read back".to_string());
    };
    if wrote.kind != read.kind || wrote.tag != read.tag {
        return (
            false,
            "the parser reads a different node at this place".to_string(),
        );
    }
    match check {
        Check::Attr { name, .. } => {
            let wrote = editor.doc.attr(node, name);
            let read = fresh.attr(found, name);
            if wrote == read {
                match read {
                    Some(_) => (true, format!("{name} reads back as written")),
                    None => (true, format!("{name} is absent")),
                }
            } else {
                (false, format!("{name} does not read back as written"))
            }
        }
        Check::Text { .. } => {
            let wrote = if wrote.kind == NodeKind::Text {
                wrote.text.clone().unwrap_or_default()
            } else {
                editor.doc.text_content(node)
            };
            let read = if read.kind == NodeKind::Text {
                read.text.clone().unwrap_or_default()
            } else {
                fresh.text_content(found)
            };
            if wrote == read {
                (true, "the text reads back as written".to_string())
            } else {
                (false, "the parser moved or changed the text".to_string())
            }
        }
        Check::Children { .. } => {
            if child_shape(&editor.doc, node, keep_comments)
                == child_shape(fresh, found, keep_comments)
            {
                (true, "the node is gone".to_string())
            } else {
                (
                    false,
                    "the parent's content differs after parsing".to_string(),
                )
            }
        }
    }
}

/// Apply a change set with the default snapshot options.
///
/// See [`apply_with`].
pub fn apply(snapshot: &DomSnapshot, changes: &ChangeSet) -> PatchResult {
    apply_with(snapshot, changes, &SnapshotOptions::default())
}

/// Apply a change set to a copy of `snapshot`.
///
/// Operations run in order. One that is unsafe or does not fit is refused
/// with a reason and changes nothing; the others still run. The result is
/// serialised, parsed again with `options` (and the same URL), and every
/// applied operation is checked against that fresh parse. `snapshot` itself
/// is not changed.
pub fn apply_with(
    snapshot: &DomSnapshot,
    changes: &ChangeSet,
    options: &SnapshotOptions,
) -> PatchResult {
    let mut editor = Editor::new(snapshot);
    let mut applied = Vec::new();
    let mut refused = Vec::new();
    let mut checks = Vec::new();

    let stale = match (&changes.base_fingerprint, snapshot.node(DomSnapshot::ROOT)) {
        (Some(base), Some(root)) => *base != root.fingerprint,
        (Some(_), None) => true,
        (None, _) => false,
    };

    for (index, operation) in changes.operations.iter().enumerate() {
        let kind = operation.op.kind().to_string();
        let target = record(&operation.target.id);
        let outcome = if stale {
            refuse(
                ReasonCode::Stale,
                "the document changed since the edits were written",
            )
        } else {
            editor
                .locate(&operation.target, &operation.op)
                .and_then(|node| editor.run(node, &operation.op))
        };
        match outcome {
            Ok(done) => {
                applied.push(AppliedOp {
                    index,
                    kind,
                    target,
                    before: done.before,
                    after: done.after,
                });
                checks.push((index, done.check));
            }
            Err((reason_code, reason)) => refused.push(RefusedOp {
                index,
                kind,
                target,
                reason_code,
                reason,
            }),
        }
    }

    let html = editor.doc.outer_html(DomSnapshot::ROOT);
    let fresh = snapshot_from_html(&html, snapshot.source.url.as_deref(), options);

    let verified = if checks.is_empty() {
        Vec::new()
    } else {
        let paths = expected_paths(&editor, options.keep_comments);
        let by_path: HashMap<&str, u32> = fresh
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path.as_str(), i as u32))
            .collect();
        checks
            .iter()
            .map(|(index, check)| {
                let (ok, detail) = verify(
                    &editor,
                    &fresh,
                    &paths,
                    &by_path,
                    options.keep_comments,
                    check,
                );
                Verification {
                    index: *index,
                    ok,
                    detail,
                }
            })
            .collect()
    };

    PatchResult {
        applied,
        refused,
        html,
        snapshot: fresh,
        verified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tags() {
        for ok in ["en", "pt-BR", "zh-Hant-TW", "de-1996", "x-klingon", "EN"] {
            assert!(is_language_tag(ok), "{ok}");
        }
        for bad in [
            "",
            "e",
            "en_US",
            "en-",
            "-en",
            "en us",
            "toolongprimarytag",
            "x",
            "12",
        ] {
            assert!(!is_language_tag(bad), "{bad}");
        }
    }

    #[test]
    fn id_matches_the_snapshot_builder() {
        let snapshot = snapshot_from_html("<p>a</p>", None, &SnapshotOptions::default());
        for node in &snapshot.nodes {
            assert_eq!(fnv_id(&node.path), node.id);
        }
    }
}
