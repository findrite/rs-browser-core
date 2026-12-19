use browser_oxide_snapshot::{
    snapshot_from_html, Backend, DomSnapshot, NodeKind, QueryError, SnapshotOptions,
};

const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head><title>Sample &amp; test</title><meta charset="utf-8"></head>
<body>
  <!-- a comment -->
  <header><nav><a href="/a">A</a> <a href="/b" class="x y">B</a></nav></header>
  <main id="content">
    <h1>Heading</h1>
    <p class="lead">First <b>bold</b> paragraph.</p>
    <p>Second paragraph.</p>
    <ul><li>one</li><li>two</li><li class="last">three</li></ul>
    <table><tr><th>K</th><th>V</th></tr><tr><td>a</td><td>1</td></tr></table>
    <img src="x.png" alt="pic"><br>
    <svg width="10" height="10"><circle r="4"></circle></svg>
  </main>
</body>
</html>"#;

fn snap(html: &str) -> DomSnapshot {
    snapshot_from_html(
        html,
        Some("https://example.test/p"),
        &SnapshotOptions::default(),
    )
}

fn tags(s: &DomSnapshot, hits: &[u32]) -> Vec<String> {
    hits.iter()
        .map(|i| s.node(*i).unwrap().tag.clone().unwrap())
        .collect()
}

#[test]
fn document_shape() {
    let s = snap(PAGE);
    assert_eq!(s.version, "0.1");
    assert_eq!(s.source.backend, Backend::Static);
    assert_eq!(s.source.url.as_deref(), Some("https://example.test/p"));
    assert_eq!(s.nodes[0].kind, NodeKind::Document);
    assert!(!s.truncated);
    // Parent links and child lists agree, and children come after parents.
    for (i, node) in s.nodes.iter().enumerate() {
        for c in &node.children {
            assert!(*c as usize > i);
            assert_eq!(s.node(*c).unwrap().parent, Some(i as u32));
        }
    }
}

#[test]
fn paths_and_ids_are_stable_and_unique() {
    let a = snap(PAGE);
    let b = snap(PAGE);
    assert_eq!(a, b, "two runs must give the same snapshot");
    let mut ids: Vec<&str> = a.nodes.iter().map(|n| n.id.as_str()).collect();
    ids.sort_unstable();
    let before = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), before, "ids must be unique");

    let second_p = a.query_all("main > p").unwrap()[1];
    assert_eq!(
        a.node(second_p).unwrap().path,
        "/html[1]/body[1]/main[1]/p[2]"
    );
    assert_eq!(a.index_of(&a.node(second_p).unwrap().id), Some(second_p));
}

#[test]
fn id_survives_a_text_edit_but_fingerprint_changes() {
    let a = snap(PAGE);
    let b = snap(&PAGE.replace("Second paragraph.", "Second paragraph, edited."));
    let pa = a.query_all("main > p").unwrap()[1];
    let pb = b.query_all("main > p").unwrap()[1];
    assert_eq!(a.node(pa).unwrap().id, b.node(pb).unwrap().id);
    assert_ne!(
        a.node(pa).unwrap().fingerprint,
        b.node(pb).unwrap().fingerprint
    );
    // The change reaches the root, and an untouched sibling keeps its print.
    assert_ne!(a.nodes[0].fingerprint, b.nodes[0].fingerprint);
    let ha = a.query_first("h1").unwrap().unwrap();
    let hb = b.query_first("h1").unwrap().unwrap();
    assert_eq!(
        a.node(ha).unwrap().fingerprint,
        b.node(hb).unwrap().fingerprint
    );
}

