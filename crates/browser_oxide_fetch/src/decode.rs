//! Turn response bytes into text.

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    /// The encoding that was used, for example `UTF-8` or `windows-1252`.
    pub encoding: &'static str,
    /// True when some bytes were not valid in that encoding.
    pub had_errors: bool,
}

/// Decode an HTML body. The encoding comes from, in order: a byte-order
/// mark, the `charset` of the `Content-Type` header, a `<meta>` declaration
/// in the first 1024 bytes, then UTF-8 when the bytes are valid UTF-8, and
/// windows-1252 otherwise.
pub fn decode_html(body: &[u8], content_type: Option<&str>) -> DecodedText {
    let encoding = Encoding::for_bom(body)
        .map(|(e, _)| e)
        .or_else(|| content_type.and_then(charset_param).and_then(label))
        .or_else(|| meta_charset(&body[..body.len().min(1024)]).and_then(|l| label(&l)))
        .unwrap_or_else(|| {
            if std::str::from_utf8(body).is_ok() {
                UTF_8
            } else {
                WINDOWS_1252
            }
        });
    let (text, used, had_errors) = encoding.decode(body);
    DecodedText {
        text: text.into_owned(),
        encoding: used.name(),
        had_errors,
    }
}

fn label(name: &str) -> Option<&'static Encoding> {
    Encoding::for_label(name.trim().as_bytes())
}

/// The `charset` parameter of a `Content-Type` value.
fn charset_param(content_type: &str) -> Option<&str> {
    content_type.split(';').skip(1).find_map(|part| {
        let (key, value) = part.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches(|c| c == '"' || c == '\''))
    })
}

/// The charset declared by `<meta charset=…>` or
/// `<meta http-equiv="content-type" content="…; charset=…">`.
fn meta_charset(head: &[u8]) -> Option<String> {
    let lower = String::from_utf8_lossy(head).to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(start) = rest.find("<meta") {
        let tag_end = rest[start..].find('>').map_or(rest.len(), |e| start + e);
        let tag = &rest[start..tag_end];
        if let Some(pos) = tag.find("charset") {
            let after = tag[pos + "charset".len()..].trim_start();
            if let Some(value) = after.strip_prefix('=') {
                let value = value.trim_start().trim_start_matches(['"', '\'']);
                let end = value
                    .find(|c: char| {
                        c == '"' || c == '\'' || c == ';' || c == '/' || c.is_whitespace()
                    })
                    .unwrap_or(value.len());
                if end > 0 {
                    return Some(value[..end].to_string());
                }
            }
        }
        rest = &rest[tag_end..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_charset() {
        let d = decode_html(b"caf\xe9", Some("text/html; charset=ISO-8859-1"));
        assert_eq!(d.text, "café");
        assert_eq!(d.encoding, "windows-1252");
        assert!(!d.had_errors);
        let quoted = decode_html(b"caf\xe9", Some("text/html; Charset=\"latin1\""));
        assert_eq!(quoted.text, "café");
    }

    #[test]
    fn meta_charset_forms() {
        let a = decode_html(
            b"<meta charset=\"windows-1251\"><p>\xcf\xf0\xe8\xe2\xe5\xf2",
            None,
        );
        assert!(a.text.ends_with("Привет"), "{}", a.text);
        let b = decode_html(
            b"<META HTTP-EQUIV='Content-Type' CONTENT='text/html; charset=shift_jis'>\x82\xb1\x82\xf1",
            None,
        );
        assert_eq!(b.encoding, "Shift_JIS");
        assert!(b.text.ends_with("こん"));
    }

    #[test]
    fn bom_beats_the_header() {
        let d = decode_html(
            b"\xef\xbb\xbfcaf\xc3\xa9",
            Some("text/html; charset=iso-8859-1"),
        );
        assert_eq!(d.text, "café");
        assert_eq!(d.encoding, "UTF-8");
    }

    #[test]
    fn default_is_utf8_then_windows_1252() {
        assert_eq!(decode_html("naïve".as_bytes(), None).encoding, "UTF-8");
        let legacy = decode_html(b"na\xefve", Some("text/html"));
        assert_eq!(legacy.text, "naïve");
        assert_eq!(legacy.encoding, "windows-1252");
    }

    #[test]
    fn unknown_label_falls_through() {
        let d = decode_html(b"plain", Some("text/html; charset=not-a-charset"));
        assert_eq!(d.text, "plain");
        assert_eq!(d.encoding, "UTF-8");
    }

    #[test]
    fn invalid_bytes_are_reported() {
        let d = decode_html(b"ok \xff\xfe bad", Some("text/html; charset=utf-8"));
        assert!(d.had_errors);
        assert!(d.text.contains('\u{fffd}'));
    }
}
