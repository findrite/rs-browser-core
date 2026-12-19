//! Find the next and previous page of a paginated listing.
//!
//! Everything here reads the snapshot; nothing is fetched. A candidate is
//! only ever an `http`/`https` URL on the document's own host. A control
//! that loads more content with a script and has no address to fetch is
//! listed under [`Pagination::load_more`] instead.

use std::collections::BTreeMap;

use browser_oxide_extract::{document_base, extract_links, inline_text, Link, Loc, UrlRef};
use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::Serialize;
use url::Url;

use crate::shorten;

/// The signal a candidate was found by, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSource {
    /// `<link rel="next">` or `<link rel="prev">` in the document head.
    RelLink,
    /// `<a rel="next">` or `<a rel="prev">`.
    RelAnchor,
    /// An `aria-label` such as "Next page".
    AriaLabel,
    /// Link text such as "Next", "Older posts" or "»".
    Text,
    /// A run of links whose text is a page number.
    NumberSequence,
    /// A link whose address is this document's with the page number one
    /// higher or lower.
    UrlPattern,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub url: UrlRef,
    pub text: String,
    pub source: CandidateSource,
    /// 0 to 1. Above 0.8 the page says so itself; below 0.5 it is a guess.
    pub confidence: f32,
    /// The page number, when the link states one.
    pub page: Option<u32>,
    pub loc: Loc,
}

/// A control that loads more content without a fetchable address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadMore {
    pub text: String,
    /// Why it cannot be followed here.
    pub reason: String,
    pub loc: Loc,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Pagination {
    pub next: Option<Candidate>,
    pub prev: Option<Candidate>,
    /// Numbered page links, in document order.
    pub pages: Vec<Candidate>,
    pub load_more: Vec<LoadMore>,
    /// The page this document is, when the page or its URL says so.
    pub current_page: Option<u32>,
    /// What was found, in words.
    pub evidence: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Next,
    Prev,
}

const NEXT_WORDS: &[&str] = &[
    "next",
    "next page",
    "next posts",
    "older",
    "older posts",
    "older entries",
    "older articles",
];
const PREV_WORDS: &[&str] = &[
    "prev",
    "previous",
    "previous page",
    "previous posts",
    "newer",
    "newer posts",
    "newer entries",
    "newer articles",
];
const NEXT_ARROWS: &[char] = &['›', '»', '→', '>', '⟩', '▶', '❯'];
const PREV_ARROWS: &[char] = &['‹', '«', '←', '<', '⟨', '◀', '❮'];
const LOAD_MORE_WORDS: &[&str] = &[
    "load more",
    "show more",
    "see more",
    "view more",
    "more results",
    "more posts",
    "more articles",
    "load more results",
    "show more results",
];
const CONTAINER_HINTS: &[&str] = &["pagination", "pager", "paging", "page-numbers", "pagenav"];
const PAGE_KEYS: &[&str] = &["page", "p", "pg", "paged", "pagenum", "page_num", "pageno"];

/// What a label means, if it reads as a pagination word or arrow.
fn direction(label: &str) -> Option<Direction> {
    let lower = label.trim().to_lowercase();
    if lower.is_empty() || lower.chars().count() > 40 {
        return None;
    }
    let has_next = lower.chars().any(|c| NEXT_ARROWS.contains(&c));
    let has_prev = lower.chars().any(|c| PREV_ARROWS.contains(&c));
    let words: String = lower
        .chars()
        .filter(|c| !NEXT_ARROWS.contains(c) && !PREV_ARROWS.contains(c))
        .collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return match (has_next, has_prev) {
            (true, false) => Some(Direction::Next),
            (false, true) => Some(Direction::Prev),
            _ => None,
        };
    }
    if NEXT_WORDS.contains(&words.as_str()) {
        Some(Direction::Next)
    } else if PREV_WORDS.contains(&words.as_str()) {
        Some(Direction::Prev)
    } else {
        None
    }
}

fn is_load_more(label: &str) -> bool {
    let lower = label.trim().to_lowercase();
    let lower = lower.trim_end_matches(['.', '…', ' ']);
    LOAD_MORE_WORDS.contains(&lower)
}

