//! Every rule is tested on a document that passes and one that does not.

use std::time::{Duration, Instant};

use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};
use browser_oxide_validate::{
    rules, validate, validate_with, Finding, Options, Outcome, Report, RuleSummary, Severity,
};

fn snap(html: &str) -> DomSnapshot {
    snapshot_from_html(
        html,
        Some("https://example.test/page"),
        &SnapshotOptions::default(),
    )
}

fn check(html: &str) -> Report {
    validate(&snap(html))
}

/// A page that every rule accepts, with `body` inside it.
fn page(body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><title>Test page</title></head>\
         <body><h1>Test</h1>{body}</body></html>"
    )
}

fn of<'a>(report: &'a Report, rule: &str) -> Vec<&'a Finding> {
    report.findings.iter().filter(|f| f.rule == rule).collect()
}

fn summary<'a>(report: &'a Report, rule: &str) -> &'a RuleSummary {
    report
        .summary
        .rules
        .iter()
        .find(|r| r.rule == rule)
        .unwrap_or_else(|| panic!("no summary for {rule}"))
}

/// The rule found nothing wrong and passed at least once.
fn assert_passes(report: &Report, rule: &str) {
    assert!(
        of(report, rule).is_empty(),
        "{rule}: {:?}",
        of(report, rule)
    );
    assert!(
        summary(report, rule).pass > 0,
        "{rule} did not pass anything"
    );
}

fn assert_one(report: &Report, rule: &str, outcome: Outcome) -> Finding {
    let found = of(report, rule);
    assert_eq!(found.len(), 1, "{rule}: {found:?}");
    assert_eq!(found[0].outcome, outcome, "{rule}");
    found[0].clone()
}

#[test]
fn a_clean_page_has_no_findings() {
    let report = check(&page(
        "<p><a href=\"/pricing\">Pricing</a></p>\
         <img src=\"a.png\" alt=\"A red bicycle\">\
         <table><caption>Sales</caption><tr><th>Year</th><th>Total</th></tr>\
         <tr><td>2024</td><td>5</td></tr></table>\
         <form action=\"/go\"><label>Name <input name=\"n\"></label>\
         <input type=\"hidden\" name=\"t\" value=\"x\"><button>Send</button></form>",
    ));
    assert_eq!(report.findings, Vec::new());
    assert_eq!(report.summary.outcomes.fail, 0);
    assert_eq!(report.summary.outcomes.needs_review, 0);
    assert!(report.summary.outcomes.pass > 8);
    assert_eq!(report.rules.len(), rules().len());
    assert_eq!(report.summary.rules.len(), rules().len());
}

#[test]
fn document_title() {
    assert_passes(&check(&page("")), "document-title");
    let missing = check("<html lang=en><body><h1>x</h1></body></html>");
    let f = assert_one(&missing, "document-title", Outcome::Fail);
    assert!(f.loc.is_none());
    let blank = check("<html lang=en><head><title>   </title></head><body></body></html>");
    let f = assert_one(&blank, "document-title", Outcome::Fail);
    assert!(f.loc.is_some());
    // A <title> inside inline SVG is not the document title.
    let svg = check("<html lang=en><body><svg><title>Chart</title></svg></body></html>");
    assert_one(&svg, "document-title", Outcome::Fail);
}

#[test]
fn document_lang() {
    assert_passes(&check(&page("")), "document-lang");
    let missing = check("<html><head><title>t</title></head><body></body></html>");
    assert_one(&missing, "document-lang", Outcome::Fail);
    let bad = check("<html lang=\"english please\"><head><title>t</title></head></html>");
    let f = assert_one(&bad, "document-lang", Outcome::Fail);
    assert_eq!(f.evidence[0].value, "english please");
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.standards[0].clause, "3.1.1");
}

