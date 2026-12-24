use std::collections::HashSet;
use std::sync::Arc;

use ardia_state::sync_engine::scope::{ScopeState, pull_settled};
use ardia_state::{BrowserState, ProfileId};

use super::OPEN_TAB;
use crate::adapters::CycleContext;

pub(super) fn cleaned_up_here(s: &BrowserState, profile: &ProfileId) -> HashSet<String> {
    s.closed
        .cleaned_tabs
        .iter()
        .filter(|c| c.tab.profile_id == *profile)
        .filter_map(cleaned_key)
        .collect()
}

pub(super) fn cleaned_on_only_computer(
    cx: &CycleContext,
    profile: &ProfileId,
    s: &BrowserState,
    state: &ScopeState,
    held: &HashSet<String>,
) -> HashSet<String> {
    if !cx.only_computer || !state.joined || !pull_settled(state) {
        return HashSet::new();
    }
    let mut keys = cleaned_up_here(s, profile);
    keys.retain(|key| {
        !held.contains(key)
            && state
                .records
                .get(&format!("{OPEN_TAB}{key}"))
                .is_some_and(|r| !r.v.is_null())
    });
    keys
}

fn cleaned_key(c: &ardia_state::closed::ClosedTab) -> Option<String> {
    c.pin_key
        .clone()
        .or_else(|| c.tab_id.as_ref().map(|id| id.as_str().to_owned()))
}

pub(super) fn newly_cleaned_up(
    prev: &BrowserState,
    next: &BrowserState,
) -> HashSet<(ProfileId, String)> {
    if Arc::ptr_eq(&prev.closed, &next.closed) {
        return HashSet::new();
    }
    let before: HashSet<&str> = prev
        .closed
        .cleaned_tabs
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    next.closed
        .cleaned_tabs
        .iter()
        .filter(|c| !before.contains(c.id.as_str()))
        .filter_map(|c| Some((c.tab.profile_id.clone(), cleaned_key(c)?)))
        .collect()
}
