//! The rules themselves. Each function looks at one kind of thing and
//! tells the [`Sink`] what it saw.

use std::collections::{BTreeMap, HashMap};

use browser_oxide_extract::{
    extract_forms, extract_headings, extract_links, extract_media, extract_metadata,
    extract_tables, AltState, FrameKind, Heading, LabelSource, Link, LinkKind, Loc, Media,
    MetaKind, Metadata, Table, TablePurpose,
};
use browser_oxide_snapshot::{DomSnapshot, NodeKind};

use crate::catalog as id;
use crate::model::{Evidence, Finding, Outcome, RuleInfo, Severity};

/// Longest evidence value kept.
const MAX_EVIDENCE_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tally {
    pub pass: usize,
    pub fail: usize,
    pub needs_review: usize,
    pub not_applicable: usize,
}

/// Collects what the rules report.
pub(crate) struct Sink<'a> {
    rules: HashMap<&'static str, &'a RuleInfo>,
    tallies: BTreeMap<&'static str, Tally>,
    findings: Vec<Finding>,
}

fn ev(name: &str, value: impl AsRef<str>) -> Evidence {
    let value = value.as_ref();
    let value = match value.char_indices().nth(MAX_EVIDENCE_CHARS) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_string(),
    };
    Evidence {
        name: name.to_string(),
        value,
    }
}

impl<'a> Sink<'a> {
    pub(crate) fn new(rules: &'a [RuleInfo]) -> Self {
        Self {
            rules: rules.iter().map(|r| (r.id, r)).collect(),
            tallies: BTreeMap::new(),
            findings: Vec::new(),
        }
    }

    pub(crate) fn finish(self) -> (Vec<Finding>, BTreeMap<&'static str, Tally>) {
        (self.findings, self.tallies)
    }

    fn on(&self, rule: &str) -> bool {
        self.rules.contains_key(rule)
    }

    fn pass(&mut self, rule: &'static str) {
        if self.on(rule) {
            self.tallies.entry(rule).or_default().pass += 1;
        }
    }

    fn not_applicable(&mut self, rule: &'static str) {
        if self.on(rule) {
            self.tallies.entry(rule).or_default().not_applicable += 1;
        }
    }

    /// A failure at the rule's own severity.
    fn fail(
        &mut self,
        rule: &'static str,
        message: impl Into<String>,
        loc: Option<Loc>,
        evidence: Vec<Evidence>,
    ) {
        self.report(rule, Outcome::Fail, None, message.into(), loc, evidence);
    }

    /// Something for a person to look at.
    fn review(
        &mut self,
        rule: &'static str,
        severity: Severity,
        message: impl Into<String>,
        loc: Option<Loc>,
        evidence: Vec<Evidence>,
    ) {
        self.report(
            rule,
            Outcome::NeedsReview,
            Some(severity),
            message.into(),
            loc,
            evidence,
        );
    }

    fn report(
        &mut self,
        rule: &'static str,
        outcome: Outcome,
        severity: Option<Severity>,
        message: String,
        loc: Option<Loc>,
        evidence: Vec<Evidence>,
    ) {
        let Some(info) = self.rules.get(rule) else {
            return;
        };
        let tally = self.tallies.entry(rule).or_default();
        match outcome {
            Outcome::Fail => tally.fail += 1,
            Outcome::NeedsReview => tally.needs_review += 1,
            Outcome::Pass | Outcome::NotApplicable => return,
        }
        self.findings.push(Finding {
            rule,
            outcome,
            severity: severity.unwrap_or(info.severity),
            message,
            loc,
            evidence,
            standards: info.standards.clone(),
        });
    }
}

fn loc(snapshot: &DomSnapshot, index: u32) -> Option<Loc> {
    snapshot.node(index).map(|node| Loc {
        index,
        id: node.id.clone(),
        path: node.path.clone(),
    })
}

