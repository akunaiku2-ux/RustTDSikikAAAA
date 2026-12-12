//! Hybrid Logical Clock (HLC) — total order for index operations.
//!
//! Spec: `docs/SYNC_SPEC.md §A`. The clock is `(ms: u48, counter: u16)`; the
//! **total order** adds the `device_id` as a tiebreak, so two devices that
//! stamp the same millisecond and counter still sort deterministically.
//!
//! Why HLC and not wall-clock timestamps: phone clocks jump (timezone, NTP,
//! manual changes, dead battery). A plain `now()` ordering can silently
//! discard the *newer* edit. The counter keeps causality when physical time
//! does not advance, and [`Hlc::observe`] makes a receiver's clock strictly
//! ahead of anything it has seen.
//!
//! Monotonicity guarantee (property-tested): starting from any state, calling
//! [`HlcClock::tick`] or [`HlcClock::observe`] always produces a stamp that is
//! **strictly greater** than both the previous local stamp and the observed
//! remote stamp.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::fmt;

/// Physical-millisecond ceiling representable in 48 bits (~year 10889).
pub const MAX_MS: u64 = (1u64 << 48) - 1;
/// Counter overflow threshold.
pub const MAX_COUNTER: u16 = u16::MAX;

/// A hybrid logical timestamp plus the originating device.
///
/// Field order matters: the derived `Ord` compares `(ms, counter, device)`,
/// which is exactly the total order the spec requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Hlc {
    /// Physical component, milliseconds since the Unix epoch (48-bit range).
    pub ms: u64,
    /// Logical counter for a fixed millisecond.
    pub counter: u16,
    /// Originating device identifier (random per install).
    pub device: u64,
}

impl Hlc {
    /// Construct, rejecting out-of-range input instead of wrapping.
    pub fn new(ms: u64, counter: u16, device: u64) -> Option<Self> {
        if ms > MAX_MS {
            return None;
        }
        Some(Self {
            ms,
            counter,
            device,
        })
    }

    /// The zero stamp: sorts before every real operation.
    pub fn zero(device: u64) -> Self {
        Self {
            ms: 0,
            counter: 0,
            device,
        }
    }

    /// Same stamp with the device field cleared (useful for comparisons).
    pub fn without_device(self) -> (u64, u16) {
        (self.ms, self.counter)
    }
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}-{:016x}", self.ms, self.counter, self.device)
    }
}

/// Source of physical time. Injected so tests are deterministic.
pub trait PhysicalClock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// A manually advanced clock, used by tests and by replay tools.
#[derive(Debug, Default)]
pub struct ManualClock(std::sync::Mutex<u64>);

impl ManualClock {
    pub fn new(start_ms: u64) -> Self {
        Self(std::sync::Mutex::new(start_ms))
    }
    pub fn set(&self, ms: u64) {
        if let Ok(mut g) = self.0.lock() {
            *g = ms;
        }
    }
    pub fn advance(&self, by: u64) {
        if let Ok(mut g) = self.0.lock() {
            *g = g.saturating_add(by);
        }
    }
}

impl PhysicalClock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.lock().map(|g| *g).unwrap_or(0)
    }
}

/// Wraps a [`PhysicalClock`] and guarantees monotonic, causally consistent
/// stamps for one device.
#[derive(Debug)]
pub struct HlcClock<P: PhysicalClock> {
    device: u64,
    physical: P,
    last: (u64, u16),
    overflows: u64,
}

/// Error when the counter or the millisecond range is exhausted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HlcError {
    #[error("hybrid logical clock counter exhausted for this millisecond")]
    CounterExhausted,
    #[error("hybrid logical clock physical range exhausted (48-bit ms)")]
    RangeExhausted,
}

impl<P: PhysicalClock> HlcClock<P> {
    /// New clock for `device`, initialised to the zero stamp.
    pub fn new(device: u64, physical: P) -> Self {
        Self {
            device,
            physical,
            last: (0, 0),
            overflows: 0,
        }
    }

    pub fn device(&self) -> u64 {
        self.device
    }

    /// Last issued stamp.
    pub fn last(&self) -> Hlc {
        Hlc {
            ms: self.last.0,
            counter: self.last.1,
            device: self.device,
        }
    }

    /// Number of times the counter had to be bumped past a full millisecond
    /// (kept as a diagnostic: a large number means the physical clock is
    /// badly skewed or frozen).
    pub fn overflows(&self) -> u64 {
        self.overflows
    }

    /// Issue a stamp for a new local event.
    pub fn tick(&mut self) -> Result<Hlc, HlcError> {
        let wall = self.physical.now_ms().min(MAX_MS);
        let (last_ms, last_counter) = self.last;
        if wall > last_ms {
            self.last = (wall, 0);
        } else {
            // Physical time did not advance (or went backwards): stay at the
            // previous millisecond and use the counter.
            // A full counter borrows the next millisecond rather than stalling.
            let next = last_counter.checked_add(1);
            if next.is_none() {
                self.overflows = self.overflows.saturating_add(1);
                let bumped = last_ms.checked_add(1).ok_or(HlcError::RangeExhausted)?;
                if bumped > MAX_MS {
                    return Err(HlcError::RangeExhausted);
                }
                self.last = (bumped, 0);
            } else {
                self.last = (
                    last_ms,
                    next.ok_or(HlcError::CounterExhausted)?,
                );
            }
        }
        Ok(self.last())
    }

