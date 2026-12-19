// Unit tests for the pure helpers of analyze.js (node --test).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const a = require(join(here, '../static/analyze.js'))._internals;

test('outcomes, severities, standards and evidence are put in words', () => {
  assert.equal(a.outcomeText('needs_review'), 'Needs review');
  assert.equal(a.outcomeText('odd'), 'odd');
  assert.equal(a.severityText('critical'), 'Critical');
  assert.equal(
    a.standardsText([
      { standard: 'WCAG 2.2', clause: '1.1.1', relation: 'requirement' },
      { standard: 'WCAG 2.2', clause: '4.1.1', relation: 'impact' },
    ]),
    'WCAG 2.2 1.1.1; WCAG 2.2 4.1.1 (impact)'
  );
  assert.equal(a.standardsText(undefined), '');
  assert.equal(a.evidenceText([{ name: 'src', value: '/a.png' }, { name: 'alt', value: '' }]), 'src: /a.png; alt: ');
});

test('an attribute change never shows a withheld value', () => {
  assert.equal(a.attrChangeText({ name: 'alt', old: null, new: 'A cat' }), 'alt: added "A cat"');
  assert.equal(a.attrChangeText({ name: 'class', old: 'a', new: null }), 'class: removed (was "a")');
  assert.equal(a.attrChangeText({ name: 'href', old: '/a', new: '/b' }), 'href: "/a" → "/b"');
  const hidden = a.attrChangeText({ name: 'value', old: 'hunter2', new: 'other', redacted: true });
  assert.equal(hidden, 'value: changed (value withheld)');
  assert.ok(!hidden.includes('hunter2'));
  assert.equal(a.changeKindText('attrs_changed'), 'Attributes changed');
});

test('crawl outcomes and stop reasons are put in words', () => {
  assert.equal(a.crawlOutcomeText({ type: 'fetched' }), 'Fetched');
  assert.equal(a.crawlOutcomeText({ type: 'duplicate', of: 'https://x/a' }), 'Same content as https://x/a');
  assert.equal(a.crawlOutcomeText({ type: 'failed', kind: 'timeout', message: 'no answer' }), 'Failed: no answer');
  assert.equal(a.crawlOutcomeText({ type: 'skipped_robots' }), 'Not allowed by robots.txt');
  assert.equal(a.crawlOutcomeText(null), '');
  assert.equal(a.stoppedText('max_pages'), 'It reached the page limit.');
  assert.equal(a.sourceText('rel_anchor'), 'rel attribute on the link');
});

test('an operation is built in the shape the library reads', () => {
  assert.deepEqual(a.buildOperation('set_alt', ' n1 ', '', 'A cat'), {
    operation: { target: { id: 'n1' }, op: { kind: 'set_alt', text: 'A cat' } },
  });
  assert.deepEqual(a.buildOperation('set_attribute', 'n1', ' title ', 'x').operation.op,
    { kind: 'set_attribute', name: 'title', value: 'x' });
  assert.deepEqual(a.buildOperation('remove_attribute', 'n1', 'hidden', 'ignored').operation.op,
    { kind: 'remove_attribute', name: 'hidden' });
  assert.deepEqual(a.buildOperation('remove_node', 'n1').operation.op, { kind: 'remove_node' });
  assert.deepEqual(a.buildOperation('set_lang', 'n1', '', 'pt-BR').operation.op, { kind: 'set_lang', lang: 'pt-BR' });
  assert.deepEqual(a.buildOperation('set_text', 'n1', '', '').operation.op, { kind: 'set_text', text: '' });
  // Missing pieces are said, not sent.
  assert.ok(a.buildOperation('set_alt', '  ', '', 'x').error);
  assert.ok(a.buildOperation('set_attribute', 'n1', '', 'x').error);
  assert.ok(a.buildOperation('explode', 'n1').error);
  // The value is passed on as typed: judging it is the library's job.
  assert.equal(a.buildOperation('set_attribute', 'n1', 'href', 'javascript:x').operation.op.value, 'javascript:x');
});