fn loc(snapshot: &DomSnapshot, index: u32) -> Loc {
    let node = snapshot.node(index);
    Loc {
        index,
        id: node.map(|n| n.id.clone()).unwrap_or_default(),
        path: node.map(|n| n.path.clone()).unwrap_or_default(),
    }
}

fn tag(snapshot: &DomSnapshot, index: u32) -> Option<&str> {
    let node = snapshot.node(index)?;
    if node.kind == NodeKind::Element && node.ns.is_none() {
        node.tag.as_deref()
    } else {
        None
    }
}

fn is_pagination_container(snapshot: &DomSnapshot, index: u32) -> bool {
    if tag(snapshot, index) == Some("nav") {
        return true;
    }
    if snapshot
        .attr(index, "role")
        .is_some_and(|r| r.trim().eq_ignore_ascii_case("navigation"))
    {
        return true;
    }
    ["class", "id", "aria-label"].iter().any(|name| {
        snapshot.attr(index, name).is_some_and(|v| {
            let v = v.to_ascii_lowercase();
            CONTAINER_HINTS.iter().any(|h| v.contains(h))
        })
    })
}

/// The nearest ancestor that looks like a pagination block.
fn container(snapshot: &DomSnapshot, index: u32) -> Option<u32> {
    let mut current = snapshot.node(index)?.parent;
    while let Some(i) = current {
        if is_pagination_container(snapshot, i) {
            return Some(i);
        }
        current = snapshot.node(i)?.parent;
    }
    None
}

/// The group numbered links are counted in: the pagination block, or else
/// the parent of the link's list item (or of the link).
fn group(snapshot: &DomSnapshot, index: u32) -> Option<u32> {
    if let Some(c) = container(snapshot, index) {
        return Some(c);
    }
    let parent = snapshot.node(index)?.parent?;
    if tag(snapshot, parent) == Some("li") {
        snapshot.node(parent)?.parent
    } else {
        Some(parent)
    }
}

fn url_ref(raw: &str, base: Option<&Url>) -> UrlRef {
    let trimmed = raw.trim();
    let parsed = match Url::parse(trimmed) {
        Ok(url) => Some(url),
        Err(url::ParseError::RelativeUrlWithoutBase) => base.and_then(|b| b.join(trimmed).ok()),
        Err(_) => None,
    };
    let scheme = parsed.as_ref().map(|u| u.scheme().to_string());
    let resolved = parsed
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(String::from);
    let cut = trimmed.chars().count() > 2048;
    let raw: String = trimmed
        .chars()
        .filter(|c| !c.is_control())
        .take(2048)
        .collect();
    UrlRef {
        raw,
        cut,
        resolved,
        scheme,
    }
}

fn without_fragment(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

/// The resolved target when it is a web address on the document's host
/// and not the document itself.
fn usable(href: &UrlRef, document: &Url) -> Option<Url> {
    let target = Url::parse(href.resolved.as_deref()?).ok()?;
    let same_host = target.host_str().map(str::to_ascii_lowercase)
        == document.host_str().map(str::to_ascii_lowercase);
    if !same_host || without_fragment(&target) == without_fragment(document) {
        return None;
    }
    Some(target)
}

/// The page number a URL states, and the URL with that number taken out
/// (so two pages of one listing compare equal).
fn page_of(url: &Url) -> Option<(u32, String)> {
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    if let Some(at) = pairs.iter().position(|(k, v)| {
        PAGE_KEYS.contains(&k.to_ascii_lowercase().as_str()) && v.parse::<u32>().is_ok()
    }) {
        let number = pairs[at].1.parse().ok()?;
        let mut rest = without_fragment(url);
        rest.set_query(None);
        let others: Vec<String> = pairs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != at)
            .map(|(_, (k, v))| format!("{k}={v}"))
            .collect();
        return Some((
            number,
            format!("{rest}?{}&{}=#", others.join("&"), pairs[at].0),
        ));
    }
    let segments: Vec<&str> = url.path().split('/').collect();
    let at = segments.windows(2).position(|w| {
        matches!(w[0].to_ascii_lowercase().as_str(), "page" | "p") && w[1].parse::<u32>().is_ok()
    })?;
    let number = segments[at + 1].parse().ok()?;
    let mut shape: Vec<&str> = segments.clone();
    shape[at + 1] = "#";
    Some((
        number,
        format!(
            "{}://{}{}?{}",
            url.scheme(),
            url.authority(),
            shape.join("/"),
            url.query().unwrap_or("")
        ),
    ))
}

