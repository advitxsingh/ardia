use futures::channel::oneshot::{Receiver, Sender, channel};

use super::MockUiHost;

type Answer = Result<(), String>;

#[derive(Default)]
pub(super) struct Unlocks {
    refused: bool,
    held: Option<Vec<(String, Sender<Answer>)>>,
}

impl MockUiHost {
    pub fn refuse_unlock(&self, refused: bool) {
        self.unlocks.lock().refused = refused;
    }

    pub fn hold_unlocks(&self) {
        self.unlocks.lock().held = Some(Vec::new());
    }

    pub fn unanswered_unlocks(&self) -> Vec<String> {
        let unlocks = self.unlocks.lock();
        let held = unlocks.held.iter().flatten();
        held.map(|(id, _)| id.clone()).collect()
    }

    pub fn answer_unlock(&self, browser_id: &str, outcome: Answer) {
        let mut unlocks = self.unlocks.lock();
        let held = unlocks.held.as_mut().expect("unlocks are held");
        let at = held
            .iter()
            .position(|(id, _)| id == browser_id)
            .expect("the browser's key was asked for");
        let (_, answer) = held.remove(at);
        let _ = answer.send(outcome);
    }

    pub(super) fn ask_for_key(&self, browser_id: String, browser_name: String) -> Receiver<Answer> {
        let (answer, reply) = channel();
        let mut unlocks = self.unlocks.lock();
        if let Some(held) = unlocks.held.as_mut() {
            held.push((browser_id, answer));
            return reply;
        }
        let outcome = if unlocks.refused {
            Err(format!(
                "macOS didn't allow access to {browser_name}'s keychain item. Try again, or skip the encrypted data."
            ))
        } else {
            Ok(())
        };
        let _ = answer.send(outcome);
        reply
    }
}
