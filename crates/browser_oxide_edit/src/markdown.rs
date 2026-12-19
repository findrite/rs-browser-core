//! Render a subtree as Markdown.
//!
//! Page text is data: every character that Markdown gives a meaning to is
//! escaped, `<` and `&` are written as entities so no raw HTML or entity
//! can come through, and links and images are written only for addresses
//! that resolve to a safe scheme.

use browser_oxide_extract::{document_base, extract_main_content, visible_text};
use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::util::{html_tag, is_hidden, resolve, SAFE_SCHEMES};

/// Deepest element nesting rendered with structure; below it the readable
/// text is written instead.
const MAX_DEPTH: usize = 150;

/// What [`to_markdown`] writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkdownOptions {
    /// Render only the main content found by
    /// `browser_oxide_extract::extract_main_content`, when it finds a node;
    /// `root` is then ignored.
    pub main_content_only: bool,
    /// Write links as `[text](url)`; when false only the text is written.
    pub links: bool,
    /// Write images as `![alt](url)`; when false only the alternative text.
    pub images: bool,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            main_content_only: false,
            links: true,
            images: true,
        }
    }
}

/// Containers whose children are rendered as blocks of their own.
const CONTAINERS: &[&str] = &[
    "html",
    "body",
    "div",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "main",
    "figure",
    "form",
    "fieldset",
    "details",
    "dialog",
    "address",
    "center",
    "hgroup",
    "search",
    "dl",
    "dd",
    "figcaption",
    "summary",
    "caption",
    "legend",
    "tbody",
    "thead",
    "tfoot",
    "tr",
    "td",
    "th",
    "li",
];

struct Block {
    text: String,
    list: bool,
}

struct Renderer<'a> {
    snapshot: &'a DomSnapshot,
    base: Option<Url>,
    options: &'a MarkdownOptions,
}

/// Escape text so it reads as plain text in Markdown.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' | '~' | '>' => {
                out.push('\\');
                out.push(c);
            }
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
    }
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    escape(text, &mut out);
    out
}

/// Stop the start of a line from reading as a list item, a rule or a
/// heading underline.
fn guard_line_start(line: &str) -> String {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next();
    if matches!(first, Some('-' | '+' | '=')) {
        return format!("\\{trimmed}");
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if rest.starts_with('.') || rest.starts_with(')') {
            return format!("{}\\{}", &trimmed[..digits], rest);
        }
    }
    trimmed.to_string()
}

/// Collapse white space to single spaces, keeping the hard line breaks
/// (`"  \n"`) that `<br>` wrote.
fn tidy_inline(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.split("  \n") {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        lines.push(guard_line_start(&collapsed));
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    while lines.first().is_some_and(String::is_empty) {
        lines.remove(0);
    }
    lines.join("  \n")
}

fn longest_run(text: &str, of: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == of {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}

/// An address inside `(...)`: nothing that could end the link early.
fn link_target(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        match c {
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '\\' => out.push_str("%5C"),
            '"' => out.push_str("%22"),
            c if c.is_whitespace() || c.is_control() => out.push_str("%20"),
            _ => out.push(c),
        }
    }
    out
}

fn wrap(mark: &str, inner: &str) -> String {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return inner.to_string();
    }
    let lead = &inner[..inner.len() - inner.trim_start().len()];
    let trail = &inner[inner.trim_end().len()..];
    format!("{lead}{mark}{trimmed}{mark}{trail}")
}

