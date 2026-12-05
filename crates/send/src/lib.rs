//! Audio on the network, as it is sent (`README.md`): [`l24`] encodes a 24-bit sample, and a
//! [`Packer`] makes one sender's RTP packets, each at a timestamp the caller gives.
//!
//! It has no sockets and no clock: when a packet goes, and what its timestamp means, are the
//! caller's.

mod rtp;
#[cfg(test)]
mod tests;

pub use rtp::{HIGHEST, LOWEST, Packer, l24};
