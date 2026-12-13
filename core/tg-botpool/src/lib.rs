//! Multi-bot pool, rate limiting, and anti-FloodWait scheduling.
//!
//! Design (see docs/ARCHITECTURE.md §13 and docs/rea/teldrive-botpool.md):
//! - Work unit = PART. Each part is uploaded by exactly one bot.
//! - Scheduler picks the least-loaded healthy bot (weighted round-robin +
//!   token availability + health history). Jitter 50–300 ms on start.
//! - `FLOOD_WAIT_X` is honored exactly (+ 0–10% jitter). The bot enters
//!   `Cooling` until that time and is never selected while cooling.
//! - AIMD global rate: additive increase, multiplicative decrease on flood.
//! - Circuit breaker per bot; permanent failures disable the bot.
//!
//! Time is injected via [`Clock`] so tests use virtual time. No network here:
//! this crate is pure scheduling logic, fully testable on the host.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;
use tg_core_types::{CoreError, CoreResult};

/// Injectable clock (milliseconds since epoch). Tests use a virtual clock.
pub trait Clock: Clone + Send + Sync {
    fn now_ms(&self) -> u64;
}

/// System clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Virtual clock for tests (atomic, no locks).
#[derive(Debug, Clone, Default)]
pub struct VirtualClock(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl VirtualClock {
    pub fn new(start_ms: u64) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
            start_ms,
        )))
    }
    pub fn advance_ms(&self, delta: u64) {
        self.0
            .fetch_add(delta, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn set_ms(&self, v: u64) {
        self.0.store(v, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Clock for VirtualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Bot lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotStatus {
    Active,
    Cooling,
    Resting,
    Disabled,
}

/// Per-bot runtime state.
#[derive(Debug, Clone)]
pub struct BotState {
    pub id: u64,
    pub status: BotStatus,
    pub cooldown_until_ms: u64,
    pub active_parts: usize,
    pub ok_count: u64,
    pub fail_count: u64,
    pub consecutive_failures: u32,
    pub ewma_latency_ms: f64,
    pub disabled_reason: Option<String>,
}

impl BotState {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            status: BotStatus::Active,
            cooldown_until_ms: 0,
            active_parts: 0,
            ok_count: 0,
            fail_count: 0,
            consecutive_failures: 0,
            ewma_latency_ms: 100.0,
            disabled_reason: None,
        }
    }

    /// True if the bot may be selected at `now_ms`.
    pub fn is_available(&self, now_ms: u64, max_active_parts: usize) -> bool {
        if self.status == BotStatus::Disabled {
            return false;
        }
        if self.status == BotStatus::Cooling && now_ms < self.cooldown_until_ms {
            return false;
        }
        if self.status == BotStatus::Resting && now_ms < self.cooldown_until_ms {
            return false;
        }
        self.active_parts < max_active_parts
    }
}

/// Scheduler configuration.
#[derive(Debug, Clone)]
pub struct PoolConfig {
    pub max_bots: usize,
    pub max_active_parts_per_bot: usize,
    pub circuit_breaker_threshold: u32,
    pub resting_threshold_secs: u64,
    pub max_channel_messages_per_minute: u32,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            max_bots: 20,
            max_active_parts_per_bot: 2,
            circuit_breaker_threshold: 5,
            resting_threshold_secs: 300,
            max_channel_messages_per_minute: 20,
        }
    }
}

/// Multi-bot pool scheduler (pure logic, no I/O).
#[derive(Debug)]
pub struct BotPool<C: Clock> {
    bots: HashMap<u64, BotState>,
    config: PoolConfig,
    clock: C,
    /// AIMD global rate multiplier in (0, 1]. Starts at 1.0.
    rate_multiplier: f64,
    /// Round-robin cursor for tie-breaking.
    cursor: usize,
}