impl Renderer<'_> {
    fn plain(&self, index: u32) -> String {
        visible_text(self.snapshot, index)
            .lines()
            .map(|l| guard_line_start(&escaped(l.trim())))
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("  \n")
    }

    fn children(&self, index: u32) -> &[u32] {
        self.snapshot
            .node(index)
            .map(|n| n.children.as_slice())
            .unwrap_or(&[])
    }

    fn is_block(&self, index: u32) -> bool {
        match html_tag(self.snapshot, index) {
            Some(tag) => {
                CONTAINERS.contains(&tag)
                    || matches!(
                        tag,
                        "p" | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "pre"
                            | "blockquote"
                            | "ul"
                            | "ol"
                            | "menu"
                            | "table"
                            | "hr"
                            | "dt"
                    )
            }
            None => false,
        }
    }

    /// Inline Markdown for a node.
    fn inline(&self, index: u32, depth: usize, out: &mut String) {
        let Some(node) = self.snapshot.node(index) else {
            return;
        };
        match node.kind {
            NodeKind::Text => escape(node.text.as_deref().unwrap_or(""), out),
            NodeKind::Element => {
                if is_hidden(self.snapshot, index) {
                    return;
                }
                if depth > MAX_DEPTH {
                    out.push_str(&self.plain(index));
                    return;
                }
                let inner = |me: &Self| {
                    let mut text = String::new();
                    for &c in me.children(index) {
                        me.inline(c, depth + 1, &mut text);
                    }
                    text
                };
                match html_tag(self.snapshot, index) {
                    Some("br") => out.push_str("  \n"),
                    Some("em" | "i") => out.push_str(&wrap("*", &inner(self))),
                    Some("strong" | "b") => out.push_str(&wrap("**", &inner(self))),
                    Some("del" | "s") => out.push_str(&wrap("~~", &inner(self))),
                    Some("code" | "kbd" | "samp" | "tt") => {
                        let raw = self.snapshot.text_content(index);
                        let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                        if text.is_empty() {
                            return;
                        }
                        let fence = "`".repeat(longest_run(&text, '`') + 1);
                        let pad = if text.starts_with('`') || text.ends_with('`') {
                            " "
                        } else {
                            ""
                        };
                        out.push_str(&format!("{fence}{pad}{text}{pad}{fence}"));
                    }
                    Some("a") => {
                        let text = inner(self);
                        let target = self
                            .snapshot
                            .attr(index, "href")
                            .filter(|_| self.options.links)
                            .and_then(|h| resolve(h, self.base.as_ref(), SAFE_SCHEMES));
                        match target {
                            Some(url) if !text.trim().is_empty() => {
                                let label = text.split_whitespace().collect::<Vec<_>>().join(" ");
                                out.push_str(&format!("[{label}]({})", link_target(&url)));
                            }
                            _ => out.push_str(&text),
                        }
                    }
                    Some("img") => {
                        let alt = self
                            .snapshot
                            .attr(index, "alt")
                            .map(|a| a.split_whitespace().collect::<Vec<_>>().join(" "))
                            .unwrap_or_default();
                        let target = self
                            .snapshot
                            .attr(index, "src")
                            .filter(|_| self.options.images)
                            .and_then(|s| resolve(s, self.base.as_ref(), &["http", "https"]));
                        match target {
                            Some(url) => out.push_str(&format!(
                                "![{}]({})",
                                escaped(&alt),
                                link_target(&url)
                            )),
                            None => escape(&alt, out),
                        }
                    }
                    Some(_) if self.is_block(index) => {
                        // A block where only inline content fits (inside a
                        // heading or a table cell): its text, set apart.
                        out.push(' ');
                        out.push_str(&inner(self));
                        out.push(' ');
                    }
                    Some(_) => out.push_str(&inner(self)),
                    // SVG and MathML: nothing readable to write.
                    None => {}
                }
            }
            NodeKind::Document | NodeKind::Fragment => {
                for &c in self.children(index) {
                    self.inline(c, depth + 1, out);
                }
            }
            NodeKind::Doctype | NodeKind::Comment | NodeKind::ShadowRoot => {}
        }
    }

    fn inline_children(&self, index: u32, depth: usize) -> String {
        let mut text = String::new();
        for &c in self.children(index) {
            self.inline(c, depth + 1, &mut text);
        }
        text
    }

    /// One line of inline text: line breaks become spaces.
    fn one_line(&self, index: u32, depth: usize) -> String {
        let text = self.inline_children(index, depth).replace("  \n", " ");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn flush(run: &mut String, blocks: &mut Vec<Block>) {
        let text = tidy_inline(run);
        run.clear();
        if !text.is_empty() {
            blocks.push(Block { text, list: false });
        }
    }

    /// Render the children of a container as blocks.
    fn blocks_of(&self, index: u32, depth: usize, blocks: &mut Vec<Block>) {
        let mut run = String::new();
        for &child in self.children(index) {
            if self.is_block(child) && !is_hidden(self.snapshot, child) {
                Self::flush(&mut run, blocks);
                self.block(child, depth + 1, blocks);
            } else {
                self.inline(child, depth + 1, &mut run);
            }
        }
        Self::flush(&mut run, blocks);
    }

    fn block(&self, index: u32, depth: usize, blocks: &mut Vec<Block>) {
        if depth > MAX_DEPTH {
            let text = self.plain(index);
            if !text.is_empty() {
                blocks.push(Block { text, list: false });
            }
            return;
        }
        let push = |blocks: &mut Vec<Block>, text: String| {
            if !text.trim().is_empty() {
                blocks.push(Block { text, list: false });
            }
        };
        let Some(tag) = html_tag(self.snapshot, index) else {
            return;
        };
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(tag.as_bytes()[1] - b'0');
                let text = self.one_line(index, depth);
                if !text.is_empty() {
                    push(blocks, format!("{} {text}", "#".repeat(level)));
                }
            }
            "p" => push(blocks, tidy_inline(&self.inline_children(index, depth))),
            "dt" => {
                let text = self.one_line(index, depth);
                push(blocks, wrap("**", &text));
            }
            "hr" => push(blocks, "---".to_string()),
            "pre" => {
                let raw = self.snapshot.text_content(index).replace('\0', "\u{fffd}");
                let code = raw
                    .strip_prefix('\n')
                    .unwrap_or(&raw)
                    .trim_end_matches('\n');
                let fence = "`".repeat(longest_run(code, '`').max(2) + 1);
                push(blocks, format!("{fence}\n{code}\n{fence}"));
            }
            "blockquote" => {
                let mut inner = Vec::new();
                self.blocks_of(index, depth, &mut inner);
                let text = join(&inner);
                let quoted = text
                    .lines()
                    .map(|l| {
                        if l.is_empty() {
                            ">".to_string()
                        } else {
                            format!("> {l}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                push(blocks, quoted);
            }
            "ul" | "ol" | "menu" => {
                let text = self.list(index, tag == "ol", depth);
                if !text.is_empty() {
                    blocks.push(Block { text, list: true });
                }
            }
            "table" => push(blocks, self.table(index, depth)),
            _ => self.blocks_of(index, depth, blocks),
        }
    }

    fn list(&self, index: u32, ordered: bool, depth: usize) -> String {
        let mut number: i64 = self
            .snapshot
            .attr(index, "start")
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|n| (0..=999_999_999).contains(n))
            .unwrap_or(1);
        let mut items = Vec::new();
        for &child in self.children(index) {
            if html_tag(self.snapshot, child) != Some("li") || is_hidden(self.snapshot, child) {
                continue;
            }
            let marker = if ordered {
                format!("{number}. ")
            } else {
                "- ".to_string()
            };
            number += 1;
            let mut inner = Vec::new();
            self.blocks_of(child, depth + 1, &mut inner);
            let body = join(&inner);
            let indent = " ".repeat(marker.len());
            let mut item = String::new();
            for (i, line) in body.lines().enumerate() {
                if i == 0 {
                    item.push_str(&marker);
                    item.push_str(line);
                } else {
                    item.push('\n');
                    if !line.is_empty() {
                        item.push_str(&indent);
                        item.push_str(line);
                    }
                }
            }
            if item.is_empty() {
                item = marker.trim_end().to_string();
            }
            items.push(item);
        }
        items.join("\n")
    }

    /// The rows of a table as lists of cell nodes; `None` when the table
    /// has spans or a table inside it and so does not fit a pipe table.
    fn simple_rows(&self, table: u32) -> Option<Vec<Vec<u32>>> {
        let mut rows = Vec::new();
        // Document order: rows directly in the table come with their group.
        let mut ordered: Vec<u32> = Vec::new();
        for &child in self.children(table) {
            match html_tag(self.snapshot, child) {
                Some("tr") => ordered.push(child),
                Some("thead" | "tbody" | "tfoot") => {
                    for &row in self.children(child) {
                        if html_tag(self.snapshot, row) == Some("tr") {
                            ordered.push(row);
                        }
                    }
                }
                _ => {}
            }
        }
        for row in ordered {
            let mut cells = Vec::new();
            for &cell in self.children(row) {
                if !matches!(html_tag(self.snapshot, cell), Some("td" | "th")) {
                    continue;
                }
                let spans = ["colspan", "rowspan"].iter().any(|a| {
                    self.snapshot
                        .attr(cell, a)
                        .is_some_and(|v| v.trim() != "1" && !v.trim().is_empty())
                });
                if spans {
                    return None;
                }
                let nested = self
                    .snapshot
                    .descendants(cell)
                    .iter()
                    .any(|d| html_tag(self.snapshot, *d) == Some("table"));
                if nested {
                    return None;
                }
                cells.push(cell);
            }
            if !cells.is_empty() {
                rows.push(cells);
            }
        }
        if rows.is_empty() {
            None
        } else {
            Some(rows)
        }
    }

    fn table(&self, index: u32, depth: usize) -> String {
        let Some(rows) = self.simple_rows(index) else {
            // Spans, nested tables or no cells: the readable text, one row
            // per line.
            return visible_text(self.snapshot, index)
                .lines()
                .map(|l| {
                    let cells: Vec<String> = l.split('\t').map(|c| escaped(c.trim())).collect();
                    guard_line_start(&cells.join("  "))
                })
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("  \n");
        };
        let width = rows.iter().map(Vec::len).max().unwrap_or(1);
        let mut out = String::new();
        let caption = self
            .children(index)
            .iter()
            .copied()
            .find(|c| html_tag(self.snapshot, *c) == Some("caption"))
            .map(|c| self.one_line(c, depth))
            .unwrap_or_default();
        if !caption.is_empty() {
            out.push_str(&wrap("*", &caption));
            out.push_str("\n\n");
        }
        for (r, row) in rows.iter().enumerate() {
            out.push('|');
            for col in 0..width {
                let text = row
                    .get(col)
                    .map(|cell| self.one_line(*cell, depth))
                    .unwrap_or_default();
                out.push(' ');
                out.push_str(&text);
                out.push_str(" |");
            }
            out.push('\n');
            if r == 0 {
                out.push('|');
                for _ in 0..width {
                    out.push_str(" --- |");
                }
                out.push('\n');
            }
        }
        out.trim_end().to_string()
    }
}

/// Join blocks with a blank line; a list right after a text block inside a
/// list item sits on the next line.
fn join(blocks: &[Block]) -> String {
    let mut out = String::new();
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            let tight = block.list && i == 1 && !blocks[0].list;
            out.push_str(if tight { "\n" } else { "\n\n" });
        }
        out.push_str(&block.text);
    }
    out
}

