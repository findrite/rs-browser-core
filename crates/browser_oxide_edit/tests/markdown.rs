//! Markdown rendering.

use browser_oxide_edit::{to_markdown, MarkdownOptions};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};

fn snap(html: &str) -> DomSnapshot {
    snapshot_from_html(
        html,
        Some("https://example.com/dir/page.html"),
        &SnapshotOptions::default(),
    )
}

fn md(html: &str) -> String {
    to_markdown(&snap(html), DomSnapshot::ROOT, &MarkdownOptions::default())
}

#[test]
fn headings_and_paragraphs() {
    assert_eq!(
        md("<title>not shown</title><h1>One</h1><p>First\n   para.</p><h3>Three <em>em</em></h3><p>Second<br>line</p><h6>Six</h6>"),
        "# One\n\nFirst para.\n\n### Three *em*\n\nSecond  \nline\n\n###### Six\n"
    );
    assert_eq!(
        md("loose text <div>in a div</div> after"),
        "loose text\n\nin a div\n\nafter\n"
    );
    assert_eq!(md("<h2></h2><p> </p>"), "");
}

#[test]
fn emphasis_code_and_strike() {
    assert_eq!(
        md("<p><em>a</em> <i>b</i> <strong>c</strong> <b>d</b> <del>e</del> <code>f()</code> <b> </b><em> padded </em>x</p>"),
        "*a* *b* **c** **d** ~~e~~ `f()` *padded* x\n"
    );
    assert_eq!(md("<p><code>a `tick` b</code></p>"), "``a `tick` b``\n");
    assert_eq!(md("<p><code>`x`</code></p>"), "`` `x` ``\n");
}

#[test]
fn pre_blocks_use_a_fence_longer_than_their_content() {
    assert_eq!(
        md("<pre>line 1\n  line 2 <b>*raw*</b>\n</pre>"),
        "```\nline 1\n  line 2 *raw*\n```\n"
    );
    assert_eq!(
        md("<pre>```\ninner\n````</pre>"),
        "`````\n```\ninner\n````\n`````\n"
    );
}

#[test]
fn blockquotes() {
    assert_eq!(
        md("<blockquote><p>one</p><p>two</p><blockquote>deep</blockquote></blockquote>"),
        "> one\n>\n> two\n>\n> > deep\n"
    );
}

#[test]
fn lists_nested_and_numbered() {
    assert_eq!(
        md("<ul><li>a</li><li>b<ul><li>b1</li><li>b2<ol><li>x</li></ol></li></ul></li><li>c</li></ul>"),
        "- a\n- b\n  - b1\n  - b2\n    1. x\n- c\n"
    );
    assert_eq!(
        md("<ol start=\"9\"><li>nine</li><li>ten<ul><li>in</li></ul></li><li><p>p1</p><p>p2</p></li></ol>"),
        "9. nine\n10. ten\n    - in\n11. p1\n\n    p2\n"
    );
    assert_eq!(md("<ol start=\"junk\"><li>a</li></ol>"), "1. a\n");
    assert_eq!(md("<ul><li></li></ul>"), "-\n");
}

