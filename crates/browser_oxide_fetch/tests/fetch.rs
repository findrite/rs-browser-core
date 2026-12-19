//! Fetcher behaviour against a local server.

use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use browser_oxide_fetch::{FetchError, FetchPolicy, Fetcher, RobotsSource};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// What the server saw: (path, user agent, when).
type Log = Arc<Mutex<Vec<(String, String, Instant)>>>;

/// A response: status line and headers, then the body.
fn reply(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\n").into_bytes();
    for (k, v) in headers {
        out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"))
    {
        out.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    out
}

/// Start a server. `route` maps a path to a raw response; `None` means the
/// server accepts the request and never answers.
async fn serve(route: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let log: Log = Arc::default();
    let route = Arc::new(route);
    let server_log = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let route = route.clone();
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
                let agent = head
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("user-agent: ")
                            .or(l.strip_prefix("User-Agent: "))
                    })
                    .unwrap_or("")
                    .to_string();
                log.lock()
                    .unwrap()
                    .push((path.clone(), agent, Instant::now()));
                match route(&path) {
                    Some(bytes) => {
                        let _ = socket.write_all(&bytes).await;
                        let _ = socket.shutdown().await;
                    }
                    None => tokio::time::sleep(Duration::from_secs(60)).await,
                }
            });
        }
    });
    (base, log)
}

/// A policy for the local server: loopback allowed, short delays.
fn local_policy() -> FetchPolicy {
    FetchPolicy {
        allow_private_addresses: true,
        min_delay: Duration::from_millis(0),
        timeout: Duration::from_secs(5),
        ..FetchPolicy::default()
    }
}

fn paths(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .map(|(p, _, _)| p.clone())
        .collect()
}

const NO_ROBOTS: &str = "404 Not Found";

#[tokio::test]
async fn fetches_a_page_with_a_truthful_user_agent() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply(
                "200 OK",
                &[("Content-Type", "text/html; charset=utf-8")],
                "<h1>Hé</h1>".as_bytes(),
            ),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    let result = fetcher.fetch(&format!("{base}/page#frag")).await.unwrap();

    assert_eq!(result.status, 200);
    assert_eq!(result.final_url, format!("{base}/page"));
    assert!(result.is_html());
    assert_eq!(result.text().text, "<h1>Hé</h1>");
    assert_eq!(result.body_bytes, result.body.len());
    assert_eq!(result.robots.source, RobotsSource::Missing);
    assert!(result.robots.allowed);
    assert_eq!(
        result.header("content-type"),
        Some("text/html; charset=utf-8")
    );

    let seen = log.lock().unwrap().clone();
    assert_eq!(paths(&log), ["/robots.txt", "/page"]);
    for (_, agent, _) in &seen {
        assert_eq!(agent, &result.user_agent);
        assert!(agent.starts_with("FindriteDocumentEngine/"), "{agent}");
        assert!(
            !agent.contains("Mozilla"),
            "must not pose as a browser: {agent}"
        );
    }
}

#[tokio::test]
async fn robots_rules_are_obeyed_before_any_request() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(
                "200 OK",
                &[("Content-Type", "text/plain")],
                b"User-agent: *\nDisallow: /private/\n",
            ),
            _ => reply("200 OK", &[], b"ok"),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();

    let err = fetcher
        .fetch(&format!("{base}/private/a"))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), "robots_disallowed");
    assert_eq!(
        paths(&log),
        ["/robots.txt"],
        "the page itself is never requested"
    );

    let ok = fetcher.fetch(&format!("{base}/public")).await.unwrap();
    assert_eq!(ok.robots.source, RobotsSource::Rules);
    // robots.txt is fetched once per origin.
    assert_eq!(paths(&log), ["/robots.txt", "/public"]);
}

#[tokio::test]
async fn robots_rules_for_our_token_win_over_the_wildcard() {
    let (base, _log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(
                "200 OK",
                &[],
                b"User-agent: *\nAllow: /\n\nUser-agent: FindriteDocumentEngine\nDisallow: /\n",
            ),
            _ => reply("200 OK", &[], b"ok"),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    assert!(matches!(
        fetcher.fetch(&format!("{base}/x")).await,
        Err(FetchError::RobotsDisallowed(_))
    ));
}

#[tokio::test]
async fn unreadable_robots_denies_everything() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply("503 Service Unavailable", &[], b""),
            _ => reply("200 OK", &[], b"ok"),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    assert_eq!(
        fetcher
            .fetch(&format!("{base}/x"))
            .await
            .unwrap_err()
            .kind(),
        "robots_disallowed"
    );
    assert_eq!(paths(&log), ["/robots.txt"]);
}