#[test]
fn image_alt() {
    let ok = check(&page(
        "<img src=a.png alt=\"A bicycle\"><img src=b.png alt=\"\">\
         <img src=c.png role=presentation>\
         <a href=/x><img src=d.png alt=\"\"> Home</a>",
    ));
    assert_passes(&ok, "image-alt");
    assert_eq!(summary(&ok, "image-alt").pass, 4);

    let missing = check(&page("<img src=a.png>"));
    let f = assert_one(&missing, "image-alt", Outcome::Fail);
    assert!(f.loc.as_ref().is_some_and(|l| l.path.ends_with("/img[1]")));

    let link = check(&page("<a href=/x><img src=a.png alt=\"\"></a>"));
    let f = assert_one(&link, "image-alt", Outcome::Fail);
    assert!(f.message.contains("only content of a link"));

    let name = check(&page("<img src=a.png alt=\"DSC_0001.jpg\">"));
    let f = assert_one(&name, "image-alt", Outcome::NeedsReview);
    assert_eq!(f.severity, Severity::Advisory);

    let none = check(&page(""));
    assert_eq!(summary(&none, "image-alt").not_applicable, 1);
}

#[test]
fn headings() {
    let ok = check(&page("<h2>A</h2><h3>B</h3><h2>C</h2>"));
    assert_passes(&ok, "heading-h1");
    assert_passes(&ok, "heading-order");
    assert_passes(&ok, "heading-empty");

    let no_h1 = check("<html lang=en><head><title>t</title></head><body><h2>A</h2></body></html>");
    assert_one(&no_h1, "heading-h1", Outcome::NeedsReview);

    let jump = check(&page("<h4>Deep</h4>"));
    let f = assert_one(&jump, "heading-order", Outcome::Fail);
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!(f.evidence[0].value, "4");
    assert_eq!(f.evidence[1].value, "1");

    let empty = check(&page("<h2> </h2>"));
    assert_one(&empty, "heading-empty", Outcome::Fail);

    let none = check("<html lang=en><head><title>t</title></head><body><p>x</p></body></html>");
    for rule in ["heading-h1", "heading-order", "heading-empty"] {
        assert_eq!(summary(&none, rule).not_applicable, 1, "{rule}");
        assert!(of(&none, rule).is_empty());
    }
}

#[test]
fn links() {
    let ok = check(&page(
        "<a href=/a>Pricing</a><a href=/b aria-label=\"Home\"></a>\
         <a href=/c><img src=l.png alt=\"Logo of Example\"></a>",
    ));
    assert_passes(&ok, "link-name");
    assert_passes(&ok, "link-generic-text");
    assert_passes(&ok, "link-script-href");

    let unnamed = check(&page("<a href=/a></a>"));
    let f = assert_one(&unnamed, "link-name", Outcome::Fail);
    assert_eq!(f.evidence[0].value, "/a");

    let generic = check(&page("<a href=/a>Click here</a><a href=/b>Read more…</a>"));
    assert_eq!(of(&generic, "link-generic-text").len(), 2);
    assert!(of(&generic, "link-generic-text")
        .iter()
        .all(|f| f.outcome == Outcome::NeedsReview));

    let script = check(&page("<a href=\"javascript:void(0)\">Open menu</a>"));
    assert_one(&script, "link-script-href", Outcome::NeedsReview);
}

#[test]
fn control_labels() {
    let ok = check(&page(
        "<form><label for=a>Name</label><input id=a>\
         <label>Email <input type=email></label>\
         <input aria-label=\"Search\" type=search>\
         <input type=hidden name=token value=secret>\
         <input type=submit><button>Go</button></form>",
    ));
    assert_passes(&ok, "control-label");

    let bare = check(&page(
        "<form><input name=q><select name=s><option>1</select></form>",
    ));
    let found = of(&bare, "control-label");
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|f| f.outcome == Outcome::Fail));
    assert!(found[0]
        .evidence
        .iter()
        .any(|e| e.name == "name" && e.value == "q"));

    let placeholder = check(&page("<form><input placeholder=\"Your name\"></form>"));
    let f = assert_one(&placeholder, "control-label", Outcome::NeedsReview);
    assert!(f.message.contains("placeholder"));

    // The value of a hidden or password field never reaches a report.
    let secret = check(&page(
        "<form><input type=hidden name=t value=TOPSECRET><input type=password value=HUNTER2></form>",
    ));
    let json = serde_json::to_string(&secret).unwrap();
    assert!(!json.contains("TOPSECRET") && !json.contains("HUNTER2"));
}

