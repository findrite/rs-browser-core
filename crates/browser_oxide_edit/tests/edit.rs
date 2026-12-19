//! Typed edits: each operation, each refusal, and the fresh-parse check.

use browser_oxide_edit::{apply, ChangeSet, Op, Operation, PatchResult, ReasonCode, Target};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};

const PAGE: &str = r#"<!DOCTYPE html><html><head><title>Old</title><meta http-equiv="refresh" content="5"></head>
<body><h1 id="h">Hello <b>world</b></h1><p id="p">One<span id="s">two</span>three</p>
<img id="i" src="a.png"><a id="a" href="/x">link</a><script id="js">var a = 1;</script>
<style id="css">p{}</style><table id="t"><tr><td>c</td></tr></table><br id="br"><input id="in" type="image" src="b.png">
<!--note--><textarea id="ta">t</textarea><svg id="svg"><script id="svgjs">1</script></svg></body></html>"#;

fn snap(html: &str) -> DomSnapshot {
    snapshot_from_html(
        html,
        Some("https://example.com/dir/page"),
        &SnapshotOptions::default(),
    )
}

fn id(s: &DomSnapshot, selector: &str) -> String {
    let index = s
        .query_first(selector)
        .expect("valid selector")
        .unwrap_or_else(|| panic!("{selector} not found"));
    s.node(index).expect("node").id.clone()
}

fn one(s: &DomSnapshot, selector: &str, op: Op) -> PatchResult {
    apply(
        s,
        &ChangeSet {
            base_fingerprint: None,
            operations: vec![Operation {
                target: Target {
                    id: id(s, selector),
                    fingerprint: None,
                },
                op,
            }],
        },
    )
}

fn refused(s: &DomSnapshot, selector: &str, op: Op) -> ReasonCode {
    let result = one(s, selector, op);
    assert!(result.applied.is_empty(), "applied: {:?}", result.applied);
    assert!(result.verified.is_empty());
    assert_eq!(result.refused.len(), 1);
    assert!(!result.refused[0].reason.is_empty());
    result.refused[0].reason_code
}

fn attr(result: &PatchResult, selector: &str, name: &str) -> Option<String> {
    let index = result.snapshot.query_first(selector).ok().flatten()?;
    result.snapshot.attr(index, name).map(str::to_string)
}

fn set(name: &str, value: &str) -> Op {
    Op::SetAttribute {
        name: name.into(),
        value: value.into(),
    }
}

#[test]
fn set_attribute_is_written_and_read_back() {
    let s = snap(PAGE);
    let r = one(&s, "#a", set("href", "https://example.org/?a=1&b=\"2\""));
    assert!(r.refused.is_empty());
    assert_eq!(r.applied[0].kind, "set_attribute");
    assert_eq!(r.applied[0].before.as_deref(), Some("/x"));
    assert_eq!(
        attr(&r, "#a", "href").as_deref(),
        Some("https://example.org/?a=1&b=\"2\"")
    );
    assert!(r.all_verified(), "{:?}", r.verified);
    // A new attribute, upper-case name.
    let r = one(&s, "#p", set("DATA-Note", "<b>&amp;</b>"));
    assert_eq!(attr(&r, "#p", "data-note").as_deref(), Some("<b>&amp;</b>"));
    assert_eq!(r.applied[0].before, None);
    assert!(r.all_verified());
}

#[test]
fn the_input_snapshot_is_not_changed() {
    let s = snap(PAGE);
    let copy = s.clone();
    let _ = one(&s, "#p", Op::RemoveNode);
    let _ = one(&s, "#p", Op::SetText { text: "x".into() });
    assert_eq!(s, copy);
}

