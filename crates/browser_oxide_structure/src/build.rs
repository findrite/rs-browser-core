//! Build a [`UniversalDocument`] from a DOM snapshot.

use std::collections::HashMap;

use browser_oxide_extract::{document_base, extract_forms, extract_metadata, is_hidden};
use browser_oxide_snapshot::{Backend, DomSnapshot, NodeKind as DomKind};
use serde_json::{Map, Value};
use url::Url;

use crate::model::{
    Bounds, CoverageGap, DocumentSource, Metadata, Node, NodeKind, Semantics, SourceRef,
    UniversalDocument, ENGINE_VERSION, SCHEMA_VERSION,
};

/// Limits for building a structure.
#[derive(Debug, Clone)]
pub struct StructureOptions {
    /// Stop after this many nodes; the gap is reported in `coverage`.
    pub max_nodes: usize,
    /// Longest text kept on one node, in characters.
    pub max_text_chars: usize,
}

impl Default for StructureOptions {
    fn default() -> Self {
        Self {
            max_nodes: 200_000,
            max_text_chars: 4_000,
        }
    }
}

/// Elements that are phrasing content and have no kind of their own.
const PHRASING: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "big", "cite", "code", "del", "dfn", "em", "font", "i", "ins",
    "kbd", "label", "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time",
    "tt", "u", "var",
];
/// Elements [`is_hidden`] treats as never shown but that are nodes here.
const EMBEDDED: &[&str] = &["iframe", "object", "embed", "audio", "video", "svg"];
const LANDMARK_ROLES: &[&str] = &[
    "banner",
    "navigation",
    "main",
    "complementary",
    "contentinfo",
    "region",
    "search",
    "form",
    "article",
];

fn backend_name(backend: Backend) -> &'static str {
    match backend {
        Backend::Static => "static",
        Backend::Engine => "engine",
        Backend::Chromium => "chromium",
        Backend::Vision => "vision",
    }
}

fn fnv64(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

struct Element<'a> {
    tag: &'a str,
    foreign: bool,
}

fn element(snapshot: &DomSnapshot, index: u32) -> Option<Element<'_>> {
    let node = snapshot.node(index)?;
    if node.kind != DomKind::Element {
        return None;
    }
    Some(Element {
        tag: node.tag.as_deref()?,
        foreign: node.ns.is_some(),
    })
}

fn stated_role(snapshot: &DomSnapshot, index: u32) -> Option<String> {
    snapshot
        .attr(index, "role")?
        .split_ascii_whitespace()
        .next()
        .map(str::to_ascii_lowercase)
}

fn kind_of(snapshot: &DomSnapshot, index: u32) -> Option<NodeKind> {
    let el = element(snapshot, index)?;
    if el.foreign {
        return (el.tag == "svg").then_some(NodeKind::Image);
    }
    if let Some(role) = stated_role(snapshot, index) {
        match role.as_str() {
            "heading" => return Some(NodeKind::Heading),
            "img" => return Some(NodeKind::Image),
            "separator" => return Some(NodeKind::Separator),
            "link" => return Some(NodeKind::Link),
            r if LANDMARK_ROLES.contains(&r) && el.tag != "form" => return Some(NodeKind::Section),
            _ => {}
        }
    }
    Some(match el.tag {
        "header" | "nav" | "main" | "aside" | "footer" | "section" | "article" | "search"
        | "address" => NodeKind::Section,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => NodeKind::Heading,
        "p" => NodeKind::Paragraph,
        "ul" | "ol" | "dl" | "menu" => NodeKind::List,
        "li" | "dt" | "dd" => NodeKind::ListItem,
        "table" => NodeKind::Table,
        "tr" => NodeKind::TableRow,
        "td" | "th" => NodeKind::TableCell,
        "caption" | "figcaption" | "legend" => NodeKind::Caption,
        "figure" => NodeKind::Figure,
        "img" => NodeKind::Image,
        "a" if snapshot.attr(index, "href").is_some() => NodeKind::Link,
        "blockquote" => NodeKind::Blockquote,
        "pre" => NodeKind::Code,
        "hr" => NodeKind::Separator,
        "form" => NodeKind::Form,
        "input" | "select" | "textarea" | "button" => NodeKind::Control,
        "video" | "audio" => NodeKind::Media,
        "iframe" | "embed" | "object" => NodeKind::Frame,
        _ => return None,
    })
}

