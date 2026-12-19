/**
 * Demo shell: tab switching and the current document.
 * Each tab is its own file exposing `window.<name>Tab` with `init()` and,
 * where it depends on the document, `onDocumentChanged(doc)`.
 */
(function () {
  'use strict';

  var tabs = Array.prototype.slice.call(document.querySelectorAll('#tabs .tab'));
  var modules = [window.domTab, window.queryTab, window.extractTabs, window.analyzeTabs, window.levelsTab];
  var currentDoc = null;

  function select(tab, focus) {
    tabs.forEach(function (t) {
      var on = t === tab;
      t.setAttribute('aria-selected', on ? 'true' : 'false');
      t.tabIndex = on ? 0 : -1;
      document.getElementById('tab-' + t.dataset.tab).hidden = !on;
    });
    if (focus) tab.focus();
    window.extractTabs.onShown(tab.dataset.tab);
    window.analyzeTabs.onShown(tab.dataset.tab);
  }

  tabs.forEach(function (tab, i) {
    tab.addEventListener('click', function () { select(tab, false); });
    tab.addEventListener('keydown', function (e) {
      var next = null;
      if (e.key === 'ArrowRight') next = tabs[(i + 1) % tabs.length];
      if (e.key === 'ArrowLeft') next = tabs[(i + tabs.length - 1) % tabs.length];
      if (e.key === 'Home') next = tabs[0];
      if (e.key === 'End') next = tabs[tabs.length - 1];
      if (next) { e.preventDefault(); select(next, true); }
    });
  });

  function onDocument(doc) {
    currentDoc = doc || null;
    var line = document.getElementById('docLine');
    if (doc) {
      line.textContent = 'Document: ' + (doc.url || 'pasted HTML') + ' · ' +
        window.boCore.formatCount(doc.stats.nodes) + ' nodes';
    } else {
      line.textContent = 'No document loaded.';
    }
    modules.forEach(function (m) { m.onDocumentChanged(doc); });
  }

  /** For tabs that make or open another document (Edit, Crawl). */
  window.boShell = {
    setDocument: onDocument,
    currentDocument: function () { return currentDoc; },
  };

  window.fetchTab.init({ onDocument: onDocument });
  modules.forEach(function (m) { m.init(); });
})();
