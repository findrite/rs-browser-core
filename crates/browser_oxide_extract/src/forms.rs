//! Forms and their controls, with the label each control is known by.
//!
//! Values of password and hidden fields are never returned: hidden fields
//! routinely carry session and anti-forgery tokens.

use std::collections::HashMap;

use browser_oxide_snapshot::DomSnapshot;
use serde::Serialize;

use crate::metadata::Pair;
use crate::text::{inline_text, inline_text_without};
use crate::util::{
    ancestor, attr_text, document_base, element_children, has_attr, html_elements, html_tag,
    id_map, is_tag, loc, Loc, UrlRef,
};

const CONTROL_TAGS: &[&str] = &["input", "select", "textarea", "button", "output"];
const CONSTRAINTS: &[&str] = &[
    "pattern",
    "min",
    "max",
    "step",
    "minlength",
    "maxlength",
    "accept",
    "inputmode",
];

/// Where a control's label came from, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelSource {
    AriaLabelledby,
    AriaLabel,
    /// `<label for="…">`
    LabelFor,
    /// A `<label>` around the control.
    LabelWrap,
    /// The text or `value` of a button.
    ButtonText,
    /// `alt` of an image button.
    Alt,
    Title,
    /// Only a placeholder: it disappears once the user types.
    Placeholder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelectOption {
    pub value: String,
    pub text: String,
    pub selected: bool,
    pub disabled: bool,
    /// Label of the surrounding `<optgroup>`.
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Control {
    pub tag: String,
    /// The control type: `text`, `email`, `checkbox`, `select-one`, `submit`…
    pub kind: String,
    pub name: Option<String>,
    pub id: Option<String>,
    pub label: Option<String>,
    pub label_source: Option<LabelSource>,
    /// Legend of the nearest `<fieldset>`.
    pub group: Option<String>,
    pub required: bool,
    pub disabled: bool,
    pub readonly: bool,
    pub multiple: bool,
    pub checked: Option<bool>,
    pub placeholder: Option<String>,
    pub autocomplete: Option<String>,
    /// The value in the markup. `None` for password and hidden fields.
    pub value: Option<String>,
    /// True when a value was present and left out.
    pub value_redacted: bool,
    pub options: Vec<SelectOption>,
    pub constraints: Vec<Pair>,
    pub loc: Loc,
}

impl Control {
    /// False for controls the user never meets (hidden fields), which need
    /// no label.
    pub fn needs_label(&self) -> bool {
        self.kind != "hidden"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Form {
    /// `None` for the group of controls that belong to no form.
    pub loc: Option<Loc>,
    pub name: Option<String>,
    pub id: Option<String>,
    pub action: Option<UrlRef>,
    /// `get`, `post` or `dialog`.
    pub method: String,
    pub enctype: Option<String>,
    pub autocomplete: Option<String>,
    pub novalidate: bool,
    pub has_password: bool,
    /// True when a form with a password field posts to a plain `http` URL.
    pub insecure_password_submit: bool,
    pub controls: Vec<Control>,
}

fn control_kind(snapshot: &DomSnapshot, index: u32, tag: &str) -> String {
    match tag {
        "input" => snapshot
            .attr(index, "type")
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "text".into()),
        "select" => if has_attr(snapshot, index, "multiple") {
            "select-multiple"
        } else {
            "select-one"
        }
        .into(),
        "button" => snapshot
            .attr(index, "type")
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| matches!(t.as_str(), "submit" | "reset" | "button"))
            .unwrap_or_else(|| "submit".into()),
        other => other.into(),
    }
}

fn label_text(snapshot: &DomSnapshot, label: u32) -> String {
    inline_text_without(snapshot, label, &|i| {
        html_tag(snapshot, i).is_some_and(|t| matches!(t, "select" | "textarea" | "button"))
    })
}

struct Labels<'a> {
    ids: HashMap<&'a str, u32>,
    /// `for` value → label element.
    by_for: HashMap<&'a str, u32>,
}

