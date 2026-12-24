use ardia_engine::EngineError;
use ardia_state::TabId;
use ardia_state::pin_share::live_page_of;

use super::engine_codes::{may_hold_unsaved_work, page_went_unchecked};
use super::is_awake_engine_tab;
use crate::coordinator::AppCoordinator;

const LONGEST_HIDDEN_SECONDS: f64 = 7.0 * 24.0 * 60.0 * 60.0;

impl AppCoordinator {
    pub(crate) fn without_unsaved_work(&self, mut tabs: Vec<TabId>) -> Vec<TabId> {
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return tabs;
        };
        let state = self.store().snapshot();
        tabs.retain(|tab| {
            let page = live_page_of(&state, tab);
            let engine_tab = {
                let bridge = self.bridge.lock();
                let Some(id) = bridge.tabs.by_left(&page) else {
                    return true;
                };
                if !is_awake_engine_tab(&bridge, &state, &page) {
                    return true;
                }
                *id
            };
            let safe = match engine.sleep_if_hidden(engine_tab, LONGEST_HIDDEN_SECONDS) {
                Ok(kept_by) if may_hold_unsaved_work(&kept_by) => Ok(false),
                Ok(kept_by) if page_went_unchecked(&kept_by) => {
                    engine.tab_info(engine_tab).map(|info| info.discarded)
                }
                answer => answer.map(|_| true),
            };
            match safe {
                Ok(safe) => safe,
                Err(EngineError::UnknownTab(_)) => true,
                Err(problem) => {
                    log::debug!("{tab} isn't cleaned up, its page couldn't be checked: {problem}");
                    false
                }
            }
        });
        tabs
    }
}
