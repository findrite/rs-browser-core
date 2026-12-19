# browser_oxide_fetch

The Level 1 fetcher: a plain, polite HTTP client for pages that do not need a
browser. It is built on `reqwest` with rustls and does not link V8 or
BoringSSL. It identifies itself truthfully and has no impersonation mode.

## Behaviour

| Area | Default |
|---|---|
| User agent | `FindriteDocumentEngine/<version> (browser_oxide; document processing)` |
| `robots.txt` | Honoured (RFC 9309). A 4xx answer means allowed; a 5xx answer or no answer means denied. Cached for one hour per origin. |
| Rate limit | One request per host every 1,000 ms. `Crawl-delay` is honoured up to 30 s. |
| Redirects | Followed by hand, at most 10. Every hop is checked again against all rules below. |
| Size | 32 MiB after decompression (gzip, brotli, deflate, zstd). |
| Time | 30 s per request, 10 s to connect. |
| Addresses | Loopback, private, link-local and other non-public addresses are refused, both as literals and after DNS lookup. |
| URLs | Only `http` and `https`. URLs that carry a user name or password are refused. |
| Proxies | System proxy settings are ignored. |
| Text | Decoded by BOM, then the `Content-Type` charset, then `<meta>`, then UTF-8, then windows-1252. |

All of these are fields of `FetchPolicy`. `allow_private_addresses` exists for
tests against a local server and should stay `false` elsewhere.

## Use

```rust
use browser_oxide_fetch::{FetchPolicy, Fetcher};

let fetcher = Fetcher::new(FetchPolicy::default())?;
let page = fetcher.fetch("https://example.com/").await?;
println!("{} {} bytes", page.status, page.body.len());
```

Errors are typed (`FetchError`): `RobotsDisallowed`, `PrivateAddress`,
`TooLarge`, `Timeout`, `TooManyRedirects` and so on. `FetchError::kind()` gives
a short stable string for each.

## Not covered

- Cookies, logins and JavaScript. Use the engine or Chromium backend.
- The engine's own network stack (`browser_oxide::net`) has separate limits and
  does not use this crate's address guard.

## Tests

```sh
cargo test -p browser_oxide_fetch
```

The tests run against a local raw-TCP server and need no network.
