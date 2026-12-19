//! Rule-based checks over a [`DomSnapshot`].
//!
//! [`validate`] runs a fixed catalogue of rules ([`rules`]) and returns a
//! [`Report`]: every failure and every item a person should look at, each
//! tied to the node it is about, plus counts that cover everything the
//! rules looked at.
//!
//! The rules read the document's markup only, through
//! [`browser_oxide_extract`]. They are structural checks, not a conformance
//! claim. Nothing here looks at CSS, layout, colour or contrast, at what
//! scripts do, at focus order or keyboard behaviour, or at whether a text
//! alternative is a good one. A report with no failures means only that
//! these rules found none.
//!
//! The checks are read-only: nothing is fixed or written.

mod catalog;
mod checks;
mod model;

use std::collections::BTreeMap;

use browser_oxide_snapshot::DomSnapshot;

pub use model::{
    Evidence, Finding, Options, Outcome, OutcomeCounts, Report, RuleInfo, RuleSummary, Severity,
    SeverityCounts, StandardRef, Summary, ENGINE_VERSION, SCHEMA_VERSION,
};

/// The catalogue: every rule this crate knows, in the order they run.
pub fn rules() -> Vec<RuleInfo> {
    catalog::all()
}

/// Run every rule.
pub fn validate(snapshot: &DomSnapshot) -> Report {
    validate_with(snapshot, &Options::default())
}

/// Run the rules that `options` leaves on.
pub fn validate_with(snapshot: &DomSnapshot, options: &Options) -> Report {
    let rules: Vec<RuleInfo> = catalog::all()
        .into_iter()
        .filter(|r| options.enabled(r.id))
        .collect();
    let mut sink = checks::Sink::new(&rules);
    checks::run(snapshot, &mut sink);
    let (mut findings, tallies) = sink.finish();

    // Document order, then rule id; findings about the whole document first.
    findings.sort_by(|a, b| {
        let key = |f: &Finding| f.loc.as_ref().map_or(0, |l| u64::from(l.index) + 1);
        key(a).cmp(&key(b)).then_with(|| a.rule.cmp(b.rule))
    });

    let mut outcomes = OutcomeCounts::default();
    let mut severities = SeverityCounts::default();
    for finding in &findings {
        match finding.severity {
            Severity::Advisory => severities.advisory += 1,
            Severity::Warning => severities.warning += 1,
            Severity::Error => severities.error += 1,
            Severity::Critical => severities.critical += 1,
        }
    }

    let mut listed: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut cut: BTreeMap<&'static str, usize> = BTreeMap::new();
    findings.retain(|f| {
        let seen = listed.entry(f.rule).or_default();
        if *seen < options.max_findings_per_rule {
            *seen += 1;
            true
        } else {
            *cut.entry(f.rule).or_default() += 1;
            false
        }
    });

    let per_rule: Vec<RuleSummary> = rules
        .iter()
        .map(|rule| {
            let t = tallies.get(rule.id).copied().unwrap_or_default();
            outcomes.pass += t.pass;
            outcomes.fail += t.fail;
            outcomes.needs_review += t.needs_review;
            outcomes.not_applicable += t.not_applicable;
            RuleSummary {
                rule: rule.id,
                pass: t.pass,
                fail: t.fail,
                needs_review: t.needs_review,
                not_applicable: t.not_applicable,
                truncated: cut.get(rule.id).copied().unwrap_or(0),
            }
        })
        .collect();

    Report {
        schema_version: SCHEMA_VERSION,
        engine_version: ENGINE_VERSION,
        rules,
        findings,
        summary: Summary {
            outcomes,
            severities,
            truncated: cut.values().sum(),
            rules: per_rule,
        },
    }
}
