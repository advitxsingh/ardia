use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, GroupPatch, NewTab, Outcome, PageUpdate};
use ardia_state::model::{Orientation, PageKind, TabPage, TabPin};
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

fn browse_in(w: &mut World, id: &TabId, url: &str) -> TabId {
    let tab = &w.state.tabs[id];
    let window = tab.window_id.clone();
    let active = w.state.active_tab(window.as_str());
    if !tab.page.has_page() || active.is_none_or(|t| t.id != *id) {
        w.act(Action::ActivateTab { tab: id.clone() });
    }
    let shown = w.active(&window);
    move_to(w, &shown, url);
    shown
}

fn leave_asleep(w: &mut World, id: &TabId) {
    let window = w.state.tabs[id].window_id.clone();
    w.open_tab(&window, &site("rest"));
    w.act(Action::SleepTabs {
        tabs: vec![id.clone()],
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

type Visit = (usize, &'static str);

#[test]
fn shared_ungroup_and_unpin_keep_each_address_a_window_left_asleep() {
    let cases: [(&[Visit], bool, usize); 5] = [
        (&[(0, "first"), (1, "second")], false, 0),
        (&[(0, "first"), (1, "second")], false, 1),
        (&[(0, "first"), (1, "second")], true, 2),
        (&[(0, "first")], true, 1),
        (&[(0, "first"), (1, "first"), (2, "second")], false, 2),
    ];
    for (visits, last_sleeps, home) in cases {
        let mut expected: Vec<String> = visits.iter().map(|(_, name)| site(name)).collect();
        expected.sort();
        expected.dedup();
        for release in ["ungroup", "unpin", "move out"] {
            let at = format!("{visits:?}, last sleeps={last_sleeps}, {release} in {home}");
            let mut w = World::new();
            w.set_setting("shareTabsAcrossWindows", true);
            let first = w.open();
            let tab = w.open_tab(&first, &site("home"));
            let folder = group_tabs(&mut w, vec![tab.clone()], "Folder", true);
            let key = key_of(&w, &folder);
            let all = [first, w.open(), w.open()];
            for (n, (window, name)) in visits.iter().enumerate() {
                let copy = pinned_rows(&w, &all[*window], tab.as_str()).remove(0);
                let shown = browse_in(&mut w, &copy, &site(name));
                if last_sleeps || n + 1 < visits.len() {
                    leave_asleep(&mut w, &shown);
                }
            }
            let closed = w.state.closed.clone();
            let group = group_in(&w, &all[home], &key).unwrap();
            if release == "move out" {
                w.act(Action::MoveGroup {
                    group,
                    before: None,
                    pinned: false,
                    parent: None,
                });
            } else {
                release_group(&mut w, group, release == "unpin");
            }
            for window in &all {
                let mut open = w.urls(window);
                open.retain(|url| ["home", "first", "second"].iter().any(|n| *url == site(n)));
                open.sort();
                assert_eq!(open, expected, "{at}: {window}");
            }
            assert!(pinned_copies(&w, &key).is_empty(), "{at}");
            assert_eq!(w.state.closed, closed, "{at}");
            check_invariants(&w.state);
        }
    }
}

fn shows_in_every_window(w: &World, windows: &[WindowId], names: &[&str], at: &str) {
    let named = ["home", "first", "second", "third"].map(site);
    let expected: Vec<String> = names.iter().map(|name| site(name)).collect();
    for window in windows {
        let mut open = w.urls(window);
        open.retain(|url| named.contains(url));
        open.sort();
        assert_eq!(open, expected, "{at}: {window}");
    }
    check_invariants(&w.state);
}

#[test]
fn a_folder_page_opened_without_a_click_stays_when_its_shared_folder_is_let_go() {
    let start = |pinned_first: bool, page: &str| {
        let mut w = World::new();
        w.set_setting("shareTabsAcrossWindows", true);
        let one = w.open();
        let tab = w.open_tab(&one, &site("home"));
        if !pinned_first {
            move_to(&mut w, &tab, &site(page));
        }
        group_tabs(&mut w, vec![tab.clone()], "Folder", true);
        if pinned_first {
            move_to(&mut w, &tab, &site(page));
        }
        let two = w.open();
        (w, [one, two], tab)
    };
    let copy_in = |w: &World, window: &WindowId, tab: &TabId| {
        pinned_rows(w, window, w.state.tabs[tab].pin_key()).remove(0)
    };
    let let_go = |w: &mut World, tab: &TabId, unpinning: bool| {
        let group = w.state.group_of(tab.as_str()).unwrap().id.clone();
        release_group(w, group, unpinning);
    };
    let pin_again = |w: &mut World, tab: &TabId| {
        let Some(group) = w.state.group_of(tab.as_str()).map(|g| g.id.clone()) else {
            group_tabs(w, vec![tab.clone()], "Again", true);
            return;
        };
        let patch = GroupPatch {
            pinned: Some(true),
            ..GroupPatch::default()
        };
        w.act(Action::UpdateGroup { group, patch });
    };
    for (unpinning, variant) in [(false, false), (false, true), (true, false), (true, true)] {
        let at = format!("unpin={unpinning}, pinned before browsing={variant}");
        let (mut w, all, tab) = start(variant, "first");
        leave_asleep(&mut w, &tab);
        let copy = copy_in(&w, &all[1], &tab);
        browse_in(&mut w, &copy, &site("second"));
        let_go(&mut w, &tab, unpinning);
        shows_in_every_window(&w, &all, &["first", "second"], &at);
        pin_again(&mut w, &tab);
        let copy = copy_in(&w, &all[1], &tab);
        browse_in(&mut w, &copy, &site("third"));
        let_go(&mut w, &tab, unpinning);
        shows_in_every_window(&w, &all, &["first", "second", "third"], &at);

        let at = format!("unpin={unpinning}, woken copy browsed={variant}");
        let (mut w, all, tab) = start(true, "home");
        let copy = copy_in(&w, &all[1], &tab);
        w.act(Action::ActivateTab { tab: copy.clone() });
        assert_eq!(w.active(&all[0]), copy, "{at}");
        leave_asleep(&mut w, &tab);
        assert!(w.state.tabs[&copy].page.has_page(), "{at}");
        if variant {
            move_to(&mut w, &copy, &site("first"));
        }
        leave_asleep(&mut w, &copy);
        browse_in(&mut w, &tab, &site("second"));
        let_go(&mut w, &tab, unpinning);
        let left = if variant { "first" } else { "home" };
        let mut expected = [left, "second"];
        expected.sort_unstable();
        shows_in_every_window(&w, &all, &expected, &at);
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

#[test]
fn shared_ungroup_of_a_split_folder_keeps_the_pane_another_window_left_asleep() {
    for unpinning in [false, true] {
        let (mut w, a, b, key) = split_only_folder(Some("keep"));
        let away = split_pane_with(&w, &a, |t| t.url == site("one"));
        let home = split_pane_with(&w, &b, |t| t.url == site("one"));
        browse_in(&mut w, &away, &site("first"));
        leave_asleep(&mut w, &away);
        browse_in(&mut w, &home, &site("second"));
        assert!(!owns(&w.state.tabs[&away]));
        let closed = w.state.closed.clone();
        release_in(&mut w, &b, &key, unpinning);
        for win in [&a, &b] {
            let urls = w.urls(win);
            assert!(urls.contains(&site("first")), "unpin={unpinning}: {urls:?}");
        }
        assert!(w.urls(&b).contains(&site("second")));
        assert!(splits_in(&w, &a).is_empty() && splits_in(&w, &b).len() == 1);
        assert_eq!(w.state.closed, closed);
        check_invariants(&w.state);
    }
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

fn leave_copies_asleep(w: &mut World, key: &str, seed: u32) -> Vec<(TabId, String)> {
    let mut r = Rng(!seed);
    let mut left = Vec::new();
    let copies: Vec<TabId> = pinned_copies(w, key)
        .iter()
        .flat_map(|g| w.state.groups[g].tab_ids.clone())
        .collect();
    for id in copies {
        if r.next() < 0.5 && w.state.tabs.contains_key(&id) {
            let page = format!("{}/{}", w.state.tabs[&id].pin_key(), r.below(3));
            let url = format!("{}{page}", site("slept"));
            let shown = browse_in(w, &id, &url);
            leave_asleep(w, &shown);
            left.push((shown, url));
        }
    }
    left.retain(|(id, url)| w.state.tabs.get(id).is_some_and(|t| t.url == *url));
    left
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

fn check_generated_seed(seed: u32, unpinning: bool, left_asleep: bool) {
    let (mut w, from, key, split) = generated_layout(seed);
    let left = if left_asleep {
        leave_copies_asleep(&mut w, &key, seed)
    } else {
        Vec::new()
    };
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
    let at = format!("seed {seed} unpin={unpinning} left asleep={left_asleep}");
    for (_, url) in &left {
        let open = w.state.tabs.values().any(|t| t.url == *url);
        let listed = w.state.closed.snapshots().any(|t| t.url == *url);
        assert!(open || listed, "{at}: {url} is gone");
    }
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
            check_generated_seed(seed, unpinning, false);
            check_generated_seed(seed, unpinning, true);
        }
    }
}
