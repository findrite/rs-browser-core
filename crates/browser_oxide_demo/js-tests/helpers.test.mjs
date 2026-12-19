// Unit tests for the demo tabs' pure helpers (node --test).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const load = (name) => require(join(here, '../static', name))._internals;
const core = load('core.js');
const fetchTab = load('fetch.js');
const domTab = load('dom.js');
const queryTab = load('query.js');

test('sizes, times and counts are formatted for reading', () => {
  assert.equal(core.formatBytes(0), '0 B');
  assert.equal(core.formatBytes(1023), '1023 B');
  assert.equal(core.formatBytes(1536), '1.5 KB');
  assert.equal(core.formatBytes(32 * 1024 * 1024), '32 MB');
  assert.equal(core.formatBytes(-1), '');
  assert.equal(core.formatMs(0.416), '0.42 ms');
  assert.equal(core.formatMs(38.4), '38 ms');
  assert.equal(core.formatMs(2400), '2.4 s');
  assert.equal(core.formatCount(1234567), '1,234,567');
  assert.equal(core.formatCount(12), '12');
});

test('a node is labelled by its kind', () => {
  assert.equal(
    core.nodeLabel({ kind: 'element', tag: 'a', attrs: [['href', '/x'], ['class', 'y z']] }),
    '<a href="/x" class="y z">'
  );
  assert.equal(core.nodeLabel({ kind: 'element', tag: 'br', attrs: [] }), '<br>');
  assert.equal(core.nodeLabel({ kind: 'text', text: '  two\n  lines ' }), '"two lines"');
  assert.equal(core.nodeLabel({ kind: 'text', text: ' \n ' }), '(white space)');
  assert.equal(core.nodeLabel({ kind: 'comment', text: ' note ' }), '<!-- note -->');
  assert.equal(core.nodeLabel({ kind: 'doctype', tag: 'html' }), '<!DOCTYPE html>');
  assert.equal(core.nodeLabel({ kind: 'shadow_root' }), '#shadow-root');
  assert.equal(core.nodeLabel(null), '');
});

test('an API error becomes one readable message', () => {
  assert.equal(core.errorMessage({ error: { kind: 'x', message: 'Nope.' } }), 'Nope.');
  assert.equal(core.errorMessage(new Error('boom')), 'boom');
  assert.equal(core.errorMessage(null), 'Something went wrong.');
});

test('the robots.txt decision is put in words', () => {
  assert.equal(core.robotsText({ source: 'missing', allowed: true }), 'The site has no robots.txt: allowed.');
  assert.equal(core.robotsText({ source: 'rules', allowed: true, crawl_delay_ms: 2000 }), 'Allowed by robots.txt. Crawl-delay 2.0 s.');
  assert.equal(core.robotsText({ source: 'rules', allowed: false }), 'Disallowed by robots.txt.');
  assert.equal(core.robotsText({ source: 'unreachable', allowed: false }), 'robots.txt could not be read: not allowed.');
  assert.equal(core.robotsText({ source: 'not_checked', allowed: true }), 'Not checked (turned off by policy).');
});

const fetched = {
  status: 200, http_version: 'HTTP/2.0', requested_url: 'https://a.test/x', final_url: 'https://a.test/y',
  redirects: [{ from: 'https://a.test/x', to: 'https://a.test/y', status: 301 }],
  robots: { source: 'missing', allowed: true }, user_agent: 'FindriteDocumentEngine/0.1.3',
  content_type: 'text/html', body_bytes: 2048, waited_ms: 0, elapsed_ms: 120,
};

