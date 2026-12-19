# browser_oxide_crawl

Change detection, pagination discovery and a bounded polite crawl, all over
`browser_oxide_snapshot::DomSnapshot`. No JavaScript engine and no native
code; the only network access is through `browser_oxide_fetch::Fetcher`.

## Change detection

```rust
use browser_oxide_crawl::{diff, ChangeKind};
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

let options = SnapshotOptions::default();
let old = snapshot_from_html("<p>one</p><p>two</p>", None, &options);
let new = snapshot_from_html("<p>one</p><p>new</p><p>two</p>", None, &options);

let set = diff(&old, &new);
assert!(!set.identical);
assert_eq!(set.counts.added, 1);
assert_eq!(set.changes[0].kind, ChangeKind::Added);
assert_eq!(set.changes[0].new_text.as_deref(), Some("new"));
```

- Equal root fingerprints return `identical: true` at once. Otherwise the
  walk goes top-down and skips every subtree whose fingerprint is unchanged.
- A change is reported at the most specific node: a text node for
  `text_changed`, an element for `attrs_changed`, the root of the subtree
  for `added` and `removed`. Ancestors are not reported.
- Children are matched by subtree fingerprint first, then by element name,
  so one inserted element is one `added` even though it shifts the paths
  and ids of the siblings after it. A matched node whose path changed
  carries `old_path`.
- `text_changed` on the set says whether the text a reader sees differs.
- The `value` of a password or hidden input is never reported: the change
  has `redacted: true` and no old or new value.
- `diff_with` takes `DiffOptions { max_changes, max_text_chars }`. Counts
  always cover every change; `truncated` says the list was cut.

Limits:

- A moved subtree is one `removed` plus one `added`.
- Fingerprint matching of children is an exact longest common subsequence
  while (old children × new children), after equal leading and trailing
  children are set aside, is at most `LCS_CELL_BUDGET` (250,000). Past
  that a one-pass greedy match is used; it is linear, and can report more
  changes than necessary when equal subtrees were reordered.
- Leftover children are paired in order by kind and name. When an element
  is inserted directly before a changed element of the same name, the pair
  may be reported the other way round (same counts, different nodes).

## Pagination

```rust
use browser_oxide_crawl::{find_pagination, CandidateSource};
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

let html = r#"<nav class="pagination"><a href="?page=1">Previous</a> <a href="?page=3">Next</a></nav>"#;
let page = snapshot_from_html(html, Some("https://example.com/blog?page=2"), &SnapshotOptions::default());

let found = find_pagination(&page);
let next = found.next.unwrap();
assert_eq!(next.url.resolved.as_deref(), Some("https://example.com/blog?page=3"));
assert_eq!(next.source, CandidateSource::Text);
```

Signals and their confidence:

| Signal | `source` | Confidence |
|---|---|---|
| `<link rel="next/prev">` | `rel_link` | 0.95 |
| `<a rel="next/prev">` | `rel_anchor` | 0.90 |
| `aria-label` or text ("Next", "Older posts", "»"…) inside `nav`, `role=navigation` or a block named like `pagination`/`pager` | `aria_label`, `text` | 0.70 |
| The same outside such a block | `aria_label`, `text` | 0.45 |
| A run of two or more numbered links | `number_sequence` | 0.75 in a block, 0.60 outside; 0.55 when used as next/prev |
| The document's address with the page number ±1 (`?page=N`, `/page/N`) | `url_pattern` | 0.50; 0.40 for page 2 of an unnumbered first page |

The strongest signal wins; ties go to the first in the document.

- A candidate is always an `http`/`https` URL on the document's own host
  and never the document itself. `javascript:` and `data:` links are never
  returned as addresses.
- A button, or a link without a fetchable address, labelled "Load more"
  (or a scripted "Next") is listed under `load_more`: it needs a backend
  that runs scripts.
- A document with no URL gives no candidates, because the host cannot be
  checked.
- The word lists are English only.

## Crawl

```rust,no_run
use browser_oxide_crawl::{crawl, CrawlOptions, Outcome, Scope};
use browser_oxide_fetch::{FetchPolicy, Fetcher};

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let fetcher = Fetcher::new(FetchPolicy::default())?;
let options = CrawlOptions {
    max_pages: 20,
    max_depth: 2,
    scope: Scope::PathPrefix,
    ..CrawlOptions::default()
};
let report = crawl(&fetcher, "https://example.com/docs/", &options, |record, snapshot| {
    if let (Outcome::Fetched, Some(page)) = (&record.outcome, snapshot) {
        println!("{} — {} nodes", record.url, page.len());
    }
})
.await;
println!("stopped: {:?}, fetched {}", report.stopped, report.totals.fetched);
# Ok(())
# }
```

- Breadth-first, one request at a time. Every request is made by the
  `Fetcher` passed in, so robots.txt, the per-host delay, the
  private-address guard, the redirect and body limits and the truthful
  user agent apply unchanged. This crate has no option that loosens them.
- `max_pages` counts requested URLs and is capped at `MAX_PAGES_CEILING`
  (500). `max_depth` counts link hops from the seed. `max_total_bytes`
  and `time_budget` are checked before each request.
- URLs are compared after normalisation: fragment dropped, host in lower
  case, default port dropped. The query is kept as written.
- Not followed: links with `rel="nofollow"` or `download`, any link on a
  page whose robots meta tag or `X-Robots-Tag` header says `nofollow` or
  `none`, links outside the scope, and links the include/exclude filters
  reject. Out-of-scope links are not recorded.
- A URL robots.txt disallows is recorded as `skipped_robots` and is not
  requested. A redirect that leaves the scope is `skipped_scope`. A
  response that is not HTML is `not_html`. A status of 400 or more is
  `failed` with kind `http_status`.
- The same content under a second address (equal root fingerprint), or a
  redirect to an address already answered, is `duplicate` and its links
  are not followed again.
- `on_page` gets each record and, for a `fetched` page, its snapshot.
  Snapshots are not kept, so memory does not grow with the page count.
  At most 20,000 URLs wait in the queue; links past that are dropped.

Limits: sitemaps are not read; only `<a href>` and `<area href>` links are
followed; pages are parsed without running scripts, so links added by
scripts are not seen; the HTML parse runs on the calling task.
