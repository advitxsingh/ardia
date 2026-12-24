use super::*;
use crate::tabs::{TabLive, is_blank_address};

impl Tx<'_> {
    pub(in crate::actions) fn refresh_resting_copies(&mut self, prev: &BrowserState) {
        if self.s.windows.len() < 2 || Arc::ptr_eq(&self.s.tabs, &prev.tabs) {
            return;
        }
        for id in crate::state::changed_tab_ids(&self.s.tabs, &prev.tabs) {
            let now = self.s.tabs.get(&id).filter(|t| t.page.has_page());
            let was = prev.tabs.get(&id).filter(|t| t.page.has_page());
            let (Some(mut open), Some(was)) = (now.cloned(), was) else {
                continue;
            };
            if is_blank_address(&open.url) || !self.s.in_pinned_container(id.as_str()) {
                continue;
            }
            if !away_from_home(&open) && open.title == was.title {
                Arc::make_mut(&mut open).title.clear();
            }
            let follows = |copy: &&Arc<Tab>| {
                copy.pin_key() == open.pin_key()
                    && copy.url == was.url
                    && away_from_home(copy)
                    && self.never_opened(copy)
                    && crate::pin_share::holder_of(self.s, &copy.id).is_some_and(|h| h.id == id)
            };
            let tabs = self.s.tabs.values();
            let copies: Vec<_> = tabs.filter(follows).map(|copy| copy.id.clone()).collect();
            for copy in &copies {
                let _ = self.edit_tab(copy, Topics::TABS, false, |copy| {
                    copy.copy_link_from(&open);
                    copy.title.clone_from(&open.title);
                    copy.favicon.clone_from(&open.favicon);
                });
            }
        }
    }

    fn never_opened(&self, copy: &Tab) -> bool {
        let untouched = TabLive {
            icon_theme: copy.live.icon_theme,
            ..TabLive::default()
        };
        let made_now = format!("tab-{}-", self.ids.launch());
        let closed = &self.s.closed.tabs;
        copy.page == TabPage::ASLEEP
            && copy.last_active_at == copy.created_at
            && copy.live == untouched
            && copy.id.as_str().starts_with(&made_now)
            && !closed.iter().any(|c| c.tab_id.as_ref() == Some(&copy.id))
    }
}
