# browser_oxide_validate

Rule-based checks over a `DomSnapshot`. `validate` runs a fixed catalogue of
20 rules and returns a `Report`: every failure and every item a person should
look at, each tied to the node it is about, plus counts that cover everything
the rules looked at.

The checks are read-only. Nothing is fixed or written.

## Use

```rust
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};
use browser_oxide_validate::{validate, validate_with, Options, Outcome};

let html = "<html><body><img src=\"a.png\"></body></html>";
let snapshot = snapshot_from_html(html, Some("https://example.org/"), &SnapshotOptions::default());

let report = validate(&snapshot);
for finding in &report.findings {
    let path = finding.loc.as_ref().map_or("(document)", |l| l.path.as_str());
    println!("{:?} {} at {}: {}", finding.outcome, finding.rule, path, finding.message);
}
assert!(report.findings.iter().any(|f| f.rule == "image-alt" && f.outcome == Outcome::Fail));

// Turn rules off, or list fewer findings per rule. Counts stay complete.
let options = Options { max_findings_per_rule: 50, ..Options::default() }.disable("table-caption");
let report = validate_with(&snapshot, &options);
println!("{} failures, {} left out of the list", report.summary.outcomes.fail, report.summary.truncated);
```

## The report

- `findings` lists failures (`fail`) and review items (`needs_review`) only, in
  document order and then by rule id. Findings about the whole document have
  `loc: null` and come first.
- `summary.outcomes` and `summary.rules` count every target a rule looked at:
  `pass`, `fail`, `needs_review`, `not_applicable`. A rule with nothing to look
  at counts one `not_applicable`.
- `summary.severities` counts the failures and review items by severity.
- At most `max_findings_per_rule` (default 500) findings are listed per rule.
  The rest are counted in `summary.rules[].truncated` and `summary.truncated`.
- The same snapshot always gives the same report.

## Rules

Clauses are WCAG 2.2 success criteria. "Requirement" means the rule tests part
of the clause; "impact" means it only bears on it.

| Rule id | What it reports | Outcome | Severity | Clause |
|---|---|---|---|---|
| `document-title` | No `<title>` in `<head>`, or an empty one | fail | error | 2.4.2 |
| `document-lang` | `<html>` without `lang`, or a `lang` that is not a well-formed tag | fail | error | 3.1.1 |
| `image-alt` | `<img>` without `alt`; empty `alt` on an image that is the only content of a link | fail | error | 1.1.1 |
| `image-alt` | `alt` that looks like a file name or a placeholder word | needs review | advisory | 1.1.1 |
| `heading-h1` | Headings are used but none is level 1 | needs review | advisory | 1.3.1, 2.4.6 (impact) |
| `heading-order` | A heading more than one level deeper than the one before | fail | warning | 1.3.1 (impact) |
| `heading-empty` | A heading with no text | fail | error | 1.3.1, 2.4.6 |
| `link-name` | A link with no text, `aria-label`, image alt or title | fail | error | 2.4.4, 4.1.2 |
| `link-generic-text` | Link text such as "click here", "read more", "here", "more" | needs review | advisory | 2.4.4 (impact) |
| `link-script-href` | A link whose `href` is a `javascript:` URL | needs review | advisory | 2.4.4, 4.1.2 (impact) |
| `control-label` | A form control with no label | fail | error | 1.3.1, 3.3.2, 4.1.2 |
| `control-label` | A control whose only label is its placeholder or title | needs review | warning | 1.3.1, 3.3.2, 4.1.2 |
| `password-insecure-submit` | A form with a password field that submits to an `http:` address | fail | error | none |
| `table-headers` | A data table with no header cell | fail | error | 1.3.1 |
| `table-headers` | A table of 2×2 or more with no header cell and no caption | needs review | warning | 1.3.1 |
| `table-caption` | A data table without a caption | needs review | advisory | 1.3.1 (impact) |
| `duplicate-id` | An `id` value already used by an earlier element | fail | warning | 4.1.1, 1.3.1 (impact) |
| `frame-title` | An `<iframe>` without a title or `aria-label` | fail | error | 4.1.2 |
| `viewport-zoom` | A viewport meta tag with `user-scalable=no` or `maximum-scale` below 2 | fail | error | 1.4.4 |
| `meta-refresh` | A `<meta http-equiv="refresh">` with a delay above 0 | fail | warning | 2.2.1 |
| `tabindex-positive` | A `tabindex` above 0 | fail | warning | 2.4.3 (impact) |
| `media-autoplay` | `<audio>` or `<video>` with `autoplay` and without `muted` | needs review | warning | 1.4.2 (impact) |
| `snapshot-truncated` | The snapshot was cut at its node limit, so results cover only the part that was read | needs review | advisory | none |

Tables with `role="presentation"` or `role="none"` are skipped. Images and
iframes with `aria-hidden="true"` or a presentation role are not asked for a
text alternative. Hidden form fields need no label.

## What is not checked

These are structural checks on the markup, not a conformance claim. A report
with no failures means only that these rules found none. The rules do not look
at:

- CSS, layout or visibility set by a style sheet
- colour and contrast
- anything a script does after the page loads
- focus order, keyboard behaviour or focus visibility
- whether a text alternative, label or heading is a good one
- ARIA roles, states and relationships beyond the few named above
- audio and video content (captions, transcripts, how long sound plays)

On a static (Level 1) snapshot the rules see the document as the server sent
it. Content that a script adds later is only seen in a snapshot from a backend
that runs scripts.

## Safety

The rules read the snapshot only and never fetch or run anything. The values
of password and hidden fields never reach a report, because the extraction
layer withholds them. Evidence values are cut at 200 characters.
