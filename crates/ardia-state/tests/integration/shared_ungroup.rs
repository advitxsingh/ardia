use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, GroupPatch, NewTab, Outcome, PageUpdate};
use ardia_state::model::{LiveItem, Orientation, PageKind, TabPage, TabPin};
use ardia_state::pin_share::holder_of_page;
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, ProfileId, TabId, WindowId};

struct Folder {
    all: Vec<WindowId>,
    one: TabId,
    two: TabId,
    group: GroupId,
    key: String,
}

impl Folder {
    fn pair(&self) -> [&TabId; 2] {
        [&self.one, &self.two]
    }
}

fn site(name: &str) -> String {
    format!("https://{name}.example/")
}

fn window_at(w: &mut World, url: &str, profile: Option<ProfileId>) -> WindowId {
    w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile,
        url: Some(url.to_owned()),
        frame: None,
    })
    .window
    .unwrap()
}

fn bg_tab(w: &mut World, window: &WindowId, url: &str) -> TabId {
    w.act(Action::NewTab {
        window: window.clone(),
        tab: NewTab {
            url: Some(url.to_owned()),
            background: true,
            ..NewTab::default()
        },
    })
    .tab
    .unwrap()
}

fn focus(w: &mut World, window: &WindowId) {
    w.act(Action::FocusWindow {
        window: window.clone(),
    });
}

fn group_tabs(w: &mut World, tabs: Vec<TabId>, name: &str, pinned: bool) -> GroupId {
    w.act(Action::GroupTabs {
        tabs,
        name: name.into(),
        pinned,
    })
    .group
    .unwrap()
}

fn group_by_names(w: &mut World, win: &WindowId, names: &[&str], name: &str) -> GroupId {
    let tabs = names.iter().map(|n| row_of(w, win, &site(n))).collect();
    group_tabs(w, tabs, name, true)
}

fn split_tabs(w: &mut World, tabs: Vec<TabId>, orientation: Orientation) {
    w.act(Action::SplitTabs { tabs, orientation });
}

fn split_group(w: &mut World, win: &WindowId, group: &GroupId) {
    focus(w, win);
    let tabs = w.state.groups[group].tab_ids.clone();
    split_tabs(w, tabs, Orientation::Horizontal);
}

fn release_group(w: &mut World, group: GroupId, unpinning: bool) -> Outcome {
    if unpinning {
        w.act(Action::UpdateGroup {
            group,
            patch: GroupPatch {
                pinned: Some(false),
                ..GroupPatch::default()
            },
        })
    } else {
        w.act(Action::Ungroup { group })
    }
}

fn release_in(w: &mut World, win: &WindowId, key: &str, unpinning: bool) -> Outcome {
    let group = group_in(w, win, key).expect("folder in window");
    release_group(w, group, unpinning)
}

fn row_of(w: &World, win: &WindowId, url: &str) -> TabId {
    w.order(win)
        .into_iter()
        .find(|id| w.state.tabs[id].url == url)
        .unwrap_or_else(|| panic!("{url} listed in {win}"))
}

fn folder(count: usize, shared: bool) -> (World, Folder) {
    let mut w = World::new();
    let a = w.open();
    let one = w.open_tab(&a, &site("one"));
    let mut all = vec![a];
    for n in 1..count {
        let b = w.open();
        if n == 1 {
            w.open_tab(&b, &site("two"));
        }
        all.push(b);
    }
    w.set_setting("shareTabsAcrossWindows", shared);
    let b = all[1].clone();
    if !shared {
        w.open_tab(&b, &site("one"));
    }
    let two = row_of(&w, &b, &site("two"));
    let group = group_by_names(&mut w, &b, &["one", "two"], "Reading");
    let key = key_of(&w, &group);
    (
        w,
        Folder {
            all,
            one,
            two,
            group,
            key,
        },
    )
}

fn key_of(w: &World, group: &GroupId) -> String {
    w.state.groups[group].pin_key().to_owned()
}

fn group_in(w: &World, win: &WindowId, key: &str) -> Option<GroupId> {
    w.state
        .groups
        .values()
        .find(|g| &g.window_id == win && g.pin_key() == key)
        .map(|g| g.id.clone())
}

fn pinned_copies(w: &World, key: &str) -> Vec<GroupId> {
    w.state
        .groups
        .values()
        .filter(|g| g.pinned && g.pin_key() == key)
        .map(|g| g.id.clone())
        .collect()
}

fn rows_of(w: &World, win: &WindowId, key: &str) -> Vec<TabId> {
    w.order(win)
        .into_iter()
        .filter(|id| w.state.tabs[id].pin_key() == key)
        .collect()
}

fn pin_keys<'a>(w: &'a World, ids: &[TabId]) -> Vec<&'a str> {
    ids.iter().map(|id| w.state.tabs[id].pin_key()).collect()
}

fn pages(w: &World, ids: &[&TabId]) -> Vec<Option<String>> {
    ids.iter()
        .map(|id| w.state.tabs.get(*id).and_then(|t| t.page.nav.clone()))
        .collect()
}

fn kept_pages(w: &World, ids: &[&TabId], before: &[Option<String>]) {
    assert_eq!(pages(w, ids), before);
    for id in ids {
        assert_eq!(
            w.state
                .tabs
                .values()
                .filter(|t| t.pin_key() == id.as_str() && t.page.has_page())
                .count(),
            1
        );
    }
}

fn tab_mut<'a>(w: &'a mut World, id: &TabId) -> &'a mut Tab {
    Arc::make_mut(Arc::make_mut(&mut w.state.tabs).get_mut(id).unwrap())
}

fn move_to(w: &mut World, id: &TabId, url: &str) {
    w.act(Action::UpdatePage {
        tab: id.clone(),
        update: PageUpdate {
            url: Some(url.to_owned()),
            ..PageUpdate::default()
        },
    });
}

