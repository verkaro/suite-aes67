//! A proof of concept (`POC.md`): machine A sends audio to machine B, B processes it and sends it
//! back at the same RTP timestamps, and A holds its own dry playback to them.
//!
//! - [`echo`]: B, `a67-return box`.
//! - [`send`]: A, `a67-return send`, over [`run`], which keeps A's account with no socket in it.
//! - [`audio`] and [`source`]: the one format, B's process, and what A plays.

pub mod audio;
pub mod echo;
pub mod run;
pub mod send;
pub mod source;
pub mod sys;
