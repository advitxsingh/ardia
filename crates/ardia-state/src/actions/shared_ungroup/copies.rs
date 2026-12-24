use super::*;
use crate::actions::tab_mirror::listable;
use crate::arrangement::Arrangement;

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

    pub(in crate::actions) fn copies_leaving(
        &self,
        from: &Arrangement,
        to: &Arrangement,
        holds: impl Fn(&TabGroup) -> bool,
    ) -> Vec<TabId> {
        let held: HashSet<&str> = to
            .groups
            .iter()
            .filter(|g| holds(g))
            .flat_map(|g| &g.tab_ids)
            .chain(to.tabs.iter().filter(|t| t.pin.is_some()).map(|t| &t.id))
            .filter_map(|id| self.s.tabs.get(id))
            .map(|t| t.pin_key())
            .collect();
        unique(
            from.groups
                .iter()
                .filter(|g| !to.pins_group(&g.id))
                .filter_map(|g| self.s.groups.get(&g.id))
                .flat_map(|g| self.shared_copies(g))
                .flat_map(|g| g.tab_ids.clone())
                .filter(|id| {
                    self.s
                        .tabs
                        .get(id)
                        .is_some_and(|t| !held.contains(t.pin_key()))
                }),
        )
    }

    pub(in crate::actions) fn unlisted_copies(
        &self,
        from: &Arrangement,
        to: &Arrangement,
    ) -> Vec<TabId> {
        let mut copies = self.copies_leaving(from, to, |g| g.pinned);
        let unlisted: HashSet<&str> = copies
            .iter()
            .filter_map(|id| self.s.tabs.get(id))
            .filter(|t| !listable(t))
            .map(|t| t.pin_key())
            .collect();
        copies.retain(|id| {
            self.s
                .tabs
                .get(id)
                .is_some_and(|t| t.window_id != from.window && unlisted.contains(t.pin_key()))
        });
        copies
    }
}