fn asleep_with(token: &str) -> TabPage {
    TabPage {
        wake: Some(token.to_owned()),
        ..TabPage::ASLEEP
    }
}

fn splits_in(w: &World, win: &WindowId) -> Vec<Vec<TabId>> {
    w.state
        .splits
        .values()
        .filter(|v| &v.window_id == win)
        .map(|v| v.tab_ids())
        .collect()
}

fn split_pane_with(w: &World, win: &WindowId, pred: impl Fn(&Tab) -> bool) -> TabId {
    splits_in(w, win)[0]
        .iter()
        .find(|id| pred(&w.state.tabs[*id]))
        .cloned()
        .unwrap()
}

fn find_wake<'a>(w: &'a World, token: &str) -> Option<&'a Arc<Tab>> {
    w.state
        .tabs
        .values()
        .find(|t| t.page.wake.as_deref() == Some(token))
}

fn all_unique<'a>(items: impl Iterator<Item = &'a str>) {
    let list: Vec<&str> = items.collect();
    assert_eq!(
        list.iter().copied().collect::<HashSet<_>>().len(),
        list.len()
    );
}

fn once_per_window_and_one_page(w: &World, windows: &[WindowId]) {
    for win in windows {
        all_unique(
            w.order(win)
                .iter()
                .map(|id| &w.state.tabs[id])
                .filter(|t| t.profile_id == w.default_profile())
                .map(|t| t.pin_key()),
        );
    }
    all_unique(
        w.state
            .tabs
            .values()
            .filter(|t| t.page.has_page())
            .map(|t| t.pin_key()),
    );
}

fn pinned_rows(w: &World, win: &WindowId, key: &str) -> Vec<TabId> {
    rows_of(w, win, key)
        .into_iter()
        .filter(|id| w.state.in_pinned_container(id.as_str()))
        .collect()
}

#[test]
fn clicking_a_pin_never_gives_its_place_to_a_regular_tab_with_the_same_key() {
    for (loose_at, clicked_at) in (0..3).flat_map(|a| (0..3).map(move |b| (a, b))) {
        let (mut w, made) = folder(3, true);
        let key = w.state.tabs[&made.two].pin_key().to_owned();
        for win in &made.all {
            for id in pinned_rows(&w, win, &key) {
                tab_mut(&mut w, &id).page = asleep_with(&format!("restore:{id}"));
            }
        }
        let loose = w.open_tab(&made.all[loose_at], &site("loose"));
        let tab = tab_mut(&mut w, &loose);
        tab.pin_key = Some(key.clone());
        tab.url = site("two");
        tab.page = TabPage::loaded_at(&site("two"));
        assert!(!w.state.in_pinned_container(loose.as_str()));
        let clicked = pinned_rows(&w, &made.all[clicked_at], &key).remove(0);
        w.act(Action::ActivateTab { tab: clicked });
        check_invariants(&w.state);
        let at = format!("regular tab in window {loose_at}, pin clicked in {clicked_at}");
        for win in &made.all {
            assert_eq!(pinned_rows(&w, win, &key).len(), 1, "{at}: {win}");
        }
        assert!(w.state.tabs.contains_key(&loose), "{at}");
        assert!(!w.state.in_pinned_container(loose.as_str()), "{at}");
    }
}

#[test]
fn shared_ungroup_and_unpin_from_either_window_keep_tabs_in_every_window() {
    for (unpinning, from_mirror) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut w, f) = folder(3, true);
        let before = pages(&w, &f.pair());
        let closed = w.state.closed.clone();
        let origin = &f.all[usize::from(!from_mirror)];
        let out = release_in(&mut w, origin, &f.key, unpinning);
        let metric = if unpinning {
            "shared_groups_unpinned"
        } else {
            "shared_groups_ungrouped"
        };
        assert_eq!(out.counts, [(metric, 1)]);
        kept_pages(&w, &f.pair(), &before);
        for win in &f.all {
            for id in f.pair() {
                assert_eq!(rows_of(&w, win, id.as_str()).len(), 1);
            }
            if unpinning {
                let g = w
                    .state
                    .groups
                    .values()
                    .find(|g| &g.window_id == win && g.name == "Reading")
                    .unwrap();
                assert!(!g.pinned);
                let urls: Vec<&str> = g
                    .tab_ids
                    .iter()
                    .map(|id| w.state.tabs[id].url.as_str())
                    .collect();
                assert_eq!(urls, [site("one"), site("two")]);
            } else {
                assert_eq!(group_in(&w, win, &f.key), None);
                for id in f.pair() {
                    assert!(
                        !w.state
                            .in_pinned_container(rows_of(&w, win, id.as_str())[0].as_str())
                    );
                }
            }
        }
        assert_eq!(w.state.closed, closed);
        check_invariants(&w.state);
    }
}

fn show_elsewhere(w: &mut World, front: &WindowId, other: &WindowId, name: &str) {
    w.open_tab(front, &site("start"));
    let copy = row_of(w, other, &site(name));
    w.act(Action::ActivateTab { tab: copy });
    focus(w, front);
}