/// HTML elements in document order as `(index, tag)`.
fn html_elements(snapshot: &DomSnapshot) -> impl Iterator<Item = (u32, &str)> {
    snapshot.nodes.iter().enumerate().filter_map(|(i, node)| {
        if node.kind == NodeKind::Element && node.ns.is_none() {
            node.tag.as_deref().map(|t| (i as u32, t))
        } else {
            None
        }
    })
}

fn tag_of(snapshot: &DomSnapshot, index: u32) -> Option<&str> {
    let node = snapshot.node(index)?;
    if node.kind == NodeKind::Element && node.ns.is_none() {
        node.tag.as_deref()
    } else {
        None
    }
}

fn attr_set(snapshot: &DomSnapshot, index: u32, name: &str) -> bool {
    snapshot
        .attr(index, name)
        .is_some_and(|v| !v.trim().is_empty())
}

fn attr_is(snapshot: &DomSnapshot, index: u32, name: &str, values: &[&str]) -> bool {
    snapshot
        .attr(index, name)
        .is_some_and(|v| values.iter().any(|x| v.trim().eq_ignore_ascii_case(x)))
}

/// True when the element is taken out of the accessibility tree by its own
/// attributes.
fn presentational(snapshot: &DomSnapshot, index: u32) -> bool {
    attr_is(snapshot, index, "role", &["presentation", "none"])
        || attr_is(snapshot, index, "aria-hidden", &["true"])
}

pub(crate) fn run(snapshot: &DomSnapshot, sink: &mut Sink<'_>) {
    truncated(snapshot, sink);
    document_title(snapshot, sink);
    document_lang(snapshot, sink);
    attributes(snapshot, sink);

    let wants = |rules: &[&str]| rules.iter().any(|r| sink.on(r));
    let metadata_rules = wants(&[id::VIEWPORT_ZOOM, id::META_REFRESH]);
    let heading_rules = wants(&[id::HEADING_H1, id::HEADING_ORDER, id::HEADING_EMPTY]);
    let link_rules = wants(&[id::LINK_NAME, id::LINK_GENERIC_TEXT, id::LINK_SCRIPT_HREF]);
    let media_rules = wants(&[id::IMAGE_ALT, id::FRAME_TITLE, id::MEDIA_AUTOPLAY]);
    let form_rules = wants(&[id::CONTROL_LABEL, id::PASSWORD_INSECURE_SUBMIT]);
    let table_rules = wants(&[id::TABLE_HEADERS, id::TABLE_CAPTION]);
    let image_rule = sink.on(id::IMAGE_ALT);

    if metadata_rules {
        meta_tags(&extract_metadata(snapshot), sink);
    }
    if heading_rules {
        headings(&extract_headings(snapshot), sink);
    }
    let link_list = if link_rules || image_rule {
        extract_links(snapshot)
    } else {
        Vec::new()
    };
    if link_rules {
        links(&link_list, sink);
    }
    if media_rules {
        let media = extract_media(snapshot);
        images(snapshot, &media, &link_list, sink);
        frames(snapshot, &media, sink);
        autoplay(&media, sink);
    }
    if form_rules {
        forms(snapshot, sink);
    }
    if table_rules {
        tables(&extract_tables(snapshot), sink);
    }
}

fn truncated(snapshot: &DomSnapshot, sink: &mut Sink<'_>) {
    if snapshot.truncated {
        sink.review(
            id::SNAPSHOT_TRUNCATED,
            Severity::Advisory,
            "The document was larger than the snapshot limit. These results cover only the part that was read.",
            None,
            vec![ev("nodes_read", snapshot.len().to_string())],
        );
    } else {
        sink.pass(id::SNAPSHOT_TRUNCATED);
    }
}

fn document_title(snapshot: &DomSnapshot, sink: &mut Sink<'_>) {
    let title = html_elements(snapshot).find(|(i, tag)| {
        *tag == "title"
            && snapshot
                .node(*i)
                .and_then(|n| n.parent)
                .and_then(|p| tag_of(snapshot, p))
                == Some("head")
    });
    match title {
        None => sink.fail(
            id::DOCUMENT_TITLE,
            "The document has no <title> element.",
            None,
            Vec::new(),
        ),
        Some((index, _)) if snapshot.text_content(index).trim().is_empty() => sink.fail(
            id::DOCUMENT_TITLE,
            "The <title> element is empty.",
            loc(snapshot, index),
            Vec::new(),
        ),
        Some(_) => sink.pass(id::DOCUMENT_TITLE),
    }
}

