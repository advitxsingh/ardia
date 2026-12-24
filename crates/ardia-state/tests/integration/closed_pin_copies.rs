use crate::common::{World, check_invariants, lost_for_good, reloaded};
use ardia_state::actions::{Action, GroupPatch, NewTab, PageUpdate};
use ardia_state::closed::MAX_CLOSED_TABS;
use ardia_state::ids::{GroupId, IdGen, TabId, WindowId};
use ardia_state::model::{TabPin, restore_id};
use ardia_state::store::BrowserStore;
use std::sync::Arc;

const X: &str = "https://x.example/";
const Y: &str = "https://y.example/";
const Z: &str = "https://z.example/";

struct Copies {
    w: World,
    windows: Vec<WindowId>,
}

impl Copies {
    fn of(count: usize) -> Copies {
        let mut w = World::new();
        let first = w.open();
        let blank = w.order(&first)[0].clone();
        let group = w
            .act(Action::CreateGroup {
                tabs: vec![blank],
                name: "Reading".into(),
            })
            .group
            .expect("a group");
        w.open_tab(&first, "https://start.example/");
        let mut windows = vec![first];
        windows.extend((1..count).map(|_| w.open()));
        w.act(Action::UpdateGroup {
            group,
            patch: GroupPatch {
                pinned: Some(true),
                ..GroupPatch::default()
            },
        });
        Copies { w, windows }
    }

    fn group(&self, at: usize) -> Option<GroupId> {
        let groups = self.w.state.groups.values();
        let mut here = groups.filter(|g| g.window_id == self.windows[at] && g.parent_id.is_none());
        here.next().map(|g| g.id.clone())
    }

    fn tab(&self, at: usize) -> TabId {
        self.w.state.groups[&self.group(at).expect("a group")].tab_ids[0].clone()
    }

    fn visit(&mut self, at: usize, page: &str) -> TabId {
        let tab = self.tab(at);
        self.w.act(Action::Navigate {
            tab,
            input: page.into(),
        });
        let tab = self.tab(at);
        self.w.act(Action::ActivateTab { tab: tab.clone() });
        tab
    }

    fn go(&mut self, at: usize, page: &str) {
        let tab = self.tab(at);
        let update = PageUpdate {
            url: Some(page.into()),
            ..PageUpdate::default()
        };
        self.w.act(Action::UpdatePage { tab, update });
    }

    fn sleep(&mut self, at: usize) {
        let tab = self.tab(at);
        let order = self.w.order(&self.windows[at]);
        let other = order
            .into_iter()
            .find(|t| !self.w.state.in_pinned_container(t.as_str()))
            .expect("a regular tab");
        self.w.act(Action::ActivateTab { tab: other });
        self.w.act(Action::SleepTabs { tabs: vec![tab] });
    }

