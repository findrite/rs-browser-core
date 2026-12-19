/**
 * Structure, Validate, Changes, Pagination, Crawl, Edit and Export tabs
 * (demo UI).
 *
 *   GET  /api/doc/{id}/structure | structure.json | validate | pagination
 *   GET  /api/doc/{id}/markdown?main=… | sanitized
 *   GET  /api/docs        POST /api/diff {old, new}
 *   POST /api/crawl {url, max_pages, max_depth, scope, follow_pagination_only}
 *   POST /api/doc/{id}/edit {operations}
 *
 * The server calls `browser_oxide_structure`, `browser_oxide_validate`,
 * `browser_oxide_crawl` and `browser_oxide_edit` and returns what they
 * produced. This file lays the answers out and builds the requests; it
 * does not check, compare, crawl, edit or convert anything itself.
 *
 * Everything from a document is written as text. Exported HTML is shown as
 * source in a text box and is never inserted as markup.
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/analyze.test.mjs).
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory(require('./core.js'), require('./extract.js').ui);
  } else {
    root.analyzeTabs = factory(root.boCore, root.boUi).analyzeTabs;
  }
})(typeof self !== 'undefined' ? self : this, function (core, ui) {
  'use strict';

  var h = ui.h, card = ui.card, facts = ui.facts, dataTable = ui.dataTable, badge = ui.badge, plural = ui.plural;

  // ── Pure helpers ──────────────────────────────────────────

  var OUTCOMES = { pass: 'Pass', fail: 'Fail', needs_review: 'Needs review', not_applicable: 'Not applicable' };
  function outcomeText(outcome) { return OUTCOMES[outcome] || String(outcome || ''); }

  var SEVERITIES = { advisory: 'Advisory', warning: 'Warning', error: 'Error', critical: 'Critical' };
  function severityText(severity) { return SEVERITIES[severity] || String(severity || ''); }

  /** `[{standard, clause, relation}]` → `WCAG 2.2 1.1.1; WCAG 2.2 4.1.1 (impact)`. */
  function standardsText(standards) {
    return (standards || []).map(function (s) {
      return s.standard + ' ' + s.clause + (s.relation && s.relation !== 'requirement' ? ' (' + s.relation + ')' : '');
    }).join('; ');
  }

  /** `[{name, value}]` → `alt: "x"; src: y`. */
  function evidenceText(evidence) {
    return (evidence || []).map(function (e) { return e.name + ': ' + e.value; }).join('; ');
  }

  var CHANGE_KINDS = { added: 'Added', removed: 'Removed', text_changed: 'Text changed', attrs_changed: 'Attributes changed' };
  function changeKindText(kind) { return CHANGE_KINDS[kind] || String(kind || ''); }

  /** One attribute change in words. A withheld value is never shown. */
  function attrChangeText(a) {
    if (!a) return '';
    if (a.redacted) return a.name + ': changed (value withheld)';
    if (a.old == null) return a.name + ': added "' + a.new + '"';
    if (a.new == null) return a.name + ': removed (was "' + a.old + '")';
    return a.name + ': "' + a.old + '" → "' + a.new + '"';
  }

  var STOPPED = {
    completed: 'Every page in scope was visited.',
    max_pages: 'It reached the page limit.',
    max_bytes: 'It reached the size limit.',
    time_budget: 'It ran out of time.',
  };
  function stoppedText(stopped) { return STOPPED[stopped] || String(stopped || ''); }

  /** A crawl record's outcome in words. */
  function crawlOutcomeText(outcome) {
    if (!outcome) return '';
    switch (outcome.type) {
      case 'fetched': return 'Fetched';
      case 'duplicate': return 'Same content as ' + outcome.of;
      case 'skipped_robots': return 'Not allowed by robots.txt';
      case 'skipped_scope': return 'Redirected out of scope';
      case 'not_html': return 'Not an HTML page';
      case 'failed': return 'Failed: ' + outcome.message;
      default: return String(outcome.type || '');
    }
  }

  var SOURCES = {
    rel_link: '<link rel>', rel_anchor: 'rel attribute on the link', aria_label: 'aria-label',
    text: 'link text', number_sequence: 'row of page numbers', url_pattern: 'page number in the address',
  };
  function sourceText(source) { return SOURCES[source] || String(source || ''); }

  /** Which inputs an operation kind needs, and what the value is called. */
  var OP_FIELDS = {
    set_attribute: { name: true, value: 'Attribute value' },
    remove_attribute: { name: true, value: null },
    set_text: { name: false, value: 'New text' },
    remove_node: { name: false, value: null },
    set_alt: { name: false, value: 'Alternative text' },
    set_lang: { name: false, value: 'Language tag (for example en or pt-BR)' },
    set_title: { name: false, value: 'Page title' },
  };
  function opFields(kind) { return OP_FIELDS[kind] || { name: false, value: null }; }

  /**
   * The operation as the library's ChangeSet expects it. Returns
   * `{operation}` or `{error}` when a needed field is empty.
   */
  function buildOperation(kind, target, name, value) {
    var fields = OP_FIELDS[kind];
    if (!fields) return { error: 'Choose an operation.' };
    target = String(target || '').trim();
    if (!target) return { error: 'Give the id of the node to change.' };
    var op = { kind: kind };
    if (fields.name) {
      name = String(name || '').trim();
      if (!name) return { error: 'Give the attribute name.' };
      op.name = name;
    }
    if (fields.value) {
      var key = kind === 'set_attribute' ? 'value' : kind === 'set_lang' ? 'lang' : 'text';
      op[key] = String(value == null ? '' : value);
    }
    return { operation: { target: { id: target }, op: op } };
  }

  /** One pending or applied operation in words. */
  function operationText(operation) {
    var op = operation.op || {};
    var what;
    switch (op.kind) {
      case 'set_attribute': what = 'set ' + op.name + ' to "' + op.value + '"'; break;
      case 'remove_attribute': what = 'remove ' + op.name; break;
      case 'set_text': what = 'set the text to "' + op.text + '"'; break;
      case 'remove_node': what = 'remove the node'; break;
      case 'set_alt': what = 'set the alternative text to "' + op.text + '"'; break;
      case 'set_lang': what = 'set the language to "' + op.lang + '"'; break;
      case 'set_title': what = 'set the page title to "' + op.text + '"'; break;
      default: what = String(op.kind || '');
    }
    return what + ' on ' + (operation.target ? operation.target.id : '?');
  }

  /** What a structure node states about itself, on one line. */
  function semanticsText(node) {
    var s = node.semantics || {};
    var p = node.props || {};
    var parts = [];
    if (s.level != null) parts.push('level ' + s.level);
    if (s.role) parts.push(s.role);
    if (s.ordered === true) parts.push('ordered');
    if (s.headerRow) parts.push('header row');
    if (s.name) parts.push('name "' + s.name + '"');
    if (s.altText != null) parts.push(s.altText === '' ? 'alt ""' : 'alt "' + s.altText + '"');
    if (s.decorative) parts.push('decorative');
    if (s.title) parts.push('title "' + s.title + '"');
    if (s.lang) parts.push('lang ' + s.lang);
    if (p.type && node.kind === 'control') parts.push(String(p.type));
    if (s.linkTarget) parts.push('→ ' + s.linkTarget);
    ['hrefScheme', 'srcScheme', 'dataScheme', 'actionScheme'].forEach(function (key) {
      if (p[key]) parts.push(p[key] + ': address (not copied)');
    });
    return parts.join(' · ');
  }

  var summaries = {
    structure: function (d) {
      return plural(d.node_count, 'node') + ' of ' + plural(d.kinds.length, 'kind') + ', ' +
        core.formatCount(d.reading_order_count) + ' in the reading order' +
        (d.listed < d.node_count ? '; the first ' + core.formatCount(d.listed) + ' are listed' : '') +
        (d.problems.length ? '; ' + plural(d.problems.length, 'rule') + ' of the format broken' : '') +
        ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    validate: function (d) {
      var o = d.summary.outcomes;
      return plural(d.rules.length, 'rule') + ': ' + core.formatCount(o.fail) + ' failed, ' +
        core.formatCount(o.needs_review) + ' to review, ' + core.formatCount(o.pass) + ' passed' +
        (d.listed < d.findings_total ? '; the first ' + core.formatCount(d.listed) + ' findings are listed' : '') +
        ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    pagination: function (d) {
      var p = d.pagination;
      var parts = [];
      parts.push(p.next ? 'A next page was found' : 'No next page was found');
      if (p.prev) parts.push('a previous page');
      if (p.pages.length) parts.push(plural(p.pages.length, 'numbered page link'));
      if (p.load_more.length) parts.push(plural(p.load_more.length, 'load-more control'));
      return parts.join(', ') + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    changes: function (d) {
      var c = d.changes;
      if (c.identical) return 'The two documents are identical (' + core.formatMs(d.elapsed_ms) + ').';
      var n = c.counts;
      var total = n.added + n.removed + n.text_changed + n.attrs_changed;
      return plural(total, 'change') + ': ' + n.added + ' added, ' + n.removed + ' removed, ' +
        n.text_changed + ' text, ' + n.attrs_changed + ' attributes; the readable text ' +
        (c.text_changed ? 'changed' : 'is the same') +
        (c.truncated ? '; the first ' + core.formatCount(d.listed) + ' are listed' : '') +
        ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    crawl: function (d) {
      var t = d.report.totals;
      return plural(t.requested, 'address', 'addresses') + ' asked for, ' + plural(t.fetched, 'page') +
        ' read, ' + core.formatBytes(t.bytes) + ' in ' + core.formatMs(t.elapsed_ms) + '. ' +
        stoppedText(d.report.stopped);
    },
    edit: function (d) {
      var parts = [plural(d.applied.length, 'operation') + ' applied', d.refused.length + ' refused'];
      if (d.applied.length) parts.push(d.all_verified ? 'all confirmed in a fresh read' : 'not all confirmed in a fresh read');
      return parts.join(', ') + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    export: function (d) {
      return 'Markdown: ' + plural(d.markdown.markdown.chars, 'character') + '. Safe HTML: ' +
        plural(d.sanitized.html.chars, 'character') + ', ' + plural(d.sanitized.removed_total, 'thing') + ' left out.';
    },
  };

  // ── Shared DOM bits ───────────────────────────────────────

  function $(id) { return document.getElementById(id); }

  function fill(body, nodes) {
    body.textContent = '';
    (function add(n) {
      if (!n) return;
      if (Array.isArray(n)) { n.forEach(add); return; }
      body.appendChild(n);
    })(nodes);
  }

  function showError(name, err) {
    $(name + 'Status').textContent = '';
    $(name + 'Error').textContent = core.errorMessage(err);
    $(name + 'Error').hidden = false;
  }

  function clear(name) {
    $(name + 'Status').textContent = '';
    $(name + 'Error').hidden = true;
    $(name + 'Body').textContent = '';
  }

  function button(text, onClick) {
    var b = h('button', 'btn', text);
    b.type = 'button';
    b.addEventListener('click', onClick);
    return b;
  }

  function mono(text) { return h('span', 'mono', text); }

  /** Open another loaded document in every tab. */
  function openDocument(id, status) {
    core.api('GET', '/api/doc/' + encodeURIComponent(id)).then(function (doc) {
      window.boShell.setDocument(doc);
    }, function (err) { status.textContent = core.errorMessage(err); });
  }

  // ── Renderers for the tabs that load once per document ────

  var renderers = {
    structure: function (d, forDoc) {
      var download = h('a', null, 'Download the Universal Structure JSON');
      download.href = '/api/doc/' + encodeURIComponent(forDoc) + '/structure.json';
      download.setAttribute('download', 'universal-structure.json');
      var m = d.metadata || {};
      var tree = h('ul', 'stree', d.nodes.map(function (n) {
        var li = h('li', null, [
          badge(n.kind), ' ',
          n.text != null ? n.text : '',
          ' ', h('span', 'sem', semanticsText(n)),
        ]);
        // Set through the style object: the page's policy forbids style attributes.
        li.style.paddingLeft = (Math.min(n.depth, 30) * 16) + 'px';
        li.title = n.locator + '  ·  ' + n.id;
        return li;
      }));
      tree.setAttribute('aria-label', 'Structure nodes in document order');
      return [
        h('p', 'notice', 'Universal Structure draft ' + d.schema_version.replace('-draft', '') +
          ' — for review. Field names and node kinds may change until the draft is agreed.'),
        h('div', 'grid2', [
          card('Document', [
            facts([
              ['Schema', d.schema_version, true],
              ['Built by', d.engine_version, true],
              ['Document id', d.document_id, true],
              ['Format', d.format],
              ['Read by', d.source.backend],
              ['Address', d.source.url || '', true],
              ['Content hash', d.content_hash, true],
              ['Title', m.title || ''],
              ['Language', m.language || ''],
              ['Description', m.description || ''],
            ]),
            h('p', 'gap-top', download),
          ]),
          card('Nodes by kind', dataTable(['Kind', 'Nodes'], d.kinds.map(function (k) {
            return [k[0], core.formatCount(k[1])];
          }))),
        ]),
        d.problems.length ? card('Format rules broken', h('ul', 'xlist', d.problems.map(function (p) { return h('li', null, p); }))) : null,
        card('What this read could not know', dataTable(['Area', 'Detail'], d.coverage.map(function (g) {
          return [g.area, g.detail];
        }))),
        card('Nodes', [tree, d.listed < d.node_count ? h('p', 'hint', 'Only the first ' + core.formatCount(d.listed) + ' nodes are listed; the download has all of them.') : null]),
      ];
    },

    validate: function (d) {
      var o = d.summary.outcomes, s = d.summary.severities;
      var titles = {};
      d.rules.forEach(function (r) { titles[r.id] = r; });
      return [
        h('p', 'notice', 'These are structural checks on the markup, not a conformance claim. A report with no ' +
          'failures means only that these rules found none. Nothing that needs CSS, layout, colour, scripts or ' +
          'focus behaviour is checked.'),
        h('div', 'grid2', [
          card('Outcomes', facts([
            ['Failed', core.formatCount(o.fail)],
            ['Needs review', core.formatCount(o.needs_review)],
            ['Passed', core.formatCount(o.pass)],
            ['Not applicable', core.formatCount(o.not_applicable)],
          ])),
          card('Findings by severity', facts([
            ['Critical', core.formatCount(s.critical)],
            ['Error', core.formatCount(s.error)],
            ['Warning', core.formatCount(s.warning)],
            ['Advisory', core.formatCount(s.advisory)],
          ])),
        ]),
        card('Rules', dataTable(['Rule', 'What it checks', 'Severity', 'Standard', 'Pass', 'Fail', 'Review', 'N/A'],
          d.summary.rules.map(function (r) {
            var info = titles[r.rule] || {};
            return [mono(r.rule), info.title || '', severityText(info.severity), standardsText(info.standards),
              core.formatCount(r.pass), core.formatCount(r.fail), core.formatCount(r.needs_review), core.formatCount(r.not_applicable)];
          }))),
        card('Findings', d.findings.length ? dataTable(['Rule', 'Outcome', 'Severity', 'Message', 'Evidence', 'Standard', 'Node'],
          d.findings.map(function (f) {
            return [mono(f.rule), badge(outcomeText(f.outcome), f.outcome === 'fail' ? 'warn' : ''), severityText(f.severity),
              f.message, evidenceText(f.evidence), standardsText(f.standards), f.loc ? mono(f.loc.path) : '(whole document)'];
          })) : h('p', 'empty', 'No rule failed or asked for review.')),
      ];
    },

    pagination: function (d) {
      var p = d.pagination;
      function row(label, c) {
        return [label, c.url.resolved || c.url.raw, c.text, sourceText(c.source),
          Math.round(c.confidence * 100) + '%', c.page != null ? String(c.page) : '', mono(c.loc.path)];
      }
      var rows = [];
      if (p.next) rows.push(row('Next', p.next));
      if (p.prev) rows.push(row('Previous', p.prev));
      p.pages.forEach(function (c) { rows.push(row('Page', c)); });
      return [
        !d.has_url ? h('p', 'notice', 'This document has no address, so page links cannot be checked against its host.') : null,
        card('Page links', rows.length
          ? dataTable(['Role', 'Address', 'Text', 'Found by', 'Confidence', 'Page', 'Node'], rows)
          : h('p', 'empty', 'No next, previous or numbered page link was found.')),
        p.current_page != null ? card('Current page', facts([['Page number', String(p.current_page)]])) : null,
        p.load_more.length ? card('Load-more controls', dataTable(['Text', 'Why it is listed', 'Node'], p.load_more.map(function (m) {
          return [m.text, m.reason, mono(m.loc.path)];
        }))) : null,
        card('Evidence', p.evidence.length
          ? h('ul', 'xlist', p.evidence.map(function (e) { return h('li', null, e); }))
          : h('p', 'empty', 'Nothing in the markup points at more pages.')),
      ];
    },

    export: function (d) {
      function block(title, content, label, extra) {
        var area = h('textarea', 'export');
        area.readOnly = true;
        area.value = content.text;
        area.setAttribute('aria-label', label);
        var status = h('span', 'hint', '');
        status.setAttribute('role', 'status');
        var copy = button('Copy', function () {
          var done = function () { status.textContent = ' Copied.'; };
          if (navigator.clipboard && navigator.clipboard.writeText) {
            navigator.clipboard.writeText(area.value).then(done, function () { area.select(); status.textContent = ' Select all and copy.'; });
          } else { area.select(); status.textContent = ' Select all and copy.'; }
        });
        return card(title, [
          extra,
          area,
          h('div', 'row gap-top', [copy, status]),
          h('p', 'hint', plural(content.chars, 'character') + (content.cut ? '; only the first part is shown.' : '.')),
        ]);
      }
      var main = h('input');
      main.type = 'checkbox';
      main.id = 'exportMain';
      main.checked = !!d.markdown.main_content_only;
      main.addEventListener('change', function () { exportMain = main.checked; delete loaded.export; load('export'); });
      var removed = d.sanitized.removed;
      return [
        block('Markdown', d.markdown.markdown, 'Markdown text',
          h('label', 'check', [main, ' Main content only'])),
        block('Safe HTML (shown as source, not rendered)', d.sanitized.html, 'Sanitised HTML source',
          removed.length ? dataTable(['Left out', 'Count'], removed.map(function (r) { return [r.what, core.formatCount(r.count)]; }))
            : h('p', 'hint', 'Nothing had to be left out.')),
      ];
    },
  };

  // ── Lazy tabs ─────────────────────────────────────────────

  var LAZY = ['structure', 'validate', 'pagination', 'export'];
  var NAMES = ['structure', 'validate', 'changes', 'pagination', 'crawl', 'edit', 'export'];
  var docId = null;
  var current = null;
  var loaded = {};
  var exportMain = false;

  function request(name, forDoc) {
    var base = '/api/doc/' + encodeURIComponent(forDoc) + '/';
    if (name !== 'export') return core.api('GET', base + name);
    return Promise.all([
      core.api('GET', base + 'markdown?main=' + (exportMain ? 'true' : 'false')),
      core.api('GET', base + 'sanitized'),
    ]).then(function (both) { return { markdown: both[0], sanitized: both[1] }; });
  }

  function load(name) {
    if (!docId || loaded[name] === docId) return;
    var forDoc = docId;
    loaded[name] = forDoc;
    $(name + 'Status').textContent = 'Working…';
    $(name + 'Error').hidden = true;
    $(name + 'Body').textContent = '';
    request(name, forDoc).then(function (data) {
      if (docId !== forDoc) return;
      $(name + 'Status').textContent = summaries[name](data);
      fill($(name + 'Body'), renderers[name](data, forDoc));
    }, function (err) {
      if (docId !== forDoc) return;
      delete loaded[name];
      showError(name, err);
    });
  }

  // ── Changes ───────────────────────────────────────────────

  function docLabel(d) {
    return d.id + ' · ' + (d.title || d.url || 'pasted HTML') + ' · ' + core.formatCount(d.nodes) + ' nodes';
  }

  function refreshDocs() {
    return core.api('GET', '/api/docs').then(function (data) {
      var docs = data.docs;
      var oldSel = $('changesOld'), newSel = $('changesNew');
      var keepOld = oldSel.value, keepNew = newSel.value;
      [oldSel, newSel].forEach(function (sel) {
        sel.textContent = '';
        docs.forEach(function (d) {
          var option = h('option', null, docLabel(d));
          option.value = d.id;
          sel.appendChild(option);
        });
      });
      var ids = docs.map(function (d) { return d.id; });
      // Later: the current document. Earlier: the one loaded before it.
      var later = ids.indexOf(keepNew) >= 0 ? keepNew : (docId && ids.indexOf(docId) >= 0 ? docId : ids[ids.length - 1]);
      var before = ids[Math.max(0, ids.indexOf(later) - 1)];
      newSel.value = later || '';
      oldSel.value = ids.indexOf(keepOld) >= 0 && keepOld !== later ? keepOld : (before || '');
      $('changesEmpty').hidden = docs.length >= 1;
      $('changesForm').hidden = docs.length < 1;
    }, function (err) { showError('changes', err); });
  }

  function runChanges(e) {
    e.preventDefault();
    var body = { old: $('changesOld').value, new: $('changesNew').value };
    if (!body.old || !body.new) return;
    clear('changes');
    $('changesStatus').textContent = 'Comparing…';
    core.api('POST', '/api/diff', body).then(function (d) {
      $('changesStatus').textContent = summaries.changes(d);
      var c = d.changes;
      fill($('changesBody'), [
        card('Compared', facts([
          ['Earlier', docLabel(d.old)],
          ['Later', docLabel(d.new)],
          ['Identical', c.identical ? 'Yes' : 'No'],
          ['Readable text changed', c.text_changed ? 'Yes' : 'No'],
          ['Added', core.formatCount(c.counts.added)],
          ['Removed', core.formatCount(c.counts.removed)],
          ['Text changed', core.formatCount(c.counts.text_changed)],
          ['Attributes changed', core.formatCount(c.counts.attrs_changed)],
        ])),
        c.changes.length ? card('Changes', dataTable(['Change', 'Node', 'Before', 'After', 'Attributes'], c.changes.map(function (x) {
          return [
            badge(changeKindText(x.kind)),
            [x.tag ? '<' + x.tag + '> ' : x.node_kind + ' ', mono(x.path)],
            x.old_text != null ? x.old_text : '',
            x.new_text != null ? x.new_text : '',
            (x.attrs || []).map(function (a) { return h('div', null, attrChangeText(a)); }),
          ];
        }))) : null,
        c.truncated ? h('p', 'hint', 'Only the first ' + core.formatCount(d.listed) + ' changes are listed; the counts cover all of them.') : null,
      ]);
    }, function (err) { showError('changes', err); });
  }

  // ── Crawl ─────────────────────────────────────────────────

  function runCrawl(e) {
    e.preventDefault();
    var body = {
      url: $('crawlUrl').value.trim(),
      max_pages: parseInt($('crawlPages').value, 10) || 5,
      max_depth: parseInt($('crawlDepth').value, 10) || 0,
      scope: $('crawlScope').value,
      follow_pagination_only: $('crawlPagination').checked,
    };
    clear('crawl');
    $('crawlStatus').textContent = 'Crawling… requests to one host are spaced, so this can take a while.';
    $('crawlRun').disabled = true;
    core.api('POST', '/api/crawl', body).then(function (d) {
      $('crawlRun').disabled = false;
      $('crawlStatus').textContent = summaries.crawl(d);
      var ids = {};
      d.documents.forEach(function (x) { ids[x.url] = x.doc_id; });
      var t = d.report.totals;
      fill($('crawlBody'), [
        card('Totals', facts([
          ['Started at', d.report.seed, true],
          ['Why it stopped', stoppedText(d.report.stopped)],
          ['Limits used', plural(d.limits.max_pages, 'page') + ', depth ' + d.limits.max_depth + ', ' + core.formatMs(d.limits.time_budget_ms)],
          ['Pages read', core.formatCount(t.fetched)],
          ['Same content as another page', core.formatCount(t.duplicates)],
          ['Not allowed by robots.txt', core.formatCount(t.skipped_robots)],
          ['Redirected out of scope', core.formatCount(t.skipped_scope)],
          ['Not HTML', core.formatCount(t.not_html)],
          ['Failed', core.formatCount(t.failed)],
          ['Left unvisited in the queue', core.formatCount(t.left_in_queue)],
        ])),
        card('Pages', dataTable(['Address', 'Depth', 'Status', 'Outcome', 'Title', 'Links found', 'Links queued', 'Time', 'Document'],
          d.report.pages.map(function (p) {
            var id = ids[p.url];
            return [mono(p.url), String(p.depth), p.status != null ? String(p.status) : '', crawlOutcomeText(p.outcome),
              p.title || '', core.formatCount(p.links_found), core.formatCount(p.links_queued), core.formatMs(p.elapsed_ms),
              id ? button('Open ' + id, function () { openDocument(id, $('crawlStatus')); }) : ''];
          }))),
      ]);
    }, function (err) {
      $('crawlRun').disabled = false;
      showError('crawl', err);
    });
  }

  // ── Edit ──────────────────────────────────────────────────

  var pending = [];

  function showEditFields() {
    var fields = opFields($('editKind').value);
    $('editNameField').hidden = !fields.name;
    $('editValueField').hidden = !fields.value;
    if (fields.value) $('editValueLabel').textContent = fields.value;
  }

  function showPending() {
    var list = $('editPending');
    list.textContent = '';
    pending.forEach(function (operation, i) {
      list.appendChild(h('li', null, [operationText(operation), ' ', button('Remove', function () {
        pending.splice(i, 1);
        showPending();
      })]));
    });
    if (!pending.length) list.appendChild(h('li', 'empty', 'Nothing yet. Fill in the form and choose “Add to list”.'));
    $('editApply').disabled = pending.length === 0;
  }

  function addOperation() {
    var made = buildOperation($('editKind').value, $('editTarget').value, $('editName').value, $('editValue').value);
    $('editError').hidden = true;
    if (made.error) {
      $('editError').textContent = made.error;
      $('editError').hidden = false;
      return;
    }
    pending.push(made.operation);
    showPending();
    $('editStatus').textContent = plural(pending.length, 'operation') + ' in the list.';
  }

  function runEdit(e) {
    e.preventDefault();
    if (!docId || !pending.length) return;
    var sent = pending.slice();
    clear('edit');
    $('editStatus').textContent = 'Applying…';
    core.api('POST', '/api/doc/' + encodeURIComponent(docId) + '/edit', { operations: sent }).then(function (d) {
      $('editStatus').textContent = summaries.edit(d);
      var checks = {};
      d.verified.forEach(function (v) { checks[v.index] = v; });
      var newDoc = d.new_doc;
      fill($('editBody'), [
        newDoc ? card('Result', [
          h('p', null, 'The patched document is kept as ' + newDoc.id + '. The document you edited (' + d.base + ') is unchanged.'),
          button('Switch to the new document', function () {
            pending = [];
            window.boShell.setDocument(newDoc);
          }),
        ]) : card('Result', h('p', null, 'Nothing was applied, so no new document was made.')),
        d.applied.length ? card('Applied', dataTable(['#', 'Operation', 'Target', 'Before', 'After', 'Fresh read'], d.applied.map(function (a) {
          var v = checks[a.index];
          return [String(a.index + 1), a.kind, mono(a.target), a.before != null ? a.before : '(none)', a.after != null ? a.after : '(none)',
            v ? [badge(v.ok ? 'Confirmed' : 'Not confirmed', v.ok ? 'ok' : 'warn'), ' ', v.detail] : ''];
        }))) : null,
        d.refused.length ? card('Refused', dataTable(['#', 'Operation', 'Target', 'Reason code', 'Reason'], d.refused.map(function (r) {
          return [String(r.index + 1), r.kind, mono(r.target), mono(r.reason_code), r.reason];
        }))) : null,
      ]);
    }, function (err) { showError('edit', err); });
  }

  // ── Wiring ────────────────────────────────────────────────

  function init() {
    $('changesForm').addEventListener('submit', runChanges);
    $('changesRefresh').addEventListener('click', function () { refreshDocs(); });
    $('crawlForm').addEventListener('submit', runCrawl);
    $('editForm').addEventListener('submit', runEdit);
    $('editAdd').addEventListener('click', addOperation);
    $('editClear').addEventListener('click', function () { pending = []; showPending(); });
    $('editKind').addEventListener('change', showEditFields);
    $('editUseSelected').addEventListener('click', function () {
      var id = window.domTab && window.domTab.selectedId && window.domTab.selectedId();
      if (id) { $('editTarget').value = id; $('editStatus').textContent = 'Using ' + id + '.'; }
      else $('editStatus').textContent = 'No node is chosen in DOM Tree yet.';
    });
    showEditFields();
    showPending();
  }

  /** Called by the shell when a tab becomes visible. */
  function onShown(name) {
    current = NAMES.indexOf(name) >= 0 ? name : null;
    if (!current) return;
    if (LAZY.indexOf(current) >= 0) load(current);
    if (current === 'changes') refreshDocs();
    if (current === 'edit' && !$('editTarget').value) {
      var id = window.domTab && window.domTab.selectedId && window.domTab.selectedId();
      if (id) $('editTarget').value = id;
    }
  }

  function onDocumentChanged(doc) {
    docId = doc ? doc.id : null;
    loaded = {};
    LAZY.forEach(function (name) {
      $(name + 'Empty').hidden = !!doc;
      clear(name);
    });
    // An edit list belongs to the document it was written for.
    pending = [];
    showPending();
    clear('edit');
    $('editTarget').value = '';
    $('editEmpty').hidden = !!doc;
    $('editForm').hidden = !doc;
    clear('changes');
    if (current === 'changes') refreshDocs();
    if (current && LAZY.indexOf(current) >= 0) load(current);
  }

  return {
    analyzeTabs: { init: init, onShown: onShown, onDocumentChanged: onDocumentChanged, names: NAMES },
    _internals: {
      outcomeText: outcomeText,
      severityText: severityText,
      standardsText: standardsText,
      evidenceText: evidenceText,
      changeKindText: changeKindText,
      attrChangeText: attrChangeText,
      stoppedText: stoppedText,
      crawlOutcomeText: crawlOutcomeText,
      sourceText: sourceText,
      opFields: opFields,
      buildOperation: buildOperation,
      operationText: operationText,
      semanticsText: semanticsText,
      summaries: summaries,
      NAMES: NAMES,
    },
  };
});