test('the request table lists redirects and what was sent', () => {
  const rows = fetchTab.fetchRows(fetched);
  const get = (name) => rows.find((r) => r[0] === name)?.[1];
  assert.equal(get('Status'), '200 (HTTP/2.0)');
  assert.equal(get('Answered by'), 'https://a.test/y');
  assert.equal(get('Redirect 1'), '301 → https://a.test/y');
  assert.equal(get('User agent sent'), 'FindriteDocumentEngine/0.1.3');
  assert.equal(get('Body'), '2.0 KB');
  assert.equal(get('Network time'), '120 ms');

  const direct = fetchTab.fetchRows({ ...fetched, final_url: fetched.requested_url, redirects: [] });
  assert.equal(direct.find((r) => r[0] === 'Answered by'), undefined);

  assert.deepEqual(fetchTab.fetchRows(null), [['Source', 'Pasted or uploaded HTML (no request was made)']]);
});

test('the document table reports the snapshot as given', () => {
  const rows = fetchTab.docRows({
    backend: 'static', encoding: 'UTF-8', parse_ms: 1.234, snapshot_ms: 0.5, root_fingerprint: 'abc', snapshot_version: '0.1',
    stats: { nodes: 1500, elements: 700, text_nodes: 780, text_chars: 12000, comments: 20, max_depth: 14, truncated: true },
  });
  const get = (name) => rows.find((r) => r[0] === name)?.[1];
  assert.equal(get('Backend'), 'Level 1: static parser (no scripts run)');
  assert.equal(get('Nodes'), '1,500 (truncated at the node limit)');
  assert.equal(get('Text nodes'), '780 (12,000 characters)');
  assert.equal(get('Deepest nesting'), '14');
  assert.equal(get('Parse time'), '1.23 ms');
  assert.deepEqual(fetchTab.docRows(null), []);
});

test('tag bars are scaled to the most frequent tag', () => {
  const tags = fetchTab.topTags({ tags: [['div', 200], ['a', 50], ['p', 1]] }, 2);
  assert.deepEqual(tags, [
    { name: 'div', count: 200, percent: 100 },
    { name: 'a', count: 50, percent: 25 },
  ]);
  assert.equal(fetchTab.topTags({ tags: [['div', 1000], ['p', 1]] }, 5)[1].percent, 1);
  assert.deepEqual(fetchTab.topTags({}, 5), []);
});

test('the source note says when the preview is cut', () => {
  assert.equal(fetchTab.sourceNote(500, 20000), '500 characters');
  assert.equal(fetchTab.sourceNote(50000, 20000), 'first 20,000 of 50,000 characters');
});

test('node details and paging notes', () => {
  const rows = domTab.nodeRows({
    node: { kind: 'shadow_root', path: '', id: 'n1', child_count: 2 }, fingerprint: 'f', depth: 0, descendants: 1234,
  });
  const get = (name) => rows.find((r) => r[0] === name)?.[1];
  assert.equal(get('Kind'), 'shadow root');
  assert.equal(get('Path'), '(document)');
  assert.equal(get('Descendants'), '1,234');
  assert.deepEqual(domTab.nodeRows(null), []);

  assert.equal(domTab.lengthNote(0, ''), 'empty');
  assert.equal(domTab.lengthNote(5, 'hello'), '5 characters');
  // The server appends one ellipsis character to a shortened block.
  assert.equal(domTab.lengthNote(30000, 'x'.repeat(20000) + '…'), 'first 20,000 of 30,000 characters');

  assert.equal(domTab.remaining(1200, 0, 500), 700);
  assert.equal(domTab.remaining(1200, 1000, 200), 0);
});

test('the query summary counts matches and says when the list is cut', () => {
  assert.equal(queryTab.summary({ selector: 'p', count: 0, listed: 0, elapsed_ms: 0.2 }), 'Nothing matches "p" (0.20 ms).');
  assert.equal(queryTab.summary({ selector: 'p', count: 1, listed: 1, elapsed_ms: 0.2 }), '1 element matches "p" (0.20 ms).');
  assert.equal(
    queryTab.summary({ selector: 'a', count: 1200, listed: 500, elapsed_ms: 12 }),
    '1,200 elements match "a"; the first 500 are listed (12 ms).'
  );
  assert.ok(queryTab.EXAMPLES.length >= 5);
});

