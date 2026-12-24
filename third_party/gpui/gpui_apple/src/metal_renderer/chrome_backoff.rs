use std::time::{Duration, Instant};

pub(super) const SLOW_ALLOCATION: Duration = Duration::from_millis(400);
pub(super) const FIRST_RETRY: Duration = Duration::from_secs(60);
const LONGEST_RETRY: Duration = Duration::from_secs(60 * 60);
const CALM: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(super) struct ChromeBackoff {
    suspended: bool,
    retry_at: Option<Instant>,
    wait: Duration,
}

impl ChromeBackoff {
    pub(super) fn is_suspended(&self) -> bool {
        self.suspended
    }

    pub(super) fn try_resume(&mut self, now: Instant) -> bool {
        self.suspended &= self.retry_at.is_some_and(|retry_at| now < retry_at);
        !self.suspended
    }

    pub(super) fn suspend(&mut self, now: Instant) {
        if self.retry_at.is_some_and(|retry_at| now >= retry_at + CALM) {
            self.wait = Duration::ZERO;
        }
        self.wait = (self.wait * 2).clamp(FIRST_RETRY, LONGEST_RETRY);
        self.retry_at = Some(now + self.wait);
        self.suspended = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_slow_allocation_doubles_the_wait_until_ten_calm_minutes_pass() {
        let mut now = Instant::now();
        let mut backoff = ChromeBackoff::default();
        assert!(backoff.try_resume(now));
        let moment = Duration::from_nanos(1);
        for (calm, minutes) in [
            (Duration::ZERO, 1),
            (CALM - moment, 2),
            (CALM, 1),
            (Duration::ZERO, 2),
            (Duration::ZERO, 4),
            (Duration::ZERO, 8),
            (Duration::ZERO, 16),
            (Duration::ZERO, 32),
            (Duration::ZERO, 60),
            (CALM - moment, 60),
            (CALM, 1),
        ] {
            let wait = Duration::from_secs(minutes * 60);
            now += calm;
            assert!(backoff.try_resume(now));
            backoff.suspend(now);
            assert!(!backoff.try_resume(now + wait - moment));
            assert!(backoff.is_suspended());
            now += wait;
            assert!(backoff.try_resume(now), "after {minutes} minutes");
            assert!(!backoff.is_suspended());
        }
    }
}
