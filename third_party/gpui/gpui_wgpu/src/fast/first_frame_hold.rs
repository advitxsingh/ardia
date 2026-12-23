use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const LONGEST_HOLD: Duration = Duration::from_secs(10);

pub(crate) struct Hold {
    drawn: Arc<AtomicBool>,
    until: Instant,
}

impl Hold {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            drawn: Arc::default(),
            until: now + LONGEST_HOLD,
        }
    }

    pub(crate) fn on_drawn(&self) -> impl FnOnce() + Send + 'static {
        let drawn = Arc::clone(&self.drawn);
        move || drawn.store(true, Ordering::Release)
    }

    pub(crate) fn lasts(&self, now: Instant) -> bool {
        !self.drawn.load(Ordering::Acquire) && now < self.until
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_frame_is_held_until_it_is_drawn_or_the_driver_took_too_long() {
        let start = Instant::now();
        let hold = Hold::new(start);
        let drawn = hold.on_drawn();
        let late = start + LONGEST_HOLD;
        assert!(hold.lasts(start));
        assert!(hold.lasts(late - Duration::from_nanos(1)));
        assert!(!hold.lasts(late), "a driver that never answers");
        drawn();
        assert!(!hold.lasts(start), "a drawn frame");
    }
}
