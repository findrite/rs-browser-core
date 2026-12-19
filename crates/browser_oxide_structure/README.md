# browser_oxide_structure

Builds the **Universal Structure document** of a web page from a
`browser_oxide_snapshot::DomSnapshot`.

> **Draft 0.1, for review.** No Universal Structure schema was found in the
> workspace, so this one was drafted from the office `DocumentSnapshot`
> (`office_oxide/src/a11y/model.rs`). Field names, node kinds and the
> schema file may change until the draft is agreed.

```rust
use browser_oxide_snapshot::{snapshot_from_html, SnapshotOptions};
use browser_oxide_structure::{build_structure, StructureOptions};

let snapshot = snapshot_from_html(
    "<main><h1>Title</h1><p>Hello</p></main>",
    Some("https://example.com/"),
    &SnapshotOptions::default(),
);
let document = build_structure(&snapshot, &StructureOptions::default());
assert!(document.check().is_empty());
let json = serde_json::to_string_pretty(&document).unwrap();
```

## Shape

| Field | Meaning |
|---|---|
| `schemaVersion` | `0.1-draft` |
| `engineVersion` | version of this crate |
| `documentId` | stable for a URL; derived from the content when there is none |
| `format` | `html` |
| `source` | `url`, `backend` (`static`, `engine`, `chromium`, `vision`), `frame` |
| `contentHash` | fingerprint of the whole DOM |
| `revision`, `layoutRevision` | `0` and `null` for a fresh read; a host sets them |
| `metadata` | title, language, direction, description, creator, canonical URL, dates |
| `roots` | ids of the root nodes (one: the document) |
| `nodes` | flat list, parents before children, document order |
| `readingOrder` | ids of the nodes that carry content, in source order |
| `coverage` | what this read could not know, in words |

Each node has `id`, `kind`, `source` (`part`, `locator`, `nativeId`,
`nativeIdUnique`, `fingerprint`, `snapshotIndex`), `parent`, `children`,
`text`/`textLength`/`textCut`, `semantics`, `props` and, when a layout
backend measured it, `bbox`.

Node kinds: `document`, `section`, `heading`, `paragraph`, `text`, `list`,
`listItem`, `table`, `tableRow`, `tableCell`, `caption`, `figure`, `image`,
`link`, `blockquote`, `code`, `separator`, `form`, `control`, `media`,
`frame`.

The JSON Schema is `schema/universal-structure-0.1-draft.schema.json`
(also exported as `JSON_SCHEMA`). A test checks that everything the builder
writes is declared there.

## Differences from the office `DocumentSnapshot`

- `source` (URL and backend), `contentHash` in place of `packageHash`, and
  no `parts`: a page is one part.
- `readingOrder` and per-node `bbox` are new.
- `schemaVersion` is a string while the draft is open.
- Node `context` and `capabilities` are left out for now.

## Rules it keeps

- A node id is the id of the DOM snapshot node it was read from, so ids
  agree with every extractor's `Loc`.
- Text belongs to one block: a paragraph's text leaves out its block
  children, and a link inside a sentence is not read a second time.
- `linkTarget` only ever holds an `http`/`https` URL. Other schemes are
  named in `props` (`hrefScheme`, `srcScheme`…) and their content is not
  copied.
- The value of a form control is never copied, and hidden inputs are not
  nodes.
- Hidden parts (`hidden`, inline `display:none`, `script`, `style`,
  `template`, `noscript`, `head`) are left out.

## Limits

- Style sheets are not applied, so hiding by CSS, visual order and
  emphasis are unknown.
- Of ARIA, only `heading`, `img`, `link`, `separator` and the landmark
  roles are read.
- Frames are listed, not read. Microdata and RDFa are not included.
- `UniversalDocument::check` verifies the document's own rules; it is not
  a full JSON Schema validator.
