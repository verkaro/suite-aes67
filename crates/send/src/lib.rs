//! Audio on the network, as it is sent (`README.md`): [`l24`] encodes a 24-bit sample, a
//! [`Packer`] makes one sender's RTP packets, each at a timestamp the caller gives, and a
//! [`Session`] makes the SAP packet that announces a stream.
//!
//! It has no sockets and no clock: where and when a packet goes, and what its timestamp means,
//! are the caller's.

mod rtp;
mod sap;
#[cfg(test)]
mod tests;

pub use rtp::{HIGHEST, LOWEST, Packer, l24};
pub use sap::Session;