    fn holding(pages: &[&str]) -> Copies {
        let mut c = Copies::of(pages.len());
        for (at, page) in pages.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            c.visit(at, page);
            c.sleep(at);
        }
        let shown: Vec<_> = (0..pages.len())
            .map(|at| c.w.state.tabs[&c.tab(at)].url.clone())
            .collect();
        assert_eq!(shown, pages, "the copies hold these pages");
        c
    }

    fn act(&mut self, action: Action) {
        let before = self.w.state.clone();
        self.w.act(action.clone());
        check_invariants(&self.w.state);
        let lost = lost_for_good(&before, &action, &self.w.state, self.w.now);
        assert!(lost.is_empty(), "{action:?} lost {lost:?} for good");
    }

    fn close(&mut self, at: usize) {
        let group = self.group(at).expect("a group");
        self.act(Action::CloseGroup { group });
    }

    fn recorded(&self) -> (Vec<String>, Vec<String>) {
        let closed = &self.w.state.closed;
        let groups = closed.groups.iter().chain(&closed.deleted_groups);
        let mut tabs: Vec<_> = closed.tabs.iter().map(|c| c.tab.url.clone()).collect();
        tabs.sort();
        (
            groups
                .flat_map(|g| &g.tabs)
                .map(|t| t.url.clone())
                .collect(),
            tabs,
        )
    }

    fn kept_by(keeper: usize, count: usize, nested: bool) -> (Copies, TabId) {
        let mut c = Copies::of(1);
        let first = c.windows[0].clone();
        let mut kept = c.visit(0, X);
        let group = c.group(0).expect("a group");
        let own = NewTab {
            url: Some(Y.into()),
            group: Some(group.clone()),
            background: true,
            ..NewTab::default()
        };
        let new = Action::NewTab {
            window: first.clone(),
            tab: own,
        };
        let own = c.w.act(new).tab.expect("a tab");
        if nested {
            c.w.act(Action::NewNestedGroup { parent: group });
            let tab = c.w.active(&first);
            let input = Z.into();
            c.w.act(Action::Navigate { tab, input });
        }
        let start = c.w.order(&first).pop().expect("a tab");
        c.w.act(Action::ActivateTab { tab: start });
        c.w.act(Action::SleepTabs { tabs: vec![own] });
        for _ in 1..count {
            let window = c.w.open();
            c.windows.push(window);
        }
        if keeper > 0 {
            let start = c.w.active(&c.windows[keeper]);
            let tab = c.tab(keeper);
            c.w.act(Action::ActivateTab { tab });
            kept = c.w.active(&c.windows[keeper]);
            c.w.act(Action::ActivateTab { tab: start });
        }
        assert!(c.w.state.tabs[&kept].page.has_page());
        (c, kept)
    }

    fn homes(&self, tabs: &[TabId]) -> Vec<String> {
        let homes = tabs.iter().map(|t| self.w.state.tabs[t].pin_home());
        let mut homes: Vec<_> = homes.map(str::to_owned).collect();
        homes.sort();
        homes
    }

    fn listed_groups(&self, window: &WindowId) -> Vec<(bool, Vec<String>)> {
        let groups = self.w.state.groups.values();
        let mut listed: Vec<_> = groups
            .filter(|g| g.window_id == *window)
            .map(|g| (g.pinned, self.homes(&g.tab_ids)))
            .collect();
        listed.sort();
        listed
    }

    fn reopen(&mut self) {
        self.w.act(Action::ReopenClosed {
            window: Some(self.windows[0].clone()),
        });
        check_invariants(&self.w.state);
    }
}

fn recorded(group: &[&str], tabs: &[&str]) -> (Vec<String>, Vec<String>) {
    let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
    (owned(group), owned(tabs))
}

#[test]
fn closing_a_pinned_group_records_every_page_its_copies_hold_once() {
    let choices = ["", X, Y, Z];
    for state in 0..choices.len().pow(3) * 3 {
        let (from, at) = (state % 3, state / 3);
        let pages = [at % 4, at / 4 % 4, at / 16].map(|n| choices[n]);
        let name = format!("{pages:?} closed from window {from}");
        let mut c = Copies::holding(&pages);
        c.close(from);
        let (group, tabs) = c.recorded();
        if !pages[from].is_empty() {
            assert_eq!(group, [pages[from]], "{name}");
        }
        let mut held: Vec<&str> = pages.into_iter().filter(|p| !p.is_empty()).collect();
        held.sort_unstable();
        held.dedup();
        let mut all = [group, tabs].concat();
        all.sort_unstable();
        assert_eq!(all, held, "{name}");
        assert!(c.w.state.groups.is_empty(), "{name}");
        c.w.state = reloaded(&c.w.state, c.w.now);
        for _ in &held {
            c.reopen();
        }
        assert!(c.w.state.closed.is_empty(), "{name}: all reopened");
        for page in held {
            let open = c.w.state.tabs.values().any(|t| t.url == page);
            assert!(open, "{name}: {page} is back");
        }
    }
}

