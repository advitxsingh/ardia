use std::time::Duration;

use gpui::{Context, Window};

use super::{ImportWindowView, Stage};

const KEY_QUIET_AFTER: Duration = Duration::from_secs(10);

pub(crate) enum KeyRead {
    Asking { quiet: bool, _clock: gpui::Task<()> },
    Held,
}

impl ImportWindowView {
    pub(super) fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.chosen().cloned() else {
            return;
        };
        match self.key_reads.get(&browser.id) {
            Some(KeyRead::Asking { .. }) => return,
            Some(KeyRead::Held) => {
                if let Some(plan) = self.plan() {
                    self.start(plan);
                }
                return;
            }
            None => {}
        }
        self.stage = Stage::Unlock { error: None };
        let id = browser.id;
        let timed = id.clone();
        let _clock = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(KEY_QUIET_AFTER).await;
            let _ = view.update(cx, |view, cx| {
                if let Some(KeyRead::Asking { quiet, .. }) = view.key_reads.get_mut(&timed) {
                    *quiet = true;
                    cx.notify();
                }
            });
        });
        let asking = KeyRead::Asking {
            quiet: false,
            _clock,
        };
        self.key_reads.insert(id.clone(), asking);
        let answer = self.host.unlock_import(id.clone(), browser.name);
        cx.spawn_in(window, async move |view, cx| {
            let outcome = answer.await.unwrap_or_else(|_| Err("cancelled".into()));
            let _ = view.update(cx, |view, cx| {
                view.take_key_answer(id, outcome);
                cx.notify();
            });
        })
        .detach();
    }

    fn take_key_answer(&mut self, browser: String, outcome: Result<(), String>) {
        self.key_reads.remove(&browser);
        let shown = matches!(self.stage, Stage::Unlock { .. })
            && self.source.as_deref() == Some(browser.as_str());
        match outcome {
            Ok(()) => {
                self.key_reads.insert(browser, KeyRead::Held);
                if shown && let Some(plan) = self.plan() {
                    self.start(plan);
                }
            }
            Err(error) if shown => self.stage = Stage::Unlock { error: Some(error) },
            Err(_) => {}
        }
    }

    pub(super) fn key_wait_is_quiet(&self) -> Option<bool> {
        match self.key_reads.get(self.source.as_ref()?)? {
            KeyRead::Asking { quiet, .. } => Some(*quiet),
            KeyRead::Held => None,
        }
    }
}