#[tokio::test]
async fn robots_can_be_turned_off_by_policy() {
    let (base, log) = serve(|_| Some(reply("200 OK", &[], b"ok"))).await;
    let fetcher = Fetcher::new(FetchPolicy {
        respect_robots: false,
        ..local_policy()
    })
    .unwrap();
    let result = fetcher.fetch(&format!("{base}/x")).await.unwrap();
    assert_eq!(result.robots.source, RobotsSource::NotChecked);
    assert_eq!(paths(&log), ["/x"]);
}

#[tokio::test]
async fn requests_to_one_host_are_spaced() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply("200 OK", &[], b"ok"),
        })
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        min_delay: Duration::from_millis(300),
        ..local_policy()
    })
    .unwrap();
    fetcher.fetch(&format!("{base}/a")).await.unwrap();
    let second = fetcher.fetch(&format!("{base}/b")).await.unwrap();
    assert!(second.waited_ms >= 200, "waited {} ms", second.waited_ms);

    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), 3);
    for pair in seen.windows(2) {
        let gap = pair[1].2.duration_since(pair[0].2);
        assert!(gap >= Duration::from_millis(280), "gap was {gap:?}");
    }
}

#[tokio::test]
async fn crawl_delay_from_robots_is_honoured_up_to_the_cap() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply("200 OK", &[], b"User-agent: *\nCrawl-delay: 100\n"),
            _ => reply("200 OK", &[], b"ok"),
        })
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        max_crawl_delay: Duration::from_millis(400),
        ..local_policy()
    })
    .unwrap();
    let first = fetcher.fetch(&format!("{base}/a")).await.unwrap();
    assert_eq!(first.robots.crawl_delay_ms, Some(100_000));
    fetcher.fetch(&format!("{base}/b")).await.unwrap();
    let seen = log.lock().unwrap().clone();
    let gap = seen[2].2.duration_since(seen[1].2);
    assert!(gap >= Duration::from_millis(380), "gap was {gap:?}");
    assert!(gap < Duration::from_secs(5), "the cap applies: {gap:?}");
}

#[tokio::test]
async fn a_declared_oversize_body_is_refused() {
    let (base, _log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply("200 OK", &[("Content-Length", "1073741824")], b"start"),
        })
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        max_body_bytes: 1024 * 1024,
        ..local_policy()
    })
    .unwrap();
    assert_eq!(
        fetcher.fetch(&format!("{base}/big")).await.unwrap_err(),
        FetchError::TooLarge { limit: 1024 * 1024 }
    );
}

#[tokio::test]
async fn an_undeclared_oversize_body_is_refused() {
    let (base, _log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            // No Content-Length: the body runs until the connection closes.
            _ => {
                let mut out = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
                out.extend(std::iter::repeat_n(b'x', 300_000));
                out
            }
        })
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        max_body_bytes: 100_000,
        ..local_policy()
    })
    .unwrap();
    assert_eq!(
        fetcher
            .fetch(&format!("{base}/big"))
            .await
            .unwrap_err()
            .kind(),
        "too_large"
    );
}

#[tokio::test]
async fn a_compression_bomb_is_refused() {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&vec![0u8; 16 * 1024 * 1024]).unwrap();
    let bomb = encoder.finish().unwrap();
    assert!(
        bomb.len() < 64 * 1024,
        "16 MiB of zeros is tiny when compressed"
    );

    let (base, _log) = serve(move |path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply("200 OK", &[("Content-Encoding", "gzip")], &bomb),
        })
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        max_body_bytes: 1024 * 1024,
        ..local_policy()
    })
    .unwrap();
    assert_eq!(
        fetcher
            .fetch(&format!("{base}/bomb"))
            .await
            .unwrap_err()
            .kind(),
        "too_large"
    );
}

#[tokio::test]
async fn compressed_bodies_are_decoded() {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"<p>compressed</p>").unwrap();
    let gz = encoder.finish().unwrap();
    let (base, _log) = serve(move |path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply(
                "200 OK",
                &[("Content-Encoding", "gzip"), ("Content-Type", "text/html")],
                &gz,
            ),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    let result = fetcher.fetch(&format!("{base}/gz")).await.unwrap();
    assert_eq!(result.body, b"<p>compressed</p>");
}