/// The same listing without any page number: what page 1 usually looks like.
fn listing_of(url: &Url) -> String {
    let mut plain = without_fragment(url);
    plain.set_query(None);
    let path = plain.path().trim_end_matches('/').to_string();
    format!(
        "{}://{}{}?{}",
        plain.scheme(),
        plain.authority(),
        path,
        url.query().unwrap_or("")
    )
}

/// True when `shape` (from [`page_of`]) is `listing` with a page number added.
fn extends_listing(target: &Url, listing: &str) -> bool {
    let pairs: Vec<(String, String)> = target.query_pairs().into_owned().collect();
    let mut plain = without_fragment(target);
    if let Some(at) = pairs.iter().position(|(k, v)| {
        PAGE_KEYS.contains(&k.to_ascii_lowercase().as_str()) && v.parse::<u32>().is_ok()
    }) {
        let others: Vec<String> = pairs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != at)
            .map(|(_, (k, v))| format!("{k}={v}"))
            .collect();
        let query = others.join("&");
        plain.set_query((!query.is_empty()).then_some(query.as_str()));
        return listing_of(&plain) == listing;
    }
    let segments: Vec<&str> = target.path().split('/').collect();
    let Some(at) = segments.windows(2).position(|w| {
        matches!(w[0].to_ascii_lowercase().as_str(), "page" | "p") && w[1].parse::<u32>().is_ok()
    }) else {
        return false;
    };
    let mut kept: Vec<&str> = segments.clone();
    kept.drain(at..=at + 1);
    plain.set_path(&kept.join("/"));
    listing_of(&plain) == listing
}

struct Found {
    direction: Direction,
    candidate: Candidate,
}

fn better(current: &Option<Candidate>, candidate: &Candidate) -> bool {
    current
        .as_ref()
        .is_none_or(|c| candidate.confidence > c.confidence)
}

