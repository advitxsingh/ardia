use std::sync::Arc;

use ardia_engine::NativeViewHandle;
use ardia_state::{TabId, WindowId};
use gpui::{App, Context, Focusable as _, Window};

use super::LittleArdiaWindowView;
use crate::host::UiHost;
use crate::window::browser_window::popup_focus::{ExtensionPopupKeys, PopupKeys};
use crate::window::native_views::NativeViews;

#[derive(Default)]
pub(super) struct ViewlessPageAsk {
    page: Option<TabId>,
    pending: bool,
}

impl LittleArdiaWindowView {
    pub(super) fn return_focus_to_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| !tab.url.is_empty());
        if shown && self.focus.is_focused(window) && !self.panel.is_open() {
            if self.menu_holds_keys() {
                self.page_focus_parked = true;
                return;
            }
            ardia_telemetry::counts::count("page_focus_returns_to_page");
            self.refocus_page(window, cx);
        }
    }

    fn menu_holds_keys(&self) -> bool {
        self.menu.is_some()
            || crate::window::hover_hold::native_menu_shown_in(self.gpui_window)
            || self.host.native_menu_open()
    }

    pub(super) fn shows_current_page(&self, tab: &ardia_state::TabId) -> bool {
        let page = self
            .host
            .tab_native_views(tab.clone())
            .and_then(|views| views.page_view);
        self.natives.shows_page(tab, page)
    }

    pub(super) fn refocus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self
            .state
            .active_tab(self.window_id.as_str())
            .filter(|t| !t.url.is_empty())
            .map(|t| t.id.clone());
        match tab {
            Some(tab) if self.shows_current_page(&tab) && self.natives.focus(&tab, window, cx) => {
                let host = Arc::clone(&self.host);
                let page_focus = self.natives.focus_handle(&tab, cx);
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, _| {
                        if page_focus
                            .as_ref()
                            .is_some_and(|handle| handle.is_focused(window))
                        {
                            if window.keys_are_elsewhere() {
                                return;
                            }
                            host.focus_page(tab);
                            window.tell_window_manager_focus_moved();
                        }
                    });
                    window.refresh();
                });
                window.refresh();
            }
            Some(tab) if self.host.page_views_never_attach() => {
                window.focus(&self.focus, cx);
                self.ask_engine_for_viewless_page(tab, window, cx);
            }
            _ => window.focus(&self.focus, cx),
        }
    }

    pub(super) fn switched_to_viewless_page(&self) -> bool {
        self.host.page_views_never_attach()
            && self
                .state
                .active_tab(self.window_id.as_str())
                .is_some_and(|tab| {
                    !tab.url.is_empty() && self.viewless.page.as_ref() != Some(&tab.id)
                })
    }

    fn ask_engine_for_viewless_page(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.viewless.page = Some(tab);
        if std::mem::replace(&mut self.viewless.pending, true) {
            return;
        }
        let host = Arc::clone(&self.host);
        let view = cx.weak_entity();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let page = view
                    .update(cx, |view, _| {
                        view.viewless.pending = false;
                        view.viewless
                            .page
                            .clone()
                            .filter(|page| view.page_keeps_keys(page, window))
                    })
                    .ok()
                    .flatten();
                match page {
                    Some(page) => {
                        host.focus_page(page);
                        window.tell_window_manager_focus_moved();
                    }
                    None => {
                        ardia_telemetry::counts::count("page_focus_requests_dropped_for_chrome")
                    }
                }
            });
            window.refresh();
        });
        window.refresh();
    }

    fn page_keeps_keys(&self, tab: &TabId, window: &Window) -> bool {
        !self.removed
            && window.is_window_active()
            && self.focus.is_focused(window)
            && !self.panel.is_open()
            && !self.menu_holds_keys()
            && self
                .state
                .active_tab(self.window_id.as_str())
                .is_some_and(|active| active.id == *tab && !active.url.is_empty())
    }
}

impl ExtensionPopupKeys for LittleArdiaWindowView {
    fn popup_keys(&mut self) -> &mut PopupKeys {
        &mut self.popup_keys
    }

    fn popup_natives(&self) -> &NativeViews {
        &self.popup_natives
    }

    fn popup_owner(&self) -> (Arc<dyn UiHost>, WindowId) {
        (Arc::clone(&self.host), self.window_id.clone())
    }

    fn menu_or_prompt_holds_keys(&self, _: &App) -> bool {
        self.menu_holds_keys() || self.install_on_screen.is_some()
    }

    fn chrome_yields_to_popup(&self, _: NativeViewHandle, window: &Window, cx: &App) -> bool {
        window
            .focused(cx)
            .is_none_or(|focused| focused == self.focus)
            || self.natives.holds_focus(window, cx)
            || (!self.panel.is_open() && self.panel.input.focus_handle(cx).is_focused(window))
    }

    fn give_keys_back_to_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refocus_page(window, cx);
    }
}
