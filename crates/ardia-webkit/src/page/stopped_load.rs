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
        if !self.dropped() && !still_loading {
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

#[derive(Debug, Clone)]
pub struct Asked {
    pub url: String,
    pub history: bool,
    pub repeatable: bool,
    pub in_new_process: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryStep {
    asked: Option<Asked>,
    item: Option<String>,
    returned: Option<(u64, Asked)>,
}

impl HistoryStep {
    pub fn page_asked(&mut self) {
        self.returned = None;
    }

    pub fn allowed(&mut self, asked: Asked) {
        self.asked = Some(asked);
    }

    pub fn started(&mut self) {
        let step = self.asked.take().filter(|asked| asked.history);
        self.item = step.map(|asked| asked.url);
        self.returned = None;
    }

    pub fn settled(&mut self) {
        *self = Self::default();
    }

    pub fn returned_to(&mut self, shown: &str, ticket: u64) -> bool {
        let item = self.item.as_deref();
        let Some(redirect) = self
            .asked
            .take_if(|asked| item == Some(shown) && asked.url != shown && !asked.in_new_process)
        else {
            return false;
        };
        self.returned = Some((ticket, redirect));
        true
    }

    pub fn still_returned(&self, ticket: u64) -> bool {
        self.returned.as_ref().is_some_and(|(at, _)| *at == ticket)
    }

    pub fn take_redirect(&mut self) -> Option<Asked> {
        self.returned.take().map(|(_, redirect)| redirect)
    }
}

#[cfg(test)]
mod tests;
