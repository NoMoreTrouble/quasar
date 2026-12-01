//! LAN discovery over mDNS/DNS-SD (`_quasar._tcp.local.`) and the LAN-only
//! address policy.
//!
//! Discovery is **not** trust (ADR-0011): an announcement only carries an
//! address and a short key id, both treated as untrusted hints. Trust comes
//! from pairing and from the pinned key checked during the Noise handshake.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use quasar_core::metrics::truncate_label;
use quasar_core::protocol::PROTOCOL_VERSION;

/// DNS-SD service type.
pub const SERVICE_TYPE: &str = "_quasar._tcp.local.";
/// Maximum number of agents collected by one browse.
pub const MAX_DISCOVERED: usize = 64;

/// Discovery errors.
#[derive(Debug, thiserror::Error)]
#[error("mDNS: {0}")]
pub struct DiscoveryError(String);

fn err(e: impl std::fmt::Display) -> DiscoveryError {
    DiscoveryError(e.to_string())
}

/// Whether `ip` belongs to a private/local network: loopback, RFC 1918,
/// link-local, IPv6 unique-local (`fc00::/7`) or link-local (`fe80::/10`).
/// IPv4-mapped IPv6 addresses are judged by their IPv4 part.
pub fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_lan_ip(IpAddr::V4(v4));
            }
            let first = v6.segments().first().copied().unwrap_or(0);
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Keeps an mDNS announcement alive; unregisters on drop.
pub struct Announcer {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Announcer {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// Announces an agent. The TXT record carries only the protocol version
/// and the short fingerprint of the agent key (both public information).
///
/// # Errors
/// The mDNS daemon could not start or register the service.
pub fn announce(
    instance: &str,
    host: &str,
    port: u16,
    key_id: &str,
) -> Result<Announcer, DiscoveryError> {
    let daemon = ServiceDaemon::new().map_err(err)?;
    let host_name = format!("{}.local.", sanitize_host(host));
    let version = PROTOCOL_VERSION.to_string();
    let props = [("v", version.as_str()), ("id", key_id)];
    let info = ServiceInfo::new(
        SERVICE_TYPE,
        &truncate_label(instance),
        &host_name,
        "",
        port,
        &props[..],
    )
    .map_err(err)?
    .enable_addr_auto();
    let fullname = info.get_fullname().to_owned();
    daemon.register(info).map_err(err)?;
    Ok(Announcer { daemon, fullname })
}

fn sanitize_host(host: &str) -> String {
    let s: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(63)
        .collect();
    if s.is_empty() { "quasar".into() } else { s }
}

/// An agent seen on the network (untrusted until paired).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredAgent {
    /// Instance name (usually the host name).
    pub name: String,
    /// LAN addresses with port.
    pub addresses: Vec<SocketAddr>,
    /// Short fingerprint of the agent key as announced (16 hex digits).
    pub key_id: String,
    /// Announced protocol version.
    pub protocol: u16,
}

/// Validates an announced key id: exactly 16 lower-case hex digits.
fn valid_key_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Browses for agents for `duration` and returns what was resolved.
/// Announcements with invalid TXT data or without LAN addresses are ignored.
///
/// # Errors
/// The mDNS daemon could not start.
pub fn browse(duration: Duration) -> Result<Vec<DiscoveredAgent>, DiscoveryError> {
    let daemon = ServiceDaemon::new().map_err(err)?;
    let rx = daemon.browse(SERVICE_TYPE).map_err(err)?;
    let deadline = Instant::now() + duration;
    let mut found: BTreeMap<String, DiscoveredAgent> = BTreeMap::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(event) = rx.recv_timeout(left) else {
            break;
        };
        let ServiceEvent::ServiceResolved(svc) = event else {
            continue;
        };
        let key_id = svc
            .txt_properties
            .get_property_val_str("id")
            .unwrap_or_default();
        let protocol = svc
            .txt_properties
            .get_property_val_str("v")
            .and_then(|v| v.parse().ok());
        let (true, Some(protocol)) = (valid_key_id(key_id), protocol) else {
            continue;
        };
        let mut addresses: Vec<SocketAddr> = svc
            .addresses
            .iter()
            .map(mdns_sd::ScopedIp::to_ip_addr)
            .filter(|ip| is_lan_ip(*ip))
            .map(|ip| SocketAddr::new(ip, svc.port))
            .collect();
        addresses.sort();
        addresses.truncate(8);
        if addresses.is_empty()
            || (found.len() >= MAX_DISCOVERED && !found.contains_key(&svc.fullname))
        {
            continue;
        }
        let name = mdns_sd::instance_name_unescaped(&svc.fullname);
        found.insert(
            svc.fullname.clone(),
            DiscoveredAgent {
                name: truncate_label(&name),
                addresses,
                key_id: key_id.to_owned(),
                protocol,
            },
        );
    }
    let _ = daemon.stop_browse(SERVICE_TYPE);
    let _ = daemon.shutdown();
    Ok(found.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_policy() {
        for ok in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.10",
            "169.254.3.4",
            "::1",
            "fd12:3456::1",
            "fe80::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(is_lan_ip(ok.parse().unwrap()), "{ok}");
        }
        for bad in [
            "8.8.8.8",
            "172.32.0.1",
            "100.64.0.1",
            "2001:4860::8888",
            "::ffff:8.8.8.8",
            "0.0.0.0",
            "::",
        ] {
            assert!(!is_lan_ip(bad.parse().unwrap()), "{bad}");
        }
    }

    #[test]
    fn key_ids_and_hostnames() {
        assert!(valid_key_id("0123456789abcdef"));
        assert!(!valid_key_id("0123456789ABCDEF"));
        assert!(!valid_key_id("0123"));
        assert!(!valid_key_id("0123456789abcdeg"));
        assert_eq!(sanitize_host("my host.lan"), "my-host-lan");
        assert_eq!(sanitize_host(""), "quasar");
        assert_eq!(sanitize_host(&"a".repeat(100)).len(), 63);
    }
}