/// Look for pagination in a document.
pub fn find_pagination(snapshot: &DomSnapshot) -> Pagination {
    let mut out = Pagination::default();
    let base = document_base(snapshot);
    let document = snapshot
        .source
        .url
        .as_deref()
        .and_then(|u| Url::parse(u).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"));
    let links = extract_links(snapshot);
    load_more(snapshot, &links, &mut out);
    let Some(document) = document else {
        out.evidence.push(
            "the document has no web address, so no link can be checked against its host"
                .to_string(),
        );
        return out;
    };

    let mut found: Vec<Found> = Vec::new();

    // 1. <link rel=next|prev>
    for (i, node) in snapshot.nodes.iter().enumerate() {
        let i = i as u32;
        if tag(snapshot, i) != Some("link") {
            continue;
        }
        let rel: Vec<String> = snapshot
            .attr(i, "rel")
            .unwrap_or("")
            .split_ascii_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        let direction = if rel.iter().any(|r| r == "next") {
            Direction::Next
        } else if rel.iter().any(|r| r == "prev" || r == "previous") {
            Direction::Prev
        } else {
            continue;
        };
        let Some(href) = snapshot.attr(i, "href").filter(|h| !h.trim().is_empty()) else {
            continue;
        };
        let url = url_ref(href, base.as_ref());
        if usable(&url, &document).is_none() {
            out.evidence.push(format!(
                "ignored <link rel> at {}: not a page on this host",
                node.path
            ));
            continue;
        }
        found.push(Found {
            direction,
            candidate: Candidate {
                page: Url::parse(url.resolved.as_deref().unwrap_or(""))
                    .ok()
                    .and_then(|u| page_of(&u))
                    .map(|p| p.0),
                url,
                text: String::new(),
                source: CandidateSource::RelLink,
                confidence: 0.95,
                loc: loc(snapshot, i),
            },
        });
    }

    // 2–3. anchors: rel, aria-label, text
    let document_page = page_of(&document);
    let listing = listing_of(&document);
    let mut numbered: BTreeMap<u32, Vec<Candidate>> = BTreeMap::new();
    for link in &links {
        let Some(target) = usable(&link.href, &document) else {
            continue;
        };
        let index = link.loc.index;
        let in_container = container(snapshot, index).is_some();
        let target_page = page_of(&target);
        let make = |source, confidence| Candidate {
            url: link.href.clone(),
            text: shorten(link.text.trim(), 80),
            source,
            confidence,
            page: target_page.as_ref().map(|p| p.0),
            loc: link.loc.clone(),
        };
        if link.rel.iter().any(|r| r == "next") {
            found.push(Found {
                direction: Direction::Next,
                candidate: make(CandidateSource::RelAnchor, 0.9),
            });
        } else if link.rel.iter().any(|r| r == "prev" || r == "previous") {
            found.push(Found {
                direction: Direction::Prev,
                candidate: make(CandidateSource::RelAnchor, 0.9),
            });
        }
        let weight = if in_container { 0.7 } else { 0.45 };
        if let Some(d) = snapshot.attr(index, "aria-label").and_then(direction) {
            found.push(Found {
                direction: d,
                candidate: make(CandidateSource::AriaLabel, weight),
            });
        } else if let Some(d) = direction(&link.text) {
            found.push(Found {
                direction: d,
                candidate: make(CandidateSource::Text, weight),
            });
        }

        // 4. numbered links
        if let Ok(number) = link.text.trim().parse::<u32>() {
            if let Some(g) = group(snapshot, index) {
                let mut candidate = make(
                    CandidateSource::NumberSequence,
                    if in_container { 0.75 } else { 0.6 },
                );
                candidate.page = Some(number);
                numbered.entry(g).or_default().push(candidate);
            }
        }

        // 5. the document's own address with the next or previous number
        match (&document_page, &target_page) {
            (Some((here, shape)), Some((there, target_shape))) if shape == target_shape => {
                if *there == here.saturating_add(1) {
                    found.push(Found {
                        direction: Direction::Next,
                        candidate: make(CandidateSource::UrlPattern, 0.5),
                    });
                } else if there.checked_add(1) == Some(*here) {
                    found.push(Found {
                        direction: Direction::Prev,
                        candidate: make(CandidateSource::UrlPattern, 0.5),
                    });
                }
            }
            (None, Some((2, _))) if extends_listing(&target, &listing) => {
                found.push(Found {
                    direction: Direction::Next,
                    candidate: make(CandidateSource::UrlPattern, 0.4),
                });
            }
            _ => {}
        }
    }

    // Numbered links count only as a run of two or more different numbers.
    for (g, mut run) in numbered {
        let mut numbers: Vec<u32> = run.iter().filter_map(|c| c.page).collect();
        numbers.sort_unstable();
        numbers.dedup();
        if numbers.len() < 2 {
            continue;
        }
        if out.current_page.is_none() {
            out.current_page = current_in(snapshot, g);
        }
        out.pages.append(&mut run);
    }
    out.pages.sort_by_key(|c| c.loc.index);
    if out.current_page.is_none() {
        out.current_page = document_page.as_ref().map(|p| p.0);
    }
    if let Some(current) = out.current_page {
        for page in &out.pages {
            let direction = if page.page == current.checked_add(1) {
                Direction::Next
            } else if page.page.and_then(|p| p.checked_add(1)) == Some(current) {
                Direction::Prev
            } else {
                continue;
            };
            let mut candidate = page.clone();
            candidate.confidence = 0.55;
            found.push(Found {
                direction,
                candidate,
            });
        }
    }

    for f in found {
        let slot = match f.direction {
            Direction::Next => &mut out.next,
            Direction::Prev => &mut out.prev,
        };
        if better(slot, &f.candidate) {
            *slot = Some(f.candidate);
        }
    }
    for (name, slot) in [("next", &out.next), ("previous", &out.prev)] {
        if let Some(c) = slot {
            out.evidence.push(format!(
                "{name} page from {} at {} (confidence {:.2})",
                source_text(c.source),
                c.loc.path,
                c.confidence
            ));
        }
    }
    if !out.pages.is_empty() {
        out.evidence
            .push(format!("{} numbered page links", out.pages.len()));
    }
    if let Some((n, _)) = document_page {
        out.evidence
            .push(format!("the document address states page {n}"));
    }
    out
}

fn source_text(source: CandidateSource) -> &'static str {
    match source {
        CandidateSource::RelLink => "<link rel>",
        CandidateSource::RelAnchor => "<a rel>",
        CandidateSource::AriaLabel => "an aria-label",
        CandidateSource::Text => "link text",
        CandidateSource::NumberSequence => "a run of page numbers",
        CandidateSource::UrlPattern => "the page number in the address",
    }
}