#[test]
fn the_page_of_another_copy_comes_back_in_the_group_with_its_history() {
    for delete in [false, true] {
        let mut c = Copies::holding(&["", Y]);
        let held = c.tab(1);
        let (own, group) = (c.tab(0), c.group(0).expect("a group"));
        if delete {
            c.act(Action::DeleteGroup { group });
            let id = c.w.state.closed.deleted_groups[0].id.clone();
            c.w.act(Action::RestoreClosed { id, window: None });
            check_invariants(&c.w.state);
        } else {
            c.act(Action::CloseGroup { group });
            let window = Some(c.windows[0].clone());
            let out = c.w.act(Action::ReopenClosed { window });
            assert_eq!(out.reopened_tabs, [(own, c.tab(0))]);
        }
        let back = c.w.state.groups[&c.group(0).expect("the group")].clone();
        assert_eq!((back.name.as_str(), back.pinned), ("Reading", true));
        let tab = &c.w.state.tabs[&c.tab(0)];
        assert_eq!(tab.url, Y);
        assert_eq!(tab.page.wake, Some(restore_id(&held)), "delete {delete}");
        assert!(c.group(1).is_some(), "the other window shows it again");
    }
}

#[test]
fn the_entry_takes_its_history_from_the_copy_that_was_opened() {
    for from in [0, 2] {
        for first in ["", X] {
            let mut c = Copies::holding(&[first, Y]);
            let held = c.tab(1);
            let third = c.w.open();
            c.windows.push(third);
            assert_eq!(c.w.state.tabs[&c.tab(2)].url, Y);
            c.close(from);
            let closed = &c.w.state.closed;
            let in_group = closed.groups[0].tab_ids == Some(vec![held.to_string()]);
            let alone = closed.tabs.iter().any(|t| t.tab_id == Some(held.clone()));
            assert!(in_group != alone, "{first:?} closed from window {from}");
            assert_eq!(in_group, from == 2 || first.is_empty());
        }
    }
}

#[test]
fn removing_a_closed_pin_reopens_its_own_page_before_a_copys() {
    let mut c = Copies::holding(&[X, Y]);
    let tab = c.tab(0);
    c.act(Action::RemoveClosedPin { tab });
    let closed = c.w.state.closed.tabs.iter().map(|t| t.tab.url.as_str());
    assert_eq!(closed.collect::<Vec<_>>(), [Y, X]);
}

#[test]
fn another_page_of_a_copy_comes_back_as_a_regular_tab_in_its_own_window() {
    let mut c = Copies::holding(&[X, Y]);
    let held = c.tab(1);
    let second = c.windows[1].clone();
    c.w.open_tab(&second, "https://later.example/");
    c.close(0);
    c.reopen();
    let back = c.w.state.groups[&c.group(0).expect("the group")].clone();
    assert_eq!(c.w.state.tabs[&back.tab_ids[0]].url, X, "the group first");
    c.reopen();
    let tab = c.w.state.active_tab(second.as_str()).expect("a tab");
    assert_eq!(tab.url, Y);
    assert_eq!(tab.page.wake, Some(restore_id(&held)));
    assert!(!c.w.state.in_pinned_container(tab.id.as_str()));
    let order = c.w.order(&second);
    let regular = |t: &&TabId| !c.w.state.in_pinned_container(t.as_str());
    assert_eq!(order.iter().find(regular), Some(&tab.id), "{order:?}");
}

#[test]
fn a_page_that_stays_open_in_another_window_is_not_listed_as_closed() {
    for asleep in [&[""][..], &[X], &["", Y], &[X, Y]] {
        let mut c = Copies::of(asleep.len() + 1);
        for (at, page) in asleep.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            c.visit(at, page);
            c.sleep(at);
        }
        let live = c.visit(asleep.len(), Y);
        c.close(0);
        assert_eq!(c.w.state.tabs[&live].url, Y, "{asleep:?} stays open");
        let own = usize::from(asleep[0] == X);
        assert_eq!(c.recorded(), recorded(&[X][..own], &[]), "{asleep:?}");
    }
}

#[test]
fn a_copy_nobody_opened_at_the_saved_address_adds_no_entry() {
    let mut c = Copies::holding(&[X]);
    let second = c.w.open();
    c.windows.push(second);
    let copy = &c.w.state.tabs[&c.tab(1)];
    assert_eq!(copy.url, X);
    assert_eq!(copy.pinned_url.as_deref(), Some(X));
    c.go(0, Z);
    c.close(0);
    assert_eq!(c.recorded(), recorded(&[Z], &[]));
}

