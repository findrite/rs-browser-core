//! Tests for the Universal Structure builder.

use std::time::{Duration, Instant};

use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};
use browser_oxide_structure::{
    build_structure, Node, NodeKind, StructureOptions, UniversalDocument, JSON_SCHEMA,
    SCHEMA_VERSION,
};
use serde_json::Value;

fn build(html: &str) -> UniversalDocument {
    build_at(html, Some("https://example.test/a/page.html"))
}

fn build_at(html: &str, url: Option<&str>) -> UniversalDocument {
    let snapshot = snapshot_from_html(html, url, &SnapshotOptions::default());
    let doc = build_structure(&snapshot, &StructureOptions::default());
    assert_eq!(
        doc.check(),
        Vec::<String>::new(),
        "document breaks its own rules"
    );
    doc
}

fn of_kind(doc: &UniversalDocument, kind: NodeKind) -> Vec<&Node> {
    doc.nodes.iter().filter(|n| n.kind == kind).collect()
}

fn texts(doc: &UniversalDocument, kind: NodeKind) -> Vec<&str> {
    of_kind(doc, kind)
        .into_iter()
        .filter_map(|n| n.text.as_deref())
        .collect()
}

#[test]
fn document_header_fields() {
    let doc = build(
        "<!doctype html><html lang=en dir=ltr><head><title>T</title>\
         <meta name=description content=D><meta name=author content=A>\
         <link rel=canonical href='/c'></head><body><p>x</p></body></html>",
    );
    assert_eq!(doc.schema_version, SCHEMA_VERSION);
    assert_eq!(doc.format, "html");
    assert_eq!(doc.source.backend, "static");
    assert_eq!(doc.revision, 0);
    assert_eq!(doc.layout_revision, None);
    assert_eq!(doc.metadata.title.as_deref(), Some("T"));
    assert_eq!(doc.metadata.language.as_deref(), Some("en"));
    assert_eq!(doc.metadata.direction.as_deref(), Some("ltr"));
    assert_eq!(doc.metadata.description.as_deref(), Some("D"));
    assert_eq!(doc.metadata.creator.as_deref(), Some("A"));
    assert_eq!(
        doc.metadata.canonical_url.as_deref(),
        Some("https://example.test/c")
    );
    assert_eq!(doc.roots.len(), 1);
    assert_eq!(doc.nodes[0].kind, NodeKind::Document);
    assert!(doc.document_id.starts_with("web:"));
}

#[test]
fn document_id_is_stable_for_a_url_and_content_based_without_one() {
    let a = build("<p>one</p>");
    let b = build("<p>two</p>");
    assert_eq!(a.document_id, b.document_id);
    assert_ne!(a.content_hash, b.content_hash);
    let c = build_at("<p>one</p>", None);
    let d = build_at("<p>two</p>", None);
    assert_ne!(c.document_id, d.document_id);
    assert!(c.document_id.starts_with("web:content:"));
}

