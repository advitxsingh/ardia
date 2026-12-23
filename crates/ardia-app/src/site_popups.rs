use ardia_engine::{EngineTabId, Services};
use ardia_platform::OsKind;
use ardia_state::windows::Popover;
use ardia_state::{Action, TabId};
use ardia_ui::host_data::HostTopics;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn popup_was_blocked(&self, tab: &TabId, origin: &str, first: bool) {
        self.signal.emit(HostTopics::SITE);
        if !first {
            return;
        }
        let Some(window) = self.window_of(tab) else {
            return;
        };
        let (Some(engine), Some(dir)) = (
            self.engine(),
            self.store
                .snapshot()
                .tab(tab.as_str())
                .and_then(|t| self.service_profile_dir(&t.profile_id)),
        ) else {
            return;
        };
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(origin);
        let me = self.weak();
        let tab = tab.clone();
        let list = self.bridge.lock().prompts.popup_list(&tab);
        self.spawn(async move {
            let ask = reply.await.map_or(true, |value| {
                value
                    .get("popups")
                    .and_then(|popups| popups.get("isDefault"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
            });
            let Some(me) = me.upgrade() else {
                return;
            };
            let still_listed = me.bridge.lock().prompts.popup_list(&tab) == list;
            let state = me.store.snapshot();
            let active = state
                .window(window.as_str())
                .is_some_and(|w| w.active_tab() == Some(&tab) && w.chrome.popover.is_none());
            if ask && active && still_listed {
                me.dispatch_quietly(Action::SetPopover {
                    window,
                    popover: Some(Popover::BlockedPopups),
                });
            }
        });
    }

    pub(crate) fn page_load_failed(&self, page: EngineTabId) {
        self.show_toolbar_over_load_error(page);
        if !OsKind::current().is_mac() {
            self.drop_prompts_of_left_document(self.state_tab(page).as_ref(), Some(page));
        }
    }

    pub(crate) fn drop_prompts_of_left_document(
        &self,
        tab: Option<&TabId>,
        chromium_page: Option<EngineTabId>,
    ) {
        self.drop_app_link_asks_of_left_document(tab, chromium_page);
        if let Some(tab) = tab {
            self.drop_blocked_popups_of_left_document(tab);
        }
    }

    fn drop_blocked_popups_of_left_document(&self, tab: &TabId) {
        let forgot = self.bridge.lock().prompts.forget_popups(tab);
        let mut closed = false;
        if let Some(window) = self.window_of(tab) {
            let listed_open = self
                .store
                .snapshot()
                .window(window.as_str())
                .is_some_and(|w| {
                    w.active_tab() == Some(tab) && w.chrome.popover == Some(Popover::BlockedPopups)
                });
            if listed_open {
                self.dispatch_quietly(Action::SetPopover {
                    window,
                    popover: None,
                });
                closed = true;
            }
        }
        if forgot || closed {
            self.signal.emit(HostTopics::SITE);
        }
    }
}
