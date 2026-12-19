/**
 * Query tab (demo UI).
 *
 * Runs a CSS selector over the document snapshot with the library's
 * selector engine and lists what matched.
 *
 *   POST /api/doc/{id}/query {selector} → {selector, count, listed, elapsed_ms, matches:[{node, text}]}
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/query.test.mjs).
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory(require('./core.js'));
  } else {
    root.queryTab = factory(root.boCore).queryTab;
  }
})(typeof self !== 'undefined' ? self : this, function (core) {
  'use strict';

  var EXAMPLES = ['h1, h2, h3', 'a[href]', 'img:not([alt])', 'main p', 'table tr:first-child > *', 'li:nth-child(odd)', 'form input, form select, form textarea', '[role], [aria-label]'];

  // ── Pure helpers ──────────────────────────────────────────

  /** The line above the results. */
  function summary(result) {
    if (!result) return '';
    var n = result.count;
    var head = n === 0 ? 'Nothing matches' : n === 1 ? '1 element matches' : core.formatCount(n) + ' elements match';
    var tail = result.listed < n ? '; the first ' + core.formatCount(result.listed) + ' are listed' : '';
    return head + ' "' + result.selector + '"' + tail + ' (' + core.formatMs(result.elapsed_ms) + ').';
  }

  // ── Tab ───────────────────────────────────────────────────

  var docId = null;

  function $(id) { return document.getElementById(id); }

  function run(selector) {
    $('queryError').hidden = true;
    $('queryStatus').textContent = 'Running…';
    $('queryResults').textContent = '';
    core.api('POST', '/api/doc/' + docId + '/query', { selector: selector }).then(function (result) {
      $('queryStatus').textContent = summary(result);
      result.matches.forEach(function (m) {
        var li = document.createElement('li');
        var label = document.createElement('div');
        label.className = 'mono';
        label.textContent = core.nodeLabel(m.node);
        var text = document.createElement('div');
        text.textContent = m.text;
        var path = document.createElement('div');
        path.className = 'path mono';
        path.textContent = m.node.path + '  ·  ' + m.node.id;
        li.appendChild(label);
        if (m.text) li.appendChild(text);
        li.appendChild(path);
        $('queryResults').appendChild(li);
      });
    }, function (err) {
      $('queryStatus').textContent = '';
      $('queryError').textContent = core.errorMessage(err);
      $('queryError').hidden = false;
    });
  }

  function init() {
    EXAMPLES.forEach(function (example) {
      var chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'chip';
      chip.textContent = example;
      chip.addEventListener('click', function () {
        $('querySelector').value = example;
        if (docId) run(example);
      });
      $('queryExamples').appendChild(chip);
    });
    $('queryForm').addEventListener('submit', function (e) {
      e.preventDefault();
      if (docId) run($('querySelector').value);
    });
  }

  function onDocumentChanged(doc) {
    docId = doc ? doc.id : null;
    $('queryEmpty').hidden = !!doc;
    $('queryBody').hidden = !doc;
    $('queryResults').textContent = '';
    $('queryStatus').textContent = '';
    $('queryError').hidden = true;
  }

  return {
    queryTab: { init: init, onDocumentChanged: onDocumentChanged },
    _internals: { summary: summary, EXAMPLES: EXAMPLES },
  };
});