#[test]
fn remove_attribute() {
    let s = snap(PAGE);
    let r = one(
        &s,
        "#a",
        Op::RemoveAttribute {
            name: "HREF".into(),
        },
    );
    assert_eq!(r.applied[0].before.as_deref(), Some("/x"));
    assert_eq!(attr(&r, "#a", "href"), None);
    assert!(r.all_verified());
    // Removing what is not there is not an error.
    let r = one(
        &s,
        "#a",
        Op::RemoveAttribute {
            name: "title".into(),
        },
    );
    assert_eq!(r.applied.len(), 1);
    assert_eq!(r.applied[0].before, None);
    assert!(r.all_verified());
    // An event handler can be removed even though it cannot be set.
    let s2 = snap(r#"<p id="p" onclick="x()">a</p>"#);
    let r = one(
        &s2,
        "#p",
        Op::RemoveAttribute {
            name: "onclick".into(),
        },
    );
    assert_eq!(attr(&r, "#p", "onclick"), None);
    assert!(r.all_verified());
}

#[test]
fn set_text_on_an_element_and_on_a_text_node() {
    let s = snap(PAGE);
    let r = one(
        &s,
        "#h",
        Op::SetText {
            text: "A <i>new</i> & title".into(),
        },
    );
    assert_eq!(r.applied[0].before.as_deref(), Some("Hello world"));
    let h = r.snapshot.query_first("#h").unwrap().unwrap();
    assert_eq!(r.snapshot.text_content(h), "A <i>new</i> & title");
    assert!(r.snapshot.query_first("#h i").unwrap().is_none());
    assert!(r.snapshot.query_first("#h b").unwrap().is_none());
    assert!(r.all_verified());

    // The text node "One" inside #p.
    let p = s.query_first("#p").unwrap().unwrap();
    let text = s.node(p).unwrap().children[0];
    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: None,
            operations: vec![Operation {
                target: Target {
                    id: s.node(text).unwrap().id.clone(),
                    fingerprint: None,
                },
                op: Op::SetText {
                    text: "1 < 2".into(),
                },
            }],
        },
    );
    let p = r.snapshot.query_first("#p").unwrap().unwrap();
    assert_eq!(r.snapshot.text_content(p), "1 < 2twothree");
    assert!(r.all_verified());

    // Empty text empties the element.
    let r = one(
        &s,
        "#p",
        Op::SetText {
            text: String::new(),
        },
    );
    let p = r.snapshot.query_first("#p").unwrap().unwrap();
    assert!(r.snapshot.node(p).unwrap().children.is_empty());
    assert_eq!(r.applied[0].after, None);
    assert!(r.all_verified());

    // Text of a textarea is escaped, not raw.
    let r = one(
        &s,
        "#ta",
        Op::SetText {
            text: "</textarea><script>x</script>".into(),
        },
    );
    let ta = r.snapshot.query_first("#ta").unwrap().unwrap();
    assert_eq!(r.snapshot.text_content(ta), "</textarea><script>x</script>");
    assert_eq!(r.snapshot.query_all("script").unwrap().len(), 2);
    assert!(r.all_verified());
}

#[test]
fn remove_node_joins_the_text_around_it() {
    let s = snap(PAGE);
    let r = one(&s, "#s", Op::RemoveNode);
    assert!(r.applied[0].before.as_deref().unwrap().starts_with("<span"));
    assert!(r.snapshot.query_first("#s").unwrap().is_none());
    let p = r.snapshot.query_first("#p").unwrap().unwrap();
    assert_eq!(r.snapshot.text_content(p), "Onethree");
    assert_eq!(r.snapshot.node(p).unwrap().children.len(), 1);
    assert!(r.all_verified(), "{:?}", r.verified);

    // A script can be removed whole.
    let r = one(&s, "#js", Op::RemoveNode);
    assert!(r.snapshot.query_first("#js").unwrap().is_none());
    assert!(r.all_verified());
}