#[test]
fn a_copys_page_comes_back_without_the_pins_saved_address() {
    let mut c = Copies::holding(&[X]);
    let second = c.w.open();
    c.windows.push(second);
    let copy = c.tab(1);
    c.w.act(Action::ActivateTab { tab: copy.clone() });
    c.go(1, Y);
    c.sleep(1);
    let held = &c.w.state.tabs[&copy];
    assert_eq!(held.url, Y);
    assert_eq!(held.pinned_url.as_deref(), Some(X));
    c.close(0);
    assert_eq!(c.recorded(), recorded(&[X], &[Y]));
    assert_eq!(c.w.state.closed.tabs[0].tab.pinned_url, None);
}

#[test]
fn closing_a_nested_pinned_group_keeps_the_page_of_its_other_copy() {
    let mut c = Copies::holding(&[X, X]);
    let parent = c.group(0).expect("a group");
    let inner =
        c.w.act(Action::NewNestedGroup { parent })
            .group
            .expect("a group");
    let mirrored = c.group(1).expect("a group");
    let copy = c.w.state.groups[&mirrored].tab_ids[1].clone();
    c.w.act(Action::Navigate {
        tab: copy.clone(),
        input: Y.into(),
    });
    let other = c.w.order(&c.windows[1]).last().expect("a tab").clone();
    c.w.act(Action::ActivateTab { tab: other });
    c.w.act(Action::SleepTabs { tabs: vec![copy] });
    c.act(Action::CloseGroup { group: inner });
    assert_eq!(c.recorded(), recorded(&[Y], &[]));
    c.reopen();
    let outer = &c.w.state.groups[&c.group(0).expect("the outer group")];
    let urls: Vec<_> = outer
        .tab_ids
        .iter()
        .map(|t| c.w.state.tabs[t].url.as_str())
        .collect();
    assert_eq!(urls, [X, Y], "the inner group is back in the outer one");
}

#[test]
fn unpinning_in_one_window_records_the_other_page_its_copy_held() {
    let mut c = Copies::holding(&[X, Y]);
    let group = c.group(0).expect("a group");
    c.act(Action::UpdateGroup {
        group,
        patch: GroupPatch {
            pinned: Some(false),
            ..GroupPatch::default()
        },
    });
    assert_eq!(c.recorded(), recorded(&[], &[Y]));
}

#[test]
fn a_batch_that_moves_a_copy_before_the_close_records_the_pages_held_at_the_close() {
    for (pages, moved, to, group, tabs) in [
        ([X, Y], 1, Z, X, &[Z][..]),
        ([X, Y], 0, Y, Y, &[]),
        ([X, X], 0, Z, Z, &[X]),
    ] {
        let mut c = Copies::holding(&pages);
        let (tab, closing) = (c.tab(moved), c.group(0).expect("a group"));
        let store = BrowserStore::in_memory(c.w.state.clone(), IdGen::with_launch("batch"));
        let update = PageUpdate {
            url: Some(to.into()),
            ..PageUpdate::default()
        };
        let slept = vec![tab.clone()];
        store
            .dispatch_batch(vec![
                Action::UpdatePage { tab, update },
                Action::SleepTabs { tabs: slept },
                Action::CloseGroup { group: closing },
            ])
            .expect("a batch");
        c.w.state = (*store.snapshot()).clone();
        assert_eq!(c.recorded(), recorded(&[group], tabs), "{pages:?} to {to}");
    }
}