/// Shape of a BCP 47 tag: a 2–3 letter language (or a 4–8 letter reserved or
/// registered one, or `x`/`i`), then subtags of 1–8 letters or digits.
fn plausible_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    let first_ok = first.chars().all(|c| c.is_ascii_alphabetic())
        && (matches!(first.len(), 2..=8)
            || first.eq_ignore_ascii_case("x")
            || first.eq_ignore_ascii_case("i"));
    first_ok
        && parts.all(|p| matches!(p.len(), 1..=8) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn document_lang(snapshot: &DomSnapshot, sink: &mut Sink<'_>) {
    let Some((index, _)) = html_elements(snapshot).find(|(_, tag)| *tag == "html") else {
        sink.fail(
            id::DOCUMENT_LANG,
            "The document has no <html> element to carry a language.",
            None,
            Vec::new(),
        );
        return;
    };
    match snapshot.attr(index, "lang").map(str::trim) {
        None | Some("") => sink.fail(
            id::DOCUMENT_LANG,
            "The <html> element has no lang attribute.",
            loc(snapshot, index),
            Vec::new(),
        ),
        Some(lang) if !plausible_language_tag(lang) => sink.fail(
            id::DOCUMENT_LANG,
            "The lang attribute of <html> is not a well-formed language tag.",
            loc(snapshot, index),
            vec![ev("lang", lang)],
        ),
        Some(_) => sink.pass(id::DOCUMENT_LANG),
    }
}

/// Rules that read one attribute of any element: duplicate ids and
/// positive tabindex.
fn attributes(snapshot: &DomSnapshot, sink: &mut Sink<'_>) {
    let ids_on = sink.on(id::DUPLICATE_ID);
    let tab_on = sink.on(id::TABINDEX_POSITIVE);
    if !ids_on && !tab_on {
        return;
    }
    // id value → (first element, how many elements carry it)
    let mut seen: HashMap<&str, (u32, usize)> = HashMap::new();
    let mut any_tabindex = false;
    for (i, node) in snapshot.nodes.iter().enumerate() {
        if node.kind != NodeKind::Element {
            continue;
        }
        let index = i as u32;
        for attr in &node.attrs {
            if ids_on && attr.name.eq_ignore_ascii_case("id") && !attr.value.is_empty() {
                let entry = seen.entry(attr.value.as_str()).or_insert((index, 0));
                entry.1 += 1;
                if entry.1 > 1 {
                    let first = entry.0;
                    let mut evidence = vec![ev("id", &attr.value)];
                    if let Some(first) = snapshot.node(first) {
                        evidence.push(ev("first_use", &first.path));
                    }
                    sink.fail(
                        id::DUPLICATE_ID,
                        "This id value is already used by an earlier element.",
                        loc(snapshot, index),
                        evidence,
                    );
                }
            }
            if tab_on && attr.name.eq_ignore_ascii_case("tabindex") {
                any_tabindex = true;
                match attr.value.trim().parse::<i64>() {
                    Ok(n) if n > 0 => sink.fail(
                        id::TABINDEX_POSITIVE,
                        "A tabindex above 0 moves this element ahead of the natural focus order.",
                        loc(snapshot, index),
                        vec![ev("tabindex", attr.value.trim())],
                    ),
                    _ => sink.pass(id::TABINDEX_POSITIVE),
                }
            }
        }
    }
    if ids_on {
        if seen.is_empty() {
            sink.not_applicable(id::DUPLICATE_ID);
        }
        for _ in 0..seen.len() {
            sink.pass(id::DUPLICATE_ID);
        }
    }
    if tab_on && !any_tabindex {
        sink.not_applicable(id::TABINDEX_POSITIVE);
    }
}

/// Why a viewport value stops a person from zooming, if it does.
fn viewport_problem(content: &str) -> Option<String> {
    for part in content.split([',', ';']) {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        match key.as_str() {
            "user-scalable" => {
                let off = match value.parse::<f64>() {
                    // Browsers read a number between -1 and 1 as "no".
                    Ok(n) => n > -1.0 && n < 1.0,
                    Err(_) => value == "no",
                };
                if off {
                    return Some(format!("user-scalable={value}"));
                }
            }
            "maximum-scale" => {
                if value.parse::<f64>().is_ok_and(|n| n < 2.0) {
                    return Some(format!("maximum-scale={value}"));
                }
            }
            _ => {}
        }
    }
    None
}

/// Seconds before a `refresh` fires, when the value starts with a number.
fn refresh_delay(content: &str) -> Option<f64> {
    let number: String = content
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    number.parse().ok()
}

fn meta_tags(metadata: &Metadata, sink: &mut Sink<'_>) {
    let mut viewports = 0;
    let mut refreshes = 0;
    for tag in &metadata.meta {
        if tag.kind == MetaKind::Name && tag.name == "viewport" {
            viewports += 1;
            match viewport_problem(&tag.content) {
                Some(problem) => sink.fail(
                    id::VIEWPORT_ZOOM,
                    "The viewport meta tag stops people from zooming the page.",
                    Some(tag.loc.clone()),
                    vec![ev("setting", problem), ev("content", &tag.content)],
                ),
                None => sink.pass(id::VIEWPORT_ZOOM),
            }
        }
        if tag.kind == MetaKind::HttpEquiv && tag.name == "refresh" {
            refreshes += 1;
            match refresh_delay(&tag.content) {
                Some(seconds) if seconds > 0.0 => {
                    let redirect = tag.content.to_ascii_lowercase().contains("url");
                    let message = if redirect {
                        "The page redirects by itself after a delay."
                    } else {
                        "The page reloads by itself on a timer."
                    };
                    sink.fail(
                        id::META_REFRESH,
                        message,
                        Some(tag.loc.clone()),
                        vec![ev("content", &tag.content)],
                    );
                }
                _ => sink.pass(id::META_REFRESH),
            }
        }
    }
    if viewports == 0 {
        sink.not_applicable(id::VIEWPORT_ZOOM);
    }
    if refreshes == 0 {
        sink.not_applicable(id::META_REFRESH);
    }
}

fn headings(list: &[Heading], sink: &mut Sink<'_>) {
    if list.is_empty() {
        sink.not_applicable(id::HEADING_H1);
        sink.not_applicable(id::HEADING_ORDER);
        sink.not_applicable(id::HEADING_EMPTY);
        return;
    }
    if list.iter().any(|h| h.level == 1) {
        sink.pass(id::HEADING_H1);
    } else {
        sink.review(
            id::HEADING_H1,
            Severity::Advisory,
            "The document uses headings but none is of level 1.",
            None,
            vec![ev("headings", list.len().to_string())],
        );
    }
    let mut previous: Option<u8> = None;
    for heading in list {
        if heading.level_jump {
            let mut evidence = vec![ev("level", heading.level.to_string())];
            if let Some(p) = previous {
                evidence.push(ev("previous_level", p.to_string()));
            }
            sink.fail(
                id::HEADING_ORDER,
                "This heading skips one or more levels after the heading before it.",
                Some(heading.loc.clone()),
                evidence,
            );
        } else {
            sink.pass(id::HEADING_ORDER);
        }
        if heading.text.trim().is_empty() {
            sink.fail(
                id::HEADING_EMPTY,
                "This heading has no text.",
                Some(heading.loc.clone()),
                vec![ev("level", heading.level.to_string())],
            );
        } else {
            sink.pass(id::HEADING_EMPTY);
        }
        previous = Some(heading.level);
    }
}

const GENERIC_LINK_TEXT: &[&str] = &[
    "click here",
    "click",
    "here",
    "read more",
    "more",
    "learn more",
    "more info",
    "more information",
    "details",
    "link",
    "this link",
    "this page",
    "continue",
    "continue reading",
];

fn is_generic_link_text(text: &str) -> bool {
    let folded: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let folded = folded.trim_matches(|c: char| !c.is_alphanumeric());
    GENERIC_LINK_TEXT.contains(&folded)
}

fn links(list: &[Link], sink: &mut Sink<'_>) {
    if list.is_empty() {
        sink.not_applicable(id::LINK_NAME);
        sink.not_applicable(id::LINK_GENERIC_TEXT);
        sink.not_applicable(id::LINK_SCRIPT_HREF);
        return;
    }
    for link in list {
        if link.text.trim().is_empty() {
            sink.fail(
                id::LINK_NAME,
                "This link has no text, aria-label, image alt text or title.",
                Some(link.loc.clone()),
                vec![ev("href", &link.href.raw)],
            );
        } else {
            sink.pass(id::LINK_NAME);
            if is_generic_link_text(&link.text) {
                sink.review(
                    id::LINK_GENERIC_TEXT,
                    Severity::Advisory,
                    "This link text does not say where the link goes when read by itself.",
                    Some(link.loc.clone()),
                    vec![ev("text", &link.text), ev("href", &link.href.raw)],
                );
            } else {
                sink.pass(id::LINK_GENERIC_TEXT);
            }
        }
        if link.kind == LinkKind::Script {
            sink.review(
                id::LINK_SCRIPT_HREF,
                Severity::Advisory,
                "This link runs a script instead of going to an address; a button may be the right element.",
                Some(link.loc.clone()),
                vec![ev("text", &link.text)],
            );
        } else {
            sink.pass(id::LINK_SCRIPT_HREF);
        }
    }
}

const IMAGE_EXTENSIONS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".bmp", ".avif", ".tif", ".tiff", ".ico",
];
const PLACEHOLDER_ALTS: &[&str] = &[
    "image", "img", "picture", "photo", "graphic", "icon", "logo", "untitled", "alt", "spacer",
];

