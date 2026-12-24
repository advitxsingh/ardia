use super::*;
use crate::actions::tab_mirror::listable;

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

    fn with_shared_copies(&self, tabs: &[TabId]) -> Vec<TabId> {
        let mut out = Vec::new();
        for id in tabs {
            let (Some(t), Some(g)) = (self.s.tabs.get(id), self.s.group_of(id.as_str())) else {
                continue;
            };
            let mut family = vec![t];
            for x in self.shared_copies(g) {
                family.extend(x.tab_ids.iter().filter_map(|id| {
                    let copy = self.s.tabs.get(id)?;
                    let own = self.s.group_of(id.as_str())?;
                    (own.id == x.id && copy.id != t.id && copy.pin_key() == t.pin_key())
                        .then_some(copy)
                }));
            }
            if family.len() > 1 && family.iter().any(|t| listable(t)) {
                out.extend(family.iter().map(|t| t.id.clone()));
            }
        }
        unique(out)
    }

    pub(in crate::actions) fn remove_from_groups(
        &mut self,
        tabs: Vec<TabId>,
    ) -> Result<(), ActionError> {
        let mut leaving = self.with_split_partners(tabs);
        let released = self.with_shared_copies(&leaving);
        let home = released
            .first()
            .and_then(|id| self.s.tabs.get(id))
            .map(|t| t.window_id.clone());
        leaving.extend(released.iter().cloned());
        self.leave_innermost_groups(leaving);
        if let Some(home) = home {
            self.keep_ungrouped_tabs(&home, &released);
        }
        Ok(())
    }
}
