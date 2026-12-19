//! A bounded, polite, breadth-first crawl.
//!
//! One request is in flight at a time. Every request is made by the
//! [`Fetcher`] it is given, so robots.txt, the per-host delay, the
//! private-address guard, the redirect and body limits and the user agent
//! are the fetcher's; nothing here loosens them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use browser_oxide_extract::{extract_links, extract_metadata, LinkKind};
use browser_oxide_fetch::{FetchError, Fetcher};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};
use serde::Serialize;
use url::Url;

use crate::pagination::find_pagination;

/// `max_pages` is never taken above this, whatever the options say.
pub const MAX_PAGES_CEILING: usize = 500;
/// Most URLs waiting to be fetched; further links are not queued.
const MAX_FRONTIER: usize = 20_000;

/// Which links may be followed, relative to the seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Same host name, any scheme or port.
    SameHost,
    /// Same scheme, host and port.
    SameOrigin,
    /// Same origin, and a path under the seed's directory.
    PathPrefix,
}

#[derive(Debug, Clone)]
pub struct CrawlOptions {
    /// Most URLs requested. Capped at [`MAX_PAGES_CEILING`].
    pub max_pages: usize,
    /// Most link hops from the seed; the seed is depth 0.
    pub max_depth: u32,
    pub scope: Scope,
    /// Follow only the "next page" link of each page.
    pub follow_pagination_only: bool,
    /// When not empty, a link is followed only if its path and query
    /// contain one of these.
    pub include: Vec<String>,
    /// A link is not followed if its path and query contain one of these.
    pub exclude: Vec<String>,
    /// Stop once the response bodies add up to more than this.
    pub max_total_bytes: u64,
    /// Stop starting new requests after this long.
    pub time_budget: Duration,
    /// Limits for the snapshot built from each page.
    pub snapshot: SnapshotOptions,
}

impl Default for CrawlOptions {
    fn default() -> Self {
        Self {
            max_pages: 10,
            max_depth: 2,
            scope: Scope::SameHost,
            follow_pagination_only: false,
            include: Vec::new(),
            exclude: Vec::new(),
            max_total_bytes: 64 * 1024 * 1024,
            time_budget: Duration::from_secs(300),
            snapshot: SnapshotOptions::default(),
        }
    }
}

/// What happened to one URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outcome {
    /// An HTML page was fetched and read.
    Fetched,
    /// The same content, or the same final address, was already recorded.
    Duplicate {
        /// The address it was first seen at.
        of: String,
    },
    /// robots.txt does not allow the request; it was not made.
    SkippedRobots,
    /// A redirect led outside the crawl's scope; the page was not read.
    SkippedScope,
    /// The response is not HTML.
    NotHtml,
    Failed {
        kind: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageRecord {
    /// The address that was requested (normalised).
    pub url: String,
    /// The address that answered, after redirects.
    pub final_url: Option<String>,
    pub depth: u32,
    pub status: Option<u16>,
    pub outcome: Outcome,
    pub content_type: Option<String>,
    pub title: Option<String>,
    /// What the page's robots meta tag and `X-Robots-Tag` header say.
    pub robots: Option<String>,
    /// Web links on the page.
    pub links_found: usize,
    /// Links that were new, in scope and added to the queue.
    pub links_queued: usize,
    pub root_fingerprint: Option<String>,
    pub bytes: usize,
    /// Network time plus time waited for the host's rate limit.
    pub elapsed_ms: u64,
}

/// Why the crawl ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stopped {
    /// Nothing was left to fetch.
    Completed,
    MaxPages,
    MaxBytes,
    TimeBudget,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub requested: usize,
    pub fetched: usize,
    pub duplicates: usize,
    pub skipped_robots: usize,
    pub skipped_scope: usize,
    pub not_html: usize,
    pub failed: usize,
    pub bytes: u64,
    pub elapsed_ms: u64,
    /// URLs still waiting when the crawl stopped.
    pub left_in_queue: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrawlReport {
    pub seed: String,
    pub pages: Vec<PageRecord>,
    pub stopped: Stopped,
    pub totals: Totals,
}

/// The form a URL is compared and requested in: `http`/`https` only, no
/// fragment, lower-case host, no default port, `/` for an empty path.
/// The query is kept as written.
pub fn normalize_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url.set_fragment(None);
    Some(url.into())
}