/// Why an alt text is probably not a description, if so.
fn suspicious_alt(alt: &str) -> Option<&'static str> {
    let folded = alt.trim().to_lowercase();
    if IMAGE_EXTENSIONS.iter().any(|ext| folded.ends_with(ext)) {
        return Some("The alt text looks like a file name.");
    }
    if PLACEHOLDER_ALTS.contains(&folded.as_str()) {
        return Some("The alt text is a placeholder word, not a description.");
    }
    None
}

fn enclosing_link(snapshot: &DomSnapshot, index: u32) -> Option<u32> {
    let mut current = snapshot.node(index)?.parent;
    while let Some(i) = current {
        if tag_of(snapshot, i) == Some("a") && snapshot.attr(i, "href").is_some() {
            return Some(i);
        }
        current = snapshot.node(i)?.parent;
    }
    None
}

fn images(snapshot: &DomSnapshot, media: &Media, link_list: &[Link], sink: &mut Sink<'_>) {
    if !sink.on(id::IMAGE_ALT) {
        return;
    }
    if media.images.is_empty() {
        sink.not_applicable(id::IMAGE_ALT);
        return;
    }
    let link_text: HashMap<u32, &str> = link_list
        .iter()
        .map(|l| (l.loc.index, l.text.as_str()))
        .collect();
    for image in &media.images {
        let index = image.loc.index;
        let named =
            attr_set(snapshot, index, "aria-label") || attr_set(snapshot, index, "aria-labelledby");
        match image.alt_state {
            AltState::Missing if named || presentational(snapshot, index) => {
                sink.pass(id::IMAGE_ALT);
            }
            AltState::Missing => {
                let mut evidence = Vec::new();
                if let Some(src) = &image.src {
                    evidence.push(ev("src", &src.raw));
                }
                sink.fail(
                    id::IMAGE_ALT,
                    "This image has no alt attribute.",
                    Some(image.loc.clone()),
                    evidence,
                );
            }
            AltState::Empty => {
                let empty_link = !named
                    && image.in_link
                    && enclosing_link(snapshot, index)
                        .and_then(|a| link_text.get(&a))
                        .is_some_and(|text| text.trim().is_empty());
                if empty_link {
                    sink.fail(
                        id::IMAGE_ALT,
                        "This image is the only content of a link and its alt text is empty, so the link has no name.",
                        Some(image.loc.clone()),
                        Vec::new(),
                    );
                } else {
                    sink.pass(id::IMAGE_ALT);
                }
            }
            AltState::Present => {
                let alt = image.alt.as_deref().unwrap_or_default();
                match suspicious_alt(alt) {
                    Some(why) => sink.review(
                        id::IMAGE_ALT,
                        Severity::Advisory,
                        why,
                        Some(image.loc.clone()),
                        vec![ev("alt", alt)],
                    ),
                    None => sink.pass(id::IMAGE_ALT),
                }
            }
        }
    }
}