test('the form shows the fields an operation needs', () => {
  assert.deepEqual(a.opFields('remove_node'), { name: false, value: null });
  assert.equal(a.opFields('set_attribute').name, true);
  assert.equal(a.opFields('set_title').value, 'Page title');
  assert.deepEqual(a.opFields('nope'), { name: false, value: null });
  assert.equal(
    a.operationText({ target: { id: 'n9' }, op: { kind: 'set_alt', text: 'A cat' } }),
    'set the alternative text to "A cat" on n9'
  );
  assert.equal(a.operationText({ target: { id: 'n9' }, op: { kind: 'remove_node' } }), 'remove the node on n9');
});

test('a structure node says what the page states', () => {
  assert.equal(a.semanticsText({ kind: 'heading', semantics: { level: 2, levelSource: 'tag' } }), 'level 2');
  assert.equal(
    a.semanticsText({ kind: 'image', semantics: { altText: '', decorative: true } }),
    'alt "" · decorative'
  );
  assert.equal(
    a.semanticsText({ kind: 'link', semantics: {}, props: { tag: 'a', hrefScheme: 'javascript' } }),
    'javascript: address (not copied)'
  );
  assert.equal(
    a.semanticsText({ kind: 'control', semantics: { name: 'User' }, props: { type: 'text' } }),
    'name "User" · text'
  );
  assert.equal(a.semanticsText({ kind: 'paragraph' }), '');
});

test('status lines are built from the server counts', () => {
  assert.equal(
    a.summaries.structure({ node_count: 12, kinds: [['paragraph', 5], ['heading', 1]], reading_order_count: 7, listed: 12, problems: [], elapsed_ms: 1.5 }),
    '12 nodes of 2 kinds, 7 in the reading order (1.50 ms).'
  );
  assert.match(
    a.summaries.structure({ node_count: 5000, kinds: [['text', 5000]], reading_order_count: 9, listed: 2000, problems: ['x'], elapsed_ms: 20 }),
    /the first 2,000 are listed; 1 rule of the format broken/
  );
  assert.equal(
    a.summaries.validate({ rules: new Array(20), summary: { outcomes: { fail: 2, needs_review: 3, pass: 9 } }, listed: 5, findings_total: 5, elapsed_ms: 2 }),
    '20 rules: 2 failed, 3 to review, 9 passed (2.00 ms).'
  );
  assert.equal(
    a.summaries.changes({ changes: { identical: true }, elapsed_ms: 0.5 }),
    'The two documents are identical (0.50 ms).'
  );
  assert.equal(
    a.summaries.changes({ changes: { identical: false, text_changed: false, truncated: false, counts: { added: 0, removed: 0, text_changed: 0, attrs_changed: 1 } }, listed: 1, elapsed_ms: 3 }),
    '1 change: 0 added, 0 removed, 0 text, 1 attributes; the readable text is the same (3.00 ms).'
  );
  assert.equal(
    a.summaries.pagination({ pagination: { next: {}, prev: null, pages: [{}, {}], load_more: [] }, elapsed_ms: 1 }),
    'A next page was found, 2 numbered page links (1.00 ms).'
  );
  assert.equal(
    a.summaries.edit({ applied: [{}], refused: [], all_verified: true, elapsed_ms: 4 }),
    '1 operation applied, 0 refused, all confirmed in a fresh read (4.00 ms).'
  );
  assert.equal(
    a.summaries.edit({ applied: [], refused: [{}], all_verified: true, elapsed_ms: 4 }),
    '0 operations applied, 1 refused (4.00 ms).'
  );
  assert.equal(
    a.summaries.crawl({ report: { stopped: 'completed', totals: { requested: 1, fetched: 1, bytes: 2048, elapsed_ms: 1200 } } }),
    '1 address asked for, 1 page read, 2.0 KB in 1.2 s. Every page in scope was visited.'
  );
  assert.deepEqual(a.NAMES, ['structure', 'validate', 'changes', 'pagination', 'crawl', 'edit', 'export']);
});
