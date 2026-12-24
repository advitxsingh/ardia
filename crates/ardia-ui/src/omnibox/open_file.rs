use std::sync::Arc;

use ardia_state::BrowserState;
use ardia_state::commands::Command;
use ardia_state::omnibox::suggest::PreparedAction;
use ardia_state::open_file::open_file_title;

pub(super) fn retitle(
    actions: &mut [Arc<PreparedAction>],
    state: &BrowserState,
    window: Option<&str>,
) {
    let Some(title) = window.and_then(|w| open_file_title(state, w)) else {
        return;
    };
    let id = Command::OpenFile.id();
    if let Some(row) = actions.iter_mut().find(|p| p.action().id == id) {
        let mut action = row.action().clone();
        action.keywords.push(action.title.to_lowercase());
        action.title = title.to_owned();
        *row = PreparedAction::new(action);
    }
}