#[tokio::test]
async fn redirects_are_followed_and_recorded() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            "/a" => reply("301 Moved Permanently", &[("Location", "/b")], b""),
            "/b" => reply("302 Found", &[("Location", "c?x=1")], b""),
            _ => reply("200 OK", &[], b"end"),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    let result = fetcher.fetch(&format!("{base}/a")).await.unwrap();
    assert_eq!(result.requested_url, format!("{base}/a"));
    assert_eq!(result.final_url, format!("{base}/c?x=1"));
    assert_eq!(result.body, b"end");
    let hops: Vec<(u16, &str)> = result
        .redirects
        .iter()
        .map(|r| (r.status, r.to.rsplit('/').next().unwrap()))
        .collect();
    assert_eq!(hops, [(301, "b"), (302, "c?x=1")]);
    assert_eq!(paths(&log), ["/robots.txt", "/a", "/b", "/c?x=1"]);
}

#[tokio::test]
async fn a_redirect_loop_stops() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply("302 Found", &[("Location", "/loop")], b""),
        })
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        max_redirects: 3,
        ..local_policy()
    })
    .unwrap();
    assert_eq!(
        fetcher.fetch(&format!("{base}/loop")).await.unwrap_err(),
        FetchError::TooManyRedirects(3)
    );
    assert_eq!(
        paths(&log).len(),
        1 + 4,
        "robots, the first request and three redirects"
    );
}

#[tokio::test]
async fn redirects_are_checked_like_first_requests() {
    let (base, log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply("200 OK", &[], b"User-agent: *\nDisallow: /secret\n"),
            "/to-file" => reply("302 Found", &[("Location", "file:///etc/passwd")], b""),
            "/to-secret" => reply("302 Found", &[("Location", "/secret")], b""),
            "/to-creds" => reply("302 Found", &[("Location", "http://u:p@127.0.0.1/")], b""),
            _ => reply("200 OK", &[], b"should not be reached"),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    assert_eq!(
        fetcher.fetch(&format!("{base}/to-file")).await.unwrap_err(),
        FetchError::SchemeNotAllowed("file".into())
    );
    assert_eq!(
        fetcher
            .fetch(&format!("{base}/to-secret"))
            .await
            .unwrap_err()
            .kind(),
        "robots_disallowed"
    );
    assert_eq!(
        fetcher
            .fetch(&format!("{base}/to-creds"))
            .await
            .unwrap_err(),
        FetchError::CredentialsInUrl
    );
    assert!(!paths(&log).contains(&"/secret".to_string()));
}

#[tokio::test]
async fn private_address_literals_are_refused() {
    // Every hop, first request or redirect, goes through this same check.
    let fetcher = Fetcher::new(FetchPolicy::default()).unwrap();
    for target in [
        "http://127.0.0.1/",
        "http://127.0.0.1:8080/admin",
        "http://[::1]/",
        "http://10.0.0.5/",
        "http://192.168.1.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::ffff:127.0.0.1]/",
        "http://0.0.0.0/",
        "http://2130706433/",
        "http://0x7f.0.0.1/",
    ] {
        let err = fetcher.fetch(target).await.unwrap_err();
        assert_eq!(err.kind(), "private_address", "{target}: {err}");
    }
}

#[tokio::test]
async fn a_name_that_resolves_locally_is_refused_without_a_request() {
    let (base, log) = serve(|_| Some(reply("200 OK", &[], b"internal"))).await;
    let port = base.rsplit(':').next().unwrap();
    let fetcher = Fetcher::new(FetchPolicy {
        respect_robots: false,
        ..FetchPolicy::default()
    })
    .unwrap();
    let err = fetcher
        .fetch(&format!("http://localhost:{port}/"))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), "private_address", "{err}");
    assert!(paths(&log).is_empty(), "nothing may reach the server");
}

