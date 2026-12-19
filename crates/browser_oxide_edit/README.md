# browser_oxide_edit

Typed edits, safe HTML output and Markdown rendering for a `DomSnapshot`.
No JavaScript engine, no network. The input snapshot is never changed.

## Typed edits

```rust
use browser_oxide_edit::{apply, ChangeSet, Op, Operation, Target};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};

let snapshot = snapshot_from_html(
    r#"<html><body><img src="cat.png"></body></html>"#,
    Some("https://example.com/"),
    &SnapshotOptions::default(),
);
let img = snapshot.query_first("img").unwrap().unwrap();
let node = snapshot.node(img).unwrap();

let result = apply(
    &snapshot,
    &ChangeSet {
        // Optional: refuse everything if the document is not this one.
        base_fingerprint: Some(snapshot.nodes[0].fingerprint.clone()),
        operations: vec![Operation {
            target: Target { id: node.id.clone(), fingerprint: Some(node.fingerprint.clone()) },
            op: Op::SetAlt { text: "A cat".into() },
        }],
    },
);
assert!(result.refused.is_empty());
assert!(result.all_verified());
// result.html is the edited document; result.snapshot is a fresh parse of it.
```

Operations (`op.kind` on the wire): `set_attribute {name, value}`,
`remove_attribute {name}`, `set_text {text}`, `remove_node`,
`set_alt {text}`, `set_lang {lang}`, `set_title {text}`.

Operations run in order on a working copy. Each one is either applied or
refused on its own; a refusal changes nothing and does not stop the others.
The result is then serialised, **parsed again**, and every applied operation
is looked up in that fresh parse. `verified[i].ok` is `false` when the HTML
parser moved or changed what was written (for example text set directly on
a `<table>`, which the parser moves in front of the table). An operation is
never reported as verified without that read.

`apply_with` takes the `SnapshotOptions` used for the fresh parse.

### What is refused, and why

| `reason_code` | When |
|---|---|
| `stale` | `base_fingerprint` is given and is not the document's. Every operation is refused. |
| `unknown_target` | No node has the target id. |
| `fingerprint_mismatch` | The target's fingerprint is given and differs from the node's in the input snapshot. |
| `target_removed` | An earlier operation of the same change set removed the target or an ancestor. |
| `wrong_target` | The operation does not fit the node: attributes on a non-element, `set_alt` on anything but `img`, `area`, `input type=image`, text on a void element or a comment. |
| `invalid_attribute_name` | The name is not letters, digits, `_ - . :` starting with a letter or `_`. |
| `event_handler` | The attribute name starts with `on`: it would run script. |
| `unsafe_attribute` | `srcdoc`, `http-equiv`, `sandbox`, `allow`, `nonce`, `integrity`; `content` on a `meta http-equiv`; a `style` value with `url(`, `expression(`, `@import`, `image-set(`, a backslash or a comment. |
| `unsafe_url` | `href`, `src`, `action`, `formaction`, `poster`, `data`, `cite`, `background`, `srcset`, `xlink:href`, `ping` (and a few rarer ones) with a scheme other than `http`, `https`, `mailto`, `tel`. Relative references and `#fragment` are fine. The scheme is read as a browser reads it: surrounding control characters and spaces and any tab or newline are removed first, and case is ignored, so `java\tscript:` is refused. |
| `protected_node` | Removing the document, the doctype, `html`, `head` or `body`; replacing the content of `html` or `head` with text. |
| `raw_text_element` | `set_text` on `iframe`, `noscript`, `template`, `xmp`, `noembed`, `noframes`, `plaintext` (their text is not escaped when written). |
| `inside_script_or_style` | Any edit to a `script` or `style` element or inside one (SVG ones too). The one exception: the element can be removed whole. |
| `not_serialised` | The target is in a shadow root, which is not written out. |
| `invalid_lang` | The language is not a well-formed tag such as `en` or `pt-BR`. |
| `invalid_value` | The value holds a NUL character. |

Removing an attribute that is not there is applied as a no-op, and removing
an `on*` attribute is allowed.

### Limits

