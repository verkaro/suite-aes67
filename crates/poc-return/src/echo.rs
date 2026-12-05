//! B: every packet processed and sent back to the address and port it came from, with the
//! timestamp it came with, under B's own SSRC and sequence numbers. B has no clock: what arrives
//! is all that moves it, and with nothing kept between packets it waits to reorder nothing.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use a67_send::Packer;
use a67_wire::{Count, header};

use crate::audio::{CHANNELS, PAYLOAD_TYPE, Process};
use crate::sys;

/// A source this long without a packet has stopped, and what it sent is said.
const QUIET: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Source {
    count: Count,
}

impl Source {
    fn summary(&self, from: SocketAddr) -> String {
        let c = &self.count;
        format!(
            "{from} stopped: {} packets taken, {} skipped over by sequence number, {} late or twice, {} \
             unusable",
            c.packets, c.lost, c.late, c.malformed
        )
    }
}

/// Serves on `socket` until `stop`, saying through `say` who comes and goes.
pub fn serve(
    socket: &UdpSocket,
    process: Process,
    stop: &AtomicBool,
    say: &mut dyn FnMut(&str),
) -> Result<(), String> {
    sys::room(socket);
    socket.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    let mut packer = Packer::new(PAYLOAD_TYPE, sys::chance(), sys::chance() as u16);
    let mut sources: HashMap<SocketAddr, Source> = HashMap::new();
    let (mut buf, mut audio, mut out) = ([0u8; 2048], Vec::new(), Vec::new());
    let mut swept = Instant::now();
    let mut failed = false;
    while !stop.load(Ordering::SeqCst) {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let packet = &buf[..n];
                // Its own packets sent back to it would go round for ever.
                if let Some(h) = header(packet)
                    && h.ssrc != packer.ssrc()
                {
                    let source = sources.entry(from).or_insert_with(|| {
                        say(&format!("taking from {from}"));
                        Source::default()
                    });
                    source.count.packet(packet, CHANNELS, Instant::now());
                    let payload = &packet[h.payload..];
                    if !payload.is_empty() && payload.len().is_multiple_of(CHANNELS * 3) {
                        audio.clear();
                        audio.extend_from_slice(payload);
                        process.apply(&mut audio);
                        packer.packet_l24(h.timestamp, &audio, &mut out);
                        if let Err(e) = socket.send_to(&out, from)
                            && !std::mem::replace(&mut failed, true)
                        {
                            say(&format!("sending to {from}: {e} (said once)"));
                        }
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(format!("receiving: {e}")),
        }
        if swept.elapsed() >= Duration::from_millis(100) {
            swept = Instant::now();
            sources.retain(|&from, s| {
                let quiet = s.count.last.is_none_or(|at| at.elapsed() >= QUIET);
                if quiet {
                    say(&s.summary(from));
                }
                !quiet
            });
        }
    }
    for (&from, s) in &sources {
        say(&s.summary(from));
    }
    Ok(())
}