fn in_scope(target: &Url, seed: &Url, scope: Scope) -> bool {
    let same_host = target.host_str().map(str::to_ascii_lowercase)
        == seed.host_str().map(str::to_ascii_lowercase);
    let same_origin = same_host
        && target.scheme() == seed.scheme()
        && target.port_or_known_default() == seed.port_or_known_default();
    match scope {
        Scope::SameHost => same_host,
        Scope::SameOrigin => same_origin,
        Scope::PathPrefix => {
            let directory = match seed.path().rfind('/') {
                Some(end) => &seed.path()[..=end],
                None => "/",
            };
            same_origin && target.path().starts_with(directory)
        }
    }
}

fn wanted(target: &Url, options: &CrawlOptions) -> bool {
    let subject = match target.query() {
        Some(q) => format!("{}?{q}", target.path()),
        None => target.path().to_string(),
    };
    let included = options.include.is_empty()
        || options
            .include
            .iter()
            .any(|s| !s.is_empty() && subject.contains(s.as_str()));
    let excluded = options
        .exclude
        .iter()
        .any(|s| !s.is_empty() && subject.contains(s.as_str()));
    included && !excluded
}

fn says_nofollow(directives: &str) -> bool {
    directives
        .split(',')
        .map(|d| d.trim().to_ascii_lowercase())
        .any(|d| d == "nofollow" || d == "none")
}

fn blank(url: &str, depth: u32, outcome: Outcome) -> PageRecord {
    PageRecord {
        url: url.to_string(),
        final_url: None,
        depth,
        status: None,
        outcome,
        content_type: None,
        title: None,
        robots: None,
        links_found: 0,
        links_queued: 0,
        root_fingerprint: None,
        bytes: 0,
        elapsed_ms: 0,
    }
}