#[test]
fn a_full_batch_of_closed_tabs_keeps_the_page_of_a_copy() {
    let mut c = Copies::holding(&[X, Y]);
    let first = c.windows[0].clone();
    let tabs: Vec<_> = (0..MAX_CLOSED_TABS)
        .map(|n| c.w.open_tab(&first, &format!("https://tab{n}.example/")))
        .collect();
    let group = c.group(0).expect("a group");
    let store = BrowserStore::in_memory(c.w.state.clone(), IdGen::with_launch("batch"));
    store
        .dispatch_batch(vec![
            Action::CloseGroup { group },
            Action::CloseTabs {
                tabs,
                last_closes_window: false,
            },
        ])
        .expect("a batch");
    c.w.state = (*store.snapshot()).clone();
    let (_, listed) = c.recorded();
    assert_eq!(listed.len(), MAX_CLOSED_TABS + 1);
    assert!(listed.contains(&Y.to_owned()));
}

#[test]
fn a_tab_of_another_profile_with_the_same_key_does_not_hide_a_lost_page() {
    let mut c = Copies::holding(&[X, Y]);
    let work = c.w.create_profile("Work");
    let window = c.windows[0].clone();
    let other = c.w.tab_in(&window, &work, Y);
    let key = c.w.state.tabs[&c.tab(1)].pin_key().to_owned();
    let tabs = Arc::make_mut(&mut c.w.state.tabs);
    Arc::make_mut(tabs.get_mut(&other).expect("a tab")).pin_key = Some(key);
    c.close(0);
    assert_eq!(c.recorded(), recorded(&[X], &[Y]));
}

#[test]
fn moving_a_group_to_another_profile_records_only_the_page_that_stays_behind() {
    for (pages, left) in [([X, X], &[][..]), ([X, Y], &[Y])] {
        let mut c = Copies::holding(&pages);
        let (group, profile) = (c.group(0).expect("a group"), c.w.create_profile("Work"));
        c.act(Action::MoveGroupToProfile {
            group,
            profile,
            background: true,
            place: None,
        });
        assert_eq!(c.recorded(), recorded(&[], left), "{pages:?}");
    }
}

#[test]
fn a_large_group_keeps_every_page_its_copies_held() {
    let mut w = World::new();
    let first = w.open();
    let tabs: Vec<_> = (0..MAX_CLOSED_TABS + 10)
        .map(|n| w.open_tab(&first, &format!("https://first{n}.example/")))
        .collect();
    let group = w
        .act(Action::GroupTabs {
            tabs: tabs.clone(),
            name: "Reading".into(),
            pinned: true,
        })
        .group
        .expect("a group");
    let start = w.open_tab(&first, "https://start.example/");
    w.act(Action::ActivateTab { tab: start });
    w.act(Action::SleepTabs { tabs });
    let second = w.open();
    let copies = w.state.groups.values().find(|g| g.window_id == second);
    let copies = copies.expect("the group's copy").tab_ids.clone();
    for (n, tab) in copies.iter().enumerate() {
        let update = PageUpdate {
            url: Some(format!("https://second{n}.example/")),
            ..PageUpdate::default()
        };
        let tab = tab.clone();
        w.act(Action::UpdatePage { tab, update });
    }
    let pages = copies.len();
    w.act(Action::SleepTabs { tabs: copies });
    w.act(Action::CloseGroup { group });
    let closed = &w.state.closed.tabs;
    assert_eq!(closed.len(), pages);
    for n in 0..pages {
        let url = format!("https://second{n}.example/");
        assert!(closed.iter().any(|c| c.tab.url == url), "{url}");
    }
}

#[test]
fn pinning_a_tab_onto_a_pin_with_its_key_records_the_page_it_gives_up() {
    let mut w = World::new();
    let window = w.open();
    let profile = w.default_profile();
    let pin = w.tab_in(&window, &profile, X);
    w.set_pin(&pin, Some(TabPin::Row));
    let tab = w.tab_in(&window, &profile, Y);
    let tabs = vec![pin.clone(), tab.clone()];
    w.act(Action::SleepTabs { tabs });
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(&tab).expect("a tab")).pin_key = Some(pin.to_string());
    w.set_pin(&tab, Some(TabPin::Row));
    check_invariants(&w.state);
    assert_eq!(w.state.tabs[&pin].url, X);
    assert!(!w.state.tabs.contains_key(&tab));
    let closed = w.state.closed.tabs.iter().map(|c| c.tab.url.as_str());
    assert_eq!(closed.collect::<Vec<_>>(), [Y]);
}