#[test]
fn links_and_images_only_for_safe_addresses() {
    assert_eq!(
        md(r#"<p><a href="../x (1).html">rel</a> <a href="mailto:a@example.org">mail</a> <a href="tel:+1555">tel</a> <a href="javascript:alert(1)">js</a> <a href="data:text/html,x">data</a> <a>none</a></p>"#),
        "[rel](https://example.com/x%20%281%29.html) [mail](mailto:a@example.org) [tel](tel:+1555) js data none\n"
    );
    assert_eq!(
        md(
            r#"<p><img src="/i.png" alt="An [image]"> <img src="data:image/png;base64,AA" alt="inline"> <img src="javascript:x"></p>"#
        ),
        "![An \\[image\\]](https://example.com/i.png) inline\n"
    );
    let s = snap(
        r#"<p><a href="https://example.org/">l</a> <img src="https://example.org/a.png" alt="alt"></p>"#,
    );
    let plain = to_markdown(
        &s,
        DomSnapshot::ROOT,
        &MarkdownOptions {
            links: false,
            images: false,
            main_content_only: false,
        },
    );
    assert_eq!(plain, "l alt\n");
}

#[test]
fn simple_tables_are_pipe_tables() {
    assert_eq!(
        md("<table><caption>Cap</caption><thead><tr><th>A</th><th>B|C</th></tr></thead><tbody><tr><td>1</td><td>two<br>lines</td></tr><tr><td>only</td></tr></tbody></table>"),
        "*Cap*\n\n| A | B\\|C |\n| --- | --- |\n| 1 | two lines |\n| only |  |\n"
    );
}

#[test]
fn tables_with_spans_fall_back_to_text() {
    let out =
        md("<table><tr><td colspan=2>wide | cell</td></tr><tr><td>a</td><td>b</td></tr></table>");
    assert!(!out.contains("---"), "{out}");
    assert!(out.contains("wide \\| cell"), "{out}");
    assert!(out.contains("a  b"), "{out}");
    let nested = md("<table><tr><td><table><tr><td>in</td></tr></table></td></tr></table>");
    assert!(nested.contains("in") && !nested.contains("---"));
}

#[test]
fn rules_and_definition_lists() {
    assert_eq!(md("<p>a</p><hr><p>b</p>"), "a\n\n---\n\nb\n");
    assert_eq!(
        md("<dl><dt>Term</dt><dd>Meaning</dd></dl>"),
        "**Term**\n\nMeaning\n"
    );
}

#[test]
fn hidden_and_non_content_elements_are_left_out() {
    assert_eq!(
        md("<p>seen</p><script>var x = '<p>no</p>'</script><style>p{}</style><template><p>t</p></template><p hidden>h</p><div style='display:none'>d</div><span style='visibility: hidden'>v</span><noscript>n</noscript><svg><text>s</text></svg>"),
        "seen\n"
    );
}

#[test]
fn page_text_cannot_add_markdown_or_html() {
    let out = md(concat!(
        "<p># not a heading</p><p>- not a list</p><p>1. not numbered</p><p>&gt; not a quote</p>",
        "<p>*not em* _nor_ **this** `code` ~~strike~~</p>",
        "<p>[text](javascript:alert(1)) ![img](https://evil.example/x.png)</p>",
        "<p>&lt;script&gt;alert(1)&lt;/script&gt; &lt;img src=x onerror=alert(1)&gt;</p>",
        "<p>&amp;lt;b&amp;gt; &amp;#60;</p><p>a | b</p><p>back\\slash</p>",
        "<p>line<br>=====</p><p>line<br>---</p><p>+ plus</p><p>2) paren</p>",
        "<h2>**bold** [x](y)</h2><ul><li>- nested marker</li><li>[x]: https://evil.example</li></ul>",
        "<table><tr><th>a|b</th></tr><tr><td>c<br>| d | e |</td></tr></table>",
        "<p><a href=\"https://example.org/a)b\">l](https://evil.example)</a></p>",
    ));
    let expected = [
        "\\# not a heading",
        "\\- not a list",
        "1\\. not numbered",
        "\\> not a quote",
        "\\*not em\\* \\_nor\\_ \\*\\*this\\*\\* \\`code\\` \\~\\~strike\\~\\~",
        "\\[text\\](javascript:alert(1)) !\\[img\\](https://evil.example/x.png)",
        "&lt;script\\>alert(1)&lt;/script\\> &lt;img src=x onerror=alert(1)\\>",
        "&amp;lt;b&amp;gt; &amp;\\#60;",
        "a \\| b",
        "back\\\\slash",
        "line  \n\\=====",
        "line  \n\\---",
        "\\+ plus",
        "2\\) paren",
        "## \\*\\*bold\\*\\* \\[x\\](y)",
        "- \\- nested marker\n- \\[x\\]: https://evil.example",
        "| a\\|b |\n| --- |\n| c \\| d \\| e \\| |",
        "[l\\](https://evil.example)](https://example.org/a%29b)",
    ];
    assert_eq!(out, format!("{}\n", expected.join("\n\n")));
    // No raw tag opener and no unescaped structure anywhere.
    assert!(!out.contains('<'));
    for line in out.lines() {
        let t = line.trim_start_matches("- ").trim_start();
        assert!(!t.starts_with("# ") || line.starts_with("## "), "{line}");
        assert!(!t.starts_with('>'), "{line}");
    }
}

#[test]
fn main_content_only_and_subtrees() {
    let s = snap("<nav><a href='/a'>Home</a></nav><main><h1>Title</h1><p>Body text of the page.</p></main><footer>foot</footer>");
    let all = to_markdown(&s, DomSnapshot::ROOT, &MarkdownOptions::default());
    assert!(all.contains("Home") && all.contains("foot"));
    let main = to_markdown(
        &s,
        DomSnapshot::ROOT,
        &MarkdownOptions {
            main_content_only: true,
            ..MarkdownOptions::default()
        },
    );
    assert_eq!(main, "# Title\n\nBody text of the page.\n");
    let h1 = s.query_first("h1").unwrap().unwrap();
    assert_eq!(
        to_markdown(&s, h1, &MarkdownOptions::default()),
        "# Title\n"
    );
    let a = s.query_first("a").unwrap().unwrap();
    assert_eq!(
        to_markdown(&s, a, &MarkdownOptions::default()),
        "[Home](https://example.com/a)\n"
    );
    assert_eq!(to_markdown(&s, 9_999_999, &MarkdownOptions::default()), "");
}

#[test]
fn garbage_empty_and_deep_input_do_not_panic() {
    for html in [
        "",
        "\0",
        "<",
        "<<<>>>",
        "<a href=",
        "<table><table><td><table>",
        "<ul><ul><ul>",
        "<pre>",
        "<li>orphan",
    ] {
        let _ = md(html);
    }
    let deep = format!("{}deep text{}", "<div>".repeat(3000), "</div>".repeat(3000));
    assert!(md(&deep).contains("deep text"));
    let deep_inline = format!(
        "<p>{}deep inline{}</p>",
        "<b>".repeat(3000),
        "</b>".repeat(3000)
    );
    assert!(md(&deep_inline).contains("deep inline"));
    let deep_lists = format!("{}item{}", "<ul><li>".repeat(400), "</li></ul>".repeat(400));
    assert!(md(&deep_lists).contains("item"));
}

#[test]
fn a_large_document_is_rendered_quickly() {
    let mut html = String::from("<html><body>");
    for i in 0..3000 {
        html.push_str(&format!(
            "<section><h2>Part {i}</h2><p>Text <a href=\"/p{i}\">link</a> and <em>more</em>.</p><ul><li>a</li><li>b</li></ul></section>"
        ));
    }
    let s = snap(&html);
    let started = std::time::Instant::now();
    let out = to_markdown(&s, DomSnapshot::ROOT, &MarkdownOptions::default());
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    assert_eq!(out.matches("\n## Part ").count() + 1, 3000);
    assert!(out.contains("[link](https://example.com/p2999)"));
}
