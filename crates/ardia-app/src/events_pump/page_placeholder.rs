use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::model::PageEngine;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn mark_page_made_placeholder(&self, tab: &TabId) {
        self.dispatch_quietly(Action::MarkOpenedByPage { tab: tab.clone() });
        self.note_page_made_tab(tab, PageEngine::Chromium);
    }

    pub(crate) fn give_opener_container(&self, tab: &TabId, opener: Option<&TabId>) {
        let container = opener
            .and_then(|opener| self.store.snapshot().tab(opener.as_str()).cloned())
            .and_then(|opener| opener.container_id.clone());
        if container.is_none() {
            return;
        }
        if let Err(problem) = self.store.dispatch(Action::MoveTabToContainer {
            tab: tab.clone(),
            container,
        }) {
            log::warn!("{tab} opened from a container page but can't carry it: {problem}");
        }
    }
}
