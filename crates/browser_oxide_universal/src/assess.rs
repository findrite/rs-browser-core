//! Decide from a statically read page whether a heavier backend is needed.
//!
//! The decision is made from what the markup shows, with every reason
//! listed, so it can be inspected and tuned. It is a heuristic: it can be
//! wrong in both directions, and the caller can always name a level.

use browser_oxide_extract::visible_text;
use browser_oxide_snapshot::{DomSnapshot, NodeKind};
use serde::Serialize;

use crate::tier::Level;

/// Element ids that single-page applications mount into.
const APP_ROOT_IDS: &[&str] = &[
    "root",
    "app",
    "__next",
    "__nuxt",
    "__layout",
    "app-root",
    "svelte",
    "main-app",
    "react-root",
    "gatsby-focus-wrapper",
    "q-app",
];
/// Below this much visible text a page with scripts is suspected of being
/// rendered by them.
const LITTLE_TEXT_CHARS: usize = 200;
/// Total weight at which scripts are judged necessary.
const THRESHOLD: f32 = 0.5;

/// One observation behind an assessment.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Signal {
    pub code: &'static str,
    pub detail: String,
    pub weight: f32,
}

/// What a page seems to need.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Assessment {
    /// The cheapest level expected to read the page fully.
    pub recommended: Level,
    pub needs_scripts: bool,
    /// The content seems to be pictures or a canvas rather than text.
    pub needs_vision: bool,
    /// Sum of the script signals' weights, capped at 1.
    pub script_score: f32,
    pub signals: Vec<Signal>,
    pub visible_text_chars: usize,
    pub scripts: usize,
    pub external_scripts: usize,
    pub images: usize,
    pub canvases: usize,
}

fn is_javascript(kind: Option<&str>) -> bool {
    match kind.map(|k| k.trim().to_ascii_lowercase()) {
        None => true,
        Some(k) => {
            k.is_empty()
                || k == "module"
                || k == "text/javascript"
                || k == "application/javascript"
                || k == "text/ecmascript"
                || k == "application/ecmascript"
        }
    }
}

/// True for a `<script>` element that holds or loads JavaScript.
pub(crate) fn is_script(snapshot: &DomSnapshot, index: u32) -> bool {
    snapshot.node(index).is_some_and(|n| {
        n.kind == NodeKind::Element && n.ns.is_none() && n.tag.as_deref() == Some("script")
    }) && is_javascript(snapshot.attr(index, "type"))
}

/// Assess a snapshot read without running scripts.
pub fn assess(snapshot: &DomSnapshot) -> Assessment {
    let text_chars = visible_text(snapshot, DomSnapshot::ROOT)
        .chars()
        .filter(|c| !c.is_whitespace())
        .count();
    let mut scripts = 0;
    let mut external_scripts = 0;
    let mut images = 0;
    let mut canvases = 0;
    let mut signals = Vec::new();
    let mut empty_root: Option<String> = None;
    let mut noscript_notice = false;
    let mut framework: Option<&'static str> = None;

    for (i, node) in snapshot.nodes.iter().enumerate() {
        if node.kind != NodeKind::Element {
            continue;
        }
        let index = i as u32;
        match node.tag.as_deref() {
            Some("script") if is_script(snapshot, index) => {
                scripts += 1;
                if snapshot
                    .attr(index, "src")
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    external_scripts += 1;
                }
            }
            Some("img") => images += 1,
            Some("canvas") => canvases += 1,
            Some("noscript") => {
                let text = snapshot.text_content(index).to_ascii_lowercase();
                if text.contains("javascript") || text.contains("enable js") {
                    noscript_notice = true;
                }
            }
            _ => {}
        }
        if empty_root.is_none() {
            if let Some(id) = snapshot.attr(index, "id") {
                if APP_ROOT_IDS.contains(&id)
                    && snapshot.text_content(index).trim().is_empty()
                    && node.tag.as_deref() != Some("script")
                {
                    empty_root = Some(id.to_string());
                }
            }
        }
        if framework.is_none() {
            for (attr, name) in [
                ("ng-app", "AngularJS"),
                ("ng-version", "Angular"),
                ("data-reactroot", "React"),
                ("data-server-rendered", "Vue"),
                ("data-sveltekit-preload-data", "SvelteKit"),
            ] {
                if snapshot.attr(index, attr).is_some() {
                    framework = Some(name);
                }
            }
        }
    }

    if scripts > 0 {
        if let Some(id) = empty_root {
            signals.push(Signal {
                code: "empty_app_root",
                detail: format!("the element with id \"{id}\" is empty and the page has scripts"),
                weight: 0.5,
            });
        }
        if text_chars < LITTLE_TEXT_CHARS {
            signals.push(Signal {
                code: "little_text",
                detail: format!("{text_chars} characters of visible text with {scripts} script(s)"),
                weight: 0.3,
            });
        }
        if noscript_notice {
            signals.push(Signal {
                code: "noscript_notice",
                detail: "a noscript element asks for JavaScript".into(),
                weight: 0.3,
            });
        }
        if external_scripts >= 5 && text_chars < 1000 {
            signals.push(Signal {
                code: "script_heavy",
                detail: format!("{external_scripts} external scripts and little text"),
                weight: 0.2,
            });
        }
        if let Some(name) = framework {
            signals.push(Signal {
                code: "framework_marker",
                detail: format!("markup carries a {name} marker"),
                weight: 0.1,
            });
        }
    }
    let script_score: f32 = signals.iter().map(|s| s.weight).sum::<f32>().min(1.0);
    let needs_scripts = script_score >= THRESHOLD;

    let needs_vision = !needs_scripts && text_chars < LITTLE_TEXT_CHARS && (canvases + images) > 0;
    if needs_vision {
        signals.push(Signal {
            code: "pictures_without_text",
            detail: format!(
                "{text_chars} characters of visible text, {images} image(s), {canvases} canvas(es)"
            ),
            weight: 0.0,
        });
    }

    Assessment {
        recommended: if needs_scripts {
            Level::Engine
        } else if needs_vision {
            Level::Vision
        } else {
            Level::Static
        },
        needs_scripts,
        needs_vision,
        script_score,
        signals,
        visible_text_chars: text_chars,
        scripts,
        external_scripts,
        images,
        canvases,
    }
}

