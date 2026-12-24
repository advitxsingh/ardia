use std::sync::Arc;

use ardia_state::BrowserState;
use ardia_state::commands::Command;
use ardia_state::omnibox::suggest::{CommandAction, PreparedAction};

pub(super) fn retitle(
    rows: &mut [Arc<PreparedAction>],
    state: &BrowserState,
    window: Option<&str>,
) {
    let tab = window.and_then(|window| state.active_tab(window));
    let (engine_title, _) =
        ardia_state::engines::toggle_title(state, tab.map(|tab| tab.id.as_str()));
    let pinned_title = if tab.is_some_and(|tab| tab.pin.is_some()) {
        "Move out of Pinned"
    } else {
        Command::TogglePinnedRow.title(None)
    };
    for (command, title) in [
        (Command::TogglePageEngine, engine_title),
        (Command::TogglePinnedRow, pinned_title),
    ] {
        if let Some(row) = rows.iter_mut().find(|row| row.action().id == command.id())
            && row.action().title != title
        {
            *row = PreparedAction::new(CommandAction {
                title: title.to_owned(),
                ..row.action().clone()
            });
        }
    }
}
