#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Provisional,
    HandedOver,
    Lost,
    Dropped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoppedLoad {
    stage: Stage,
    stopped: bool,
}

impl StoppedLoad {
    pub fn started(&mut self) {
        *self = Self {
            stage: Stage::Provisional,
            stopped: false,
        };
    }

    pub fn settled(&mut self) -> bool {
        std::mem::take(self).dropped()
    }

    pub fn failed(&mut self, still_loading: bool) {
        if !self.dropped() && !(self.stage == Stage::Lost && still_loading) {
            self.settled();
        }
    }

    pub fn progress_filled(&mut self) -> bool {
        if self.stage == Stage::Provisional {
            self.stage = Stage::HandedOver;
        }
        self.owes_stop()
    }

    pub fn lost_by_webkit(&mut self) {
        if matches!(self.stage, Stage::Provisional | Stage::HandedOver) {
            self.stage = Stage::Lost;
        }
    }

    pub fn take_lost(&mut self) -> bool {
        let reopen = self.stage == Stage::Lost && !self.stopped;
        if reopen {
            self.stage = Stage::HandedOver;
        }
        reopen
    }

    pub fn owes_stop(self) -> bool {
        matches!(self.stage, Stage::HandedOver | Stage::Lost) && self.stopped
    }

    pub fn stop_pressed(&mut self) {
        self.stopped = self.stage != Stage::Idle;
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
}

#[derive(Debug)]
pub struct Asked {
    pub url: String,
    pub history: bool,
    pub repeatable: bool,
}

#[derive(Debug, Default)]
pub struct HistoryStep {
    asked: Option<Asked>,
    item: Option<String>,
}

impl HistoryStep {
    pub fn asked(&mut self, asked: Asked) {
        self.asked = Some(asked);
    }

    pub fn started(&mut self) {
        let step = self.asked.take().filter(|asked| asked.history);
        self.item = step.map(|asked| asked.url);
    }

    pub fn returned_to(&self, shown: &str) -> bool {
        self.item.as_deref() == Some(shown)
            && self.asked.as_ref().is_some_and(|asked| asked.url != shown)
    }

    pub fn take_redirect(&mut self) -> Option<String> {
        self.item = None;
        let redirect = self.asked.take().filter(|asked| asked.repeatable);
        redirect.map(|asked| asked.url)
    }
}

#[cfg(test)]
mod tests;