/// The page number marked as current inside a pagination block.
fn current_in(snapshot: &DomSnapshot, group: u32) -> Option<u32> {
    snapshot.descendants(group).into_iter().find_map(|i| {
        tag(snapshot, i)?;
        let marked = snapshot.attr(i, "aria-current").is_some_and(|v| {
            let v = v.trim();
            !v.is_empty() && !v.eq_ignore_ascii_case("false")
        }) || snapshot.attr(i, "class").is_some_and(|c| {
            c.split_ascii_whitespace().any(|t| {
                matches!(
                    t.to_ascii_lowercase().as_str(),
                    "current" | "active" | "selected"
                )
            })
        });
        if !marked {
            return None;
        }
        inline_text(snapshot, i).trim().parse().ok()
    })
}

/// Buttons, and links without a fetchable address, that load more content.
fn load_more(snapshot: &DomSnapshot, links: &[Link], out: &mut Pagination) {
    const REASON: &str =
        "no address to fetch; the content is loaded by a script and needs a script-capable backend";
    for (i, node) in snapshot.nodes.iter().enumerate() {
        let i = i as u32;
        let Some(name) = tag(snapshot, i) else {
            continue;
        };
        let is_button = name == "button"
            || snapshot
                .attr(i, "role")
                .is_some_and(|r| r.trim().eq_ignore_ascii_case("button"))
            || (name == "input"
                && snapshot
                    .attr(i, "type")
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("button")));
        let is_anchor = name == "a";
        if !is_button && !is_anchor {
            continue;
        }
        if is_anchor && !is_button {
            // An anchor with a real web address is an ordinary link.
            let fetchable = links.iter().any(|l| {
                l.loc.index == i && l.href.resolved.is_some() && !l.href.raw.starts_with('#')
            });
            if fetchable {
                continue;
            }
        }
        let label = snapshot
            .attr(i, "aria-label")
            .map(str::to_string)
            .filter(|l| !l.trim().is_empty())
            .or_else(|| {
                (name == "input")
                    .then(|| snapshot.attr(i, "value").map(str::to_string))
                    .flatten()
            })
            .unwrap_or_else(|| inline_text(snapshot, i));
        let scripted_next = is_anchor && direction(&label) == Some(Direction::Next);
        if is_load_more(&label) || scripted_next {
            out.load_more.push(LoadMore {
                text: shorten(label.trim(), 80),
                reason: REASON.to_string(),
                loc: Loc {
                    index: i,
                    id: node.id.clone(),
                    path: node.path.clone(),
                },
            });
        }
    }
    if !out.load_more.is_empty() {
        out.evidence.push(format!(
            "{} control(s) that load more content with a script",
            out.load_more.len()
        ));
    }
}

#[cfg(test)]
mod tests {
    use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

    use super::*;

    const HERE: &str = "https://example.com/blog/?page=2";

    fn at(url: &str, body: &str) -> Pagination {
        let html =
            format!("<!doctype html><html><head><title>t</title></head><body>{body}</body></html>");
        find_pagination(&snapshot_from_html(
            &html,
            Some(url),
            &SnapshotOptions::default(),
        ))
    }

    fn resolved(c: &Option<Candidate>) -> Option<&str> {
        c.as_ref().and_then(|c| c.url.resolved.as_deref())
    }

    #[test]
    fn link_rel_in_the_head() {
        let html = r#"<html><head><link rel="next" href="?page=3"><link rel="prev" href="/blog/"></head><body></body></html>"#;
        let p = find_pagination(&snapshot_from_html(
            html,
            Some(HERE),
            &SnapshotOptions::default(),
        ));
        assert_eq!(resolved(&p.next), Some("https://example.com/blog/?page=3"));
        assert_eq!(resolved(&p.prev), Some("https://example.com/blog/"));
        let next = p.next.unwrap();
        assert_eq!(next.source, CandidateSource::RelLink);
        assert!(next.confidence > 0.9);
        assert_eq!(next.page, Some(3));
        assert_eq!(p.current_page, Some(2));
    }