#[test]
fn set_alt_lang_and_title() {
    let s = snap(PAGE);
    let r = one(
        &s,
        "#i",
        Op::SetAlt {
            text: "A \"quoted\" cat".into(),
        },
    );
    assert_eq!(attr(&r, "#i", "alt").as_deref(), Some("A \"quoted\" cat"));
    assert!(r.all_verified());
    let r = one(
        &s,
        "#in",
        Op::SetAlt {
            text: "Send".into(),
        },
    );
    assert_eq!(attr(&r, "#in", "alt").as_deref(), Some("Send"));
    assert_eq!(
        refused(&s, "#p", Op::SetAlt { text: "x".into() }),
        ReasonCode::WrongTarget
    );

    // On the document node the language goes on <html>.
    let root = ChangeSet {
        base_fingerprint: Some(s.nodes[0].fingerprint.clone()),
        operations: vec![
            Operation {
                target: Target {
                    id: s.nodes[0].id.clone(),
                    fingerprint: Some(s.nodes[0].fingerprint.clone()),
                },
                op: Op::SetLang {
                    lang: " pt-BR ".into(),
                },
            },
            Operation {
                target: Target {
                    id: s.nodes[0].id.clone(),
                    fingerprint: None,
                },
                op: Op::SetTitle {
                    text: "New </title><script>alert(1)</script>".into(),
                },
            },
        ],
    };
    let r = apply(&s, &root);
    assert!(r.refused.is_empty(), "{:?}", r.refused);
    assert_eq!(attr(&r, "html", "lang").as_deref(), Some("pt-BR"));
    let title = r.snapshot.query_first("head > title").unwrap().unwrap();
    assert_eq!(
        r.snapshot.text_content(title),
        "New </title><script>alert(1)</script>"
    );
    assert_eq!(r.applied[1].before.as_deref(), Some("Old"));
    // No script was added by the title text.
    assert_eq!(r.snapshot.query_all("script").unwrap().len(), 2);
    assert!(r.all_verified(), "{:?}", r.verified);

    let r = one(&s, "#p", Op::SetLang { lang: "fr".into() });
    assert_eq!(attr(&r, "#p", "lang").as_deref(), Some("fr"));
    for bad in ["", "en_US", "en-", "a b", "\"><script>"] {
        assert_eq!(
            refused(&s, "#p", Op::SetLang { lang: bad.into() }),
            ReasonCode::InvalidLang,
            "{bad}"
        );
    }
}

#[test]
fn a_missing_title_is_created_in_head() {
    let s = snap("<p>no title</p>");
    let r = one(
        &s,
        "p",
        Op::SetTitle {
            text: "Made".into(),
        },
    );
    let title = r.snapshot.query_first("head > title").unwrap().unwrap();
    assert_eq!(r.snapshot.text_content(title), "Made");
    assert_eq!(r.applied[0].before, None);
    assert!(r.all_verified());
}

#[test]
fn unsafe_attributes_are_refused() {
    let s = snap(PAGE);
    for name in ["onclick", "ONLOAD", "onerror", "onanything"] {
        assert_eq!(
            refused(&s, "#p", set(name, "x()")),
            ReasonCode::EventHandler,
            "{name}"
        );
    }
    for name in ["srcdoc", "http-equiv", "sandbox", "nonce"] {
        assert_eq!(
            refused(&s, "#p", set(name, "x")),
            ReasonCode::UnsafeAttribute,
            "{name}"
        );
    }
    assert_eq!(
        refused(&s, "meta", set("content", "0;url=https://example.org")),
        ReasonCode::UnsafeAttribute
    );
    for style in [
        "background:url(https://x/y)",
        "background: U R L (x)",
        "width:expression(alert(1))",
        "@import 'x'",
        "color:red;\\75rl(x)",
        "x:/**/y",
    ] {
        assert_eq!(
            refused(&s, "#p", set("style", style)),
            ReasonCode::UnsafeAttribute,
            "{style}"
        );
    }
    let r = one(&s, "#p", set("style", "color: red; margin: 0"));
    assert!(r.refused.is_empty() && r.all_verified());
    for name in ["", "a b", "a=b", "\"x", "x>", "1a", "a/b", "é"] {
        assert_eq!(
            refused(&s, "#p", set(name, "v")),
            ReasonCode::InvalidAttributeName,
            "{name:?}"
        );
    }
    assert_eq!(
        refused(&s, "#p", set("title", "a\0b")),
        ReasonCode::InvalidValue
    );
}