impl<C: Clock> BotPool<C> {
    pub fn new(config: PoolConfig, clock: C) -> CoreResult<Self> {
        if config.max_bots == 0 || config.max_bots > 64 {
            return Err(CoreError::InvalidArgument("max_bots out of range".into()));
        }
        Ok(Self {
            bots: HashMap::new(),
            config,
            clock,
            rate_multiplier: 1.0,
            cursor: 0,
        })
    }

    /// Register a bot. Errors if the pool is full or the id exists.
    pub fn add_bot(&mut self, id: u64) -> CoreResult<()> {
        if self.bots.contains_key(&id) {
            return Err(CoreError::InvalidArgument(format!("bot {id} exists")));
        }
        if self.bots.len() >= self.config.max_bots {
            return Err(CoreError::InvalidArgument("pool full".into()));
        }
        self.bots.insert(id, BotState::new(id));
        Ok(())
    }

    /// Remove a bot.
    pub fn remove_bot(&mut self, id: u64) -> bool {
        self.bots.remove(&id).is_some()
    }

    /// Select the best available bot for one part, or `None` if all are
    /// cooling/resting/disabled/full. Never returns a cooling bot.
    pub fn select_bot(&mut self) -> Option<u64> {
        let now = self.clock.now_ms();
        let mut candidates: Vec<u64> = self
            .bots
            .values()
            .filter(|b| b.is_available(now, self.config.max_active_parts_per_bot))
            .map(|b| b.id)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        candidates.sort_unstable();
        // Least-loaded first, then fewest failures, then round-robin.
        candidates.sort_by(|a, b| {
            let ba = &self.bots[a];
            let bb = &self.bots[b];
            ba.active_parts
                .cmp(&bb.active_parts)
                .then(ba.fail_count.cmp(&bb.fail_count))
                .then(
                    ba.ewma_latency_ms
                        .partial_cmp(&bb.ewma_latency_ms)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
        });
        let best_load = self.bots[&candidates[0]].active_parts;
        let tied: Vec<u64> = candidates
            .into_iter()
            .filter(|id| self.bots[id].active_parts == best_load)
            .collect();
        let idx = self.cursor % tied.len();
        self.cursor = self.cursor.wrapping_add(1);
        Some(tied[idx])
    }

    /// Mark a part as started on a bot.
    pub fn on_part_started(&mut self, bot_id: u64) -> CoreResult<()> {
        let b = self
            .bots
            .get_mut(&bot_id)
            .ok_or_else(|| CoreError::NotFound(format!("bot {bot_id}")))?;
        b.active_parts += 1;
        Ok(())
    }

    /// Mark a part as finished successfully.
    pub fn on_part_success(&mut self, bot_id: u64, latency_ms: f64) {
        if let Some(b) = self.bots.get_mut(&bot_id) {
            b.active_parts = b.active_parts.saturating_sub(1);
            b.ok_count += 1;
            b.consecutive_failures = 0;
            // EWMA with alpha 0.2.
            b.ewma_latency_ms = 0.8 * b.ewma_latency_ms + 0.2 * latency_ms;
            // AIMD additive increase (slow).
            self.rate_multiplier = (self.rate_multiplier + 0.01).min(1.0);
        }
    }

    /// Record a FLOOD_WAIT_X: bot cools for exactly X (+ up to 10% jitter
    /// applied by caller via `jitter_fraction`), global rate drops sharply.
    /// Returns the cooldown duration applied.
    pub fn on_flood_wait(
        &mut self,
        bot_id: u64,
        wait_secs: u64,
        jitter_fraction: f64,
    ) -> Option<Duration> {
        let now = self.clock.now_ms();
        let jitter = (wait_secs as f64 * jitter_fraction.clamp(0.0, 0.1)) as u64;
        let total_secs = wait_secs + jitter;
        let until = now + total_secs * 1000;
        let b = self.bots.get_mut(&bot_id)?;
        b.active_parts = b.active_parts.saturating_sub(1);
        b.fail_count += 1;
        b.consecutive_failures += 1;
        if wait_secs > self.config.resting_threshold_secs {
            b.status = BotStatus::Resting;
        } else {
            b.status = BotStatus::Cooling;
        }
        b.cooldown_until_ms = until;
        // AIMD multiplicative decrease.
        self.rate_multiplier = (self.rate_multiplier * 0.5).max(0.05);
        Some(Duration::from_secs(total_secs))
    }

    /// Record a generic failure. Opens the circuit breaker after the
    /// configured consecutive-failure threshold.
    pub fn on_failure(&mut self, bot_id: u64) {
        if let Some(b) = self.bots.get_mut(&bot_id) {
            b.active_parts = b.active_parts.saturating_sub(1);
            b.fail_count += 1;
            b.consecutive_failures += 1;
            if b.consecutive_failures >= self.config.circuit_breaker_threshold {
                b.status = BotStatus::Cooling;
                b.cooldown_until_ms = self.clock.now_ms() + 60_000;
            }
        }
    }

    /// Disable a bot permanently (e.g. permanent error).
    pub fn disable_bot(&mut self, bot_id: u64, reason: impl Into<String>) {
        if let Some(b) = self.bots.get_mut(&bot_id) {
            b.status = BotStatus::Disabled;
            b.disabled_reason = Some(reason.into());
        }
    }

    /// Re-enable a disabled bot (admin action).
    pub fn enable_bot(&mut self, bot_id: u64) {
        if let Some(b) = self.bots.get_mut(&bot_id) {
            b.status = BotStatus::Active;
            b.consecutive_failures = 0;
            b.disabled_reason = None;
        }
    }

    /// Current AIMD rate multiplier.
    pub fn rate_multiplier(&self) -> f64 {
        self.rate_multiplier
    }

    /// Effective channel message rate (messages/minute) after AIMD.
    pub fn effective_messages_per_minute(&self) -> u32 {
        (self.config.max_channel_messages_per_minute as f64 * self.rate_multiplier) as u32
    }

    /// Snapshot of all bot states (for the Bot Health screen).
    pub fn snapshot(&self) -> Vec<BotState> {
        let mut v: Vec<BotState> = self.bots.values().cloned().collect();
        v.sort_by_key(|b| b.id);
        v
    }

    /// Earliest time (ms) when any bot becomes available, if none is now.
    pub fn next_available_ms(&self) -> Option<u64> {
        let now = self.clock.now_ms();
        if self.selectable_now() {
            return Some(now);
        }
        self.bots
            .values()
            .filter(|b| b.status == BotStatus::Cooling || b.status == BotStatus::Resting)
            .map(|b| b.cooldown_until_ms)
            .min()
    }

    fn selectable_now(&self) -> bool {
        let now = self.clock.now_ms();
        self.bots
            .values()
            .any(|b| b.is_available(now, self.config.max_active_parts_per_bot))
    }
}

/// Token-bucket rate limiter for channel messages (pure logic, virtual clock).
#[derive(Debug)]
pub struct TokenBucket {
    capacity: f64,
    tokens: f64,
    refill_per_ms: f64,
    last_refill_ms: u64,
}

impl TokenBucket {
    pub fn new(per_minute: u32, burst: f64) -> Self {
        Self {
            capacity: burst,
            tokens: burst,
            refill_per_ms: per_minute as f64 / 60_000.0,
            last_refill_ms: 0,
        }
    }

