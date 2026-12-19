//! End-to-end checks of the extractors on parsed HTML.

use browser_oxide_extract::*;
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};

fn snap(html: &str) -> DomSnapshot {
    snapshot_from_html(
        html,
        Some("https://example.org/news/story.html"),
        &SnapshotOptions::default(),
    )
}

fn snap_no_url(html: &str) -> DomSnapshot {
    snapshot_from_html(html, None, &SnapshotOptions::default())
}

fn body(snapshot: &DomSnapshot) -> u32 {
    snapshot.query_first("body").unwrap().unwrap()
}

const PAGE: &str = r##"<!DOCTYPE html>
<html lang="en-GB" dir="ltr">
<head>
<meta charset="utf-8">
<title>  River levels
   rise </title>
<meta name="Description" content="Levels rose overnight.">
<meta name="keywords" content="river, flood , ,weather">
<meta name="author" content="A. Writer">
<meta property="og:title" content="River levels rise">
<meta property="og:image" content="/img/river.jpg">
<meta name="twitter:card" content="summary">
<meta property="article:published_time" content="2026-03-01T08:00:00Z">
<meta name="robots" content="index,follow">
<link rel="canonical" href="/news/story">
<link rel="alternate" type="application/rss+xml" title="News" href="/feed.xml">
<link rel="alternate" hreflang="fr" href="https://example.org/fr/story">
<link rel="icon" sizes="32x32" href="/favicon.png">
<script type="application/ld+json">{"@context":"https://schema.org","@type":"NewsArticle","headline":"River levels rise"}</script>
<script type="application/ld+json">{"@graph":[{"@type":"Person"},{"@type":["Organization","Corporation"]}]}</script>
<script type="application/ld+json">{ not json }</script>
<style>p { color: red }</style>
</head>
<body>
<header><nav><ul><li><a href="/">Home</a></li><li><a href="/news">News</a></li><li><a href="/sport">Sport and more sport links here</a></li></ul></nav></header>
<main>
<h1>River levels <em>rise</em></h1>
<p>The river rose by two metres overnight after heavy rain across the region.</p>
<h3>What happens next</h3>
<p>Officials said the level<br>would fall by Friday. <a href="https://other.example/report.pdf" rel="noopener NoFollow">Read the report</a>.</p>
<figure><img src="img/river.jpg" srcset="img/river.jpg 1x, img/river@2x.jpg 2x" alt="The river at dawn" width="640" height="480"><figcaption>The river on Tuesday</figcaption></figure>
<p hidden>Not shown.</p>
<p style="display : none">Also not shown.</p>
<pre>  line one
    line two</pre>
</main>
<aside><p>Advertisement text that is long enough to count as a block of prose.</p></aside>
<footer><a href="mailto:desk@example.org">Contact</a> <a href="#top">Top</a> <a href="javascript:void(0)">Menu</a> <a href="tel:+441234">Call</a> <a href="/img"><img src="/logo.png" alt="Logo"></a> <a href="ftp://files.example/x">Files</a></footer>
<script>document.write("never run")</script>
</body></html>"##;

#[test]
fn metadata_is_read_from_the_head() {
    let m = extract_metadata(&snap(PAGE));
    assert_eq!(m.title.as_deref(), Some("River levels rise"));
    assert_eq!(m.lang.as_deref(), Some("en-GB"));
    assert_eq!(m.dir.as_deref(), Some("ltr"));
    assert_eq!(m.charset.as_deref(), Some("utf-8"));
    assert_eq!(m.description.as_deref(), Some("Levels rose overnight."));
    assert_eq!(m.keywords, ["river", "flood", "weather"]);
    assert_eq!(m.author.as_deref(), Some("A. Writer"));
    assert_eq!(m.published.as_deref(), Some("2026-03-01T08:00:00Z"));
    assert_eq!(m.robots.as_deref(), Some("index,follow"));
    assert_eq!(
        m.canonical.unwrap().resolved.as_deref(),
        Some("https://example.org/news/story")
    );
    assert_eq!(m.open_graph.len(), 2);
    assert_eq!(m.open_graph[1].value, "/img/river.jpg");
    assert_eq!(m.twitter.len(), 1);
    assert_eq!(m.feeds.len(), 1);
    assert_eq!(
        m.feeds[0].href.resolved.as_deref(),
        Some("https://example.org/feed.xml")
    );
    assert_eq!(m.alternates.len(), 1);
    assert_eq!(m.alternates[0].hreflang.as_deref(), Some("fr"));
    assert_eq!(m.icons.len(), 1);
    assert_eq!(m.icons[0].sizes.as_deref(), Some("32x32"));
    assert_eq!(
        m.base_url.as_deref(),
        Some("https://example.org/news/story.html")
    );
}

