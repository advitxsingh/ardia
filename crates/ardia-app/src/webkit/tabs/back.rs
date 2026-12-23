use std::sync::Arc;

use ardia_state::actions::PageUpdate;
use ardia_state::engines::{
    self, can_switch_engine, chosen_engine, mode_engine_for, needs_chromium, site_of,
};
use ardia_state::history::same_entry;
use ardia_state::model::PageEngine;
use ardia_state::{Action, ProfileId, TabId};

use crate::coordinator::AppCoordinator;
use crate::webkit::page::{self, OpeningHistory};

pub(super) struct WebKitBack {
    older: usize,
    kept: Vec<(PageEngine, String)>,
}

impl super::WebKitBook {
    pub(super) fn retain_pages_before(&mut self, open: impl Fn(&TabId) -> bool) {
        self.engine_back.retain(|tab, _| open(tab));
        self.webkit_back.retain(|tab, _| open(tab));
    }
}

fn reopens(url: &str) -> bool {
    can_switch_engine(url) || needs_chromium(url)
}

impl AppCoordinator {
    fn show_back(&self, tab: &TabId, on: bool) {
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                can_go_back: Some(on),
                ..PageUpdate::default()
            },
        });
    }

    pub(super) fn pages_before(&self, tab: &TabId, from: PageEngine) -> Vec<(PageEngine, String)> {
        match from {
            PageEngine::Chromium => self.chromium_pages_before(tab),
            PageEngine::Webkit => self.webkit_pages_before(tab, page::pages_before(tab)),
        }
    }

    fn webkit_pages_before(&self, tab: &TabId, urls: Vec<String>) -> Vec<(PageEngine, String)> {
        let before: Vec<_> = urls
            .into_iter()
            .filter(|url| reopens(url))
            .map(|url| (PageEngine::Webkit, url))
            .collect();
        if !before.is_empty() {
            let mut bridge = self.bridge.lock();
            let mut kept = bridge
                .webkit
                .engine_back
                .get(tab)
                .cloned()
                .unwrap_or_default();
            let older = kept.len();
            kept.extend(before.iter().cloned());
            bridge
                .webkit
                .webkit_back
                .insert(tab.clone(), WebKitBack { older, kept });
        }
        before
    }

    pub(super) fn opening_history(&self, tab: &TabId) -> OpeningHistory {
        let bridge = self.bridge.lock();
        match bridge.webkit.webkit_back.get(tab) {
            Some(back) if bridge.webkit.engine_back.get(tab) != Some(&back.kept) => {
                OpeningHistory::Fresh
            }
            _ => OpeningHistory::Saved,
        }
    }

    pub(super) fn webkit_restored_its_pages(&self, tab: &TabId) {
        let mut bridge = self.bridge.lock();
        let Some(back) = bridge.webkit.webkit_back.remove(tab) else {
            return;
        };
        bridge.webkit.real_can_go_back.insert(tab.clone(), true);
        if back.older == 0 {
            bridge.webkit.engine_back.remove(tab);
        } else if let Some(pages) = bridge.webkit.engine_back.get_mut(tab) {
            pages.truncate(back.older);
        }
    }

    pub(super) fn forget_all_pages_before(&self) {
        let mut bridge = self.bridge.lock();
        bridge.webkit.engine_back.clear();
        bridge.webkit.webkit_back.clear();
    }

    fn chromium_pages_before(&self, tab: &TabId) -> Vec<(PageEngine, String)> {
        let entries = self
            .engine_tab(tab)
            .and_then(|page| self.engine()?.navigation_entries(page).ok())
            .unwrap_or_default();
        let Some(shown) = entries.iter().position(|entry| entry.last_committed) else {
            return Vec::new();
        };
        entries
            .into_iter()
            .take(shown)
            .filter(|entry| reopens(&entry.url))
            .map(|entry| (PageEngine::Chromium, entry.url))
            .collect()
    }

    pub(super) fn keep_pages_before(&self, tab: &TabId, before: Vec<(PageEngine, String)>) {
        if before.is_empty() {
            return;
        }
        {
            let mut bridge = self.bridge.lock();
            bridge.webkit.real_can_go_back.remove(tab);
            bridge
                .webkit
                .engine_back
                .entry(tab.clone())
                .or_default()
                .extend(before);
        }
        self.show_back(tab, true);
    }

    pub(crate) fn engine_back_of(&self, tab: &TabId) -> Option<(PageEngine, String)> {
        self.bridge
            .lock()
            .webkit
            .engine_back
            .get(tab)?
            .last()
            .cloned()
    }

    fn forget_last_page_before(&self, tab: &TabId) {
        let mut bridge = self.bridge.lock();
        if let Some(pages) = bridge.webkit.engine_back.get_mut(tab) {
            pages.pop();
            if pages.is_empty() {
                bridge.webkit.engine_back.remove(tab);
            }
        }
    }

    pub(crate) fn forget_pages_deleted_by(&self, action: &Action) {
        match action {
            Action::RemoveHistory { profile, url } => {
                self.forget_pages_before(profile, |page| same_entry(page, url));
            }
            Action::RemoveHistoryPages { profile, urls } => {
                self.forget_pages_before(profile, |page| {
                    urls.iter().any(|url| same_entry(page, url))
                });
            }
            Action::ClearHistory { profile, .. } => self.forget_pages_before(profile, |_| true),
            _ => {}
        }
    }

    pub(crate) fn forget_pages_before(&self, profile: &ProfileId, deleted: impl Fn(&str) -> bool) {
        let state = self.store().snapshot();
        let cleared = state.engine_profile(profile);
        let mut emptied = Vec::new();
        {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.webkit;
            book.engine_back.retain(|tab, pages| {
                let same_history = state
                    .tab(tab.as_str())
                    .is_some_and(|listed| state.engine_profile(&listed.profile_id) == cleared);
                if !same_history {
                    return true;
                }
                pages.retain(|(_, url)| !deleted(url));
                if pages.is_empty() {
                    let own_history = book.real_can_go_back.get(tab).copied().unwrap_or(false);
                    emptied.push((tab.clone(), own_history));
                }
                !pages.is_empty()
            });
        }
        for (tab, own_history) in emptied {
            self.show_back(&tab, own_history);
        }
    }

    pub(crate) fn adjust_page_update(&self, tab: &TabId, update: &mut PageUpdate) {
        crate::webkit::swap::hold(tab, update);
        if let Some(real) = update.can_go_back {
            let mut bridge = self.bridge.lock();
            bridge.webkit.real_can_go_back.insert(tab.clone(), real);
            if !real && bridge.webkit.engine_back.contains_key(tab) {
                update.can_go_back = Some(true);
            }
        }
    }

    pub(crate) fn go_back_across_engines(&self, tab: &TabId) -> bool {
        let Some(kept) = self.engine_back_of(tab) else {
            return false;
        };
        let (kept_engine, url) = kept.clone();
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if self
            .bridge
            .lock()
            .webkit
            .real_can_go_back
            .get(tab)
            .copied()
            .unwrap_or(false)
        {
            return false;
        }
        let site = site_of(&url);
        let same_site = site.is_some() && site == site_of(engines::current_url(listed));
        let engine = chosen_engine(&state.settings, &url)
            .filter(|_| same_site)
            .unwrap_or(kept_engine);
        let forced = mode_engine_for(&state, listed, &url);
        if forced.is_some_and(|forced| forced != engine) {
            self.bridge.lock().webkit.engine_back.remove(tab);
            return false;
        }
        let Some(me) = self.weak().upgrade() else {
            return false;
        };
        let from = engines::current_url(listed).to_owned();
        let navigation = listed.live.navigation.clone();
        let window = listed.window_id.clone();
        let asks = state.settings.engine_switch_asks_about_unsaved_work;
        let unsaved = asks.then(|| self.has_unsaved_work(tab));
        let tab = tab.clone();
        self.spawn(async move {
            let still = |me: &Arc<Self>| {
                let state = me.store().snapshot();
                state.tab(tab.as_str()).is_some_and(|now| {
                    engines::current_url(now) == from && now.live.navigation == navigation
                }) && me.engine_back_of(&tab).as_ref() == Some(&kept)
            };
            if let Some(unsaved) = unsaved
                && unsaved.await
            {
                if !still(&me) {
                    return;
                }
                let (title, message, confirm) = confirm_for_back(engine);
                if !me
                    .ask_confirm(Some(window), title, message, confirm)
                    .await
                    .unwrap_or(false)
                {
                    return;
                }
            }
            if !still(&me) {
                return;
            }
            let held = me.hold_page_for_swap(&tab, engine, &url, false).await;
            if !still(&me) {
                me.drop_swap(&tab, held);
                return;
            }
            me.forget_last_page_before(&tab);
            me.dispatch_quietly(Action::SetEngine {
                tab: tab.clone(),
                engine: Some(engine),
            });
            me.drop_live_page(&tab);
            me.dispatch_quietly(Action::Navigate {
                tab: tab.clone(),
                input: url.clone(),
            });
            if held.is_some() {
                me.watch_first_paint(&tab);
            }
            me.show_back(&tab, me.engine_back_of(&tab).is_some());
            me.mark_dirty();
        });
        true
    }
}