#[test]
fn unsafe_urls_are_refused_as_a_browser_would_read_them() {
    let s = snap(PAGE);
    let bad = [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "  javascript:alert(1)",
        "\u{1}\u{2}javascript:alert(1)",
        "java\tscript:alert(1)",
        "java\nscr\ript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "file:///etc/passwd",
        "blob:https://example.com/x",
        "ftp://example.com/",
    ];
    for name in [
        "href",
        "src",
        "action",
        "formaction",
        "poster",
        "data",
        "cite",
        "background",
        "xlink:href",
    ] {
        for value in bad {
            assert_eq!(
                refused(&s, "#a", set(name, value)),
                ReasonCode::UnsafeUrl,
                "{name}={value:?}"
            );
        }
    }
    assert_eq!(
        refused(&s, "#i", set("srcset", "a.png 1x, javascript:x 2x")),
        ReasonCode::UnsafeUrl
    );
    assert_eq!(
        refused(&s, "#i", set("srcset", "data:image/png;base64,AAAA 1x")),
        ReasonCode::UnsafeUrl
    );
    assert_eq!(
        refused(&s, "#a", set("ping", "https://a.example/ javascript:x")),
        ReasonCode::UnsafeUrl
    );
    for good in [
        "https://example.org/a?b=c:d",
        "http://example.org",
        "mailto:someone@example.org",
        "tel:+15550100",
        "../up/file.html",
        "#section",
        "?q=a:b",
        "//example.org/x",
        "",
    ] {
        let r = one(&s, "#a", set("href", good));
        assert!(r.refused.is_empty(), "{good:?}: {:?}", r.refused);
        assert!(r.all_verified(), "{good:?}");
    }
    let r = one(
        &s,
        "#i",
        set("srcset", "a.png 1x, https://example.org/b.png 2x"),
    );
    assert!(r.refused.is_empty() && r.all_verified());
}