    /// Merge a stamp received from another device. Afterwards the local clock
    /// is strictly greater than the observed stamp, preserving causality.
    pub fn observe(&mut self, remote: Hlc) -> Result<Hlc, HlcError> {
        if remote.ms > MAX_MS {
            return Err(HlcError::RangeExhausted);
        }
        let wall = self.physical.now_ms().min(MAX_MS);
        let (last_ms, last_counter) = self.last;
        let new_ms = wall.max(remote.ms).max(last_ms);

        let counter = if new_ms == last_ms && new_ms == remote.ms {
            last_counter.max(remote.counter).checked_add(1)
        } else if new_ms == last_ms {
            last_counter.checked_add(1)
        } else if new_ms == remote.ms {
            remote.counter.checked_add(1)
        } else {
            Some(0)
        };

        match counter {
            Some(c) => {
                self.last = (new_ms, c);
                Ok(self.last())
            }
            None => {
                // Counter exhausted at this millisecond: borrow the next one.
                self.overflows = self.overflows.saturating_add(1);
                let bumped = new_ms.checked_add(1).ok_or(HlcError::RangeExhausted)?;
                if bumped > MAX_MS {
                    return Err(HlcError::RangeExhausted);
                }
                self.last = (bumped, 0);
                Ok(self.last())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(start: u64, device: u64) -> HlcClock<ManualClock> {
        HlcClock::new(device, ManualClock::new(start))
    }

    #[test]
    fn tick_uses_wall_clock_when_time_advances() {
        let mut c = clock(1_000, 7);
        assert_eq!(c.tick().unwrap().ms, 1_000);
        c.physical.advance(5);
        let t = c.tick().unwrap();
        assert_eq!((t.ms, t.counter), (1_005, 0));
    }

    #[test]
    fn repeated_ticks_in_the_same_millisecond_increase_the_counter() {
        let mut c = clock(500, 1);
        let a = c.tick().unwrap();
        let b = c.tick().unwrap();
        let d = c.tick().unwrap();
        assert_eq!((a.counter, b.counter, d.counter), (0, 1, 2));
        assert!(a < b && b < d);
    }

    #[test]
    fn a_backwards_wall_clock_never_rewinds_the_stamp() {
        let mut c = clock(10_000, 1);
        let first = c.tick().unwrap();
        c.physical.set(9_000); // clock jumped back an hour
        let second = c.tick().unwrap();
        assert!(second > first, "{second} must sort after {first}");
        assert_eq!(second.ms, first.ms);
        assert_eq!(second.counter, first.counter + 1);
    }

    #[test]
    fn observe_puts_the_local_clock_strictly_ahead() {
        let mut c = clock(100, 1);
        let remote = Hlc {
            ms: 5_000,
            counter: 3,
            device: 2,
        };
        let mine = c.observe(remote).unwrap();
        assert!(mine > remote);
        assert_eq!(mine.ms, 5_000);
        assert_eq!(mine.counter, 4);
    }

    #[test]
    fn observe_with_behind_wall_clock_still_advances_past_remote() {
        let mut c = clock(10, 1);
        let remote = Hlc {
            ms: 10,
            counter: 9,
            device: 2,
        };
        let mine = c.observe(remote).unwrap();
        assert!(mine > remote);
        assert_eq!(mine.counter, 10);
    }

    #[test]
    fn counter_exhaustion_borrows_the_next_millisecond() {
        let mut c = clock(1_000, 1);
        c.last = (1_000, MAX_COUNTER);
        let t = c.tick().unwrap();
        assert_eq!((t.ms, t.counter), (1_001, 0));
        assert_eq!(c.overflows(), 1);
    }

    #[test]
    fn observe_counter_exhaustion_borrows_the_next_millisecond() {
        let mut c = clock(1_000, 1);
        c.last = (2_000, MAX_COUNTER);
        let remote = Hlc {
            ms: 2_000,
            counter: MAX_COUNTER,
            device: 9,
        };
        let t = c.observe(remote).unwrap();
        assert_eq!((t.ms, t.counter), (2_001, 0));
        assert!(t > remote);
    }

    #[test]
    fn range_exhaustion_is_an_error_not_a_wrap() {
        let mut c = clock(MAX_MS, 1);
        c.last = (MAX_MS, MAX_COUNTER);
        assert_eq!(c.tick(), Err(HlcError::RangeExhausted));
        assert!(Hlc::new(MAX_MS + 1, 0, 1).is_none());
    }

    #[test]
    fn total_order_breaks_ties_by_device() {
        let a = Hlc {
            ms: 5,
            counter: 1,
            device: 10,
        };
        let b = Hlc {
            ms: 5,
            counter: 1,
            device: 11,
        };
        assert!(a < b, "device id must break ties deterministically");
    }

    #[test]
    fn display_is_stable_and_sortable_by_eye() {
        let h = Hlc {
            ms: 1_700_000_000_000,
            counter: 3,
            device: 0xabcd,
        };
        assert_eq!(h.to_string(), "1700000000000-3-000000000000abcd");
    }

    #[test]
    fn stamps_are_monotonic_under_random_wall_clock_jumps() {
        // Deterministic pseudo-random jitter without extra dependencies.
        let mut c = clock(1_000, 42);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut prev = c.tick().unwrap();
        for _ in 0..5_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let jitter = (seed % 4_000) as i64 - 2_000;
            let now = (prev.ms as i64 + jitter).clamp(0, MAX_MS as i64) as u64;
            c.physical.set(now);
            let next = if seed % 3 == 0 {
                let remote = Hlc {
                    ms: now.saturating_sub(seed % 500),
                    counter: (seed % 7) as u16,
                    device: seed,
                };
                c.observe(remote).unwrap()
            } else {
                c.tick().unwrap()
            };
            assert!(next > prev, "{next} !> {prev}");
            prev = next;
        }
    }
}