pub fn confirm_for_back(engine: PageEngine) -> (String, String, String) {
    (
        "Go back to the previous page?".to_owned(),
        format!(
            "It opens in {}, so changes you made on this page may not be saved.",
            engines::engine_name(engine)
        ),
        "Go Back".to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{BrowserState, BrowserStore};

    #[test]
    fn pages_webkit_restores_itself_are_kept_once() {
        let session = SessionData::fresh(LoadOptions::default());
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            IdGen::with_launch("back"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let tab = TabId::new("moved");
        let first = (PageEngine::Chromium, "https://first.example/".to_owned());
        let visited = ["https://a.example/", "https://b.example/"].map(str::to_owned);
        let leave_webkit = || {
            let before = app.webkit_pages_before(&tab, visited.to_vec());
            app.keep_pages_before(&tab, before);
        };
        let kept = || app.bridge.lock().webkit.engine_back.get(&tab).cloned();

        app.keep_pages_before(&tab, vec![first.clone()]);
        leave_webkit();
        assert_eq!(kept().unwrap().len(), 3);
        assert_eq!(app.opening_history(&tab), OpeningHistory::Saved);
        app.webkit_restored_its_pages(&tab);
        assert_eq!(kept(), Some(vec![first]), "WebKit has the others itself");

        leave_webkit();
        app.forget_last_page_before(&tab);
        assert_eq!(
            app.opening_history(&tab),
            OpeningHistory::Fresh,
            "Back already took one of WebKit's pages"
        );

        leave_webkit();
        let later = (PageEngine::Chromium, "https://later.example/".to_owned());
        app.keep_pages_before(&tab, vec![later.clone()]);
        assert_eq!(
            app.opening_history(&tab),
            OpeningHistory::Fresh,
            "a page visited in Chromium since comes before WebKit's own"
        );
        assert_eq!(app.engine_back_of(&tab), Some(later));

        app.forget_all_pages_before();
        assert_eq!(app.opening_history(&tab), OpeningHistory::Saved);
        leave_webkit();
        app.webkit_restored_its_pages(&tab);
        assert_eq!(kept(), None);
    }
}
