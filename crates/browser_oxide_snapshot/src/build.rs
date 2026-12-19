//! Build a [`DomSnapshot`] from HTML or from a parsed [`Dom`].

use std::collections::HashMap;

use crate::dom::{Dom, NodeData, NodeId};
use crate::hash::{hex, Fnv};
use crate::model::{Attr, Backend, DomSnapshot, NodeKind, SnapNode, Source, SNAPSHOT_VERSION};

/// Longest full path from the root; deeper nodes get a path anchored on
/// their parent's id (`#n0123…/div[1]`).
const MAX_PATH_LEN: usize = 2048;

/// Limits for building a snapshot.
#[derive(Debug, Clone)]
pub struct SnapshotOptions {
    /// Stop after this many nodes and mark the snapshot truncated.
    pub max_nodes: usize,
    /// Keep comment nodes.
    pub keep_comments: bool,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self {
            max_nodes: 500_000,
            keep_comments: true,
        }
    }
}

/// Parse HTML (no scripts run) and snapshot it.
pub fn snapshot_from_html(html: &str, url: Option<&str>, options: &SnapshotOptions) -> DomSnapshot {
    let dom = crate::html_parser::parse_html(html);
    snapshot_from_dom(
        &dom,
        Source {
            url: url.map(str::to_string),
            backend: Backend::Static,
            frame: None,
        },
        options,
    )
}