#[test]
fn protected_and_unfit_targets_are_refused() {
    let s = snap(PAGE);
    for selector in ["html", "head", "body"] {
        assert_eq!(
            refused(&s, selector, Op::RemoveNode),
            ReasonCode::ProtectedNode,
            "{selector}"
        );
    }
    for selector in ["html", "head"] {
        assert_eq!(
            refused(&s, selector, Op::SetText { text: "x".into() }),
            ReasonCode::ProtectedNode
        );
    }
    // The document node and the doctype.
    for index in [0usize, 1] {
        let r = apply(
            &s,
            &ChangeSet {
                base_fingerprint: None,
                operations: vec![Operation {
                    target: Target {
                        id: s.nodes[index].id.clone(),
                        fingerprint: None,
                    },
                    op: Op::RemoveNode,
                }],
            },
        );
        assert_eq!(
            r.refused[0].reason_code,
            ReasonCode::ProtectedNode,
            "node {index}"
        );
    }
    assert_eq!(
        refused(&s, "#br", Op::SetText { text: "x".into() }),
        ReasonCode::WrongTarget
    );
    // Script and style: no text, no attributes, nothing inside.
    for selector in ["#js", "#css", "#svgjs"] {
        assert_eq!(
            refused(
                &s,
                selector,
                Op::SetText {
                    text: "alert(1)".into()
                }
            ),
            ReasonCode::InsideScriptOrStyle,
            "{selector}"
        );
        assert_eq!(
            refused(&s, selector, set("src", "https://example.org/x.js")),
            ReasonCode::InsideScriptOrStyle
        );
    }
    let js = s.query_first("#js").unwrap().unwrap();
    let inside = s.node(js).unwrap().children[0];
    for op in [
        Op::SetText {
            text: "alert(1)".into(),
        },
        Op::RemoveNode,
    ] {
        let r = apply(
            &s,
            &ChangeSet {
                base_fingerprint: None,
                operations: vec![Operation {
                    target: Target {
                        id: s.node(inside).unwrap().id.clone(),
                        fingerprint: None,
                    },
                    op,
                }],
            },
        );
        assert_eq!(r.refused[0].reason_code, ReasonCode::InsideScriptOrStyle);
    }
    // Other raw-text elements.
    let raw = snap("<iframe id=f>x</iframe><noscript id=n>y</noscript><template id=t>z</template><xmp id=x>w</xmp>");
    for selector in ["#f", "#n", "#t", "#x"] {
        assert_eq!(
            refused(
                &raw,
                selector,
                Op::SetText {
                    text: "<script>1</script>".into()
                }
            ),
            ReasonCode::RawTextElement,
            "{selector}"
        );
    }
    // Attributes go on elements only; comments take no text.
    let p = s.query_first("#p").unwrap().unwrap();
    let text = s.node(p).unwrap().children[0];
    let comment = s
        .nodes
        .iter()
        .find(|n| n.kind == browser_oxide_snapshot::NodeKind::Comment)
        .unwrap();
    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: None,
            operations: vec![
                Operation {
                    target: Target {
                        id: s.node(text).unwrap().id.clone(),
                        fingerprint: None,
                    },
                    op: set("title", "x"),
                },
                Operation {
                    target: Target {
                        id: comment.id.clone(),
                        fingerprint: None,
                    },
                    op: Op::SetText {
                        text: "--><script>1</script>".into(),
                    },
                },
                Operation {
                    target: Target {
                        id: comment.id.clone(),
                        fingerprint: None,
                    },
                    op: Op::RemoveNode,
                },
            ],
        },
    );
    assert_eq!(r.refused.len(), 2);
    assert!(r
        .refused
        .iter()
        .all(|x| x.reason_code == ReasonCode::WrongTarget));
    assert_eq!(r.applied.len(), 1);
    assert!(r.all_verified());
    assert!(!r.html.contains("note"));
}

#[test]
fn unknown_target_fingerprint_mismatch_and_stale_base() {
    let s = snap(PAGE);
    let p = s.query_first("#p").unwrap().unwrap();
    let node = s.node(p).unwrap();
    let op = |id: &str, fingerprint: Option<&str>| Operation {
        target: Target {
            id: id.to_string(),
            fingerprint: fingerprint.map(str::to_string),
        },
        op: set("title", "t"),
    };
    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: None,
            operations: vec![
                op("n0000000000000000", None),
                op(&node.id, Some("0000000000000000")),
                op(&node.id, Some(&node.fingerprint)),
            ],
        },
    );
    assert_eq!(r.refused[0].reason_code, ReasonCode::UnknownTarget);
    assert_eq!(r.refused[0].index, 0);
    assert_eq!(r.refused[1].reason_code, ReasonCode::FingerprintMismatch);
    assert_eq!(r.applied.len(), 1);
    assert_eq!(r.applied[0].index, 2);
    assert_eq!(r.verified[0].index, 2);
    assert!(r.all_verified());

    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: Some("ffffffffffffffff".into()),
            operations: vec![op(&node.id, None), op(&node.id, None)],
        },
    );
    assert!(r.applied.is_empty());
    assert_eq!(r.refused.len(), 2);
    assert!(r.refused.iter().all(|x| x.reason_code == ReasonCode::Stale));
    // Nothing changed: the result parses to the same document.
    assert_eq!(r.snapshot.nodes[0].fingerprint, s.nodes[0].fingerprint);
}

