use ardia_state::omnibox::suggest::Suggestion;
use ardia_state::splits::SplitSide;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId};
use gpui::TestAppContext;

use super::support::Browser;
use crate::UiHost;

const MUTE: &str = "toggleMute";
const DUPLICATES: &str = "closeDuplicateTabs";

fn titled(items: &[Suggestion], wanted: &str) -> Option<String> {
    items.iter().find_map(|item| match item {
        Suggestion::Action { id, title, .. } if id == wanted => Some(title.clone()),
        _ => None,
    })
}

fn new_tab_row(browser: &Browser, cx: &mut TestAppContext, wanted: &str) -> Option<String> {
    browser.view(cx, |view| {
        assert!(view.panel.is_hero(), "the New Tab page's bar stays open");
        titled(&view.panel.result.items, wanted)
    })
}

fn pane_row(
    browser: &Browser,
    cx: &mut TestAppContext,
    pane: &TabId,
    wanted: &str,
) -> Option<String> {
    browser.view(cx, |view| {
        titled(&view.split_empty.panes[pane].panel.result.items, wanted)
    })
}

fn muted(browser: &Browser, tab: &TabId) -> bool {
    browser.state().tab(tab.as_str()).unwrap().muted
}

#[gpui::test]
fn an_open_bar_lists_rows_for_its_own_window_as_it_is_now(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let page = browser.active();
    let url = browser.state().tab(page.as_str()).unwrap().url.clone();

    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let blank = browser.active();
    browser.typed(cx, "mute tab");
    assert_eq!(new_tab_row(&browser, cx, MUTE).as_deref(), Some("Mute Tab"));
    browser.keys(cx, "enter");
    assert!(muted(&browser, &blank));
    browser.typed(cx, "mute tab");
    assert_eq!(
        new_tab_row(&browser, cx, MUTE).as_deref(),
        Some("Unmute Tab")
    );
    browser.keys(cx, "enter");
    assert!(!muted(&browser, &blank));

    browser.typed(cx, "close duplicate");
    assert_eq!(new_tab_row(&browser, cx, DUPLICATES), None);
    let copy = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some(url),
                background: true,
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    cx.run_until_parked();
    browser.typed(cx, " ");
    assert_eq!(
        new_tab_row(&browser, cx, DUPLICATES).as_deref(),
        Some("Close Duplicate Tabs")
    );
    browser.close_tabs(cx, vec![copy]);
    browser.keys(cx, "backspace");
    assert_eq!(new_tab_row(&browser, cx, DUPLICATES), None);

    browser.activate_tab(cx, &page);
    let front = browser
        .host
        .open_window(WindowKind::Main, Some("https://front.test/"));
    cx.run_until_parked();
    browser.act(
        cx,
        Action::OpenSplitPane {
            window: browser.window.clone(),
            side: SplitSide::Right,
            url: None,
        },
    );
    browser.redraw(cx);
    assert_eq!(browser.state().focus_order.first(), front.as_ref());
    let pane = browser.active();
    browser.typed(cx, "mute tab");
    assert_eq!(
        pane_row(&browser, cx, &pane, MUTE).as_deref(),
        Some("Mute Tab")
    );
    browser.keys(cx, "enter");
    assert!(muted(&browser, &pane));
    assert_eq!(
        pane_row(&browser, cx, &pane, MUTE).as_deref(),
        Some("Unmute Tab")
    );
    browser.keys(cx, "enter");
    assert!(!muted(&browser, &pane));
}
