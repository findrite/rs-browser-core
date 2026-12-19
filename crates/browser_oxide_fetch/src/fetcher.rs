use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use url::Url;

use crate::decode::{decode_html, DecodedText};
use crate::error::FetchError;
use crate::guard::{is_public_address, resolver};
use crate::policy::FetchPolicy;
use crate::rate::HostGate;
use crate::robots::{RobotsOutcome, Rules};

/// robots.txt files are read up to this size (RFC 9309 asks for at least
/// 500 KiB).
const ROBOTS_MAX_BYTES: usize = 512 * 1024;
/// How long one origin's robots.txt is reused.
const ROBOTS_TTL: Duration = Duration::from_secs(3600);
const ROBOTS_MAX_REDIRECTS: usize = 5;

/// One redirect that was followed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Redirect {
    pub from: String,
    pub to: String,
    pub status: u16,
}

/// A fetched document.
#[derive(Debug, Clone, Serialize)]
pub struct FetchResult {
    pub requested_url: String,
    /// The URL that answered, after redirects.
    pub final_url: String,
    pub status: u16,
    pub http_version: String,
    /// Response headers in the order received, names in lower case.
    pub headers: Vec<(String, String)>,
    pub content_type: Option<String>,
    #[serde(skip)]
    pub body: Vec<u8>,
    pub body_bytes: usize,
    pub redirects: Vec<Redirect>,
    pub robots: RobotsOutcome,
    /// The `User-Agent` that was sent.
    pub user_agent: String,
    /// Time spent waiting for the host's rate limit, all hops together.
    pub waited_ms: u64,
    /// Time spent on the network, all hops together.
    pub elapsed_ms: u64,
}

impl FetchResult {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The body as text, decoded as HTML would be.
    pub fn text(&self) -> DecodedText {
        decode_html(&self.body, self.content_type.as_deref())
    }

    /// True when the server says the body is HTML or XHTML.
    pub fn is_html(&self) -> bool {
        self.content_type.as_deref().is_some_and(|ct| {
            let mime = ct.split(';').next().unwrap_or("").trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("application/xhtml+xml")
        })
    }
}

struct RawResponse {
    status: u16,
    http_version: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// A polite HTTP client. Cheap to clone; clones share the connection pool,
/// the robots.txt cache and the per-host rate limits.
#[derive(Clone)]
pub struct Fetcher {
    inner: Arc<Inner>,
}

struct Inner {
    client: reqwest::Client,
    policy: FetchPolicy,
    gate: HostGate,
    robots: Mutex<HashMap<String, (Instant, Arc<Rules>)>>,
}

impl Fetcher {
    pub fn new(policy: FetchPolicy) -> Result<Self, FetchError> {
        if policy.user_agent.trim().is_empty() {
            return Err(FetchError::Http("the user agent must not be empty".into()));
        }
        let client = reqwest::Client::builder()
            .user_agent(policy.user_agent.clone())
            // Redirects are followed here, one checked hop at a time.
            .redirect(reqwest::redirect::Policy::none())
            // A system proxy would make the address guard check the wrong host.
            .no_proxy()
            .connect_timeout(policy.connect_timeout)
            .dns_resolver(resolver(policy.allow_private_addresses))
            .build()
            .map_err(|e| FetchError::Http(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(Inner {
                client,
                policy,
                gate: HostGate::default(),
                robots: Mutex::new(HashMap::new()),
            }),
        })
    }

    pub fn policy(&self) -> &FetchPolicy {
        &self.inner.policy
    }

    /// Check a URL against the policy without fetching it: scheme,
    /// credentials, private or local address (literal or resolved) and
    /// robots.txt. For a backend that makes the request itself, such as a
    /// browser, so that it is held to the same rules as [`Fetcher::fetch`].
    ///
    /// The address check here is a lookup of its own; the backend resolves
    /// the name again when it connects.
    pub async fn check(&self, url: &str) -> Result<RobotsOutcome, FetchError> {
        let policy = &self.inner.policy;
        let parsed = self.checked_url(url)?;
        if !policy.allow_private_addresses {
            if let Some(url::Host::Domain(name)) = parsed.host() {
                let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((name, 0))
                    .await
                    .map_err(|e| FetchError::Http(format!("could not resolve {name}: {e}")))?
                    .collect();
                if addrs.iter().any(|a| !is_public_address(a.ip())) {
                    return Err(FetchError::PrivateAddress(name.to_string()));
                }
            }
        }
        if !policy.respect_robots {
            return Ok(RobotsOutcome::not_checked());
        }
        let outcome = self.robots_for(&parsed).await;
        if !outcome.allowed {
            return Err(FetchError::RobotsDisallowed(parsed.to_string()));
        }
        Ok(outcome)
    }