/// Crawl from `seed`.
///
/// `on_page` is called once per record, in order, with the snapshot when a
/// page was read (`Outcome::Fetched`). Snapshots are not kept, so memory
/// does not grow with the number of pages.
pub async fn crawl<F>(
    fetcher: &Fetcher,
    seed: &str,
    options: &CrawlOptions,
    mut on_page: F,
) -> CrawlReport
where
    F: FnMut(&PageRecord, Option<&DomSnapshot>),
{
    let started = Instant::now();
    let max_pages = options.max_pages.min(MAX_PAGES_CEILING);
    let mut report = CrawlReport {
        seed: seed.to_string(),
        pages: Vec::new(),
        stopped: Stopped::Completed,
        totals: Totals::default(),
    };
    let Some(seed_url) = normalize_url(seed).and_then(|s| Url::parse(&s).ok()) else {
        let record = blank(
            seed,
            0,
            Outcome::Failed {
                kind: "invalid_url".to_string(),
                message: "the seed is not an http or https URL".to_string(),
            },
        );
        on_page(&record, None);
        report.totals.failed = 1;
        report.pages.push(record);
        return report;
    };
    report.seed = seed_url.to_string();

    let mut queue: VecDeque<(String, u32)> = VecDeque::from([(seed_url.to_string(), 0)]);
    // Every address queued or answered, so nothing is requested twice.
    let mut seen: HashSet<String> = HashSet::from([seed_url.to_string()]);
    // Root fingerprint → the address the content was first read at.
    let mut contents: HashMap<String, String> = HashMap::new();
    // Final address → the address that first led to it.
    let mut answered: HashMap<String, String> = HashMap::new();

    while let Some((url, depth)) = queue.pop_front() {
        if report.totals.requested >= max_pages {
            queue.push_front((url, depth));
            report.stopped = Stopped::MaxPages;
            break;
        }
        if report.totals.bytes > options.max_total_bytes {
            queue.push_front((url, depth));
            report.stopped = Stopped::MaxBytes;
            break;
        }
        if started.elapsed() >= options.time_budget {
            queue.push_front((url, depth));
            report.stopped = Stopped::TimeBudget;
            break;
        }
        report.totals.requested += 1;

        let result = match fetcher.fetch(&url).await {
            Ok(result) => result,
            Err(error) => {
                let outcome = match error {
                    FetchError::RobotsDisallowed(_) => {
                        report.totals.skipped_robots += 1;
                        Outcome::SkippedRobots
                    }
                    other => {
                        report.totals.failed += 1;
                        Outcome::Failed {
                            kind: other.kind().to_string(),
                            message: other.to_string(),
                        }
                    }
                };
                let record = blank(&url, depth, outcome);
                on_page(&record, None);
                report.pages.push(record);
                continue;
            }
        };

        report.totals.bytes += result.body_bytes as u64;
        let final_url = normalize_url(&result.final_url).unwrap_or_else(|| url.clone());
        let mut record = blank(&url, depth, Outcome::Fetched);
        record.final_url = Some(final_url.clone());
        record.status = Some(result.status);
        record.content_type = result.content_type.clone();
        record.bytes = result.body_bytes;
        record.elapsed_ms = result.elapsed_ms + result.waited_ms;
        seen.insert(final_url.clone());

        let mut snapshot = None;
        let final_parsed = Url::parse(&final_url).ok();
        let redirected_out = final_parsed
            .as_ref()
            .is_none_or(|u| !in_scope(u, &seed_url, options.scope));
        if let Some(first) = answered.get(&final_url).filter(|_| final_url != url) {
            report.totals.duplicates += 1;
            record.outcome = Outcome::Duplicate { of: first.clone() };
        } else if redirected_out {
            report.totals.skipped_scope += 1;
            record.outcome = Outcome::SkippedScope;
        } else if result.status >= 400 {
            report.totals.failed += 1;
            record.outcome = Outcome::Failed {
                kind: "http_status".to_string(),
                message: format!("the server answered {}", result.status),
            };
        } else if !result.is_html() {
            report.totals.not_html += 1;
            record.outcome = Outcome::NotHtml;
        } else {
            let text = result.text().text;
            let page = snapshot_from_html(&text, Some(&final_url), &options.snapshot);
            let fingerprint = page
                .node(DomSnapshot::ROOT)
                .map(|n| n.fingerprint.clone())
                .unwrap_or_default();
            record.root_fingerprint = Some(fingerprint.clone());
            let metadata = extract_metadata(&page);
            record.title = metadata.title.clone();
            let header = result.header("x-robots-tag").map(str::to_string);
            record.robots = match (metadata.robots.clone(), header) {
                (Some(meta), Some(header)) => Some(format!("{meta}, {header}")),
                (meta, header) => meta.or(header),
            };
            if let Some(first) = contents.get(&fingerprint) {
                report.totals.duplicates += 1;
                record.outcome = Outcome::Duplicate { of: first.clone() };
            } else {
                contents.insert(fingerprint, url.clone());
                report.totals.fetched += 1;
                let nofollow = record.robots.as_deref().is_some_and(says_nofollow);
                let (found, targets) = targets_of(&page, options);
                record.links_found = found;
                if !nofollow && depth < options.max_depth {
                    for target in targets {
                        let Some(normal) = normalize_url(target.as_str()) else {
                            continue;
                        };
                        if !in_scope(&target, &seed_url, options.scope)
                            || !wanted(&target, options)
                            || queue.len() >= MAX_FRONTIER
                            || !seen.insert(normal.clone())
                        {
                            continue;
                        }
                        queue.push_back((normal, depth + 1));
                        record.links_queued += 1;
                    }
                }
                snapshot = Some(page);
            }
        }
        answered.entry(final_url).or_insert_with(|| url.clone());
        on_page(&record, snapshot.as_ref());
        report.pages.push(record);
    }

    report.totals.left_in_queue = queue.len();
    report.totals.elapsed_ms = started.elapsed().as_millis() as u64;
    report
}