/// Kinds whose text is everything under them except their block children.
fn is_text_block(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Heading
            | NodeKind::Paragraph
            | NodeKind::Text
            | NodeKind::ListItem
            | NodeKind::TableCell
            | NodeKind::Caption
            | NodeKind::Blockquote
            | NodeKind::Link
    )
}

/// Kinds whose children are not walked.
fn is_atomic(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Image
            | NodeKind::Control
            | NodeKind::Media
            | NodeKind::Frame
            | NodeKind::Separator
            | NodeKind::Code
    )
}

fn hidden(snapshot: &DomSnapshot, index: u32) -> bool {
    match element(snapshot, index) {
        Some(el) if EMBEDDED.contains(&el.tag) => snapshot.attr(index, "hidden").is_some(),
        Some(_) => is_hidden(snapshot, index),
        None => false,
    }
}

fn is_blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

/// Collapse white space and drop control characters.
fn normalise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
        } else if !c.is_control() {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    out
}

/// Text under a node, leaving out hidden parts and every descendant that is
/// a node of its own, except links, whose text is part of the sentence.
fn own_text(snapshot: &DomSnapshot, index: u32) -> String {
    let mut out = String::new();
    let mut stack: Vec<u32> = snapshot
        .node(index)
        .map(|n| n.children.iter().rev().copied().collect())
        .unwrap_or_default();
    while let Some(i) = stack.pop() {
        let Some(node) = snapshot.node(i) else {
            continue;
        };
        match node.kind {
            DomKind::Text => {
                if let Some(text) = &node.text {
                    out.push_str(text);
                }
            }
            DomKind::Element => {
                if hidden(snapshot, i) {
                    continue;
                }
                match kind_of(snapshot, i) {
                    None | Some(NodeKind::Link) => {
                        if node.tag.as_deref() == Some("br") {
                            out.push(' ');
                        }
                        stack.extend(node.children.iter().rev());
                    }
                    // A block of its own: keep the words on each side apart.
                    Some(_) => out.push(' '),
                }
            }
            _ => {}
        }
    }
    normalise(&out)
}

/// Text nodes that are direct children.
fn direct_text(snapshot: &DomSnapshot, index: u32) -> String {
    let mut out = String::new();
    if let Some(node) = snapshot.node(index) {
        for child in &node.children {
            if let Some(c) = snapshot.node(*child) {
                if c.kind == DomKind::Text {
                    if let Some(text) = &c.text {
                        out.push_str(text);
                        out.push(' ');
                    }
                }
            }
        }
    }
    normalise(&out)
}

/// True when a generic container holds text or phrasing elements directly.
fn has_inline_content(snapshot: &DomSnapshot, index: u32) -> bool {
    let Some(node) = snapshot.node(index) else {
        return false;
    };
    node.children.iter().any(|child| {
        let Some(c) = snapshot.node(*child) else {
            return false;
        };
        match c.kind {
            DomKind::Text => c.text.as_deref().is_some_and(|t| !is_blank(t)),
            DomKind::Element => {
                c.ns.is_none()
                    && c.tag.as_deref().is_some_and(|t| PHRASING.contains(&t))
                    && kind_of(snapshot, *child).is_none()
            }
            _ => false,
        }
    })
}

fn attr(snapshot: &DomSnapshot, index: u32, name: &str) -> Option<String> {
    let value = normalise(snapshot.attr(index, name)?);
    (!value.is_empty()).then_some(value)
}

