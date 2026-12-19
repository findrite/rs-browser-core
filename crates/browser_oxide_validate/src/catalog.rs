//! The rule catalogue.

use crate::model::{RuleInfo, Severity, StandardRef};

pub(crate) const DOCUMENT_TITLE: &str = "document-title";
pub(crate) const DOCUMENT_LANG: &str = "document-lang";
pub(crate) const IMAGE_ALT: &str = "image-alt";
pub(crate) const HEADING_H1: &str = "heading-h1";
pub(crate) const HEADING_ORDER: &str = "heading-order";
pub(crate) const HEADING_EMPTY: &str = "heading-empty";
pub(crate) const LINK_NAME: &str = "link-name";
pub(crate) const LINK_GENERIC_TEXT: &str = "link-generic-text";
pub(crate) const LINK_SCRIPT_HREF: &str = "link-script-href";
pub(crate) const CONTROL_LABEL: &str = "control-label";
pub(crate) const PASSWORD_INSECURE_SUBMIT: &str = "password-insecure-submit";
pub(crate) const TABLE_HEADERS: &str = "table-headers";
pub(crate) const TABLE_CAPTION: &str = "table-caption";
pub(crate) const DUPLICATE_ID: &str = "duplicate-id";
pub(crate) const FRAME_TITLE: &str = "frame-title";
pub(crate) const VIEWPORT_ZOOM: &str = "viewport-zoom";
pub(crate) const META_REFRESH: &str = "meta-refresh";
pub(crate) const TABINDEX_POSITIVE: &str = "tabindex-positive";
pub(crate) const MEDIA_AUTOPLAY: &str = "media-autoplay";
pub(crate) const SNAPSHOT_TRUNCATED: &str = "snapshot-truncated";

const WCAG: &str = "WCAG 2.2";

fn wcag(clause: &'static str) -> StandardRef {
    StandardRef {
        standard: WCAG,
        clause,
        relation: "requirement",
    }
}

fn impact(clause: &'static str) -> StandardRef {
    StandardRef {
        standard: WCAG,
        clause,
        relation: "impact",
    }
}

fn rule(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    severity: Severity,
    standards: Vec<StandardRef>,
) -> RuleInfo {
    RuleInfo {
        id,
        title,
        description,
        severity,
        standards,
    }
}

pub(crate) fn all() -> Vec<RuleInfo> {
    use Severity::{Advisory, Error, Warning};
    vec![
        rule(
            DOCUMENT_TITLE,
            "The page has a title",
            "The document has a <title> element in its head with text in it.",
            Error,
            vec![wcag("2.4.2")],
        ),
        rule(
            DOCUMENT_LANG,
            "The page states its language",
            "The <html> element has a lang attribute that is a well-formed language tag.",
            Error,
            vec![wcag("3.1.1")],
        ),
        rule(
            IMAGE_ALT,
            "Images have a text alternative",
            "Every <img> has an alt attribute; an image that is the only content of a link has a non-empty one; an alt that looks like a file name or a placeholder is flagged for review.",
            Error,
            vec![wcag("1.1.1")],
        ),
        rule(
            HEADING_H1,
            "The page has a top-level heading",
            "A document that uses headings has at least one of level 1.",
            Advisory,
            vec![impact("1.3.1"), impact("2.4.6")],
        ),
        rule(
            HEADING_ORDER,
            "Heading levels do not skip",
            "A heading is at most one level deeper than the heading before it.",
            Warning,
            vec![impact("1.3.1")],
        ),
        rule(
            HEADING_EMPTY,
            "Headings have text",
            "Every heading has text content.",
            Error,
            vec![wcag("1.3.1"), wcag("2.4.6")],
        ),
        rule(
            LINK_NAME,
            "Links have text",
            "Every link has text, an aria-label, an image with alt text or a title.",
            Error,
            vec![wcag("2.4.4"), wcag("4.1.2")],
        ),
        rule(
            LINK_GENERIC_TEXT,
            "Link text says where the link goes",
            "Link text such as \"click here\" or \"read more\" is flagged for review.",
            Advisory,
            vec![impact("2.4.4")],
        ),
        rule(
            LINK_SCRIPT_HREF,
            "Links have a real destination",
            "A link whose href is a javascript: URL is flagged for review.",
            Advisory,
            vec![impact("2.4.4"), impact("4.1.2")],
        ),
        rule(
            CONTROL_LABEL,
            "Form controls have a label",
            "Every form control a person meets has a label; a placeholder or title used as the only label is flagged for review.",
            Error,
            vec![wcag("1.3.1"), wcag("3.3.2"), wcag("4.1.2")],
        ),
        rule(
            PASSWORD_INSECURE_SUBMIT,
            "Passwords are not sent over plain HTTP",
            "A form with a password field does not submit to an http: address.",
            Error,
            vec![],
        ),
        rule(
            TABLE_HEADERS,
            "Data tables have header cells",
            "A data table has at least one header cell. Tables marked as layout are skipped; a table with no headers and no caption is flagged for review.",
            Error,
            vec![wcag("1.3.1")],
        ),
        rule(
            TABLE_CAPTION,
            "Data tables have a caption",
            "A data table without a <caption> is flagged for review.",
            Advisory,
            vec![impact("1.3.1")],
        ),
        rule(
            DUPLICATE_ID,
            "id values are unique",
            "No two elements share an id value.",
            Warning,
            vec![impact("4.1.1"), impact("1.3.1")],
        ),
        rule(
            FRAME_TITLE,
            "Frames have a title",
            "Every <iframe> has a title or an aria-label.",
            Error,
            vec![wcag("4.1.2")],
        ),
        rule(
            VIEWPORT_ZOOM,
            "Zoom is not disabled",
            "The viewport meta tag does not set user-scalable=no or a maximum-scale below 2.",
            Error,
            vec![wcag("1.4.4")],
        ),
        rule(
            META_REFRESH,
            "The page does not refresh on a timer",
            "No <meta http-equiv=\"refresh\"> reloads or redirects the page after a delay.",
            Warning,
            vec![wcag("2.2.1")],
        ),
        rule(
            TABINDEX_POSITIVE,
            "No positive tabindex",
            "No element has a tabindex above 0, which takes it out of the natural focus order.",
            Warning,
            vec![impact("2.4.3")],
        ),
        rule(
            MEDIA_AUTOPLAY,
            "Media does not start with sound by itself",
            "An <audio> or <video> with autoplay and without muted is flagged for review.",
            Warning,
            vec![impact("1.4.2")],
        ),
        rule(
            SNAPSHOT_TRUNCATED,
            "The whole document was read",
            "When the snapshot was cut at its node limit, the results cover only the part that was read.",
            Advisory,
            vec![],
        ),
    ]
}
