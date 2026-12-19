//! Level 1 fetcher: plain HTTP(S) with a truthful identity.
//!
//! This is the light path of the resource-adaptive pipeline. It never
//! impersonates a browser. Every request:
//!
//! - sends the configured, self-identifying `User-Agent`;
//! - is checked against the site's `robots.txt` (RFC 9309);
//! - waits for a per-host delay, so one host is never hit in a burst;
//! - is limited in time, in redirects and in body size (after decompression);
//! - is refused when the host resolves to a private, loopback or link-local
//!   address, so a document URL cannot be used to reach internal services.

mod decode;
mod error;
mod fetcher;
mod guard;
mod policy;
mod rate;
mod robots;

pub use decode::{decode_html, DecodedText};
pub use error::FetchError;
pub use fetcher::{FetchResult, Fetcher, Redirect};
pub use guard::is_public_address;
pub use policy::FetchPolicy;
pub use robots::{RobotsOutcome, RobotsSource};
