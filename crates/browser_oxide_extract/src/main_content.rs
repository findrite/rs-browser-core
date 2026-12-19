//! The main content of a page.
//!
//! Three methods, tried in order:
//!
//! 1. a single `<main>` or `role="main"` landmark;
//! 2. a single `<article>`;
//! 3. text density: the element holding the most paragraph text outside
//!    navigation, header, footer, aside and form regions, with link-heavy
//!    blocks counted down.
//!
//! The result says which method was used and how sure it is. It is a
//! heuristic over markup: it does not see layout, so a page that marks
//! nothing up and scatters its text can be judged wrongly.

use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::Serialize;

use crate::text::{is_hidden, visible_text};
use crate::util::{any_tag, html_elements, html_tag, loc, Loc};

/// Regions that are not main content.
const BOILERPLATE: &[&str] = &["nav", "footer", "aside", "form", "header", "dialog", "menu"];
const BOILERPLATE_ROLES: &[&str] = &[
    "navigation",
    "banner",
    "contentinfo",
    "complementary",
    "search",
    "dialog",
    "alertdialog",
];
/// Blocks whose text counts as prose.
const PROSE: &[&str] = &["p", "pre", "blockquote", "li", "dd", "td", "figcaption"];
/// Shortest block that counts.
const MIN_BLOCK_CHARS: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MainMethod {
    /// A single `<main>` or `role="main"`.
    Landmark,
    /// A single `<article>`.
    Article,
    /// Chosen by text density.
    Density,
    /// Nothing stood out: the whole body.
    Body,
    /// The document has no body.
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct MainContent {
    pub method: MainMethod,
    /// 0 to 1. Landmarks are trusted; density is a guess.
    pub confidence: f32,
    pub text: String,
    pub text_chars: usize,
    /// Share of the chosen element's text that is link text.
    pub link_density: f32,
    /// Share of the document's text that is inside the chosen element.
    pub share_of_document: f32,
    pub loc: Option<Loc>,
}

struct Sizes {
    /// Characters of non-space text under each node.
    text: Vec<u32>,
    /// Characters of that text that are inside links.
    link: Vec<u32>,
}

/// Text and link-text sizes for every subtree, leaving out hidden subtrees.
fn sizes(snapshot: &DomSnapshot) -> Sizes {
    let n = snapshot.len();
    let mut text = vec![0u32; n];
    let mut link = vec![0u32; n];
    let mut hidden = vec![false; n];
    let mut in_link = vec![false; n];
    // Parents come before their children, so flags flow down in one pass…
    for i in 0..n {
        let node = &snapshot.nodes[i];
        let (parent_hidden, parent_link) = node
            .parent
            .map(|p| (hidden[p as usize], in_link[p as usize]))
            .unwrap_or((false, false));
        hidden[i] = parent_hidden || is_hidden(snapshot, i as u32);
        in_link[i] = parent_link || html_tag(snapshot, i as u32) == Some("a");
        if node.kind == NodeKind::Text && !hidden[i] {
            let chars = node
                .text
                .as_deref()
                .map_or(0, |t| t.chars().filter(|c| !c.is_whitespace()).count())
                as u32;
            text[i] = chars;
            if in_link[i] {
                link[i] = chars;
            }
        }
    }
    // …and sizes flow up in one reverse pass.
    for i in (0..n).rev() {
        if let Some(p) = snapshot.nodes[i].parent {
            text[p as usize] += text[i];
            link[p as usize] += link[i];
        }
    }
    Sizes { text, link }
}

fn is_boilerplate(snapshot: &DomSnapshot, index: u32) -> bool {
    let Some(tag) = html_tag(snapshot, index) else {
        return false;
    };
    if BOILERPLATE.contains(&tag) {
        // A <header> inside an article is the article's own heading block.
        if tag == "header" {
            return crate::util::ancestor(snapshot, index, &["article", "main"]).is_none();
        }
        return true;
    }
    snapshot
        .attr(index, "role")
        .is_some_and(|r| BOILERPLATE_ROLES.contains(&r.trim().to_ascii_lowercase().as_str()))
}

fn result(
    snapshot: &DomSnapshot,
    sizes: &Sizes,
    index: u32,
    method: MainMethod,
    confidence: f32,
) -> MainContent {
    let text = visible_text(snapshot, index);
    let own = sizes.text[index as usize] as f32;
    let total = sizes.text[0] as f32;
    MainContent {
        method,
        confidence,
        text_chars: text.chars().count(),
        text,
        link_density: if own > 0.0 {
            sizes.link[index as usize] as f32 / own
        } else {
            0.0
        },
        share_of_document: if total > 0.0 { own / total } else { 0.0 },
        loc: Some(loc(snapshot, index)),
    }
}

pub fn extract_main_content(snapshot: &DomSnapshot) -> MainContent {
    let sizes = sizes(snapshot);
    let shown = |i: u32| sizes.text[i as usize] > 0;

    let mains: Vec<u32> = html_elements(snapshot)
        .filter(|(i, tag)| {
            (*tag == "main"
                || snapshot
                    .attr(*i, "role")
                    .is_some_and(|r| r.trim().eq_ignore_ascii_case("main")))
                && shown(*i)
        })
        .map(|(i, _)| i)
        .collect();
    if let [only] = mains[..] {
        return result(snapshot, &sizes, only, MainMethod::Landmark, 0.9);
    }
    let articles: Vec<u32> = html_elements(snapshot)
        .filter(|(i, tag)| *tag == "article" && shown(*i))
        .map(|(i, _)| i)
        .collect();
    if let [only] = articles[..] {
        return result(snapshot, &sizes, only, MainMethod::Article, 0.75);
    }

    // Density: every prose block gives its size to its parent and half of
    // it to its grandparent.
    let n = snapshot.len();
    let mut score = vec![0f32; n];
    let mut blocked = vec![false; n];
    let mut prose_total = 0f32;
    for i in 0..n {
        let parent_blocked = snapshot.nodes[i]
            .parent
            .is_some_and(|p| blocked[p as usize]);
        blocked[i] = parent_blocked || is_boilerplate(snapshot, i as u32);
        if blocked[i] {
            continue;
        }
        let Some(tag) = html_tag(snapshot, i as u32) else {
            continue;
        };
        if !PROSE.contains(&tag) {
            continue;
        }
        let chars = sizes.text[i] as usize;
        if chars < MIN_BLOCK_CHARS {
            continue;
        }
        let links = sizes.link[i] as f32 / chars as f32;
        let value = chars as f32 * (1.0 - links);
        prose_total += value;
        if let Some(parent) = snapshot.nodes[i].parent {
            score[parent as usize] += value;
            if let Some(grand) = snapshot.nodes[parent as usize].parent {
                score[grand as usize] += value / 2.0;
            }
        }
    }
    let best = (0..n)
        .filter(|i| {
            score[*i] > 0.0
                && any_tag(snapshot, *i as u32)
                    .is_some_and(|t| !matches!(t, "html" | "head" | "body"))
        })
        // The first of equal scores wins, so the result is stable.
        .fold(None::<usize>, |best, i| match best {
            Some(b) if score[b] >= score[i] => Some(b),
            _ => Some(i),
        });
    if let Some(best) = best {
        // How much of the page's prose the winner holds decides how sure we are.
        let captured = (score[best] / prose_total.max(1.0)).min(1.0);
        let confidence = 0.3 + 0.35 * captured;
        return result(
            snapshot,
            &sizes,
            best as u32,
            MainMethod::Density,
            confidence,
        );
    }

    match html_elements(snapshot).find(|(_, tag)| *tag == "body") {
        Some((body, _)) => result(snapshot, &sizes, body, MainMethod::Body, 0.2),
        None => MainContent {
            method: MainMethod::None,
            confidence: 0.0,
            text: String::new(),
            text_chars: 0,
            link_density: 0.0,
            share_of_document: 0.0,
            loc: None,
        },
    }
}
