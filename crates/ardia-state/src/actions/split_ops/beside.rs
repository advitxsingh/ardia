use super::*;

impl Action {
    pub fn switches_to(&self) -> Option<&TabId> {
        match self {
            Action::ActivateTab { tab } | Action::OpenSplitPaneBeside { tab, .. } => Some(tab),
            _ => None,
        }
    }
}

impl Tx<'_> {
    pub(in crate::actions) fn open_split_pane_beside(
        &mut self,
        tab: &TabId,
        side: SplitSide,
    ) -> Result<(), ActionError> {
        let window = self.require_listed_tab(tab)?.window_id.clone();
        self.switch_to(tab);
        self.open_split_pane(&window, side, None)
    }
}
