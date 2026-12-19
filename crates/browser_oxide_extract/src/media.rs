//! Images, audio and video, embedded frames and inline SVG.

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;
use url::Url;

use crate::text::inline_text;
use crate::util::{
    ancestor, any_tag, attr_text, attr_u32, document_base, element_children, has_attr, is_tag, loc,
    Loc, UrlRef,
};

/// One entry of a `srcset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SrcsetCandidate {
    pub url: UrlRef,
    /// `2x`, `640w`… as written; empty when there is none.
    pub descriptor: String,
}

/// A `<source>` of a picture, video or audio element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MediaSource {
    pub src: Option<UrlRef>,
    pub srcset: Vec<SrcsetCandidate>,
    #[serde(rename = "type")]
    pub mime: Option<String>,
    pub media: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AltState {
    /// No `alt` attribute at all.
    Missing,
    /// `alt=""`: the author marked the image as decorative.
    Empty,
    Present,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Image {
    pub src: Option<UrlRef>,
    pub srcset: Vec<SrcsetCandidate>,
    /// `<source>` elements of the surrounding `<picture>`.
    pub sources: Vec<MediaSource>,
    /// A lazy-loading address in `data-src`, when `src` is a placeholder.
    pub lazy_src: Option<UrlRef>,
    pub alt: Option<String>,
    pub alt_state: AltState,
    pub title: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub loading: Option<String>,
    /// Text of the `<figcaption>` when the image is in a `<figure>`.
    pub caption: Option<String>,
    /// True when the image is inside a link.
    pub in_link: bool,
    pub loc: Loc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AvKind {
    Video,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track {
    pub kind: Option<String>,
    pub srclang: Option<String>,
    pub label: Option<String>,
    pub src: Option<UrlRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AvItem {
    pub kind: AvKind,
    pub src: Option<UrlRef>,
    pub sources: Vec<MediaSource>,
    pub tracks: Vec<Track>,
    pub poster: Option<UrlRef>,
    pub controls: bool,
    pub autoplay: bool,
    pub muted: bool,
    pub loc: Loc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameKind {
    Iframe,
    Embed,
    Object,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Frame {
    pub kind: FrameKind,
    pub src: Option<UrlRef>,
    pub title: Option<String>,
    #[serde(rename = "type")]
    pub mime: Option<String>,
    /// The `sandbox` attribute as written; `None` when the frame is not sandboxed.
    pub sandbox: Option<String>,
    /// True when the frame's document is given inline in `srcdoc`.
    pub srcdoc: bool,
    pub loc: Loc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InlineSvg {
    /// Text of the SVG's own `<title>`.
    pub title: Option<String>,
    pub aria_label: Option<String>,
    pub role: Option<String>,
    pub width: Option<String>,
    pub height: Option<String>,
    pub loc: Loc,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Media {
    pub images: Vec<Image>,
    pub av: Vec<AvItem>,
    pub frames: Vec<Frame>,
    pub svgs: Vec<InlineSvg>,
}

/// Parse a `srcset` value into its candidates.
pub(crate) fn parse_srcset(value: &str, base: Option<&Url>) -> Vec<SrcsetCandidate> {
    let mut out = Vec::new();
    let mut rest = value;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (mut url, mut tail) = rest.split_at(end);
        let descriptor;
        if url.ends_with(',') {
            // No descriptor: the comma ends the candidate.
            url = url.trim_end_matches(',');
            descriptor = "";
        } else {
            let stop = tail.find(',').unwrap_or(tail.len());
            descriptor = tail[..stop].trim();
            tail = &tail[stop..];
        }
        if !url.is_empty() {
            out.push(SrcsetCandidate {
                url: UrlRef::new(url, base),
                descriptor: descriptor.to_string(),
            });
        }
        rest = tail;
    }
    out
}

fn srcset_of(snapshot: &DomSnapshot, index: u32, base: Option<&Url>) -> Vec<SrcsetCandidate> {
    snapshot
        .attr(index, "srcset")
        .map(|v| parse_srcset(v, base))
        .unwrap_or_default()
}

fn sources_of(snapshot: &DomSnapshot, parent: u32, base: Option<&Url>) -> Vec<MediaSource> {
    element_children(snapshot, parent)
        .into_iter()
        .filter(|c| is_tag(snapshot, *c, "source"))
        .map(|c| MediaSource {
            src: UrlRef::from_attr(snapshot, c, "src", base),
            srcset: srcset_of(snapshot, c, base),
            mime: attr_text(snapshot, c, "type"),
            media: attr_text(snapshot, c, "media"),
        })
        .collect()
}

pub fn extract_media(snapshot: &DomSnapshot) -> Media {
    let base = document_base(snapshot);
    let base = base.as_ref();
    let mut out = Media::default();
    for index in 0..snapshot.len() as u32 {
        let Some(tag) = any_tag(snapshot, index) else {
            continue;
        };
        let in_html = snapshot.node(index).is_some_and(|n| n.ns.is_none());
        match tag {
            "img" if in_html => {
                let alt_raw = snapshot.attr(index, "alt");
                let alt_state = match alt_raw {
                    None => AltState::Missing,
                    Some(a) if a.trim().is_empty() => AltState::Empty,
                    Some(_) => AltState::Present,
                };
                let picture = snapshot
                    .node(index)
                    .and_then(|n| n.parent)
                    .filter(|p| is_tag(snapshot, *p, "picture"));
                let caption = ancestor(snapshot, index, &["figure"]).and_then(|figure| {
                    element_children(snapshot, figure)
                        .into_iter()
                        .find(|c| is_tag(snapshot, *c, "figcaption"))
                        .map(|c| inline_text(snapshot, c))
                        .filter(|t| !t.is_empty())
                });
                out.images.push(Image {
                    src: UrlRef::from_attr(snapshot, index, "src", base),
                    srcset: srcset_of(snapshot, index, base),
                    sources: picture
                        .map(|p| sources_of(snapshot, p, base))
                        .unwrap_or_default(),
                    lazy_src: ["data-src", "data-lazy-src", "data-original"]
                        .iter()
                        .find_map(|a| UrlRef::from_attr(snapshot, index, a, base)),
                    alt: attr_text(snapshot, index, "alt"),
                    alt_state,
                    title: attr_text(snapshot, index, "title"),
                    width: attr_u32(snapshot, index, "width"),
                    height: attr_u32(snapshot, index, "height"),
                    loading: attr_text(snapshot, index, "loading"),
                    caption,
                    in_link: ancestor(snapshot, index, &["a"]).is_some(),
                    loc: loc(snapshot, index),
                });
            }
            "video" | "audio" if in_html => {
                let tracks = element_children(snapshot, index)
                    .into_iter()
                    .filter(|c| is_tag(snapshot, *c, "track"))
                    .map(|c| Track {
                        kind: attr_text(snapshot, c, "kind"),
                        srclang: attr_text(snapshot, c, "srclang"),
                        label: attr_text(snapshot, c, "label"),
                        src: UrlRef::from_attr(snapshot, c, "src", base),
                    })
                    .collect();
                out.av.push(AvItem {
                    kind: if tag == "video" {
                        AvKind::Video
                    } else {
                        AvKind::Audio
                    },
                    src: UrlRef::from_attr(snapshot, index, "src", base),
                    sources: sources_of(snapshot, index, base),
                    tracks,
                    poster: UrlRef::from_attr(snapshot, index, "poster", base),
                    controls: has_attr(snapshot, index, "controls"),
                    autoplay: has_attr(snapshot, index, "autoplay"),
                    muted: has_attr(snapshot, index, "muted"),
                    loc: loc(snapshot, index),
                });
            }
            "iframe" | "embed" | "object" if in_html => {
                let (kind, src_attr) = match tag {
                    "iframe" => (FrameKind::Iframe, "src"),
                    "embed" => (FrameKind::Embed, "src"),
                    _ => (FrameKind::Object, "data"),
                };
                out.frames.push(Frame {
                    kind,
                    src: UrlRef::from_attr(snapshot, index, src_attr, base),
                    title: attr_text(snapshot, index, "title"),
                    mime: attr_text(snapshot, index, "type"),
                    sandbox: snapshot
                        .attr(index, "sandbox")
                        .map(|s| s.trim().to_string()),
                    srcdoc: has_attr(snapshot, index, "srcdoc"),
                    loc: loc(snapshot, index),
                });
            }
            "svg" => {
                // Only the outermost SVG of a drawing.
                let nested = {
                    let mut current = snapshot.node(index).and_then(|n| n.parent);
                    let mut found = false;
                    while let Some(i) = current {
                        if any_tag(snapshot, i) == Some("svg") {
                            found = true;
                            break;
                        }
                        current = snapshot.node(i).and_then(|n| n.parent);
                    }
                    found
                };
                if nested {
                    continue;
                }
                let title = element_children(snapshot, index)
                    .into_iter()
                    .find(|c| any_tag(snapshot, *c) == Some("title"))
                    .map(|c| crate::text::one_line(&snapshot.text_content(c)))
                    .filter(|t| !t.is_empty());
                out.svgs.push(InlineSvg {
                    title,
                    aria_label: attr_text(snapshot, index, "aria-label"),
                    role: attr_text(snapshot, index, "role"),
                    width: attr_text(snapshot, index, "width"),
                    height: attr_text(snapshot, index, "height"),
                    loc: loc(snapshot, index),
                });
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::parse_srcset;

    fn pairs(value: &str) -> Vec<(String, String)> {
        parse_srcset(value, None)
            .into_iter()
            .map(|c| (c.url.raw, c.descriptor))
            .collect()
    }

    #[test]
    fn srcset_candidates() {
        assert_eq!(
            pairs("a.png 1x, b.png 2x"),
            [("a.png".into(), "1x".into()), ("b.png".into(), "2x".into())]
        );
        assert_eq!(
            pairs("a.png, b.png 640w"),
            [
                ("a.png".into(), String::new()),
                ("b.png".into(), "640w".into())
            ]
        );
        // A comma inside a URL does not split it.
        assert_eq!(
            pairs("img/a,b.png 1x"),
            [("img/a,b.png".into(), "1x".into())]
        );
        assert!(pairs("  ,, ").is_empty());
    }
}
