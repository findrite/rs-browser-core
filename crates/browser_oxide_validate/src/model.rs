//! The report data model.

use std::collections::BTreeSet;

use browser_oxide_extract::Loc;
use serde::Serialize;

/// Version of the report format. Bump on any breaking change.
pub const SCHEMA_VERSION: u32 = 1;

/// Version of the checking code, so a report can be traced to it.
pub const ENGINE_VERSION: &str = "browser-oxide-validate/0.1";

/// What a rule concluded about one target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    /// A person has to decide; the rule can only point.
    NeedsReview,
    /// The document has nothing for the rule to look at.
    NotApplicable,
}

/// How bad a failure is for a reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Advisory,
    Warning,
    Error,
    Critical,
}

/// A clause of a published standard a rule relates to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StandardRef {
    pub standard: &'static str,
    pub clause: &'static str,
    /// `requirement` when the rule tests part of the clause, `impact` when
    /// it only bears on it.
    pub relation: &'static str,
}

/// One fact behind a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub name: String,
    pub value: String,
}

/// A rule of the catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// Severity of a plain failure; a single finding may carry a lower one.
    pub severity: Severity,
    pub standards: Vec<StandardRef>,
}

/// A failure, or something a person should look at. Passes are only
/// counted (see [`Summary`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule: &'static str,
    pub outcome: Outcome,
    pub severity: Severity,
    pub message: String,
    /// The node the finding is about; `None` for the document as a whole.
    pub loc: Option<Loc>,
    pub evidence: Vec<Evidence>,
    pub standards: Vec<StandardRef>,
}

/// Counts by outcome. Every target a rule looked at is counted once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OutcomeCounts {
    pub pass: usize,
    pub fail: usize,
    pub needs_review: usize,
    pub not_applicable: usize,
}

/// Counts of failures and review items by severity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SeverityCounts {
    pub advisory: usize,
    pub warning: usize,
    pub error: usize,
    pub critical: usize,
}

/// What one rule found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleSummary {
    pub rule: &'static str,
    pub pass: usize,
    pub fail: usize,
    pub needs_review: usize,
    pub not_applicable: usize,
    /// Findings of this rule left out of [`Report::findings`] because of
    /// [`Options::max_findings_per_rule`]. They are still counted above.
    pub truncated: usize,
}

/// Totals. They cover everything, including findings that were not listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub outcomes: OutcomeCounts,
    pub severities: SeverityCounts,
    pub rules: Vec<RuleSummary>,
    /// Findings left out of the list, over all rules.
    pub truncated: usize,
}

/// The result of [`crate::validate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub engine_version: &'static str,
    /// The rules that ran, in catalogue order.
    pub rules: Vec<RuleInfo>,
    /// Failures and review items, in document order, then by rule id.
    pub findings: Vec<Finding>,
    pub summary: Summary,
}

/// Which rules run and how much is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Ids of rules that do not run. Unknown ids are ignored.
    pub disabled: BTreeSet<String>,
    /// Most findings listed per rule; the rest are counted in
    /// [`RuleSummary::truncated`].
    pub max_findings_per_rule: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            disabled: BTreeSet::new(),
            max_findings_per_rule: 500,
        }
    }
}

impl Options {
    /// Turn one rule off.
    pub fn disable(mut self, rule: &str) -> Self {
        self.disabled.insert(rule.to_string());
        self
    }

    /// Run only these rules.
    pub fn only(mut self, rules: &[&str]) -> Self {
        self.disabled = crate::rules()
            .into_iter()
            .map(|r| r.id)
            .filter(|id| !rules.contains(id))
            .map(str::to_string)
            .collect();
        self
    }

    pub(crate) fn enabled(&self, rule: &str) -> bool {
        !self.disabled.contains(rule)
    }
}
