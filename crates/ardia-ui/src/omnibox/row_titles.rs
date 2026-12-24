use std::sync::Arc;

use ardia_state::BrowserState;
use ardia_state::commands::Command;
use ardia_state::model::{SidebarSide, TabLayout};
use ardia_state::omnibox::bar_keywords::keyword_strings;
use ardia_state::omnibox::suggest::{CommandAction, PreparedAction};
use ardia_state::settings::AddressBar;

pub(super) fn retitle(
    rows: &mut [Arc<PreparedAction>],
    state: &BrowserState,
    window: Option<&str>,
) {
    let settings = &state.settings;
    let tab = window.and_then(|window| state.active_tab(window));
    let (engine_title, _) =
        ardia_state::engines::toggle_title(state, tab.map(|tab| tab.id.as_str()));
    let layout = window.map_or(settings.tab_layout, |window| state.tab_layout(window));
    let pinned_collapsed = window
        .and_then(|window| state.window(window))
        .and_then(|window| state.profile(window.profile_id.as_str()))
        .is_some_and(|profile| profile.pinned_collapsed == Some(true));
    let bookmarked = tab.is_some_and(|tab| crate::bookmarks_bar::tab_is_bookmarked(state, tab));
    for (command, applied, applied_title) in [
        (
            Command::TogglePageEngine,
            engine_title != Command::TogglePageEngine.title(None),
            engine_title,
        ),
        (
            Command::TogglePinnedRow,
            tab.is_some_and(|tab| tab.pin.is_some()),
            "Move out of Pinned",
        ),
        (
            Command::ToggleFullUrl,
            settings.show_full_url,
            "Hide Full URL",
        ),
        (
            Command::ToggleTabLayout,
            layout == TabLayout::Sidebar,
            "Show Tabs at Top",
        ),
        (
            Command::ToggleSidebarSide,
            settings.sidebar_side == SidebarSide::Right,
            "Sidebar on Left",
        ),
        (
            Command::ToggleAddressBar,
            settings.address_bar == AddressBar::Sidebar,
            "Show Address Bar in Toolbar",
        ),
        (
            Command::TogglePinnedFold,
            pinned_collapsed,
            "Expand Pinned Tabs",
        ),
        (
            Command::ToggleOpenLinksInLittleArdia,
            !settings.open_links_in_little_ardia,
            "Open Links from Other Apps in Little Ardia",
        ),
        (
            Command::ToggleJavaScriptFromAppleEvents,
            settings.allow_javascript_from_apple_events,
            "Disallow JavaScript from Apple Events",
        ),
        (Command::BookmarkPage, bookmarked, "Edit Bookmark"),
    ] {
        let usual = command.spec().command_bar_title(None);
        let title = if applied {
            applied_title
        } else {
            usual.as_str()
        };
        if let Some(row) = rows.iter_mut().find(|row| row.action().id == command.id())
            && row.action().title != title
        {
            let mut keywords = keyword_strings(command.id());
            keywords.extend(applied.then(|| usual.clone()));
            *row = PreparedAction::new(CommandAction {
                title: title.to_owned(),
                keywords,
                ..row.action().clone()
            });
        }
    }
}