#[cfg(test)]
mod tests {
    use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

    use super::*;

    fn run(html: &str) -> Assessment {
        assess(&snapshot_from_html(html, None, &SnapshotOptions::default()))
    }

    fn codes(a: &Assessment) -> Vec<&'static str> {
        a.signals.iter().map(|s| s.code).collect()
    }

    #[test]
    fn a_written_page_stays_static() {
        let body = "Plain words in a sentence. ".repeat(20);
        let a = run(&format!(
            "<main><h1>T</h1><p>{body}</p><script>track()</script></main>"
        ));
        assert_eq!(a.recommended, Level::Static);
        assert!(!a.needs_scripts);
        assert!(a.signals.is_empty());
        assert_eq!(a.scripts, 1);
    }

    #[test]
    fn an_empty_app_shell_needs_scripts() {
        let a = run(
            "<body><div id=root></div><noscript>You need to enable JavaScript.</noscript>\
             <script src=/app.js></script></body>",
        );
        assert_eq!(a.recommended, Level::Engine);
        assert!(a.needs_scripts);
        assert_eq!(
            codes(&a),
            ["empty_app_root", "little_text", "noscript_notice"]
        );
        assert_eq!(a.external_scripts, 1);
        assert!(a.script_score <= 1.0);
    }

    #[test]
    fn no_scripts_means_no_script_signals() {
        let a = run("<div id=app></div><noscript>enable javascript</noscript>");
        assert!(!a.needs_scripts);
        assert_eq!(a.recommended, Level::Static);
    }

    #[test]
    fn data_blocks_are_not_scripts() {
        let a = run(
            "<script type='application/ld+json'>{}</script><script type=importmap>{}</script>\
             <script type='text/template'><p>x</p></script><script type=module>1</script>",
        );
        assert_eq!(a.scripts, 1);
    }

    #[test]
    fn a_scanned_page_points_at_vision() {
        let a = run("<body><img src=page1.png><img src=page2.png></body>");
        assert!(a.needs_vision);
        assert_eq!(a.recommended, Level::Vision);
        assert_eq!(codes(&a), ["pictures_without_text"]);
    }

    #[test]
    fn a_server_rendered_app_with_text_stays_static() {
        let body = "Rendered on the server. ".repeat(30);
        let a = run(&format!(
            "<div id=__next data-reactroot><p>{body}</p></div><script src=a.js></script>"
        ));
        assert!(!a.needs_scripts);
        assert_eq!(codes(&a), ["framework_marker"]);
    }
}
