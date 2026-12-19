/**
 * DOM Tree tab (demo UI).
 *
 * Walks the document snapshot one level at a time and shows the chosen
 * node: its stable id, source path, fingerprint, attributes, text and HTML.
 *
 *   GET /api/doc/{id}/nodes?parent=N&offset=K → {parent, offset, total, children}
 *   GET /api/doc/{id}/node/{index}            → {node, attrs, fingerprint, depth, text, html, …}
 *
 * The pure helpers (`_internals`) have no DOM dependency so they can be unit
 * tested with `node --test` (see js-tests/dom.test.mjs).
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) {
    module.exports = factory(require('./core.js'));
  } else {
    root.domTab = factory(root.boCore).domTab;
  }
})(typeof self !== 'undefined' ? self : this, function (core) {
  'use strict';

  // ── Pure helpers ──────────────────────────────────────────

  /** Rows of the Node table. */
  function nodeRows(d) {
    if (!d || !d.node) return [];
    return [
      ['Kind', d.node.kind.replace('_', ' ')],
      ['Path', d.node.path || '(document)', true],
      ['Stable id', d.node.id, true],
      ['Fingerprint', d.fingerprint, true],
      ['Depth', String(d.depth)],
      ['Children', core.formatCount(d.node.child_count)],
      ['Descendants', core.formatCount(d.descendants)],
    ];
  }

  /** Note for a text or HTML block that may have been shortened by the server. */
  function lengthNote(totalChars, shownText) {
    var shown = shownText ? shownText.length : 0;
    if (!totalChars) return 'empty';
    if (shown < totalChars) return 'first ' + core.formatCount(shown - 1) + ' of ' + core.formatCount(totalChars) + ' characters';
    return core.formatCount(totalChars) + ' characters';
  }

  /** How many children are still to be listed, or 0. */
  function remaining(total, offset, listed) {
    var left = total - (offset + listed);
    return left > 0 ? left : 0;
  }

  // ── Tab ───────────────────────────────────────────────────

  var docId = null;
  var selectedRow = null;
  /** Stable id of the node shown in the detail pane, for the Edit tab. */
  var selectedId = null;

  function $(id) { return document.getElementById(id); }

  function showNode(index, row) {
    if (selectedRow) selectedRow.classList.remove('selected');
    selectedRow = row;
    row.classList.add('selected');
    core.api('GET', '/api/doc/' + docId + '/node/' + index).then(function (d) {
      selectedId = (d.node && d.node.id) || null;
      $('nodeEmpty').hidden = true;
      $('nodeDetail').hidden = false;
      core.fillFacts($('nodeFacts'), nodeRows(d));
      var attrs = (d.attrs || []).map(function (a) { return [a.name, a.value === '' ? '(empty)' : a.value, true]; });
      core.fillFacts($('nodeAttrs'), attrs.length ? attrs : [['', '']]);
      $('nodeAttrs').hidden = attrs.length === 0;
      $('nodeText').textContent = d.text;
      $('nodeTextNote').textContent = lengthNote(d.text_chars, d.text);
      $('nodeHtml').textContent = d.html;
      $('nodeHtmlNote').textContent = lengthNote(d.html_chars, d.html);
    }, function (err) {
      $('nodeEmpty').hidden = false;
      $('nodeEmpty').textContent = core.errorMessage(err);
      $('nodeDetail').hidden = true;
    });
  }

  function loadChildren(list, parentIndex, offset) {
    var forDoc = docId;
    return core.api('GET', '/api/doc/' + docId + '/nodes?parent=' + parentIndex + '&offset=' + offset).then(function (data) {
      if (forDoc !== docId) return;
      data.children.forEach(function (child) { list.appendChild(makeItem(child)); });
      var left = remaining(data.total, data.offset, data.children.length);
      if (left > 0) {
        var li = document.createElement('li');
        li.setAttribute('role', 'none');
        var more = document.createElement('button');
        more.type = 'button';
        more.className = 'more';
        more.textContent = 'Show more (' + core.formatCount(left) + ' left)';
        more.addEventListener('click', function () {
          li.remove();
          loadChildren(list, parentIndex, data.offset + data.children.length);
        });
        li.appendChild(more);
        list.appendChild(li);
      }
    });
  }

  function makeItem(node) {
    var li = document.createElement('li');
    li.setAttribute('role', 'treeitem');
    var hasChildren = node.child_count > 0;
    if (hasChildren) li.setAttribute('aria-expanded', 'false');

    var row = document.createElement('div');
    row.className = 'tree-row';
    var twisty = document.createElement('button');
    twisty.type = 'button';
    twisty.className = 'twisty';
    twisty.textContent = '▶';
    twisty.disabled = !hasChildren;
    twisty.setAttribute('aria-label', 'Expand');
    var label = document.createElement('button');
    label.type = 'button';
    label.className = 'tree-label' + (node.kind === 'element' ? '' : ' text');
    label.textContent = core.nodeLabel(node);
    row.appendChild(twisty);
    row.appendChild(label);
    li.appendChild(row);

    var group = null;
    function toggle() {
      if (!hasChildren) return;
      var open = li.getAttribute('aria-expanded') === 'true';
      if (open) {
        li.setAttribute('aria-expanded', 'false');
        twisty.textContent = '▶';
        twisty.setAttribute('aria-label', 'Expand');
        group.hidden = true;
        return;
      }
      li.setAttribute('aria-expanded', 'true');
      twisty.textContent = '▼';
      twisty.setAttribute('aria-label', 'Collapse');
      if (group) { group.hidden = false; return; }
      group = document.createElement('ul');
      group.setAttribute('role', 'group');
      li.appendChild(group);
      loadChildren(group, node.index, 0);
    }
    twisty.addEventListener('click', toggle);
    label.addEventListener('click', function () { showNode(node.index, row); });
    label.addEventListener('dblclick', toggle);
    label.addEventListener('keydown', function (e) {
      var open = li.getAttribute('aria-expanded') === 'true';
      if (e.key === 'ArrowRight' && hasChildren && !open) { e.preventDefault(); toggle(); }
      if (e.key === 'ArrowLeft' && hasChildren && open) { e.preventDefault(); toggle(); }
    });
    li._toggle = toggle;
    return li;
  }

  function onDocumentChanged(doc) {
    docId = doc ? doc.id : null;
    selectedRow = null;
    selectedId = null;
    var tree = $('domTree');
    tree.textContent = '';
    $('domEmpty').hidden = !!doc;
    $('domBody').hidden = !doc;
    $('nodeDetail').hidden = true;
    $('nodeEmpty').hidden = false;
    $('nodeEmpty').textContent = 'Choose a node.';
    if (!doc) return;
    // Open the first two levels (document → html → head/body).
    loadChildren(tree, 0, 0).then(function () {
      var items = tree.querySelectorAll(':scope > li[aria-expanded]');
      items.forEach(function (li) { if (li._toggle) li._toggle(); });
    });
  }

  return {
    domTab: {
      init: function () {},
      onDocumentChanged: onDocumentChanged,
      selectedId: function () { return selectedId; },
    },
    _internals: { nodeRows: nodeRows, lengthNote: lengthNote, remaining: remaining },
  };
});
