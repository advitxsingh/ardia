use ardia_engine::EngineTabId;
use ardia_state::{TabId, WindowId};

use crate::coordinator::{AppCoordinator, ShellEffect};

impl AppCoordinator {
    pub(crate) fn window_of(&self, tab: &TabId) -> Option<WindowId> {
        self.store
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.window_id.clone())
    }

    pub(super) fn page_question_shown(&self, tab: EngineTabId) {
        if let Some(window) = self.state_tab(tab).and_then(|tab| self.window_of(&tab)) {
            self.effect(ShellEffect::InterruptHoverCards { window });
        }
    }
}
