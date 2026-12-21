# browser_oxide_universal

The resource-adaptive pipeline: read a page with the cheapest backend that
reads it fully, within what the device can afford, and say what was done.

```rust
use browser_oxide_fetch::{FetchPolicy, Fetcher};
use browser_oxide_universal::{DeviceTier, Pipeline, Request};

# async fn demo() -> Result<(), Box<dyn std::error::Error>> {
let pipeline = Pipeline::new(Fetcher::new(FetchPolicy::default())?, DeviceTier::detect().policy());
let outcome = pipeline.read(&Request::new("https://example.com/")).await?;
println!("read at level {:?}", outcome.level);
for step in &outcome.steps {
    println!("{:?}: {:?} — {}", step.level, step.outcome, step.detail);
}
# Ok(()) }
```

### Fetching first

`Pipeline::read_fetched` reads a response the caller already fetched with
the pipeline's `Fetcher`. A caller can look at the content type first, keep
the bytes of a PDF or Office file for another reader instead of getting
`PipelineError::NotHtml` after the body is gone, and fetch each address only
once. Levels above the static read run as they do in `read`.

```rust
use browser_oxide_fetch::{FetchPolicy, Fetcher};
use browser_oxide_universal::{DeviceTier, Pipeline, Request};

# async fn demo() -> Result<(), Box<dyn std::error::Error>> {
// The fetcher is cheap to clone; the pipeline and the caller share it.
let fetcher = Fetcher::new(FetchPolicy::default())?;
let pipeline = Pipeline::new(fetcher.clone(), DeviceTier::detect().policy());
let request = Request::new("https://example.com/report");
let fetched = fetcher.fetch(&request.url).await?;
if fetched.content_type.as_deref().is_some_and(|t| t.contains("html")) {
    let outcome = pipeline.read_fetched(&request, fetched).await?;
    println!("read at level {:?}", outcome.level);
} else {
    // hand `fetched.body` (the original bytes) to a PDF or Office reader
}
# Ok(()) }
```

## Levels

| Level | Backend | Feature | When it is used |
|---|---|---|---|
| 1 Static | polite fetcher + HTML parser | always | every page; its document is what the decision is made on |
| 2 Engine | BrowserOxide engine (V8) | `engine` | the static read says scripts are needed, or asked for by name |
| 3 Chromium | installed Chrome / Edge / Chromium over CDP | `chromium` | boxes or a picture are wanted, level 2 gave nothing, or by name |
| 4 Vision | the host's OCR service | `vision` | the page is pictures or a canvas, or by name |

`assess` makes the decision from the static document and lists its
reasons (`empty_app_root`, `little_text`, `noscript_notice`,
`script_heavy`, `framework_marker`, `pictures_without_text`). It is a
heuristic; a caller can always name a level with `Request::at_level`.

A higher level's document replaces a lower one only when it reads at
least as much visible text, unless it was asked for by name. Every level
that ran, was refused or was missing is in `Outcome::steps`.

## One identity, one policy

Every request, at every level, is held to `browser_oxide_fetch`:

- **Level 2** runs with the engine's own network switched off
  (`browser_oxide::net::gate`, `NetworkMode::Offline`). The page and its
  external scripts are fetched by the polite fetcher and handed to the
  engine. A test serves a page that calls `fetch`, XHR and WebSocket and
  checks that the server sees nothing from the engine.
- **Level 3** pauses every request the browser makes and checks it with
  `Fetcher::check`: scheme, private and local addresses, robots.txt. The
  page itself is checked, and waits its turn in the rate limit, before a
  browser starts. The user agent is the browser's own (it says
  `HeadlessChrome`) followed by the fetcher's token. The browser runs
  headless, sandboxed, with a throw-away profile and downloads refused.
  Nothing is done to hide that it is automated.
- **Level 4** sends the picture only to a service on this machine unless
  `VisionOptions::allow_remote` is set.

## Device tiers

`DeviceTier::detect` reads installed memory (`FINDRITE_DEVICE_MEMORY_GB`
overrides it). Starting values, to be tuned from `level_bench` runs on
real devices of each class:

| Tier | On its own, up to | By name, up to | Engine pages | Browser pages |
|---|---|---|---|---|
| 4 GB | Engine | Chromium | 1 | 1 |
| 8 GB | Chromium | Chromium | 1 | 1 |
| 16 GB | Chromium | Vision | 2 | 2 |
| 32 GB | Vision | Vision | 4 | 4 |

## Measuring

```bash
cargo run --release -p browser_oxide_universal --example level_bench \
    --features engine,vision -- 5
```

prints, per page and level, the median time, nodes, visible text and the
peak resident memory of this process and of the browser. Upstream
benchmark figures are not assumed to hold here; measure on the target
device.

## Limits

- Level 2 has no network: a page that loads its content with `fetch` or
  XHR after start-up gets nothing there, and the pipeline moves on to
  level 3 when the tier allows. Inlined scripts lose `defer`/`async`
  ordering and `document.currentScript.src`.
- A script that never returns keeps its engine slot until the process
  ends; the caller gets a timeout.
- The address check for browser requests is a lookup made when the
  request is paused; the browser resolves the name again when it connects.
  robots.txt is applied to every browser request, the rate limit only to
  the page itself.
- No browser is downloaded. One must be installed, or
  `FINDRITE_CHROME_PATH` set.
- OCR text can be wrong, and the vision document is only lines of text
  with boxes: no headings, tables or links.
- Frames are not read at any level.