fn label_of(
    snapshot: &DomSnapshot,
    labels: &Labels<'_>,
    index: u32,
    tag: &str,
    kind: &str,
) -> (Option<String>, Option<LabelSource>) {
    let found = |text: String, source| {
        if text.is_empty() {
            None
        } else {
            Some((Some(text), Some(source)))
        }
    };
    if let Some(refs) = snapshot.attr(index, "aria-labelledby") {
        let text = refs
            .split_ascii_whitespace()
            .filter_map(|id| labels.ids.get(id))
            .map(|i| inline_text(snapshot, *i))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(hit) = found(text, LabelSource::AriaLabelledby) {
            return hit;
        }
    }
    if let Some(hit) =
        attr_text(snapshot, index, "aria-label").and_then(|t| found(t, LabelSource::AriaLabel))
    {
        return hit;
    }
    if let Some(label) = snapshot
        .attr(index, "id")
        .and_then(|id| labels.by_for.get(id))
    {
        if let Some(hit) = found(label_text(snapshot, *label), LabelSource::LabelFor) {
            return hit;
        }
    }
    if let Some(label) = ancestor(snapshot, index, &["label"]) {
        if let Some(hit) = found(label_text(snapshot, label), LabelSource::LabelWrap) {
            return hit;
        }
    }
    if tag == "button" {
        if let Some(hit) = found(inline_text(snapshot, index), LabelSource::ButtonText) {
            return hit;
        }
    }
    if matches!(kind, "submit" | "reset" | "button") && tag == "input" {
        let text = attr_text(snapshot, index, "value").unwrap_or_else(|| match kind {
            "submit" => "Submit".into(),
            "reset" => "Reset".into(),
            _ => String::new(),
        });
        if let Some(hit) = found(text, LabelSource::ButtonText) {
            return hit;
        }
    }
    if kind == "image" {
        if let Some(hit) =
            attr_text(snapshot, index, "alt").and_then(|t| found(t, LabelSource::Alt))
        {
            return hit;
        }
    }
    if let Some(hit) =
        attr_text(snapshot, index, "title").and_then(|t| found(t, LabelSource::Title))
    {
        return hit;
    }
    if let Some(hit) =
        attr_text(snapshot, index, "placeholder").and_then(|t| found(t, LabelSource::Placeholder))
    {
        return hit;
    }
    (None, None)
}

fn options_of(snapshot: &DomSnapshot, select: u32) -> Vec<SelectOption> {
    let mut out = Vec::new();
    let mut push = |option: u32, group: Option<String>, group_disabled: bool| {
        let text = attr_text(snapshot, option, "label")
            .unwrap_or_else(|| crate::text::one_line(&snapshot.text_content(option)));
        out.push(SelectOption {
            value: attr_text(snapshot, option, "value").unwrap_or_else(|| text.clone()),
            text,
            selected: has_attr(snapshot, option, "selected"),
            disabled: group_disabled || has_attr(snapshot, option, "disabled"),
            group,
        });
    };
    for child in element_children(snapshot, select) {
        if is_tag(snapshot, child, "option") {
            push(child, None, false);
        } else if is_tag(snapshot, child, "optgroup") {
            let group = attr_text(snapshot, child, "label");
            let disabled = has_attr(snapshot, child, "disabled");
            for option in element_children(snapshot, child) {
                if is_tag(snapshot, option, "option") {
                    push(option, group.clone(), disabled);
                }
            }
        }
    }
    out
}

