use std::time::Duration;

/// How the fetcher behaves. The defaults are the polite ones.
#[derive(Debug, Clone)]
pub struct FetchPolicy {
    /// Sent as `User-Agent`. It must say truthfully what the client is.
    pub user_agent: String,
    /// The product token matched against `User-agent:` lines in robots.txt.
    pub robots_token: String,
    /// Check robots.txt before every request.
    pub respect_robots: bool,
    /// Least time between two requests to the same host.
    pub min_delay: Duration,
    /// A `Crawl-delay` in robots.txt longer than `min_delay` is honoured up
    /// to this cap.
    pub max_crawl_delay: Duration,
    /// Time allowed for one request, headers and body together.
    pub timeout: Duration,
    pub connect_timeout: Duration,
    /// Largest accepted body after decompression.
    pub max_body_bytes: usize,
    pub max_redirects: usize,
    /// Allow hosts that resolve to private, loopback or link-local
    /// addresses. Off by default; turn on only for tests and for sources
    /// the user has said are theirs.
    pub allow_private_addresses: bool,
    pub accept: String,
    pub accept_language: Option<String>,
}

impl FetchPolicy {
    pub const DEFAULT_ROBOTS_TOKEN: &'static str = "FindriteDocumentEngine";

    pub fn default_user_agent() -> String {
        format!(
            "{}/{} (browser_oxide; document processing)",
            Self::DEFAULT_ROBOTS_TOKEN,
            env!("CARGO_PKG_VERSION")
        )
    }
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            user_agent: Self::default_user_agent(),
            robots_token: Self::DEFAULT_ROBOTS_TOKEN.to_string(),
            respect_robots: true,
            min_delay: Duration::from_millis(1000),
            max_crawl_delay: Duration::from_secs(30),
            timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            max_body_bytes: 32 * 1024 * 1024,
            max_redirects: 10,
            allow_private_addresses: false,
            accept: "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_string(),
            accept_language: None,
        }
    }
}
