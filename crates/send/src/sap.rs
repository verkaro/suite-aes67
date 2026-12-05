//! SAP announcements (RFC 2974) as sent: version 1, IPv4, neither encrypted nor compressed,
//! carrying a session description (RFC 4566) of one stream of 24-bit audio. Where to send one,
//! and how often, are the caller's.

use std::net::{Ipv4Addr, SocketAddrV4};

/// The longest a name or an attribute may be, so that an announcement stays well within what
/// receivers take.
const LONGEST: usize = 200;

/// One stream, as announced.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// `s=`.
    pub name: String,
    /// The announcing machine.
    pub origin: Ipv4Addr,
    /// Where the stream goes, `c=` and `m=`.
    pub to: SocketAddrV4,
    pub payload_type: u8,
    pub rate: u32,
    pub channels: usize,
    /// The session's number and the description's, in `o=`: a changed description has a higher
    /// version.
    pub id: u32,
    pub version: u32,
    /// `a=` lines after the `rtpmap`, without their `a=`.
    pub attributes: Vec<String>,
}

fn line(what: &str, text: &str) -> Result<(), String> {
    if text.is_empty() || text.len() > LONGEST || text.chars().any(char::is_control) {
        return Err(format!("{what} is a line of 1 to {LONGEST} bytes, not {text:?}"));
    }
    Ok(())
}

impl Session {
    /// The packet that announces this. An error if its name or an attribute isn't one line.
    pub fn announcement(&self) -> Result<Vec<u8>, String> {
        self.packet(0)
    }

    /// The packet that says it has ended.
    pub fn deletion(&self) -> Result<Vec<u8>, String> {
        self.packet(0x04)
    }

    fn packet(&self, flags: u8) -> Result<Vec<u8>, String> {
        line("a session's name", &self.name)?;
        let Session { name, origin, to, payload_type, rate, channels, id, version, .. } = self;
        let mut sdp = format!(
            "v=0\r\no=- {id} {version} IN IP4 {origin}\r\ns={name}\r\nc=IN IP4 {}\r\nt=0 0\r\n\
             m=audio {} RTP/AVP {payload_type}\r\na=rtpmap:{payload_type} L24/{rate}/{channels}\r\n",
            to.ip(),
            to.port()
        );
        for a in &self.attributes {
            line("an attribute", a)?;
            sdp.push_str("a=");
            sdp.push_str(a);
            sdp.push_str("\r\n");
        }
        // The message's number: the same for the same description, and never 0.
        let hash = sdp.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        let hash = ((hash >> 16) as u16 ^ hash as u16).max(1);
        let mut packet = vec![0x20 | flags, 0];
        packet.extend_from_slice(&hash.to_be_bytes());
        packet.extend_from_slice(&origin.octets());
        packet.extend_from_slice(b"application/sdp\0");
        packet.extend_from_slice(sdp.as_bytes());
        Ok(packet)
    }
}