    /// Wait for this client's turn with the URL's host, as a fetch would.
    /// Returns how long the wait was.
    pub async fn wait_turn(
        &self,
        url: &str,
        robots: &RobotsOutcome,
    ) -> Result<Duration, FetchError> {
        let policy = &self.inner.policy;
        let parsed = self.checked_url(url)?;
        let delay = robots
            .crawl_delay_ms
            .map(Duration::from_millis)
            .map_or(policy.min_delay, |d| {
                d.min(policy.max_crawl_delay).max(policy.min_delay)
            });
        Ok(self.inner.gate.wait(&host_key(&parsed), delay).await)
    }

    /// Fetch a URL with GET, following redirects.
    pub async fn fetch(&self, url: &str) -> Result<FetchResult, FetchError> {
        let policy = &self.inner.policy;
        let mut current = self.checked_url(url)?;
        let requested_url = current.to_string();
        let mut redirects = Vec::new();
        let mut waited = Duration::ZERO;
        let mut elapsed = Duration::ZERO;

        loop {
            let robots = if policy.respect_robots {
                let outcome = self.robots_for(&current).await;
                if !outcome.allowed {
                    return Err(FetchError::RobotsDisallowed(current.to_string()));
                }
                outcome
            } else {
                RobotsOutcome::not_checked()
            };

            let delay = robots
                .crawl_delay_ms
                .map(Duration::from_millis)
                .map_or(policy.min_delay, |d| {
                    d.min(policy.max_crawl_delay).max(policy.min_delay)
                });
            waited += self.inner.gate.wait(&host_key(&current), delay).await;

            let started = Instant::now();
            let raw = self.get_once(&current, policy.max_body_bytes).await?;
            elapsed += started.elapsed();

            if let Some(next) = redirect_target(&current, &raw) {
                if redirects.len() >= policy.max_redirects {
                    return Err(FetchError::TooManyRedirects(policy.max_redirects));
                }
                let next = self.checked_url(next?.as_str())?;
                redirects.push(Redirect {
                    from: current.to_string(),
                    to: next.to_string(),
                    status: raw.status,
                });
                current = next;
                continue;
            }

            let content_type = raw
                .headers
                .iter()
                .find(|(k, _)| k == "content-type")
                .map(|(_, v)| v.clone());
            return Ok(FetchResult {
                requested_url,
                final_url: current.to_string(),
                status: raw.status,
                http_version: raw.http_version,
                headers: raw.headers,
                content_type,
                body_bytes: raw.body.len(),
                body: raw.body,
                redirects,
                robots,
                user_agent: policy.user_agent.clone(),
                waited_ms: waited.as_millis() as u64,
                elapsed_ms: elapsed.as_millis() as u64,
            });
        }
    }

    /// The robots.txt decision for a URL, without fetching the URL.
    pub async fn robots_for(&self, url: &Url) -> RobotsOutcome {
        let origin = url.origin().ascii_serialization();
        let cached = {
            let cache = self.inner.robots.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .get(&origin)
                .filter(|(at, _)| at.elapsed() < ROBOTS_TTL)
                .map(|(_, rules)| rules.clone())
        };
        let rules = match cached {
            Some(rules) => rules,
            None => {
                let rules = Arc::new(self.load_robots(url).await);
                let mut cache = self.inner.robots.lock().unwrap_or_else(|e| e.into_inner());
                if cache.len() > 1024 {
                    cache.retain(|_, (at, _)| at.elapsed() < ROBOTS_TTL);
                }
                cache.insert(origin, (Instant::now(), rules.clone()));
                rules
            }
        };
        rules.check(url.as_str())
    }

    async fn load_robots(&self, page: &Url) -> Rules {
        let policy = &self.inner.policy;
        let Ok(mut current) = page.join("/robots.txt") else {
            return Rules::DenyAll;
        };
        for _ in 0..=ROBOTS_MAX_REDIRECTS {
            self.inner
                .gate
                .wait(&host_key(&current), policy.min_delay)
                .await;
            let raw = match self.get_once(&current, ROBOTS_MAX_BYTES).await {
                Ok(raw) => raw,
                // A file past the size limit is used up to the limit by
                // crawlers; here it is simply treated as unreadable.
                Err(_) => return Rules::DenyAll,
            };
            match redirect_target(&current, &raw) {
                Some(Ok(next)) => match self.checked_url(next.as_str()) {
                    Ok(next) => current = next,
                    Err(_) => return Rules::DenyAll,
                },
                Some(Err(_)) => return Rules::DenyAll,
                None => return Rules::from_response(&policy.robots_token, raw.status, &raw.body),
            }
        }
        Rules::DenyAll
    }

