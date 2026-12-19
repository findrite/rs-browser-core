//! Bring a page's external scripts into the document, through the polite
//! fetcher, so a script-running backend needs no network of its own.

use browser_oxide_extract::document_base;
use browser_oxide_fetch::Fetcher;
use browser_oxide_snapshot::{Attr, DomSnapshot, NodeKind, SnapNode};
use serde::Serialize;
use url::Url;

use crate::assess::is_script;

/// Attribute that remembers where an inlined script came from.
pub const INLINED_FROM: &str = "data-bo-inlined-from";

/// Limits for fetching a page's scripts.
#[derive(Debug, Clone)]
pub struct InlineOptions {
    /// External scripts fetched for one page.
    pub max_scripts: usize,
    /// Total bytes of script fetched for one page.
    pub max_total_bytes: usize,
}

impl Default for InlineOptions {
    fn default() -> Self {
        Self {
            max_scripts: 40,
            max_total_bytes: 8 * 1024 * 1024,
        }
    }
}

/// What happened to one external script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum ScriptOutcome {
    Inlined,
    /// The address is not `http`/`https` or does not parse.
    SkippedAddress,
    /// Past [`InlineOptions::max_scripts`] or `max_total_bytes`.
    SkippedLimit,
    /// The fetcher refused or failed; `kind` is its error kind
    /// (`robots_disallowed`, `private_address`, `timeout`…).
    Failed {
        kind: String,
        message: String,
    },
    /// The server answered with an error status.
    HttpStatus {
        status: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScriptRecord {
    /// The `src` as written.
    pub src: String,
    pub url: Option<String>,
    pub bytes: usize,
    #[serde(flatten)]
    pub outcome: ScriptOutcome,
}

/// A document with its external scripts inlined.
#[derive(Debug, Clone)]
pub struct Inlined {
    pub html: String,
    pub scripts: Vec<ScriptRecord>,
    pub inline_scripts: usize,
    pub fetched_bytes: usize,
}

/// Make script text safe to sit inside a `<script>` element: the HTML
/// parser ends the element at `</script` and treats `<!--` specially.
pub(crate) fn neutralise(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + 16);
    let mut rest = code;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let lower: String = tail
            .chars()
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        if lower.starts_with("</script") {
            out.push_str("<\\/");
            rest = &tail[2..];
        } else if lower.starts_with("<!--") {
            out.push_str("<\\!--");
            rest = &tail[4..];
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Fetch every external script of the page and write it into the document.
/// Every request goes through `fetcher`, so its robots.txt handling, rate
/// limits, address guard, size cap and user agent apply unchanged.
pub async fn inline_scripts(
    fetcher: &Fetcher,
    snapshot: &DomSnapshot,
    options: &InlineOptions,
) -> Inlined {
    let base: Option<Url> = document_base(snapshot);
    let mut work = snapshot.clone();
    let mut scripts = Vec::new();
    let mut inline_scripts = 0;
    let mut fetched_bytes = 0;
    let mut fetched = 0;

    let script_nodes: Vec<u32> = (0..snapshot.nodes.len() as u32)
        .filter(|i| is_script(snapshot, *i))
        .collect();
    for index in script_nodes {
        let Some(src) = snapshot
            .attr(index, "src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            inline_scripts += 1;
            continue;
        };
        let resolved = match Url::parse(src) {
            Ok(url) => Some(url),
            Err(url::ParseError::RelativeUrlWithoutBase) => {
                base.as_ref().and_then(|b| b.join(src).ok())
            }
            Err(_) => None,
        }
        .filter(|u| matches!(u.scheme(), "http" | "https"));
        let mut record = ScriptRecord {
            src: src.chars().take(2048).collect(),
            url: resolved.as_ref().map(Url::to_string),
            bytes: 0,
            outcome: ScriptOutcome::SkippedAddress,
        };
        let Some(url) = resolved else {
            scripts.push(record);
            continue;
        };
        if fetched >= options.max_scripts || fetched_bytes >= options.max_total_bytes {
            record.outcome = ScriptOutcome::SkippedLimit;
            scripts.push(record);
            continue;
        }
        fetched += 1;
        match fetcher.fetch(url.as_str()).await {
            Err(e) => {
                record.outcome = ScriptOutcome::Failed {
                    kind: e.kind().to_string(),
                    message: e.to_string(),
                };
            }
            Ok(result) if !(200..300).contains(&result.status) => {
                record.outcome = ScriptOutcome::HttpStatus {
                    status: result.status,
                };
            }
            Ok(result) => {
                record.bytes = result.body.len();
                if fetched_bytes + record.bytes > options.max_total_bytes {
                    record.outcome = ScriptOutcome::SkippedLimit;
                } else {
                    fetched_bytes += record.bytes;
                    let code = neutralise(&String::from_utf8_lossy(&result.body));
                    put_inline(&mut work, index, url.as_str(), code);
                    record.outcome = ScriptOutcome::Inlined;
                }
            }
        }
        scripts.push(record);
    }

    Inlined {
        html: format!("<!DOCTYPE html>{}", document_html(&work)),
        scripts,
        inline_scripts,
        fetched_bytes,
    }
}

/// The document element's HTML.
fn document_html(snapshot: &DomSnapshot) -> String {
    snapshot
        .node(DomSnapshot::ROOT)
        .map(|root| {
            root.children
                .iter()
                .filter(|c| {
                    snapshot
                        .node(**c)
                        .is_some_and(|n| n.kind == NodeKind::Element)
                })
                .map(|c| snapshot.outer_html(*c))
                .collect()
        })
        .unwrap_or_default()
}

/// Replace `<script src>` by an inline script holding `code`.
fn put_inline(work: &mut DomSnapshot, index: u32, url: &str, code: String) {
    let text_index = work.nodes.len() as u32;
    let Some(script) = work.nodes.get_mut(index as usize) else {
        return;
    };
    script.attrs.retain(|a| {
        !a.name.eq_ignore_ascii_case("src")
            && !a.name.eq_ignore_ascii_case("integrity")
            && !a.name.eq_ignore_ascii_case("defer")
            && !a.name.eq_ignore_ascii_case("async")
    });
    script.attrs.push(Attr {
        name: INLINED_FROM.into(),
        value: url.into(),
    });
    script.children = vec![text_index];
    let path = format!("{}/text()[1]", script.path);
    // Only serialisation reads this node, so its id and fingerprint are
    // placeholders.
    work.nodes.push(SnapNode {
        id: String::new(),
        kind: NodeKind::Text,
        tag: None,
        ns: None,
        attrs: Vec::new(),
        text: Some(code),
        parent: Some(index),
        children: Vec::new(),
        path,
        fingerprint: String::new(),
        bbox: None,
    });
}

#[cfg(test)]
mod tests {
    use super::neutralise;

    #[test]
    fn closing_tags_inside_script_text_are_neutralised() {
        assert_eq!(neutralise("a<b"), "a<b");
        assert_eq!(
            neutralise("x='</script><p>';y='</SCRIPT >'"),
            "x='<\\/script><p>';y='<\\/SCRIPT >'"
        );
        assert_eq!(neutralise("if(a<!--b){}"), "if(a<\\!--b){}");
        assert_eq!(neutralise("é<é</scripté"), "é<é<\\/scripté");
        assert_eq!(neutralise("<"), "<");
        assert_eq!(neutralise(""), "");
    }
}
