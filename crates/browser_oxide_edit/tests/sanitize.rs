//! The safe HTML writer, checked by parsing what it wrote.

use browser_oxide_edit::{sanitize_html, SanitizeOptions, Sanitized};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, NodeKind, SnapshotOptions};

const SAFE_ELEMENTS: &[&str] = &[
    "html",
    "head",
    "body",
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "blockquote",
    "br",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
    "wbr",
];

fn snap(html: &str) -> DomSnapshot {
    snapshot_from_html(
        html,
        Some("https://example.com/dir/page.html"),
        &SnapshotOptions::default(),
    )
}

fn clean(html: &str) -> Sanitized {
    sanitize_html(&snap(html), DomSnapshot::ROOT, &SanitizeOptions::default())
}

/// Parse the output as a browser would and check nothing unsafe is in it.
fn assert_safe(output: &str) -> DomSnapshot {
    let parsed = snapshot_from_html(output, None, &SnapshotOptions::default());
    for node in &parsed.nodes {
        match node.kind {
            NodeKind::Comment => panic!("a comment survived in {output:?}"),
            NodeKind::Element => {
                let tag = node.tag.as_deref().unwrap_or("");
                assert!(node.ns.is_none(), "foreign element {tag} in {output:?}");
                assert!(SAFE_ELEMENTS.contains(&tag), "element {tag} in {output:?}");
                for a in &node.attrs {
                    let name = a.name.to_ascii_lowercase();
                    assert!(!name.starts_with("on"), "{name} in {output:?}");
                    assert!(
                        ![
                            "style",
                            "srcdoc",
                            "id",
                            "class",
                            "srcset",
                            "action",
                            "formaction"
                        ]
                        .contains(&name.as_str()),
                        "{name} in {output:?}"
                    );
                    if ["href", "src", "cite"].contains(&name.as_str()) {
                        let value: String = a
                            .value
                            .trim_matches(|c: char| c <= ' ')
                            .chars()
                            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
                            .collect::<String>()
                            .to_ascii_lowercase();
                        // The scheme, read as a browser reads it; a
                        // reference without one is relative.
                        let end = value
                            .find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
                            .unwrap_or(value.len());
                        let scheme = (value[end..].starts_with(':')
                            && value.starts_with(|c: char| c.is_ascii_alphabetic()))
                        .then(|| &value[..end]);
                        let allowed: &[&str] = if name == "href" {
                            &["http", "https", "mailto", "tel"]
                        } else {
                            &["http", "https"]
                        };
                        assert!(
                            scheme.is_none_or(|s| allowed.contains(&s)),
                            "{name}={value:?} in {output:?}"
                        );
                    }
                }
            }
            _ => {}
        }
    }
    parsed
}

fn count(result: &Sanitized, what: &str) -> usize {
    result
        .removed
        .iter()
        .find(|r| r.what == what)
        .map_or(0, |r| r.count)
}

