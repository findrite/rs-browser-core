//! Write a subtree as HTML through an allow list.
//!
//! Only the elements and attributes listed here are written. An element
//! that can run, load, frame or submit something is left out with all of
//! its content; any other element that is not listed is left out but its
//! content is kept. Every attribute value and every piece of text is
//! escaped, and URLs are resolved first and kept only on a safe scheme.

use std::collections::BTreeMap;

use browser_oxide_extract::document_base;
use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::util::{is_hidden, resolve, SAFE_SCHEMES};

/// Elements written as they are (with their allowed attributes).
const ALLOWED: &[&str] = &[
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "blockquote",
    "br",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
    "wbr",
];
/// Elements left out together with everything inside them.
const DROPPED: &[&str] = &[
    "script",
    "style",
    "iframe",
    "frame",
    "frameset",
    "object",
    "embed",
    "applet",
    "noscript",
    "template",
    "head",
    "title",
    "link",
    "meta",
    "base",
    "input",
    "button",
    "select",
    "textarea",
    "option",
    "optgroup",
    "datalist",
    "output",
    "progress",
    "meter",
    "canvas",
    "audio",
    "video",
    "source",
    "track",
    "map",
    "area",
    "noframes",
    "noembed",
    "xmp",
    "plaintext",
    "slot",
    "portal",
    "param",
    "dialog",
    "svg",
    "math",
];
const VOID: &[&str] = &["br", "hr", "img", "wbr", "col"];
/// Wrappers every document has; leaving them out is not worth reporting.
const SILENT_UNWRAP: &[&str] = &["html", "body"];

/// What [`sanitize_html`] keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizeOptions {
    /// Keep `<a href>` links (to `http`, `https`, `mailto` and `tel`).
    /// When false the link text is kept without the link.
    pub keep_links: bool,
    /// Keep `<img>` elements whose address is `http` or `https`.
    pub keep_images: bool,
    /// Leave out elements the document marks as not shown (`hidden`,
    /// inline `display:none`), so text a reader never saw is not carried
    /// along.
    pub drop_hidden: bool,
}

impl Default for SanitizeOptions {
    fn default() -> Self {
        Self {
            keep_links: true,
            keep_images: true,
            drop_hidden: true,
        }
    }
}

/// One kind of thing that was left out, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub what: String,
    pub count: usize,
}

/// The outcome of [`sanitize_html`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sanitized {
    /// An HTML fragment (no `html`, `head` or `body` wrapper).
    pub html: String,
    /// What was left out, sorted by name.
    pub removed: Vec<Removed>,
}

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\0' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
}

fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '`' => out.push_str("&#96;"),
            '\0' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
}

fn is_number(value: &str, signed: bool) -> bool {
    let digits = if signed {
        value.strip_prefix('-').unwrap_or(value)
    } else {
        value
    };
    !digits.is_empty() && digits.len() <= 6 && digits.chars().all(|c| c.is_ascii_digit())
}