/// Resolve a reference: the absolute URL when it is `http`/`https`, and the
/// scheme when it is anything else.
fn resolve(raw: &str, base: Option<&Url>) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    let parsed = match Url::parse(trimmed) {
        Ok(url) => Some(url),
        Err(url::ParseError::RelativeUrlWithoutBase) => base.and_then(|b| b.join(trimmed).ok()),
        Err(_) => None,
    };
    match parsed {
        Some(url) if matches!(url.scheme(), "http" | "https") => (Some(url.into()), None),
        Some(url) => (None, Some(url.scheme().to_string())),
        None => (None, None),
    }
}

struct Builder<'a> {
    snapshot: &'a DomSnapshot,
    options: &'a StructureOptions,
    base: Option<Url>,
    id_counts: HashMap<&'a str, u32>,
    labels: HashMap<u32, String>,
    nodes: Vec<Node>,
    reading_order: Vec<String>,
    frames: usize,
    any_bbox: bool,
    full: bool,
}

struct Visit {
    dom: u32,
    parent: usize,
    text_context: bool,
    in_thead: bool,
}

impl<'a> Builder<'a> {
    fn cut(&self, text: String) -> (Option<String>, Option<u32>, bool) {
        if text.is_empty() {
            return (None, None, false);
        }
        let length = text.encode_utf16().count() as u32;
        match text.char_indices().nth(self.options.max_text_chars) {
            Some((end, _)) => (Some(text[..end].to_string()), Some(length), true),
            None => (Some(text), Some(length), false),
        }
    }

    fn link_target(
        &self,
        index: u32,
        name: &str,
        props: &mut Map<String, Value>,
    ) -> Option<String> {
        let raw = self.snapshot.attr(index, name)?;
        let (resolved, scheme) = resolve(raw, self.base.as_ref());
        if let Some(scheme) = scheme {
            props.insert(format!("{name}Scheme"), Value::String(scheme));
        }
        resolved
    }

