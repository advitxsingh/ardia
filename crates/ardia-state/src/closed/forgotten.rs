use super::{ClosedGroup, ClosedLists, ClosedTab, ClosedWindow, ParkedTab};
use crate::history::{History, HistoryEntry, page_key, same_entry};
use crate::ids::ProfileId;
use crate::model::Millis;
use crate::state::BrowserState;
use crate::tabs::TabSnapshot;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum Removed<'a> {
    Pages(&'a [String]),
    Visited {
        since: Option<Millis>,
        until: Millis,
        before: Option<&'a History>,
    },
}

impl ClosedGroup {
    fn keeping(&self, keep: impl Fn(&TabSnapshot) -> bool) -> Option<ClosedGroup> {
        let kept: Vec<usize> = (0..self.tabs.len())
            .filter(|i| keep(&self.tabs[*i]))
            .collect();
        if kept.len() == self.tabs.len() {
            return Some(self.clone());
        }
        if kept.iter().all(|i| self.tabs[*i].url.is_empty()) {
            return None;
        }
        let mut group = self.clone();
        group.tabs = picked(&self.tabs, &kept);
        group.tab_ids = self.tab_ids.as_ref().map(|ids| picked(ids, &kept));
        group.closed_tab_ids = picked(&self.closed_tab_ids, &kept);
        for nested in &mut group.nested {
            nested.tab_indexes = moved(&nested.tab_indexes, &kept);
        }
        Some(group)
    }
}

impl ParkedTab {
    fn back_home(&self, home: &str, seen: Option<&HistoryEntry>) -> ParkedTab {
        let mut parked = self.clone();
        parked.snapshot.url = home.to_owned();
        parked.snapshot.opening_link = Default::default();
        parked.snapshot.title = seen.map(|page| page.title.clone()).unwrap_or_default();
        parked.snapshot.favicon = seen.and_then(|page| page.favicon.clone());
        parked.restore_from = None;
        parked
    }
}

fn picked<T: Clone>(all: &[T], kept: &[usize]) -> Vec<T> {
    kept.iter().filter_map(|i| all.get(*i).cloned()).collect()
}

pub(super) fn moved(indexes: &[usize], kept: &[usize]) -> Vec<usize> {
    indexes
        .iter()
        .filter_map(|old| kept.iter().position(|k| k == old))
        .collect()
}

pub fn forget_removed_pages(
    state: &mut BrowserState,
    profile: &ProfileId,
    removed: Removed<'_>,
) -> bool {
    let engine = state.engine_profile(profile);
    let history: Option<&History> = state.history.get(&engine).map(|h| &**h);
    let pages: HashSet<_> = match removed {
        Removed::Pages(urls) => urls.iter().map(|url| page_key(url)).collect(),
        Removed::Visited { .. } => HashSet::new(),
    };
    let gone = |tab: &TabSnapshot, closed_at: Millis| {
        let named = match removed {
            Removed::Pages(_) => pages.contains(&page_key(&tab.url)),
            Removed::Visited { since: None, .. } => true,
            Removed::Visited {
                since: Some(since),
                until,
                before,
            } => [before, history]
                .into_iter()
                .flatten()
                .find_map(|h| h.get(&tab.url))
                .map_or_else(
                    || tab.last_active_at.unwrap_or(closed_at) >= since,
                    |page| (since..=until).contains(&page.last_visit),
                ),
        };
        named && state.engine_profile(&tab.profile_id) == engine
    };
    let affected = {
        let parked = state.persisted.parked_pins.values();
        let undo = state.cleared.values();
        state
            .closed
            .snapshots()
            .chain(parked.flat_map(|park| park.tabs.iter().map(|pin| &pin.snapshot)))
            .chain(undo.flat_map(|undo| undo.entries.iter().map(|c| &c.tab)))
            .any(|tab| gone(tab, Millis::MAX))
    };
    if !affected {
        return false;
    }
    let syncs = |c: &ClosedTab| {
        state
            .profiles
            .get(&c.tab.profile_id)
            .is_some_and(|p| p.sync_tabs)
    };
    let kept_groups = |groups: &[ClosedGroup]| -> Vec<ClosedGroup> {
        groups
            .iter()
            .filter_map(|g| g.keeping(|tab| !gone(tab, g.closed_at)))
            .collect()
    };
    let pins_wait = |w: &ClosedWindow| {
        w.last_window
            && w.window
                .profile_id
                .as_ref()
                .is_some_and(|p| state.persisted.parked_pins.contains_key(p))
    };
    let kept_window = |w: &ClosedWindow| {
        if w.tabs.is_empty() {
            return Some(w.clone());
        }
        w.keeping(|tab| !gone(tab, w.closed_at))
            .filter(|left| {
                left.tabs.len() == w.tabs.len()
                    || left.tabs.iter().any(|t| !t.snapshot.url.is_empty())
            })
            .or_else(|| {
                pins_wait(w).then(|| ClosedWindow {
                    tabs: Vec::new(),
                    groups: Vec::new(),
                    splits: None,
                    ..w.clone()
                })
            })
    };
    let was = &state.closed;
    let closed = ClosedLists {
        tabs: was
            .tabs
            .iter()
            .filter(|c| !gone(&c.tab, c.closed_at))
            .cloned()
            .collect(),
        windows: was.windows.iter().filter_map(kept_window).collect(),
        groups: kept_groups(&was.groups),
        deleted_groups: kept_groups(&was.deleted_groups),
        cleaned_tabs: was
            .cleaned_tabs
            .iter()
            .filter(|c| syncs(c) || !gone(&c.tab, c.closed_at))
            .cloned()
            .collect(),
        private_cleaned: was.private_cleaned.clone(),
    };
    let mut cleared = (*state.cleared).clone();
    cleared.retain(|_, undo| !undo.entries.iter().any(|c| gone(&c.tab, c.closed_at)));
    let homed: Vec<(ProfileId, usize, ParkedTab)> = state
        .persisted
        .parked_pins
        .iter()
        .flat_map(|(owner, park)| {
            park.tabs
                .iter()
                .enumerate()
                .map(move |(i, t)| (owner, i, t))
        })
        .filter_map(|(owner, i, pin)| {
            let home = pin.snapshot.pinned_url.as_deref()?;
            if same_entry(home, &pin.snapshot.url) || !gone(&pin.snapshot, Millis::MAX) {
                return None;
            }
            let seen = history.and_then(|h| h.get(home));
            let homed = pin.back_home(home, seen);
            let homed = match gone(&homed.snapshot, Millis::MAX) {
                true => pin.back_home(home, None),
                false => homed,
            };
            Some((owner.clone(), i, homed))
        })
        .collect();
    let undo_changed = cleared.len() != state.cleared.len();
    let lists_changed = closed != *state.closed;
    let pins_changed = !homed.is_empty();
    if lists_changed {
        state.closed = Arc::new(closed);
    }
    if undo_changed {
        state.cleared = Arc::new(cleared);
    }
    if pins_changed {
        let parked = &mut Arc::make_mut(&mut state.persisted).parked_pins;
        for (owner, i, pin) in homed {
            if let Some(park) = parked.get_mut(&owner) {
                park.tabs[i] = pin;
            }
        }
    }
    lists_changed || undo_changed || pins_changed
}
