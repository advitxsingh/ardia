use std::time::{Duration, Instant};

pub(super) const SLOW_ALLOCATION: Duration = Duration::from_millis(100);
pub(super) const FIRST_RETRY: Duration = Duration::from_secs(60);
const LONGEST_RETRY: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub(super) struct ChromeBackoff {
    retry_at: Option<Instant>,
    wait: Duration,
}

impl ChromeBackoff {
    pub(super) fn is_suspended(&self) -> bool {
        self.retry_at.is_some()
    }

    pub(super) fn try_resume(&mut self, now: Instant) -> bool {
        self.retry_at = self.retry_at.filter(|retry_at| now < *retry_at);
        !self.is_suspended()
    }

    pub(super) fn suspend(&mut self, now: Instant) {
        self.wait = (self.wait * 2).clamp(FIRST_RETRY, LONGEST_RETRY);
        self.retry_at = Some(now + self.wait);
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_failed_retry_doubles_the_wait_until_an_allocation_is_fast() {
        let mut now = Instant::now();
        let mut backoff = ChromeBackoff::default();
        assert!(backoff.try_resume(now));
        for minutes in [1, 2, 4, 8, 16, 32, 60, 60] {
            let wait = Duration::from_secs(minutes * 60);
            backoff.suspend(now);
            assert!(!backoff.try_resume(now + wait - Duration::from_nanos(1)));
            assert!(backoff.is_suspended());
            now += wait;
            assert!(backoff.try_resume(now), "after {minutes} minutes");
            assert!(!backoff.is_suspended());
        }
        backoff.reset();
        backoff.suspend(now);
        assert!(backoff.try_resume(now + FIRST_RETRY));
    }
}
