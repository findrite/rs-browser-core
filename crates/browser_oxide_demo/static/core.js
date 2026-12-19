/**
 * Shared helpers for the demo tabs.
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/core.test.mjs). Nothing here
 * computes a result: every number and string shown comes from the server,
 * which gets it from the library.
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory();
  } else {
    root.boCore = factory();
  }
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  // ── Pure helpers ──────────────────────────────────────────

  /** `1536` → `1.5 KB`. */
  function formatBytes(n) {
    n = Number(n);
    if (!isFinite(n) || n < 0) return '';
    if (n < 1024) return n + ' B';
    var units = ['KB', 'MB', 'GB'];
    var v = n;
    for (var i = 0; i < units.length; i++) {
      v = v / 1024;
      if (v < 1024 || i === units.length - 1) return (v < 10 ? v.toFixed(1) : Math.round(v)) + ' ' + units[i];
    }
    return '';
  }

  /** Milliseconds as `0.42 ms`, `38 ms` or `2.4 s`. */
  function formatMs(ms) {
    ms = Number(ms);
    if (!isFinite(ms) || ms < 0) return '';
    if (ms < 10) return ms.toFixed(2) + ' ms';
    if (ms < 1000) return Math.round(ms) + ' ms';
    return (ms / 1000).toFixed(1) + ' s';
  }

  /** `12345` → `12,345`. */
  function formatCount(n) {
    n = Math.round(Number(n));
    if (!isFinite(n)) return '';
    return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  }

  /** Collapse runs of white space and trim. */
  function squash(text) {
    return String(text == null ? '' : text).replace(/\s+/g, ' ').trim();
  }

  /**
   * One line for a node as the server lists it:
   * `<a href="/x" class="y">`, `"some text"`, `<!-- note -->`, `<!DOCTYPE html>`.
   */
  function nodeLabel(node) {
    if (!node) return '';
    switch (node.kind) {
      case 'element': {
        var s = '<' + (node.tag || '?');
        var attrs = node.attrs || [];
        for (var i = 0; i < attrs.length; i++) {
          s += ' ' + attrs[i][0] + '="' + attrs[i][1] + '"';
        }
        return s + '>';
      }
      case 'text': {
        var t = squash(node.text);
        return t ? '"' + t + '"' : '(white space)';
      }
      case 'comment': return '<!-- ' + squash(node.text) + ' -->';
      case 'doctype': return '<!DOCTYPE ' + (node.tag || 'html') + '>';
      case 'document': return 'document';
      case 'shadow_root': return '#shadow-root';
      case 'fragment': return '#fragment';
      default: return String(node.kind || '');
    }
  }

  /** The message of a failed API call, whatever shape it has. */
  function errorMessage(err) {
    if (!err) return 'Something went wrong.';
    if (err.error && err.error.message) return err.error.message;
    if (err.message) return err.message;
    return String(err);
  }

  /** What robots.txt said, in words. */
  function robotsText(robots) {
    if (!robots) return '';
    var delay = robots.crawl_delay_ms ? ' Crawl-delay ' + formatMs(robots.crawl_delay_ms) + '.' : '';
    switch (robots.source) {
      case 'not_checked': return 'Not checked (turned off by policy).';
      case 'missing': return 'The site has no robots.txt: allowed.';
      case 'unreachable': return 'robots.txt could not be read: not allowed.';
      case 'rules': return (robots.allowed ? 'Allowed by robots.txt.' : 'Disallowed by robots.txt.') + delay;
      default: return '';
    }
  }

  // ── Browser side ──────────────────────────────────────────

  /** Call the API. Resolves with the JSON body; rejects with `{error: {kind, message}}`. */
  function api(method, path, body) {
    var init = { method: method, headers: {} };
    if (body !== undefined) {
      init.headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(body);
    }
    return fetch(path, init).then(function (response) {
      return response.text().then(function (text) {
        var data;
        try { data = JSON.parse(text); } catch (e) { data = null; }
        if (!response.ok) {
          throw data && data.error ? data : { error: { kind: 'http', message: 'The server answered ' + response.status + '.' } };
        }
        return data;
      });
    }, function () {
      throw { error: { kind: 'offline', message: 'The demo server did not answer. Is it still running?' } };
    });
  }

  /** Replace the rows of a two-column facts table. `rows` is `[[name, value, mono?]]`. */
  function fillFacts(table, rows) {
    table.textContent = '';
    rows.forEach(function (row) {
      if (row[1] === '' || row[1] == null) return;
      var tr = document.createElement('tr');
      var th = document.createElement('th');
      th.scope = 'row';
      th.textContent = row[0];
      var td = document.createElement('td');
      td.textContent = row[1];
      if (row[2]) td.className = 'mono';
      tr.appendChild(th);
      tr.appendChild(td);
      table.appendChild(tr);
    });
  }

  return {
    api: api,
    fillFacts: fillFacts,
    formatBytes: formatBytes,
    formatMs: formatMs,
    formatCount: formatCount,
    nodeLabel: nodeLabel,
    errorMessage: errorMessage,
    robotsText: robotsText,
    squash: squash,
    _internals: {
      formatBytes: formatBytes,
      formatMs: formatMs,
      formatCount: formatCount,
      nodeLabel: nodeLabel,
      errorMessage: errorMessage,
      robotsText: robotsText,
      squash: squash,
    },
  };
});
