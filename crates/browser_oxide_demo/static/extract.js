/**
 * Extraction tabs (demo UI): Text, Metadata, Outline, Links, Media, Tables,
 * Lists and Forms.
 *
 * Each tab asks the server once per document, when it is first shown:
 *
 *   GET /api/doc/{id}/text | metadata | outline | links | media | tables | lists | forms
 *
 * The server calls `browser_oxide_extract` and returns what it produced
 * together with the counts. This file only lays the answer out; it does not
 * count, classify or extract anything.
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/helpers.test.mjs).
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory(require('./core.js'));
  } else {
    var made = factory(root.boCore);
    root.extractTabs = made.extractTabs;
    // The DOM builders, shared with analyze.js.
    root.boUi = made.ui;
  }
})(typeof self !== 'undefined' ? self : this, function (core) {
  'use strict';

  // ── Pure helpers ──────────────────────────────────────────

  /** `3, 'link'` → `3 links`; `1, 'link'` → `1 link`. */
  function plural(n, one, many) {
    return core.formatCount(n) + ' ' + (n === 1 ? one : (many || one + 's'));
  }

  /** `0.4567` → `46%`. */
  function percent(x) {
    x = Number(x);
    if (!isFinite(x)) return '';
    return Math.round(x * 100) + '%';
  }

  var METHODS = {
    landmark: 'The page marks it: a single <main> element',
    article: 'The page marks it: a single <article> element',
    density: 'Estimated from where the paragraph text is',
    body: 'Nothing stood out: the whole body',
    none: 'The document has no body',
  };
  function methodText(method) { return METHODS[method] || String(method || ''); }

  var LINK_KINDS = {
    internal: 'Same site', external: 'Other site', fragment: 'This page', mailto: 'Email',
    tel: 'Phone', script: 'Script (not followed)', data: 'Inline data', relative: 'Relative, no base',
    other: 'Other scheme', invalid: 'Not a valid address',
  };
  function linkKindText(kind) { return LINK_KINDS[kind] || String(kind || ''); }

  var LABEL_SOURCES = {
    aria_labelledby: 'aria-labelledby', aria_label: 'aria-label', label_for: '<label for>',
    label_wrap: 'surrounding <label>', button_text: 'button text', alt: 'alt text', title: 'title attribute',
    placeholder: 'placeholder only',
  };
  function labelSourceText(source) { return source ? (LABEL_SOURCES[source] || source) : 'none'; }

  var ALT_STATES = { missing: 'No alt attribute', empty: 'Marked decorative (alt="")', present: 'Has alt text' };
  function altStateText(state) { return ALT_STATES[state] || String(state || ''); }

  var PURPOSES = { data: 'Data table', layout: 'Layout table (role says so)', unknown: 'Not marked up as data or layout' };
  function purposeText(purpose) { return PURPOSES[purpose] || String(purpose || ''); }

  /** The address to show for a URL reference. */
  function urlText(ref) {
    if (!ref) return '';
    return ref.resolved || (ref.raw + (ref.cut ? '…' : ''));
  }

  /** The status line of each tab. */
  var summaries = {
    text: function (d) {
      return plural(d.all.words, 'word') + ' of readable text in ' + plural(d.all.lines, 'line') +
        '; main content is ' + plural(d.main.content.words, 'word') + ' (' + core.formatMs(d.all_ms + d.main_ms) + ').';
    },
    metadata: function (d) {
      return plural(d.metadata.meta.length, 'meta tag') + ', ' +
        plural(d.json_ld.length, 'structured data block') + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    outline: function (d) {
      if (!d.count) return 'The document has no headings (' + core.formatMs(d.elapsed_ms) + ').';
      var parts = [plural(d.count, 'heading'), plural(d.h1_count, 'level 1 heading')];
      if (d.jump_count) parts.push(plural(d.jump_count, 'skipped level'));
      if (d.empty_count) parts.push(plural(d.empty_count, 'empty heading'));
      return parts.join(', ') + listedNote(d) + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    links: function (d) {
      if (!d.count) return 'The document has no links (' + core.formatMs(d.elapsed_ms) + ').';
      var parts = [plural(d.count, 'link')];
      if (d.unnamed_count) parts.push(d.unnamed_count + ' without a name');
      if (d.nofollow_count) parts.push(d.nofollow_count + ' nofollow');
      return parts.join(', ') + listedNote(d) + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    media: function (d) {
      var parts = [plural(d.image_count, 'image')];
      if (d.alt_missing) parts.push(d.alt_missing + ' without an alt attribute');
      parts.push(plural(d.av_count, 'audio or video element', 'audio or video elements'));
      parts.push(plural(d.frame_count, 'embedded frame'));
      parts.push(plural(d.svg_count, 'inline drawing'));
      return parts.join(', ') + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    tables: function (d) {
      if (!d.count) return 'The document has no tables (' + core.formatMs(d.elapsed_ms) + ').';
      return plural(d.count, 'table') + listedNote(d) + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    lists: function (d) {
      if (!d.list_count) return 'The document has no lists (' + core.formatMs(d.elapsed_ms) + ').';
      return plural(d.list_count, 'list') + ' with ' + plural(d.item_count, 'item') +
        ', nested up to ' + plural(d.max_depth, 'level') +
        (d.listed < d.top_level_count ? '; the first ' + core.formatCount(d.listed) + ' top-level lists are shown' : '') +
        ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
    forms: function (d) {
      if (!d.control_count) return 'The document has no form controls (' + core.formatMs(d.elapsed_ms) + ').';
      var parts = [plural(d.form_count, 'form'), plural(d.control_count, 'control')];
      if (d.unlabelled_count) parts.push(d.unlabelled_count + ' without a label');
      if (d.placeholder_only_count) parts.push(d.placeholder_only_count + ' labelled only by a placeholder');
      if (d.redacted_count) parts.push(plural(d.redacted_count, 'value') + ' withheld');
      return parts.join(', ') + ' (' + core.formatMs(d.elapsed_ms) + ').';
    },
  };

  function listedNote(d) {
    return d.listed < d.count ? '; the first ' + core.formatCount(d.listed) + ' are listed' : '';
  }

  // ── DOM helpers ───────────────────────────────────────────

  /** Create an element. `children` are nodes or strings (always text, never markup). */
  function h(tag, className, children) {
    var el = document.createElement(tag);
    if (className) el.className = className;
    (function add(c) {
      if (c == null || c === '') return;
      if (Array.isArray(c)) { c.forEach(add); return; }
      el.appendChild(typeof c === 'string' || typeof c === 'number' ? document.createTextNode(String(c)) : c);
    })(children);
    return el;
  }

  function card(title, children) {
    return h('div', 'card', [h('h2', null, title), children]);
  }

  function facts(rows) {
    var table = h('table', 'facts');
    core.fillFacts(table, rows);
    return table;
  }

  function where(loc) {
    return loc ? h('div', 'path mono', loc.path + '  ·  ' + loc.id) : null;
  }

  /** A table of rows. `columns` are header texts; cells are strings or nodes. */
  function dataTable(columns, rows) {
    var table = h('table', 'data');
    table.appendChild(h('thead', null, h('tr', null, columns.map(function (c) {
      var th = h('th', null, c);
      th.scope = 'col';
      return th;
    }))));
    table.appendChild(h('tbody', null, rows.map(function (row) {
      return h('tr', null, row.map(function (cell) { return h('td', null, cell); }));
    })));
    return h('div', 'scroll', table);
  }

  function badge(text, kind) { return h('span', 'badge' + (kind ? ' ' + kind : ''), text); }

  // ── Renderers ─────────────────────────────────────────────

  var renderers = {
    text: function (d) {
      var main = d.main;
      return [
        card('Main content', [
          facts([
            ['How it was found', methodText(main.method)],
            ['Confidence', percent(main.confidence)],
            ['Share of the page text', percent(main.share_of_document)],
            ['Link text inside it', percent(main.link_density)],
            ['Size', plural(main.content.words, 'word') + ', ' + plural(main.content.chars, 'character')],
            ['Node', main.loc ? main.loc.path : '', true],
          ]),
          textBlock(main.content, 'Main content text'),
        ]),
        card('All readable text', [
          facts([['Size', plural(d.all.words, 'word') + ', ' + plural(d.all.chars, 'character') + ', ' + plural(d.all.lines, 'line')]]),
          textBlock(d.all, 'All readable text'),
        ]),
      ];
    },

    metadata: function (d) {
      var m = d.metadata;
      var out = [card('Document', [facts([
        ['Title', m.title], ['Language', m.lang], ['Direction', m.dir], ['Encoding declared', m.charset],
        ['Description', m.description], ['Author', m.author], ['Published', m.published], ['Modified', m.modified],
        ['Canonical address', urlText(m.canonical), true], ['Base address', m.base_url, true],
        ['Robots', m.robots], ['Viewport', m.viewport], ['Generator', m.generator],
        ['Keywords', (m.keywords || []).join(', ')],
      ])])];
      function pairs(title, list) {
        if (list.length) out.push(card(title, [facts(list.map(function (p) { return [p.name, p.value]; }))]));
      }
      pairs('Open Graph', m.open_graph);
      pairs('Twitter card', m.twitter);
      function linkRows(title, list) {
        if (!list.length) return;
        out.push(card(title, [dataTable(['Address', 'Type', 'Title', 'Language', 'Sizes'], list.map(function (l) {
          return [h('span', 'mono', urlText(l.href)), l.type || '', l.title || '', l.hreflang || '', l.sizes || ''];
        }))]));
      }
      linkRows('Feeds', m.feeds);
      linkRows('Other language versions', m.alternates);
      linkRows('Icons', m.icons);
      d.json_ld.forEach(function (block, i) {
        out.push(card('Structured data block ' + (i + 1), [
          facts([
            ['Types', block.types.join(', ')],
            ['Size', core.formatBytes(block.bytes)],
            ['Problem', block.error ? 'Not valid JSON: ' + block.error : ''],
            ['Node', block.loc.path, true],
          ]),
          block.pretty ? codeBlock(block.pretty, 'Structured data ' + (i + 1)) : null,
        ]));
      });
      if (m.meta.length) {
        out.push(card('All meta tags', [dataTable(['Name', 'Set by', 'Content'], m.meta.map(function (t) {
          return [h('span', 'mono', t.name), t.kind.replace('_', '-'), t.content];
        }))]));
      }
      return out;
    },

    outline: function (d) {
      if (!d.count) return [];
      var list = h('ol', 'outline');
      d.headings.forEach(function (x) {
        var li = h('li', 'lvl' + Math.min(x.level, 6), [
          badge('H' + x.level),
          ' ',
          x.text || h('em', null, '(empty)'),
          x.source === 'aria' ? [' ', badge('role="heading"')] : null,
          x.level_jump ? [' ', badge('skips a level', 'warn')] : null,
        ]);
        li.appendChild(where(x.loc));
        list.appendChild(li);
      });
      return [card('Heading outline', [list])];
    },

    links: function (d) {
      if (!d.count) return [];
      var kinds = h('div', 'chips', d.kinds.map(function (k) {
        return badge(linkKindText(k[0]) + ': ' + core.formatCount(k[1]));
      }));
      var rows = d.links.map(function (l) {
        return [
          l.text || h('em', null, '(no name)'),
          linkKindText(l.kind),
          h('span', 'mono', urlText(l.href)),
          l.rel.join(' '),
          h('span', 'path mono', l.loc.path),
        ];
      });
      return [card('By kind', [kinds]), card('Links', [dataTable(['Name', 'Kind', 'Address', 'rel', 'Node'], rows)])];
    },

    media: function (d) {
      var out = [];
      if (d.image_count) {
        out.push(card('Images', [
          h('div', 'chips', [
            badge('Has alt text: ' + d.alt_present),
            badge('Marked decorative: ' + d.alt_empty),
            badge('No alt attribute: ' + d.alt_missing, d.alt_missing ? 'warn' : ''),
          ]),
          dataTable(['Alt text', 'Address', 'Size', 'Caption', 'Node'], d.images.map(function (img) {
            return [
              img.alt_state === 'present' ? img.alt : h('em', null, altStateText(img.alt_state)),
              h('span', 'mono', urlText(img.lazy_src || img.src) + (img.srcset.length ? '  (+' + img.srcset.length + ' in srcset)' : '')),
              img.width && img.height ? img.width + ' × ' + img.height : '',
              img.caption || '',
              h('span', 'path mono', img.loc.path),
            ];
          })),
        ]));
      }
      if (d.av_count) {
        out.push(card('Audio and video', [dataTable(['Kind', 'Address', 'Sources', 'Text tracks', 'Settings', 'Node'], d.av.map(function (a) {
          var first = a.src || (a.sources[0] && a.sources[0].src);
          return [
            a.kind,
            h('span', 'mono', urlText(first)),
            String(a.sources.length),
            a.tracks.map(function (t) { return [t.kind, t.srclang].filter(Boolean).join(' '); }).join(', '),
            [a.controls ? 'controls' : '', a.autoplay ? 'autoplay' : '', a.muted ? 'muted' : ''].filter(Boolean).join(', '),
            h('span', 'path mono', a.loc.path),
          ];
        }))]));
      }
      if (d.frame_count) {
        out.push(card('Embedded frames', [dataTable(['Kind', 'Address', 'Title', 'Sandbox', 'Node'], d.frames.map(function (f) {
          return [
            f.kind,
            h('span', 'mono', f.srcdoc ? '(inline document)' : urlText(f.src)),
            f.title || h('em', null, '(no title)'),
            f.sandbox == null ? 'not sandboxed' : (f.sandbox || 'fully sandboxed'),
            h('span', 'path mono', f.loc.path),
          ];
        }))]));
      }
      if (d.svg_count) {
        out.push(card('Inline drawings (SVG)', [dataTable(['Name', 'Role', 'Size', 'Node'], d.svgs.map(function (s) {
          return [
            s.title || s.aria_label || h('em', null, '(no name)'),
            s.role || '',
            s.width && s.height ? s.width + ' × ' + s.height : '',
            h('span', 'path mono', s.loc.path),
          ];
        }))]));
      }
      return out;
    },

    tables: function (d) {
      return d.tables.map(function (t, i) {
        var table = h('table', 'data');
        t.view.forEach(function (row) {
          var tr = h('tr');
          row.forEach(function (slot) {
            if (slot === null) { tr.appendChild(h('td', 'gap')); return; }
            if (!slot.start) return;
            var cell = h(slot.header ? 'th' : 'td', null, slot.text);
            if (slot.rowspan > 1) cell.rowSpan = slot.rowspan;
            if (slot.colspan > 1) cell.colSpan = slot.colspan;
            tr.appendChild(cell);
          });
          table.appendChild(tr);
        });
        var shown = t.shown_rows < t.rows || t.shown_cols < t.cols
          ? 'Showing the first ' + t.shown_rows + ' rows and ' + t.shown_cols + ' columns.' : '';
        return card('Table ' + (i + 1) + (t.caption ? ': ' + t.caption : ''), [
          facts([
            ['Kind', purposeText(t.purpose) + (t.nested ? ', inside another table' : '')],
            ['Size', plural(t.rows, 'row') + ' × ' + plural(t.cols, 'column') + ', ' + plural(t.cell_count, 'cell')],
            ['Header cells', String(t.header_count) + (t.head_rows ? ' (' + plural(t.head_rows, 'header row') + ')' : '')],
            ['Cells that span', t.spanning_count ? String(t.spanning_count) : ''],
            ['Cut', t.truncated ? 'The table was larger than the grid limit; the rest was left out.' : ''],
            ['Node', t.loc.path, true],
          ]),
          shown ? h('p', 'hint', shown) : null,
          h('div', 'scroll', table),
        ]);
      });
    },

    lists: function (d) {
      function build(list) {
        var tag = list.kind === 'ordered' ? 'ol' : list.kind === 'description' ? 'dl' : 'ul';
        var el = h(tag, 'xlist');
        list.items.forEach(function (item) {
          var itemTag = item.role === 'term' ? 'dt' : item.role === 'description' ? 'dd' : 'li';
          var li = h(itemTag, null, item.text || h('em', null, '(no text)'));
          if (tag === 'ol' && item.number != null) li.value = item.number;
          item.lists.forEach(function (inner) { li.appendChild(build(inner)); });
          if (item.truncated) li.appendChild(h('div', 'hint', 'Deeper lists were left out.'));
          el.appendChild(li);
        });
        return el;
      }
      var kinds = { ordered: 'Numbered list', unordered: 'Bulleted list', description: 'Description list' };
      return d.lists.map(function (list, i) {
        return card(kinds[list.kind] + ' ' + (i + 1) + ' · ' + plural(list.items.length, 'item'), [build(list), where(list.loc)]);
      });
    },

    forms: function (d) {
      return d.forms.map(function (f, i) {
        var title = f.loc ? 'Form ' + (i + 1) + (f.name || f.id ? ': ' + (f.name || f.id) : '') : 'Controls outside any form';
        var rows = f.controls.map(function (c) {
          var value = c.value_redacted ? h('em', null, 'withheld')
            : c.options.length ? plural(c.options.length, 'option')
            : c.checked != null ? (c.checked ? 'checked' : 'not checked')
            : (c.value || '');
          return [
            c.label || h('em', null, '(no label)'),
            c.label_source === 'placeholder' ? badge(labelSourceText(c.label_source), 'warn') : labelSourceText(c.label_source),
            h('span', 'mono', c.kind),
            h('span', 'mono', c.name || ''),
            [c.required ? 'required' : '', c.disabled ? 'disabled' : '', c.readonly ? 'read-only' : ''].filter(Boolean).join(', '),
            value,
            c.group || '',
          ];
        });
        return card(title, [
          f.loc ? facts([
            ['Sends to', urlText(f.action) || '(this page)', true],
            ['Method', f.method.toUpperCase()],
            ['Has a password field', f.has_password ? 'Yes' : ''],
            ['Warning', f.insecure_password_submit ? 'The password would be sent over plain http.' : ''],
            ['Node', f.loc.path, true],
          ]) : null,
          dataTable(['Label', 'Label from', 'Type', 'Name', 'State', 'Value', 'Group'], rows),
        ]);
      });
    },
  };

  function textBlock(content, label) {
    var pre = h('pre', 'code', content.text);
    pre.tabIndex = 0;
    pre.setAttribute('aria-label', label);
    return [pre, content.cut ? h('p', 'hint', 'Only the first part is shown.') : null];
  }

  function codeBlock(text, label) {
    var pre = h('pre', 'code small', text);
    pre.tabIndex = 0;
    pre.setAttribute('aria-label', label);
    return pre;
  }

  // ── Tabs ──────────────────────────────────────────────────

  var NAMES = ['text', 'metadata', 'outline', 'links', 'media', 'tables', 'lists', 'forms'];
  var docId = null;
  var current = null;
  /** Tab name → id of the document it shows. */
  var loaded = {};

  function $(id) { return document.getElementById(id); }

  function load(name) {
    if (!docId || loaded[name] === docId) return;
    var forDoc = docId;
    loaded[name] = forDoc;
    $(name + 'Status').textContent = 'Working…';
    $(name + 'Error').hidden = true;
    $(name + 'Body').textContent = '';
    core.api('GET', '/api/doc/' + forDoc + '/' + name).then(function (data) {
      if (docId !== forDoc) return;
      $(name + 'Status').textContent = summaries[name](data);
      var body = $(name + 'Body');
      renderers[name](data).forEach(function (node) {
        (Array.isArray(node) ? node : [node]).forEach(function (n) { if (n) body.appendChild(n); });
      });
    }, function (err) {
      if (docId !== forDoc) return;
      delete loaded[name];
      $(name + 'Status').textContent = '';
      $(name + 'Error').textContent = core.errorMessage(err);
      $(name + 'Error').hidden = false;
    });
  }

  function init() {}

  /** Called by the shell when a tab becomes visible. */
  function onShown(name) {
    current = NAMES.indexOf(name) >= 0 ? name : null;
    if (current) load(current);
  }

  function onDocumentChanged(doc) {
    docId = doc ? doc.id : null;
    loaded = {};
    NAMES.forEach(function (name) {
      $(name + 'Empty').hidden = !!doc;
      $(name + 'Status').textContent = '';
      $(name + 'Error').hidden = true;
      $(name + 'Body').textContent = '';
    });
    if (current) load(current);
  }

  return {
    extractTabs: { init: init, onShown: onShown, onDocumentChanged: onDocumentChanged, names: NAMES },
    ui: { h: h, card: card, facts: facts, dataTable: dataTable, badge: badge, plural: plural },
    _internals: {
      plural: plural,
      percent: percent,
      methodText: methodText,
      linkKindText: linkKindText,
      labelSourceText: labelSourceText,
      altStateText: altStateText,
      purposeText: purposeText,
      urlText: urlText,
      summaries: summaries,
      NAMES: NAMES,
    },
  };
});
