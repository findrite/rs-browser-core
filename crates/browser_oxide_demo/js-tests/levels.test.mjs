import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { _internals: t } = require('../static/levels.js');

test('levels, tiers and outcomes are put in words', () => {
  assert.equal(t.levelText('static'), '1 Static');
  assert.equal(t.levelText('vision'), '4 Vision');
  assert.equal(t.levelText('other'), 'other');
  assert.equal(t.tierText('gb16'), '16 GB');
  assert.equal(t.stepOutcomeText('no_gain'), 'Ran; made no difference');
  assert.equal(t.stepOutcomeText('not_allowed'), 'Not allowed on this device tier');
  assert.equal(t.stepOutcomeText(undefined), '');
});

test('script records are put in words', () => {
  assert.equal(t.scriptOutcomeText({ outcome: 'inlined' }), 'Fetched and run');
  assert.equal(t.scriptOutcomeText({ outcome: 'failed', kind: 'robots_disallowed' }), 'Not fetched: robots disallowed');
  assert.equal(t.scriptOutcomeText({ outcome: 'http_status', status: 404 }), 'The server answered 404');
  assert.equal(t.scriptOutcomeText(null), '');
});

test('the summary counts the levels that ran', () => {
  const d = {
    level: 'chromium', tier: 'gb8', boxes: 1200, doc: { stats: { nodes: 3400 } },
    steps: [{ outcome: 'superseded' }, { outcome: 'unavailable' }, { outcome: 'used' }],
  };
  assert.equal(t.summary(d), 'Read at level 3 Chromium on the 8 GB tier; 2 levels ran, 3,400 nodes, 1,200 boxes.');
  d.steps = [{ outcome: 'used' }]; d.boxes = 0; d.level = 'static';
  assert.equal(t.summary(d), 'Read at level 1 Static on the 8 GB tier; 1 level ran, 3,400 nodes.');
});

test('boxes scale with the shown picture', () => {
  assert.deepEqual(t.scaleBox({ x: 100, y: 50, width: 200, height: 20 }, 1280, 640),
    { left: 50, top: 25, width: 100, height: 10 });
  assert.deepEqual(t.scaleBox({ x: 1, y: 2, width: 3, height: 4 }, 0, 640),
    { left: 1, top: 2, width: 3, height: 4 });
});