#[test]
fn password_over_http() {
    let ok = check(&page(
        "<form action=\"https://example.test/login\"><label>P <input type=password></label></form>",
    ));
    assert_passes(&ok, "password-insecure-submit");

    let bad = check(&page(
        "<form action=\"http://example.test/login\"><label>P <input type=password></label></form>",
    ));
    let f = assert_one(&bad, "password-insecure-submit", Outcome::Fail);
    assert_eq!(f.severity, Severity::Error);
    assert!(f.loc.is_some());

    let none = check(&page("<form><label>Q <input></label></form>"));
    assert_eq!(summary(&none, "password-insecure-submit").not_applicable, 1);
}

#[test]
fn tables() {
    let ok = check(&page(
        "<table><caption>Sales</caption><tr><th>Y</th><th>T</th></tr><tr><td>1</td><td>2</td></tr></table>",
    ));
    assert_passes(&ok, "table-headers");
    assert_passes(&ok, "table-caption");

    // A caption makes it a data table; it still has no header cells.
    let no_headers = check(&page(
        "<table><caption>Sales</caption><tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr></table>",
    ));
    assert_one(&no_headers, "table-headers", Outcome::Fail);

    let no_caption = check(&page(
        "<table><tr><th>Y</th><th>T</th></tr><tr><td>1</td><td>2</td></tr></table>",
    ));
    assert_passes(&no_caption, "table-headers");
    assert_one(&no_caption, "table-caption", Outcome::NeedsReview);

    let unknown = check(&page(
        "<table><tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr></table>",
    ));
    assert_one(&unknown, "table-headers", Outcome::NeedsReview);
    assert!(of(&unknown, "table-caption").is_empty());

    let layout = check(&page(
        "<table role=presentation><tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr></table>",
    ));
    assert!(of(&layout, "table-headers").is_empty());
    assert_eq!(summary(&layout, "table-headers").not_applicable, 1);
}

#[test]
fn duplicate_ids() {
    let ok = check(&page("<p id=a>1</p><p id=b>2</p>"));
    assert_passes(&ok, "duplicate-id");

    let dup = check(&page(
        "<p id=a>1</p><p id=a>2</p><p id=a>3</p><p id=b>4</p>",
    ));
    let found = of(&dup, "duplicate-id");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].evidence[0].value, "a");
    assert!(found[0].evidence[1].value.ends_with("/p[1]"));
    assert_eq!(found[0].standards[0].relation, "impact");
    assert_eq!(summary(&dup, "duplicate-id").pass, 2);
}

#[test]
fn frame_titles() {
    let ok = check(&page(
        "<iframe src=/a title=\"Map\"></iframe><iframe src=/b aria-label=\"Video\"></iframe>",
    ));
    assert_passes(&ok, "frame-title");
    let bad = check(&page("<iframe src=/a></iframe>"));
    let f = assert_one(&bad, "frame-title", Outcome::Fail);
    assert_eq!(f.evidence[0].value, "/a");
}

fn head(extra: &str) -> String {
    format!(
        "<!doctype html><html lang=en><head><title>t</title>{extra}</head><body><h1>x</h1></body></html>"
    )
}

#[test]
fn viewport_zoom() {
    let ok = check(&head(
        "<meta name=viewport content=\"width=device-width, initial-scale=1\">",
    ));
    assert_passes(&ok, "viewport-zoom");
    let no = check(&head(
        "<meta name=viewport content=\"width=device-width, user-scalable=no\">",
    ));
    assert_one(&no, "viewport-zoom", Outcome::Fail);
    let max = check(&head(
        "<meta name=\"Viewport\" content=\"maximum-scale=1\">",
    ));
    let f = assert_one(&max, "viewport-zoom", Outcome::Fail);
    assert_eq!(f.evidence[0].value, "maximum-scale=1");
    assert_eq!(
        summary(&check(&head("")), "viewport-zoom").not_applicable,
        1
    );
}

#[test]
fn meta_refresh() {
    let ok = check(&head("<meta http-equiv=refresh content=\"0; url=/new\">"));
    assert_passes(&ok, "meta-refresh");
    let reload = check(&head("<meta http-equiv=\"Refresh\" content=\"30\">"));
    let f = assert_one(&reload, "meta-refresh", Outcome::Fail);
    assert!(f.message.contains("reloads"));
    let redirect = check(&head("<meta http-equiv=refresh content=\"5; URL=/new\">"));
    let f = assert_one(&redirect, "meta-refresh", Outcome::Fail);
    assert!(f.message.contains("redirects"));
}