#[test]
fn after_a_restart_letting_go_of_a_blank_copy_keeps_the_page_of_the_other_one() {
    let actions: [fn(&Copies) -> Action; 5] = [
        |c| Action::Ungroup {
            group: c.group(1).expect("a group"),
        },
        |c| Action::UpdateGroup {
            group: c.group(1).expect("a group"),
            patch: GroupPatch {
                pinned: Some(false),
                ..GroupPatch::default()
            },
        },
        |c| Action::RemoveFromGroups {
            tabs: vec![c.tab(1)],
        },
        |c| Action::CloseGroup {
            group: c.group(1).expect("a group"),
        },
        |c| Action::DeleteGroup {
            group: c.group(1).expect("a group"),
        },
    ];
    for action in actions {
        let mut c = Copies::of(2);
        let held = c.visit(0, X);
        let start = c.w.order(&c.windows[0]).pop().expect("a tab");
        c.w.act(Action::ActivateTab { tab: start });
        c.w.state = reloaded(&c.w.state, c.w.now);
        assert!(!c.w.state.tabs[&held].page.has_page(), "not loaded yet");
        assert_eq!(c.w.state.tabs[&c.tab(1)].url, "");
        let action = action(&c);
        c.act(action.clone());
        let (group, tabs) = c.recorded();
        let open = c.w.state.tabs.values().filter(|t| t.url == X).count();
        let listed = [group, tabs].concat();
        assert_eq!((open, listed), (0, vec![X.to_owned()]), "{action:?}");
    }
}

