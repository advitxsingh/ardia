use super::*;
use crate::windows::NewTabTarget;

impl Tx<'_> {
    pub(super) fn mark_page_made(
        &mut self,
        id: &TabId,
        engine: Option<PageEngine>,
    ) -> Result<(), ActionError> {
        self.edit_tab(id, Topics::TABS, false, |t| t.page.made_by = engine)?;
        Ok(())
    }

    pub(super) fn mark_opened_by_page(&mut self, id: &TabId) -> Result<(), ActionError> {
        let window = self.require_tab(id)?.window_id.clone();
        let blank_bar_over_it = self.s.windows.get(&window).is_some_and(|w| {
            let bar = &w.chrome.command_bar;
            bar.open
                && bar.initial_text.is_empty()
                && match &bar.new_tab {
                    Some(NewTabTarget::Into(target)) => target == id,
                    Some(_) => false,
                    None => w.active_tab() == Some(id),
                }
        });
        let marked = self.edit_tab(id, Topics::TABS, true, |t| t.live.opened_by_page = true)?;
        if marked && blank_bar_over_it {
            self.edit_window(&window, Topics::CHROME, |w| {
                w.chrome.command_bar.open = false
            })?;
        }
        Ok(())
    }
}
