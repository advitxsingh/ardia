use super::*;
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

    pub(in crate::actions) fn released_copies(
        &self,
        from: &Arrangement,
        to: &Arrangement,
    ) -> Vec<TabId> {
        let held: HashSet<&str> = to
            .groups
            .iter()
            .filter(|g| g.pinned || from.pins_group(&g.id))
            .flat_map(|g| &g.tab_ids)
            .chain(to.tabs.iter().filter(|t| t.pin.is_some()).map(|t| &t.id))
            .filter_map(|id| self.s.tabs.get(id))
            .map(|t| t.pin_key())
            .collect();
        unique(
            from.groups
                .iter()
                .filter(|g| !to.groups.iter().any(|x| x.id == g.id))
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
}
