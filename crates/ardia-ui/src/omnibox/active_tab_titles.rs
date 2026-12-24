use std::sync::Arc;

use ardia_state::BrowserState;
use ardia_state::commands::Command;
use ardia_state::omnibox::suggest::{CommandAction, PreparedAction};

pub(super) fn retitle(
    rows: &mut [Arc<PreparedAction>],
    state: &BrowserState,
    window: Option<&str>,
) {
    let Some(tab) = window.and_then(|window| state.active_tab(window)) else {
        return;
    };
    let (engine_title, _) = ardia_state::engines::toggle_title(state, Some(tab.id.as_str()));
    let pinned_title = tab.pin.is_some().then_some("Move out of Pinned");
    for (command, title) in [
        (Command::TogglePageEngine, Some(engine_title)),
        (Command::TogglePinnedRow, pinned_title),
    ] {
        let row = rows.iter_mut().find(|row| row.action().id == command.id());
        if let (Some(row), Some(title)) = (row, title) {
            *row = PreparedAction::new(CommandAction {
                title: title.to_owned(),
                ..row.action().clone()
            });
        }
    }
}
