use super::*;
use crate::actions::pin_homes::same_address;
use crate::closed::KeptCopy;

impl Tx<'_> {
    pub(in crate::actions) fn record_kept_copies(&mut self, prev: &BrowserState) {
        let closing = |c: &ClosedGroup| {
            c.group.pinned && c.closed_tab_ids.iter().any(|t| prev.tabs.contains_key(t))
        };
        let mut closed = Arc::clone(&self.s.closed);
        if !closed.groups.iter().any(closing) && !closed.deleted_groups.iter().any(closing) {
            return;
        }
        let lists = Arc::make_mut(&mut closed);
        let groups = lists.groups.iter_mut().chain(&mut lists.deleted_groups);
        for entry in groups.filter(|c| closing(c)) {
            for (index, id) in entry.closed_tab_ids.iter().enumerate() {
                let Some(member) = prev.tabs.get(id) else {
                    continue;
                };
                let copies = prev.tabs.values().filter(|t| {
                    t.pin_key() == member.pin_key()
                        && t.profile_id == member.profile_id
                        && prev.in_pinned_container(t.id.as_str())
                });
                for tab in copies.filter_map(|t| self.s.tabs.get(&t.id)) {
                    if let Some(group) = self.s.group_of(tab.id.as_str()).filter(|g| !g.pinned) {
                        entry.kept.push(KeptCopy {
                            index,
                            tab: tab.pin_key().to_owned(),
                            group: group.pin_key().to_owned(),
                        });
                    }
                }
            }
        }
        self.s.closed = closed;
    }

    fn copies_left(&self, entry: &ClosedGroup, back: &TabGroup) -> Vec<(Arc<Tab>, usize, bool)> {
        let pages = entry.tabs.iter().enumerate().filter(|(_, page)| {
            let home = page.pinned_url.as_deref();
            !page.url.is_empty() && !home.is_some_and(|home| same_address(home, &page.url))
        });
        let mut held: HashMap<_, _> = pages.map(|(at, page)| (at, page.url.as_str())).collect();
        let kept_too = |pane: &TabId| entry.kept.iter().any(|k| k.tab == pane.as_str());
        let mut left = Vec::new();
        for kept in &entry.kept {
            for tab in self.s.tabs.values().filter(|t| {
                let split = self.s.split_of(t.id.as_str());
                let group = self.s.group_of(t.id.as_str());
                t.pin_key() == kept.tab
                    && t.profile_id == back.profile_id
                    && is_regular(self.s.windows.get(&t.window_id))
                    && split.is_none_or(|v| v.tab_ids().iter().all(kept_too))
                    && group.is_some_and(|g| !g.pinned && g.pin_key() == kept.group)
            }) {
                let saved = entry.tabs.get(kept.index);
                let joins = saved.is_some_and(|page| page.container_id == tab.container_id) && {
                    let page = held.entry(kept.index).or_insert(tab.url.as_str());
                    same_address(page, &tab.url)
                };
                left.push((Arc::clone(tab), kept.index, joins));
            }
        }
        left
    }

    pub(in crate::actions) fn take_back_kept(
        &mut self,
        entry: &ClosedGroup,
        group: &GroupId,
        made: &mut [TabId],
    ) {
        let Some(g) = self.s.groups.get(group).filter(|g| g.pinned).cloned() else {
            return;
        };
        let left = self.copies_left(entry, &g);
        if left.is_empty() {
            return;
        }
        let home = self.s.windows[&g.window_id].clone();
        let mut sections = vec![pinned_section(self.s, &home, &g.profile_id)];
        let leaving: HashSet<TabId> = left.iter().map(|(tab, ..)| tab.id.clone()).collect();
        let next = groups::leave_groups(&self.s.groups, &leaving);
        self.set_groups(next);
        let mut windows = vec![home.id.clone()];
        for (tab, index, _) in left.iter().filter(|(.., joins)| *joins) {
            let Some(fresh) = made.get(*index).cloned() else {
                continue;
            };
            let key = self.s.tabs[&fresh].pin_key().to_owned();
            let _ = self.edit_tab(&tab.id, Topics::TABS, false, |t| {
                t.pin = Some(TabPin::Row);
                t.pin_key = key_field(t.id.as_str(), &key);
            });
            push_unique(&mut windows, &tab.window_id);
            if tab.window_id == home.id
                && let Some(w) = self.window_mut(&home.id)
            {
                w.tab_ids.retain(|t| *t != tab.id);
                let at = w.tab_ids.iter().position(|t| *t == fresh).unwrap_or(0);
                w.tab_ids.insert(at, tab.id.clone());
                made[*index] = tab.id.clone();
            }
        }
        let taking = windows.iter().filter_map(|id| self.s.windows.get(id));
        sections.extend(taking.map(|w| pinned_section(self.s, w, &g.profile_id)));
        let spec = union(&sections, false);
        for id in &windows {
            let _ = self.conform(id, &g.profile_id, &spec);
        }
    }
}