fn frames(snapshot: &DomSnapshot, media: &Media, sink: &mut Sink<'_>) {
    let mut seen = 0;
    for frame in media.frames.iter().filter(|f| f.kind == FrameKind::Iframe) {
        seen += 1;
        let index = frame.loc.index;
        let named = frame.title.as_deref().is_some_and(|t| !t.trim().is_empty())
            || attr_set(snapshot, index, "aria-label")
            || attr_set(snapshot, index, "aria-labelledby");
        if named || presentational(snapshot, index) {
            sink.pass(id::FRAME_TITLE);
        } else {
            let mut evidence = Vec::new();
            if let Some(src) = &frame.src {
                evidence.push(ev("src", &src.raw));
            }
            sink.fail(
                id::FRAME_TITLE,
                "This iframe has no title.",
                Some(frame.loc.clone()),
                evidence,
            );
        }
    }
    if seen == 0 {
        sink.not_applicable(id::FRAME_TITLE);
    }
}

fn autoplay(media: &Media, sink: &mut Sink<'_>) {
    if media.av.is_empty() {
        sink.not_applicable(id::MEDIA_AUTOPLAY);
        return;
    }
    for item in &media.av {
        if item.autoplay && !item.muted {
            sink.review(
                id::MEDIA_AUTOPLAY,
                Severity::Warning,
                "This media starts by itself and is not muted. If it has sound for more than 3 seconds, people need a way to stop it.",
                Some(item.loc.clone()),
                vec![ev("controls", item.controls.to_string())],
            );
        } else {
            sink.pass(id::MEDIA_AUTOPLAY);
        }
    }
}