#[test]
fn taking_tabs_out_of_a_shared_pinned_group_lists_each_once_in_every_window() {
    let both = ["one", "two"];
    let ways = [(1, 1), (1, 2), (2, 1), (2, 2)];
    for (from, (step, count)) in (0..3).flat_map(|from| ways.map(|way| (from, way))) {
        let (mut w, f) = folder(3, true);
        let shown = (from + step) % 3;
        let at = format!("{count} taken out of window {from}, shown in window {shown}");
        let front = &f.all[from];
        show_elsewhere(&mut w, front, &f.all[shown], "one");
        let names = &both[..count];
        let tabs: Vec<TabId> = names
            .iter()
            .map(|name| row_of(&w, front, &site(name)))
            .collect();
        let before = pages(&w, &f.pair());
        let closed = w.state.closed.clone();
        w.act(Action::RemoveFromGroups { tabs });
        for win in &f.all {
            for name in both {
                let mut rows = w.order(win);
                rows.retain(|id| w.state.tabs[id].url == site(name));
                assert_eq!(rows.len(), 1, "{at}: {name} in {win}");
                let group = w.state.group_of(rows[0].as_str()).map(|g| g.pin_key());
                let stays = (!names.contains(&name)).then_some(f.key.as_str());
                assert_eq!(group, stays, "{at}: {name} in {win}");
            }
        }
        let groups_left = if count == both.len() { 0 } else { f.all.len() };
        assert_eq!(pinned_copies(&w, &f.key).len(), groups_left, "{at}");
        assert!(w.state.groups.values().all(|g| g.pinned), "{at}");
        kept_pages(&w, &f.pair(), &before);
        assert_eq!(w.state.closed, closed, "{at}");
        check_invariants(&w.state);
    }
}

fn regular_group(w: &mut World, win: &WindowId) -> GroupId {
    let other = w.open_tab(win, &site("other"));
    group_tabs(w, vec![other], "Regular", false)
}

#[test]
fn moving_a_shared_pinned_tab_into_a_regular_group_lists_it_there_in_every_window() {
    let ways = (0..16).map(|n| [1, 2, 4, 8].map(|bit| n & bit != 0));
    for (from, way) in (0..3).flat_map(|from| ways.clone().map(move |way| (from, way))) {
        let [far, dropping, nested, behind] = way;
        let at = format!("from {from}: far={far} drop={dropping} nested={nested} behind={behind}");
        let (mut w, f) = folder(3, true);
        let front = &f.all[from];
        let shown = &f.all[(from + 1 + usize::from(far)) % 3];
        let group = regular_group(&mut w, front);
        let regular_key = key_of(&w, &group);
        let nested_key = nested.then(|| {
            let one = row_of(&w, front, &site("one"));
            let inner = group_tabs(&mut w, vec![one], "Nested", false);
            key_of(&w, &inner)
        });
        show_elsewhere(&mut w, front, shown, "one");
        if behind {
            focus(&mut w, shown);
        }
        let tabs = vec![row_of(&w, front, &site("one"))];
        let before = pages(&w, &f.pair());
        let closed = w.state.closed.clone();
        w.act(if dropping {
            Action::DropIntoGroup { group, tabs }
        } else {
            Action::AddToGroup { group, tabs }
        });
        for win in &f.all {
            for (name, key, pinned) in [("one", &regular_key, false), ("two", &f.key, true)] {
                let mut rows = w.order(win);
                rows.retain(|id| w.state.tabs[id].url == site(name));
                assert_eq!(rows.len(), 1, "{at}: {name} in {win}");
                let group = w.state.group_of(rows[0].as_str());
                let group = group.map(|g| (g.pin_key(), g.pinned));
                assert_eq!(group, Some((key.as_str(), pinned)), "{at}: {name} in {win}");
            }
        }
        assert!(nested_key.is_none_or(|key| pinned_copies(&w, &key).is_empty()));
        kept_pages(&w, &f.pair(), &before);
        assert_eq!(w.state.closed, closed, "{at}");
        check_invariants(&w.state);
    }
}

