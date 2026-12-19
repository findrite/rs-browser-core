/**
 * Levels tab (demo UI): read a page through the resource-adaptive pipeline.
 *
 *   GET  /api/levels
 *   POST /api/read {url, level?, geometry?, screenshot?, tier?}
 *   GET  /api/doc/{id}/picture | boxes
 *
 * The server calls `browser_oxide_universal::Pipeline::read` and returns
 * the level it kept, every step it took and why. This file only lays the
 * answer out; it decides nothing.
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/levels.test.mjs).
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory(require('./core.js'), null);
  } else {
    root.levelsTab = factory(root.boCore, root.boUi);
  }
})(typeof self !== 'undefined' ? self : this, function (core, ui) {
  'use strict';

  // ── Pure helpers ──────────────────────────────────────────

  var LEVELS = { static: '1 Static', engine: '2 Engine', chromium: '3 Chromium', vision: '4 Vision' };
  function levelText(level) { return LEVELS[level] || String(level || ''); }

  var TIERS = { gb4: '4 GB', gb8: '8 GB', gb16: '16 GB', gb32: '32 GB' };
  function tierText(tier) { return TIERS[tier] || String(tier || ''); }

  var OUTCOMES = {
    used: 'Its document was kept',
    superseded: 'Ran; a higher level replaced it',
    no_gain: 'Ran; made no difference',
    unavailable: 'Not available here',
    not_allowed: 'Not allowed on this device tier',
    failed: 'Failed',
  };
  function stepOutcomeText(outcome) { return OUTCOMES[outcome] || String(outcome || ''); }

  var SCRIPT_OUTCOMES = {
    inlined: 'Fetched and run',
    skipped_address: 'Skipped: not an http address',
    skipped_limit: 'Skipped: over the script limit',
  };
  function scriptOutcomeText(record) {
    if (!record) return '';
    if (record.outcome === 'failed') return 'Not fetched: ' + (record.kind || '').replace(/_/g, ' ');
    if (record.outcome === 'http_status') return 'The server answered ' + record.status;
    return SCRIPT_OUTCOMES[record.outcome] || String(record.outcome || '');
  }

  /** One sentence for the status line. */
  function summary(d) {
    var ran = (d.steps || []).filter(function (s) {
      return s.outcome === 'used' || s.outcome === 'superseded' || s.outcome === 'no_gain';
    }).length;
    return 'Read at level ' + levelText(d.level) + ' on the ' + tierText(d.tier) + ' tier; ' +
      ran + (ran === 1 ? ' level ran' : ' levels ran') + ', ' +
      core.formatCount(d.doc.stats.nodes) + ' nodes' +
      (d.boxes ? ', ' + core.formatCount(d.boxes) + ' boxes' : '') + '.';
  }

  /** Scale a measured box to a picture shown at `shownWidth` pixels. */
  function scaleBox(box, pageWidth, shownWidth) {
    var k = pageWidth > 0 ? shownWidth / pageWidth : 1;
    return { left: box.x * k, top: box.y * k, width: box.width * k, height: box.height * k };
  }

  var internals = {
    levelText: levelText, tierText: tierText, stepOutcomeText: stepOutcomeText,
    scriptOutcomeText: scriptOutcomeText, summary: summary, scaleBox: scaleBox,
  };
  if (!ui) return { _internals: internals };

  // ── DOM ───────────────────────────────────────────────────

  var h = ui.h, card = ui.card, facts = ui.facts, dataTable = ui.dataTable;
  function $(id) { return document.getElementById(id); }
  function mono(text) { return h('span', 'mono', text); }

  function showMachine() {
    core.api('GET', '/api/levels').then(function (d) {
      core.fillFacts($('levelsMachine'), [
        ['Installed memory', d.installed_memory_gb != null ? d.installed_memory_gb.toFixed(1) + ' GB' : 'not readable'],
        ['Device tier', tierText(d.tier)],
        ['Goes on its own up to', levelText(d.policy.auto_max_level)],
        ['By name up to', levelText(d.policy.explicit_max_level)],
        ['Levels in this build', d.available.map(levelText).join(', ')],
        ['OCR service', d.ocr_service_configured ? 'configured by the host' : 'not configured (level 4 is unavailable)'],
      ]);
    }, function (err) { $('levelsMachine').textContent = core.errorMessage(err); });
  }

  function picture(d) {
    var img = h('img');
    img.alt = 'Picture of the page as the browser rendered it';
    var shot = h('div', 'shot', img);
    var note = h('p', 'hint', '');
    img.addEventListener('load', function () {
      if (!d.boxes) return;
      core.api('GET', '/api/doc/' + encodeURIComponent(d.doc.id) + '/boxes').then(function (b) {
        var pageWidth = d.chromium ? d.chromium.page_width : b.extent.width;
        b.boxes.forEach(function (box) {
          var s = scaleBox(box, pageWidth, img.clientWidth);
          var el = h('div', 'box');
          // Set through the style object: the page's policy forbids style attributes.
          el.style.left = s.left + 'px';
          el.style.top = s.top + 'px';
          el.style.width = s.width + 'px';
          el.style.height = s.height + 'px';
          shot.appendChild(el);
        });
        note.textContent = core.formatCount(b.count) + ' elements have a measured box; ' +
          core.formatCount(b.listed) + ' with an area are drawn.';
      }, function (err) { note.textContent = core.errorMessage(err); });
    });
    img.src = '/api/doc/' + encodeURIComponent(d.doc.id) + '/picture';
    return card('Picture of the page', [shot, note]);
  }

  function render(d) {
    var a = d.assessment;
    var out = [
      card('Steps', dataTable(
        ['Level', 'Outcome', 'What happened', 'Time', 'Visible characters', 'Nodes'],
        d.steps.map(function (s) {
          return [levelText(s.level), stepOutcomeText(s.outcome), s.detail,
            s.elapsed_ms ? core.formatMs(s.elapsed_ms) : '',
            s.visible_text_chars != null ? core.formatCount(s.visible_text_chars) : '',
            s.nodes != null ? core.formatCount(s.nodes) : ''];
        }))),
      card('What the static read suggested', [
        facts([
          ['Recommended level', levelText(a.recommended)],
          ['Needs scripts', a.needs_scripts ? 'yes' : 'no'],
          ['Needs a picture read', a.needs_vision ? 'yes' : 'no'],
          ['Visible characters', core.formatCount(a.visible_text_chars)],
          ['Scripts', core.formatCount(a.scripts) + ' (' + core.formatCount(a.external_scripts) + ' external)'],
          ['Images and canvases', core.formatCount(a.images) + ' and ' + core.formatCount(a.canvases)],
        ]),
        a.signals.length
          ? dataTable(['Signal', 'Detail', 'Weight'], a.signals.map(function (s) {
            return [mono(s.code), s.detail, Number(s.weight).toFixed(1)];
          }))
          : h('p', 'hint', 'No signal that the page needs more than a static read.'),
      ]),
    ];
    if (d.engine) {
      out.push(card('Level 2: engine', [
        facts([
          ['Engine time', core.formatMs(d.engine.engine_ms)],
          ['JavaScript heap used', core.formatBytes(d.engine.heap_used_bytes)],
          ['Inline scripts', core.formatCount(d.engine.inline_scripts)],
          ['Script bytes fetched', core.formatBytes(d.engine.fetched_script_bytes)],
        ]),
        d.engine.scripts.length
          ? dataTable(['External script', 'Outcome', 'Size'], d.engine.scripts.map(function (s) {
            return [mono(s.url || s.src), scriptOutcomeText(s), s.bytes ? core.formatBytes(s.bytes) : ''];
          }))
          : null,
        h('p', 'hint', 'The engine ran with its own network switched off. The scripts above were fetched by the polite fetcher.'),
      ]));
    }
    if (d.chromium) {
      var c = d.chromium;
      out.push(card('Level 3: Chromium', [
        facts([
          ['Browser', c.executable, true],
          ['User agent sent', c.user_agent, true],
          ['Requests let through', core.formatCount(c.requests_allowed)],
          ['Requests blocked by policy', core.formatCount(c.requests_blocked)],
          ['Elements measured', core.formatCount(c.boxes) + (c.boxes_truncated ? ' (limit reached)' : '')],
          ['Boxes placed on nodes', core.formatCount(c.boxes_matched)],
          ['Page size', Math.round(c.page_width) + ' × ' + Math.round(c.page_height) + ' CSS pixels'],
        ]),
        c.blocked.length
          ? dataTable(['Blocked request', 'Kind', 'Reason'], c.blocked.map(function (b) {
            return [mono(b.url), b.resource, String(b.reason).replace(/_/g, ' ')];
          }))
          : null,
      ]));
    }
    if (d.vision) {
      var v = d.vision;
      out.push(card('Level 4: vision', [
        facts([
          ['Lines read', core.formatCount(v.lines.length)],
          ['Boxes not read', core.formatCount(v.unread)],
          ['Detection model', v.detection_model || ''],
          ['Recognition model', v.recognition_model || ''],
          ['Time', core.formatMs(v.elapsed_ms)],
        ]),
        dataTable(['Line', 'Box (x, y, width, height)', 'Score'], v.lines.slice(0, 200).map(function (l) {
          return [l.text, [l.x, l.y, l.width, l.height].map(Math.round).join(', '), l.score.toFixed(2)];
        })),
        h('p', 'hint', 'This text was read from a picture by a model and can be wrong.'),
      ]));
    }
    if (d.has_picture) out.push(picture(d));
    return out;
  }

  function run(event) {
    event.preventDefault();
    var body = {
      url: $('levelsUrl').value.trim(),
      level: $('levelsLevel').value,
      tier: $('levelsTier').value,
      geometry: $('levelsGeometry').checked,
      screenshot: $('levelsPicture').checked,
    };
    $('levelsError').hidden = true;
    $('levelsBody').textContent = '';
    $('levelsStatus').textContent = 'Reading… a browser level can take several seconds.';
    $('levelsRun').disabled = true;
    core.api('POST', '/api/read', body).then(function (d) {
      $('levelsRun').disabled = false;
      $('levelsStatus').textContent = summary(d) + ' The document is now loaded in every tab.';
      var holder = $('levelsBody');
      render(d).forEach(function (el) { holder.appendChild(el); });
      window.boShell.setDocument(d.doc);
    }, function (err) {
      $('levelsRun').disabled = false;
      $('levelsStatus').textContent = '';
      $('levelsError').textContent = core.errorMessage(err);
      $('levelsError').hidden = false;
    });
  }

  return {
    init: function () {
      $('levelsForm').addEventListener('submit', run);
      showMachine();
    },
    onDocumentChanged: function () {},
    _internals: internals,
  };
});
