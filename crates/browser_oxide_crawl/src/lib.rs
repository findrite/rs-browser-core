//! Change detection, pagination discovery and a bounded polite crawl.
//!
//! - [`diff`] compares two snapshots of a document and lists what was added,
//!   removed or changed, at the most specific node.
//! - [`find_pagination`] looks for the next and previous page of a listing
//!   without touching the network.
//! - [`crawl`] walks a site breadth-first within fixed limits. Every request
//!   goes through [`browser_oxide_fetch::Fetcher`], so robots.txt, the
//!   per-host rate limit, the private-address guard, the body cap and the
//!   truthful user agent all apply; this crate adds no way around them.

mod crawl;
mod diff;
mod pagination;

pub use crawl::{
    crawl, normalize_url, CrawlOptions, CrawlReport, Outcome, PageRecord, Scope, Stopped, Totals,
    MAX_PAGES_CEILING,
};
pub use diff::{
    diff, diff_with, AttrChange, Change, ChangeCounts, ChangeKind, ChangeSet, DiffOptions,
    LCS_CELL_BUDGET,
};
pub use pagination::{find_pagination, Candidate, CandidateSource, LoadMore, Pagination};

/// At most `max` characters of `text`, with an ellipsis when cut.
pub(crate) fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        None => text.to_string(),
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}
