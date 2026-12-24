use ardia_state::splits::{MAX_SPLIT_PANES, SplitSide};
use ardia_state::{Action, BrowserState, TabId, WindowId};

pub(crate) fn split_command(tab: &TabId) -> crate::msg::Msg {
    crate::msg::Msg::Command(format!("openSplitPane:{tab}").into())
}

pub(crate) fn pane_action(window: WindowId, side: SplitSide, beside: Option<&str>) -> Action {
    match beside {
        Some(tab) => Action::OpenSplitPaneBeside {
            tab: TabId::new(tab),
            side,
        },
        None => Action::OpenSplitPane {
            window,
            side,
            url: None,
        },
    }
}

fn full_around(state: &BrowserState, tab: &str) -> bool {
    state
        .split_of(tab)
        .is_some_and(|split| split.pane_count() >= MAX_SPLIT_PANES)
}

pub fn split_maxed_out(state: &BrowserState, window: &str) -> bool {
    state
        .active_tab(window)
        .is_some_and(|tab| full_around(state, tab.id.as_str()))
}

pub(crate) fn full_split_toast(state: &BrowserState, action: &Action) -> Option<Action> {
    let tab = match action {
        Action::OpenSplitPane { window, .. } => state.active_tab(window.as_str()),
        Action::OpenSplitPaneBeside { tab, .. } => state.tab(tab.as_str()),
        _ => None,
    }?;
    full_around(state, tab.id.as_str()).then(|| super::maxed_out_toast(&tab.window_id))
}
