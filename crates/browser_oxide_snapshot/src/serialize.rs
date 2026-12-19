//! Serialise a snapshot subtree back to HTML.

use crate::model::{DomSnapshot, NodeKind};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
/// Elements whose text is written without escaping.
const RAW_TEXT: &[&str] = &[
    "script",
    "style",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
];

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            _ => out.push(c),
        }
    }
}

fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            _ => out.push(c),
        }
    }
}

enum Step {
    Open(u32),
    Close(u32),
}

impl DomSnapshot {
    /// HTML for a node and everything under it. Shadow roots are left out.
    pub fn outer_html(&self, index: u32) -> String {
        let mut out = String::new();
        let mut stack = vec![Step::Open(index)];
        while let Some(step) = stack.pop() {
            match step {
                Step::Close(i) => {
                    if let Some(tag) = self.node(i).and_then(|n| n.tag.as_deref()) {
                        out.push_str("</");
                        out.push_str(tag);
                        out.push('>');
                    }
                }
                Step::Open(i) => {
                    let Some(node) = self.node(i) else { continue };
                    match node.kind {
                        NodeKind::Document | NodeKind::Fragment => {
                            stack.extend(node.children.iter().rev().map(|c| Step::Open(*c)));
                        }
                        NodeKind::ShadowRoot => {}
                        NodeKind::Doctype => {
                            out.push_str("<!DOCTYPE ");
                            out.push_str(node.tag.as_deref().unwrap_or("html"));
                            out.push('>');
                        }
                        NodeKind::Comment => {
                            out.push_str("<!--");
                            out.push_str(node.text.as_deref().unwrap_or(""));
                            out.push_str("-->");
                        }
                        NodeKind::Text => {
                            let raw = node
                                .parent
                                .and_then(|p| self.node(p))
                                .and_then(|p| p.tag.as_deref())
                                .is_some_and(|t| RAW_TEXT.contains(&t));
                            let text = node.text.as_deref().unwrap_or("");
                            if raw {
                                out.push_str(text);
                            } else {
                                escape_text(text, &mut out);
                            }
                        }
                        NodeKind::Element => {
                            let tag = node.tag.as_deref().unwrap_or("");
                            out.push('<');
                            out.push_str(tag);
                            for a in &node.attrs {
                                out.push(' ');
                                out.push_str(&a.name);
                                out.push_str("=\"");
                                escape_attr(&a.value, &mut out);
                                out.push('"');
                            }
                            out.push('>');
                            if node.ns.is_none() && VOID.contains(&tag) {
                                continue;
                            }
                            stack.push(Step::Close(i));
                            stack.extend(node.children.iter().rev().map(|c| Step::Open(*c)));
                        }
                    }
                }
            }
        }
        out
    }
}