fn control(snapshot: &DomSnapshot, labels: &Labels<'_>, index: u32, tag: &str) -> Control {
    let kind = control_kind(snapshot, index, tag);
    let (label, label_source) = label_of(snapshot, labels, index, tag, &kind);
    let secret = matches!(kind.as_str(), "password" | "hidden");
    let raw_value = match tag {
        "textarea" => {
            Some(crate::util::clean(&snapshot.text_content(index))).filter(|t| !t.is_empty())
        }
        "select" => None,
        _ => attr_text(snapshot, index, "value"),
    };
    let group = ancestor(snapshot, index, &["fieldset"]).and_then(|fieldset| {
        element_children(snapshot, fieldset)
            .into_iter()
            .find(|c| is_tag(snapshot, *c, "legend"))
            .map(|c| inline_text(snapshot, c))
            .filter(|t| !t.is_empty())
    });
    Control {
        tag: tag.to_string(),
        name: attr_text(snapshot, index, "name"),
        id: attr_text(snapshot, index, "id"),
        label,
        label_source,
        group,
        required: has_attr(snapshot, index, "required"),
        disabled: has_attr(snapshot, index, "disabled"),
        readonly: has_attr(snapshot, index, "readonly"),
        multiple: has_attr(snapshot, index, "multiple"),
        checked: matches!(kind.as_str(), "checkbox" | "radio")
            .then(|| has_attr(snapshot, index, "checked")),
        placeholder: attr_text(snapshot, index, "placeholder"),
        autocomplete: attr_text(snapshot, index, "autocomplete"),
        value_redacted: secret && raw_value.is_some(),
        value: if secret { None } else { raw_value },
        options: if tag == "select" {
            options_of(snapshot, index)
        } else {
            Vec::new()
        },
        constraints: CONSTRAINTS
            .iter()
            .filter_map(|name| {
                attr_text(snapshot, index, name).map(|value| Pair {
                    name: (*name).to_string(),
                    value,
                })
            })
            .collect(),
        kind,
        loc: loc(snapshot, index),
    }
}

/// Every form in document order, then one entry without a `loc` for the
/// controls that belong to no form (when there are any).
pub fn extract_forms(snapshot: &DomSnapshot) -> Vec<Form> {
    let base = document_base(snapshot);
    let labels = Labels {
        ids: id_map(snapshot),
        by_for: {
            let mut map = HashMap::new();
            for (index, tag) in html_elements(snapshot) {
                if tag == "label" {
                    if let Some(target) = snapshot.attr(index, "for") {
                        map.entry(target).or_insert(index);
                    }
                }
            }
            map
        },
    };

    let mut forms: Vec<(u32, Form)> = Vec::new();
    for (index, tag) in html_elements(snapshot) {
        if tag != "form" {
            continue;
        }
        let method = snapshot
            .attr(index, "method")
            .map(|m| m.trim().to_ascii_lowercase())
            .filter(|m| matches!(m.as_str(), "get" | "post" | "dialog"))
            .unwrap_or_else(|| "get".into());
        forms.push((
            index,
            Form {
                loc: Some(loc(snapshot, index)),
                name: attr_text(snapshot, index, "name"),
                id: attr_text(snapshot, index, "id"),
                action: UrlRef::from_attr(snapshot, index, "action", base.as_ref()),
                method,
                enctype: attr_text(snapshot, index, "enctype"),
                autocomplete: attr_text(snapshot, index, "autocomplete"),
                novalidate: has_attr(snapshot, index, "novalidate"),
                has_password: false,
                insecure_password_submit: false,
                controls: Vec::new(),
            },
        ));
    }

    let mut loose = Vec::new();
    for (index, tag) in html_elements(snapshot) {
        if !CONTROL_TAGS.contains(&tag) {
            continue;
        }
        // The `form` attribute names the owner; otherwise it is the nearest
        // form ancestor.
        let owner = match snapshot.attr(index, "form") {
            Some(id) => labels
                .ids
                .get(id)
                .copied()
                .filter(|i| is_tag(snapshot, *i, "form")),
            None => ancestor(snapshot, index, &["form"]),
        };
        let item = control(snapshot, &labels, index, tag);
        match owner.and_then(|o| forms.iter_mut().find(|(i, _)| *i == o)) {
            Some((_, form)) => form.controls.push(item),
            None => loose.push(item),
        }
    }

    let mut out: Vec<Form> = forms.into_iter().map(|(_, f)| f).collect();
    if !loose.is_empty() {
        out.push(Form {
            loc: None,
            name: None,
            id: None,
            action: None,
            method: "get".into(),
            enctype: None,
            autocomplete: None,
            novalidate: false,
            has_password: false,
            insecure_password_submit: false,
            controls: loose,
        });
    }
    for form in &mut out {
        form.has_password = form.controls.iter().any(|c| c.kind == "password");
        let target_scheme = form
            .action
            .as_ref()
            .and_then(|a| a.scheme.clone())
            .or_else(|| base.as_ref().map(|b| b.scheme().to_string()));
        form.insecure_password_submit =
            form.has_password && target_scheme.as_deref() == Some("http");
    }
    out
}