#[test]
fn ordinary_content_keeps_its_structure() {
    let r = clean(
        r#"<html><head><title>T</title></head><body><main><h1 lang="en">Title</h1>
        <p>Some <em>text</em> with a <a href="../other?x=1&y=2" title="t">link</a>.</p>
        <ul><li>one</li><li value="3">two</li></ul><ol start="4" reversed type="a"><li>x</li></ol>
        <table><caption>C</caption><thead><tr><th scope="col" colspan="2">H</th></tr></thead>
        <tbody><tr><td rowspan="2">a</td><td>b</td></tr></tbody></table>
        <figure><img src="/img/a.png" alt="An &quot;image&quot;" width="10" height="20"><figcaption>cap</figcaption></figure>
        <blockquote cite="https://example.org/q">q</blockquote><pre>  code
  here</pre><hr><time datetime="2026-01-01">day</time></main></body></html>"#,
    );
    let parsed = assert_safe(&r.html);
    let one = |sel: &str| {
        parsed
            .query_first(sel)
            .unwrap()
            .unwrap_or_else(|| panic!("{sel}"))
    };
    assert_eq!(
        parsed.attr(one("a"), "href"),
        Some("https://example.com/other?x=1&y=2")
    );
    assert_eq!(
        parsed.attr(one("a"), "rel"),
        Some("noopener noreferrer nofollow")
    );
    assert_eq!(parsed.attr(one("a"), "title"), Some("t"));
    assert_eq!(
        parsed.attr(one("img"), "src"),
        Some("https://example.com/img/a.png")
    );
    assert_eq!(parsed.attr(one("img"), "alt"), Some("An \"image\""));
    assert_eq!(parsed.attr(one("img"), "width"), Some("10"));
    assert_eq!(parsed.attr(one("th"), "colspan"), Some("2"));
    assert_eq!(parsed.attr(one("th"), "scope"), Some("col"));
    assert_eq!(parsed.attr(one("td"), "rowspan"), Some("2"));
    assert_eq!(parsed.attr(one("ol"), "start"), Some("4"));
    assert!(parsed.attr(one("ol"), "reversed").is_some());
    assert_eq!(parsed.attr(one("ol"), "type"), Some("a"));
    assert_eq!(parsed.attr(one("h1"), "lang"), Some("en"));
    assert_eq!(
        parsed.attr(one("blockquote"), "cite"),
        Some("https://example.org/q")
    );
    assert_eq!(parsed.attr(one("time"), "datetime"), Some("2026-01-01"));
    assert_eq!(parsed.text_content(one("pre")), "  code\n  here");
    assert!(!r.html.contains("<title"));
    assert_eq!(count(&r, "head element"), 1);
}

