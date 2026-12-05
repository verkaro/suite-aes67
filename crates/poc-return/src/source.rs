//! What A plays: noise that can be made again from its seed, or a file of raw audio.

use std::fs::File;
use std::io::{BufReader, ErrorKind, Read};
use std::path::Path;

use a67_send::{HIGHEST, l24};

use crate::audio::{CHANNELS, PAYLOAD, Payload};

/// How far noise is brought down when it's to be heard: a thirty-second of full scale, -30 dBFS
/// at its peaks.
pub const QUIET: u32 = 5;

pub enum Source {
    Noise { state: u64, shift: u32 },
    File(BufReader<Box<dyn Read + Send>>),
}

impl Source {
    /// White noise within ±(2^23 - 1), so that every sample has an opposite, brought down by
    /// `shift` bits.
    pub fn noise(seed: u64, shift: u32) -> Source {
        Source::Noise { state: seed, shift }
    }

    /// Raw signed 24-bit little-endian stereo at 48 kHz.
    pub fn file(path: &Path) -> Result<Source, String> {
        let said = |e: std::io::Error| format!("{}: {e}", path.display());
        let file = File::open(path).map_err(said)?;
        let meta = file.metadata().map_err(said)?;
        if meta.is_file() {
            if meta.len() == 0 {
                return Err(format!("{}: there's nothing in it", path.display()));
            }
            if !meta.len().is_multiple_of(CHANNELS as u64 * 3) {
                return Err(format!("{}: not whole frames of 24-bit stereo", path.display()));
            }
        }
        Ok(Source::File(BufReader::with_capacity(1 << 16, Box::new(file))))
    }

    /// Puts the next packet's audio in `payload`, as sent. The last of a file is filled out with
    /// silence. `false` when there is no more.
    pub fn next(&mut self, payload: &mut Payload) -> Result<bool, String> {
        match self {
            Source::Noise { state, shift } => {
                for s in payload.as_chunks_mut::<3>().0 {
                    let v = ((splitmix(state) >> 40) as i32 - (1 << 23)).max(-HIGHEST);
                    *s = l24(v >> *shift);
                }
                Ok(true)
            }
            Source::File(file) => {
                let mut raw = [0u8; PAYLOAD];
                let mut n = 0;
                while n < PAYLOAD {
                    match file.read(&mut raw[n..]) {
                        Ok(0) => break,
                        Ok(more) => n += more,
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(e) => return Err(format!("reading the source: {e}")),
                    }
                }
                for (out, s) in payload.as_chunks_mut::<3>().0.iter_mut().zip(raw.as_chunks::<3>().0) {
                    *out = [s[2], s[1], s[0]];
                }
                Ok(n > 0)
            }
        }
    }
}

/// SplitMix64: the next of a sequence that its first state fixes.
pub fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::sample;

    #[test]
    fn noise_repeats_from_its_seed_and_every_sample_has_an_opposite() {
        let (mut a, mut b, mut c) = (Source::noise(3, 0), Source::noise(3, 0), Source::noise(4, 0));
        let (mut x, mut y, mut z) = ([0; PAYLOAD], [0; PAYLOAD], [0; PAYLOAD]);
        let mut loudest = 0;
        for _ in 0..1000 {
            for (s, p) in [(&mut a, &mut x), (&mut b, &mut y), (&mut c, &mut z)] {
                assert!(s.next(p).unwrap());
            }
            assert_eq!(x, y);
            assert_ne!(x, z);
            for s in x.as_chunks::<3>().0 {
                assert!(sample(*s).abs() <= HIGHEST);
                loudest = loudest.max(sample(*s).abs());
            }
        }
        assert!(loudest > HIGHEST / 100 * 99);
    }

    #[test]
    fn quiet_noise_is_thirty_db_down() {
        let (mut s, mut p) = (Source::noise(1, QUIET), [0; PAYLOAD]);
        for _ in 0..100 {
            s.next(&mut p).unwrap();
            assert!(p.as_chunks::<3>().0.iter().all(|s| sample(*s).abs() <= 1 << (23 - QUIET)));
        }
    }

    #[test]
    fn a_file_is_turned_to_the_order_sent_and_filled_out_at_its_end() {
        // One frame: 0x010203 on the left, -1 on the right.
        let raw: &'static [u8] = &[3, 2, 1, 0xff, 0xff, 0xff];
        let mut s = Source::File(BufReader::new(Box::new(raw)));
        let mut p = [9; PAYLOAD];
        assert!(s.next(&mut p).unwrap());
        assert_eq!(p[..6], [1, 2, 3, 0xff, 0xff, 0xff]);
        assert!(p[6..].iter().all(|&b| b == 0));
        assert!(!s.next(&mut p).unwrap());
    }
}
