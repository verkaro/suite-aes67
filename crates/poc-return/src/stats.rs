//! Round trips counted in bins, so that an hour of them takes no more room than a second.

use std::time::Duration;

/// To a hundred milliseconds the bins are 10 µs wide, and from there to forty seconds 1 ms.
const FINE: u64 = 10;
const FINE_BINS: u64 = 10_000;
const COARSE: u64 = 1000;
const BINS: u64 = FINE_BINS + 39_900;

#[derive(Debug, Clone)]
pub struct Trips {
    bins: Vec<u64>,
    count: u64,
    least: u64,
    greatest: u64,
}

/// What is said of them. The median and the percentiles are the top of their bin; the least and
/// the greatest are exact, to the microsecond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spread {
    pub count: u64,
    pub least: Duration,
    pub median: Duration,
    pub p99: Duration,
    pub p999: Duration,
    pub greatest: Duration,
}

impl Default for Trips {
    fn default() -> Trips {
        Trips { bins: vec![0; BINS as usize], count: 0, least: u64::MAX, greatest: 0 }
    }
}

fn bin(us: u64) -> u64 {
    if us < FINE * FINE_BINS {
        us / FINE
    } else {
        (FINE_BINS + (us - FINE * FINE_BINS) / COARSE).min(BINS - 1)
    }
}

fn top(bin: u64) -> u64 {
    if bin < FINE_BINS { (bin + 1) * FINE } else { FINE * FINE_BINS + (bin - FINE_BINS + 1) * COARSE }
}

impl Trips {
    pub fn add(&mut self, us: u64) {
        self.bins[bin(us) as usize] += 1;
        self.count += 1;
        self.least = self.least.min(us);
        self.greatest = self.greatest.max(us);
    }

    pub fn spread(&self) -> Option<Spread> {
        if self.count == 0 {
            return None;
        }
        // The trip that `thousandths` of them were no longer than.
        let at = |thousandths: u64| {
            let rank = (self.count * thousandths).div_ceil(1000).max(1);
            let mut seen = 0;
            let found = self.bins.iter().position(|&n| {
                seen += n;
                seen >= rank
            });
            let us = top(found.expect("the rank is within the count") as u64);
            Duration::from_micros(us.clamp(self.least, self.greatest))
        };
        Some(Spread {
            count: self.count,
            least: Duration::from_micros(self.least),
            median: at(500),
            p99: at(990),
            p999: at(999),
            greatest: Duration::from_micros(self.greatest),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spread_is_read_from_the_bins() {
        let mut t = Trips::default();
        assert_eq!(t.spread(), None);
        for us in 1..=1000 {
            t.add(us * 100); // 0.1 to 100 ms
        }
        let s = t.spread().unwrap();
        let us = |d: Duration| d.as_micros();
        assert_eq!((s.count, us(s.least), us(s.greatest)), (1000, 100, 100_000));
        assert_eq!((us(s.median), us(s.p99), us(s.p999)), (50_010, 99_010, 99_910));
    }

    #[test]
    fn long_trips_have_wider_bins_and_the_longest_are_kept_exact() {
        let mut t = Trips::default();
        t.add(250_500);
        t.add(90_000_000);
        let s = t.spread().unwrap();
        assert_eq!((s.median.as_micros(), s.greatest.as_secs()), (251_000, 90));
    }
}
