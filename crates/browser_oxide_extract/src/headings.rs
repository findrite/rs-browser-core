//! The heading outline: `h1`–`h6` and `role="heading"`.

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

use crate::text::{inline_text, is_hidden};
use crate::util::{any_tag, attr_u32, html_elements, loc, Loc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadingSource {
    /// An `h1`–`h6` element.
    Tag,
    /// `role="heading"` with `aria-level` (level 2 when missing).
    Aria,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub source: HeadingSource,
    /// True when this heading is more than one level deeper than the one
    /// before it (for example `h2` followed by `h4`).
    pub level_jump: bool,
    pub loc: Loc,
}

fn hidden_by_ancestor(snapshot: &DomSnapshot, index: u32) -> bool {
    let mut current = Some(index);
    while let Some(i) = current {
        if any_tag(snapshot, i).is_some() && is_hidden(snapshot, i) {
            return true;
        }
        current = snapshot.node(i).and_then(|n| n.parent);
    }
    false
}

pub fn extract_headings(snapshot: &DomSnapshot) -> Vec<Heading> {
    let mut out: Vec<Heading> = Vec::new();
    for (index, tag) in html_elements(snapshot) {
        let role_heading = snapshot
            .attr(index, "role")
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("heading"));
        let (level, source) = match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let own = tag.as_bytes()[1] - b'0';
                // aria-level overrides the element's own level.
                let level = attr_u32(snapshot, index, "aria-level")
                    .filter(|l| (1..=9).contains(l))
                    .map_or(own, |l| l as u8);
                (level, HeadingSource::Tag)
            }
            _ if role_heading => {
                let level = attr_u32(snapshot, index, "aria-level")
                    .filter(|l| (1..=9).contains(l))
                    .map_or(2, |l| l as u8);
                (level, HeadingSource::Aria)
            }
            _ => continue,
        };
        if hidden_by_ancestor(snapshot, index) {
            continue;
        }
        let level_jump = out.last().is_some_and(|prev| level > prev.level + 1);
        out.push(Heading {
            level,
            text: inline_text(snapshot, index),
            source,
            level_jump,
            loc: loc(snapshot, index),
        });
    }
    out
}
