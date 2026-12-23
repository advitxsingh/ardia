use std::time::{Duration, Instant};

use ardia_engine::{EngineTabId, EngineWindowId};
use ardia_state::WindowId;

use crate::coordinator::{AppCoordinator, ShellEffect};

const SHOW_WAIT: Duration = Duration::from_secs(2);

impl AppCoordinator {
    pub(super) fn on_show_requested(&self, window: EngineWindowId, active: bool) {
        let Some(window) = self.state_window(window) else {
            return;
        };
        let now = self.clock_now();
        let awaited = {
            let mut bridge = self.bridge.lock();
            let app_link = bridge
                .app_links_unshown
                .remove(&window)
                .is_some_and(|(_, at)| now.saturating_duration_since(at) <= SHOW_WAIT);
            bridge.engine_made_unshown.remove(&window) || app_link
        };
        if !awaited {
            ardia_telemetry::counts::count("show_requests_kept_focus");
        } else if active {
            self.effect(ShellEffect::FocusWindow { window });
        }
    }

    pub(super) fn note_app_link(
        &self,
        window: WindowId,
        tab: EngineTabId,
        opener: Option<EngineTabId>,
        disposition: &str,
        now: Instant,
    ) {
        if disposition == "foreground_tab"
            && opener.is_some_and(|opener| self.is_installed_app_page(opener))
        {
            self.bridge
                .lock()
                .app_links_unshown
                .insert(window, (tab, now));
        }
    }

    fn is_installed_app_page(&self, tab: EngineTabId) -> bool {
        let in_ardia = {
            let bridge = self.bridge.lock();
            bridge.tabs.by_right(&tab).is_some()
                || bridge.closing_tabs.contains(&tab)
                || bridge.pending_links.contains_key(&tab)
                || bridge.popup_tabs.contains_key(&tab)
                || bridge.share.is_popup(tab)
                || bridge.hidden.holds_tab(tab)
        };
        !in_ardia
            && self
                .engine()
                .and_then(|engine| engine.tab_info(tab).ok())
                .is_some_and(|info| ardia_state::omnibox::typed_redirects::is_http_url(&info.url))
    }
}