enum Kept {
    /// Write this value.
    Value(String),
    /// Leave the attribute out and count it under this name.
    Dropped(&'static str),
}

/// Decide what becomes of one attribute of an allowed element.
fn attribute(tag: &str, name: &str, value: &str, base: Option<&Url>) -> Kept {
    let trimmed = value.trim();
    let text = || Kept::Value(value.to_string());
    let number = |signed: bool| {
        if is_number(trimmed, signed) {
            Kept::Value(trimmed.to_string())
        } else {
            Kept::Dropped("other attribute")
        }
    };
    if name.starts_with("on") {
        return Kept::Dropped("event handler attribute");
    }
    match (tag, name) {
        (_, "style") => Kept::Dropped("style attribute"),
        (_, "title") => text(),
        (_, "lang")
            if !trimmed.is_empty()
                && trimmed.len() <= 64
                && trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-') =>
        {
            Kept::Value(trimmed.to_string())
        }
        (_, "dir") if ["ltr", "rtl", "auto"].contains(&trimmed.to_ascii_lowercase().as_str()) => {
            Kept::Value(trimmed.to_ascii_lowercase())
        }
        ("a", "href") => match resolve(value, base, SAFE_SCHEMES) {
            Some(url) => Kept::Value(url),
            None => Kept::Dropped("unsafe or unresolved address"),
        },
        ("img", "src") | ("blockquote" | "q" | "del" | "ins", "cite") => {
            match resolve(value, base, &["http", "https"]) {
                Some(url) => Kept::Value(url),
                None => Kept::Dropped("unsafe or unresolved address"),
            }
        }
        ("img", "alt") | ("time" | "del" | "ins", "datetime") => text(),
        ("img", "width" | "height") | ("td" | "th", "colspan" | "rowspan") => number(false),
        ("col" | "colgroup", "span") => number(false),
        ("ol", "start") | ("li", "value") => number(true),
        ("ol", "reversed") | ("details", "open") => Kept::Value(String::new()),
        ("ol", "type") if ["1", "a", "A", "i", "I"].contains(&trimmed) => {
            Kept::Value(trimmed.to_string())
        }
        ("th", "scope")
            if ["row", "col", "rowgroup", "colgroup"]
                .contains(&trimmed.to_ascii_lowercase().as_str()) =>
        {
            Kept::Value(trimmed.to_ascii_lowercase())
        }
        (_, "href" | "src" | "srcset" | "action" | "formaction" | "poster" | "data" | "ping") => {
            Kept::Dropped("unsafe or unresolved address")
        }
        _ => Kept::Dropped("other attribute"),
    }
}

enum Step {
    Open(u32),
    Close(&'static str),
}

/// Write the subtree under `root` as safe HTML.
///
/// The result holds no script, style, frame, form control, SVG or MathML,
/// no event handler or `style` attribute, and no address outside `http`,
/// `https`, `mailto` and `tel` (images and citations: `http` and `https`
/// only). Relative addresses are resolved against the document's base;
/// without one they stay relative. Links get
/// `rel="noopener noreferrer nofollow"`.
pub fn sanitize_html(snapshot: &DomSnapshot, root: u32, options: &SanitizeOptions) -> Sanitized {
    let base = document_base(snapshot);
    let base = base.as_ref();
    let mut out = String::new();
    let mut removed: BTreeMap<String, usize> = BTreeMap::new();
    let mut count = |what: &str| *removed.entry(what.to_string()).or_insert(0) += 1;

    let mut stack = vec![Step::Open(root)];
    while let Some(step) = stack.pop() {
        let index = match step {
            Step::Close(tag) => {
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
                continue;
            }
            Step::Open(index) => index,
        };
        let Some(node) = snapshot.node(index) else {
            continue;
        };
        let push_children = |stack: &mut Vec<Step>| {
            stack.extend(node.children.iter().rev().map(|c| Step::Open(*c)));
        };
        match node.kind {
            NodeKind::Document | NodeKind::Fragment => push_children(&mut stack),
            NodeKind::Doctype => {}
            NodeKind::Comment => count("comment"),
            NodeKind::ShadowRoot => count("shadow root"),
            NodeKind::Text => escape_text(node.text.as_deref().unwrap_or(""), &mut out),
            NodeKind::Element => {
                let tag = node.tag.as_deref().unwrap_or("");
                if node.ns.is_some() {
                    count(&format!(
                        "{} content",
                        node.ns.as_deref().unwrap_or("foreign")
                    ));
                    continue;
                }
                if DROPPED.contains(&tag) {
                    count(&format!("{tag} element"));
                    continue;
                }
                if options.drop_hidden && is_hidden(snapshot, index) {
                    count("hidden element");
                    continue;
                }
                let Some(allowed) = ALLOWED.iter().copied().find(|a| *a == tag) else {
                    if !SILENT_UNWRAP.contains(&tag) {
                        count("unwrapped element");
                    }
                    push_children(&mut stack);
                    continue;
                };
                if allowed == "a" && !options.keep_links {
                    count("link");
                    push_children(&mut stack);
                    continue;
                }
                if allowed == "img" && !options.keep_images {
                    count("image");
                    continue;
                }

                let mut attrs: Vec<(&str, String)> = Vec::new();
                for a in &node.attrs {
                    let name = a.name.to_ascii_lowercase();
                    if attrs.iter().any(|(n, _)| *n == name) {
                        continue;
                    }
                    match attribute(allowed, &name, &a.value, base) {
                        Kept::Value(value) => {
                            // The name comes from the allow list above, so
                            // it is one of a known set of plain words.
                            let known = [
                                "title", "lang", "dir", "href", "src", "cite", "alt", "datetime",
                                "width", "height", "colspan", "rowspan", "span", "start", "value",
                                "reversed", "open", "type", "scope",
                            ]
                            .iter()
                            .copied()
                            .find(|k| *k == name);
                            if let Some(known) = known {
                                attrs.push((known, value));
                            }
                        }
                        Kept::Dropped(what) => count(what),
                    }
                }
                if allowed == "img" && !attrs.iter().any(|(n, _)| *n == "src") {
                    count("image without a safe address");
                    continue;
                }
                if allowed == "a" && attrs.iter().any(|(n, _)| *n == "href") {
                    attrs.push(("rel", "noopener noreferrer nofollow".to_string()));
                }

                out.push('<');
                out.push_str(allowed);
                for (name, value) in &attrs {
                    out.push(' ');
                    out.push_str(name);
                    out.push_str("=\"");
                    escape_attr(value, &mut out);
                    out.push('"');
                }
                out.push('>');
                if VOID.contains(&allowed) {
                    continue;
                }
                stack.push(Step::Close(allowed));
                push_children(&mut stack);
            }
        }
    }

    Sanitized {
        html: out,
        removed: removed
            .into_iter()
            .map(|(what, count)| Removed { what, count })
            .collect(),
    }
}
