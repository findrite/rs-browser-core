# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project aims to
follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **`browser_oxide_snapshot`** (workspace-internal, not published): a
  backend-neutral document snapshot with stable node ids, source paths, subtree
  fingerprints, CSS queries and HTML output. It compiles the engine's parser,
  DOM and selector modules without V8, Skia or BoringSSL.
- **`browser_oxide_fetch`** (workspace-internal, not published): a plain HTTP
  fetcher with a truthful user agent, `robots.txt` handling, a per-host rate
  limit, size and time limits, checked redirects, and refusal of private and
  local addresses.
- **`browser_oxide_extract`** (workspace-internal, not published): readable
  text, main content, metadata, JSON-LD, heading outline, links, media, tables,
  lists and forms from a snapshot, each item tied to its source node.
- **`browser_oxide_structure`** (workspace-internal, not published): the
  Universal Structure document of a page, draft 0.1, with its JSON Schema. The
  shape follows the office `DocumentSnapshot`; it is a draft for review.
- **`browser_oxide_validate`** (workspace-internal, not published): twenty
  structural checks with findings tied to source nodes and WCAG 2.2 clauses.
  They are checks of the markup, not a conformance claim.
- **`browser_oxide_crawl`** (workspace-internal, not published): change
  detection between two snapshots, pagination discovery, and a bounded crawl
  that makes every request through the polite fetcher.
- **`browser_oxide_edit`** (workspace-internal, not published): typed edits
  verified against a fresh parse, an allow-list HTML serialiser, and Markdown
  output.
- **`browser_oxide_universal`** (workspace-internal, not published): the
  resource-adaptive pipeline. It reads a page at the cheapest of four levels
  (static, engine, Chromium, OCR) that reads it fully, within a device tier
  (4, 8, 16, 32 GB), and reports every step. Levels 2 to 4 are behind the
  `engine`, `chromium` and `vision` features. Every request at every level is
  held to the fetcher's policy.
- **`net::gate`**: a process-wide switch for the engine's own network.
  `NetworkMode::Offline` refuses every connection before any DNS lookup;
  `NetworkMode::PublicOnly` refuses loopback, private and link-local
  addresses. The default, `Open`, is unchanged behaviour. It covers HTTP/1.1,
  HTTP/2, HTTP/3 and WebSocket connections.
- **`browser_oxide_demo`** (workspace-internal, not published): a local demo
  server on port 3200. Every tab calls the library and shows what it returned.

### Fixed
- **`insertBefore(node, node)` no longer corrupts the DOM.** Inserting a node
  before itself built a one-node sibling loop, and later sibling walks never
  ended (the `storage_persistence` tests hung and grew without bound). It is
  now a no-op; a reference node under a different parent appends instead.

### Security
- **Response bodies are size-capped** on HTTP/1.1, HTTP/2 and HTTP/3 and after
  gzip, deflate, brotli and zstd decompression. The default is 64 MiB;
  `BROWSER_OXIDE_MAX_BODY_MB` overrides it.
- **A response has a time limit.** A server that accepts a connection and then
  stalls no longer holds a page forever: one request/response exchange on
  HTTP/1.1, HTTP/2 or HTTP/3 is cut off after 120 seconds.
  `BROWSER_OXIDE_RESPONSE_TIMEOUT_S` overrides the limit; `0` switches it off.
- **Removed a page-triggered file write.** A fetched script over 10 kB was
  written to `/tmp/fetched_script_<len>.js`.

## [0.1.3]

> Lands the `deno_core` 0.408 bump deferred from 0.1.2 — a V8 isolate must now be
> constructed inside an entered tokio runtime or the process aborts — and makes
> the V8 heap ceiling environment-tunable.

