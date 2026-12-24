use super::*;
use crate::actions::pin_homes::same_address;
use crate::actions::pin_mirror::dropped_copies::{holds_address, was_opened};

pub(super) fn owns_page(t: &Tab) -> bool {
    t.page.has_page() || t.page.wake.is_some()
}

fn opened_where_created(t: &Tab) -> bool {
    t.pin_key.is_none() && !t.unseen
}

pub(super) fn take_own_key(t: &mut Tab, key: &str) {
    if opened_where_created(t) {
        t.count_as_opened();
    }
    t.pin_key = Some(key.to_owned());
}

pub(super) fn opened_but_unloaded(t: &Tab) -> bool {
    !owns_page(t)
        && holder_of_page(Some(t)).is_none()
        && holds_address(t)
        && (was_opened(t) || opened_where_created(t))
}

pub(super) fn unloaded_at_own_address<'t>(
    kept: impl Iterator<Item = &'t Arc<Tab>>,
    copies: &'t [Arc<Tab>],
) -> Vec<TabId> {
    let mut kept: Vec<&Arc<Tab>> = kept.collect();
    let mut apart = Vec::new();
    for t in copies.iter().filter(|t| opened_but_unloaded(t)) {
        let is_open = |k: &&Arc<Tab>| family_of(k) == family_of(t) && same_address(&k.url, &t.url);
        if !kept.iter().any(is_open) {
            kept.push(t);
            apart.push(t.id.clone());
        }
    }
    apart
}