    #[test]
    fn anchor_rel() {
        let p = at(
            "https://example.com/list",
            r#"<a rel="next" href="/list/2">onwards</a> <a rel="prev nofollow" href="/list/0">back</a>"#,
        );
        assert_eq!(p.next.as_ref().unwrap().source, CandidateSource::RelAnchor);
        assert_eq!(resolved(&p.next), Some("https://example.com/list/2"));
        assert_eq!(resolved(&p.prev), Some("https://example.com/list/0"));
    }

    #[test]
    fn link_rel_wins_over_text() {
        let html = r#"<html><head><link rel="next" href="/a"></head><body><nav><a href="/b">Next</a></nav></body></html>"#;
        let p = find_pagination(&snapshot_from_html(
            html,
            Some("https://example.com/"),
            &SnapshotOptions::default(),
        ));
        assert_eq!(resolved(&p.next), Some("https://example.com/a"));
    }

    #[test]
    fn text_and_arrows_weigh_more_inside_a_pagination_block() {
        let inside = at(
            "https://example.com/n",
            r#"<div class="Pagination"><a href="/n/1">« Previous</a><a href="/n/3">Next »</a></div>"#,
        );
        let next = inside.next.unwrap();
        assert_eq!(next.source, CandidateSource::Text);
        assert!(next.confidence >= 0.7);
        assert_eq!(
            inside.prev.unwrap().url.resolved.as_deref(),
            Some("https://example.com/n/1")
        );

        let outside = at(
            "https://example.com/n",
            r#"<p><a href="/older">Older posts</a> <a href="/arrow">›</a></p>"#,
        );
        let next = outside.next.unwrap();
        assert!(next.confidence < 0.5);
        assert_eq!(
            next.url.resolved.as_deref(),
            Some("https://example.com/older")
        );
    }

    #[test]
    fn ordinary_words_are_not_pagination() {
        let p = at(
            "https://example.com/",
            r#"<nav><a href="/next-steps">Next steps for the team</a><a href="/more">More</a><a href="/p">Previous work and newer ideas</a></nav>"#,
        );
        assert_eq!(p.next, None);
        assert_eq!(p.prev, None);
    }

    #[test]
    fn aria_label() {
        let p = at(
            "https://example.com/s",
            r#"<ul role="navigation"><li><a href="/s?p=2" aria-label="Next page"><img src="a.png" alt=""></a></li></ul>"#,
        );
        let next = p.next.unwrap();
        assert_eq!(next.source, CandidateSource::AriaLabel);
        assert_eq!(next.page, Some(2));
    }

    #[test]
    fn a_run_of_numbers_with_a_current_page() {
        let p = at(
            "https://example.com/items",
            r#"<ul class="pager"><li><a href="/items?page=1">1</a></li><li><span aria-current="page">2</span></li><li><a href="/items?page=3">3</a></li><li><a href="/items?page=4">4</a></li></ul><p>Call <a href="/tel">5</a></p>"#,
        );
        assert_eq!(p.pages.len(), 3);
        assert!(p
            .pages
            .iter()
            .all(|c| c.source == CandidateSource::NumberSequence));
        assert_eq!(p.current_page, Some(2));
        assert_eq!(resolved(&p.next), Some("https://example.com/items?page=3"));
        assert_eq!(resolved(&p.prev), Some("https://example.com/items?page=1"));
        assert_eq!(p.next.unwrap().source, CandidateSource::NumberSequence);
    }

