use gpui::{Bounds, Pixels};

type Frame = Bounds<Pixels>;

#[derive(Clone, Copy)]
enum Phase {
    Normal,
    Entering(Frame),
    Managed(Frame),
    Switching(Frame),
    Unsettled,
    Restoring(Frame),
}

#[derive(Clone, Copy)]
pub(super) struct Placement {
    normal: Frame,
    phase: Phase,
}

impl Placement {
    pub(super) fn new(normal: Frame) -> Self {
        Self {
            normal,
            phase: Phase::Normal,
        }
    }

    pub(super) fn mode_change(&mut self, live: Frame, was_managed: bool, managed: bool) {
        self.phase = match (was_managed, managed, self.phase) {
            (false, true, Phase::Restoring(_)) | (true, true, _) => Phase::Switching(live),
            (false, true, _) => Phase::Entering(live),
            (
                true,
                false,
                Phase::Entering(frame) | Phase::Managed(frame) | Phase::Switching(frame),
            ) if frame == live => Phase::Restoring(live),
            (true, false, Phase::Unsettled) => {
                self.normal = live;
                Phase::Restoring(live)
            }
            (true, false, _) => {
                self.normal = live;
                Phase::Normal
            }
            _ => self.phase,
        }
    }

    pub(super) fn configure(&mut self, live: Frame) {
        match self.phase {
            Phase::Entering(previous) if previous != live => {
                self.phase = if previous == self.normal {
                    Phase::Managed(live)
                } else {
                    Phase::Unsettled
                };
                self.normal = previous;
            }
            Phase::Switching(previous) if previous != live => self.phase = Phase::Managed(live),
            Phase::Restoring(previous) if previous != live => *self = Self::new(live),
            _ => {}
        }
    }

    pub(super) fn confirm(&mut self, live: Frame, managed: bool) {
        if managed {
            self.phase = Phase::Managed(live);
        } else {
            *self = Self::new(live);
        }
    }

    pub(super) fn pointer_moved(&mut self, live: Frame) {
        if matches!(self.phase, Phase::Normal) && self.normal.size == live.size {
            self.normal.origin = live.origin;
        }
    }

    pub(super) fn report(&self, live: Frame, managed_or_hidden: bool) -> Frame {
        if managed_or_hidden || matches!(self.phase, Phase::Restoring(_)) {
            self.normal
        } else {
            live
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn frame(n: u8) -> Frame {
        let n = f32::from(n);
        Frame::new(
            point(px(10. * n), px(20.)),
            size(px(800. + n * 120.), px(600.)),
        )
    }

    #[test]
    fn confirmation_settles_a_restore_without_another_configure() {
        let mut placement = Placement::new(frame(0));
        placement.mode_change(frame(0), false, true);
        placement.configure(frame(1));
        placement.mode_change(frame(1), true, true);
        placement.configure(frame(2));
        placement.mode_change(frame(2), true, false);
        assert_eq!(placement.report(frame(2), false), frame(0));
        placement.confirm(frame(2), false);
        assert_eq!(placement.report(frame(2), false), frame(2));
    }

    #[test]
    fn every_six_event_sequence_preserves_normal_and_managed_placement() {
        fn walk(p: Placement, live: Frame, managed: bool, hidden: bool, depth: u8) {
            if depth == 0 {
                return;
            }
            for action in 0..8 {
                let (mut next, mut bounds, mut next_managed, mut invisible) =
                    (p, live, managed, hidden);
                match action {
                    0..=2 => {
                        bounds = frame(action);
                        next.configure(bounds);
                        if managed {
                            assert!(
                                next.normal == p.normal
                                    || matches!(p.phase, Phase::Entering(before) if next.normal == before)
                            );
                        }
                        if bounds == live
                            && !matches!(p.phase, Phase::Entering(_) | Phase::Restoring(_))
                        {
                            assert_eq!(next.normal, p.normal);
                        }
                    }
                    3 => {
                        next_managed = !managed;
                        next.mode_change(live, managed, next_managed);
                        if next_managed {
                            assert_eq!(next.normal, p.normal);
                        }
                    }
                    4 if managed => {
                        next.mode_change(live, true, true);
                        let mut switched = next;
                        switched.configure(frame(2));
                        assert_eq!(switched.normal, p.normal);
                        switched.mode_change(frame(2), true, false);
                        assert_eq!(switched.report(frame(2), false), p.normal);
                    }
                    5 => {
                        bounds.origin.x += px(10.);
                        if !managed && !hidden {
                            next.pointer_moved(bounds);
                        }
                        assert_eq!(next.normal.size, p.normal.size);
                    }
                    6 if !hidden => {
                        next.confirm(live, managed);
                        assert_eq!(next.normal, if managed { p.normal } else { live });
                    }
                    7 => invisible = !hidden,
                    _ => continue,
                }
                let reported = next.report(bounds, next_managed || invisible);
                if next_managed || invisible {
                    assert_eq!(reported, next.normal);
                } else if matches!(next.phase, Phase::Normal) {
                    assert_eq!(reported, bounds);
                }
                walk(next, bounds, next_managed, invisible, depth - 1);
            }
        }
        walk(Placement::new(frame(0)), frame(0), false, false, 6);
    }
}