    fn refill(&mut self, now_ms: u64) {
        if now_ms > self.last_refill_ms {
            let elapsed = (now_ms - self.last_refill_ms) as f64;
            self.tokens = (self.tokens + elapsed * self.refill_per_ms).min(self.capacity);
            self.last_refill_ms = now_ms;
        }
    }

    /// Try to consume one token. Returns `true` if allowed.
    pub fn try_consume(&mut self, now_ms: u64) -> bool {
        self.refill(now_ms);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Milliseconds until the next token is available (0 if now).
    pub fn wait_ms(&self, now_ms: u64) -> u64 {
        let mut tokens = self.tokens;
        if now_ms > self.last_refill_ms {
            let elapsed = (now_ms - self.last_refill_ms) as f64;
            tokens = (tokens + elapsed * self.refill_per_ms).min(self.capacity);
        }
        if tokens >= 1.0 {
            return 0;
        }
        if self.refill_per_ms <= 0.0 {
            return u64::MAX;
        }
        ((1.0 - tokens) / self.refill_per_ms).ceil() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn pool_with(clock: VirtualClock, n: u64) -> BotPool<VirtualClock> {
        let mut p = BotPool::new(PoolConfig::default(), clock).unwrap();
        for i in 0..n {
            p.add_bot(i).unwrap();
        }
        p
    }

    #[test]
    fn never_selects_cooling_bot() {
        let clock = VirtualClock::new(0);
        let mut p = pool_with(clock.clone(), 2);
        p.on_flood_wait(0, 60, 0.0).unwrap();
        // Bot 0 cooling for 60s; only bot 1 selectable.
        for _ in 0..10 {
            assert_eq!(p.select_bot(), Some(1));
        }
        clock.advance_ms(60_000);
        // After cooldown, bot 0 selectable again.
        let sel = p.select_bot().unwrap();
        assert!(sel == 0 || sel == 1);
    }

    #[test]
    fn flood_wait_honored_exactly() {
        let clock = VirtualClock::new(1_000);
        let mut p = pool_with(clock.clone(), 1);
        let d = p.on_flood_wait(0, 30, 0.0).unwrap();
        assert_eq!(d, Duration::from_secs(30));
        assert_eq!(p.select_bot(), None);
        clock.advance_ms(29_999);
        assert_eq!(p.select_bot(), None);
        clock.advance_ms(1);
        assert_eq!(p.select_bot(), Some(0));
    }

    #[test]
    fn large_flood_marks_resting() {
        let clock = VirtualClock::new(0);
        let mut p = pool_with(clock, 1);
        p.on_flood_wait(0, 600, 0.0).unwrap();
        let s = p.snapshot();
        assert_eq!(s[0].status, BotStatus::Resting);
    }

    #[test]
    fn circuit_breaker_opens() {
        let clock = VirtualClock::new(0);
        let mut p = pool_with(clock, 1);
        for _ in 0..5 {
            p.on_failure(0);
        }
        assert_eq!(p.snapshot()[0].status, BotStatus::Cooling);
        assert_eq!(p.select_bot(), None);
    }

    #[test]
    fn aimd_drops_on_flood() {
        let clock = VirtualClock::new(0);
        let mut p = pool_with(clock, 2);
        let before = p.rate_multiplier();
        p.on_flood_wait(0, 10, 0.0).unwrap();
        assert!(p.rate_multiplier() < before);
        assert!(p.rate_multiplier() >= 0.05);
    }

    #[test]
    fn token_bucket_limits() {
        let mut tb = TokenBucket::new(20, 5.0);
        let mut allowed = 0;
        for _ in 0..10 {
            if tb.try_consume(0) {
                allowed += 1;
            }
        }
        assert_eq!(allowed, 5); // burst only
        assert!(tb.try_consume(60_000)); // refilled over 1 minute
    }

    proptest! {
        #[test]
        fn scheduler_never_returns_cooling(bot_count in 1u64..10, wait_secs in 1u64..600) {
            let clock = VirtualClock::new(0);
            let mut p = pool_with(clock, bot_count);
            p.on_flood_wait(0, wait_secs, 0.0).unwrap();
            if bot_count == 1 {
                prop_assert_eq!(p.select_bot(), None);
            } else {
                let sel = p.select_bot().unwrap();
                prop_assert_ne!(sel, 0);
            }
        }
    }
}
