//! Level 4: read a picture of the page.
//!
//! This crate holds no model. The picture goes to an OCR service the host
//! runs (the same `POST /ocr-detect` contract as the office document
//! service), and what comes back is turned into a document like any
//! other, so the extractors and the structure builder work on it
//! unchanged. Every line keeps its box.
//!
//! A picture of a page can show private content, so by default the
//! service must be on this machine.

use std::time::{Duration, Instant};

use browser_oxide_snapshot::{snapshot_from_html, BBox, Backend, DomSnapshot, SnapshotOptions};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct VisionOptions {
    /// Base address of the OCR service, for example `http://127.0.0.1:3101`.
    pub endpoint: String,
    /// Language code the service knows (`en`…).
    pub language: String,
    pub timeout: Duration,
    /// Allow a service that is not on this machine.
    pub allow_remote: bool,
    /// Lines the service scores below this are left out.
    pub min_score: f32,
}

impl VisionOptions {
    pub fn local(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            language: "en".into(),
            timeout: Duration::from_secs(120),
            allow_remote: false,
            min_score: 0.5,
        }
    }
}

/// One line of text read from the picture, in CSS pixels of the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisionLine {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The detector's score for the line's box, 0 to 1. It says how sure
    /// the service is that there is text here, not that it read it right.
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisionRead {
    pub lines: Vec<VisionLine>,
    /// Boxes the service found but could not read, or scored too low.
    pub unread: usize,
    pub detection_model: Option<String>,
    pub recognition_model: Option<String>,
    pub image_width: u32,
    pub image_height: u32,
    /// Picture pixels per CSS pixel.
    pub scale: f64,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionError {
    /// The endpoint is not an `http(s)` address on this machine.
    EndpointRefused(String),
    NotAPicture,
    Service(String),
    Timeout(u64),
}

impl std::fmt::Display for VisionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VisionError::EndpointRefused(why) => write!(f, "the OCR endpoint was refused: {why}"),
            VisionError::NotAPicture => write!(f, "the picture is not a PNG"),
            VisionError::Service(message) => write!(f, "the OCR service failed: {message}"),
            VisionError::Timeout(ms) => write!(f, "the OCR service did not answer in {ms} ms"),
        }
    }
}

#[derive(Deserialize)]
struct ServiceBox {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    #[serde(default)]
    score: f32,
    #[serde(default)]
    ocr_text: String,
    #[serde(default)]
    reading_order: Option<u32>,
}

#[derive(Deserialize)]
struct ServiceAnswer {
    #[serde(default)]
    boxes: Vec<ServiceBox>,
    image_width: u32,
    image_height: u32,
    #[serde(default)]
    detection_model: Option<String>,
    #[serde(default)]
    recognition_model: Option<String>,
}

fn check_endpoint(options: &VisionOptions) -> Result<url::Url, VisionError> {
    let url = url::Url::parse(options.endpoint.trim())
        .map_err(|e| VisionError::EndpointRefused(e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(VisionError::EndpointRefused("not an http address".into()));
    }
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if !local && !options.allow_remote {
        return Err(VisionError::EndpointRefused(
            "the service is not on this machine, and a picture of a page may show private content"
                .into(),
        ));
    }
    url.join("ocr-detect")
        .map_err(|e| VisionError::EndpointRefused(e.to_string()))
}

/// Read a PNG of a page. `page_width` is the page's width in CSS pixels,
/// which sets the scale of the boxes.
pub async fn read_picture(
    png: &[u8],
    page_width: f64,
    options: &VisionOptions,
) -> Result<VisionRead, VisionError> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(VisionError::NotAPicture);
    }
    let mut endpoint = check_endpoint(options)?;
    endpoint
        .query_pairs_mut()
        .append_pair("level", "line")
        .append_pair("language", &options.language);
    let started = Instant::now();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(options.timeout)
        .build()
        .map_err(|e| VisionError::Service(e.to_string()))?;
    let response = client
        .post(endpoint)
        .header("content-type", "image/png")
        .body(png.to_vec())
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                VisionError::Timeout(options.timeout.as_millis() as u64)
            } else {
                VisionError::Service(e.to_string())
            }
        })?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .map_err(|e| VisionError::Service(e.to_string()))?;
    if !status.is_success() {
        let message = String::from_utf8_lossy(&body)
            .chars()
            .take(300)
            .collect::<String>();
        return Err(VisionError::Service(format!("{status}: {message}")));
    }
    let answer: ServiceAnswer =
        serde_json::from_slice(&body).map_err(|e| VisionError::Service(e.to_string()))?;
    Ok(read_from_answer(
        answer,
        page_width,
        options.min_score,
        started,
    ))
}

