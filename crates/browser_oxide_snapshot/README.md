# browser_oxide_snapshot

A backend-neutral snapshot of a web document: a flat node arena that every
processing level (static parse, engine, Chromium, vision) can produce and every
extractor can read.

It compiles the engine's own HTML parser, DOM arena, CSS parser and selector
matcher directly from `crates/browser_oxide/src` (via `#[path]` modules), so it
shares their behaviour without linking V8, Skia or BoringSSL. `cargo tree -p
browser_oxide_snapshot` contains none of them.

## What a snapshot holds

- **Nodes** in document order, each with kind, name, attributes, text, parent
  and child links.
- **Stable ids**: `n` + the FNV-1a-64 hash of the node's path. The same
  document gives the same ids on every run and every backend.
- **Source paths** such as `/html[1]/body[1]/main[1]/p[2]`. Paths longer than
  2,048 characters are anchored to an ancestor id (`#n<id>/div[1]`).
- **Subtree fingerprints**, computed bottom-up, for change detection.
- **Optional boxes** (`BBox`) tagged with the backend that measured them. The
  static backend never fills them in.

## Use

```rust
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

let snap = snapshot_from_html("<main><p>Hello</p></main>", None, &SnapshotOptions::default());
for index in snap.query_all("main p")? {
    if let Some(node) = snap.node(index) {
        println!("{} {}", node.path, snap.text_content(index));
    }
}
```

`SnapshotOptions::max_nodes` (default 500,000) bounds memory. A larger document
stops at the limit and the snapshot is marked `truncated`.

## Known limits

- **Deeply nested markup is slow to parse.** html5ever's tree builder is
  quadratic in nesting depth: about 1.3 s for 2,000 nested elements and 9 s for
  5,000 in a debug build. Callers that parse untrusted pages at scale should
  run the parse under a time limit. The snapshot step itself is linear.
- Scripts are not run. Content that a page builds with JavaScript is absent;
  that is the job of the engine and Chromium backends.
- Doc tests are disabled for this crate because the shared engine sources carry
  examples that name the `browser_oxide` crate.

## Tests

```sh
cargo test -p browser_oxide_snapshot
```