#[test]
fn fingerprint_ignores_attribute_order() {
    let a = snap(r#"<p id="a" class="b">x</p>"#);
    let b = snap(r#"<p class="b" id="a">x</p>"#);
    assert_eq!(a.nodes[0].fingerprint, b.nodes[0].fingerprint);
}

#[test]
fn selectors() {
    let s = snap(PAGE);
    assert_eq!(s.query_all("a").unwrap().len(), 2);
    assert_eq!(s.query_all("a.x.y").unwrap().len(), 1);
    assert_eq!(s.query_all("#content > p").unwrap().len(), 2);
    assert_eq!(s.query_all("li:nth-child(2)").unwrap().len(), 1);
    assert_eq!(s.query_all("li:last-child.last").unwrap().len(), 1);
    assert_eq!(s.query_all("p:not(.lead)").unwrap().len(), 1);
    assert_eq!(s.query_all("a[href^='/']").unwrap().len(), 2);
    assert_eq!(s.query_all("main:has(table) h1").unwrap().len(), 1);
    assert_eq!(s.query_all("h1 + p").unwrap().len(), 1);
    assert_eq!(s.query_all("h1 ~ p").unwrap().len(), 2);
    assert_eq!(
        tags(&s, &s.query_all("th, td").unwrap()),
        ["th", "th", "td", "td"]
    );
    assert_eq!(s.query_all("html:lang(en) body").unwrap().len(), 1);
    assert!(s.query_all("nothing-here").unwrap().is_empty());
    assert!(matches!(
        s.query_all("p["),
        Err(QueryError::InvalidSelector(_))
    ));
}

#[test]
fn sibling_selectors_on_mixed_children() {
    // Text and comment nodes sit between the elements.
    let s = snap("<div> a <i>1</i> b <!--c--> <b>2</b> <i>3</i> d <b>4</b> </div>");
    let text = |sel: &str| -> Vec<String> {
        s.query_all(sel)
            .unwrap()
            .iter()
            .map(|i| s.text_content(*i))
            .collect()
    };
    assert_eq!(text("div > :nth-child(2)"), ["2"]);
    assert_eq!(text("div > :nth-last-child(1)"), ["4"]);
    assert_eq!(text("i:nth-of-type(2)"), ["3"]);
    assert_eq!(text("b:last-of-type"), ["4"]);
    assert_eq!(text("i + b"), ["2", "4"]);
    assert_eq!(text("b ~ i"), ["3"]);
    assert_eq!(text("div > :first-child"), ["1"]);
    assert_eq!(text("i:only-of-type"), Vec::<String>::new());
    // The public constructor finds the same positions as the walk.
    let third = s.query_all("div > *").unwrap()[2];
    use browser_oxide_snapshot::css_selectors::Element as _;
    assert_eq!(s.element(third).unwrap().sibling_index(), 3);
    assert_eq!(s.element(third).unwrap().sibling_index_from_end(), 2);
}

#[test]
fn wide_documents_are_queried_quickly() {
    let html = format!("<ul>{}</ul>", "<li>x</li>".repeat(20_000));
    let s = snap(&html);
    let started = std::time::Instant::now();
    assert_eq!(s.query_all("li + li").unwrap().len(), 19_999);
    assert_eq!(s.query_all("li:last-child").unwrap().len(), 1);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "sibling steps must not search the sibling list: {:?}",
        started.elapsed()
    );
}

#[test]
fn selector_errors_are_short() {
    let s = snap("<p>x</p>");
    let QueryError::InvalidSelector(message) = s.query_all("p[").unwrap_err();
    assert!(!message.contains("SourceLocation"), "{message}");
    assert!(!message.is_empty());
}

#[test]
fn query_within_is_scoped() {
    let s = snap(PAGE);
    let nav = s.query_first("nav").unwrap().unwrap();
    assert_eq!(s.query_within(nav, "a").unwrap().len(), 2);
    let main = s.query_first("main").unwrap().unwrap();
    assert!(s.query_within(main, "a").unwrap().is_empty());
}

#[test]
fn text_and_attributes() {
    let s = snap(PAGE);
    let lead = s.query_first("p.lead").unwrap().unwrap();
    assert_eq!(s.text_content(lead), "First bold paragraph.");
    let title = s.query_first("title").unwrap().unwrap();
    assert_eq!(s.text_content(title), "Sample & test");
    let img = s.query_first("img").unwrap().unwrap();
    assert_eq!(s.attr(img, "alt"), Some("pic"));
    assert_eq!(s.attr(img, "ALT"), Some("pic"));
    let circle = s.query_first("circle").unwrap().unwrap();
    assert_eq!(s.node(circle).unwrap().ns.as_deref(), Some("svg"));
}

#[test]
fn stats() {
    let s = snap(PAGE);
    let st = s.stats();
    assert_eq!(st.nodes, s.len());
    assert_eq!(st.comments, 1);
    let count = |t: &str| st.tags.iter().find(|(k, _)| k == t).map(|(_, n)| *n);
    assert_eq!(count("p"), Some(2));
    assert_eq!(count("li"), Some(3));
    assert_eq!(count("td"), Some(2));
    // html > body > main > table > tbody > tr > td > text
    assert_eq!(st.max_depth, 8);
    assert_eq!(st.tags[0].1, 3, "most frequent first");
}

#[test]
fn html_round_trip_is_a_fixed_point() {
    let a = snap(PAGE);
    let html = a.outer_html(0);
    let b = snap(&html);
    assert_eq!(a.nodes[0].fingerprint, b.nodes[0].fingerprint);
    assert_eq!(b.outer_html(0), html);
    assert!(html.contains("<title>Sample &amp; test</title>"));
    assert!(html.contains(r#"<img src="x.png" alt="pic"><br>"#));
}

#[test]
fn script_text_is_not_escaped_and_attributes_are() {
    let s = snap(r#"<script>if (a < b && c) {}</script><p title='say "hi" & go'>x</p>"#);
    let html = s.outer_html(0);
    assert!(
        html.contains("<script>if (a < b && c) {}</script>"),
        "{html}"
    );
    assert!(
        html.contains(r#"title="say &quot;hi&quot; &amp; go""#),
        "{html}"
    );
}

#[test]
fn node_limit_truncates() {
    let s = snapshot_from_html(
        PAGE,
        None,
        &SnapshotOptions {
            max_nodes: 10,
            keep_comments: true,
        },
    );
    assert_eq!(s.len(), 10);
    assert!(s.truncated);
    assert!(s.stats().truncated);
}

#[test]
fn comments_can_be_dropped() {
    let s = snapshot_from_html(
        PAGE,
        None,
        &SnapshotOptions {
            keep_comments: false,
            ..Default::default()
        },
    );
    assert_eq!(s.stats().comments, 0);
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    // Deep enough to overflow a recursive walk and to pass the path-length
    // limit. (html5ever itself is quadratic in nesting depth, so much deeper
    // inputs are slow to parse; see the crate README.)
    let depth = 3_000;
    let html = format!("{}x{}", "<div>".repeat(depth), "</div>".repeat(depth));
    let s = snap(&html);
    assert!(s.stats().max_depth > 100);
    assert!(
        s.nodes.iter().all(|n| n.path.len() < 2200),
        "paths stay bounded"
    );
    assert!(s.nodes.last().unwrap().path.starts_with("#n"));
    assert!(s.outer_html(0).len() > depth);
    assert_eq!(s.text_content(0), "x");
}

#[test]
fn json_round_trip() {
    let s = snap(PAGE);
    let json = serde_json::to_string(&s).unwrap();
    let back: DomSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(s, back);
}

#[test]
fn malformed_html_is_repaired_like_a_browser() {
    let s = snap("<p>one<p>two<table><td>cell");
    assert_eq!(s.query_all("p").unwrap().len(), 2);
    assert_eq!(s.query_all("table > tbody > tr > td").unwrap().len(), 1);
}