#[test]
fn sections_headings_and_paragraphs() {
    let doc = build(
        "<header>Top</header><nav aria-label=Primary><a href='/x'>X</a></nav>\
         <main><h1>Title</h1><p>Hello <b>bold</b> <a href='y'>link</a> end.</p>\
         <div role=heading aria-level=3>Sub</div><div role=heading>Dflt</div></main>\
         <aside>Side</aside><div role=contentinfo>Foot</div>",
    );
    let roles: Vec<&str> = of_kind(&doc, NodeKind::Section)
        .iter()
        .filter_map(|n| n.semantics.role.as_deref())
        .collect();
    assert_eq!(
        roles,
        [
            "header",
            "navigation",
            "main",
            "complementary",
            "contentinfo"
        ]
    );
    let nav = of_kind(&doc, NodeKind::Section)[1];
    assert_eq!(nav.semantics.name.as_deref(), Some("Primary"));
    assert_eq!(
        of_kind(&doc, NodeKind::Section)[0].text.as_deref(),
        Some("Top")
    );

    let headings = of_kind(&doc, NodeKind::Heading);
    let levels: Vec<(u8, &str)> = headings
        .iter()
        .map(|h| {
            (
                h.semantics.level.unwrap_or(0),
                h.semantics.level_source.as_deref().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(levels, [(1, "tag"), (3, "ariaLevel"), (2, "ariaDefault")]);
    assert_eq!(texts(&doc, NodeKind::Paragraph), ["Hello bold link end."]);

    // The link in the sentence is a child of the paragraph, with its target.
    let links = of_kind(&doc, NodeKind::Link);
    assert_eq!(links.len(), 2);
    let inline = links[1];
    assert_eq!(inline.text.as_deref(), Some("link"));
    assert_eq!(
        inline.semantics.link_target.as_deref(),
        Some("https://example.test/a/y")
    );
    let paragraph = of_kind(&doc, NodeKind::Paragraph)[0];
    assert_eq!(inline.parent.as_deref(), Some(paragraph.id.as_str()));
    // …and is not read twice: only the nav link is in the reading order.
    assert!(!doc.reading_order.contains(&inline.id));
    assert!(doc.reading_order.contains(&links[0].id));
}

#[test]
fn loose_text_in_generic_containers() {
    let doc = build(
        "<div><div class=card><span>Card</span> title</div><div><div>Deep text</div></div>\
         <div><p>para</p></div></div>",
    );
    assert_eq!(texts(&doc, NodeKind::Text), ["Card title", "Deep text"]);
    assert_eq!(texts(&doc, NodeKind::Paragraph), ["para"]);
    // Empty wrappers do not become nodes.
    assert_eq!(doc.nodes.len(), 1 + 3);
}

#[test]
fn lists_nest_and_keep_their_own_text() {
    let doc = build(
        "<ol start=3><li>One<ul><li>Inner</li></ul></li><li value=9>Two</li></ol>\
         <dl><dt>Term</dt><dd>Meaning</dd></dl>",
    );
    let lists = of_kind(&doc, NodeKind::List);
    assert_eq!(lists.len(), 3);
    assert_eq!(lists[0].semantics.ordered, Some(true));
    assert_eq!(
        lists[0].props.get("start").and_then(Value::as_str),
        Some("3")
    );
    assert_eq!(lists[1].semantics.ordered, Some(false));
    assert_eq!(
        texts(&doc, NodeKind::ListItem),
        ["One", "Inner", "Two", "Term", "Meaning"]
    );
    let items = of_kind(&doc, NodeKind::ListItem);
    assert_eq!(items[1].parent.as_deref(), Some(lists[1].id.as_str()));
    assert_eq!(lists[1].parent.as_deref(), Some(items[0].id.as_str()));
    assert_eq!(
        items[2].props.get("value").and_then(Value::as_str),
        Some("9")
    );
    assert_eq!(items[3].semantics.role.as_deref(), Some("term"));
    assert_eq!(items[4].semantics.role.as_deref(), Some("description"));
}

#[test]
fn tables_rows_cells_and_headers() {
    let doc = build(
        "<table><caption>Cap</caption><thead><tr><th>A</th><th>B</th></tr></thead>\
         <tbody><tr><th scope=row>R</th><td colspan=2 rowspan=3>v</td></tr>\
         <tr><td><table><tr><td>in</td></tr></table></td></tr></tbody></table>",
    );
    assert_eq!(of_kind(&doc, NodeKind::Table).len(), 2);
    assert_eq!(texts(&doc, NodeKind::Caption), ["Cap"]);
    let rows = of_kind(&doc, NodeKind::TableRow);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].semantics.header_row, Some(true));
    assert_eq!(rows[1].semantics.header_row, None);
    assert_eq!(rows[3].semantics.header_row, None);
    let cells = of_kind(&doc, NodeKind::TableCell);
    let roles: Vec<&str> = cells
        .iter()
        .filter_map(|c| c.semantics.role.as_deref())
        .collect();
    assert_eq!(
        roles,
        [
            "columnHeader",
            "columnHeader",
            "rowHeader",
            "cell",
            "cell",
            "cell"
        ]
    );
    assert_eq!(
        cells[3].props.get("colspan").and_then(Value::as_str),
        Some("2")
    );
    assert_eq!(
        cells[3].props.get("rowspan").and_then(Value::as_str),
        Some("3")
    );
    // The outer cell does not repeat the text of the table inside it.
    assert_eq!(cells[4].text, None);
    assert_eq!(cells[5].text.as_deref(), Some("in"));
}

#[test]
fn images_figures_media_and_frames() {
    let doc = build(
        "<figure><img src='/i.png' alt='A cat' width=10><figcaption>Fig</figcaption></figure>\
         <img src='d.png' alt=''><img src='data:image/png;base64,AAAA'>\
         <svg aria-label=Logo><title>Mark</title><circle r=1 /></svg>\
         <video src='v.mp4' controls autoplay></video>\
         <iframe src='https://other.test/f' title=Frame></iframe>\
         <object data='javascript:alert(1)'></object>",
    );
    assert_eq!(of_kind(&doc, NodeKind::Figure).len(), 1);
    let images = of_kind(&doc, NodeKind::Image);
    assert_eq!(images.len(), 4);
    assert_eq!(images[0].semantics.alt_text.as_deref(), Some("A cat"));
    assert_eq!(
        images[0].semantics.link_target.as_deref(),
        Some("https://example.test/i.png")
    );
    assert_eq!(images[0].semantics.decorative, None);
    assert_eq!(images[1].semantics.alt_text.as_deref(), Some(""));
    assert_eq!(images[1].semantics.decorative, Some(true));
    assert_eq!(images[2].semantics.alt_text, None);
    assert_eq!(images[2].semantics.link_target, None);
    assert_eq!(
        images[2].props.get("srcScheme").and_then(Value::as_str),
        Some("data")
    );
    assert_eq!(images[3].semantics.name.as_deref(), Some("Logo"));
    assert_eq!(images[3].semantics.title.as_deref(), Some("Mark"));
    let media = of_kind(&doc, NodeKind::Media);
    assert_eq!(media[0].props.get("autoplay"), Some(&Value::Bool(true)));
    let frames = of_kind(&doc, NodeKind::Frame);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].semantics.title.as_deref(), Some("Frame"));
    assert_eq!(
        frames[0].semantics.link_target.as_deref(),
        Some("https://other.test/f")
    );
    assert_eq!(frames[1].semantics.link_target, None);
    assert_eq!(
        frames[1].props.get("dataScheme").and_then(Value::as_str),
        Some("javascript")
    );
    assert!(doc.coverage.iter().any(|g| g.area == "frames"));
    // Every one of them is read, in order.
    for node in images.iter().chain(&media).chain(&frames) {
        assert!(doc.reading_order.contains(&node.id));
    }
}

