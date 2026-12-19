//! Readable text of a subtree.
//!
//! This follows the document's structure, not its style sheets: block
//! elements start a new line, `<br>` breaks the line, table cells are
//! separated by tabs, `<pre>` keeps its white space, and everything else has
//! runs of white space collapsed to one space. Elements that are never shown
//! (`script`, `style`, `template`, `head`…), elements with the `hidden`
//! attribute and elements with an inline `display:none` are left out.
//! Hiding done by a style sheet or by script is not seen here.

use browser_oxide_snapshot::{DomSnapshot, NodeKind};

use crate::util::{any_tag, has_attr};

/// Never rendered as text.
const SKIPPED: &[&str] = &[
    "script", "style", "noscript", "template", "head", "iframe", "object", "embed", "canvas",
    "audio", "video", "svg", "datalist",
];
/// Start and end with a blank line.
const PARAGRAPH: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "dl",
    "menu",
    "table",
    "blockquote",
    "pre",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "main",
    "figure",
    "form",
    "hr",
    "address",
    "fieldset",
    "details",
    "dialog",
];
/// Start and end on their own line.
const LINE: &[&str] = &[
    "div",
    "li",
    "tr",
    "dt",
    "dd",
    "caption",
    "figcaption",
    "summary",
    "option",
    "optgroup",
    "legend",
    "thead",
    "tbody",
    "tfoot",
    "body",
    "html",
    "title",
];

/// True when the element itself says it is not shown: an element that is
/// never rendered as text (`script`, `style`, `iframe`…), one with the
/// `hidden` attribute, a closed `dialog`, a hidden input, or an inline
/// `display:none` / `visibility:hidden`.
pub fn is_hidden(snapshot: &DomSnapshot, index: u32) -> bool {
    let Some(tag) = any_tag(snapshot, index) else {
        return false;
    };
    if SKIPPED.contains(&tag) || has_attr(snapshot, index, "hidden") {
        return true;
    }
    if tag == "dialog" && !has_attr(snapshot, index, "open") {
        return true;
    }
    if tag == "input"
        && snapshot
            .attr(index, "type")
            .is_some_and(|t| t.eq_ignore_ascii_case("hidden"))
    {
        return true;
    }
    snapshot.attr(index, "style").is_some_and(|style| {
        let compact: String = style
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        compact.contains("display:none") || compact.contains("visibility:hidden")
    })
}

struct Writer {
    out: String,
    /// Line breaks owed before the next character (0, 1 or 2).
    breaks: u8,
    /// Separator owed before the next character on the same line.
    sep: Option<char>,
}

impl Writer {
    fn at_line_start(&self) -> bool {
        self.out.is_empty() || self.breaks > 0
    }

    fn flush(&mut self) {
        if self.out.is_empty() {
            self.breaks = 0;
            self.sep = None;
            return;
        }
        if self.breaks > 0 {
            for _ in 0..self.breaks {
                self.out.push('\n');
            }
            self.breaks = 0;
            self.sep = None;
        } else if let Some(sep) = self.sep.take() {
            self.out.push(sep);
        }
    }

    fn break_line(&mut self, count: u8) {
        self.breaks = self.breaks.max(count);
        self.sep = None;
    }

    fn collapsed(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() {
                if !self.at_line_start() && self.sep.is_none() {
                    self.sep = Some(' ');
                }
            } else if !c.is_control() {
                self.flush();
                self.out.push(c);
            }
        }
    }

    fn verbatim(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.flush();
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if !c.is_control() || c == '\n' || c == '\t' {
                self.out.push(c);
            }
        }
    }
}

enum Visit {
    Enter(u32),
    Exit(u32),
}

/// Render a subtree. `skip` names nodes to leave out with their subtrees.
pub(crate) fn render(snapshot: &DomSnapshot, root: u32, skip: &dyn Fn(u32) -> bool) -> String {
    let mut writer = Writer {
        out: String::new(),
        breaks: 0,
        sep: None,
    };
    let mut pre_depth = 0usize;
    let mut stack = vec![Visit::Enter(root)];
    while let Some(visit) = stack.pop() {
        match visit {
            Visit::Enter(index) => {
                let Some(node) = snapshot.node(index) else {
                    continue;
                };
                match node.kind {
                    NodeKind::Text => {
                        let text = node.text.as_deref().unwrap_or("");
                        if pre_depth > 0 {
                            writer.verbatim(text);
                        } else {
                            writer.collapsed(text);
                        }
                        continue;
                    }
                    NodeKind::Comment | NodeKind::Doctype => continue,
                    NodeKind::Element => {
                        if (index != root && skip(index)) || is_hidden(snapshot, index) {
                            continue;
                        }
                        let tag = node.tag.as_deref().unwrap_or("");
                        if tag == "br" {
                            writer.breaks = (writer.breaks + 1).min(2);
                            writer.sep = None;
                            continue;
                        }
                        if PARAGRAPH.contains(&tag) {
                            writer.break_line(2);
                        } else if LINE.contains(&tag) {
                            writer.break_line(1);
                        } else if (tag == "td" || tag == "th") && !writer.at_line_start() {
                            writer.sep = Some('\t');
                        }
                        if tag == "pre" || tag == "textarea" {
                            pre_depth += 1;
                        }
                        stack.push(Visit::Exit(index));
                    }
                    NodeKind::Document | NodeKind::ShadowRoot | NodeKind::Fragment => {}
                }
                for child in node.children.iter().rev() {
                    stack.push(Visit::Enter(*child));
                }
            }
            Visit::Exit(index) => {
                let tag = any_tag(snapshot, index).unwrap_or("");
                if tag == "pre" || tag == "textarea" {
                    pre_depth = pre_depth.saturating_sub(1);
                }
                if PARAGRAPH.contains(&tag) {
                    writer.break_line(2);
                } else if LINE.contains(&tag) {
                    writer.break_line(1);
                }
            }
        }
    }
    writer.out
}

/// The readable text under a node, with line structure kept.
pub fn visible_text(snapshot: &DomSnapshot, root: u32) -> String {
    render(snapshot, root, &|_| false)
}

/// Collapse rendered text to one line.
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The readable text under a node as a single line.
pub fn inline_text(snapshot: &DomSnapshot, root: u32) -> String {
    one_line(&visible_text(snapshot, root))
}

/// Like [`inline_text`], leaving out the subtrees `skip` names.
pub(crate) fn inline_text_without(
    snapshot: &DomSnapshot,
    root: u32,
    skip: &dyn Fn(u32) -> bool,
) -> String {
    one_line(&render(snapshot, root, skip))
}