#[test]
fn operations_run_in_order_and_a_removed_target_is_refused() {
    let s = snap(PAGE);
    let target = |selector: &str| Target {
        id: id(&s, selector),
        fingerprint: None,
    };
    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: None,
            operations: vec![
                Operation {
                    target: target("#s"),
                    op: set("title", "first"),
                },
                Operation {
                    target: target("#p"),
                    op: Op::RemoveNode,
                },
                Operation {
                    target: target("#s"),
                    op: set("title", "second"),
                },
                Operation {
                    target: target("#p"),
                    op: Op::RemoveNode,
                },
                Operation {
                    target: target("#h"),
                    op: set("title", "a"),
                },
                Operation {
                    target: target("#h"),
                    op: set("title", "b"),
                },
            ],
        },
    );
    assert_eq!(
        r.applied.iter().map(|a| a.index).collect::<Vec<_>>(),
        [0, 1, 4, 5]
    );
    assert_eq!(
        r.refused.iter().map(|a| a.index).collect::<Vec<_>>(),
        [2, 3]
    );
    assert!(r
        .refused
        .iter()
        .all(|x| x.reason_code == ReasonCode::TargetRemoved));
    assert_eq!(r.applied[3].before.as_deref(), Some("a"));
    assert_eq!(attr(&r, "#h", "title").as_deref(), Some("b"));
    assert!(r.all_verified(), "{:?}", r.verified);
    assert!(r.verified[0].detail.contains("later operation"));
}

#[test]
fn ids_after_a_removal_are_still_found_for_the_check() {
    let s = snap("<ul><li id=a>a</li><li id=b>b</li><li id=c>c</li></ul>");
    let target = |selector: &str| Target {
        id: id(&s, selector),
        fingerprint: None,
    };
    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: None,
            operations: vec![
                Operation {
                    target: target("#a"),
                    op: Op::RemoveNode,
                },
                Operation {
                    target: target("#c"),
                    op: Op::SetText { text: "C".into() },
                },
                Operation {
                    target: target("#b"),
                    op: set("class", "x"),
                },
            ],
        },
    );
    assert!(r.refused.is_empty());
    assert!(r.all_verified(), "{:?}", r.verified);
    assert_eq!(r.snapshot.query_all("li").unwrap().len(), 2);
    assert_eq!(attr(&r, "#b", "class").as_deref(), Some("x"));
}

#[test]
fn a_change_the_parser_moves_is_reported_not_claimed() {
    // Text directly in a table is moved in front of the table by the parser.
    let s = snap(PAGE);
    let r = one(
        &s,
        "#t",
        Op::SetText {
            text: "moved".into(),
        },
    );
    assert_eq!(r.applied.len(), 1);
    assert_eq!(r.verified.len(), 1);
    assert!(!r.verified[0].ok, "{:?}", r.verified);
    assert!(!r.all_verified());
    // A paragraph cannot hold a NUL-free but parser-changed value either:
    // a leading newline in <pre> is dropped when read back.
    let s = snap("<pre id=p>x</pre>");
    let r = one(
        &s,
        "#p",
        Op::SetText {
            text: "\nkept?".into(),
        },
    );
    assert!(!r.verified[0].ok);
}

#[test]
fn line_ends_are_written_as_the_parser_reads_them() {
    let s = snap(PAGE);
    let r = one(
        &s,
        "#p",
        Op::SetText {
            text: "a\r\nb\rc".into(),
        },
    );
    let p = r.snapshot.query_first("#p").unwrap().unwrap();
    assert_eq!(r.snapshot.text_content(p), "a\nb\nc");
    assert!(r.all_verified());
}

