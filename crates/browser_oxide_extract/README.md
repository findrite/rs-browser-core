# browser_oxide_extract

Content extraction over a `browser_oxide_snapshot::DomSnapshot`. Each
extractor reads the snapshot only, so it gives the same answer for a document
from any backend. Every item carries a `Loc`: the stable id and source path of
the node it came from.

| Function | Returns |
|---|---|
| `visible_text`, `inline_text` | Readable text with line structure kept, or as one line |
| `extract_main_content` | The main content, how it was found, and a confidence |
| `extract_metadata` | Title, language, description, canonical URL, Open Graph, Twitter card, feeds, icons, alternates, all meta tags |
| `extract_json_ld` | JSON-LD blocks, parsed, with their `@type`s |
| `extract_headings` | The heading outline, with skipped levels flagged |
| `extract_links` | Links with resolved address, kind and accessible name |
| `extract_media` | Images (alt state, `srcset`, captions), audio/video, frames, inline SVG |
| `extract_tables` | Tables as a grid with `rowspan`/`colspan` applied |
| `extract_lists` | Lists with nesting and item numbers |
| `extract_forms` | Forms, controls and the label each control is known by |
| `extract_all` | All of the above |

```rust
use browser_oxide_extract::extract_all;
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};

let snapshot = snapshot_from_html(html, Some("https://example.org/page"), &SnapshotOptions::default());
let found = extract_all(&snapshot);
println!("{} links, main content by {:?}", found.links.len(), found.main_content.method);
```

## Sanitising

- Extracted text is plain text with control characters removed.
- Only `http` and `https` references are resolved. `javascript:`, `data:` and
  other schemes are reported as written, classified, and never resolved.
  Long references are cut at 2,048 characters.
- A `<base href>` that is not `http`/`https` is ignored.
- Values of password and hidden form fields are never returned; the control
  is marked `value_redacted`.

## Limits

- JSON-LD blocks over 1 MiB are not parsed; nesting beyond serde_json's depth
  limit is refused.
- A table grid stops at 1,000,000 slots; spans are capped as the HTML standard
  says (1,000 columns, 65,534 rows).
- Lists are followed 32 levels deep.

## What it does not see

- **Styles and scripts.** Text hidden by a style sheet, or added by script, is
  judged from the markup alone. Only the `hidden` attribute and an inline
  `display:none` / `visibility:hidden` are honoured.
- **`<noscript>` content** is left out of text.
- **Microdata and RDFa** are not read yet; JSON-LD is.
- **Main content** is a heuristic. A single `<main>` or `<article>` is
  trusted; otherwise the result comes from text density and carries a
  confidence of at most 0.65.
- An absolute link in a document whose own URL is unknown is reported as
  `external`.

## Tests

```sh
cargo test -p browser_oxide_extract
```