#[test]
fn positive_tabindex() {
    let ok = check(&page("<div tabindex=0>a</div><div tabindex=-1>b</div>"));
    assert_passes(&ok, "tabindex-positive");
    let bad = check(&page("<div tabindex=3>a</div><div tabindex=junk>b</div>"));
    let f = assert_one(&bad, "tabindex-positive", Outcome::Fail);
    assert_eq!(f.evidence[0].value, "3");
}

#[test]
fn media_autoplay() {
    let ok = check(&page(
        "<video src=a.mp4 autoplay muted></video><audio src=b.mp3 controls></audio>",
    ));
    assert_passes(&ok, "media-autoplay");
    let bad = check(&page("<audio src=b.mp3 autoplay></audio>"));
    let f = assert_one(&bad, "media-autoplay", Outcome::NeedsReview);
    assert_eq!(f.severity, Severity::Warning);
}

#[test]
fn truncated_snapshot_is_said_out_loud() {
    assert_passes(&check(&page("")), "snapshot-truncated");
    let html = page(&"<p>x</p>".repeat(200));
    let options = SnapshotOptions {
        max_nodes: 50,
        ..SnapshotOptions::default()
    };
    let snapshot = snapshot_from_html(&html, None, &options);
    assert!(snapshot.truncated);
    let report = validate(&snapshot);
    let f = assert_one(&report, "snapshot-truncated", Outcome::NeedsReview);
    assert_eq!(f.severity, Severity::Advisory);
    assert!(f.message.contains("only the part that was read"));
}

#[test]
fn findings_are_in_document_order_and_repeatable() {
    let html = "<html><body><h3>Deep</h3><img src=a.png><a href=/x></a><p id=a></p><p id=a></p>\
                <input name=q><iframe src=/f></iframe></body></html>";
    let first = check(html);
    let second = check(html);
    assert_eq!(first, second);
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap()
    );
    let keys: Vec<(u32, &str)> = first
        .findings
        .iter()
        .map(|f| (f.loc.as_ref().map_or(0, |l| l.index + 1), f.rule))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    // Findings about the whole document come first.
    assert!(first.findings[0].loc.is_none());
    // Every finding points at a real node.
    let snapshot = snap(html);
    for f in &first.findings {
        if let Some(loc) = &f.loc {
            assert_eq!(
                snapshot.node(loc.index).map(|n| n.id.as_str()),
                Some(loc.id.as_str())
            );
        }
    }
}

#[test]
fn summary_counts_everything() {
    let report = check(&page(
        "<img src=a.png><img src=b.png alt=\"B\"><img src=c.png alt=\"photo\">",
    ));
    let s = summary(&report, "image-alt");
    assert_eq!(
        (s.pass, s.fail, s.needs_review, s.not_applicable),
        (1, 1, 1, 0)
    );
    let total_fail: usize = report.summary.rules.iter().map(|r| r.fail).sum();
    let total_review: usize = report.summary.rules.iter().map(|r| r.needs_review).sum();
    assert_eq!(report.summary.outcomes.fail, total_fail);
    assert_eq!(report.summary.outcomes.needs_review, total_review);
    let sev = report.summary.severities;
    assert_eq!(
        sev.advisory + sev.warning + sev.error + sev.critical,
        total_fail + total_review
    );
    assert_eq!(report.findings.len(), total_fail + total_review);
}

