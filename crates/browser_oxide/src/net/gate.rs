//! A process-wide switch for the engine's own network access.
//!
//! An embedder that fetches documents itself (through a client with its own
//! identity, robots.txt handling and rate limits) can turn the engine's
//! network off, so that nothing a page's script does — `fetch`, XHR,
//! WebSocket, EventSource, workers, module imports — reaches the network.
//! [`NetworkMode::PublicOnly`] keeps the network but refuses loopback,
//! private and link-local addresses, so a page cannot reach services on the
//! machine or the local network.
//!
//! The check runs where a connection is opened, on the addresses the
//! connection is about to use. The default is [`NetworkMode::Open`].

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::net::error::NetError;

/// What the engine's network stack may connect to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkMode {
    /// No restriction (the default).
    Open,
    /// Only addresses on the public internet.
    PublicOnly,
    /// Nothing: every connection attempt fails before any DNS lookup.
    Offline,
}

static MODE: AtomicU8 = AtomicU8::new(0);

/// Set the mode for the whole process.
pub fn set_network_mode(mode: NetworkMode) {
    let value = match mode {
        NetworkMode::Open => 0,
        NetworkMode::PublicOnly => 1,
        NetworkMode::Offline => 2,
    };
    MODE.store(value, Ordering::SeqCst);
}

/// The mode in force.
pub fn network_mode() -> NetworkMode {
    match MODE.load(Ordering::SeqCst) {
        1 => NetworkMode::PublicOnly,
        2 => NetworkMode::Offline,
        _ => NetworkMode::Open,
    }
}

/// Fail when the network is off. Call before resolving a name.
pub fn check_connect(host: &str) -> Result<(), NetError> {
    if network_mode() == NetworkMode::Offline {
        return Err(NetError::Tcp(format!(
            "network access is switched off; connection to {host} refused"
        )));
    }
    Ok(())
}

/// Keep only the addresses the mode allows; fail when none is left.
pub fn filter_addrs(addrs: Vec<SocketAddr>, host: &str) -> Result<Vec<SocketAddr>, NetError> {
    match network_mode() {
        NetworkMode::Open => Ok(addrs),
        NetworkMode::Offline => check_connect(host).map(|()| Vec::new()),
        NetworkMode::PublicOnly => {
            let had_any = !addrs.is_empty();
            let public: Vec<SocketAddr> = addrs
                .into_iter()
                .filter(|a| is_public_address(a.ip()))
                .collect();
            if public.is_empty() && had_any {
                return Err(NetError::Tcp(format!(
                    "{host} resolves to a private or local address; connection refused"
                )));
            }
            Ok(public)
        }
    }
}

/// True for an address on the public internet.
pub fn is_public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 carrier NAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15 benchmarking
        || o[0] >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    // NAT64 (64:ff9b::/96) carries an IPv4 address in the last 32 bits.
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        let v4 = Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8);
        return is_public_v4(v4);
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
        || (s[0] & 0xffc0) == 0xfe80 // fe80::/10 link local
        || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
        || s[..6] == [0, 0, 0, 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Restores the open mode when a test ends, even if it fails.
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            set_network_mode(NetworkMode::Open);
        }
    }

    fn addr(text: &str) -> SocketAddr {
        SocketAddr::new(text.parse().expect("test address"), 443)
    }

    #[test]
    fn public_and_private_addresses_are_told_apart() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(
                !is_public_address(private.parse().expect("ip")),
                "{private}"
            );
        }
        for public in ["93.184.216.34", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_public_address(public.parse().expect("ip")), "{public}");
        }
    }

    #[test]
    fn modes_filter_addresses() {
        let _restore = Restore;
        let mixed = vec![addr("127.0.0.1"), addr("1.1.1.1")];

        set_network_mode(NetworkMode::Open);
        assert_eq!(filter_addrs(mixed.clone(), "h").expect("open").len(), 2);
        assert!(check_connect("h").is_ok());

        set_network_mode(NetworkMode::PublicOnly);
        assert_eq!(
            filter_addrs(mixed.clone(), "h").expect("public only"),
            vec![addr("1.1.1.1")]
        );
        assert!(filter_addrs(vec![addr("10.0.0.1")], "h").is_err());
        assert!(check_connect("h").is_ok());

        set_network_mode(NetworkMode::Offline);
        assert!(filter_addrs(mixed, "h").is_err());
        assert!(check_connect("h").is_err());
    }

    #[tokio::test]
    async fn offline_refuses_a_connection_that_would_succeed() {
        let _restore = Restore;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let timeout = std::time::Duration::from_secs(5);

        assert!(crate::net::tcp::connect("127.0.0.1", port, timeout)
            .await
            .is_ok());

        set_network_mode(NetworkMode::PublicOnly);
        let refused = crate::net::tcp::connect("127.0.0.1", port, timeout).await;
        assert!(refused.is_err_and(|e| e.to_string().contains("private or local")));

        set_network_mode(NetworkMode::Offline);
        let refused = crate::net::tcp::connect("127.0.0.1", port, timeout).await;
        assert!(refused.is_err_and(|e| e.to_string().contains("switched off")));
        let cache = crate::net::tcp::DnsCache::new();
        assert!(cache.resolve("localhost", port).await.is_err());
    }
}