    #[test]
    fn a_single_numeric_link_is_not_a_run() {
        let p = at("https://example.com/", r#"<p><a href="/2024">2024</a></p>"#);
        assert!(p.pages.is_empty());
        assert_eq!(p.next, None);
    }

    #[test]
    fn the_address_pattern_in_the_query() {
        let p = at(
            HERE,
            r#"<p><a href="/blog/?page=3">more stories</a> <a href="/blog/?page=1">start</a> <a href="/shop/?page=3">shop</a></p>"#,
        );
        let next = p.next.unwrap();
        assert_eq!(next.source, CandidateSource::UrlPattern);
        assert_eq!(
            next.url.resolved.as_deref(),
            Some("https://example.com/blog/?page=3")
        );
        assert_eq!(
            p.prev.unwrap().url.resolved.as_deref(),
            Some("https://example.com/blog/?page=1")
        );
    }

    #[test]
    fn the_address_pattern_in_the_path() {
        let p = at(
            "https://example.com/news/page/4/",
            r#"<a href="/news/page/5/">a</a><a href="/news/page/3/">b</a><a href="/sport/page/5/">c</a>"#,
        );
        assert_eq!(resolved(&p.next), Some("https://example.com/news/page/5/"));
        assert_eq!(resolved(&p.prev), Some("https://example.com/news/page/3/"));
        assert_eq!(p.current_page, Some(4));
    }

    #[test]
    fn page_two_of_a_first_page_without_a_number() {
        let p = at(
            "https://example.com/news/",
            r#"<a href="/news/page/2/">archive</a> <a href="/sport/page/2/">sport</a>"#,
        );
        let next = p.next.unwrap();
        assert_eq!(
            next.url.resolved.as_deref(),
            Some("https://example.com/news/page/2/")
        );
        assert!(next.confidence < 0.5);
        let q = at(
            "https://example.com/find?q=cats",
            r#"<a href="/find?q=cats&page=2">x</a><a href="/find?q=dogs&page=2">y</a>"#,
        );
        assert_eq!(
            resolved(&q.next),
            Some("https://example.com/find?q=cats&page=2")
        );
    }

    #[test]
    fn another_host_is_never_the_next_page() {
        let html = r#"<html><head><link rel="next" href="https://evil.example.net/2"></head><body><a rel="next" href="//other.example.org/2">Next</a><nav><a href="https://elsewhere.test/3">Next</a></nav></body></html>"#;
        let p = find_pagination(&snapshot_from_html(
            html,
            Some("https://example.com/1"),
            &SnapshotOptions::default(),
        ));
        assert_eq!(p.next, None);
        assert!(p
            .evidence
            .iter()
            .any(|e| e.contains("not a page on this host")));
    }

    #[test]
    fn script_links_are_never_addresses() {
        let p = at(
            "https://example.com/feed",
            r##"<nav><a rel="next" href="javascript:loadNext()">Next</a><a href="#">Load more</a><a href="data:text/html,x">Next</a></nav><button type="button">Show more…</button><div role="button">Load more</div><button>Subscribe</button><input type="button" value="Load more">"##,
        );
        assert_eq!(p.next, None);
        assert_eq!(p.prev, None);
        let texts: Vec<&str> = p.load_more.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Next",
                "Load more",
                "Next",
                "Show more…",
                "Load more",
                "Load more"
            ]
        );
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("javascript:"), "{json}");
        assert!(p.load_more[0].reason.contains("script"));
    }

    #[test]
    fn the_page_itself_is_not_its_next_page() {
        let p = at(
            "https://example.com/a",
            r#"<nav><a href="/a#top">Next</a><a href="/a">Next</a></nav>"#,
        );
        assert_eq!(p.next, None);
    }

    #[test]
    fn a_document_without_an_address_gives_no_candidates() {
        let html = r#"<nav><a rel="next" href="https://example.com/2">Next</a></nav><button>Load more</button>"#;
        let p = find_pagination(&snapshot_from_html(html, None, &SnapshotOptions::default()));
        assert_eq!(p.next, None);
        assert_eq!(p.load_more.len(), 1);
        assert!(p.evidence.iter().any(|e| e.contains("no web address")));
    }

    #[test]
    fn base_href_is_used_to_resolve() {
        let html = r#"<html><head><base href="https://example.com/deep/dir/"><link rel="next" href="p2"></head><body></body></html>"#;
        let p = find_pagination(&snapshot_from_html(
            html,
            Some("https://example.com/x"),
            &SnapshotOptions::default(),
        ));
        assert_eq!(resolved(&p.next), Some("https://example.com/deep/dir/p2"));
    }
}