/// How many web links the page has, and the ones that may be followed
/// (before scope and filters), in document order.
fn targets_of(page: &DomSnapshot, options: &CrawlOptions) -> (usize, Vec<Url>) {
    let links = extract_links(page);
    let web = |kind: LinkKind| matches!(kind, LinkKind::Internal | LinkKind::External);
    let found = links.iter().filter(|l| web(l.kind)).count();
    let parse = |resolved: &Option<String>| resolved.as_deref().and_then(|r| Url::parse(r).ok());
    if options.follow_pagination_only {
        let next = find_pagination(page)
            .next
            .and_then(|c| parse(&c.url.resolved));
        return (found, next.into_iter().collect());
    }
    let targets = links
        .iter()
        .filter(|l| web(l.kind) && !l.nofollow && !l.download)
        .filter_map(|l| parse(&l.href.resolved))
        .collect();
    (found, targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation() {
        let n = |s| normalize_url(s);
        assert_eq!(
            n("HTTP://Example.COM:80/a/b#frag").as_deref(),
            Some("http://example.com/a/b")
        );
        assert_eq!(
            n("https://example.com:443").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            n("https://example.com:8443/x?b=2&a=1#y").as_deref(),
            Some("https://example.com:8443/x?b=2&a=1")
        );
        assert_eq!(
            n("  https://example.com/a%20b  ").as_deref(),
            Some("https://example.com/a%20b")
        );
        assert_eq!(
            n("https://example.com/a/../b").as_deref(),
            Some("https://example.com/b")
        );
        for bad in [
            "javascript:alert(1)",
            "mailto:a@example.com",
            "ftp://example.com/",
            "/relative",
            "",
            "data:text/html,x",
            "file:///etc/passwd",
        ] {
            assert_eq!(n(bad), None, "{bad}");
        }
    }

    #[test]
    fn scopes() {
        let seed = Url::parse("https://example.com/docs/guide/index.html").unwrap();
        let u = |s| Url::parse(s).unwrap();
        assert!(in_scope(
            &u("http://EXAMPLE.com:8080/x"),
            &seed,
            Scope::SameHost
        ));
        assert!(!in_scope(
            &u("https://sub.example.com/x"),
            &seed,
            Scope::SameHost
        ));
        assert!(!in_scope(
            &u("http://example.com/x"),
            &seed,
            Scope::SameOrigin
        ));
        assert!(in_scope(
            &u("https://example.com:443/x"),
            &seed,
            Scope::SameOrigin
        ));
        assert!(in_scope(
            &u("https://example.com/docs/guide/a/b"),
            &seed,
            Scope::PathPrefix
        ));
        assert!(!in_scope(
            &u("https://example.com/docs/other"),
            &seed,
            Scope::PathPrefix
        ));
        assert!(!in_scope(
            &u("https://example.com/docs/guidebook"),
            &seed,
            Scope::PathPrefix
        ));
    }

    #[test]
    fn include_and_exclude() {
        let options = CrawlOptions {
            include: vec!["/docs/".into()],
            exclude: vec!["print=1".into(), String::new()],
            ..CrawlOptions::default()
        };
        let u = |s| Url::parse(s).unwrap();
        assert!(wanted(&u("https://e.com/docs/a"), &options));
        assert!(!wanted(&u("https://e.com/blog/a"), &options));
        assert!(!wanted(&u("https://e.com/docs/a?print=1"), &options));
        assert!(wanted(
            &u("https://e.com/anything"),
            &CrawlOptions::default()
        ));
    }

    #[test]
    fn nofollow_directives() {
        assert!(says_nofollow("noindex, NOFOLLOW"));
        assert!(says_nofollow("none"));
        assert!(!says_nofollow("index, follow"));
        assert!(!says_nofollow("nofollowing"));
    }
}
