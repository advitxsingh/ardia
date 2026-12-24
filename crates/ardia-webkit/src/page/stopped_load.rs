#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Provisional,
    HandedOver,
    Committed,
    Dropped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoppedLoad {
    stage: Stage,
    stopped: bool,
    newer_sent: bool,
}

impl StoppedLoad {
    pub fn started(&mut self) {
        *self = Self {
            stage: Stage::Provisional,
            ..Self::default()
        };
    }

    pub fn committed(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = if self.newer_sent {
                Stage::Idle
            } else {
                Stage::Committed
            };
        }
    }

    pub fn finished(&mut self, still_loading: bool) {
        if self.stage == Stage::Committed {
            self.stage = if still_loading {
                Stage::Dropped
            } else {
                Stage::Idle
            };
        }
    }

    pub fn settled(&mut self) -> bool {
        std::mem::take(self).dropped()
    }

    pub fn replaced(&mut self) -> bool {
        let showed_committed = self.shows_committed();
        self.stage = match self.stage {
            Stage::Committed => Stage::Idle,
            Stage::Dropped => Stage::HandedOver,
            stage => stage,
        };
        self.stopped = false;
        self.newer_sent = true;
        showed_committed
    }

    pub fn progress_filled(&mut self) -> bool {
        if self.stage == Stage::Provisional {
            self.stage = Stage::HandedOver;
        }
        self.owes_stop()
    }

    pub fn owes_stop(self) -> bool {
        self.stage == Stage::HandedOver && self.stopped
    }

    pub fn stop_pressed(&mut self) {
        self.stopped = self.stage != Stage::Idle;
        self.newer_sent = false;
    }

    pub fn stop_sent(&mut self, still_loading: bool) -> bool {
        let lost = still_loading && self.owes_stop();
        if lost {
            self.stage = Stage::Dropped;
        } else if !still_loading && !self.dropped() {
            self.settled();
        }
        lost
    }

    pub fn dropped(self) -> bool {
        self.stage == Stage::Dropped
    }

    pub fn shows_committed(self) -> bool {
        matches!(self.stage, Stage::Committed | Stage::Dropped)
    }
}

#[cfg(test)]
mod tests;