### Fixed
- **A V8 isolate constructed outside a tokio runtime aborted the process**
  ([#37](https://github.com/yfedoseev/browser_oxide/issues/37)). `deno_core`
  0.408 captures `tokio::runtime::Handle::try_current()` when it registers an
  isolate and spawns V8's *delayed* foreground tasks — GC memory-reducer work —
  on that handle; with no handle it prints a diagnostic and calls
  `std::process::abort()`. The synchronous constructors
  (`BrowserJsRuntime::new` / `with_profile` / `with_options`) are public API
  callable from a plain `fn main` or a `#[test]`, so they now enter a
  process-lifetime fallback runtime when the caller has none. Applies to both
  the page and worker realms.

  Worth being precise, because it shaped the 0.1.2 release: the abort is
  **not** debug-gated and **not** platform-specific. Release builds passed only
  while V8 happened not to post a delayed task inside the window under test —
  i.e. a latent production abort, which is why the bump was held back from
  0.1.2 rather than shipped. Reproduced on Linux, macOS and Windows.

### Added
- **Environment-tunable V8 heap limits.** The right ceiling is a property of
  the deployment, not of the engine, and the previous hard-coded 4 GB silently
  over-committed small containers.
  - `BROWSER_OXIDE_HEAP_MAX_MB` — default `4096` (4 GB)
  - `BROWSER_OXIDE_HEAP_INITIAL_MB` — default `1024` (1 GB)

  Unparseable or zero values fall back to the defaults with a warning rather
  than failing; an initial above the ceiling is clamped, since V8 rejects that
  pairing. Both are per-**isolate**, so a `PagePool` of N pages can commit up
  to N × the ceiling — see [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md).

### Dependencies
- `deno_core` 0.404 → **0.408** (V8 149.2.0 → 149.4.0), the bump deferred from
  0.1.2.

### Changed
- CI runs `cargo test` with `--nocapture`. Not cosmetic: libtest captures each
  test's output and replays it only on failure, so when a test *aborts* the
  reason dies with it. That is why #37 first surfaced as a bare
  `signal: 6, SIGABRT` with no diagnosis. Any future abort-on-construction
  would otherwise be undiagnosable from CI logs alone.

### Verified
- Canvas fingerprint byte-identical across the V8 bump —
  `examples/canvas_fp_probe.rs` reports `len=17502 fnv1a=5b1d42ee9bdc9713`, the
  same value as 0.1.1 and 0.1.2.
- Real-site regression vs `main`, 15 open sites, both engine paths: zero
  regressions; the warm-reuse fix from 0.1.2 still holds (pool 11/15 → 12/15).
- Full CI matrix green on ubuntu (stable/beta/nightly), macOS and Windows —
  including the debug jobs that previously aborted.

## [0.1.2]

> Fixes an unbounded V8 heap leak in `PagePool` warm reuse that was also silently
> corrupting render output — two real sites returned 9-byte bodies on the second
> page through the pool. Adds `Page::reset_for_reuse()`, refreshes the dependency
> tree, and clears two RUSTSEC advisories.

### Fixed
- **`PagePool` / warm reuse leaked V8 heap without bound**
  ([#33](https://github.com/yfedoseev/browser_oxide/issues/33)). Reusing a
  `Page` across navigations grew V8's live (non-collectable) heap by ~10 MB
  per page, eventually OOMing long batches. Every one of the engine's reapers
  was wired only to `Page::drop`, which a pool by definition never reaches,
  and the bootstrap JS keeps several registries scoped to the `JsRuntime`
  rather than to the document. Now reaped on reuse:
  - all registered event listeners (`__cancelAllListeners()` in
    `event_bootstrap.js`) — `window`-bound listeners were keyed against the
    one object that outlives every navigation, so their closures pinned the
    previous page's entire object graph, and `_nodeListeners` was a strong
    `Map` that was never pruned at all;
  - the DOM node-wrapper cache, scroll state, `MutationObserver` registry,
    and iframe/frame registries (`__resetDomRegistries()`);
  - custom-element definitions (`__resetCustomElements()`);
  - globals the page hung off `window` (`__resetPageGlobals()`), diffed
    against a baseline the engine marks before any page script runs.
- **Warm reuse misfired the previous page's handlers on the new document.**
  `_nodeListeners` and the node-wrapper cache are keyed by `nodeId`, and node
  IDs restart at zero when `replace_dom` swaps the document — so the old
  page's listener for node 42 fired on the new page's node 42, and the new
  page's node could be handed the old page's wrapper (with its expandos).
  Fixed by the same reset.
- **Custom elements could not be re-defined across a warm navigation.**
  `customElements.define()` for a name the *previous* page had registered was
  a silent no-op, so the new page's class never upgraded.
- `Page::navigate_warm` left `__keepLongTimersRefed` set after a challenge
  page, pinning long timers on every subsequent navigation of that `Page`.
- **The CDP protocol server leaked the same way.** `Page.navigate` swaps the
  document with `reload_html` on a `Page` the session keeps alive for its
  whole lifetime, so it accumulated the previous document's state for as long
  as a client stayed connected. It now resets between documents.
- Page-assigned `on*` handlers (`window.onscroll = …`, `document.onclick = …`)
  survived reuse. These already exist as own properties at bootstrap, so a
  key-set diff cannot see the assignment; handler *values* are now snapshotted
  at baseline and restored, which clears page assignments while preserving the
  engine's own `window.onerror` instrumentation.

### Added
- `Page::reset_for_reuse()` — public, bundles every cross-navigation reaper
  (timers, listeners, DOM registries, custom elements, page globals, orphan
  Workers, child iframe isolates). Consumers that hand-roll page reuse — e.g.
  calling `Page::reload_html` on a `Page` they keep alive — should call this
  between documents; `PagePool`, `Page::navigate_warm` and the CDP server
  already do.
- `Page::v8_heap_used_bytes()` and `Page::collect_garbage()` (also on
  `BrowserJsRuntime`) — lets pool operators verify heap health directly.
  Sample after each navigation; a healthy pool stays flat.

### Removed
- Dead `_listeners` registry in `event_bootstrap.js` (declared, never read).

### Dependencies
Closes [#32](https://github.com/yfedoseev/browser_oxide/issues/32) and
supersedes the open Dependabot PRs
([#22](https://github.com/yfedoseev/browser_oxide/pull/22)–[#31](https://github.com/yfedoseev/browser_oxide/pull/31)),
whose commits are cherry-picked here with authorship preserved.

- `deno_core` 0.403 → **0.404**. 0.408 was tried and reverted: it builds and
  passes the full suite in release, but **aborts (SIGABRT) during V8 isolate
  construction in debug builds on Linux** — `basic_js_execution`, which only
  builds a runtime and evaluates `1 + 2`, dies before printing a result. The
  bump needs a debug repro before it can land.
- `taffy` 0.8 → **0.12** (adds safe-alignment keywords).
- `skia-safe` 0.97 → **0.99**, `tokio-tungstenite` 0.27 → **0.30**,
  `webpki-root-certs` 0.26 → **1.0**, `brotli` 7 → **8**, `base64` 0.22 →
  **0.23**, `glow` 0.17 → **0.18** (behind the `webgl-render` feature).
- **`png` deliberately held at 0.17.** 0.18 merges `FilterType` +
  `AdaptiveFilterType` into one `Filter` enum, and while `Compression::Balanced`
  does map back to the same flate2 level, `Filter::Adaptive` is *not*
  equivalent to the `Paeth` + adaptive pair the canvas encoder uses. Measured
  on the standard FingerprintJS canvas sequence, 0.18 emits a 9,646-byte data
  URL where 0.17 emits 17,502 — i.e. a different canvas fingerprint for every
  page. Added `examples/canvas_fp_probe.rs` so this is checkable in one command
  before any future bump.

On [#32](https://github.com/yfedoseev/browser_oxide/issues/32): the reported
`deno_error` conflict is an artifact of how `cargo-outdated` probes. It
synthesizes a manifest requiring the latest of *everything simultaneously*,
which pairs `deno_core` 0.409 (whose own manifest pins `deno_error` **=0.7.1**)
against `deno_error` 0.7.3 — a combination that cannot resolve upstream and
does not exist in this workspace. It will keep recurring in the monthly
`outdated` workflow until `deno_core` catches up with `deno_error`.
- `sha1` and `sha2` 0.10 → **0.11**. These must move together: `sha2` 0.11
  pulls `digest` 0.11, which makes the in-scope `Digest` trait incompatible
  with a `sha1` still on `digest` 0.10.
- `adblock` 0.12 → **0.13** (optional `blocker` feature). Required an API port
  — `Engine::from_filter_set` → `new_with_filter_set`, `Request::new` gained a
  fourth argument, `BlockerResult.matched` → `should_block()`. Ported by
  [@Ran-Mewo](https://github.com/Ran-Mewo) in the SilvR-AI fork; adopted here
  with thanks. The `deny.toml` MPL-2.0 exception is name-based and still
  applies.
- `chrono` 0.4.44 → 0.4.45, `http2` 0.5.17 → 0.5.19, plus `cargo update` across
  the tree for all remaining semver-compatible upgrades.

### Security
Two advisories in the dependency tree are resolved by the `cargo update` above.
Neither is reachable through a public `browser_oxide` API, but both are worth
noting for anyone auditing the tree:

- **`quinn-proto` 0.11.14 → 0.11.16** — [RUSTSEC-2026-0185], remote memory
  exhaustion via unbounded out-of-order stream reassembly. This one sits in the
  HTTP/3 path, so it is reachable from a hostile server on an h3 connection.
- **`crossbeam-epoch` 0.9.18 → 0.9.20** — [RUSTSEC-2026-0204], invalid pointer
  dereference in the `fmt::Pointer` impl for `Atomic`/`Shared`.
- `anyhow` 1.0.102 → 1.0.104 also clears [RUSTSEC-2026-0190] (unsoundness in
  `Error::downcast_mut()`).

`deny.toml`: added documented ignores for [RUSTSEC-2026-0206] (`rustybuzz`) and
[RUSTSEC-2026-0192] (`ttf-parser`) — both *unmaintained* notices rather than
vulnerabilities, on the direct text-shaping stack, with no maintained pure-Rust
replacement. Dropped the now-stale `adler` ignore, which the `deno_core` bump
resolved.

[RUSTSEC-2026-0185]: https://rustsec.org/advisories/RUSTSEC-2026-0185
[RUSTSEC-2026-0204]: https://rustsec.org/advisories/RUSTSEC-2026-0204
[RUSTSEC-2026-0190]: https://rustsec.org/advisories/RUSTSEC-2026-0190
[RUSTSEC-2026-0206]: https://rustsec.org/advisories/RUSTSEC-2026-0206
[RUSTSEC-2026-0192]: https://rustsec.org/advisories/RUSTSEC-2026-0192
- CI actions: `actions/checkout` 4 → 6, `actions/upload-artifact` 4 → 7,
  `codecov/codecov-action` 4 → 7, `taiki-e/install-action` 2.49.40 → 2.81.11,
  `github/codeql-action` 4.36.0 → 4.36.2 (all SHA-pinned).

## [0.1.0] — 2026-06-13

> First open-source release of BrowserOxide — a from-scratch stealth headless
> browser engine in Rust: own HTTP/1+2+3 + BoringSSL TLS stack, V8 via
> deno_core, from-scratch CSS/DOM/layout/canvas, configurable browser-identity
> profiles, and a CDP-compatible debugging surface. Dual-licensed MIT OR Apache-2.0.

### Added
- From-scratch browser engine: HTML parser, arena-allocated DOM + Shadow DOM +
  iframes, CSS parser/selectors/values/cascade, layout, and Canvas 2D / WebGL
  rendering — no Chromium, no fork.
- Stealth networking stack: HTTP/1, HTTP/2, and HTTP/3 with Chrome-identical
  TLS ClientHello + HTTP/2 fingerprint via boring2 (Cloudflare BoringSSL fork).
- Native (not injected) browser fingerprint via configurable stealth profiles
  (Chrome 148 / Firefox 135 / Safari 18 desktop + mobile presets), loadable
  from YAML/JSON.
- JavaScript runtime on V8 (deno_core 0.403) with Web-platform APIs, workers,
  and an event loop.
- `ChallengeSolver` trait + `Page::navigate_with_solvers` hook for embedders;
  no per-vendor bypass code ships in the public crate (see `SCOPE.md`).
- Python bindings (PyO3), published to PyPI as `browser-oxide`.
- MCP server (`browser_oxide_mcp`) for AI assistants.
- CDP-compatible debugging/automation surface (Puppeteer/Playwright drop-in).

### Performance
- Single-process architecture: ~60–135 MB peak RSS per page vs a headless-Chrome
  process tree's 1–2 GB — roughly 15× lighter (see [`docs/MEMORY.md`](docs/MEMORY.md)).
- Warm `PagePool` amortizes V8 isolate + snapshot setup across navigations.

### Notes
- Anti-bot corpus: routed 118/126 commercially-protected sites to a real render
  in a same-machine, same-IP cleanroom run, with zero per-vendor bypass code
  (see [`docs/BENCHMARK.md`](docs/BENCHMARK.md)).
- **Python wheels ship for macOS (Apple Silicon + Intel) and Windows.** The Linux
  wheel is deferred to 0.1.1: the prebuilt V8 uses a local-exec TLS model that
  can't link into a `-shared` CPython extension, and a from-source rebuild isn't
  possible from the crates.io `v8` tarball. The Linux package will land via a
  sidecar (engine binary + thin Python client). The Rust crate and the MCP server
  are unaffected and support Linux, macOS, and Windows.

[Unreleased]: https://github.com/yfedoseev/browser_oxide/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/yfedoseev/browser_oxide/releases/tag/v0.1.0