#[test]
fn unsafe_link_targets_are_never_copied() {
    let doc = build(
        "<a href='javascript:alert(1)'>js</a><a href='mailto:a@b.test'>mail</a>\
         <a href=' JaVaScRiPt:alert(2)'>js2</a><a href='//cdn.test/x'>cdn</a>",
    );
    let links = of_kind(&doc, NodeKind::Link);
    let targets: Vec<Option<&str>> = links
        .iter()
        .map(|l| l.semantics.link_target.as_deref())
        .collect();
    assert_eq!(targets, [None, None, None, Some("https://cdn.test/x")]);
    assert_eq!(
        links[0].props.get("hrefScheme").and_then(Value::as_str),
        Some("javascript")
    );
    assert_eq!(
        links[1].props.get("hrefScheme").and_then(Value::as_str),
        Some("mailto")
    );
    assert_eq!(
        links[2].props.get("hrefScheme").and_then(Value::as_str),
        Some("javascript")
    );
    let json = serde_json::to_string(&doc).unwrap_or_default();
    assert!(!json.contains("alert("));
}

#[test]
fn forms_controls_and_no_values() {
    let doc = build(
        "<form action='/go' method=post><label for=u>User</label><input id=u name=user value=bob>\
         <input type=password name=pw value=hunter2 required>\
         <input type=hidden name=csrf value=tok123><button>Send</button></form>",
    );
    let form = of_kind(&doc, NodeKind::Form)[0];
    assert_eq!(
        form.semantics.link_target.as_deref(),
        Some("https://example.test/go")
    );
    let controls = of_kind(&doc, NodeKind::Control);
    // The hidden input is not part of the structure.
    assert_eq!(controls.len(), 3);
    assert_eq!(controls[0].semantics.name.as_deref(), Some("User"));
    assert_eq!(
        controls[0].props.get("type").and_then(Value::as_str),
        Some("text")
    );
    assert_eq!(
        controls[0].props.get("fieldName").and_then(Value::as_str),
        Some("user")
    );
    assert_eq!(controls[1].props.get("required"), Some(&Value::Bool(true)));
    assert_eq!(controls[2].semantics.name.as_deref(), Some("Send"));
    let json = serde_json::to_string(&doc).unwrap_or_default();
    for secret in ["hunter2", "tok123", "bob"] {
        assert!(!json.contains(secret), "{secret} leaked into the structure");
    }
}