#[test]
fn xss_vectors_do_not_survive_a_parse_of_the_output() {
    let vectors = [
        "<script>alert(1)</script>",
        "<SCRIPT SRC=//evil.example/x.js></SCRIPT>",
        "<img src=x onerror=alert(1)>",
        "<img src=\"https://example.org/a.png\" onerror=\"alert(1)\" onload=alert(2)>",
        "<a href=\"javascript:alert(1)\">x</a>",
        "<a href=\"JaVaScRiPt:alert(1)\">x</a>",
        "<a href=\"  javascript:alert(1)\">x</a>",
        "<a href=\"java\tscript:alert(1)\">x</a>",
        "<a href=\"java\nscript:alert(1)\">x</a>",
        "<a href=\"java&#9;script:alert(1)\">x</a>",
        "<a href=\"&#106;avascript:alert(1)\">x</a>",
        "<a href=\"&#x6A;&#x61;vascript&colon;alert(1)\">x</a>",
        "<a href=\"\u{1}javascript:alert(1)\">x</a>",
        "<a href=\"vbscript:msgbox(1)\">x</a>",
        "<a href=\"data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==\">x</a>",
        "<img src=\"data:image/svg+xml,<svg onload=alert(1)>\">",
        "<svg onload=alert(1)><script>alert(2)</script><a xlink:href=\"javascript:alert(3)\"><text>t</text></a></svg>",
        "<svg><style><img src=x onerror=alert(1)></style></svg>",
        "<math><mtext><table><mglyph><style><!--</style><img title=\"--&gt;&lt;img src=1 onerror=alert(1)&gt;\">",
        "<math><annotation-xml encoding=\"text/html\"><script>alert(1)</script></annotation-xml></math>",
        "<template><script>alert(1)</script><img src=x onerror=alert(2)></template>",
        "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\"></noscript>",
        "<noscript><noscript><img src=x onerror=alert(1)></noscript></noscript>",
        "<base href=\"javascript:alert(1)//\"><a href=\"x\">rel</a>",
        "<base href=\"https://evil.example/\"><a href=\"x\">rel</a>",
        "<p title='\"><script>alert(1)</script>'>x</p>",
        "<p title=\"' onmouseover='alert(1)\">x</p>",
        "<p title=\"`onmouseover=alert(1)\">x</p>",
        "<title></title><script>alert(1)</script>",
        "</title><script>alert(1)</script>",
        "<iframe src=\"javascript:alert(1)\"></iframe><iframe srcdoc=\"<script>alert(1)</script>\"></iframe>",
        "<object data=\"javascript:alert(1)\"></object><embed src=\"javascript:alert(1)\">",
        "<form action=\"javascript:alert(1)\"><input type=submit formaction=\"javascript:alert(2)\"><button formaction=\"javascript:alert(3)\">b</button></form>",
        "<link rel=stylesheet href=\"javascript:alert(1)\"><meta http-equiv=refresh content=\"0;url=javascript:alert(1)\">",
        "<style>*{background:url(javascript:alert(1))}</style><p style=\"background:url(javascript:alert(1))\">x</p>",
        "<div style=\"width:expression(alert(1))\">x</div>",
        "<details open ontoggle=alert(1)><summary>s</summary></details>",
        "<video><source onerror=alert(1)></video><audio src=x onerror=alert(1)></audio>",
        "<body onload=alert(1)><p>x</p>",
        "<p>text &lt;script&gt;alert(1)&lt;/script&gt; text</p>",
        "<!--><script>alert(1)</script>--><!-- x --><p>y</p>",
        "<xmp><script>alert(1)</script></xmp><plaintext><script>alert(1)</script>",
        "<textarea></textarea><script>alert(1)</script>",
        "<select><option><script>alert(1)</script></option></select>",
        "<table><tr><td background=\"javascript:alert(1)\">x</td></tr><script>alert(1)</script></table>",
        "<a href=\"https://example.org/\" target=_blank rel=opener ping=\"https://track.example/\">x</a>",
        "<img srcset=\"javascript:alert(1) 1x\" src=\"https://example.org/a.png\">",
        "<unknown-element onclick=alert(1)><p onclick=alert(2)>kept</p></unknown-element>",
        "<p id=\"location\" class=\"x\" name=\"cookie\">clobber</p>",
        "<isindex action=javascript:alert(1) type=image>",
        "<marquee onstart=alert(1)>m</marquee><keygen autofocus onfocus=alert(1)>",
    ];
    for vector in vectors {
        let r = clean(vector);
        let parsed = assert_safe(&r.html);
        assert!(parsed.query_all("script").unwrap().is_empty(), "{vector}");
        // Sanitising the output again changes nothing: it was already clean.
        let again = sanitize_html(&parsed, DomSnapshot::ROOT, &SanitizeOptions::default());
        assert_safe(&again.html);
        assert_eq!(count(&again, "event handler attribute"), 0, "{vector}");
        assert!(
            !again
                .removed
                .iter()
                .any(|x| x.what.ends_with(" element") && x.what != "head element"),
            "{vector}: second pass removed {:?}",
            again.removed
        );
    }
    // All of them in one document. Some vectors swallow what follows them
    // (an unclosed <svg>, <plaintext>), so only the early ones are counted.
    let all = vectors.join("\n");
    let r = clean(&all);
    assert_safe(&r.html);
    assert!(count(&r, "event handler attribute") >= 3);
    // The leading scripts are parsed into <head>, which goes as a whole.
    assert_eq!(count(&r, "head element"), 1);
}