    fn push(&mut self, index: u32, kind: NodeKind, parent: Option<usize>, text: String) -> usize {
        let snapshot = self.snapshot;
        let dom = &snapshot.nodes[index as usize];
        let tag = dom.tag.as_deref().unwrap_or("");
        let mut semantics = Semantics::default();
        let mut props = Map::new();
        if kind != NodeKind::Document {
            props.insert("tag".into(), Value::String(tag.to_string()));
            semantics.lang = attr(snapshot, index, "lang");
            semantics.title = attr(snapshot, index, "title");
            semantics.name = attr(snapshot, index, "aria-label");
            if snapshot
                .attr(index, "aria-hidden")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
            {
                props.insert("ariaHidden".into(), Value::Bool(true));
            }
        }
        let role = stated_role(snapshot, index);
        let copy = |props: &mut Map<String, Value>, from: &str, to: &str| {
            if let Some(value) = attr(snapshot, index, from) {
                props.insert(to.into(), Value::String(value));
            }
        };
        let flag = |props: &mut Map<String, Value>, from: &str, to: &str| {
            if snapshot.attr(index, from).is_some() {
                props.insert(to.into(), Value::Bool(true));
            }
        };
        match kind {
            NodeKind::Section => {
                semantics.role = Some(role.clone().unwrap_or_else(|| match tag {
                    "nav" => "navigation".into(),
                    "aside" => "complementary".into(),
                    other => other.to_string(),
                }));
            }
            NodeKind::Heading => {
                let from_tag = tag
                    .strip_prefix('h')
                    .and_then(|d| d.parse::<u8>().ok())
                    .filter(|l| (1..=6).contains(l));
                let from_aria = snapshot
                    .attr(index, "aria-level")
                    .and_then(|v| v.trim().parse::<u8>().ok())
                    .filter(|l| *l >= 1);
                let (level, source) = match (from_aria, from_tag) {
                    (Some(level), _) => (level, "ariaLevel"),
                    (None, Some(level)) => (level, "tag"),
                    // role=heading without aria-level is level 2 by the ARIA rules.
                    (None, None) => (2, "ariaDefault"),
                };
                semantics.level = Some(level);
                semantics.level_source = Some(source.into());
            }
            NodeKind::List => {
                semantics.ordered = Some(tag == "ol");
                copy(&mut props, "start", "start");
                flag(&mut props, "reversed", "reversed");
            }
            NodeKind::ListItem => {
                match tag {
                    "dt" => semantics.role = Some("term".into()),
                    "dd" => semantics.role = Some("description".into()),
                    _ => {}
                }
                copy(&mut props, "value", "value");
            }
            NodeKind::TableCell => {
                let scope = attr(snapshot, index, "scope").map(|s| s.to_ascii_lowercase());
                semantics.role = Some(
                    match (tag, scope.as_deref()) {
                        ("th", Some("row" | "rowgroup")) => "rowHeader",
                        ("th", _) => "columnHeader",
                        _ => "cell",
                    }
                    .into(),
                );
                for name in ["colspan", "rowspan", "scope", "headers"] {
                    copy(&mut props, name, name);
                }
            }
            NodeKind::Image => {
                if dom.ns.is_some() {
                    // Inline SVG: its name is its <title> child.
                    semantics.title = dom
                        .children
                        .iter()
                        .find(|c| {
                            snapshot.node(**c).and_then(|n| n.tag.as_deref()) == Some("title")
                        })
                        .map(|c| normalise(&snapshot.text_content(*c)))
                        .filter(|t| !t.is_empty());
                } else {
                    let alt = snapshot.attr(index, "alt").map(normalise);
                    let presentational = matches!(role.as_deref(), Some("presentation" | "none"));
                    if alt.as_deref() == Some("") || presentational {
                        semantics.decorative = Some(true);
                    }
                    semantics.alt_text = alt;
                    semantics.link_target = self.link_target(index, "src", &mut props);
                    copy(&mut props, "width", "width");
                    copy(&mut props, "height", "height");
                }
            }
            NodeKind::Link => {
                semantics.link_target = self.link_target(index, "href", &mut props);
                copy(&mut props, "rel", "rel");
            }
            NodeKind::Frame => {
                let source = if tag == "object" { "data" } else { "src" };
                semantics.link_target = self.link_target(index, source, &mut props);
                copy(&mut props, "sandbox", "sandbox");
                self.frames += 1;
            }
            NodeKind::Media => {
                semantics.link_target = self.link_target(index, "src", &mut props);
                flag(&mut props, "controls", "controls");
                flag(&mut props, "autoplay", "autoplay");
                flag(&mut props, "muted", "muted");
            }
            NodeKind::Form => {
                semantics.link_target = self.link_target(index, "action", &mut props);
                copy(&mut props, "method", "method");
            }
            NodeKind::Control => {
                // The value of a control is never copied: it may be a secret.
                let kind = if tag == "input" {
                    attr(snapshot, index, "type")
                        .map(|t| t.to_ascii_lowercase())
                        .unwrap_or_else(|| "text".into())
                } else {
                    tag.to_string()
                };
                props.insert("type".into(), Value::String(kind));
                copy(&mut props, "name", "fieldName");
                flag(&mut props, "required", "required");
                flag(&mut props, "disabled", "disabled");
                if let Some(label) = self.labels.get(&index) {
                    semantics.name = Some(label.clone());
                }
            }
            _ => {}
        }
        if semantics.role.is_none() && kind != NodeKind::Document {
            semantics.role = role;
        }

        let native_id = attr(snapshot, index, "id");
        let native_id_unique = snapshot
            .attr(index, "id")
            .and_then(|id| self.id_counts.get(id))
            .is_none_or(|count| *count <= 1);
        let bbox = dom.bbox.map(|b| {
            self.any_bbox = true;
            Bounds {
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
                from: backend_name(b.from).into(),
                confidence: match b.from {
                    Backend::Chromium => 1.0,
                    Backend::Engine => 0.3,
                    Backend::Static | Backend::Vision => 0.5,
                },
            }
        });
        let (text, text_length, text_cut) = self.cut(text);
        let position = self.nodes.len();
        if let Some(p) = parent {
            let child_id = dom.id.clone();
            self.nodes[p].children.push(child_id);
        }
        self.nodes.push(Node {
            id: dom.id.clone(),
            kind,
            source: SourceRef {
                part: "dom".into(),
                locator: dom.path.clone(),
                native_id,
                native_id_unique,
                fingerprint: dom.fingerprint.clone(),
                snapshot_index: index,
            },
            parent: parent.map(|p| self.nodes[p].id.clone()),
            children: Vec::new(),
            text,
            text_length,
            text_cut,
            semantics,
            props,
            bbox,
        });
        position
    }