#[test]
fn hidden_and_non_content_parts_are_left_out() {
    let doc = build(
        "<head><title>T</title><style>p{}</style></head><p hidden>no</p>\
         <p style='display: none'>no2</p><script>var x='<p>no3</p>'</script>\
         <template><p>no4</p></template><noscript><p>no5</p></noscript>\
         <p aria-hidden=true>kept</p><pre>  a\n   b </pre><hr><blockquote><p>q</p>tail</blockquote>",
    );
    assert_eq!(texts(&doc, NodeKind::Paragraph), ["kept", "q"]);
    let kept = of_kind(&doc, NodeKind::Paragraph)[0];
    assert_eq!(kept.props.get("ariaHidden"), Some(&Value::Bool(true)));
    assert_eq!(texts(&doc, NodeKind::Code), ["  a\n   b "]);
    assert_eq!(of_kind(&doc, NodeKind::Separator).len(), 1);
    assert_eq!(texts(&doc, NodeKind::Blockquote), ["tail"]);
}

#[test]
fn source_refs_point_back_into_the_snapshot() {
    let html = "<main id=m><p id=dup>a</p><p id=dup>b</p></main>";
    let snapshot = snapshot_from_html(html, None, &SnapshotOptions::default());
    let doc = build_structure(&snapshot, &StructureOptions::default());
    for node in &doc.nodes {
        let dom = snapshot.node(node.source.snapshot_index);
        assert_eq!(dom.map(|d| d.id.as_str()), Some(node.id.as_str()));
        assert_eq!(
            dom.map(|d| d.path.as_str()),
            Some(node.source.locator.as_str())
        );
        assert_eq!(
            snapshot.index_of(&node.id),
            Some(node.source.snapshot_index)
        );
    }
    let main = of_kind(&doc, NodeKind::Section)[0];
    assert_eq!(main.source.native_id.as_deref(), Some("m"));
    assert!(main.source.native_id_unique);
    assert!(of_kind(&doc, NodeKind::Paragraph)
        .iter()
        .all(|p| !p.source.native_id_unique));
    assert_eq!(main.source.locator, "/html[1]/body[1]/main[1]");
}

#[test]
fn text_is_cut_with_its_full_length_kept() {
    let html = format!("<p>{}</p>", "é😀".repeat(50));
    let snapshot = snapshot_from_html(&html, None, &SnapshotOptions::default());
    let options = StructureOptions {
        max_text_chars: 10,
        ..StructureOptions::default()
    };
    let doc = build_structure(&snapshot, &options);
    let p = of_kind(&doc, NodeKind::Paragraph)[0];
    assert_eq!(p.text.as_deref().map(|t| t.chars().count()), Some(10));
    assert!(p.text_cut);
    // é is one UTF-16 unit, 😀 is two.
    assert_eq!(p.text_length, Some(150));
}

#[test]
fn node_limit_is_reported_not_silent() {
    let html = "<p>x</p>".repeat(100);
    let snapshot = snapshot_from_html(&html, None, &SnapshotOptions::default());
    let options = StructureOptions {
        max_nodes: 10,
        ..StructureOptions::default()
    };
    let doc = build_structure(&snapshot, &options);
    assert_eq!(doc.nodes.len(), 10);
    assert_eq!(doc.check(), Vec::<String>::new());
    assert!(doc.coverage.iter().any(|g| g.area == "truncated"));
}

#[test]
fn coverage_says_what_a_static_read_cannot_know() {
    let doc = build("<p>x</p>");
    let areas: Vec<&str> = doc.coverage.iter().map(|g| g.area.as_str()).collect();
    for area in ["styles", "aria", "structuredData", "scripts", "geometry"] {
        assert!(areas.contains(&area), "{area} missing from coverage");
    }
    assert!(!areas.contains(&"truncated"));
}

#[test]
fn json_round_trips_and_is_deterministic() {
    let html = "<main><h1>T</h1><p>a <a href='/b'>b</a></p><ul><li>x</li></ul></main>";
    let first = build(html);
    let json = serde_json::to_string_pretty(&first).unwrap_or_default();
    assert_eq!(
        json,
        serde_json::to_string_pretty(&build(html)).unwrap_or_default()
    );
    let back: UniversalDocument = serde_json::from_str(&json).expect("parses back");
    assert_eq!(back, first);
    assert!(json.contains("\"schemaVersion\": \"0.1-draft\""));
    assert!(json.contains("\"readingOrder\""));
}