#[test]
fn moving_a_shared_pinned_tab_into_a_regular_group_keeps_its_split_in_another_window() {
    for (mate, rows) in [("two", 1), ("app", 2)] {
        let (mut w, f) = folder(2, true);
        let [front, other] = [&f.all[0], &f.all[1]];
        let app = w.open_tab(other, &site("app"));
        w.act(Action::PinTabs {
            tabs: vec![app],
            pin: Some(TabPin::TILE),
        });
        let group = regular_group(&mut w, front);
        let regular_key = key_of(&w, &group);
        show_elsewhere(&mut w, front, other, "one");
        focus(&mut w, other);
        let panes = [mate, "one"].map(|name| row_of(&w, other, &site(name)));
        split_tabs(&mut w, panes.to_vec(), Orientation::Horizontal);
        focus(&mut w, front);
        let split = splits_in(&w, other);
        assert_eq!(split, [panes.to_vec()], "{mate}");
        let before = pages(&w, &f.pair());
        let closed = w.state.closed.clone();
        let tabs = vec![row_of(&w, front, &site("one"))];
        w.act(Action::AddToGroup { group, tabs });
        assert_eq!(splits_in(&w, other), split, "{mate}");
        let mut listed = w.order(other);
        listed.retain(|id| w.state.tabs[id].url == site("one"));
        assert_eq!(listed.len(), rows, "{mate}");
        let moved = row_of(&w, front, &site("one"));
        let group = w.state.group_of(moved.as_str()).map(|g| g.pin_key());
        assert_eq!(group, Some(regular_key.as_str()), "{mate}");
        assert_eq!(pages(&w, &f.pair()), before, "{mate}");
        assert_eq!(w.state.closed, closed, "{mate}");
        check_invariants(&w.state);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum OtherCopy {
    Ordinary,
    OfLiveItem,
    InSplit,
    OnOwnPage,
}

fn behind_another_window(from: usize) -> (World, Folder, GroupId) {
    let (mut w, f) = folder(3, true);
    let front = &f.all[from];
    for name in ["one", "two"] {
        let tab = row_of(&w, front, &site(name));
        w.act(Action::ActivateTab { tab });
    }
    for win in &f.all {
        w.open_tab(win, &site("start"));
    }
    let group = regular_group(&mut w, front);
    focus(&mut w, &f.all[(from + 1) % 3]);
    (w, f, group)
}

#[test]
fn moving_shared_pinned_tabs_from_behind_another_window_never_pins_them_again() {
    let copies = [
        OtherCopy::Ordinary,
        OtherCopy::OfLiveItem,
        OtherCopy::InSplit,
        OtherCopy::OnOwnPage,
    ];
    for (from, copy) in (0..3).flat_map(|from| copies.map(|copy| (from, copy))) {
        let at = format!("from {from}: {copy:?}");
        let (mut w, f, group) = behind_another_window(from);
        let regular_key = key_of(&w, &group);
        let [front, other] = [0, 1].map(|n| &f.all[(from + n) % 3]);
        let theirs = row_of(&w, other, &site("one"));
        let mut recorded = Vec::new();
        match copy {
            OtherCopy::Ordinary => {}
            OtherCopy::OfLiveItem => {
                let live_item = Some(LiveItem {
                    folder_id: "folder".into(),
                    item_id: "item".into(),
                    completed: false,
                });
                w.act(Action::SetTabLiveItem {
                    tab: row_of(&w, front, &site("one")),
                    live_item,
                    home: None,
                });
            }
            OtherCopy::InSplit => {
                let app = w.open_tab(other, &site("app"));
                w.set_pin(&app, Some(TabPin::TILE));
                w.act(Action::ActivateTab { tab: theirs });
                let panes = ["app", "one"].map(|name| row_of(&w, other, &site(name)));
                split_tabs(&mut w, panes.to_vec(), Orientation::Horizontal);
            }
            OtherCopy::OnOwnPage => {
                rest_at(&mut w, &theirs, &site("theirs"), true);
                w.state.refresh_frozen_count();
                recorded.push(site("theirs"));
            }
        }
        let splits = splits_in(&w, other);
        let before = pages(&w, &f.pair());
        let tabs = ["one", "two"].map(|name| row_of(&w, front, &site(name)));
        w.act(Action::AddToGroup {
            group,
            tabs: tabs.to_vec(),
        });
        for (win, name) in f
            .all
            .iter()
            .flat_map(|win| ["one", "two"].map(|n| (win, n)))
        {
            let (rows, joined) = match (copy, name) {
                (OtherCopy::OfLiveItem, "one") if win != front => (0, 0),
                (OtherCopy::InSplit, "one") if win == other => (2, 1),
                _ => (1, 1),
            };
            let mut listed = w.order(win);
            listed.retain(|id| w.state.tabs[id].url == site(name));
            assert_eq!(listed.len(), rows, "{at}: {name} in {win}");
            assert!(
                listed
                    .iter()
                    .all(|id| !w.state.in_pinned_container(id.as_str()))
            );
            listed.retain(|id| {
                let group = w.state.group_of(id.as_str());
                group.is_some_and(|g| g.pin_key() == regular_key)
            });
            assert_eq!(listed.len(), joined, "{at}: {name} in {win}");
        }
        assert!(pinned_copies(&w, &f.key).is_empty(), "{at}");
        assert_eq!(splits_in(&w, other), splits, "{at}");
        kept_pages(&w, &f.pair(), &before);
        let closed = w.state.closed.tabs.iter().map(|c| c.tab.url.clone());
        assert_eq!(closed.collect::<Vec<_>>(), recorded, "{at}");
        check_invariants(&w.state);
    }
}

#[test]
fn moving_a_loose_and_a_shared_pinned_tab_together_groups_both_in_every_window() {
    for from in 0..3 {
        let (mut w, f, group) = behind_another_window(from);
        let front = &f.all[from];
        let regular_key = key_of(&w, &group);
        let x = bg_tab(&mut w, front, &site("x"));
        let kept = [&f.one, &f.two, &x];
        let before = pages(&w, &kept);
        let closed = w.state.closed.clone();
        let tabs = vec![x.clone(), row_of(&w, front, &site("one"))];
        w.act(Action::AddToGroup { group, tabs });
        for (win, name) in f.all.iter().flat_map(|win| ["x", "one"].map(|n| (win, n))) {
            let mut listed = w.order(win);
            listed.retain(|id| w.state.tabs[id].url == site(name));
            assert_eq!(listed.len(), 1, "from {from}: {name} in {win}");
            let group = w.state.group_of(listed[0].as_str()).map(|g| g.pin_key());
            assert_eq!(
                group,
                Some(regular_key.as_str()),
                "from {from}: {name} in {win}"
            );
        }
        assert_eq!(pinned_copies(&w, &f.key).len(), f.all.len());
        assert_eq!(pages(&w, &kept), before);
        assert_eq!(w.state.closed, closed);
        check_invariants(&w.state);
    }
}

#[test]
fn taking_a_tab_out_of_a_nested_shared_pinned_group_leaves_it_in_the_outer_one() {
    let (mut w, f) = folder(3, true);
    let front = &f.all[1];
    let two = row_of(&w, front, &site("two"));
    let inner = group_tabs(&mut w, vec![two], "Nested", false);
    let inner_key = key_of(&w, &inner);
    show_elsewhere(&mut w, front, &f.all[2], "two");
    let two = row_of(&w, front, &site("two"));
    let before = pages(&w, &f.pair());
    w.act(Action::RemoveFromGroups { tabs: vec![two] });
    for win in &f.all {
        assert_eq!(group_in(&w, win, &inner_key), None);
        let rows = rows_of(&w, win, f.two.as_str());
        assert_eq!(rows.len(), 1);
        let outer = w.state.group_of(rows[0].as_str()).unwrap();
        assert!(outer.pinned);
        assert_eq!(outer.pin_key(), f.key);
    }
    kept_pages(&w, &f.pair(), &before);
    check_invariants(&w.state);
}

#[test]
fn taking_out_a_blank_copy_gives_it_the_address_another_window_kept() {
    let (mut w, f) = folder(2, true);
    let kept = row_of(&w, &f.all[0], &site("one"));
    let blank = row_of(&w, &f.all[1], &site("one"));
    tab_mut(&mut w, &kept).page = TabPage::IDLE;
    let copy = tab_mut(&mut w, &blank);
    copy.page = TabPage::IDLE;
    copy.url = String::new();
    w.state.refresh_frozen_count();
    w.act(Action::RemoveFromGroups { tabs: vec![blank] });
    for win in &f.all {
        let rows = rows_of(&w, win, f.one.as_str());
        assert_eq!(rows.len(), 1);
        assert_eq!(w.state.tabs[&rows[0]].url, site("one"));
        assert!(!w.state.in_pinned_container(rows[0].as_str()));
    }
    check_invariants(&w.state);
}

fn take_out(w: &mut World, tabs: Vec<TabId>, into: Option<GroupId>) {
    w.act(match into {
        Some(group) => Action::AddToGroup { group, tabs },
        None => Action::RemoveFromGroups { tabs },
    });
}

fn rest_at(w: &mut World, id: &TabId, url: &str, opened: bool) {
    let tab = tab_mut(w, id);
    tab.url = url.to_owned();
    tab.page = TabPage::ASLEEP;
    tab.last_active_at = tab.created_at + i64::from(opened);
}

#[test]
fn taking_a_tab_out_keeps_every_address_its_copies_opened() {
    let (one, mine, theirs) = (site("one"), site("mine"), site("theirs"));
    let cases = [
        (true, false, false, vec![&mine], vec![&theirs]),
        (true, true, false, vec![&mine, &theirs], vec![]),
        (true, true, true, vec![&mine, &theirs], vec![]),
        (false, true, true, vec![&theirs], vec![]),
    ];
    for (n, (opened, shown, live, open, recorded)) in
        (0..6).flat_map(|n| cases.iter().map(move |case| (n, case)))
    {
        let (from, joins) = (n % 3, n >= 3);
        let at = format!("from {from}: joins={joins} opened={opened} shown={shown} live={live}");
        let (mut w, f) = folder(3, true);
        for win in &f.all {
            w.open_tab(win, &site("start"));
        }
        let [source, third, other] = [0, 1, 2].map(|n| &f.all[(from + n) % 3]);
        let into = joins.then(|| regular_group(&mut w, source));
        let joined_key = into.as_ref().map(|group| key_of(&w, group));
        if *shown {
            for win in [third, other] {
                let tab = row_of(&w, win, &one);
                w.act(Action::ActivateTab { tab });
            }
        }
        let [tab, bystander, copy] = [source, third, other].map(|win| row_of(&w, win, &one));
        if *live {
            move_to(&mut w, &copy, &theirs);
        } else {
            rest_at(&mut w, &copy, &theirs, true);
            rest_at(&mut w, &bystander, &one, false);
        }
        rest_at(&mut w, &tab, if *opened { &mine } else { &one }, *opened);
        w.state.refresh_frozen_count();
        take_out(&mut w, vec![tab], into);
        for win in &f.all {
            let mut loose = w.order(win);
            loose.retain(|id| !w.state.in_pinned_container(id.as_str()));
            loose.retain(|id| {
                let url = &w.state.tabs[id].url;
                !url.is_empty() && ![site("start"), site("other")].contains(url)
            });
            for id in &loose {
                let group = w.state.group_of(id.as_str()).map(|g| g.pin_key());
                assert_eq!(group, joined_key.as_deref(), "{at}: {win}");
            }
            let mut urls: Vec<&String> = loose.iter().map(|id| &w.state.tabs[id].url).collect();
            urls.sort();
            assert_eq!(&urls, open, "{at}: {win}");
        }
        let closed: Vec<&String> = w.state.closed.tabs.iter().map(|c| &c.tab.url).collect();
        assert_eq!(&closed, recorded, "{at}");
        let page = w.state.tabs.get(&copy).map(|t| t.page.has_page());
        assert_eq!(page.unwrap_or_default(), *live, "{at}");
        assert_eq!(pinned_copies(&w, &f.key).len(), f.all.len(), "{at}");
        check_invariants(&w.state);
    }
}

#[test]
fn taking_out_a_live_folder_item_lists_no_ordinary_copy_of_it() {
    for joins in [false, true] {
        let (mut w, f) = folder(3, true);
        let into = joins.then(|| regular_group(&mut w, &f.all[0]));
        let live_item = Some(LiveItem {
            folder_id: "folder".into(),
            item_id: "item".into(),
            completed: false,
        });
        w.act(Action::SetTabLiveItem {
            tab: f.one.clone(),
            live_item,
            home: None,
        });
        take_out(&mut w, vec![f.one.clone()], into);
        let rows = f.all.iter().map(|win| {
            let mut rows = w.order(win);
            rows.retain(|id| w.state.tabs[id].url == site("one"));
            rows
        });
        assert_eq!(
            rows.collect::<Vec<_>>(),
            [vec![f.one.clone()], vec![], vec![]],
            "joins={joins}"
        );
        check_invariants(&w.state);
    }
}

#[test]
fn shared_unpin_by_dragging_into_a_regular_folder_unpins_it_in_every_window() {
    let (mut w, f) = folder(2, true);
    let a = f.all[0].clone();
    let other = w.open_tab(&a, &site("other"));
    let regular = group_tabs(&mut w, vec![other], "Regular", false);
    let before = pages(&w, &f.pair());
    let group = group_in(&w, &a, &f.key).unwrap();
    let out = w.act(Action::MoveGroup {
        group,
        before: None,
        pinned: false,
        parent: Some(regular.clone()),
    });
    assert_eq!(out.counts, [("shared_groups_unpinned", 1)]);
    kept_pages(&w, &f.pair(), &before);
    assert!(pinned_copies(&w, &f.key).is_empty());
    let regular_key = key_of(&w, &regular);
    for win in &f.all {
        let folder = group_in(&w, win, &f.key).unwrap();
        let parent_key = w.state.groups[&folder]
            .parent_id
            .as_ref()
            .map(|p| key_of(&w, p));
        assert_eq!(parent_key.as_deref(), Some(regular_key.as_str()));
        for id in f.pair() {
            assert_eq!(rows_of(&w, win, id.as_str()).len(), 1);
        }
    }
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_of_nested_pinned_folders_preserves_remaining_structure() {
    for ungroup_outer in [true, false] {
        let (mut w, f) = folder(2, true);
        let two_here = row_of(&w, &f.all[1], &site("two"));
        let inner = group_tabs(&mut w, vec![two_here], "Nested", false);
        assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&f.group));
        let inner_key = key_of(&w, &inner);
        let before = pages(&w, &f.pair());
        let (target_key, survivor_key) = if ungroup_outer {
            (&f.key, &inner_key)
        } else {
            (&inner_key, &f.key)
        };
        release_in(&mut w, &f.all[1], target_key, false);
        for win in &f.all {
            assert_eq!(group_in(&w, win, target_key), None);
            let g = &w.state.groups[&group_in(&w, win, survivor_key).unwrap()];
            assert!(g.pinned);
            if ungroup_outer {
                assert_eq!(g.parent_id, None);
                assert_eq!(pin_keys(&w, &g.tab_ids), [f.two.as_str()]);
                assert_eq!(rows_of(&w, win, f.one.as_str()).len(), 1);
            } else {
                assert_eq!(pin_keys(&w, &g.tab_ids), [f.one.as_str(), f.two.as_str()]);
            }
        }
        kept_pages(&w, &f.pair(), &before);
        check_invariants(&w.state);
    }
}

#[test]
fn shared_ungroup_keeps_the_split_once_in_the_window_it_was_ungrouped_from() {
    for from_mirror in [false, true] {
        let (mut w, f) = folder(3, true);
        split_group(&mut w, &f.all[1], &f.group);
        assert_eq!(w.state.splits.len(), f.all.len());
        let to = f.all[usize::from(!from_mirror)].clone();
        focus(&mut w, &to);
        let before = pages(&w, &f.pair());
        release_in(&mut w, &to, &f.key, false);
        let kept: Vec<_> = w.state.splits.values().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].window_id, to);
        assert_eq!(
            pin_keys(&w, &kept[0].tab_ids()),
            [f.one.as_str(), f.two.as_str()]
        );
        for win in &f.all {
            for id in f.pair() {
                assert_eq!(rows_of(&w, win, id.as_str()).len(), usize::from(*win == to));
            }
        }
        assert_eq!(pages(&w, &f.pair()), before);
        assert!(w.state.groups.values().all(|g| !g.pinned));
        check_invariants(&w.state);
    }
}

