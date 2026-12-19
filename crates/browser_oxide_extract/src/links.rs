//! Hyperlinks: `a[href]` and `area[href]`.

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

use crate::text::inline_text;
use crate::util::{attr_text, document_base, has_attr, html_elements, loc, tokens, Loc, UrlRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// Same host as the document.
    Internal,
    /// Another host.
    External,
    /// A `#fragment` in this document.
    Fragment,
    Mailto,
    Tel,
    /// A `javascript:` URL. Never resolved or followed.
    Script,
    /// A `data:` or `blob:` URL.
    Data,
    /// A relative reference in a document whose own URL is unknown.
    Relative,
    /// Any other scheme.
    Other,
    /// Not a valid URL.
    Invalid,
}

/// Where the link text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkTextSource {
    Content,
    AriaLabel,
    ImageAlt,
    Title,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    pub href: UrlRef,
    pub kind: LinkKind,
    pub text: String,
    pub text_source: LinkTextSource,
    pub rel: Vec<String>,
    pub nofollow: bool,
    pub target: Option<String>,
    pub download: bool,
    pub hreflang: Option<String>,
    pub loc: Loc,
}

fn classify(href: &UrlRef, base: Option<&url::Url>) -> LinkKind {
    if href.raw.starts_with('#') {
        return LinkKind::Fragment;
    }
    match href.scheme.as_deref() {
        Some("http" | "https") => match (&href.resolved, base) {
            (Some(resolved), Some(base)) => {
                let same = url::Url::parse(resolved).is_ok_and(|u| {
                    u.host_str().map(str::to_ascii_lowercase)
                        == base.host_str().map(str::to_ascii_lowercase)
                });
                if same {
                    LinkKind::Internal
                } else {
                    LinkKind::External
                }
            }
            (Some(_), None) => LinkKind::External,
            (None, _) => LinkKind::Invalid,
        },
        Some("mailto") => LinkKind::Mailto,
        Some("tel" | "sms") => LinkKind::Tel,
        Some("javascript" | "vbscript") => LinkKind::Script,
        Some("data" | "blob") => LinkKind::Data,
        Some(_) => LinkKind::Other,
        None if base.is_none() => LinkKind::Relative,
        None => LinkKind::Invalid,
    }
}

fn first_image_alt(snapshot: &DomSnapshot, index: u32) -> Option<String> {
    snapshot.descendants(index).into_iter().find_map(|i| {
        if crate::util::is_tag(snapshot, i, "img") {
            attr_text(snapshot, i, "alt")
        } else {
            None
        }
    })
}

pub fn extract_links(snapshot: &DomSnapshot) -> Vec<Link> {
    let base = document_base(snapshot);
    let mut out = Vec::new();
    for (index, tag) in html_elements(snapshot) {
        if tag != "a" && tag != "area" {
            continue;
        }
        let Some(raw) = snapshot.attr(index, "href") else {
            continue;
        };
        let href = UrlRef::new(raw, base.as_ref());
        let kind = if raw.trim().is_empty() {
            // An empty href points at the document itself.
            LinkKind::Fragment
        } else {
            classify(&href, base.as_ref())
        };
        let content = inline_text(snapshot, index);
        let (text, text_source) = if !content.is_empty() {
            (content, LinkTextSource::Content)
        } else if let Some(label) = attr_text(snapshot, index, "aria-label") {
            (label, LinkTextSource::AriaLabel)
        } else if let Some(alt) =
            attr_text(snapshot, index, "alt").or_else(|| first_image_alt(snapshot, index))
        {
            (alt, LinkTextSource::ImageAlt)
        } else if let Some(title) = attr_text(snapshot, index, "title") {
            (title, LinkTextSource::Title)
        } else {
            (String::new(), LinkTextSource::None)
        };
        let rel = tokens(snapshot, index, "rel");
        out.push(Link {
            href,
            kind,
            text,
            text_source,
            nofollow: rel.iter().any(|r| r == "nofollow"),
            rel,
            target: attr_text(snapshot, index, "target"),
            download: has_attr(snapshot, index, "download"),
            hreflang: attr_text(snapshot, index, "hreflang"),
            loc: loc(snapshot, index),
        });
    }
    out
}
