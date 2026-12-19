//! Resource limits for response bodies.
//!
//! A response is refused once it grows past the cap, both on the wire and
//! after decompression, so a hostile or broken server cannot exhaust memory
//! (a small compressed body can expand to gigabytes).

use crate::net::error::NetError;

/// Default cap for one response body: 64 MiB.
pub const DEFAULT_MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

/// The cap for one response body, raw or decompressed.
///
/// Override with `BROWSER_OXIDE_MAX_BODY_MB` (whole mebibytes, at least 1).
pub fn max_body_bytes() -> usize {
    static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        std::env::var("BROWSER_OXIDE_MAX_BODY_MB")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|mb| *mb >= 1)
            .map(|mb| mb.saturating_mul(1024 * 1024))
            .unwrap_or(DEFAULT_MAX_BODY_BYTES)
    })
}

/// Default limit for one whole response, headers and body: 120 seconds.
pub const DEFAULT_RESPONSE_TIMEOUT_SECS: u64 = 120;

/// The longest one response may take from request to last byte, or `None`
/// when the limit is switched off.
///
/// Override with `BROWSER_OXIDE_RESPONSE_TIMEOUT_S` (whole seconds; `0`
/// switches the limit off).
pub fn response_timeout() -> Option<std::time::Duration> {
    static LIMIT: std::sync::OnceLock<Option<std::time::Duration>> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        let seconds = std::env::var("BROWSER_OXIDE_RESPONSE_TIMEOUT_S")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_RESPONSE_TIMEOUT_SECS);
        (seconds > 0).then(|| std::time::Duration::from_secs(seconds))
    })
}

/// Run one request/response exchange under `limit`, so a server that
/// accepts a connection and then says nothing cannot hold a page forever.
pub async fn within<T>(
    limit: Option<std::time::Duration>,
    exchange: impl std::future::Future<Output = Result<T, NetError>>,
) -> Result<T, NetError> {
    match limit {
        None => exchange.await,
        Some(limit) => match tokio::time::timeout(limit, exchange).await {
            Ok(result) => result,
            Err(_) => Err(NetError::Http(format!(
                "no complete response within {} s",
                limit.as_secs_f32()
            ))),
        },
    }
}

/// Error unless `len` is within `cap`.
pub fn check_len(len: usize, cap: usize) -> Result<(), NetError> {
    if len > cap {
        return Err(NetError::Http(format!(
            "response body too large: more than {cap} bytes"
        )));
    }
    Ok(())
}

/// Error unless `len` is within the configured cap.
pub fn check_body_len(len: usize) -> Result<(), NetError> {
    check_len(len, max_body_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stalled_exchange_is_cut_off() {
        let limit = Some(std::time::Duration::from_millis(50));
        let stalled = within(limit, std::future::pending::<Result<(), NetError>>()).await;
        assert!(stalled.is_err_and(|e| e.to_string().contains("no complete response")));
        // A stalled HTTP/1.1 server: the request is read and nothing is sent.
        let (mut client, _server) = tokio::io::duplex(4096);
        let exchange = crate::net::h1_client::send_get(&mut client, "example.test", "/", &[]);
        let cut = within(limit, exchange).await;
        assert!(cut.is_err_and(|e| e.to_string().contains("no complete response")));
    }

    #[tokio::test]
    async fn a_prompt_exchange_passes_through() {
        let limit = Some(std::time::Duration::from_secs(5));
        assert_eq!(
            within(limit, async { Ok::<_, NetError>(7) }).await.ok(),
            Some(7)
        );
        assert_eq!(
            within(None, async { Ok::<_, NetError>(8) }).await.ok(),
            Some(8)
        );
        let failed = within(limit, async { Err::<(), _>(NetError::Http("x".into())) }).await;
        assert!(failed.is_err_and(|e| e.to_string().contains('x')));
    }

    #[test]
    fn the_default_response_limit_is_on() {
        // Not asserting the value when the environment overrides it.
        if std::env::var("BROWSER_OXIDE_RESPONSE_TIMEOUT_S").is_err() {
            assert_eq!(
                response_timeout(),
                Some(std::time::Duration::from_secs(
                    DEFAULT_RESPONSE_TIMEOUT_SECS
                ))
            );
        }
    }

    #[test]
    fn within_cap_is_ok() {
        assert!(check_len(10, 10).is_ok());
    }

    #[test]
    fn past_cap_is_refused() {
        let err = check_len(11, 10).unwrap_err().to_string();
        assert!(err.contains("too large"), "{err}");
    }
}