fn forms(snapshot: &DomSnapshot, sink: &mut Sink<'_>) {
    let list = extract_forms(snapshot);
    let mut controls = 0;
    let mut password_forms = 0;
    for form in &list {
        if form.has_password {
            password_forms += 1;
            if form.insecure_password_submit {
                let mut evidence = Vec::new();
                if let Some(action) = &form.action {
                    evidence.push(ev("action", &action.raw));
                }
                sink.fail(
                    id::PASSWORD_INSECURE_SUBMIT,
                    "This form has a password field and submits over plain HTTP.",
                    form.loc.clone(),
                    evidence,
                );
            } else {
                sink.pass(id::PASSWORD_INSECURE_SUBMIT);
            }
        }
        for control in form.controls.iter().filter(|c| c.needs_label()) {
            controls += 1;
            let labelled = control
                .label
                .as_deref()
                .is_some_and(|l| !l.trim().is_empty());
            let mut evidence = vec![ev("control", format!("{} ({})", control.tag, control.kind))];
            if let Some(name) = &control.name {
                evidence.push(ev("name", name));
            }
            match control.label_source {
                Some(source @ (LabelSource::Placeholder | LabelSource::Title)) if labelled => {
                    let which = if source == LabelSource::Placeholder {
                        "placeholder"
                    } else {
                        "title"
                    };
                    evidence.push(ev("label_source", which));
                    sink.review(
                        id::CONTROL_LABEL,
                        Severity::Warning,
                        format!("The only label of this control is its {which}."),
                        Some(control.loc.clone()),
                        evidence,
                    );
                }
                _ if labelled => sink.pass(id::CONTROL_LABEL),
                _ => sink.fail(
                    id::CONTROL_LABEL,
                    "This form control has no label.",
                    Some(control.loc.clone()),
                    evidence,
                ),
            }
        }
    }
    if controls == 0 {
        sink.not_applicable(id::CONTROL_LABEL);
    }
    if password_forms == 0 {
        sink.not_applicable(id::PASSWORD_INSECURE_SUBMIT);
    }
}

