//! SAP announcements (RFC 2974) and what of their session descriptions is read: a stream's
//! name, where it goes, its encoding, rate and channels, and who announced it. Reading has no
//! sockets in it; [`listen_sap`] does.
//!
//! Moved here from vkro's `takeup` (`probe.rs`), 2026-12-04.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use crate::net::join;

/// Where SAP announcements are sent: the protocol's own address and port (RFC 2974).
pub const SAP: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 255, 255, 255), 9875);

/// An announcement, as much of it as is read here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Announcement {
    /// The session's name, `s=`.
    pub name: String,
    /// Where the stream goes, from `c=` and `m=`.
    pub group: Option<Ipv4Addr>,
    pub port: Option<u16>,
    /// `a=rtpmap:` as given: `L24/48000/8`, and its parts.
    pub rtpmap: Option<String>,
    pub encoding: Option<String>,
    pub rate: Option<u32>,
    pub channels: Option<usize>,
    /// The announcing machine: the address in `o=`, or else the SAP header's source.
    pub origin: Option<Ipv4Addr>,
    /// Whether this says the session has ended.
    pub deleted: bool,
    /// The `a=` lines, for the record.
    pub attributes: Vec<String>,
}

/// Reads a SAP packet (RFC 2974) carrying a session description. `None` if it isn't one.
pub fn announcement(packet: &[u8]) -> Option<Announcement> {
    let first = *packet.first()?;
    if first >> 5 != 1 {
        return None; // SAP version 1 only
    }
    let ipv6 = first & 0x10 != 0;
    let deleted = first & 0x04 != 0;
    let encrypted = first & 0x02 != 0;
    let compressed = first & 0x01 != 0;
    if encrypted || compressed {
        return None;
    }
    let auth = *packet.get(1)? as usize * 4;
    let source = (!ipv6).then(|| packet.get(4..8)).flatten().map(|b| Ipv4Addr::new(b[0], b[1], b[2], b[3]));
    let mut at = 4 + if ipv6 { 16 } else { 4 } + auth;
    let rest = packet.get(at..)?;
    // An optional payload type, `application/sdp`, ended by a NUL, before the description.
    if !rest.starts_with(b"v=0") {
        at += rest.iter().position(|&b| b == 0)? + 1;
    }
    let text = std::str::from_utf8(packet.get(at..)?).ok()?;
    let mut a = Announcement { deleted, origin: source, ..Default::default() };
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("o=") {
            if let Some(addr) = v.split_once(" IN IP4 ").and_then(|(_, a)| a.trim().parse().ok()) {
                a.origin = Some(addr);
            }
        } else if let Some(v) = line.strip_prefix("s=") {
            a.name = v.to_string();
        } else if let Some(v) = line.strip_prefix("c=IN IP4 ") {
            a.group = v.split('/').next()?.parse().ok();
        } else if let Some(v) = line.strip_prefix("m=audio ") {
            a.port = v.split_whitespace().next()?.parse().ok();
        } else if let Some(v) = line.strip_prefix("a=") {
            if let Some(map) = v.strip_prefix("rtpmap:") {
                let map = map.split_once(' ').map_or(map, |(_, m)| m).to_string();
                let mut parts = map.split('/');
                a.encoding = parts.next().map(String::from);
                a.rate = parts.next().and_then(|r| r.parse().ok());
                a.channels = parts.next().and_then(|c| c.parse().ok()).or(Some(1));
                a.rtpmap = Some(map);
            }
            a.attributes.push(v.to_string());
        }
    }
    Some(a)
}

/// Listens at `at` (usually [`SAP`]) on the interface with `local`, for `long`, or until each
/// of the sessions in `want` has been heard. The latest from each machine of each session. With
/// none wanted, all have been: it returns at once.
pub fn listen_sap(
    at: (Ipv4Addr, u16),
    local: Ipv4Addr,
    long: Duration,
    want: &[&str],
) -> Result<Vec<Announcement>, String> {
    let socket = join(at.0, at.1, local)?;
    let mut heard: BTreeMap<(String, Option<Ipv4Addr>), Announcement> = BTreeMap::new();
    let start = Instant::now();
    let mut buf = [0u8; 2048];
    let all = |h: &BTreeMap<(String, Option<Ipv4Addr>), Announcement>| {
        want.iter().all(|n| h.keys().any(|(name, _)| name == n))
    };
    while start.elapsed() < long && !all(&heard) {
        if let Ok(n) = socket.recv(&mut buf)
            && let Some(a) = announcement(&buf[..n])
        {
            if a.deleted {
                heard.remove(&(a.name.clone(), a.origin));
            } else {
                heard.insert((a.name.clone(), a.origin), a);
            }
        }
    }
    Ok(heard.into_values().collect())
}