/// Snapshot a parsed DOM.
pub fn snapshot_from_dom(dom: &Dom, source: Source, options: &SnapshotOptions) -> DomSnapshot {
    let mut nodes: Vec<SnapNode> = Vec::new();
    let mut truncated = false;

    // (dom node, snapshot parent, path of the parent)
    let mut stack: Vec<(NodeId, Option<u32>)> = vec![(NodeId::DOCUMENT, None)];
    // Per parent: how many children of each step name were seen so far.
    let mut counters: HashMap<u32, HashMap<String, u32>> = HashMap::new();

    while let Some((dom_id, parent)) = stack.pop() {
        let Some(node) = dom.get(dom_id) else {
            continue;
        };

        let (kind, tag, ns, attrs, text) = match &node.data {
            NodeData::Document => (NodeKind::Document, None, None, Vec::new(), None),
            NodeData::DocumentType { name, .. } => (
                NodeKind::Doctype,
                Some(name.clone()),
                None,
                Vec::new(),
                None,
            ),
            NodeData::Element(el) => {
                let attrs = el
                    .attrs
                    .iter()
                    .map(|a| Attr {
                        name: match &a.name.ns {
                            Some(ns) if !ns.is_empty() => {
                                format!("{}:{}", short_ns(ns), a.name.local)
                            }
                            _ => a.name.local.clone(),
                        },
                        value: a.value.clone(),
                    })
                    .collect();
                let ns = el
                    .name
                    .ns
                    .as_deref()
                    .map(short_ns)
                    .filter(|n| *n != "html" && !n.is_empty())
                    .map(str::to_string);
                (
                    NodeKind::Element,
                    Some(el.name.local.to_ascii_lowercase()),
                    ns,
                    attrs,
                    None,
                )
            }
            NodeData::Text(t) => (NodeKind::Text, None, None, Vec::new(), Some(t.clone())),
            NodeData::Comment(t) => {
                if !options.keep_comments {
                    continue;
                }
                (NodeKind::Comment, None, None, Vec::new(), Some(t.clone()))
            }
            NodeData::ProcessingInstruction { data, .. } => {
                if !options.keep_comments {
                    continue;
                }
                (
                    NodeKind::Comment,
                    None,
                    None,
                    Vec::new(),
                    Some(data.clone()),
                )
            }
            NodeData::DocumentFragment => (NodeKind::Fragment, None, None, Vec::new(), None),
            NodeData::ShadowRoot { .. } => (NodeKind::ShadowRoot, None, None, Vec::new(), None),
        };

        if nodes.len() >= options.max_nodes {
            truncated = true;
            break;
        }

        let index = nodes.len() as u32;
        let path = match parent {
            None => String::new(),
            Some(p) => {
                let step = match kind {
                    NodeKind::Element => tag.clone().unwrap_or_default(),
                    NodeKind::Text => "text()".to_string(),
                    NodeKind::Comment => "comment()".to_string(),
                    NodeKind::Doctype => "doctype()".to_string(),
                    NodeKind::ShadowRoot => "shadow-root()".to_string(),
                    NodeKind::Fragment => "fragment()".to_string(),
                    NodeKind::Document => "document()".to_string(),
                };
                let n = counters
                    .entry(p)
                    .or_default()
                    .entry(step.clone())
                    .or_insert(0);
                *n += 1;
                let parent_node = &nodes[p as usize];
                if parent_node.path.len() < MAX_PATH_LEN {
                    format!("{}/{}[{}]", parent_node.path, step, n)
                } else {
                    // Very deep nesting: anchor on the parent's id so paths
                    // stay short instead of growing with the depth.
                    format!("#{}/{}[{}]", parent_node.id, step, n)
                }
            }
        };
        let mut id_hash = Fnv::new();
        id_hash.field(&path);
        let id = format!("n{}", hex(id_hash.finish()));

        if let Some(p) = parent {
            nodes[p as usize].children.push(index);
        }
        nodes.push(SnapNode {
            id,
            kind,
            tag,
            ns,
            attrs,
            text,
            parent,
            children: Vec::new(),
            path,
            fingerprint: String::new(),
            bbox: None,
        });

        // Children, pushed in reverse so they pop in document order. A shadow
        // root comes first. The sibling walk is bounded so a damaged sibling
        // list cannot loop.
        let mut kids: Vec<NodeId> = Vec::new();
        if let NodeData::Element(el) = &node.data {
            if let Some(sr) = el.shadow_root {
                kids.push(sr);
            }
        }
        let mut child = node.first_child;
        let mut guard = 0usize;
        while let Some(c) = child {
            kids.push(c);
            guard += 1;
            if guard > options.max_nodes {
                truncated = true;
                break;
            }
            child = dom.get(c).and_then(|n| n.next_sibling);
        }
        for k in kids.into_iter().rev() {
            stack.push((k, Some(index)));
        }
    }
    drop(counters);

    // Fingerprints bottom-up. Children always have a higher index than their
    // parent, so a reverse pass sees every child before its parent.
    let mut prints: Vec<u64> = vec![0; nodes.len()];
    for i in (0..nodes.len()).rev() {
        let node = &nodes[i];
        let mut h = Fnv::new();
        h.field(match node.kind {
            NodeKind::Document => "D",
            NodeKind::Doctype => "Y",
            NodeKind::Element => "E",
            NodeKind::Text => "T",
            NodeKind::Comment => "C",
            NodeKind::ShadowRoot => "S",
            NodeKind::Fragment => "F",
        });
        h.field(node.tag.as_deref().unwrap_or(""));
        h.field(node.ns.as_deref().unwrap_or(""));
        let mut attrs: Vec<(&str, &str)> = node
            .attrs
            .iter()
            .map(|a| (a.name.as_str(), a.value.as_str()))
            .collect();
        attrs.sort_unstable();
        for (k, v) in attrs {
            h.field(k);
            h.field(v);
        }
        h.field(node.text.as_deref().unwrap_or(""));
        for c in &node.children {
            h.write(&prints[*c as usize].to_le_bytes());
        }
        prints[i] = h.finish();
    }
    for (node, print) in nodes.iter_mut().zip(prints) {
        node.fingerprint = hex(print);
    }

    DomSnapshot {
        version: SNAPSHOT_VERSION.to_string(),
        source,
        nodes,
        truncated,
    }
}

/// Short name for the namespaces HTML documents use.
fn short_ns(ns: &str) -> &str {
    match ns {
        "http://www.w3.org/1999/xhtml" => "html",
        "http://www.w3.org/2000/svg" => "svg",
        "http://www.w3.org/1998/Math/MathML" => "mathml",
        "http://www.w3.org/1999/xlink" => "xlink",
        "http://www.w3.org/XML/1998/namespace" => "xml",
        "http://www.w3.org/2000/xmlns/" => "xmlns",
        other => other,
    }
}