#[test]
fn forgetting_a_page_leaves_no_entry_for_its_copies() {
    for (pages, kept) in [([X, Y], &[][..]), ([X, X], &[]), (["", Y], &[Y])] {
        let mut c = Copies::holding(&pages);
        let tabs = vec![c.tab(0)];
        c.act(Action::ForgetTabs { tabs });
        assert_eq!(c.recorded(), recorded(&[], kept), "{pages:?}");
        assert!(c.w.state.groups.is_empty(), "{pages:?}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Meanwhile {
    Nothing,
    NestedGroup,
    TabsShared,
    Renamed,
    Shown,
    Navigated,
    JoinedByATab,
    MovedOut,
    ClosingWindowGone,
    AnotherPageClosed,
    MovedToAContainer,
}

fn restored_once(at: Meanwhile, keeper: usize, count: usize, delete: bool, restart: bool) {
    const OTHER: &str = "https://other.example/";
    let name = format!("{at:?}, kept in {keeper} of {count}, {delete}, restart {restart}");
    let (mut c, kept) = Copies::kept_by(keeper, count, at == Meanwhile::NestedGroup);
    if at == Meanwhile::TabsShared {
        c.w.set_setting("shareTabsAcrossWindows", true);
    }
    let closing = usize::from(keeper == 0);
    if at == Meanwhile::AnotherPageClosed {
        c.sleep(keeper);
        c.go(closing, Z);
        c.sleep(closing);
        c.go(keeper, X);
    }
    let group = c.group(closing).expect("a group");
    c.act(if delete {
        Action::DeleteGroup { group }
    } else {
        Action::CloseGroup { group }
    });
    if restart {
        c.w.state = reloaded(&c.w.state, c.w.now);
    }
    let window = c.windows[keeper].clone();
    let group =
        c.w.state
            .group_of(kept.as_str())
            .expect("a group")
            .id
            .clone();
    match at {
        Meanwhile::Nothing
        | Meanwhile::NestedGroup
        | Meanwhile::TabsShared
        | Meanwhile::AnotherPageClosed => {}
        Meanwhile::Renamed => {
            let patch = GroupPatch {
                name: Some("Later".into()),
                ..GroupPatch::default()
            };
            c.w.act(Action::UpdateGroup { group, patch });
        }
        Meanwhile::Shown => {
            c.w.act(Action::ActivateTab { tab: kept.clone() });
        }
        Meanwhile::Navigated => {
            let (tab, input) = (kept.clone(), Z.into());
            c.w.act(Action::Navigate { tab, input });
            c.go(keeper, Z);
        }
        Meanwhile::JoinedByATab => {
            let tabs = vec![c.w.open_tab(&window, OTHER)];
            c.w.act(Action::AddToGroup { group, tabs });
        }
        Meanwhile::MovedOut => {
            let tabs = vec![kept.clone()];
            c.w.act(Action::RemoveFromGroups { tabs });
        }
        Meanwhile::ClosingWindowGone => {
            let window = c.windows[closing].clone();
            c.w.act(Action::CloseWindow { window });
        }
        Meanwhile::MovedToAContainer => {
            let profile = &c.w.state.profiles[&c.w.default_profile()];
            let container = Some(profile.containers[0].id.clone());
            let tab = kept.clone();
            c.w.act(Action::MoveTabToContainer { tab, container });
        }
    }
    let container = c.w.state.tabs[&kept].container_id.clone();
    assert_eq!(container.is_some(), at == Meanwhile::MovedToAContainer);
    let closed = &c.w.state.closed;
    let entry = closed.groups.iter().chain(&closed.deleted_groups).next();
    let id = entry.expect("the closed group").id.clone();
    c.act(Action::RestoreClosed {
        id,
        window: Some(window.clone()),
    });
    let s = &c.w.state;
    let owned = |urls: &[&str]| urls.iter().map(|u| (*u).to_owned()).collect::<Vec<_>>();
    for shown in s.windows.keys() {
        let mut expected = vec![(true, owned(&[X, Y]))];
        if at == Meanwhile::NestedGroup {
            expected = vec![(true, owned(&[X, Y, Z])), (true, owned(&[Z]))];
        } else if at == Meanwhile::JoinedByATab && *shown == window {
            expected.insert(0, (false, owned(&[OTHER])));
        }
        assert_eq!(c.listed_groups(shown), expected, "{name}: {shown}");
    }
    let page = if at == Meanwhile::Navigated { Z } else { X };
    assert_eq!(s.tabs[&kept].url, page, "{name}");
    let own = [Z]
        .into_iter()
        .filter(|_| at == Meanwhile::AnotherPageClosed);
    for url in own.chain([Y]) {
        assert!(s.tabs.values().any(|t| t.url == url), "{name}: lost {url}");
    }
    assert_eq!(s.tabs[&kept].container_id, container, "{name}");
    let apart = [
        Meanwhile::MovedOut,
        Meanwhile::AnotherPageClosed,
        Meanwhile::MovedToAContainer,
    ]
    .contains(&at);
    assert_eq!(s.in_pinned_container(kept.as_str()), !apart, "{name}");
    let loaded = !restart || at == Meanwhile::Navigated;
    assert_eq!(s.tabs[&kept].page.has_page(), loaded, "{name}");
    let pages = s.tabs.values().filter(|t| t.page.has_page());
    let pages = pages.filter(|t| !t.url.is_empty());
    let mut pages: Vec<_> = pages.map(|t| (&t.container_id, &t.url)).collect();
    let all = pages.len();
    pages.sort();
    pages.dedup();
    assert_eq!(pages.len(), all, "{name}: a page is loaded twice");
    assert_eq!(c.recorded(), recorded(&[], &[]), "{name}");
}

#[test]
fn a_restored_pinned_group_takes_back_the_tab_another_window_kept() {
    let cases = [
        Meanwhile::Nothing,
        Meanwhile::NestedGroup,
        Meanwhile::TabsShared,
        Meanwhile::Renamed,
        Meanwhile::Shown,
        Meanwhile::Navigated,
        Meanwhile::JoinedByATab,
        Meanwhile::MovedOut,
        Meanwhile::ClosingWindowGone,
        Meanwhile::AnotherPageClosed,
        Meanwhile::MovedToAContainer,
    ];
    for at in cases {
        for state in 0..16 {
            let (keeper, count) = (state % 2, 2 + state / 2 % 2);
            restored_once(at, keeper, count, state & 4 != 0, state & 8 != 0);
        }
    }
}
