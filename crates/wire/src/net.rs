//! The sockets: a multicast group joined, and streams counted as they arrive. Linux only.
//!
//! Moved here from vkro's `takeup` (`probe.rs`), 2026-12-04.

use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::FromRawFd;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::rtp::Count;

/// A stream as announced: its session name, group, port, channels and rate, and the address of
/// the machine that announced it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub name: String,
    pub group: Ipv4Addr,
    pub port: u16,
    pub channels: usize,
    pub rate: u32,
    pub origin: Ipv4Addr,
}

/// A UDP socket that receives what is sent to `group`:`port`, sharing the port with any other
/// socket that allows it (PipeWire's own, if it does), joined on the interface with `local`.
pub fn join(group: Ipv4Addr, port: u16, local: Ipv4Addr) -> Result<UdpSocket, String> {
    // SAFETY: plain socket calls on a descriptor owned here, handed to a UdpSocket at the end.
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(format!("socket: {}", std::io::Error::last_os_error()));
        }
        let socket = UdpSocket::from_raw_fd(fd);
        let one: libc::c_int = 1;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of_val(&one) as libc::socklen_t,
        );
        // Room for a few seconds of packets if the reader falls behind; the kernel caps it at
        // net.core.rmem_max.
        let room: libc::c_int = 4 << 20;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            &room as *const _ as *const libc::c_void,
            std::mem::size_of_val(&room) as libc::socklen_t,
        );
        // Bound to the group, so that only what is sent to it arrives here.
        let addr = libc::sockaddr_in {
            sin_family: libc::AF_INET as libc::sa_family_t,
            sin_port: port.to_be(),
            sin_addr: libc::in_addr { s_addr: u32::from(group).to_be() },
            sin_zero: [0; 8],
        };
        if libc::bind(
            fd,
            &addr as *const _ as *const libc::sockaddr,
            std::mem::size_of_val(&addr) as libc::socklen_t,
        ) < 0
        {
            let e = std::io::Error::last_os_error();
            return Err(if e.raw_os_error() == Some(libc::EADDRINUSE) {
                format!("{group}:{port} is held by another program that doesn't share it")
            } else {
                format!("{group}:{port}: {e}")
            });
        }
        socket.join_multicast_v4(&group, &local).map_err(|e| format!("joining {group}: {e}"))?;
        socket.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
        Ok(socket)
    }
}

/// The streams being counted, each on a thread of its own, until dropped.
pub struct Probe {
    pub streams: Vec<Stream>,
    pub counts: Vec<Arc<Mutex<Count>>>,
    /// Why a stream couldn't be listened to, in its place.
    pub refused: Vec<Option<String>>,
    pub started: Instant,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Probe {
    pub fn start(streams: Vec<Stream>, local: Ipv4Addr) -> Probe {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut counts = Vec::new();
        let mut refused = Vec::new();
        for s in &streams {
            let count = Arc::new(Mutex::new(Count::default()));
            match join(s.group, s.port, local) {
                Ok(socket) => {
                    let (count, stop, channels) = (count.clone(), stop.clone(), s.channels);
                    thread::spawn(move || {
                        let mut buf = [0u8; 9000];
                        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                            if let Ok(n) = socket.recv(&mut buf) {
                                let at = Instant::now();
                                count.lock().unwrap().packet(&buf[..n], channels, at);
                            }
                        }
                    });
                    refused.push(None);
                }
                Err(e) => refused.push(Some(e)),
            }
            counts.push(count);
        }
        Probe { streams, counts, refused, started: Instant::now(), stop }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