fn split_only_folder(extra: Option<&str>) -> (World, WindowId, WindowId, String) {
    let mut w = World::new();
    let a = window_at(&mut w, &site("one"), None);
    w.set_setting("shareTabsAcrossWindows", true);
    let b = window_at(&mut w, &site("two"), None);
    if let Some(extra) = extra {
        bg_tab(&mut w, &b, &site(extra));
    }
    let group = group_by_names(&mut w, &b, &["one", "two"], "");
    split_group(&mut w, &b, &group);
    assert_eq!(splits_in(&w, &a).len(), 1);
    let key = key_of(&w, &group);
    (w, a, b, key)
}

#[test]
fn shared_ungroup_of_a_split_folder_preserves_other_window_and_diverged_panes() {
    let (mut w, a, b, key) = split_only_folder(None);
    release_in(&mut w, &b, &key, false);
    assert!(w.state.windows.contains_key(&a) && splits_in(&w, &a).is_empty());
    let urls = w.urls(&a);
    assert!(!urls.is_empty() && urls.iter().all(|u| *u != site("one") && *u != site("two")));
    assert_eq!(splits_in(&w, &b).len(), 1);
    once_per_window_and_one_page(&w, &[a, b]);
    check_invariants(&w.state);

    let (mut w, a, b, key) = split_only_folder(Some("keep"));
    let away = split_pane_with(&w, &a, |t| t.url == site("one"));
    let home = split_pane_with(&w, &b, |t| t.url == site("one"));
    let later = format!("{}later", site("one"));
    tab_mut(&mut w, &home).page = TabPage::loaded_at(&site("one"));
    let away_t = tab_mut(&mut w, &away);
    away_t.url = later.clone();
    away_t.page = TabPage::loaded_at(&later);
    let closed = w.state.closed.clone();
    release_in(&mut w, &b, &key, false);
    assert!(w.state.tabs[&home].page.has_page());
    let away_now = &w.state.tabs[&away];
    assert!(away_now.page.has_page() && away_now.url == later);
    assert_ne!(away_now.pin_key(), w.state.tabs[&home].pin_key());
    assert_eq!(w.state.closed, closed);
    assert!(splits_in(&w, &a).is_empty() && splits_in(&w, &b).len() == 1);
    check_invariants(&w.state);
}

