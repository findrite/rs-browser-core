//! URL and visibility rules shared by the three parts of the crate.

use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use url::Url;

/// Schemes a written or kept URL may have.
pub(crate) const SAFE_SCHEMES: &[&str] = &["http", "https", "mailto", "tel"];

/// Attributes whose value is a URL (or a list of URLs).
pub(crate) const URL_ATTRS: &[&str] = &[
    "href",
    "src",
    "action",
    "formaction",
    "poster",
    "data",
    "cite",
    "background",
    "srcset",
    "xlink:href",
    "ping",
    "manifest",
    "longdesc",
    "usemap",
    "codebase",
    "icon",
];

/// A URL as a browser reads it: leading and trailing C0 controls and spaces
/// removed, and ASCII tab and newlines removed everywhere.
pub(crate) fn browser_trim(raw: &str) -> String {
    raw.trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect()
}

/// The scheme a URL reference names, lower-cased; `None` when it is a
/// relative reference.
pub(crate) fn scheme_of(trimmed: &str) -> Option<String> {
    let mut chars = trimmed.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    for (i, c) in chars {
        if c == ':' {
            return Some(trimmed[..i].to_ascii_lowercase());
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return None;
        }
    }
    None
}

/// True when a reference is relative, a fragment, or names a safe scheme.
pub(crate) fn url_is_safe(raw: &str) -> bool {
    let trimmed = browser_trim(raw);
    match scheme_of(&trimmed) {
        None => true,
        Some(scheme) => SAFE_SCHEMES.contains(&scheme.as_str()),
    }
}

/// Resolve a reference and keep it only when it ends up on one of
/// `schemes`. Without a base, a relative reference is kept as written.
pub(crate) fn resolve(raw: &str, base: Option<&Url>, schemes: &[&str]) -> Option<String> {
    let trimmed = browser_trim(raw);
    if trimmed.is_empty() {
        return None;
    }
    match Url::parse(&trimmed) {
        Ok(url) => schemes.contains(&url.scheme()).then(|| String::from(url)),
        Err(url::ParseError::RelativeUrlWithoutBase) => match base {
            Some(base) => {
                let url = base.join(&trimmed).ok()?;
                schemes.contains(&url.scheme()).then(|| String::from(url))
            }
            None => {
                // Check that it really is relative for a browser too.
                let probe = Url::parse("http://relative.invalid/").ok()?;
                let url = probe.join(&trimmed).ok()?;
                (matches!(url.scheme(), "http" | "https") && schemes.contains(&"http"))
                    .then_some(trimmed)
            }
        },
        Err(_) => None,
    }
}

/// Local name of an element in any namespace.
pub(crate) fn tag(snapshot: &DomSnapshot, index: u32) -> Option<&str> {
    let node = snapshot.node(index)?;
    if node.kind != NodeKind::Element {
        return None;
    }
    node.tag.as_deref()
}

/// Local name of an HTML element; `None` for SVG and MathML.
pub(crate) fn html_tag(snapshot: &DomSnapshot, index: u32) -> Option<&str> {
    let node = snapshot.node(index)?;
    if node.kind != NodeKind::Element || node.ns.is_some() {
        return None;
    }
    node.tag.as_deref()
}

/// Never rendered as text. The same list `browser_oxide_extract` uses for
/// its readable text (that rule is private to it, so it is repeated here).
const SKIPPED: &[&str] = &[
    "script", "style", "noscript", "template", "head", "iframe", "object", "embed", "canvas",
    "audio", "video", "svg", "datalist",
];

/// True when the element itself says it is not shown.
pub(crate) fn is_hidden(snapshot: &DomSnapshot, index: u32) -> bool {
    let Some(name) = tag(snapshot, index) else {
        return false;
    };
    if SKIPPED.contains(&name) || snapshot.attr(index, "hidden").is_some() {
        return true;
    }
    if name == "dialog" && snapshot.attr(index, "open").is_none() {
        return true;
    }
    if name == "input"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_are_read_as_a_browser_reads_them() {
        assert_eq!(
            scheme_of("javascript:alert(1)").as_deref(),
            Some("javascript")
        );
        assert_eq!(scheme_of("JaVaScRiPt:x").as_deref(), Some("javascript"));
        assert_eq!(scheme_of("/a:b"), None);
        assert_eq!(scheme_of("a/b:c"), None);
        assert_eq!(scheme_of("#x:y"), None);
        assert_eq!(scheme_of("?q=a:b"), None);
        assert_eq!(scheme_of("1http:x"), None);
        assert_eq!(scheme_of(""), None);
    }

    #[test]
    fn control_characters_do_not_hide_a_scheme() {
        assert!(!url_is_safe(" \u{1}java\tscr\nipt:alert(1)"));
        assert!(!url_is_safe("data:text/html,x"));
        assert!(!url_is_safe("VBScript:x"));
        assert!(url_is_safe("https://example.com/"));
        assert!(url_is_safe("../a/b?c=d:e"));
        assert!(url_is_safe("#top"));
        assert!(url_is_safe("mailto:a@example.com"));
        assert!(url_is_safe("tel:+1"));
    }

    #[test]
    fn resolve_keeps_only_the_listed_schemes() {
        let base = Url::parse("https://example.com/a/b").ok();
        let http = &["http", "https"];
        assert_eq!(
            resolve("c", base.as_ref(), http).as_deref(),
            Some("https://example.com/a/c")
        );
        assert_eq!(resolve("javascript:x", base.as_ref(), http), None);
        assert_eq!(resolve("mailto:a@b.c", base.as_ref(), http), None);
        assert_eq!(resolve("c?d", None, http).as_deref(), Some("c?d"));
        assert_eq!(resolve("  ", None, http), None);
    }
}
