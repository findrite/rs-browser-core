# browser_oxide_demo

A local demo of the web document pipeline. Every tab calls the real library
code through a small HTTP API; the frontend holds no processing logic.

## Run

```sh
cargo run -p browser_oxide_demo
# then open http://127.0.0.1:3200
```

Set `BROWSER_OXIDE_DEMO_PORT` to use another port. The server listens on
`127.0.0.1` only.

## Tabs

| Tab | Status | What it calls |
|---|---|---|
| Fetch & Parse | Available | `browser_oxide_fetch::Fetcher`, `browser_oxide_snapshot::snapshot_from_html` |
| Levels | Available | `browser_oxide_universal::Pipeline::read`, `DeviceTier`, `available_levels` |
| DOM Tree | Available | `DomSnapshot` nodes, ids, paths, fingerprints |
| Query | Available | `DomSnapshot::query_all` (the engine's CSS selector matcher) |
| Text | Available | `visible_text`, `extract_main_content` |
| Metadata | Available | `extract_metadata`, `extract_json_ld` |
| Outline | Available | `extract_headings` |
| Links | Available | `extract_links` |
| Media | Available | `extract_media` |
| Tables | Available | `extract_tables` |
| Lists | Available | `extract_lists` |
| Forms | Available | `extract_forms` |
| Structure | Available | `browser_oxide_structure::build_structure`, `UniversalDocument::check` (Universal Structure draft 0.1, with JSON download) |
| Validate | Available | `browser_oxide_validate::validate` |
| Changes | Available | `browser_oxide_crawl::diff` between two loaded documents |
| Pagination | Available | `browser_oxide_crawl::find_pagination` |
| Crawl | Available | `browser_oxide_crawl::crawl` through the demo's `Fetcher` |
| Edit | Available | `browser_oxide_edit::apply` |
| Export | Available | `browser_oxide_edit::to_markdown`, `sanitize_html` |
| Engine and Chromium backends, vision | Planned | — |

The extraction tabs call `browser_oxide_extract`.

Tabs are added only when the library function behind them exists and is tested.

## API

| Route | Purpose |
|---|---|
| `GET /api/policy` | The fetch policy in force |
| `POST /api/fetch` `{url}` | Fetch a page under the policy and parse it |
| `POST /api/load` `{html, url?}` | Parse pasted HTML |
| `GET /api/doc/{id}` | Document summary |
| `GET /api/doc/{id}/source` | The HTML that was parsed |
| `GET /api/doc/{id}/nodes?parent&offset` | Child nodes, 500 per page |
| `GET /api/doc/{id}/node/{index}` | One node in full |
| `POST /api/doc/{id}/query` `{selector}` | CSS query, first 500 matches listed |
| `GET /api/doc/{id}/text` | Readable text and main content |
| `GET /api/doc/{id}/metadata` | Metadata and JSON-LD |
| `GET /api/doc/{id}/outline` | Headings |
| `GET /api/doc/{id}/links` | Links, first 1,000 listed |
| `GET /api/doc/{id}/media` | Images, audio/video, frames, SVG |
| `GET /api/doc/{id}/tables` | Tables, first 50, 200 rows × 40 columns each |
| `GET /api/doc/{id}/lists` | Lists, first 200 top-level |
| `GET /api/doc/{id}/forms` | Forms and controls |
| `GET /api/doc/{id}/structure` | Universal Structure: counts by kind, coverage, format check, first 2,000 nodes with depth |
| `GET /api/doc/{id}/structure.json` | The whole Universal Structure document, as a download |
| `GET /api/doc/{id}/validate` | Validation report, first 1,000 findings listed |
| `GET /api/docs` | The loaded documents |
| `POST /api/diff` `{old, new}` | Changes between two loaded documents |
| `GET /api/doc/{id}/pagination` | Next, previous and numbered page links |
| `GET /api/levels` | Installed memory, device tier, its policy, and the levels this build can run |
| `POST /api/read` `{url, level?, geometry?, screenshot?, tier?}` | Read a page through the pipeline: the level kept, every step and its reason, the engine, browser and OCR reports; the document becomes a loaded document |
| `GET /api/doc/{id}/picture` | The PNG the browser level took, when one was asked for |
| `GET /api/doc/{id}/boxes` | The measured boxes of the document's elements (first 3,000 with an area) |
| `POST /api/crawl` `{url, max_pages, max_depth, scope, follow_pagination_only}` | A small crawl: at most 10 pages, depth 3, 60 s; each page read becomes a loaded document |
| `POST /api/doc/{id}/edit` `{operations, base_fingerprint?}` | Apply typed edits; the result is a new document |
| `GET /api/doc/{id}/markdown?main=true\|false` | The document as Markdown |
| `GET /api/doc/{id}/sanitized` | The document as allow-listed HTML, with what was left out |

The server keeps the 24 most recent documents in memory and stores nothing
on disk.

## Levels and features

| Feature | Default | Adds |
|---|---|---|
| `chromium` | on (through `vision`) | Level 3: an installed Chrome, Edge or Chromium. None is downloaded; set `FINDRITE_CHROME_PATH` to name one. |
| `vision` | on | Level 4: a picture of the page read by the OCR service named in `BROWSER_OXIDE_OCR_URL` (for example `http://127.0.0.1:3101`). Without the variable the level is reported as unavailable. |
| `engine` | off | Level 2: the BrowserOxide engine. It links V8, so it is opt-in: `cargo run -p browser_oxide_demo --features engine`. |

The Levels tab can try the policy of each device tier (4, 8, 16, 32 GB)
without changing machine.

## Safety

- Fetching follows `browser_oxide_fetch` defaults: truthful user agent,
  `robots.txt`, rate limit, size and time limits, and no loopback or private
  addresses.
- The Forms tab never receives the values of password and hidden fields. The
  Source view on the first tab shows the loaded document as it is.
- The Structure, Validate, Changes and Export answers carry no control values;
  a changed password or hidden value is reported as changed, without the value.
- A crawl uses the same fetcher, so the same rules hold. The page offers no
  way to turn off `robots.txt` or the address guard.
- An edit never changes the loaded document, and the library refuses scripts,
  event handlers and `javascript:` addresses. Exported HTML is shown as source
  text, never rendered.
- Pages are parsed, never executed. Fetched markup reaches the browser only as
  text.
- The demo's own pages are served with a strict Content Security Policy
  (`default-src 'self'`, no inline script or style).

## Tests

```sh
cargo test -p browser_oxide_demo
node --test crates/browser_oxide_demo/js-tests/*.test.mjs
```