#[test]
fn shadow_and_empty_input_do_not_panic() {
    for html in [
        "",
        "\0",
        "<",
        "<<<>>>",
        "<table><table><table>",
        "</p></p>",
        "<svg><p><math>",
    ] {
        let s = snap(html);
        let ops = s
            .nodes
            .iter()
            .flat_map(|n| {
                let target = Target {
                    id: n.id.clone(),
                    fingerprint: None,
                };
                [
                    Operation {
                        target: target.clone(),
                        op: Op::SetText { text: "x".into() },
                    },
                    Operation {
                        target: target.clone(),
                        op: set("title", "x"),
                    },
                    Operation {
                        target: target.clone(),
                        op: Op::SetLang { lang: "en".into() },
                    },
                    Operation {
                        target: target.clone(),
                        op: Op::SetTitle { text: "x".into() },
                    },
                    Operation {
                        target,
                        op: Op::RemoveNode,
                    },
                ]
            })
            .collect();
        let r = apply(
            &s,
            &ChangeSet {
                base_fingerprint: None,
                operations: ops,
            },
        );
        assert_eq!(r.applied.len(), r.verified.len());
    }
    let empty = apply(&snap(PAGE), &ChangeSet::default());
    assert!(empty.applied.is_empty() && empty.refused.is_empty() && empty.verified.is_empty());
}

#[test]
fn change_sets_and_results_have_a_stable_json_shape() {
    let json = r##"{"base_fingerprint":"abc","operations":[
        {"target":{"id":"n1","fingerprint":"f"},"op":{"kind":"set_attribute","name":"title","value":"v"}},
        {"target":{"id":"n1"},"op":{"kind":"remove_attribute","name":"title"}},
        {"target":{"id":"n1"},"op":{"kind":"set_text","text":"t"}},
        {"target":{"id":"n1"},"op":{"kind":"remove_node"}},
        {"target":{"id":"n1"},"op":{"kind":"set_alt","text":"t"}},
        {"target":{"id":"n1"},"op":{"kind":"set_lang","lang":"en"}},
        {"target":{"id":"n1"},"op":{"kind":"set_title","text":"t"}}]}"##;
    let changes: ChangeSet = serde_json::from_str(json).unwrap();
    assert_eq!(changes.operations.len(), 7);
    let kinds: Vec<&str> = changes.operations.iter().map(|o| o.op.kind()).collect();
    assert_eq!(
        kinds,
        [
            "set_attribute",
            "remove_attribute",
            "set_text",
            "remove_node",
            "set_alt",
            "set_lang",
            "set_title"
        ]
    );
    assert!(serde_json::from_str::<ChangeSet>(
        r#"{"operations":[{"target":{"id":"n1"},"op":{"kind":"run_script"}}]}"#
    )
    .is_err());

    let r = apply(&snap(PAGE), &changes);
    let value = serde_json::to_value(&r).unwrap();
    assert_eq!(value["refused"][0]["reason_code"], "stale");
    for key in ["applied", "refused", "html", "snapshot", "verified"] {
        assert!(value.get(key).is_some(), "{key}");
    }
    for key in ["index", "kind", "target", "reason_code", "reason"] {
        assert!(value["refused"][0].get(key).is_some(), "{key}");
    }
    let s = snap(PAGE);
    let ok = serde_json::to_value(one(&s, "#p", set("title", "x"))).unwrap();
    for key in ["index", "kind", "target", "before", "after"] {
        assert!(ok["applied"][0].get(key).is_some(), "{key}");
    }
    for key in ["index", "ok", "detail"] {
        assert!(ok["verified"][0].get(key).is_some(), "{key}");
    }
}

#[test]
fn many_operations_on_a_large_document_finish_quickly() {
    let mut html = String::from("<html><head><title>t</title></head><body>");
    for i in 0..3000 {
        html.push_str(&format!(
            "<section><h2>Part {i}</h2><p>Text <a href=\"/p{i}\">link</a></p></section>"
        ));
    }
    html.push_str("</body></html>");
    let s = snap(&html);
    let links = s.query_all("a").unwrap();
    let operations = links
        .iter()
        .map(|i| Operation {
            target: Target {
                id: s.node(*i).unwrap().id.clone(),
                fingerprint: None,
            },
            op: set("title", "a link"),
        })
        .collect();
    let started = std::time::Instant::now();
    let r = apply(
        &s,
        &ChangeSet {
            base_fingerprint: None,
            operations,
        },
    );
    assert_eq!(r.applied.len(), 3000);
    assert!(r.all_verified());
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}