    fn walk(&mut self) {
        let snapshot = self.snapshot;
        let mut stack: Vec<Visit> = Vec::new();
        let schedule = |stack: &mut Vec<Visit>, dom: u32, parent, text_context, in_thead| {
            if let Some(node) = snapshot.node(dom) {
                for child in node.children.iter().rev() {
                    stack.push(Visit {
                        dom: *child,
                        parent,
                        text_context,
                        in_thead,
                    });
                }
            }
        };
        schedule(&mut stack, DomSnapshot::ROOT, 0, false, false);

        while let Some(visit) = stack.pop() {
            let index = visit.dom;
            let Some(el) = element(snapshot, index) else {
                continue;
            };
            if hidden(snapshot, index) {
                continue;
            }
            if self.nodes.len() >= self.options.max_nodes {
                self.full = true;
                break;
            }
            let tag = el.tag;
            let Some(kind) = kind_of(snapshot, index) else {
                // A generic container. Outside a text block it becomes a
                // Text node when it holds words directly.
                if !visit.text_context && !el.foreign && has_inline_content(snapshot, index) {
                    let text = own_text(snapshot, index);
                    if !text.is_empty() {
                        let position = self.push(index, NodeKind::Text, Some(visit.parent), text);
                        self.reading_order.push(self.nodes[position].id.clone());
                        schedule(&mut stack, index, position, true, visit.in_thead);
                        continue;
                    }
                }
                if !el.foreign {
                    let in_thead = visit.in_thead || tag == "thead";
                    schedule(
                        &mut stack,
                        index,
                        visit.parent,
                        visit.text_context,
                        in_thead,
                    );
                }
                continue;
            };

            let text = match kind {
                NodeKind::Code => snapshot
                    .text_content(index)
                    .chars()
                    .filter(|c| !c.is_control() || c.is_whitespace())
                    .collect(),
                k if is_text_block(k) => own_text(snapshot, index),
                k if k.is_structural() || is_atomic(k) => String::new(),
                _ => direct_text(snapshot, index),
            };
            let text = if is_blank(&text) { String::new() } else { text };
            let position = self.push(index, kind, Some(visit.parent), text);
            if kind == NodeKind::TableRow {
                let cells: Vec<&str> = snapshot.nodes[index as usize]
                    .children
                    .iter()
                    .filter_map(|c| element(snapshot, *c).map(|e| e.tag))
                    .filter(|t| matches!(*t, "td" | "th"))
                    .collect();
                let all_headers = !cells.is_empty() && cells.iter().all(|t| *t == "th");
                if visit.in_thead || all_headers {
                    self.nodes[position].semantics.header_row = Some(true);
                }
            }
            let node = &self.nodes[position];
            let carries_content = match kind {
                NodeKind::Image | NodeKind::Control | NodeKind::Media | NodeKind::Frame => true,
                // A link inside a sentence is already read as part of it.
                NodeKind::Link => node.text.is_some() && !visit.text_context,
                _ => node.text.is_some(),
            };
            if carries_content {
                self.reading_order.push(node.id.clone());
            }
            if !is_atomic(kind) {
                // A table inside a header cell does not make its rows headers.
                let in_thead = visit.in_thead && kind != NodeKind::Table;
                schedule(&mut stack, index, position, is_text_block(kind), in_thead);
            }
        }
    }
}

