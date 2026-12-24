use super::*;
use crate::actions::pin_mirror::dropped_copies::{gives_way_to, outlives_its_pin};

impl Tx<'_> {
    pub(super) fn shared_copies(&self, g: &TabGroup) -> Vec<Arc<TabGroup>> {
        if !g.pinned || !shares_tabs(self.s) || !is_regular(self.s.windows.get(&g.window_id)) {
            return Vec::new();
        }
        self.s
            .groups
            .values()
            .filter(|x| {
                x.pinned
                    && x.profile_id == g.profile_id
                    && x.pin_key() == g.pin_key()
                    && is_regular(self.s.windows.get(&x.window_id))
            })
            .cloned()
            .collect()
    }

    fn leaving_with_copies(&self, tabs: &[TabId], joining: bool) -> (Vec<TabId>, Vec<TabId>) {
        let mut released = Vec::new();
        let mut apart = Vec::new();
        for id in tabs {
            let root = self.s.group_of(id.as_str());
            let root = root.filter(|g| joining || g.parent_id.is_none());
            let (Some(t), Some(g)) = (self.s.tabs.get(id), root) else {
                continue;
            };
            let groups = self.shared_copies(g);
            let copies = groups.iter().flat_map(|x| &x.tab_ids);
            let copies = copies.filter_map(|id| self.s.tabs.get(id));
            let copies = copies.filter(|c| !joining || self.s.split_of(c.id.as_str()).is_none());
            let mut family = vec![t];
            family.extend(copies.filter(|c| c.id != t.id && c.pin_key() == t.pin_key()));
            if family.len() < 2 {
                continue;
            }
            released.push(id.clone());
            let paired = self.s.split_of(id.as_str()).is_some();
            let addressed = || family.iter().filter(|c| !c.url.is_empty());
            let lead = addressed()
                .find(|c| c.page.has_page())
                .or_else(|| addressed().find(|c| c.id == t.id || !paired));
            let Some(lead) = lead.filter(|_| family.iter().all(|c| c.live_item.is_none())) else {
                continue;
            };
            for c in &family {
                let window = self.s.windows.get(&c.window_id);
                let stays = window.is_some_and(|w| outlives_its_pin(w, c)) || tabs.contains(&c.id);
                let joins = gives_way_to(c, lead);
                if joins || stays {
                    released.push(c.id.clone());
                }
                if stays && !joins {
                    apart.push(c.id.clone());
                }
            }
        }
        (unique(released), unique(apart))
    }

    pub(in crate::actions) fn remove_from_groups(
        &mut self,
        tabs: Vec<TabId>,
    ) -> Result<(), ActionError> {
        let mut leaving = self.with_split_partners(tabs);
        let (released, apart) = self.leaving_with_copies(&leaving, false);
        let home = released
            .first()
            .and_then(|id| self.s.tabs.get(id))
            .map(|t| t.window_id.clone());
        self.with_own_keys(&apart);
        leaving.extend(released.iter().cloned());
        self.leave_innermost_groups(leaving);
        if let Some(home) = home {
            self.keep_ungrouped_tabs(&home, &released);
        }
        Ok(())
    }

    pub(in crate::actions) fn join_group_with_copies(
        &mut self,
        g: &TabGroup,
        joining: &[TabId],
    ) -> Result<(), ActionError> {
        let (released, apart) = self.leaving_with_copies(joining, true);
        self.with_own_keys(&apart);
        self.add_members(g, joining)?;
        let mut elsewhere: IndexMap<WindowId, Vec<TabId>> = IndexMap::new();
        for id in released.iter().filter(|id| !joining.contains(id)) {
            if let Some(t) = self.s.tabs.get(id) {
                let copies = elsewhere.entry(t.window_id.clone()).or_default();
                copies.push(id.clone());
            }
        }
        if !elsewhere.is_empty() {
            self.out.changes.acting_window = Some(g.window_id.clone());
        }
        for (window, copies) in elsewhere {
            let there = self.counterpart(g, &window);
            if let Some(there) = there.and_then(|id| self.s.groups.get(&id).cloned()) {
                self.add_members(&there, &copies)?;
            }
        }
        if !released.is_empty() {
            self.keep_ungrouped_tabs(&g.window_id, &released);
        }
        Ok(())
    }
}
