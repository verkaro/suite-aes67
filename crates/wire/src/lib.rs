//! Audio on the network, as it is received: the Dexter family's first AES67 crate (`README.md`).
//!
//! - [`announcement`] and [`listen_sap`]: SAP announcements and their session descriptions.
//! - [`header`], [`l24`] and [`Count`]: RTP packets read and counted.
//! - [`join`], [`Stream`] and [`Probe`]: the sockets.
//! - [`Lane`] and [`Clock`]: a stream's samples put in place by timestamp.
//!
//! It receives only: nothing here announces, sends or follows a PTP clock.

mod lane;
mod net;
mod rtp;
mod sap;
#[cfg(test)]
mod tests;

pub use lane::{Clock, Lane, Out, window};
pub use net::{Probe, Stream, join};
pub use rtp::{Count, Header, header, l24};
pub use sap::{Announcement, SAP, announcement, listen_sap};
