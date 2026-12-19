//! The demo API, called in-process.

use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

fn app() -> Router {
    let state = browser_oxide_demo::AppState::new().unwrap();
    let static_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static");
    browser_oxide_demo::app(state, &static_dir)
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(uri);
    let request = match body {
        Some(body) => request
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => request.body(Body::empty()).unwrap(),
    };
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, value)
}

const HTML: &str = r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head>
<body><main><h1>Title</h1><p class="a">One <b>two</b></p><p>Three</p>
<ul><li>x</li><li>y</li></ul></main></body></html>"#;

async fn load(app: &Router) -> String {
    let (status, body) = call(
        app,
        "POST",
        "/api/load",
        Some(json!({ "html": HTML, "url": "https://example.test/doc" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["fetch"].is_null());
    body["doc"]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn load_reports_what_the_library_produced() {
    let app = app();
    let (_, body) = call(&app, "POST", "/api/load", Some(json!({ "html": HTML }))).await;
    let doc = &body["doc"];
    assert_eq!(doc["backend"], "static");
    assert_eq!(doc["snapshot_version"], "0.1");
    assert_eq!(doc["encoding"], "UTF-8");
    assert!(doc["url"].is_null());
    assert_eq!(doc["stats"]["elements"], 12);
    assert_eq!(doc["stats"]["truncated"], false);
    assert_eq!(doc["root_fingerprint"].as_str().unwrap().len(), 16);

    // The same HTML gives the same fingerprint again.
    let (_, again) = call(&app, "POST", "/api/load", Some(json!({ "html": HTML }))).await;
    assert_eq!(again["doc"]["root_fingerprint"], doc["root_fingerprint"]);
    assert_ne!(again["doc"]["id"], doc["id"]);
}

#[tokio::test]
async fn tree_is_walked_level_by_level() {
    let app = app();
    let id = load(&app).await;
    let (status, root) = call(&app, "GET", &format!("/api/doc/{id}/nodes"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(root["parent"]["kind"], "document");
    let kinds: Vec<&str> = root["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["doctype", "element"]);
    let html_index = root["children"][1]["index"].as_u64().unwrap();
    assert_eq!(root["children"][1]["attrs"][0], json!(["lang", "en"]));

    let (_, level) = call(
        &app,
        "GET",
        &format!("/api/doc/{id}/nodes?parent={html_index}"),
        None,
    )
    .await;
    let tags: Vec<&str> = level["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["tag"].as_str())
        .collect();
    assert_eq!(tags, ["head", "body"]);
}

#[tokio::test]
async fn node_detail_and_query_agree() {
    let app = app();
    let id = load(&app).await;
    let (status, result) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/query"),
        Some(json!({ "selector": "main > p" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["count"], 2);
    assert_eq!(result["matches"][0]["text"], "One two");
    assert_eq!(
        result["matches"][1]["node"]["path"],
        "/html[1]/body[1]/main[1]/p[2]"
    );

    let index = result["matches"][0]["node"]["index"].as_u64().unwrap();
    let (_, detail) = call(&app, "GET", &format!("/api/doc/{id}/node/{index}"), None).await;
    assert_eq!(detail["html"], r#"<p class="a">One <b>two</b></p>"#);
    assert_eq!(detail["text"], "One two");
    assert_eq!(detail["depth"], 4);
    assert_eq!(detail["descendants"], 3);
}

#[tokio::test]
async fn errors_are_explained() {
    let app = app();
    let id = load(&app).await;

    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/query"),
        Some(json!({ "selector": "p[" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["kind"], "invalid_selector");

    let (status, body) = call(&app, "GET", "/api/doc/nope/nodes", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["kind"], "not_found");

    let (status, _) = call(&app, "GET", &format!("/api/doc/{id}/node/99999"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn fetch_refuses_local_addresses_and_bad_schemes() {
    let app = app();
    for (url, kind) in [
        ("http://127.0.0.1:1/", "private_address"),
        (
            "http://169.254.169.254/latest/meta-data/",
            "private_address",
        ),
        ("file:///etc/passwd", "scheme_not_allowed"),
        ("https://user:pw@example.com/", "credentials_in_url"),
        ("nonsense", "invalid_url"),
    ] {
        let (status, body) = call(&app, "POST", "/api/fetch", Some(json!({ "url": url }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url}");
        assert_eq!(body["error"]["kind"], kind, "{url}");
    }
}

#[tokio::test]
async fn policy_is_the_polite_default() {
    let app = app();
    let (_, policy) = call(&app, "GET", "/api/policy", None).await;
    assert_eq!(policy["respect_robots"], true);
    assert_eq!(policy["allow_private_addresses"], false);
    assert!(policy["user_agent"]
        .as_str()
        .unwrap()
        .starts_with("FindriteDocumentEngine/"));
    assert!(policy["min_delay_ms"].as_u64().unwrap() >= 1000);
}

#[tokio::test]
async fn source_is_plain_text_and_pages_carry_security_headers() {
    let app = app();
    let id = load(&app).await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/doc/{id}/source"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()["content-type"],
        "text/plain; charset=utf-8"
    );
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert!(response.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("default-src 'self'"));
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(bytes, HTML.as_bytes());
}

#[tokio::test]
async fn only_the_newest_documents_are_kept() {
    let app = app();
    let first = load(&app).await;
    for _ in 0..browser_oxide_demo::MAX_DOCS {
        load(&app).await;
    }
    let (status, _) = call(&app, "GET", &format!("/api/doc/{first}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

const RICH: &str = r##"<!DOCTYPE html><html lang="en"><head><title>Shop</title>
<meta name="description" content="A shop."><meta property="og:type" content="website">
<link rel="canonical" href="/shop">
<script type="application/ld+json">{"@type":"Store","name":"Shop"}</script></head>
<body><nav><a href="/">Home</a> <a href="https://other.example/" rel="nofollow">Partner</a> <a href="javascript:x()"></a></nav>
<main><h1>Shop</h1><h3>Prices</h3>
<p>Everything in the shop is listed in the table below with its price in euros.</p>
<table><caption>Prices</caption><tr><th>Item</th><th>Price</th></tr><tr><td rowspan="2">Tea</td><td>3</td></tr><tr><td>4</td></tr></table>
<ol start="3"><li>three<ul><li>inner</li></ul></li><li>four</li></ol>
<img src="a.png"><img src="b.png" alt=""><img src="c.png" alt="A cup">
<video src="v.mp4" controls></video><iframe src="/frame" title="Map"></iframe>
<form action="/login" method="post"><label for="e">Email</label><input id="e" type="email" name="email" required>
<input type="password" name="pw" value="secret-value"><input type="hidden" name="t" value="token-value"><input name="q" placeholder="Search"><button>Go</button></form>
</main></body></html>"##;

async fn load_rich(app: &Router) -> String {
    let (status, body) = call(
        app,
        "POST",
        "/api/load",
        Some(json!({ "html": RICH, "url": "https://shop.test/index" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["doc"]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn extraction_tabs_return_the_library_results() {
    let app = app();
    let id = load_rich(&app).await;
    let get = |what: &'static str| {
        let app = app.clone();
        let uri = format!("/api/doc/{id}/{what}");
        async move {
            let (status, body) = call(&app, "GET", &uri, None).await;
            assert_eq!(status, StatusCode::OK, "{what}: {body}");
            body
        }
    };

    let text = get("text").await;
    assert_eq!(text["main"]["method"], "landmark");
    let main = text["main"]["content"]["text"].as_str().unwrap();
    assert!(main.starts_with("Shop\n\nPrices"));
    assert!(!main.contains("Home"));
    assert!(text["all"]["text"].as_str().unwrap().contains("Home"));
    assert!(
        text["all"]["words"].as_u64().unwrap() > text["main"]["content"]["words"].as_u64().unwrap()
    );

    let metadata = get("metadata").await;
    assert_eq!(metadata["metadata"]["title"], "Shop");
    assert_eq!(
        metadata["metadata"]["canonical"]["resolved"],
        "https://shop.test/shop"
    );
    assert_eq!(metadata["json_ld"][0]["types"][0], "Store");
    assert!(metadata["json_ld"][0]["pretty"]
        .as_str()
        .unwrap()
        .contains("\"name\": \"Shop\""));

    let outline = get("outline").await;
    assert_eq!(outline["count"], 2);
    assert_eq!(outline["h1_count"], 1);
    assert_eq!(outline["jump_count"], 1);

    let links = get("links").await;
    assert_eq!(links["count"], 3);
    assert_eq!(links["nofollow_count"], 1);
    assert_eq!(links["unnamed_count"], 1);
    assert_eq!(links["links"][2]["kind"], "script");
    assert!(links["links"][2]["href"]["resolved"].is_null());

    let media = get("media").await;
    assert_eq!(media["image_count"], 3);
    assert_eq!(media["alt_missing"], 1);
    assert_eq!(media["alt_empty"], 1);
    assert_eq!(media["alt_present"], 1);
    assert_eq!(media["av_count"], 1);
    assert_eq!(media["frame_count"], 1);

    let tables = get("tables").await;
    assert_eq!(tables["count"], 1);
    let table = &tables["tables"][0];
    assert_eq!(table["caption"], "Prices");
    assert_eq!(table["purpose"], "data");
    assert_eq!(
        (table["rows"].as_u64(), table["cols"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(table["view"][1][0]["text"], "Tea");
    assert_eq!(table["view"][1][0]["start"], true);
    assert_eq!(table["view"][2][0]["text"], "Tea");
    assert_eq!(
        table["view"][2][0]["start"], false,
        "the spanned slot points back at the cell"
    );

    let lists = get("lists").await;
    assert_eq!(lists["top_level_count"], 1);
    assert_eq!(lists["list_count"], 2);
    assert_eq!(lists["item_count"], 3);
    assert_eq!(lists["max_depth"], 2);
    assert_eq!(lists["lists"][0]["items"][0]["number"], 3);

    let forms = get("forms").await;
    assert_eq!(forms["form_count"], 1);
    assert_eq!(forms["control_count"], 5);
    assert_eq!(forms["placeholder_only_count"], 1);
    assert_eq!(forms["redacted_count"], 2);
    let raw = forms.to_string();
    assert!(
        !raw.contains("secret-value"),
        "password values never leave the server"
    );
    assert!(
        !raw.contains("token-value"),
        "hidden values never leave the server"
    );
}

#[tokio::test]
async fn extraction_tabs_need_a_document() {
    let app = app();
    for what in [
        "text", "metadata", "outline", "links", "media", "tables", "lists", "forms",
    ] {
        let (status, body) = call(&app, "GET", &format!("/api/doc/nope/{what}"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{what}");
        assert_eq!(body["error"]["kind"], "not_found");
    }
}

// ── Structure, validate, changes, pagination, crawl, edit, export ──

const FORM_DOC: &str = r#"<!DOCTYPE html><html><head><title>Sign in</title></head><body>
<main><h1>Sign in</h1><h3>Skipped a level</h3>
<img id="pic" src="/cat.png"><a href="javascript:alert('zz-script')">go</a>
<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>
<form action="/login" method="post"><label for="u">User</label><input id="u" name="user">
<input type="password" name="pw" value="hunter2-secret"><input type="hidden" name="csrf" value="tok-secret-123">
<button>Send</button></form>
<nav class="pagination"><a rel="next" href="/list?page=3">Next</a></nav>
<script>window.__xss = 'zz-inline-script'</script><p onclick="steal()">Body text</p></main></body></html>"#;

async fn load_html(app: &Router, html: &str, url: &str) -> String {
    let (status, body) = call(
        app,
        "POST",
        "/api/load",
        Some(json!({ "html": html, "url": url })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["doc"]["id"].as_str().unwrap().to_string()
}

async fn node_of_kind(app: &Router, id: &str, kind: &str) -> String {
    let (_, body) = call(app, "GET", &format!("/api/doc/{id}/structure"), None).await;
    body["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} node"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn structure_reports_the_library_document() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in?page=2").await;
    let (status, body) = call(&app, "GET", &format!("/api/doc/{id}/structure"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_version"], "0.1-draft");
    assert_eq!(body["format"], "html");
    assert_eq!(body["metadata"]["title"], "Sign in");
    assert_eq!(body["problems"], json!([]));
    let nodes = body["nodes"].as_array().unwrap();
    assert_eq!(body["node_count"].as_u64().unwrap() as usize, nodes.len());
    assert_eq!(body["listed"], body["node_count"]);
    assert_eq!(nodes[0]["kind"], "document");
    assert_eq!(nodes[0]["depth"], 0);
    let heading = nodes.iter().find(|n| n["kind"] == "heading").unwrap();
    assert_eq!(heading["text"], "Sign in");
    assert_eq!(heading["semantics"]["level"], 1);
    assert!(heading["depth"].as_u64().unwrap() >= 2);
    // Counts by kind add up to the node count.
    let total: u64 = body["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k[1].as_u64().unwrap())
        .sum();
    assert_eq!(total, body["node_count"].as_u64().unwrap());
    assert!(body["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .any(|g| g["area"] == "scripts"));

    let (status, _) = call(&app, "GET", "/api/doc/nope/structure", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn structure_json_is_a_download_of_the_whole_document() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in").await;
    let request = Request::builder()
        .uri(format!("/api/doc/{id}/structure.json"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"universal-structure.json\""
    );
    assert_eq!(response.headers()["content-type"], "application/json");
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let document: browser_oxide_structure::UniversalDocument =
        serde_json::from_slice(&bytes).unwrap();
    assert_eq!(document.schema_version, "0.1-draft");
    assert!(document.check().is_empty());
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schemaVersion"], "0.1-draft");
    assert!(value["readingOrder"].as_array().unwrap().len() > 3);

    let (status, body) = call(&app, "GET", "/api/doc/nope/structure.json", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["kind"], "not_found");
}

#[tokio::test]
async fn validate_returns_the_library_report() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in").await;
    let (status, body) = call(&app, "GET", &format!("/api/doc/{id}/validate"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let findings = body["findings"].as_array().unwrap();
    let rules: Vec<&str> = findings
        .iter()
        .map(|f| f["rule"].as_str().unwrap())
        .collect();
    for expected in [
        "document-lang",
        "image-alt",
        "heading-order",
        "link-script-href",
    ] {
        assert!(
            rules.contains(&expected),
            "{expected} missing from {rules:?}"
        );
    }
    assert_eq!(
        body["findings_total"].as_u64().unwrap() as usize,
        findings.len()
    );
    assert_eq!(body["listed"], body["findings_total"]);
    let alt = findings.iter().find(|f| f["rule"] == "image-alt").unwrap();
    assert_eq!(alt["outcome"], "fail");
    assert!(alt["loc"]["path"].as_str().unwrap().ends_with("/img[1]"));
    assert_eq!(alt["standards"][0]["clause"], "1.1.1");
    assert!(body["summary"]["outcomes"]["fail"].as_u64().unwrap() >= 2);
    assert_eq!(
        body["summary"]["rules"].as_array().unwrap().len(),
        body["rules"].as_array().unwrap().len()
    );

    // The same document through the library gives the same summary.
    let snapshot = browser_oxide_snapshot::snapshot_from_html(
        FORM_DOC,
        Some("https://example.test/sign-in"),
        &browser_oxide_snapshot::SnapshotOptions::default(),
    );
    let direct = browser_oxide_validate::validate(&snapshot);
    assert_eq!(
        body["summary"],
        serde_json::to_value(&direct.summary).unwrap()
    );

    let (status, _) = call(&app, "GET", "/api/doc/nope/validate", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn documents_are_listed_and_compared() {
    let app = app();
    let first = load_html(
        &app,
        "<title>One</title><p>alpha</p><p>beta</p>",
        "https://example.test/a",
    )
    .await;
    let second = load_html(
        &app,
        "<title>One</title><p>alpha</p><p>inserted</p><p>beta</p>",
        "https://example.test/a",
    )
    .await;
    let (status, list) = call(&app, "GET", "/api/docs", None).await;
    assert_eq!(status, StatusCode::OK);
    let docs = list["docs"].as_array().unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0]["id"], first.as_str());
    assert_eq!(docs[0]["title"], "One");
    assert_eq!(docs[1]["url"], "https://example.test/a");
    assert!(docs[1]["nodes"].as_u64().unwrap() > docs[0]["nodes"].as_u64().unwrap());

    let (status, same) = call(
        &app,
        "POST",
        "/api/diff",
        Some(json!({ "old": first, "new": first })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{same}");
    assert_eq!(same["changes"]["identical"], true);
    assert_eq!(same["changes"]["changes"], json!([]));

    let (_, diff) = call(
        &app,
        "POST",
        "/api/diff",
        Some(json!({ "old": first, "new": second })),
    )
    .await;
    let changes = &diff["changes"];
    assert_eq!(changes["identical"], false);
    assert_eq!(changes["text_changed"], true);
    assert_eq!(changes["counts"]["added"], 1);
    assert_eq!(changes["counts"]["attrs_changed"], 0);
    assert_eq!(changes["counts"]["removed"], 0);
    assert_eq!(changes["changes"][0]["kind"], "added");
    assert_eq!(changes["changes"][0]["tag"], "p");
    assert_eq!(diff["old"]["id"], first.as_str());
    assert_eq!(diff["new"]["id"], second.as_str());

    let (status, body) = call(
        &app,
        "POST",
        "/api/diff",
        Some(json!({ "old": first, "new": "nope" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["kind"], "not_found");
}

#[tokio::test]
async fn pagination_is_found_by_the_library() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/list?page=2").await;
    let (status, body) = call(&app, "GET", &format!("/api/doc/{id}/pagination"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["has_url"], true);
    let next = &body["pagination"]["next"];
    assert_eq!(next["url"]["resolved"], "https://example.test/list?page=3");
    assert_eq!(next["source"], "rel_anchor");
    assert!(next["confidence"].as_f64().unwrap() > 0.5);

    // Without an address there is no host to check a next link against.
    let (_, body) = call(&app, "POST", "/api/load", Some(json!({ "html": FORM_DOC }))).await;
    let bare = body["doc"]["id"].as_str().unwrap();
    let (_, body) = call(&app, "GET", &format!("/api/doc/{bare}/pagination"), None).await;
    assert_eq!(body["has_url"], false);
    assert!(body["pagination"]["next"].is_null());

    let (status, _) = call(&app, "GET", "/api/doc/nope/pagination", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn edits_make_a_new_document_and_unsafe_ones_are_refused() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in").await;
    let image = node_of_kind(&app, &id, "image").await;
    let link = node_of_kind(&app, &id, "link").await;

    // An unsafe address: refused, nothing applied, no new document.
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/edit"),
        Some(json!({ "operations": [{
            "target": { "id": link },
            "op": { "kind": "set_attribute", "name": "href", "value": "java\tscript:alert(1)" }
        }] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["applied"], json!([]));
    assert_eq!(body["refused"][0]["reason_code"], "unsafe_url");
    assert!(body["new_doc"].is_null());
    let (_, list) = call(&app, "GET", "/api/docs", None).await;
    assert_eq!(list["docs"].as_array().unwrap().len(), 1);

    // Alternative text: applied, confirmed by a fresh read, kept as a new document.
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/edit"),
        Some(json!({ "operations": [
            { "target": { "id": image }, "op": { "kind": "set_alt", "text": "A sleeping cat" } },
            { "target": { "id": "n-missing" }, "op": { "kind": "remove_node" } }
        ] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["applied"].as_array().unwrap().len(), 1);
    assert_eq!(body["applied"][0]["kind"], "set_alt");
    assert_eq!(body["applied"][0]["after"], "A sleeping cat");
    assert_eq!(body["verified"][0]["ok"], true);
    assert_eq!(body["all_verified"], true);
    assert_eq!(body["refused"][0]["reason_code"], "unknown_target");
    assert_eq!(body["base"], id.as_str());
    let new_id = body["new_doc"]["id"].as_str().unwrap().to_string();
    assert_ne!(new_id, id);

    // The original still has no alt; the new document has it.
    let source = |doc: String| {
        let app = app.clone();
        async move {
            call(&app, "GET", &format!("/api/doc/{doc}/source"), None)
                .await
                .1
        }
    };
    let original = source(id.clone()).await;
    assert!(!original.as_str().unwrap().contains("A sleeping cat"));
    let patched = source(new_id.clone()).await;
    assert!(patched.as_str().unwrap().contains("alt=\"A sleeping cat\""));

    // The difference between the two is exactly that attribute.
    let (_, diff) = call(
        &app,
        "POST",
        "/api/diff",
        Some(json!({ "old": id, "new": new_id })),
    )
    .await;
    let changes = diff["changes"]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{diff}");
    assert_eq!(changes[0]["kind"], "attrs_changed");
    assert_eq!(changes[0]["attrs"][0]["name"], "alt");
    assert_eq!(changes[0]["attrs"][0]["new"], "A sleeping cat");

    // Requests the library cannot read are answered as errors, in JSON.
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/edit"),
        Some(json!({ "operations": [{ "target": { "id": image }, "op": { "kind": "run_script" } }] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["kind"], "invalid_operations");
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/edit"),
        Some(json!({ "operations": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["kind"], "no_operations");
    let (status, _) = call(
        &app,
        "POST",
        "/api/doc/nope/edit",
        Some(json!({ "operations": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_stale_edit_is_refused() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in").await;
    let image = node_of_kind(&app, &id, "image").await;
    let (_, body) = call(
        &app,
        "POST",
        &format!("/api/doc/{id}/edit"),
        Some(
            json!({ "base_fingerprint": "0000000000000000", "operations": [
            { "target": { "id": image }, "op": { "kind": "set_alt", "text": "x" } }
        ] }),
        ),
    )
    .await;
    assert_eq!(body["applied"], json!([]));
    assert_eq!(body["refused"][0]["reason_code"], "stale");
    assert!(body["new_doc"].is_null());
}

#[tokio::test]
async fn exports_are_text_and_leave_unsafe_parts_out() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in").await;

    let (status, body) = call(&app, "GET", &format!("/api/doc/{id}/markdown"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let markdown = body["markdown"]["text"].as_str().unwrap();
    assert!(markdown.contains("# Sign in"), "{markdown}");
    assert!(markdown.contains("| A | B |"), "{markdown}");
    assert!(!markdown.contains("javascript:"));
    assert!(!markdown.contains("zz-inline-script"));
    assert_eq!(body["main_content_only"], false);
    assert_eq!(
        body["markdown"]["chars"].as_u64().unwrap() as usize,
        markdown.chars().count()
    );
    assert_eq!(body["markdown"]["cut"], false);
    let (_, main) = call(
        &app,
        "GET",
        &format!("/api/doc/{id}/markdown?main=true"),
        None,
    )
    .await;
    assert_eq!(main["main_content_only"], true);

    let (status, body) = call(&app, "GET", &format!("/api/doc/{id}/sanitized"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let html = body["html"]["text"].as_str().unwrap();
    assert!(html.contains("Sign in"));
    // Parsed again, the output has no script, no handler and no script address.
    let again = browser_oxide_snapshot::snapshot_from_html(
        html,
        None,
        &browser_oxide_snapshot::SnapshotOptions::default(),
    );
    assert!(again.query_all("script").unwrap().is_empty());
    for node in &again.nodes {
        for attr in &node.attrs {
            assert!(!attr.name.starts_with("on"), "{} survived", attr.name);
            assert!(!attr.value.to_ascii_lowercase().contains("javascript:"));
        }
    }
    assert!(body["removed_total"].as_u64().unwrap() >= 2);
    let removed: u64 = body["removed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["count"].as_u64().unwrap())
        .sum();
    assert_eq!(removed, body["removed_total"].as_u64().unwrap());

    for route in ["markdown", "sanitized"] {
        let (status, _) = call(&app, "GET", &format!("/api/doc/nope/{route}"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn field_values_never_reach_the_new_answers() {
    let app = app();
    let id = load_html(&app, FORM_DOC, "https://example.test/sign-in").await;
    let changed = FORM_DOC
        .replace("hunter2-secret", "other-secret-pw")
        .replace("tok-secret-123", "other-secret-tok");
    let second = load_html(&app, &changed, "https://example.test/sign-in").await;

    let mut answers = Vec::new();
    for route in [
        "structure",
        "structure.json",
        "validate",
        "pagination",
        "markdown",
        "sanitized",
    ] {
        let (status, body) = call(&app, "GET", &format!("/api/doc/{id}/{route}"), None).await;
        assert_eq!(status, StatusCode::OK, "{route}");
        answers.push((route.to_string(), body.to_string()));
    }
    let (_, diff) = call(
        &app,
        "POST",
        "/api/diff",
        Some(json!({ "old": id, "new": second })),
    )
    .await;
    // The change is reported, the values are not.
    assert_eq!(diff["changes"]["counts"]["attrs_changed"], 2, "{diff}");
    assert_eq!(diff["changes"]["changes"][0]["attrs"][0]["redacted"], true);
    answers.push(("diff".into(), diff.to_string()));
    let (_, list) = call(&app, "GET", "/api/docs", None).await;
    answers.push(("docs".into(), list.to_string()));

    for (route, text) in &answers {
        for secret in [
            "hunter2-secret",
            "tok-secret-123",
            "other-secret-pw",
            "other-secret-tok",
        ] {
            assert!(
                !text.contains(secret),
                "{secret} appears in the {route} answer"
            );
        }
    }
}

mod crawl {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use browser_oxide_fetch::FetchPolicy;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;

    /// A site of twenty linked pages, one of them disallowed by robots.txt.
    async fn site() -> (String, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let log: Log = Arc::default();
        let server_log = log.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let log = server_log.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 2048];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&buf).into_owned();
                    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    log.lock().unwrap().push(path.clone());
                    let (kind, body) = if path == "/robots.txt" {
                        (
                            "text/plain",
                            "User-agent: *\nDisallow: /private\n".to_string(),
                        )
                    } else {
                        let links: String = (1..=20)
                            .map(|i| format!("<a href=\"/p{i}\">p{i}</a>"))
                            .collect();
                        (
                            "text/html; charset=utf-8",
                            format!(
                                "<!doctype html><title>Page {path}</title><h1>{path}</h1>\
                                 <a href=\"/private\">private</a>{links}"
                            ),
                        )
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {kind}\r\n\
                         Content-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (base, log)
    }

    fn local_app() -> Router {
        let state = browser_oxide_demo::AppState::with_policy(FetchPolicy {
            allow_private_addresses: true,
            min_delay: Duration::ZERO,
            ..FetchPolicy::default()
        })
        .unwrap();
        let static_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static");
        browser_oxide_demo::app(state, &static_dir)
    }

    #[tokio::test]
    async fn a_crawl_is_clamped_obeys_robots_and_loads_its_pages() {
        let (base, log) = site().await;
        let app = local_app();
        let (status, body) = call(
            &app,
            "POST",
            "/api/crawl",
            Some(json!({ "url": format!("{base}/"), "max_pages": 500, "max_depth": 99 })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // Asked for 500 pages and depth 99; the demo allows 10 and 3.
        assert_eq!(body["limits"]["max_pages"], 10);
        assert_eq!(body["limits"]["max_depth"], 3);
        assert_eq!(body["limits"]["time_budget_ms"], 60_000);
        let report = &body["report"];
        assert_eq!(report["stopped"], "max_pages");
        let pages = report["pages"].as_array().unwrap();
        assert_eq!(pages.len(), 10);
        assert_eq!(report["totals"]["requested"], 10);
        assert_eq!(pages[0]["outcome"]["type"], "fetched");
        assert_eq!(pages[0]["title"], "Page /");
        let private = pages
            .iter()
            .find(|p| p["url"].as_str().unwrap().ends_with("/private"))
            .expect("the private link is recorded");
        assert_eq!(private["outcome"]["type"], "skipped_robots");
        let asked = log.lock().unwrap().clone();
        assert!(!asked.contains(&"/private".to_string()), "{asked:?}");
        assert_eq!(asked.iter().filter(|p| *p == "/robots.txt").count(), 1);

        // Every fetched page is a loaded document the other tabs can read.
        let documents = body["documents"].as_array().unwrap();
        assert_eq!(
            documents.len() as u64,
            report["totals"]["fetched"].as_u64().unwrap()
        );
        let first = documents[0]["doc_id"].as_str().unwrap();
        let (status, outline) = call(&app, "GET", &format!("/api/doc/{first}/outline"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(outline["headings"][0]["text"], "/");
        let (_, list) = call(&app, "GET", "/api/docs", None).await;
        assert_eq!(list["docs"].as_array().unwrap().len(), documents.len());
    }

    #[tokio::test]
    async fn a_crawl_cannot_reach_what_the_fetcher_refuses() {
        let (base, log) = site().await;
        // The default policy: private and local addresses are refused.
        let app = app();
        let (status, body) = call(
            &app,
            "POST",
            "/api/crawl",
            Some(json!({ "url": format!("{base}/") })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["report"]["totals"]["fetched"], 0);
        assert_eq!(body["report"]["pages"][0]["outcome"]["type"], "failed");
        assert_eq!(
            body["report"]["pages"][0]["outcome"]["kind"],
            "private_address"
        );
        assert_eq!(body["documents"], json!([]));
        assert!(log.lock().unwrap().is_empty());

        let (status, body) = call(
            &app,
            "POST",
            "/api/crawl",
            Some(json!({ "url": "https://example.test/", "scope": "everything" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["kind"], "invalid_scope");
    }

    #[tokio::test]
    async fn levels_reports_the_machine_and_the_build() {
        let (status, body) = call(&local_app(), "GET", "/api/levels", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["available"][0], "static");
        assert_eq!(body["tiers"].as_array().unwrap().len(), 4);
        assert_eq!(body["tiers"][0]["auto_max_level"], "engine");
        assert!(body["policy"]["engine_pages"].as_u64().unwrap() >= 1);
    }

    #[tokio::test]
    async fn a_page_is_read_through_the_pipeline_and_loaded() {
        let (base, log) = site().await;
        let app = local_app();
        let (status, body) = call(
            &app,
            "POST",
            "/api/read",
            Some(json!({ "url": format!("{base}/"), "level": "static", "tier": "gb4" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["level"], "static");
        assert_eq!(body["level_number"], 1);
        assert_eq!(body["tier"], "gb4");
        assert_eq!(body["steps"].as_array().unwrap().len(), 1);
        assert_eq!(body["steps"][0]["outcome"], "used");
        assert_eq!(body["has_picture"], false);
        assert_eq!(body["boxes"], 0);
        assert!(log.lock().unwrap().contains(&"/robots.txt".to_string()));
        // The document it read is loaded like any other.
        let id = body["doc"]["id"].as_str().unwrap();
        let (status, doc) = call(&app, "GET", &format!("/api/doc/{id}"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(doc["stats"]["nodes"], body["doc"]["stats"]["nodes"]);
        let (status, _) = call(&app, "GET", &format!("/api/doc/{id}/picture"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, boxes) = call(&app, "GET", &format!("/api/doc/{id}/boxes"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(boxes["count"], 0);

        // Asking the 4 GB tier for level 4 by name is refused by the tier,
        // and said so, not silently downgraded.
        let (status, body) = call(
            &app,
            "POST",
            "/api/read",
            Some(json!({ "url": format!("{base}/"), "level": "vision", "tier": "gb4" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let last = body["steps"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["level"], "vision");
        assert_eq!(last["outcome"], "not_allowed");
    }

    #[tokio::test]
    async fn read_refuses_what_the_policy_refuses() {
        let (base, log) = site().await;
        // The default policy: this machine is a private address.
        let (status, body) = call(
            &app(),
            "POST",
            "/api/read",
            Some(json!({ "url": format!("{base}/") })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["kind"], "private_address");
        assert!(log.lock().unwrap().is_empty());

        let local = local_app();
        for (request, kind) in [
            (json!({ "url": "file:///etc/passwd" }), "scheme_not_allowed"),
            (
                json!({ "url": format!("{base}/"), "level": "warp" }),
                "invalid_level",
            ),
            (
                json!({ "url": format!("{base}/"), "tier": "gb64" }),
                "invalid_tier",
            ),
        ] {
            let (status, body) = call(&local, "POST", "/api/read", Some(request)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(body["error"]["kind"], kind);
        }
    }

    /// Needs Chrome, Edge or Chromium on this machine.
    #[cfg(feature = "chromium")]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_browser_level_gives_boxes_and_a_picture() {
        let (base, _log) = site().await;
        let app = local_app();
        let (status, body) = call(
            &app,
            "POST",
            "/api/read",
            Some(json!({
                "url": format!("{base}/"), "level": "chromium", "tier": "gb8",
                "geometry": true, "screenshot": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["level"], "chromium", "{}", body["steps"]);
        assert_eq!(body["doc"]["backend"], "chromium");
        assert!(body["boxes"].as_u64().unwrap() > 0);
        assert_eq!(body["chromium"]["boxes"], body["chromium"]["boxes_matched"]);
        assert!(body["chromium"]["user_agent"]
            .as_str()
            .unwrap()
            .contains("HeadlessChrome"));
        assert_eq!(body["has_picture"], true);
        let id = body["doc"]["id"].as_str().unwrap();

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/doc/{id}/picture"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "image/png");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));

        let (status, boxes) = call(&app, "GET", &format!("/api/doc/{id}/boxes"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(boxes["count"], body["boxes"]);
        assert!(boxes["boxes"][0]["width"].as_f64().unwrap() > 0.0);
        assert_eq!(boxes["boxes"][0]["from"], "chromium");
        // The structure built from it carries the boxes.
        let (_, structure) = call(&app, "GET", &format!("/api/doc/{id}/structure"), None).await;
        assert!(structure["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["bbox"]["from"] == "chromium"));
        assert!(!structure["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["area"] == "geometry"));
    }
}