fn read_from_answer(
    mut answer: ServiceAnswer,
    page_width: f64,
    min_score: f32,
    started: Instant,
) -> VisionRead {
    let scale = if page_width > 0.0 && answer.image_width > 0 {
        f64::from(answer.image_width) / page_width
    } else {
        1.0
    };
    answer.boxes.sort_by(|a, b| {
        match (a.reading_order, b.reading_order) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => std::cmp::Ordering::Equal,
        }
        .then(a.top.total_cmp(&b.top))
        .then(a.left.total_cmp(&b.left))
    });
    let total = answer.boxes.len();
    let lines: Vec<VisionLine> = answer
        .boxes
        .into_iter()
        .filter(|b| b.score >= min_score)
        .filter_map(|b| {
            let text: String = b
                .ocr_text
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .to_string();
            (!text.is_empty()).then(|| VisionLine {
                text,
                x: b.left / scale,
                y: b.top / scale,
                width: b.width / scale,
                height: b.height / scale,
                score: b.score,
            })
        })
        .collect();
    VisionRead {
        unread: total - lines.len(),
        lines,
        detection_model: answer.detection_model,
        recognition_model: answer.recognition_model,
        image_width: answer.image_width,
        image_height: answer.image_height,
        scale,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// A document made of the lines that were read: one paragraph per line, in
/// reading order, each with its box. Its backend is `vision`. The text is
/// what a model read from a picture and can be wrong.
pub fn vision_snapshot(
    read: &VisionRead,
    url: Option<&str>,
    title: Option<&str>,
) -> (DomSnapshot, String) {
    let mut html = String::from("<!DOCTYPE html><html><head><title>");
    escape(title.unwrap_or(""), &mut html);
    html.push_str("</title></head><body><main data-source=\"vision\">");
    for line in &read.lines {
        html.push_str("<p>");
        escape(&line.text, &mut html);
        html.push_str("</p>");
    }
    html.push_str("</main></body></html>");
    let mut snapshot = snapshot_from_html(&html, url, &SnapshotOptions::default());
    snapshot.source.backend = Backend::Vision;
    let mut lines = read.lines.iter();
    for node in &mut snapshot.nodes {
        if node.tag.as_deref() == Some("p") {
            if let Some(line) = lines.next() {
                node.bbox = Some(BBox {
                    x: line.x,
                    y: line.y,
                    width: line.width,
                    height: line.height,
                    from: Backend::Vision,
                });
            }
        }
    }
    (snapshot, html)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(json: &str) -> ServiceAnswer {
        serde_json::from_str(json).expect("answer")
    }

    #[test]
    fn only_a_service_on_this_machine_is_used_by_default() {
        for local in [
            "http://127.0.0.1:3101",
            "http://localhost:9/",
            "http://[::1]:80",
        ] {
            let url = check_endpoint(&VisionOptions::local(local)).expect(local);
            assert!(url.path().ends_with("/ocr-detect"));
        }
        for refused in [
            "http://192.168.1.5:3101",
            "https://ocr.example.com",
            "file:///tmp/x",
            "not a url",
            "http://127.0.0.1.example.com",
        ] {
            assert!(
                check_endpoint(&VisionOptions::local(refused)).is_err(),
                "{refused}"
            );
        }
        let mut remote = VisionOptions::local("https://ocr.example.com");
        remote.allow_remote = true;
        assert!(check_endpoint(&remote).is_ok());
    }

    #[tokio::test]
    async fn a_body_that_is_not_a_png_is_not_sent() {
        let options = VisionOptions::local("http://127.0.0.1:1");
        assert_eq!(
            read_picture(b"GIF89a", 100.0, &options).await,
            Err(VisionError::NotAPicture)
        );
    }

    #[test]
    fn lines_are_scaled_ordered_and_filtered() {
        let read = read_from_answer(
            answer(
                r#"{"image_width":200,"image_height":100,"detection_model":"d","boxes":[
                 {"left":20,"top":60,"width":100,"height":20,"score":0.9,"ocr_text":"second","reading_order":2},
                 {"left":20,"top":10,"width":80,"height":20,"score":0.9,"ocr_text":" first ","reading_order":1},
                 {"left":0,"top":0,"width":5,"height":5,"score":0.2,"ocr_text":"noise","reading_order":3},
                 {"left":0,"top":90,"width":5,"height":5,"score":0.9,"ocr_text":"","reading_order":4}]}"#,
            ),
            100.0,
            0.5,
            Instant::now(),
        );
        assert_eq!(read.scale, 2.0);
        let texts: Vec<&str> = read.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["first", "second"]);
        assert_eq!(read.unread, 2);
        assert_eq!((read.lines[0].x, read.lines[0].y), (10.0, 5.0));
        assert_eq!((read.lines[0].width, read.lines[0].height), (40.0, 10.0));
    }

    #[test]
    fn read_lines_become_a_document_and_stay_text() {
        let read = read_from_answer(
            answer(
                r#"{"image_width":100,"image_height":100,"boxes":[
                 {"left":1,"top":2,"width":3,"height":4,"score":0.9,"ocr_text":"<script>alert(1)</script>"},
                 {"left":5,"top":20,"width":7,"height":8,"score":0.9,"ocr_text":"a & b"}]}"#,
            ),
            100.0,
            0.5,
            Instant::now(),
        );
        let (snapshot, html) =
            vision_snapshot(&read, Some("https://example.test/"), Some("T </title>"));
        assert_eq!(snapshot.source.backend, Backend::Vision);
        assert!(snapshot.query_all("script").expect("query").is_empty());
        let paragraphs = snapshot.query_all("p").expect("query");
        assert_eq!(paragraphs.len(), 2);
        assert_eq!(
            snapshot.text_content(paragraphs[0]),
            "<script>alert(1)</script>"
        );
        assert_eq!(snapshot.text_content(paragraphs[1]), "a & b");
        let bbox = snapshot
            .node(paragraphs[1])
            .and_then(|n| n.bbox)
            .expect("bbox");
        assert_eq!(
            (bbox.x, bbox.y, bbox.width, bbox.height),
            (5.0, 20.0, 7.0, 8.0)
        );
        assert_eq!(bbox.from, Backend::Vision);
        assert!(html.contains("&lt;script&gt;"));
    }
}