fn check_top_app_splits(orientations: &[Orientation], require_live_page: bool, unpinning: bool) {
    let mut w = World::new();
    let a = window_at(&mut w, &site("one"), None);
    for name in ["two", "app"] {
        bg_tab(&mut w, &a, &site(name));
    }
    w.set_setting("shareTabsAcrossWindows", true);
    let mut all = vec![a.clone()];
    all.extend((0..orientations.len()).map(|n| window_at(&mut w, &site(&format!("w{n}")), None)));
    let b = all[1].clone();
    let app_b = row_of(&w, &b, &site("app"));
    w.act(Action::PinTabs {
        tabs: vec![app_b],
        pin: Some(TabPin::TILE),
    });
    let group = group_by_names(&mut w, &b, &["one", "two"], "");
    for (idx, &orientation) in orientations.iter().enumerate() {
        let win = &all[idx + 1];
        focus(&mut w, win);
        let tabs = vec![row_of(&w, win, &site("app")), row_of(&w, win, &site("one"))];
        split_tabs(&mut w, tabs, orientation);
    }
    assert!(splits_in(&w, &a).is_empty() && w.state.splits.len() == orientations.len());
    let closed = w.state.closed.clone();
    let key = key_of(&w, &group);
    focus(&mut w, &a);
    release_in(&mut w, &a, &key, unpinning);
    for (idx, &orientation) in orientations.iter().enumerate() {
        let win = &all[idx + 1];
        let kept: Vec<_> = w
            .state
            .splits
            .values()
            .filter(|v| v.window_id == *win)
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].orientation, orientation);
        assert!(kept[0].tab_ids().iter().any(|id| {
            w.state.tabs[id].url == site("one")
                && (!require_live_page || w.state.tabs[id].page.has_page())
        }));
    }
    assert!(splits_in(&w, &a).is_empty());
    once_per_window_and_one_page(&w, &all);
    assert_eq!(w.state.closed, closed);
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_keeps_top_app_splits_made_in_one_or_two_other_windows() {
    for unpinning in [false, true] {
        check_top_app_splits(&[Orientation::Horizontal], true, unpinning);
        check_top_app_splits(
            &[Orientation::Horizontal, Orientation::Vertical],
            false,
            unpinning,
        );
    }
}

