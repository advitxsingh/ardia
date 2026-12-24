use std::sync::Arc;

use ardia_state::commands::Command;
use ardia_state::omnibox::bar_keywords::keyword_strings;
use ardia_state::omnibox::suggest::{CommandAction, PreparedAction};
use ardia_state::open_file::open_file_title;
use ardia_state::{BrowserState, WindowId};

pub(super) fn retitle(
    actions: &mut [Arc<PreparedAction>],
    state: &BrowserState,
    owner: &WindowId,
    focused: Option<&WindowId>,
) {
    let id = Command::OpenFile.id();
    let Some(row) = actions.iter_mut().find(|p| p.action().id == id) else {
        return;
    };
    let window = match state.window(owner.as_str()) {
        Some(_) => Some(owner),
        None => focused,
    };
    let renamed = window.and_then(|w| open_file_title(state, w.as_str()));
    let plain = Command::OpenFile.spec().command_bar_title(None);
    let title = renamed.unwrap_or(&plain);
    if row.action().title == title {
        return;
    }
    let mut keywords = keyword_strings(id);
    if renamed.is_some() {
        keywords.push(plain.to_lowercase());
    }
    *row = PreparedAction::new(CommandAction {
        title: title.to_owned(),
        keywords,
        ..row.action().clone()
    });
}