- Edits are made to the **parsed document**, and the result is a fresh
  serialisation of it. The original source's formatting is not preserved:
  attribute quoting, entity spelling, omitted tags and white space inside
  tags come out normalised. Text and structure are kept.
- Node ids are derived from paths. In `result.snapshot`, nodes that come
  after a removed sibling have different ids than in the input.
- `\r\n` and `\r` in written text become `\n`, as the parser would read them.
- Shadow roots are not serialised by the snapshot crate, so a document with
  shadow content loses it in `result.html`.
- A snapshot marked `truncated` is missing its tail, and so is the result.
- `set_text` with empty text on a text node removes the node.
- The checks stop unsafe values being *written*. They do not clean what the
  document already holds; use `sanitize_html` for that.

## Safe HTML

```rust
use browser_oxide_edit::{sanitize_html, SanitizeOptions};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};
let snapshot = snapshot_from_html("<p onclick=x()>hi</p>", None, &SnapshotOptions::default());
let clean = sanitize_html(&snapshot, DomSnapshot::ROOT, &SanitizeOptions::default());
// clean.html: "<p>hi</p>"; clean.removed: [{ what: "event handler attribute", count: 1 }]
```

An allow-list writer; the output is a fragment.

- **Kept:** headings, paragraphs, sections and landmarks, lists, tables,
  figures, quotes, `pre`, text-level elements, `a`, `img`, `details`.
- **Left out with their content:** `script`, `style`, `iframe`, `object`,
  `embed`, `noscript`, `template`, `head` and everything in it, form
  controls, `canvas`, `audio`, `video`, `dialog`, SVG, MathML, shadow roots,
  comments, and (unless `drop_hidden` is off) elements marked `hidden` or
  with an inline `display:none`/`visibility:hidden`.
- **Unwrapped (content kept):** every other element, including `form`.
- **Attributes:** only `title`, `lang`, `dir`, and per element `href`,
  `src`, `alt`, `width`, `height`, `cite`, `datetime`, `colspan`,
  `rowspan`, `span`, `scope`, `start`, `reversed`, `type`, `value`, `open`.
  No `on*`, `style`, `id` or `class`.
- **Addresses:** resolved against the document base, then kept only on
  `http`, `https`, `mailto`, `tel` for links and `http`, `https` for images
  and citations. With no base, a relative reference stays relative. An
  image without a safe address is left out; a link without one keeps its text.
- Links get `rel="noopener noreferrer nofollow"`.

`removed` counts what was left out, by kind.

The output is safe to place in an HTML body. It is not a rendering of the
page: styles are gone, so it will not look like the original.

## Markdown

```rust
use browser_oxide_edit::{to_markdown, MarkdownOptions};
use browser_oxide_snapshot::{snapshot_from_html, DomSnapshot, SnapshotOptions};
let snapshot = snapshot_from_html("<h1>Hi</h1>", None, &SnapshotOptions::default());
let text = to_markdown(&snapshot, DomSnapshot::ROOT, &MarkdownOptions::default());
// "# Hi\n"
```

Headings, paragraphs, emphasis, strong, strike-through, inline code, fenced
`pre` blocks (the fence is longer than any backtick run inside), block
quotes, nested lists (with `start`), links, images, rules, `<br>`, and
tables as pipe tables with the first row as the header. A table with
`colspan`/`rowspan` or a table inside it is written as lines of text.

Page text is escaped: backslash, backtick, `*`, `_`, `[`, `]`, `#`, `|`, `~` and `>` get a backslash, `<` and `&`
become entities, and a line that would start a list, a rule or a heading
underline is guarded. Links and images are written only for addresses that
resolve to `http`, `https`, `mailto` or `tel` (images: `http`, `https`);
otherwise only the text or alternative text is written.

`main_content_only` renders the node that
`browser_oxide_extract::extract_main_content` picks, when it picks one.

Limits: nesting deeper than 150 elements is written as plain text from
there down; `li value`, definition-list structure and table alignment are
not carried; code blocks have no language label. The "not shown" rule is
the same as `browser_oxide_extract::visible_text` (repeated here because
that rule is private to the extract crate): style sheets and scripts are
not consulted.