#[test]
fn a_redirected_page_moved_into_the_kept_split_navigates_at_its_committed_address() {
    let (mut w, f) = folder(2, true);
    let (a, b) = (f.all[0].clone(), f.all[1].clone());
    let redirected = format!("{}landed", site("one"));
    move_to(&mut w, &f.one, &redirected);
    assert_eq!(w.state.tabs[&f.one].window_id, a);
    assert!(w.state.tabs[&f.one].page.has_page());
    assert_ne!(
        w.state.tabs[&f.one].page.navigation(),
        Some(redirected.as_str())
    );
    let group_b = group_in(&w, &b, &f.key).unwrap();
    split_group(&mut w, &b, &group_b);
    release_in(&mut w, &b, &f.key, false);
    let pane = split_pane_with(&w, &b, |t| t.pin_key() == f.one.as_str());
    let moved = &w.state.tabs[&pane];
    assert!(moved.page.has_page() && moved.url == redirected);
    assert_eq!(moved.page.navigation(), Some(redirected.as_str()));
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_keeps_pending_restores_across_windows_and_regular_family_tabs() {
    let (mut w, f) = folder(3, true);
    let in_a = rows_of(&w, &f.all[0], f.one.as_str())[0].clone();
    let in_c = rows_of(&w, &f.all[2], f.one.as_str())[0].clone();
    move_to(&mut w, &in_a, &site("elsewhere"));
    tab_mut(&mut w, &in_a).page = asleep_with("restore:old-a");
    tab_mut(&mut w, &in_c).page = asleep_with("restore:old-c");
    release_in(&mut w, &f.all[1], &f.key, false);
    let held_a = find_wake(&w, "restore:old-a").unwrap();
    let held_c = find_wake(&w, "restore:old-c").unwrap();
    assert_eq!(held_a.url, site("elsewhere"));
    assert_eq!(held_c.url, site("one"));
    assert_ne!(held_a.pin_key(), held_c.pin_key());
    check_invariants(&w.state);

    let mut w = World::new();
    let a = window_at(&mut w, &site("one"), None);
    let two = bg_tab(&mut w, &a, &site("two"));
    w.set_setting("shareTabsAcrossWindows", true);
    let b = window_at(&mut w, &site("b"), None);
    let first = row_of(&w, &a, &site("one"));
    let group = group_tabs(&mut w, vec![first, two], "", true);
    let member_key = w.state.tabs[&w.state.groups[&group].tab_ids[0]]
        .pin_key()
        .to_owned();
    let extra = bg_tab(&mut w, &b, &site("one"));
    let t = tab_mut(&mut w, &extra);
    t.pin_key = Some(member_key);
    t.page = asleep_with("restore:old-b");
    let key = key_of(&w, &group);
    release_in(&mut w, &b, &key, false);
    assert!(find_wake(&w, "restore:old-b").is_some());
    assert!(w.state.groups.values().all(|g| !g.pinned));
    check_invariants(&w.state);
}

#[test]
fn unshared_or_single_window_folder_ungroup_counts_nothing() {
    let (mut w, f) = folder(2, false);
    let b = f.all[1].clone();
    assert!(release_in(&mut w, &b, &f.key, false).counts.is_empty());
    for url in [site("one"), site("two")] {
        let copies: Vec<TabId> = w
            .order(&b)
            .into_iter()
            .filter(|id| w.state.tabs[id].url == url)
            .collect();
        assert_eq!(copies.len(), 1);
        assert!(!w.state.in_pinned_container(copies[0].as_str()));
    }
    check_invariants(&w.state);

    let mut w = World::new();
    let a = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let tabs = vec![w.open_tab(&a, &site("one")), w.open_tab(&a, &site("two"))];
    let group = group_tabs(&mut w, tabs, "", true);
    assert!(w.act(Action::Ungroup { group }).counts.is_empty());
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let seed = self.0;
        let mut t = (seed ^ (seed >> 15)).wrapping_mul(1 | seed);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
    fn pick<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())].clone()
    }
}