#[test]
fn options_disable_rules_and_cap_the_list() {
    let html = page(&"<img src=a.png>".repeat(10));
    let snapshot = snap(&html);

    let off = validate_with(&snapshot, &Options::default().disable("image-alt"));
    assert!(of(&off, "image-alt").is_empty());
    assert!(off.rules.iter().all(|r| r.id != "image-alt"));
    assert!(off.summary.rules.iter().all(|r| r.rule != "image-alt"));
    assert_eq!(off.rules.len(), rules().len() - 1);

    let only = validate_with(&snapshot, &Options::default().only(&["image-alt"]));
    assert_eq!(only.rules.len(), 1);
    assert_eq!(only.findings.len(), 10);

    let capped = validate_with(
        &snapshot,
        &Options {
            max_findings_per_rule: 3,
            ..Options::default()
        },
    );
    assert_eq!(of(&capped, "image-alt").len(), 3);
    let s = summary(&capped, "image-alt");
    assert_eq!(s.fail, 10);
    assert_eq!(s.truncated, 7);
    assert_eq!(capped.summary.truncated, 7);
    assert_eq!(capped.summary.outcomes.fail, 10);
    assert_eq!(capped.summary.severities.error, 10);
    // The ones kept are the first in document order.
    let kept: Vec<u32> = of(&capped, "image-alt")
        .iter()
        .map(|f| f.loc.as_ref().map_or(0, |l| l.index))
        .collect();
    let all: Vec<u32> = of(&only, "image-alt")
        .iter()
        .map(|f| f.loc.as_ref().map_or(0, |l| l.index))
        .collect();
    assert_eq!(kept, all[..3]);

    // An unknown rule id changes nothing.
    let unknown = validate_with(&snapshot, &Options::default().disable("no-such-rule"));
    assert_eq!(unknown, validate(&snapshot));
}

#[test]
fn the_catalogue_is_consistent() {
    let list = rules();
    assert_eq!(list.len(), 20);
    let mut ids: Vec<&str> = list.iter().map(|r| r.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), list.len(), "rule ids are unique");
    for rule in &list {
        assert!(
            !rule.title.is_empty() && !rule.description.is_empty(),
            "{}",
            rule.id
        );
        for s in &rule.standards {
            assert!(
                matches!(s.relation, "requirement" | "impact"),
                "{}",
                rule.id
            );
        }
    }
}

#[test]
fn report_json_shape() {
    let report = check("<html><body><img src=a.png></body></html>");
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["engine_version"], "browser-oxide-validate/0.1");
    assert!(json["rules"][0]["id"].is_string());
    let finding = json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["rule"] == "image-alt")
        .unwrap();
    assert_eq!(finding["outcome"], "fail");
    assert_eq!(finding["severity"], "error");
    assert!(finding["loc"]["path"].is_string());
    assert_eq!(finding["evidence"][0]["name"], "src");
    assert_eq!(finding["standards"][0]["standard"], "WCAG 2.2");
    assert!(json["summary"]["outcomes"]["needs_review"].is_number());
    assert!(json["summary"]["severities"]["error"].is_number());
    assert!(json["summary"]["rules"][0]["not_applicable"].is_number());
}

#[test]
fn never_panics_on_odd_input() {
    let garbage: String = (0u32..4000)
        .map(|i| char::from_u32((i * 7919) % 0x2FF).unwrap_or('\u{fffd}'))
        .collect();
    for html in [
        "",
        " ",
        "\0\0\0",
        "<",
        "</html></html><html><html>",
        "<table><tr><td colspan=99999999 rowspan=99999999><table><th>",
        "<a href><img><input><iframe><h7><meta name=viewport><meta http-equiv=refresh>",
        "<html lang><title></title><svg><a href=x><title>t</title></a></svg>",
        "<p id=\"\" tabindex=\"99999999999999999999999\">",
        garbage.as_str(),
    ] {
        let report = check(html);
        assert_eq!(report.rules.len(), rules().len());
        assert!(serde_json::to_string(&report).is_ok());
    }
}

#[test]
fn a_large_page_is_checked_in_bounded_time() {
    let mut body = String::new();
    for i in 0..3000 {
        body.push_str(&format!(
            "<section id=\"s{i}\"><h2>Section {i}</h2><p>Text <a href=\"/p/{i}\">here</a></p>\
             <img src=\"i{i}.png\"><table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>\
             <form><input name=\"q{i}\"></form></section>"
        ));
    }
    let snapshot = snap(&page(&body));
    let started = Instant::now();
    let report = validate(&snapshot);
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(20), "took {elapsed:?}");
    // The list is capped per rule; the counts are not.
    assert_eq!(summary(&report, "image-alt").fail, 3000);
    assert_eq!(summary(&report, "image-alt").truncated, 2500);
    assert_eq!(summary(&report, "control-label").fail, 3000);
    assert_eq!(summary(&report, "link-generic-text").needs_review, 3000);
    assert_eq!(summary(&report, "table-headers").needs_review, 3000);
    assert_eq!(summary(&report, "duplicate-id").pass, 3000);
    assert!(report.findings.len() <= 500 * rules().len());
}