    /// Parse a URL and apply the checks that need no network.
    fn checked_url(&self, url: &str) -> Result<Url, FetchError> {
        let mut parsed =
            Url::parse(url.trim()).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(FetchError::SchemeNotAllowed(parsed.scheme().to_string()));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(FetchError::CredentialsInUrl);
        }
        let host = parsed
            .host()
            .ok_or_else(|| FetchError::InvalidUrl("the URL has no host".into()))?;
        if !self.inner.policy.allow_private_addresses {
            let literal: Option<IpAddr> = match host {
                url::Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
                url::Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
                url::Host::Domain(_) => None,
            };
            if literal.is_some_and(|ip| !is_public_address(ip)) {
                return Err(FetchError::PrivateAddress(host.to_string()));
            }
        }
        // A fragment is never sent to a server.
        parsed.set_fragment(None);
        Ok(parsed)
    }

    /// One GET without redirects, limited in time and size.
    async fn get_once(&self, url: &Url, max_bytes: usize) -> Result<RawResponse, FetchError> {
        let policy = &self.inner.policy;

        // Names are checked before connecting so the caller gets a clear
        // error; the client's resolver repeats the check on the lookup the
        // connection really uses.
        if !policy.allow_private_addresses {
            if let Some(url::Host::Domain(name)) = url.host() {
                let port = url.port_or_known_default().unwrap_or(80);
                let lookup = tokio::time::timeout(
                    policy.connect_timeout,
                    tokio::net::lookup_host((name, port)),
                )
                .await
                .map_err(|_| FetchError::Timeout(policy.connect_timeout.as_millis() as u64))?
                .map_err(|e| FetchError::Http(format!("cannot resolve {name}: {e}")))?;
                if lookup.into_iter().any(|a| !is_public_address(a.ip())) {
                    return Err(FetchError::PrivateAddress(name.to_string()));
                }
            }
        }

        let work = async {
            let mut request = self
                .inner
                .client
                .get(url.clone())
                .header(reqwest::header::ACCEPT, policy.accept.as_str());
            if let Some(lang) = &policy.accept_language {
                request = request.header(reqwest::header::ACCEPT_LANGUAGE, lang.as_str());
            }
            let mut response = request.send().await.map_err(describe)?;

            let status = response.status().as_u16();
            let http_version = format!("{:?}", response.version());
            let headers: Vec<(String, String)> = response
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().to_string(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect();

            // `content_length` is the size still to be read; refuse early
            // when the server already says it is too much.
            if response
                .content_length()
                .is_some_and(|len| len > max_bytes as u64)
            {
                return Err(FetchError::TooLarge { limit: max_bytes });
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(describe)? {
                if body.len() + chunk.len() > max_bytes {
                    return Err(FetchError::TooLarge { limit: max_bytes });
                }
                body.extend_from_slice(&chunk);
            }
            Ok(RawResponse {
                status,
                http_version,
                headers,
                body,
            })
        };

        tokio::time::timeout(policy.timeout, work)
            .await
            .map_err(|_| FetchError::Timeout(policy.timeout.as_millis() as u64))?
    }
}

/// Hosts are rate-limited by name and port together.
fn host_key(url: &Url) -> String {
    format!(
        "{}:{}",
        url.host_str().unwrap_or(""),
        url.port_or_known_default().unwrap_or(0)
    )
}

/// The target of a redirect response, resolved against the current URL.
fn redirect_target(current: &Url, raw: &RawResponse) -> Option<Result<Url, FetchError>> {
    if !matches!(raw.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = raw.headers.iter().find(|(k, _)| k == "location")?;
    Some(
        current
            .join(location.1.trim())
            .map_err(|e| FetchError::InvalidUrl(format!("bad redirect target: {e}"))),
    )
}

/// A reqwest error with its causes, so "error sending request" also says why.
fn describe(error: reqwest::Error) -> FetchError {
    use std::error::Error as _;
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if cause_text.contains("is a private or local address") {
            let host = cause_text
                .split(" is a private")
                .next()
                .unwrap_or_default()
                .to_string();
            return FetchError::PrivateAddress(host);
        }
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    FetchError::Http(text)
}