#[tokio::test]
async fn bad_urls_are_refused() {
    let fetcher = Fetcher::new(FetchPolicy::default()).unwrap();
    assert_eq!(
        fetcher.fetch("file:///etc/passwd").await.unwrap_err(),
        FetchError::SchemeNotAllowed("file".into())
    );
    assert_eq!(
        fetcher
            .fetch("ftp://example.com/x")
            .await
            .unwrap_err()
            .kind(),
        "scheme_not_allowed"
    );
    assert_eq!(
        fetcher
            .fetch("javascript:alert(1)")
            .await
            .unwrap_err()
            .kind(),
        "scheme_not_allowed"
    );
    assert_eq!(
        fetcher.fetch("not a url").await.unwrap_err().kind(),
        "invalid_url"
    );
    assert_eq!(
        fetcher
            .fetch("https://user:secret@example.com/")
            .await
            .unwrap_err(),
        FetchError::CredentialsInUrl
    );
}

#[tokio::test]
async fn a_silent_server_times_out() {
    let (base, _log) = serve(|path| match path {
        "/robots.txt" => Some(reply(NO_ROBOTS, &[], b"")),
        _ => None,
    })
    .await;
    let fetcher = Fetcher::new(FetchPolicy {
        timeout: Duration::from_millis(400),
        ..local_policy()
    })
    .unwrap();
    let started = Instant::now();
    assert_eq!(
        fetcher.fetch(&format!("{base}/slow")).await.unwrap_err(),
        FetchError::Timeout(400)
    );
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn a_cut_off_body_is_an_error() {
    let (base, _log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            // Promises 1000 bytes, sends 5, then the connection closes.
            _ => reply("200 OK", &[("Content-Length", "1000")], b"start"),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    let err = fetcher.fetch(&format!("{base}/cut")).await.unwrap_err();
    assert_eq!(
        err.kind(),
        "http",
        "a cut-off body is an error, not a short page: {err}"
    );
}

#[tokio::test]
async fn error_statuses_are_returned_not_hidden() {
    let (base, _log) = serve(|path| {
        Some(match path {
            "/robots.txt" => reply(NO_ROBOTS, &[], b""),
            _ => reply(
                "403 Forbidden",
                &[("Content-Type", "text/html")],
                b"<p>no</p>",
            ),
        })
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();
    let result = fetcher.fetch(&format!("{base}/x")).await.unwrap();
    assert_eq!(result.status, 403);
    assert_eq!(result.body, b"<p>no</p>");
}

#[tokio::test]
async fn an_empty_user_agent_is_refused() {
    let policy = FetchPolicy {
        user_agent: "  ".into(),
        ..FetchPolicy::default()
    };
    assert!(Fetcher::new(policy).is_err());
}

#[tokio::test]
async fn check_applies_the_policy_without_fetching_the_page() {
    let (base, log) = serve(|path| match path {
        "/robots.txt" => Some(reply(
            "200 OK",
            &[("content-type", "text/plain")],
            b"User-agent: *\nDisallow: /private\nCrawl-delay: 1\n",
        )),
        _ => Some(reply(
            "200 OK",
            &[("content-type", "text/html")],
            b"<p>x</p>",
        )),
    })
    .await;
    let fetcher = Fetcher::new(local_policy()).unwrap();

    let allowed = fetcher.check(&format!("{base}/open")).await.unwrap();
    assert!(allowed.allowed);
    assert_eq!(allowed.crawl_delay_ms, Some(1000));
    let refused = fetcher.check(&format!("{base}/private/x")).await;
    assert_eq!(refused.unwrap_err().kind(), "robots_disallowed");
    // Only robots.txt was requested.
    assert_eq!(paths(&log), ["/robots.txt"]);

    assert_eq!(
        fetcher
            .check("javascript:alert(1)")
            .await
            .unwrap_err()
            .kind(),
        "scheme_not_allowed"
    );
    assert_eq!(
        fetcher
            .check("http://u:p@example.com/")
            .await
            .unwrap_err()
            .kind(),
        "credentials_in_url"
    );

    // The default policy refuses this machine by literal and by name.
    let guarded = Fetcher::new(FetchPolicy::default()).unwrap();
    for url in [format!("{base}/open"), "http://localhost:1/".to_string()] {
        assert_eq!(
            guarded.check(&url).await.unwrap_err().kind(),
            "private_address"
        );
    }
    assert_eq!(paths(&log), ["/robots.txt"]);

    // Taking a turn twice with the same host makes the second one wait.
    let first = fetcher
        .wait_turn(&format!("{base}/a"), &allowed)
        .await
        .unwrap();
    let second = fetcher
        .wait_turn(&format!("{base}/b"), &allowed)
        .await
        .unwrap();
    assert!(first < second);
    assert!(second >= std::time::Duration::from_millis(500));
}