/// Build the Universal Structure document of a snapshot.
pub fn build_structure(snapshot: &DomSnapshot, options: &StructureOptions) -> UniversalDocument {
    let mut id_counts: HashMap<&str, u32> = HashMap::new();
    for node in &snapshot.nodes {
        if node.kind == DomKind::Element {
            if let Some(id) = node.attrs.iter().find(|a| a.name == "id") {
                *id_counts.entry(id.value.as_str()).or_default() += 1;
            }
        }
    }
    let mut labels = HashMap::new();
    for form in extract_forms(snapshot) {
        for control in form.controls {
            if let Some(label) = control.label {
                labels.insert(control.loc.index, label);
            }
        }
    }

    let mut builder = Builder {
        snapshot,
        options,
        base: document_base(snapshot),
        id_counts,
        labels,
        nodes: Vec::new(),
        reading_order: Vec::new(),
        frames: 0,
        any_bbox: false,
        full: false,
    };
    let mut roots = Vec::new();
    if !snapshot.is_empty() {
        builder.push(DomSnapshot::ROOT, NodeKind::Document, None, String::new());
        roots.push(builder.nodes[0].id.clone());
        builder.walk();
    }

    let extracted = extract_metadata(snapshot);
    let metadata = Metadata {
        title: extracted.title,
        language: extracted.lang,
        direction: extracted.dir,
        description: extracted.description,
        creator: extracted.author,
        canonical_url: extracted.canonical.and_then(|c| c.resolved),
        published: extracted.published,
        modified: extracted.modified,
    };

    let content_hash = snapshot
        .node(DomSnapshot::ROOT)
        .map(|n| n.fingerprint.clone())
        .unwrap_or_default();
    let document_id = match &snapshot.source.url {
        Some(url) => format!("web:{:016x}", fnv64(url)),
        None => format!("web:content:{content_hash}"),
    };

    let mut coverage = vec![
        CoverageGap {
            area: "styles".into(),
            detail: "Style sheets are not applied. An element counts as hidden only when its own \
                     attributes say so; visual order and emphasis are not known."
                .into(),
        },
        CoverageGap {
            area: "aria".into(),
            detail: "Of the ARIA roles only heading, img, link, separator and the landmarks are \
                     read. ARIA tables, lists and widgets are not mapped."
                .into(),
        },
        CoverageGap {
            area: "structuredData".into(),
            detail: "Microdata and RDFa are not part of the structure.".into(),
        },
    ];
    if snapshot.source.backend == Backend::Static {
        coverage.push(CoverageGap {
            area: "scripts".into(),
            detail: "No script was run. Content a page adds with script is missing.".into(),
        });
    }
    if builder.frames > 0 {
        coverage.push(CoverageGap {
            area: "frames".into(),
            detail: format!(
                "{} embedded document(s) are listed as frame nodes; their content is not read.",
                builder.frames
            ),
        });
    }
    if !builder.any_bbox {
        coverage.push(CoverageGap {
            area: "geometry".into(),
            detail: "No node has a box: this backend does not lay the page out.".into(),
        });
    }
    if snapshot.truncated || builder.full {
        coverage.push(CoverageGap {
            area: "truncated".into(),
            detail: "The document was larger than the node limit; the rest was left out.".into(),
        });
    }

    UniversalDocument {
        schema_version: SCHEMA_VERSION.into(),
        engine_version: ENGINE_VERSION.into(),
        document_id,
        format: "html".into(),
        source: DocumentSource {
            url: snapshot.source.url.clone(),
            backend: backend_name(snapshot.source.backend).into(),
            frame: snapshot.source.frame.clone(),
        },
        content_hash,
        revision: 0,
        layout_revision: None,
        metadata,
        roots,
        nodes: builder.nodes,
        reading_order: builder.reading_order,
        coverage,
    }
}