/// Render the subtree under `root` as Markdown.
///
/// Headings, paragraphs, emphasis, code, block quotes, lists, links,
/// images, rules and simple tables keep their structure. A table with
/// spans or a table inside it is written as lines of text. Elements that
/// are not shown (`script`, `style`, `template`, `hidden`, inline
/// `display:none`) are left out.
pub fn to_markdown(snapshot: &DomSnapshot, root: u32, options: &MarkdownOptions) -> String {
    let root = if options.main_content_only {
        extract_main_content(snapshot)
            .loc
            .map(|l| l.index)
            .unwrap_or(root)
    } else {
        root
    };
    let renderer = Renderer {
        snapshot,
        base: document_base(snapshot),
        options,
    };
    let mut blocks = Vec::new();
    let is_container = match snapshot.node(root).map(|n| n.kind) {
        Some(NodeKind::Document | NodeKind::Fragment) => true,
        Some(NodeKind::Element) => {
            if is_hidden(snapshot, root) {
                return String::new();
            }
            false
        }
        _ => false,
    };
    if is_container {
        renderer.blocks_of(root, 0, &mut blocks);
    } else if renderer.is_block(root) {
        renderer.block(root, 0, &mut blocks);
    } else {
        let mut run = String::new();
        renderer.inline(root, 0, &mut run);
        Renderer::flush(&mut run, &mut blocks);
    }
    let mut out = String::new();
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n");
        }
        out.push_str(&block.text);
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}