/// Every key the builder writes is declared in the shipped schema, required
/// keys are present, and enumerated values are among those allowed. This is
/// a structural check, not a full JSON Schema validator.
#[test]
fn output_matches_the_shipped_schema() {
    let schema: Value = serde_json::from_str(JSON_SCHEMA).expect("schema is JSON");
    let doc = build(
        "<html lang=en><head><title>T</title></head><body><header>h</header><main><h2>x</h2>\
         <p id=a>p <a href='/l'>l</a></p><ol><li>i</li></ol><table><caption>c</caption><tr>\
         <th>h</th><td>d</td></tr></table><figure><img src=i alt=a><figcaption>f</figcaption>\
         </figure><form><input name=n><button>b</button></form><pre>c</pre><hr>\
         <blockquote>q</blockquote><video src=v></video><iframe src=f></iframe><div>t</div>\
         </main></body></html>",
    );
    let value = serde_json::to_value(&doc).expect("serialises");
    let mut problems = Vec::new();
    conforms(&schema, &schema, &value, "$", &mut problems);
    assert_eq!(problems, Vec::<String>::new());
    // The sample exercises every node kind the schema lists.
    let kinds = schema["$defs"]["node"]["properties"]["kind"]["enum"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for kind in kinds {
        assert!(
            value["nodes"]
                .as_array()
                .is_some_and(|nodes| nodes.iter().any(|n| n["kind"] == kind)),
            "sample has no {kind} node"
        );
    }
}

fn conforms(root: &Value, schema: &Value, value: &Value, at: &str, problems: &mut Vec<String>) {
    let schema = match schema.get("$ref").and_then(Value::as_str) {
        Some(reference) => {
            let name = reference.trim_start_matches("#/$defs/");
            &root["$defs"][name]
        }
        None => schema,
    };
    if let Some(expected) = schema.get("const") {
        if expected != value {
            problems.push(format!("{at}: expected {expected}"));
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            problems.push(format!("{at}: {value} is not an allowed value"));
        }
    }
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        // The only pattern in the schema is the http(s) prefix.
        assert_eq!(pattern, "^https?://");
        let ok = value
            .as_str()
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"));
        if !ok {
            problems.push(format!("{at}: {value} is not an http(s) URL"));
        }
    }
    match value {
        Value::Object(map) => {
            let properties = schema.get("properties").and_then(Value::as_object);
            if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                for key in map.keys() {
                    if !properties.is_some_and(|p| p.contains_key(key)) {
                        problems.push(format!("{at}.{key}: not declared in the schema"));
                    }
                }
            }
            for required in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if !required.as_str().is_some_and(|k| map.contains_key(k)) {
                    problems.push(format!("{at}: required {required} is missing"));
                }
            }
            if let Some(properties) = properties {
                for (key, child) in map {
                    if let Some(sub) = properties.get(key) {
                        conforms(root, sub, child, &format!("{at}.{key}"), problems);
                    }
                }
            }
        }
        Value::Array(items) => {
            if let Some(sub) = schema.get("items") {
                for (i, item) in items.iter().enumerate() {
                    conforms(root, sub, item, &format!("{at}[{i}]"), problems);
                }
            }
        }
        _ => {}
    }
}

#[test]
fn odd_input_never_panics() {
    for html in [
        "",
        "\u{0}\u{1}<<<>>>&&&",
        "<table><td><li><h9><tr><p></table></li>",
        "<svg><foreignObject><p>x</p></foreignObject></svg>",
        "<div role=''>x</div><h1 aria-level=0>z</h1><h1 aria-level=999>y</h1>",
        "<a href='http://[::1'>bad</a><img src='%%%'>",
    ] {
        let doc = build_at(html, None);
        assert!(!doc.nodes.is_empty());
    }
}

#[test]
fn large_and_deep_documents_stay_fast() {
    let mut html = String::from("<main>");
    for i in 0..3000 {
        html.push_str(&format!(
            "<section><h2>S{i}</h2><p>Text <a href='/p/{i}'>l{i}</a></p>\
             <ul><li>a</li><li>b</li></ul><div><span>loose {i}</span></div></section>"
        ));
    }
    html.push_str("</main>");
    let snapshot = snapshot_from_html(&html, None, &SnapshotOptions::default());
    let started = Instant::now();
    let doc = build_structure(&snapshot, &StructureOptions::default());
    let took = started.elapsed();
    assert_eq!(of_kind(&doc, NodeKind::Heading).len(), 3000);
    assert_eq!(of_kind(&doc, NodeKind::Text).len(), 3000);
    assert!(took < Duration::from_secs(20), "took {took:?}");
    assert_eq!(doc.check(), Vec::<String>::new());

    // Deep nesting of generic containers must not recurse or go quadratic.
    let deep = format!("{}x{}", "<div>".repeat(400), "</div>".repeat(400));
    let snapshot = snapshot_from_html(&deep, None, &SnapshotOptions::default());
    let started = Instant::now();
    let doc = build_structure(&snapshot, &StructureOptions::default());
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(texts(&doc, NodeKind::Text), ["x"]);
}