fn generated_layout(seed: u32) -> (World, GroupId, String, Option<WindowId>) {
    let mut r = Rng(seed);
    let mut w = World::new();
    let n = 2 + r.below(2);
    let all: Vec<WindowId> = (0..n)
        .map(|i| window_at(&mut w, &site(&format!("w{i}")), None))
        .collect();
    for i in 0..3 {
        bg_tab(&mut w, &all[0], &site(&format!("t{i}")));
    }
    if r.next() < 0.3 {
        let other = w
            .act(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        let win = window_at(&mut w, &site("p0"), Some(other.clone()));
        bg_tab(&mut w, &win, &site("p1"));
        if r.next() < 0.5 {
            let window = r.pick(&all);
            w.act(Action::SwitchProfile {
                window,
                profile: other,
            });
        }
    }
    w.set_setting("shareTabsAcrossWindows", true);
    let here = r.pick(&all);
    let take = 2 + r.below(2);
    let members: Vec<TabId> = w
        .state
        .view_tabs(here.as_str(), None)
        .iter()
        .filter(|t| !w.state.in_pinned_container(t.id.as_str()))
        .map(|t| t.id.clone())
        .take(take)
        .collect();
    focus(&mut w, &here);
    let group = group_tabs(&mut w, members, "", true);
    let key = key_of(&w, &group);
    let split = if r.next() < 0.6 {
        let target = r.pick(&all);
        focus(&mut w, &target);
        let copy = group_in(&w, &target, &key)
            .filter(|g| w.state.groups[g].pinned)
            .unwrap_or_else(|| group.clone());
        let tabs: Vec<TabId> = w.state.groups[&copy]
            .tab_ids
            .iter()
            .take(2)
            .cloned()
            .collect();
        let window = w.state.tabs[&tabs[0]].window_id.clone();
        split_tabs(&mut w, tabs, Orientation::Horizontal);
        Some(window)
    } else {
        None
    };
    for g in pinned_copies(&w, &key) {
        for id in w.state.groups[&g].tab_ids.clone() {
            let roll = r.next();
            let url = w.state.tabs[&id].url.clone();
            let token = format!("restore:old-{id}");
            if roll < 0.25 {
                tab_mut(&mut w, &id).page = TabPage::loaded_at(&url);
            } else if roll < 0.4 {
                tab_mut(&mut w, &id).page = asleep_with(&token);
            } else if roll < 0.5 {
                tab_mut(&mut w, &id).page = TabPage {
                    wake: Some(token),
                    nav: Some(url),
                    ..TabPage::ADOPTED
                };
            }
            w.state.refresh_frozen_count();
            if r.next() < 0.15 {
                let to = site(&format!("moved{}", r.below(9)));
                if w.state.tabs.contains_key(&id) {
                    move_to(&mut w, &id, &to);
                }
            }
        }
    }
    if r.next() < 0.35 {
        let g = r.pick(&pinned_copies(&w, &key));
        let member = w.state.tabs[&r.pick(&w.state.groups[&g].tab_ids.clone())].clone();
        let window = r.pick(&all);
        let extra = bg_tab(&mut w, &window, &member.url);
        let t = tab_mut(&mut w, &extra);
        t.pin_key = Some(member.pin_key().to_owned());
        if r.next() < 0.5 {
            t.page = asleep_with(&format!("restore:old-{extra}"));
        }
    }
    if r.next() < 0.5 {
        focus(&mut w, &r.pick(&all));
    }
    let from = r.pick(&pinned_copies(&w, &key));
    (w, from, key, split)
}

fn owns(t: &Tab) -> bool {
    t.page.has_page() || t.page.wake.is_some()
}

fn family(t: &Tab) -> String {
    format!("{} {}", t.profile_id, t.pin_key())
}

fn owners_kept(w: &World, owners: &[Arc<Tab>], family_of: &HashMap<TabId, String>, at: &str) {
    let held: HashSet<&str> = w
        .state
        .tabs
        .values()
        .filter_map(|t| t.page.wake.as_deref())
        .collect();
    for o in owners {
        let kept = match o.page.wake.as_deref() {
            Some(token) => held.contains(token),
            None => w.state.tabs.get(&o.id).is_some_and(|t| {
                let shares = holder_of_page(Some(t))
                    .and_then(|h| w.state.tabs.get(h))
                    .is_some_and(|h| {
                        h.id != t.id
                            && family_of.get(&h.id) == Some(&family(o))
                            && h.url == t.url
                            && owns(h)
                    });
                t.page.has_page() || shares
            }),
        };
        assert!(kept, "{at}: {} keeps its own page or restore", o.id);
    }
}

fn check_generated_seed(seed: u32, unpinning: bool) {
    let (mut w, from, key, split) = generated_layout(seed);
    let before = w.state.clone();
    let owners: Vec<Arc<Tab>> = before.tabs.values().filter(|t| owns(t)).cloned().collect();
    let mut families: HashMap<String, HashSet<String>> = HashMap::new();
    let mut family_of = HashMap::new();
    for t in before.tabs.values() {
        let f = family(t);
        families.entry(f.clone()).or_default().insert(t.url.clone());
        family_of.insert(t.id.clone(), f);
    }
    let from_window = w.state.groups[&from].window_id.clone();
    release_group(&mut w, from, unpinning);
    let at = format!("seed {seed} unpin={unpinning}");
    assert_eq!(w.state.closed, before.closed, "{at}");
    owners_kept(&w, &owners, &family_of, &at);
    for t in w.state.tabs.values() {
        if let Some(f) = family_of.get(&t.id) {
            assert!(families[f].contains(&t.url), "{at}: {}", t.id);
        }
        if let Some(was) = before.tabs.get(&t.id)
            && (owns(was) || matches!(was.page.kind, PageKind::Frozen { .. }))
        {
            assert_eq!(t.url, was.url, "{at}: {}", t.id);
        }
    }
    assert!(pinned_copies(&w, &key).is_empty(), "{at}");
    if split.is_some() {
        assert!(
            w.state.splits.values().any(|v| v.window_id == from_window),
            "{at}"
        );
        assert!(
            w.state.splits.values().all(|v| v.window_id == from_window),
            "{at}"
        );
    }
    let splits: Vec<_> = w.state.splits.keys().cloned().collect();
    for split in splits {
        w.act(Action::Unsplit { split });
    }
    owners_kept(&w, &owners, &family_of, &format!("{at}, unsplit"));
    check_invariants(&w.state);
}

#[test]
fn across_200_generated_layouts_shared_ungroup_and_unpin_keep_every_owner() {
    for unpinning in [false, true] {
        for seed in 1..=200 {
            check_generated_seed(seed, unpinning);
        }
    }
}