fn tables(list: &[Table], sink: &mut Sink<'_>) {
    let mut checked = 0;
    let mut data = 0;
    for table in list {
        let size = vec![
            ev("rows", table.rows.to_string()),
            ev("cols", table.cols.to_string()),
        ];
        match table.purpose {
            TablePurpose::Layout => {}
            TablePurpose::Data => {
                checked += 1;
                data += 1;
                if table.cells.iter().any(|c| c.header) {
                    sink.pass(id::TABLE_HEADERS);
                } else {
                    sink.fail(
                        id::TABLE_HEADERS,
                        "This data table has no header cells.",
                        Some(table.loc.clone()),
                        size.clone(),
                    );
                }
                if table
                    .caption
                    .as_deref()
                    .is_some_and(|c| !c.trim().is_empty())
                {
                    sink.pass(id::TABLE_CAPTION);
                } else {
                    sink.review(
                        id::TABLE_CAPTION,
                        Severity::Advisory,
                        "This data table has no caption.",
                        Some(table.loc.clone()),
                        size,
                    );
                }
            }
            // No headers and no caption: either a layout table that does
            // not say so, or a data table without headers.
            TablePurpose::Unknown if table.rows >= 2 && table.cols >= 2 => {
                checked += 1;
                sink.review(
                    id::TABLE_HEADERS,
                    Severity::Warning,
                    "This table has no header cells and no caption. If it holds data it needs headers; if it is for layout it should say so with role=\"presentation\".",
                    Some(table.loc.clone()),
                    size,
                );
            }
            TablePurpose::Unknown => {}
        }
    }
    if checked == 0 {
        sink.not_applicable(id::TABLE_HEADERS);
    }
    if data == 0 {
        sink.not_applicable(id::TABLE_CAPTION);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tags() {
        for good in ["en", "en-GB", "zh-Hant-TW", "es-419", "x-klingon", "fil"] {
            assert!(plausible_language_tag(good), "{good}");
        }
        for bad in [
            "",
            "e",
            "english language",
            "en_GB",
            "en--GB",
            "12",
            "en-",
            "en-toolongsubtag",
        ] {
            assert!(!plausible_language_tag(bad), "{bad}");
        }
    }

    #[test]
    fn viewport_values() {
        assert!(viewport_problem("width=device-width, initial-scale=1").is_none());
        assert!(viewport_problem("width=device-width, maximum-scale=5").is_none());
        assert!(viewport_problem("width=device-width, user-scalable=yes").is_none());
        assert!(viewport_problem("width=device-width, user-scalable=no").is_some());
        assert!(viewport_problem("user-scalable = 0").is_some());
        assert!(viewport_problem("width=device-width; maximum-scale=1.0").is_some());
        assert!(viewport_problem("").is_none());
    }

    #[test]
    fn refresh_values() {
        assert_eq!(refresh_delay("5"), Some(5.0));
        assert_eq!(refresh_delay(" 0; url=/next"), Some(0.0));
        assert_eq!(refresh_delay("url=/next"), None);
        assert_eq!(refresh_delay(""), None);
    }

    #[test]
    fn generic_link_text() {
        assert!(is_generic_link_text("Click here"));
        assert!(is_generic_link_text("  Read   more… "));
        assert!(is_generic_link_text("More »"));
        assert!(!is_generic_link_text("Read more about pricing"));
        assert!(!is_generic_link_text(""));
    }

    #[test]
    fn alt_text_that_is_not_a_description() {
        assert!(suspicious_alt("IMG_0042.JPG").is_some());
        assert!(suspicious_alt(" image ").is_some());
        assert!(suspicious_alt("A red bicycle against a wall").is_none());
    }
}