const extract = load('extract.js');

test('extraction helpers put the library answers into words', () => {
  assert.equal(extract.plural(1, 'link'), '1 link');
  assert.equal(extract.plural(2500, 'link'), '2,500 links');
  assert.equal(extract.plural(0, 'audio or video element', 'audio or video elements'), '0 audio or video elements');
  assert.equal(extract.percent(0.456), '46%');
  assert.equal(extract.percent('x'), '');
  assert.equal(extract.linkKindText('script'), 'Script (not followed)');
  assert.equal(extract.linkKindText('new_kind'), 'new_kind');
  assert.equal(extract.labelSourceText(null), 'none');
  assert.equal(extract.labelSourceText('label_for'), '<label for>');
  assert.equal(extract.altStateText('missing'), 'No alt attribute');
  assert.equal(extract.purposeText('layout'), 'Layout table (role says so)');
  assert.match(extract.methodText('density'), /Estimated/);
});

test('a URL reference shows the resolved address, or the text as written', () => {
  assert.equal(extract.urlText(null), '');
  assert.equal(extract.urlText({ raw: '/a', resolved: 'https://x.test/a' }), 'https://x.test/a');
  assert.equal(extract.urlText({ raw: 'javascript:x()', resolved: null }), 'javascript:x()');
  assert.equal(extract.urlText({ raw: 'data:abc', resolved: null, cut: true }), 'data:abc…');
});

test('every extraction tab has a status line built from the server counts', () => {
  const s = extract.summaries;
  assert.deepEqual(Object.keys(s).sort(), [...extract.NAMES].sort());
  assert.equal(
    s.text({ all: { words: 120, lines: 9 }, main: { content: { words: 80 } }, all_ms: 1, main_ms: 2 }),
    '120 words of readable text in 9 lines; main content is 80 words (3.00 ms).');
  assert.equal(s.outline({ count: 0, elapsed_ms: 0.5 }), 'The document has no headings (0.50 ms).');
  assert.equal(
    s.outline({ count: 3, h1_count: 1, jump_count: 1, empty_count: 0, listed: 3, elapsed_ms: 0.5 }),
    '3 headings, 1 level 1 heading, 1 skipped level (0.50 ms).');
  assert.equal(
    s.links({ count: 1500, unnamed_count: 2, nofollow_count: 0, listed: 1000, elapsed_ms: 12 }),
    '1,500 links, 2 without a name; the first 1,000 are listed (12 ms).');
  assert.equal(
    s.media({ image_count: 2, alt_missing: 1, av_count: 0, frame_count: 1, svg_count: 0, elapsed_ms: 1 }),
    '2 images, 1 without an alt attribute, 0 audio or video elements, 1 embedded frame, 0 inline drawings (1.00 ms).');
  assert.equal(s.tables({ count: 0, elapsed_ms: 1 }), 'The document has no tables (1.00 ms).');
  assert.equal(
    s.lists({ list_count: 2, item_count: 3, max_depth: 2, listed: 1, top_level_count: 1, elapsed_ms: 1 }),
    '2 lists with 3 items, nested up to 2 levels (1.00 ms).');
  assert.equal(
    s.forms({ form_count: 1, control_count: 5, unlabelled_count: 0, placeholder_only_count: 1, redacted_count: 2, elapsed_ms: 1 }),
    '1 form, 5 controls, 1 labelled only by a placeholder, 2 values withheld (1.00 ms).');
  assert.equal(s.forms({ control_count: 0, elapsed_ms: 1 }), 'The document has no form controls (1.00 ms).');
  assert.equal(
    s.metadata({ metadata: { meta: [1, 2] }, json_ld: [1], elapsed_ms: 1 }),
    '2 meta tags, 1 structured data block (1.00 ms).');
});
