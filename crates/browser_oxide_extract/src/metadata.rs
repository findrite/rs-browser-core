//! Document metadata from `<head>`: title, language, description, canonical
//! URL, Open Graph and Twitter card values, feeds, icons and alternates.

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

use crate::text::inline_text;
use crate::util::{attr_text, document_base, html_elements, loc, tokens, Loc, UrlRef};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pair {
    pub name: String,
    pub value: String,
}

/// Which attribute named a `<meta>` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetaKind {
    Name,
    Property,
    HttpEquiv,
    Itemprop,
    Charset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetaTag {
    pub kind: MetaKind,
    /// The name as written, lower-cased.
    pub name: String,
    pub content: String,
    pub loc: Loc,
}

/// A `<link>` with a recognised relation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkTag {
    pub rel: Vec<String>,
    pub href: UrlRef,
    #[serde(rename = "type")]
    pub mime: Option<String>,
    pub title: Option<String>,
    pub hreflang: Option<String>,
    pub sizes: Option<String>,
    pub loc: Loc,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Metadata {
    pub title: Option<String>,
    /// `lang` of the root element.
    pub lang: Option<String>,
    pub dir: Option<String>,
    pub charset: Option<String>,
    pub description: Option<String>,
    pub canonical: Option<UrlRef>,
    /// What relative URLs resolve against (document URL plus `<base>`).
    pub base_url: Option<String>,
    pub author: Option<String>,
    /// Publication time as the page states it; not parsed.
    pub published: Option<String>,
    pub modified: Option<String>,
    pub robots: Option<String>,
    pub viewport: Option<String>,
    pub generator: Option<String>,
    pub keywords: Vec<String>,
    /// `og:*` properties in document order.
    pub open_graph: Vec<Pair>,
    /// `twitter:*` values in document order.
    pub twitter: Vec<Pair>,
    /// RSS, Atom and JSON feeds.
    pub feeds: Vec<LinkTag>,
    pub icons: Vec<LinkTag>,
    /// `rel=alternate` links with `hreflang`.
    pub alternates: Vec<LinkTag>,
    /// Every `<meta>` tag with a name and content.
    pub meta: Vec<MetaTag>,
}

fn first(meta: &[MetaTag], names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        meta.iter()
            .find(|m| m.name == *name && !m.content.is_empty())
            .map(|m| m.content.clone())
    })
}

pub fn extract_metadata(snapshot: &DomSnapshot) -> Metadata {
    let base = document_base(snapshot);
    let mut out = Metadata {
        base_url: base.as_ref().map(|u| u.to_string()),
        ..Metadata::default()
    };

    for (index, tag) in html_elements(snapshot) {
        match tag {
            "html" if out.lang.is_none() && out.dir.is_none() => {
                out.lang = attr_text(snapshot, index, "lang");
                out.dir = attr_text(snapshot, index, "dir");
            }
            "title" if out.title.is_none() => {
                let text = inline_text(snapshot, index);
                if !text.is_empty() {
                    out.title = Some(text);
                }
            }
            "meta" => {
                if let Some(charset) = attr_text(snapshot, index, "charset") {
                    out.charset.get_or_insert(charset.clone());
                    out.meta.push(MetaTag {
                        kind: MetaKind::Charset,
                        name: "charset".into(),
                        content: charset,
                        loc: loc(snapshot, index),
                    });
                    continue;
                }
                let named = [
                    ("name", MetaKind::Name),
                    ("property", MetaKind::Property),
                    ("http-equiv", MetaKind::HttpEquiv),
                    ("itemprop", MetaKind::Itemprop),
                ]
                .into_iter()
                .find_map(|(attr, kind)| attr_text(snapshot, index, attr).map(|n| (n, kind)));
                let Some((name, kind)) = named else { continue };
                let content = attr_text(snapshot, index, "content").unwrap_or_default();
                out.meta.push(MetaTag {
                    kind,
                    name: name.to_ascii_lowercase(),
                    content,
                    loc: loc(snapshot, index),
                });
            }
            "link" => {
                let rel = tokens(snapshot, index, "rel");
                let Some(href) = UrlRef::from_attr(snapshot, index, "href", base.as_ref()) else {
                    continue;
                };
                let link = LinkTag {
                    rel: rel.clone(),
                    href,
                    mime: attr_text(snapshot, index, "type").map(|t| t.to_ascii_lowercase()),
                    title: attr_text(snapshot, index, "title"),
                    hreflang: attr_text(snapshot, index, "hreflang"),
                    sizes: attr_text(snapshot, index, "sizes"),
                    loc: loc(snapshot, index),
                };
                let has = |name: &str| rel.iter().any(|r| r == name);
                if has("canonical") && out.canonical.is_none() {
                    out.canonical = Some(link.href.clone());
                }
                if has("icon") || has("apple-touch-icon") || has("mask-icon") {
                    out.icons.push(link);
                } else if has("alternate") {
                    let feed = link.mime.as_deref().is_some_and(|m| {
                        matches!(
                            m,
                            "application/rss+xml"
                                | "application/atom+xml"
                                | "application/feed+json"
                                | "application/json"
                        )
                    });
                    if feed {
                        out.feeds.push(link);
                    } else if link.hreflang.is_some() {
                        out.alternates.push(link);
                    }
                }
            }
            _ => {}
        }
    }

    out.description = first(
        &out.meta,
        &["description", "og:description", "twitter:description"],
    );
    out.author = first(&out.meta, &["author", "article:author", "dc.creator"]);
    out.published = first(
        &out.meta,
        &[
            "article:published_time",
            "datepublished",
            "date",
            "dc.date",
            "pubdate",
        ],
    );
    out.modified = first(
        &out.meta,
        &[
            "article:modified_time",
            "datemodified",
            "last-modified",
            "og:updated_time",
        ],
    );
    out.robots = first(&out.meta, &["robots"]);
    out.viewport = first(&out.meta, &["viewport"]);
    out.generator = first(&out.meta, &["generator"]);
    out.keywords = first(&out.meta, &["keywords"])
        .map(|k| {
            k.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    if out.charset.is_none() {
        // <meta http-equiv="content-type" content="text/html; charset=…">
        out.charset = out
            .meta
            .iter()
            .find(|m| m.kind == MetaKind::HttpEquiv && m.name == "content-type")
            .and_then(|m| {
                let lower = m.content.to_ascii_lowercase();
                let at = lower.find("charset=")?;
                let value = lower[at + 8..]
                    .trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace())
                    .split(';')
                    .next()?
                    .trim()
                    .to_string();
                (!value.is_empty()).then_some(value)
            });
    }
    for m in &out.meta {
        let pair = || Pair {
            name: m.name.clone(),
            value: m.content.clone(),
        };
        if m.name.starts_with("og:") {
            out.open_graph.push(pair());
        } else if m.name.starts_with("twitter:") {
            out.twitter.push(pair());
        }
    }
    if out.title.is_none() {
        out.title = first(&out.meta, &["og:title", "twitter:title"]);
    }
    out
}