#[test]
fn base_href_changes_resolution_and_bad_bases_are_ignored() {
    let s = snap(r#"<base href="/docs/"><a href="a.html">a</a>"#);
    assert_eq!(
        extract_links(&s)[0].href.resolved.as_deref(),
        Some("https://example.org/docs/a.html")
    );
    // A javascript: base must not become the base.
    let s = snap(r#"<base href="javascript:alert(1)//"><a href="a.html">a</a>"#);
    // It is ignored, as browsers do, and the document's own address is used.
    let base = document_base(&s).expect("the document address");
    assert_eq!(base.host_str(), Some("example.org"));
    let resolved = extract_links(&s)[0]
        .href
        .resolved
        .clone()
        .unwrap_or_default();
    assert!(resolved.starts_with("https://example.org/") && resolved.ends_with("a.html"));
    assert!(!resolved.contains("alert"));
    // With no document address either, there is no base at all.
    let s = snap_no_url(r#"<base href="javascript:alert(1)//"><a href="a.html">a</a>"#);
    assert_eq!(document_base(&s), None);
    assert_eq!(extract_links(&s)[0].href.resolved, None);
    // Without a document URL an absolute base still works.
    let s = snap_no_url(r#"<base href="https://cdn.example/x/"><a href="a.html">a</a>"#);
    assert_eq!(
        extract_links(&s)[0].href.resolved.as_deref(),
        Some("https://cdn.example/x/a.html")
    );
}

#[test]
fn charset_from_http_equiv_and_title_fallback() {
    let m = extract_metadata(&snap(
        r#"<meta http-equiv="Content-Type" content="text/html; charset=ISO-8859-1"><meta property="og:title" content="Fallback">"#,
    ));
    assert_eq!(m.charset.as_deref(), Some("iso-8859-1"));
    assert_eq!(m.title.as_deref(), Some("Fallback"));
}

#[test]
fn json_ld_blocks_and_types() {
    let blocks = extract_json_ld(&snap(PAGE));
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].types, ["NewsArticle"]);
    assert_eq!(
        blocks[0].value.as_ref().unwrap()["headline"],
        "River levels rise"
    );
    assert_eq!(blocks[1].types, ["Person", "Organization", "Corporation"]);
    assert!(blocks[2].value.is_none());
    assert!(blocks[2].error.is_some());
    assert!(blocks[2].loc.path.ends_with("/script[3]"));
}

#[test]
fn json_ld_size_and_depth_are_bounded() {
    let big = format!(
        r#"<script type="application/ld+json">{{"a":"{}"}}</script>"#,
        "x".repeat(MAX_JSON_LD_BYTES)
    );
    let blocks = extract_json_ld(&snap(&big));
    assert!(blocks[0].value.is_none());
    assert!(blocks[0].error.as_deref().unwrap().contains("larger"));

    let deep = format!(
        r#"<script type="application/ld+json">{}1{}</script>"#,
        "[".repeat(5000),
        "]".repeat(5000)
    );
    let blocks = extract_json_ld(&snap(&deep));
    assert!(
        blocks[0].value.is_none(),
        "deep nesting is refused, not overflowed"
    );
}

#[test]
fn headings_outline_and_level_jumps() {
    let h = extract_headings(&snap(PAGE));
    assert_eq!(h.len(), 2);
    assert_eq!((h[0].level, h[0].text.as_str()), (1, "River levels rise"));
    assert!(!h[0].level_jump);
    assert_eq!(h[1].level, 3);
    assert!(h[1].level_jump, "h1 → h3 skips a level");

    let h = extract_headings(&snap(
        r#"<div role="heading" aria-level="4">A</div><div role="heading">B</div><h2 aria-level="5">C</h2><div hidden><h2>D</h2></div>"#,
    ));
    let got: Vec<(u8, &str, HeadingSource)> = h
        .iter()
        .map(|x| (x.level, x.text.as_str(), x.source))
        .collect();
    assert_eq!(
        got,
        [
            (4, "A", HeadingSource::Aria),
            (2, "B", HeadingSource::Aria),
            (5, "C", HeadingSource::Tag)
        ]
    );
}

#[test]
fn links_are_classified_and_named() {
    let links = extract_links(&snap(PAGE));
    let find = |text: &str| links.iter().find(|l| l.text == text).unwrap();
    assert_eq!(find("Home").kind, LinkKind::Internal);
    assert_eq!(
        find("Home").href.resolved.as_deref(),
        Some("https://example.org/")
    );
    let report = find("Read the report");
    assert_eq!(report.kind, LinkKind::External);
    assert!(report.nofollow);
    assert_eq!(report.rel, ["noopener", "nofollow"]);
    assert_eq!(find("Contact").kind, LinkKind::Mailto);
    assert_eq!(find("Contact").href.resolved, None);
    assert_eq!(find("Top").kind, LinkKind::Fragment);
    let menu = find("Menu");
    assert_eq!(menu.kind, LinkKind::Script);
    assert_eq!(menu.href.resolved, None, "script URLs are never resolved");
    assert_eq!(find("Call").kind, LinkKind::Tel);
    assert_eq!(find("Files").kind, LinkKind::Other);
    let logo = find("Logo");
    assert_eq!(logo.text_source, LinkTextSource::ImageAlt);
    assert!(logo.loc.path.contains("/footer[1]/a[5]"));
}

#[test]
fn links_without_a_document_url() {
    let links = extract_links(&snap_no_url(
        r#"<a href="page.html">rel</a><a href="https://a.example/">abs</a><a href="">self</a><a>no href</a><a href="http://[bad">bad</a>"#,
    ));
    assert_eq!(links.len(), 4, "an <a> without href is not a link");
    assert_eq!(links[0].kind, LinkKind::Relative);
    assert_eq!(links[0].href.resolved, None);
    assert_eq!(links[1].kind, LinkKind::External);
    assert_eq!(links[2].kind, LinkKind::Fragment);
    assert_eq!(links[3].kind, LinkKind::Relative);
}

#[test]
fn long_data_urls_are_cut() {
    let html = format!(r#"<a href="data:text/plain,{}">d</a>"#, "a".repeat(5000));
    let link = &extract_links(&snap(&html))[0];
    assert_eq!(link.kind, LinkKind::Data);
    assert!(link.href.cut);
    assert_eq!(link.href.raw.chars().count(), 2048);
    assert_eq!(link.href.resolved, None);
}

#[test]
fn visible_text_follows_structure() {
    let s = snap(PAGE);
    let main = s.query_first("main").unwrap().unwrap();
    let text = visible_text(&s, main);
    assert_eq!(
        text,
        "River levels rise\n\n\
         The river rose by two metres overnight after heavy rain across the region.\n\n\
         What happens next\n\n\
         Officials said the level\nwould fall by Friday. Read the report.\n\n\
         The river on Tuesday\n\n  line one\n    line two"
    );
    let all = visible_text(&s, body(&s));
    assert!(!all.contains("never run"));
    assert!(!all.contains("Not shown"));
    assert!(!all.contains("Also not shown"));
    assert!(!all.contains("color: red"));
}

#[test]
fn text_edge_cases() {
    let s = snap("<div>a<span> b </span>c</div><div></div><div>  </div><p>d\u{0}\u{7}e</p>x<table><tr><td>1</td><td>2</td></tr><tr><td>3</td><td></td></tr></table>");
    assert_eq!(visible_text(&s, body(&s)), "a b c\n\nde\n\nx\n\n1\t2\n3");
    assert_eq!(inline_text(&s, body(&s)), "a b c de x 1 2 3");
    let s = snap("");
    assert_eq!(visible_text(&s, 0), "");
    let s = snap("<input type=hidden value=tok><dialog>closed</dialog><dialog open>open</dialog>");
    assert_eq!(visible_text(&s, body(&s)), "open");
}

#[test]
fn media_items() {
    let s = snap(
        r#"<picture><source srcset="a.webp 1x, a2.webp 2x" type="image/webp" media="(min-width: 600px)"><img src="a.jpg" alt=""></picture>
        <img src="b.jpg">
        <img src="data:image/gif;base64,R0lGOD" data-src="/real.jpg" alt="Lazy" loading="lazy">
        <video src="v.mp4" poster="p.jpg" controls muted><source src="v.webm" type="video/webm"><track kind="captions" srclang="en" label="English" src="v.vtt"></video>
        <audio autoplay><source src="s.mp3"></audio>
        <iframe src="https://player.example/1" title="Player" sandbox="allow-scripts"></iframe>
        <iframe srcdoc="<p>x</p>"></iframe>
        <object data="doc.pdf" type="application/pdf"></object>
        <svg width="24" height="24" role="img" aria-label="Chart"><title>Sales chart</title><svg><title>inner</title></svg></svg>"#,
    );
    let m = extract_media(&s);
    assert_eq!(m.images.len(), 3);
    assert_eq!(m.images[0].alt_state, AltState::Empty);
    assert_eq!(m.images[0].sources.len(), 1);
    assert_eq!(m.images[0].sources[0].srcset[1].descriptor, "2x");
    assert_eq!(
        m.images[0].sources[0].srcset[1].url.resolved.as_deref(),
        Some("https://example.org/news/a2.webp")
    );
    assert_eq!(m.images[1].alt_state, AltState::Missing);
    assert_eq!(m.images[1].alt, None);
    assert_eq!(m.images[2].alt_state, AltState::Present);
    assert_eq!(
        m.images[2].src.as_ref().unwrap().resolved,
        None,
        "data: is not resolved"
    );
    assert_eq!(
        m.images[2].lazy_src.as_ref().unwrap().resolved.as_deref(),
        Some("https://example.org/real.jpg")
    );
    assert_eq!(m.av.len(), 2);
    assert_eq!(m.av[0].kind, AvKind::Video);
    assert!(m.av[0].controls && m.av[0].muted && !m.av[0].autoplay);
    assert_eq!(m.av[0].tracks[0].srclang.as_deref(), Some("en"));
    assert_eq!(m.av[0].sources[0].mime.as_deref(), Some("video/webm"));
    assert_eq!(m.av[1].kind, AvKind::Audio);
    assert!(m.av[1].autoplay);
    assert_eq!(m.frames.len(), 3);
    assert_eq!(m.frames[0].sandbox.as_deref(), Some("allow-scripts"));
    assert!(m.frames[1].srcdoc);
    assert_eq!(m.frames[1].sandbox, None);
    assert_eq!(m.frames[2].kind, FrameKind::Object);
    assert_eq!(m.svgs.len(), 1, "a nested svg is part of the outer drawing");
    assert_eq!(m.svgs[0].title.as_deref(), Some("Sales chart"));

    let page = extract_media(&snap(PAGE));
    assert_eq!(
        page.images[0].caption.as_deref(),
        Some("The river on Tuesday")
    );
    assert_eq!(
        (page.images[0].width, page.images[0].height),
        (Some(640), Some(480))
    );
    assert!(page.images[1].in_link);
}

#[test]
fn table_spans_fill_the_grid() {
    let s = snap(
        r#"<table><caption>Sales</caption>
        <thead><tr><th rowspan="2" scope="col">Region</th><th colspan="2">Half</th></tr>
               <tr><th>H1</th><th>H2</th></tr></thead>
        <tfoot><tr><td>Total</td><td colspan="2">30</td></tr></tfoot>
        <tbody><tr><td>North</td><td>10</td><td>5</td></tr>
               <tr><td>South</td><td>15</td></tr></tbody></table>"#,
    );
    let t = &extract_tables(&s)[0];
    assert_eq!(t.caption.as_deref(), Some("Sales"));
    assert_eq!(t.purpose, TablePurpose::Data);
    assert_eq!((t.rows, t.cols, t.head_rows), (5, 3, 2));
    assert_eq!(
        t.matrix(),
        [
            ["Region", "Half", "Half"],
            ["Region", "H1", "H2"],
            ["North", "10", "5"],
            ["South", "15", ""],
            ["Total", "30", "30"],
        ]
    );
    assert_eq!(t.cells[0].scope.as_deref(), Some("col"));
    assert_eq!((t.cells[0].rowspan, t.cells[0].colspan), (2, 1));
    assert!(t.cells[0].header);
    assert_eq!(t.grid[3][2], None, "a short row leaves a gap");
    assert!(!t.truncated);
}

#[test]
fn table_purpose_nesting_and_hostile_spans() {
    let s = snap(
        r#"<table role="presentation"><tr><td>a<table><tr><td>inner</td></tr></table></td><td>b</td></tr></table>
           <table><tr><td rowspan="0">x</td><td>1</td></tr><tr><td>2</td></tr><tr><td>3</td></tr></table>
           <table><tr><td colspan="999999" rowspan="999999">big</td></tr><tr><td>next</td></tr></table>
           <table></table>"#,
    );
    let t = extract_tables(&s);
    assert_eq!(t.len(), 5);
    assert_eq!(t[0].purpose, TablePurpose::Layout);
    assert_eq!(
        t[0].cells[0].text, "a",
        "nested table text stays in the nested table"
    );
    assert!(t[1].nested);
    assert_eq!(t[1].purpose, TablePurpose::Unknown);
    assert_eq!(t[2].matrix(), [["x", "1"], ["x", "2"], ["x", "3"]]);
    // Spans are capped by the standard's limits and by the table's own rows.
    assert_eq!((t[3].cells[0].colspan, t[3].cells[0].rowspan), (1000, 2));
    assert_eq!((t[3].rows, t[3].cols), (2, 1001));
    assert_eq!(t[3].cells[1].col, 1000);
    assert_eq!((t[4].rows, t[4].cols), (0, 0));
}

#[test]
fn huge_tables_are_cut_not_built() {
    let row = format!("<tr>{}</tr>", r#"<td colspan="1000">x</td>"#.repeat(20));
    let html = format!("<table>{}</table>", row.repeat(60));
    let t = &extract_tables(&snap(&html))[0];
    assert!(t.truncated);
    assert!(t.cells.iter().map(|c| c.rowspan * c.colspan).sum::<usize>() <= MAX_GRID_CELLS);
}

#[test]
fn lists_nest_and_number() {
    let s = snap(
        r#"<ol start="5"><li>five</li><li value="9">nine<ul><li>inner <b>bold</b></li></ul> tail</li><li>ten</li></ol>
           <ol reversed><li>a</li><li>b</li><li>c</li></ol>
           <dl><div><dt>Term</dt><dd>Meaning</dd></div><dt>Other</dt><dd>Second</dd></dl>
           <menu><li>cut</li></menu>"#,
    );
    let lists = extract_lists(&s);
    assert_eq!(
        lists.len(),
        4,
        "the nested list is under its item, not at top level"
    );
    let first = &lists[0];
    assert_eq!(first.kind, ListKind::Ordered);
    let numbers: Vec<_> = first.items.iter().map(|i| i.number.unwrap()).collect();
    assert_eq!(numbers, [5, 9, 10]);
    assert_eq!(first.items[1].text, "nine tail");
    assert_eq!(first.items[1].lists[0].items[0].text, "inner bold");
    assert_eq!(first.items[1].lists[0].kind, ListKind::Unordered);
    let reversed: Vec<_> = lists[1].items.iter().map(|i| i.number.unwrap()).collect();
    assert_eq!(reversed, [3, 2, 1]);
    let roles: Vec<_> = lists[2].items.iter().map(|i| i.role).collect();
    assert_eq!(
        roles,
        [
            ItemRole::Term,
            ItemRole::Description,
            ItemRole::Term,
            ItemRole::Description
        ]
    );
    assert_eq!(lists[2].items[0].number, None);
    assert_eq!(lists[3].kind, ListKind::Unordered);
}

#[test]
fn deeply_nested_lists_stop_at_the_limit() {
    let depth = 200;
    let html = format!(
        "{}x{}",
        "<ul><li>".repeat(depth),
        "</li></ul>".repeat(depth)
    );
    let lists = extract_lists(&snap(&html));
    assert_eq!(lists.len(), 1);
    let mut levels = 1;
    let mut item = &lists[0].items[0];
    while let Some(next) = item.lists.first() {
        levels += 1;
        item = &next.items[0];
    }
    assert_eq!(levels, MAX_LIST_DEPTH);
    assert!(item.truncated);
}

#[test]
fn forms_controls_and_labels() {
    let s = snap(
        r#"<form id="login" action="/session" method="POST" novalidate>
             <label for="u">User <b>name</b></label><input id="u" name="user" required autocomplete="username" value="sam" maxlength="40">
             <label>Password <input type="PASSWORD" name="pw" value="hunter2"></label>
             <input type="hidden" name="csrf" value="tok-123">
             <fieldset><legend>Plan</legend>
               <label><input type="radio" name="plan" value="a" checked> Basic</label>
               <label><input type="radio" name="plan" value="b"> Pro</label>
             </fieldset>
             <span id="l1">Country</span><span id="l2">of residence</span>
             <select name="c" aria-labelledby="l1 l2"><option value="">Choose</option><optgroup label="Europe" disabled><option value="fr" selected>France</option></optgroup><option>Peru</option></select>
             <textarea name="note" aria-label="Note" placeholder="Anything else"> keep
 this </textarea>
             <input type="search" name="q" placeholder="Search">
             <input name="bare">
             <input type="image" alt="Go" src="go.png">
             <button>Sign <i>in</i></button>
             <input type="submit">
           </form>
           <input name="outside" form="login" title="Outside">
           <input name="orphan">
           <form><input type="checkbox" name="agree"></form>"#,
    );
    let forms = extract_forms(&s);
    assert_eq!(forms.len(), 3);
    let f = &forms[0];
    assert_eq!(f.method, "post");
    assert_eq!(
        f.action.as_ref().unwrap().resolved.as_deref(),
        Some("https://example.org/session")
    );
    assert!(f.novalidate && f.has_password && !f.insecure_password_submit);
    let by_name = |n: &str| {
        f.controls
            .iter()
            .find(|c| c.name.as_deref() == Some(n))
            .unwrap()
    };

    let user = by_name("user");
    assert_eq!(user.label.as_deref(), Some("User name"));
    assert_eq!(user.label_source, Some(LabelSource::LabelFor));
    assert_eq!(user.value.as_deref(), Some("sam"));
    assert!(user.required);
    assert_eq!(user.constraints[0].name, "maxlength");

    let pw = by_name("pw");
    assert_eq!(pw.kind, "password");
    assert_eq!(pw.label.as_deref(), Some("Password"));
    assert_eq!(pw.label_source, Some(LabelSource::LabelWrap));
    assert_eq!(pw.value, None);
    assert!(pw.value_redacted);

    let csrf = by_name("csrf");
    assert_eq!(csrf.value, None);
    assert!(!csrf.needs_label() && pw.needs_label());
    assert!(csrf.value_redacted);

    let plan = by_name("plan");
    assert_eq!(plan.group.as_deref(), Some("Plan"));
    assert_eq!(plan.checked, Some(true));
    assert_eq!(plan.label.as_deref(), Some("Basic"));

    let country = by_name("c");
    assert_eq!(country.kind, "select-one");
    assert_eq!(country.label.as_deref(), Some("Country of residence"));
    assert_eq!(country.label_source, Some(LabelSource::AriaLabelledby));
    assert_eq!(country.options.len(), 3);
    assert_eq!(country.options[1].group.as_deref(), Some("Europe"));
    assert!(country.options[1].selected && country.options[1].disabled);
    assert_eq!(
        country.options[2].value, "Peru",
        "value defaults to the text"
    );

    let note = by_name("note");
    assert_eq!(note.label_source, Some(LabelSource::AriaLabel));
    assert_eq!(note.value.as_deref(), Some(" keep\n this "));

    assert_eq!(by_name("q").label_source, Some(LabelSource::Placeholder));
    assert_eq!(by_name("bare").label, None);
    assert_eq!(by_name("bare").label_source, None);
    assert_eq!(by_name("outside").label_source, Some(LabelSource::Title));

    let kinds: Vec<&str> = f.controls.iter().map(|c| c.kind.as_str()).collect();
    assert!(kinds.contains(&"image") && kinds.contains(&"submit"));
    let image = f.controls.iter().find(|c| c.kind == "image").unwrap();
    assert_eq!(image.label_source, Some(LabelSource::Alt));
    let button = f.controls.iter().find(|c| c.tag == "button").unwrap();
    assert_eq!(button.label.as_deref(), Some("Sign in"));
    assert_eq!(button.kind, "submit");
    let submit = f
        .controls
        .iter()
        .rfind(|c| c.kind == "submit" && c.tag == "input")
        .unwrap();
    assert_eq!(submit.label.as_deref(), Some("Submit"));

    assert_eq!(forms[1].method, "get");
    assert_eq!(forms[1].controls[0].checked, Some(false));
    assert!(forms[2].loc.is_none());
    assert_eq!(forms[2].controls[0].name.as_deref(), Some("orphan"));
}

#[test]
fn password_over_plain_http_is_flagged() {
    let html = r#"<form action="http://example.org/login"><input type="password" name="p"></form>
                  <form action="https://example.org/login"><input type="password" name="p"></form>
                  <form action="http://example.org/search"><input name="q"></form>"#;
    let forms = extract_forms(&snap(html));
    assert!(forms[0].insecure_password_submit);
    assert!(!forms[1].insecure_password_submit);
    assert!(!forms[2].insecure_password_submit);
    // No action: the form posts to the document's own URL.
    let plain = snapshot_from_html(
        r#"<form><input type="password"></form>"#,
        Some("http://example.org/"),
        &SnapshotOptions::default(),
    );
    assert!(extract_forms(&plain)[0].insecure_password_submit);
}

#[test]
fn main_content_by_landmark_article_density_and_body() {
    let m = extract_main_content(&snap(PAGE));
    assert_eq!(m.method, MainMethod::Landmark);
    assert!(m.text.starts_with("River levels rise"));
    assert!(!m.text.contains("Advertisement"));
    assert!(!m.text.contains("Home"));
    assert!(m.confidence > 0.8);
    assert!(m.share_of_document > 0.5 && m.share_of_document < 1.0);
    assert!(m.link_density > 0.0 && m.link_density < 0.2);
    assert!(m.loc.unwrap().path.ends_with("/main[1]"));

    let m = extract_main_content(&snap(
        "<nav><a href=/>Home</a></nav><article><p>One story in an article element.</p></article>",
    ));
    assert_eq!(m.method, MainMethod::Article);

    let para = "This paragraph is long enough to count as real prose in the page. ";
    let html = format!(
        r#"<div id="menu"><ul>{}</ul></div>
           <div id="wrap"><div id="story"><p>{para}</p><p>{para}</p><p>{para}</p></div>
           <div id="side"><p>{para}</p></div></div>
           <footer><p>{para}{para}{para}{para}{para}</p></footer>"#,
        r#"<li><a href="/x">A navigation link that is fairly long</a></li>"#.repeat(12)
    );
    let s = snap(&html);
    let m = extract_main_content(&s);
    assert_eq!(m.method, MainMethod::Density);
    assert_eq!(s.attr(m.loc.as_ref().unwrap().index, "id"), Some("story"));
    assert!(m.confidence >= 0.3 && m.confidence <= 0.65);

    let m = extract_main_content(&snap("just a few words"));
    assert_eq!(m.method, MainMethod::Body);
    assert_eq!(m.text, "just a few words");
    assert!(m.confidence < 0.3);

    // Two <main> elements: neither is trusted as the landmark.
    let m = extract_main_content(&snap("<main>a</main><main>b</main>"));
    assert_ne!(m.method, MainMethod::Landmark);
}

#[test]
fn everything_serialises_and_survives_odd_input() {
    for html in [
        "",
        "<",
        "<table><tr><td><table><tr><td><ul><li><form><select><option>",
        "<a href='\u{0}\u{1}javascript:alert(1)'>x</a><img srcset=',,, ,'>",
        "<svg><a href='x'><title>t</title></a></svg><math><mi>x</mi></math>",
    ] {
        let all = extract_all(&snap(html));
        let json = serde_json::to_string(&all).unwrap();
        assert!(json.starts_with('{'));
    }
}

#[test]
fn large_documents_are_fast() {
    let mut html = String::from("<main>");
    for i in 0..3000 {
        html.push_str(&format!(
            r#"<section><h2>Part {i}</h2><p>Paragraph {i} with <a href="/p/{i}">a link</a> and text.</p><ul><li>one</li><li>two</li></ul><img src="/i/{i}.png" alt="i"></section>"#
        ));
    }
    html.push_str("</main>");
    let s = snap(&html);
    let started = std::time::Instant::now();
    let all = extract_all(&s);
    let elapsed = started.elapsed();
    assert_eq!(all.links.len(), 3000);
    assert_eq!(all.headings.len(), 3000);
    assert_eq!(all.lists.len(), 3000);
    assert_eq!(all.media.images.len(), 3000);
    assert!(elapsed.as_secs() < 10, "took {elapsed:?}");
    eprintln!("extract_all over {} nodes: {elapsed:?}", s.len());
}
