use std::time::Duration;

use ardia_state::TabId;
use ardia_telemetry::counts::count;

use super::with_book;
use crate::coordinator::AppCoordinator;
use crate::webkit::services;

const CHECK_AFTER: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct BackgroundPlay {
    due: Option<u64>,
    checked: bool,
    issued: u64,
}

impl BackgroundPlay {
    fn observe(&mut self, hidden: bool, playing: bool) -> Option<u64> {
        if !playing {
            self.end();
            return None;
        }
        if !hidden {
            self.due = None;
            return None;
        }
        if self.checked || self.due.is_some() {
            return None;
        }
        self.issued += 1;
        self.due = Some(self.issued);
        self.due
    }

    pub(super) fn end(&mut self) {
        self.due = None;
        self.checked = false;
    }
}

impl AppCoordinator {
    pub(super) fn webkit_watch_background_play(&self, tab: &TabId, hidden: bool) {
        let due = with_book(|book| {
            let media = book.tabs.get_mut(tab)?;
            media
                .background_play
                .observe(hidden, !media.playing.is_empty())
        });
        let Some(due) = due else {
            return;
        };
        let tab = tab.clone();
        services::later(self, CHECK_AFTER, move |c| {
            c.webkit_check_background_play(
                &tab,
                due,
                crate::webkit::page::has_active_now_playing_session,
            );
        });
    }

    fn webkit_check_background_play(
        &self,
        tab: &TabId,
        due: u64,
        has_session: impl FnOnce(&TabId) -> Option<bool>,
    ) {
        let still_due = with_book(|book| {
            book.tabs.get_mut(tab).is_some_and(|media| {
                if media.background_play.due != Some(due) {
                    return false;
                }
                media.background_play.due = None;
                !media.playing.is_empty() && !media.rule.active_or_opening()
            })
        });
        if !still_due {
            return;
        }
        let Some(has_session) = has_session(tab) else {
            return;
        };
        with_book(|book| {
            if let Some(media) = book.tabs.get_mut(tab) {
                media.background_play.checked = true;
            }
        });
        count("webkit_background_play_checked");
        if !has_session {
            count("webkit_background_play_without_now_playing");
        }
        if self.chromium_media_beside(tab) {
            count("webkit_background_play_beside_chromium_media");
        }
    }

    fn chromium_media_beside(&self, tab: &TabId) -> bool {
        let others: Vec<TabId> = self
            .bridge
            .lock()
            .media
            .book
            .sessions
            .keys()
            .filter(|other| *other != tab)
            .cloned()
            .collect();
        others
            .iter()
            .any(|other| !crate::webkit::page::has(other) && self.media_tab_is_live(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserState, BrowserStore};
    use serde_json::{Value, json};

    use crate::webkit::services::PageMessage;

    fn two_tabs(launch: &str) -> (Arc<AppCoordinator>, TabId, TabId) {
        let state = BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        );
        let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(launch)));
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://music.example.test/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let active = |store: &BrowserStore| {
            let snapshot = store.snapshot();
            snapshot.active_tab(window.as_str()).unwrap().id.clone()
        };
        let music = active(&store);
        store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some("https://video.example.test/".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        let video = active(&store);
        assert_ne!(music, video);
        let cfg = crate::CoordinatorConfig {
            scratch: true,
            ..Default::default()
        };
        let app = AppCoordinator::new(store, Arc::new(ardia_engine::MockBrowserEngine::new()), cfg);
        (app, music, video)
    }

    fn playing(app: &AppCoordinator, tab: &TabId, playing: bool) {
        app.webkit_media_message(
            tab,
            &PageMessage {
                kind: "media".into(),
                data: json!({"playing": playing, "hasVideo": false}),
                frame: "main".into(),
                main_frame: true,
                origin: Some("https://music.example.test".into()),
                autofill: false,
                page_url: Some("https://music.example.test/".into()),
            },
        );
    }

    fn paused_chromium_video(app: &AppCoordinator, tab: &TabId) {
        app.media_page_message(
            tab,
            &ardia_engine::PageMessage {
                kind: "nowPlaying".into(),
                json: json!({"title": "Clip", "playbackState": "paused"}).to_string(),
                frame_id: "main".into(),
                main_frame: true,
                origin: Some("https://video.example.test".into()),
            },
        );
        assert!(app.bridge.lock().media.book.sessions.contains_key(tab));
    }

    fn due(tab: &TabId) -> Option<u64> {
        with_book(|book| {
            book.tabs
                .get(tab)
                .and_then(|media| media.background_play.due)
        })
    }

    fn counted() -> [u64; 3] {
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        [
            "webkit_background_play_checked",
            "webkit_background_play_without_now_playing",
            "webkit_background_play_beside_chromium_media",
        ]
        .map(|field| counts.get(field).and_then(Value::as_u64).unwrap_or(0))
    }

    #[test]
    fn a_hidden_playing_tab_without_a_now_playing_session_is_counted_once_per_playback() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let (app, music, video) = two_tabs("background-play-once");
        paused_chromium_video(&app, &video);
        playing(&app, &music, true);
        counted();

        app.webkit_watch_background_play(&music, true);
        let first = due(&music).expect("a check is due");
        app.webkit_watch_background_play(&music, true);
        assert_eq!(due(&music), Some(first));
        app.webkit_check_background_play(&music, first, |_| Some(false));
        assert_eq!(counted(), [1, 1, 1]);

        app.webkit_watch_background_play(&music, false);
        app.webkit_watch_background_play(&music, true);
        assert_eq!(due(&music), None);

        playing(&app, &music, false);
        app.webkit_watch_background_play(&music, true);
        assert_eq!(due(&music), None);
        playing(&app, &music, true);
        app.webkit_watch_background_play(&music, true);
        let second = due(&music).expect("a new playback is checked");
        app.webkit_check_background_play(&music, second, |_| Some(true));
        assert_eq!(counted(), [1, 0, 1]);

        app.webkit_media_closed(&music);
    }

    #[test]
    fn a_tab_shown_or_paused_before_the_check_or_without_an_answer_counts_nothing() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let (app, music, _) = two_tabs("background-play-nothing");
        playing(&app, &music, true);
        counted();

        app.webkit_watch_background_play(&music, true);
        let shown_again = due(&music).expect("a check is due");
        app.webkit_watch_background_play(&music, false);
        app.webkit_check_background_play(&music, shown_again, |_| Some(false));

        app.webkit_watch_background_play(&music, true);
        let paused = due(&music).expect("a check is due");
        assert_ne!(paused, shown_again);
        app.webkit_check_background_play(&music, shown_again, |_| Some(false));
        playing(&app, &music, false);
        app.webkit_check_background_play(&music, paused, |_| Some(false));

        playing(&app, &music, true);
        app.webkit_watch_background_play(&music, true);
        let unanswered = due(&music).expect("a check is due");
        app.webkit_check_background_play(&music, unanswered, |_| None);
        assert_eq!(counted(), [0, 0, 0]);

        app.webkit_watch_background_play(&music, true);
        let alone = due(&music).expect("an unanswered check is due again");
        app.webkit_check_background_play(&music, alone, |_| Some(false));
        assert_eq!(counted(), [1, 1, 0]);

        app.webkit_media_closed(&music);
    }
}
