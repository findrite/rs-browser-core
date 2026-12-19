/**
 * Fetch & Parse tab (demo UI): the first tab.
 *
 * Gets a document by URL or from pasted/uploaded HTML and shows what the
 * library reported: the request (status, redirects, robots.txt decision, the
 * user agent that was sent, waiting and network time), the parsed document
 * (node counts, depth, encoding, timings) and the source.
 *
 *   GET  /api/policy                 → the fetch policy in force
 *   POST /api/fetch {url}            → {fetch, doc}   (doc is null when the answer is not HTML)
 *   POST /api/load  {html, url?}     → {fetch: null, doc}
 *   GET  /api/doc/{id}/source        → the parsed HTML as plain text
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/fetch.test.mjs).
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory(require('./core.js'));
  } else {
    root.fetchTab = factory(root.boCore).fetchTab;
  }
})(typeof self !== 'undefined' ? self : this, function (core) {
  'use strict';

  var SOURCE_PREVIEW_CHARS = 20000;
  var TOP_TAGS = 15;

  // ── Pure helpers ──────────────────────────────────────────

  /** Rows of the Request table for a fetch result (empty for pasted HTML). */
  function fetchRows(f) {
    if (!f) return [['Source', 'Pasted or uploaded HTML (no request was made)']];
    var rows = [
      ['Status', f.status + ' (' + f.http_version + ')'],
      ['Requested', f.requested_url, true],
    ];
    if (f.final_url !== f.requested_url) rows.push(['Answered by', f.final_url, true]);
    (f.redirects || []).forEach(function (r, i) {
      rows.push(['Redirect ' + (i + 1), r.status + ' → ' + r.to, true]);
    });
    rows.push(['robots.txt', core.robotsText(f.robots)]);
    rows.push(['User agent sent', f.user_agent, true]);
    rows.push(['Content type', f.content_type || '(none)', true]);
    rows.push(['Body', core.formatBytes(f.body_bytes)]);
    rows.push(['Waited for rate limit', core.formatMs(f.waited_ms)]);
    rows.push(['Network time', core.formatMs(f.elapsed_ms)]);
    return rows;
  }

  /** Rows of the Parsed document table. */
  function docRows(doc) {
    if (!doc) return [];
    var s = doc.stats || {};
    return [
      ['Backend', doc.backend === 'static' ? 'Level 1: static parser (no scripts run)' : doc.backend],
      ['Encoding', doc.encoding],
      ['Nodes', core.formatCount(s.nodes) + (s.truncated ? ' (truncated at the node limit)' : '')],
      ['Elements', core.formatCount(s.elements)],
      ['Text nodes', core.formatCount(s.text_nodes) + ' (' + core.formatCount(s.text_chars) + ' characters)'],
      ['Comments', core.formatCount(s.comments)],
      ['Deepest nesting', String(s.max_depth)],
      ['Parse time', core.formatMs(doc.parse_ms)],
      ['Snapshot time', core.formatMs(doc.snapshot_ms)],
      ['Fingerprint', doc.root_fingerprint, true],
      ['Snapshot format', doc.snapshot_version],
    ];
  }

  /** The most frequent tags as `{name, count, percent}`; percent is of the top count. */
  function topTags(stats, limit) {
    var tags = (stats && stats.tags) || [];
    var top = tags.slice(0, limit);
    var max = top.length ? top[0][1] : 0;
    return top.map(function (t) {
      return { name: t[0], count: t[1], percent: max ? Math.max(1, Math.round((t[1] / max) * 100)) : 0 };
    });
  }

  /** The note beside the Source heading. */
  function sourceNote(totalChars, shownChars) {
    if (totalChars <= shownChars) return core.formatCount(totalChars) + ' characters';
    return 'first ' + core.formatCount(shownChars) + ' of ' + core.formatCount(totalChars) + ' characters';
  }

  // ── Tab ───────────────────────────────────────────────────

  var els = {};
  var onDocument = function () {};

  function $(id) { return document.getElementById(id); }

  function setBusy(busy, message) {
    els.fetchBtn.disabled = busy;
    els.loadBtn.disabled = busy;
    els.status.textContent = message || '';
  }

  function showError(err) {
    els.error.textContent = core.errorMessage(err);
    els.error.hidden = false;
  }

  function render(data) {
    els.error.hidden = true;
    core.fillFacts(els.fetchFacts, fetchRows(data.fetch));
    if (!data.doc) {
      els.result.hidden = false;
      core.fillFacts(els.docFacts, [['Not parsed', 'The answer is not HTML, so there is no document.']]);
      els.tagBars.textContent = '';
      els.source.textContent = '';
      els.sourceNote.textContent = '';
      onDocument(null);
      return;
    }
    core.fillFacts(els.docFacts, docRows(data.doc));

    els.tagBars.textContent = '';
    topTags(data.doc.stats, TOP_TAGS).forEach(function (t) {
      var name = document.createElement('span');
      name.className = 'name';
      name.textContent = t.name;
      var track = document.createElement('span');
      track.className = 'track';
      var fill = document.createElement('div');
      fill.className = 'fill';
      fill.style.width = t.percent + '%';
      track.appendChild(fill);
      var num = document.createElement('span');
      num.className = 'num';
      num.textContent = core.formatCount(t.count);
      els.tagBars.appendChild(name);
      els.tagBars.appendChild(track);
      els.tagBars.appendChild(num);
    });

    els.result.hidden = false;
    onDocument(data.doc);

    fetch('/api/doc/' + encodeURIComponent(data.doc.id) + '/source')
      .then(function (r) { return r.text(); })
      .then(function (text) {
        // Shown as text only; the source is never inserted as markup.
        els.source.textContent = text.slice(0, SOURCE_PREVIEW_CHARS);
        els.sourceNote.textContent = sourceNote(text.length, SOURCE_PREVIEW_CHARS);
      });
  }

  function run(promise, message) {
    setBusy(true, message);
    promise.then(function (data) {
      setBusy(false, '');
      render(data);
    }, function (err) {
      setBusy(false, '');
      showError(err);
    });
  }

  function init(options) {
    onDocument = (options && options.onDocument) || onDocument;
    els = {
      fetchBtn: $('fetchBtn'), loadBtn: $('loadBtn'), status: $('fetchStatus'), error: $('fetchError'),
      result: $('fetchResult'), fetchFacts: $('fetchFacts'), docFacts: $('docFacts'), tagBars: $('tagBars'),
      source: $('sourceView'), sourceNote: $('sourceNote'),
    };

    core.api('GET', '/api/policy').then(function (p) {
      $('policyLine').textContent =
        'Sent as "' + p.user_agent + '". ' +
        (p.respect_robots ? 'robots.txt is obeyed. ' : 'robots.txt is not checked. ') +
        'At most one request per host every ' + core.formatMs(p.min_delay_ms) + '; ' +
        'answers up to ' + core.formatBytes(p.max_body_bytes) + '; ' +
        (p.allow_private_addresses ? 'local addresses are allowed.' : 'local and private addresses are refused.');
    }, function (err) {
      $('policyLine').textContent = core.errorMessage(err);
    });

    $('fetchForm').addEventListener('submit', function (e) {
      e.preventDefault();
      run(core.api('POST', '/api/fetch', { url: $('fetchUrl').value }), 'Fetching…');
    });

    $('loadForm').addEventListener('submit', function (e) {
      e.preventDefault();
      var file = $('loadFile').files[0];
      if (file) {
        run(file.text().then(function (html) {
          return core.api('POST', '/api/load', { html: html });
        }), 'Parsing ' + file.name + '…');
      } else {
        run(core.api('POST', '/api/load', { html: $('loadHtml').value }), 'Parsing…');
      }
    });
  }

  return {
    fetchTab: { init: init },
    _internals: { fetchRows: fetchRows, docRows: docRows, topTags: topTags, sourceNote: sourceNote },
  };
});