#[test]
fn what_was_removed_is_counted() {
    let r = clean(
        r#"<p onclick="a()" style="color:red" class="c" id="i">x<!-- c1 --><!-- c2 --></p>
        <script>1</script><script>2</script><iframe src="https://example.org"></iframe>
        <a href="javascript:x">j</a><img src="data:image/png;base64,AAAA" alt="d">
        <font color="red"><center>kept</center></font><svg><circle/></svg><input name="q">
        <p hidden>secret</p><span style="display: none">also</span>"#,
    );
    assert_eq!(count(&r, "event handler attribute"), 1);
    assert_eq!(count(&r, "style attribute"), 1);
    assert_eq!(count(&r, "other attribute"), 2);
    assert_eq!(count(&r, "comment"), 2);
    assert_eq!(count(&r, "script element"), 2);
    assert_eq!(count(&r, "iframe element"), 1);
    assert_eq!(count(&r, "input element"), 1);
    assert_eq!(count(&r, "svg content"), 1);
    assert_eq!(count(&r, "unsafe or unresolved address"), 2);
    assert_eq!(count(&r, "image without a safe address"), 1);
    assert_eq!(count(&r, "unwrapped element"), 2);
    assert_eq!(count(&r, "hidden element"), 2);
    assert!(r.html.contains("kept"));
    assert!(!r.html.contains("secret") && !r.html.contains("also"));
    // The link text stays, without an address.
    let parsed = assert_safe(&r.html);
    let a = parsed.query_first("a").unwrap().unwrap();
    assert_eq!(parsed.attr(a, "href"), None);
    assert_eq!(parsed.attr(a, "rel"), None);
    // Sorted by name.
    let names: Vec<&str> = r.removed.iter().map(|x| x.what.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
}

#[test]
fn options_turn_links_images_and_hidden_content_on_and_off() {
    let s = snap(
        r#"<p><a href="https://example.org/">link</a> <img src="https://example.org/a.png" alt="pic"> <span hidden>h</span></p>"#,
    );
    let r = sanitize_html(
        &s,
        DomSnapshot::ROOT,
        &SanitizeOptions {
            keep_links: false,
            keep_images: false,
            drop_hidden: false,
        },
    );
    let parsed = assert_safe(&r.html);
    assert!(parsed.query_all("a, img").unwrap().is_empty());
    assert!(r.html.contains("link") && r.html.contains(">h<"));
    assert_eq!(count(&r, "link"), 1);
    assert_eq!(count(&r, "image"), 1);
}

#[test]
fn addresses_resolve_against_base_href_and_stay_relative_without_one() {
    let r =
        clean(r#"<base href="https://cdn.example.net/root/"><a href="a/b">x</a><img src="i.png">"#);
    let parsed = assert_safe(&r.html);
    let a = parsed.query_first("a").unwrap().unwrap();
    assert_eq!(
        parsed.attr(a, "href"),
        Some("https://cdn.example.net/root/a/b")
    );

    let no_url = snapshot_from_html(
        r#"<a href="a/b?c#d">x</a><a href="javascript:x">y</a><a href="mailto:a@example.org">m</a>"#,
        None,
        &SnapshotOptions::default(),
    );
    let r = sanitize_html(&no_url, DomSnapshot::ROOT, &SanitizeOptions::default());
    let parsed = snapshot_from_html(&r.html, None, &SnapshotOptions::default());
    let links = parsed.query_all("a").unwrap();
    assert_eq!(parsed.attr(links[0], "href"), Some("a/b?c#d"));
    assert_eq!(parsed.attr(links[1], "href"), None);
    assert_eq!(parsed.attr(links[2], "href"), Some("mailto:a@example.org"));
}

#[test]
fn a_subtree_can_be_written_on_its_own() {
    let s = snap("<div><p id=a>one</p><p id=b>two <b>bold</b></p></div>");
    let b = s.query_first("#b").unwrap().unwrap();
    let r = sanitize_html(&s, b, &SanitizeOptions::default());
    assert_eq!(r.html, "<p>two <b>bold</b></p>");
    assert_eq!(
        sanitize_html(&s, 9_999_999, &SanitizeOptions::default()).html,
        ""
    );
}

#[test]
fn garbage_and_empty_input_do_not_panic() {
    for html in [
        "",
        "\0",
        "<",
        "<<<>>>",
        "<a href=",
        "<table><table><td><table>",
        "&#0;&#xD800;",
        "<p\u{0}x=1>",
    ] {
        let r = clean(html);
        assert_safe(&r.html);
    }
    let deep = format!("{}x{}", "<div>".repeat(3000), "</div>".repeat(3000));
    let r = clean(&deep);
    assert!(r.html.contains('x'));
}

#[test]
fn a_large_document_is_written_quickly() {
    let mut html = String::from("<html><body>");
    for i in 0..3000 {
        html.push_str(&format!(
            "<section class=\"s\"><h2 onclick=\"x()\">Part {i}</h2><p>Text <a href=\"/p{i}\">link</a><script>1</script></p></section>"
        ));
    }
    let s = snap(&html);
    let started = std::time::Instant::now();
    let r = sanitize_html(&s, DomSnapshot::ROOT, &SanitizeOptions::default());
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    assert_eq!(count(&r, "script element"), 3000);
    assert_eq!(count(&r, "event handler attribute"), 3000);
    let parsed = assert_safe(&r.html);
    assert_eq!(parsed.query_all("a[href]").unwrap().len(), 3000);
}
