use std::sync::Arc;
use std::time::Duration;

use ardia_ui::sync_api::{PhraseProblem, SyncAction, SyncAnswer};

use super::host::SyncHost;
use super::{SyncEngine, owner_check, recovery_kit};

pub const PANEL_WAIT: Duration = Duration::from_secs(3600);
pub const CHOOSE_PROMPT: &str = "Use Folder";
pub const CHOOSE_MESSAGE: &str = "Choose a folder that syncs between your Macs, like one in iCloud Drive or Dropbox, or on a NAS or USB drive.";
pub const CLOUD_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preferences.AppleIDPrefPane";
pub const CONCEALED_TYPE: &str = "org.nspasteboard.ConcealedType";

fn image(png: Option<Vec<u8>>) -> SyncAnswer {
    SyncAnswer::Image(
        png.map(|bytes| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))),
    )
}

fn disclose<T>(
    context: &ActionContext,
    reveal: impl FnOnce(Vec<String>) -> Option<T>,
) -> Option<T> {
    let words = context.engine.recovery_words()?;
    if !platform::confirm_disclosure(context, owner_check::REASON) {
        return None;
    }
    reveal(words)
}

fn kit_date() -> String {
    recovery_kit::created_date(ardia_state::store::now_ms())
}

fn kit_device() -> String {
    let name = super::device_name();
    if name.starts_with("This ") {
        format!("this {}", super::COMPUTER)
    } else {
        name
    }
}

pub const KIT_NOT_CONFIRMED: &str =
    "Your Recovery Kit wasn’t saved because Ardia couldn’t confirm it’s you.";

fn not_set_up() -> SyncAnswer {
    SyncAnswer::Failed(format!("Sync isn't set up on this {}.", super::COMPUTER))
}

fn save_kit(
    context: &ActionContext,
    target: &std::path::Path,
    text: bool,
    confirmed: impl FnOnce() -> bool,
) -> SyncAnswer {
    let Some(words) = context.engine.recovery_words() else {
        return not_set_up();
    };
    if !confirmed() {
        return SyncAnswer::Failed(KIT_NOT_CONFIRMED.into());
    }
    let bytes = if text {
        recovery_kit::text(&words, &kit_date(), &kit_device()).into_bytes()
    } else {
        recovery_kit::pdf(&words, &kit_date(), &kit_device())
    };
    if bytes.is_empty() {
        return SyncAnswer::Failed("Couldn't generate the recovery kit.".into());
    }
    match recovery_kit::write_atomic(target, &bytes) {
        Ok(()) => SyncAnswer::Path(Some(target.to_string_lossy().into_owned())),
        Err(problem) => SyncAnswer::Failed(format!("Couldn't save the recovery kit: {problem}")),
    }
}

type App = std::sync::Weak<crate::coordinator::AppCoordinator>;

pub struct ActionContext {
    engine: Arc<SyncEngine>,
    host: SyncHost,
    pub app: App,
}

impl ActionContext {
    pub fn new(engine: Arc<SyncEngine>, app: App) -> Self {
        ActionContext {
            host: engine.host().clone(),
            engine,
            app,
        }
    }

    pub fn host(&self) -> &SyncHost {
        &self.host
    }

    pub fn on_main<T: Send + 'static>(
        &self,
        job: impl FnOnce(&crate::coordinator::AppCoordinator) -> T + Send + 'static,
    ) -> Option<T> {
        let app = self.app.clone();
        self.host()
            .on_main(super::host::MAIN_TIMEOUT, move |_| {
                app.upgrade().map(|app| job(&app))
            })
            .flatten()
    }
}

pub fn run(context: &ActionContext, action: SyncAction) -> SyncAnswer {
    let engine = &context.engine;
    match action {
        SyncAction::TurnOn { folder } => match engine.turn_on(&folder) {
            Ok(()) => SyncAnswer::Done,
            Err(problem) => SyncAnswer::Failed(problem.text()),
        },
        SyncAction::EnterPhrase { folder, phrase } => {
            SyncAnswer::Phrase(engine.enter_phrase(&folder, &zeroize::Zeroizing::new(phrase.0)))
        }
        SyncAction::Stop { delete_data } => match engine.stop_checked(delete_data) {
            Ok(()) => SyncAnswer::Done,
            Err(problem) => SyncAnswer::Failed(problem),
        },
        SyncAction::SyncNow => SyncAnswer::Flag(engine.sync_now()),
        SyncAction::RecreateFolder => SyncAnswer::Recreated(engine.recreate_folder()),
        SyncAction::ChooseFolder => {
            let current = engine.published().folder;
            let picked = platform::choose_folder(context, current);
            if let Some(path) = picked.as_ref() {
                engine.set_folder(path);
            }
            SyncAnswer::Path(picked)
        }
        SyncAction::ChooseGoogleDrive { cleanup } => {
            match engine.choose_google_drive(cleanup, platform::open_url) {
                Ok(location) => SyncAnswer::Path(Some(location)),
                Err(error) => SyncAnswer::Failed(error),
            }
        }
        SyncAction::SetFolder(path) => {
            engine.set_folder(&path);
            SyncAnswer::Done
        }
        SyncAction::FolderInfo(path) => SyncAnswer::Folder(engine.folder_answer(path)),
        SyncAction::AddRemoteProfile(sync_id) => {
            SyncAnswer::Flag(engine.add_remote_profile(&sync_id).is_some())
        }
        SyncAction::RemoveRemoteProfile(sync_id) => {
            SyncAnswer::Flag(engine.remove_remote_profile(&sync_id))
        }
        SyncAction::RemoveDevice(id) => SyncAnswer::Flag(engine.remove_device(&id)),
        SyncAction::RecoveryWords => SyncAnswer::Words(disclose(context, Some)),
        SyncAction::RecoveryQrCode => {
            let code = disclose(context, |words| {
                recovery_kit::qr_png(&words, recovery_kit::QR_SCALE)
            });
            ardia_telemetry::counts::count(if code.is_some() {
                "sync_codes_shown"
            } else {
                "sync_codes_declined"
            });
            image(code)
        }
        SyncAction::RecoveryKitPreview { width } => {
            if engine.recovery_words().is_none() {
                return SyncAnswer::Image(None);
            }
            image(recovery_kit::preview_png(
                f64::from(width),
                platform::backing_scale(),
                &kit_date(),
                &kit_device(),
            ))
        }
        SyncAction::SaveRecoveryKit { text } => {
            if engine.recovery_words().is_none() {
                return not_set_up();
            }
            let name = if text {
                recovery_kit::TEXT_NAME
            } else {
                recovery_kit::PDF_NAME
            };
            let target = match platform::save_panel(context, name, text) {
                Ok(Some(path)) => path,
                Ok(None) => return SyncAnswer::Path(None),
                Err(problem) => return SyncAnswer::Failed(problem),
            };
            save_kit(context, &target, text, || {
                platform::confirm_disclosure(context, owner_check::REASON)
            })
        }
        SyncAction::CopyRecoveryKit => SyncAnswer::Flag(
            disclose(context, |words| {
                let pdf = recovery_kit::pdf(&words, &kit_date(), &kit_device());
                if pdf.is_empty() {
                    return None;
                }
                let kit = recovery_kit::TempKit::new(recovery_kit::write_temporary_kit(&pdf).ok()?);
                platform::copy_file(context, kit).then_some(())
            })
            .is_some(),
        ),
        SyncAction::ShareRecoveryKit => SyncAnswer::Flag(
            disclose(context, |words| {
                let pdf = recovery_kit::pdf(&words, &kit_date(), &kit_device());
                if pdf.is_empty() {
                    return None;
                }
                let kit = recovery_kit::TempKit::new(recovery_kit::write_temporary_kit(&pdf).ok()?);
                platform::share_file(context, kit).then_some(())
            })
            .is_some(),
        ),
        SyncAction::CopyRecoveryPhrase => SyncAnswer::Flag(
            disclose(context, |words| {
                platform::copy_concealed(context, &zeroize::Zeroizing::new(words.join(" ")))
                    .then_some(())
            })
            .is_some(),
        ),
        SyncAction::RevealFolder(path)
            if ardia_ui::sync_api::google_drive_account(&path).is_some() =>
        {
            SyncAnswer::Done
        }
        SyncAction::RevealFolder(path) => {
            platform::reveal(&path);
            SyncAnswer::Done
        }
        SyncAction::OpenCloudSettings => {
            platform::open_url(CLOUD_SETTINGS_URL);
            SyncAnswer::Done
        }
        SyncAction::SendTab { tab, device } => SyncAnswer::Flag(engine.send_tab(&tab, &device)),
        SyncAction::AddSharedFolder { window } => {
            crate::shared_folders::add_shared_folder(context, &window)
        }
        SyncAction::ShareFolder { window, group } => {
            crate::shared_folders::share_folder(context, &window, &group)
        }
        SyncAction::RevealSharedFolder { group } => {
            crate::shared_folders::reveal_group_folder(context, &group)
        }
        SyncAction::StopSyncingFolder { group } => {
            crate::shared_folders::stop_syncing_group(context, &group)
        }
        SyncAction::OpenRemoteTab {
            window,
            profile,
            device,
            url,
        } => SyncAnswer::Flag(ardia_sync::remote_tab::open(
            engine, window, profile, device, url,
        )),
    }
}

pub fn phrase_problem(answer: &SyncAnswer) -> Option<&PhraseProblem> {
    match answer {
        SyncAnswer::Phrase(Err(problem)) => Some(problem),
        _ => None,
    }
}

pub use crate::platform::sync_actions as platform;

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use ardia_ui::sync_api::PhraseText;

    fn make(dir: &std::path::Path) -> ActionContext {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::default(),
            ardia_state::IdGen::new(1),
        ));
        let engine = SyncEngine::with_parts(
            dir,
            true,
            store,
            None,
            Box::new(crate::sync_engine::keys::FileKeyStore::new(dir)),
            Arc::new(crate::sync_engine::vault::PlainFolders),
            "Studio".into(),
            Default::default(),
        );
        ActionContext::new(engine, std::sync::Weak::new())
    }

    #[test]
    fn a_kit_that_nobody_confirmed_says_that_it_was_not_saved() {
        let [data, folder, chosen] = [(); 3].map(|()| tempfile::tempdir().unwrap());
        let context = make(data.path());
        let target = chosen.path().join(recovery_kit::TEXT_NAME);
        let save = |confirmed: bool| save_kit(&context, &target, true, || confirmed);
        assert!(matches!(save(true), SyncAnswer::Failed(why) if why.contains("isn't set up")));
        let sync = folder.path().join("Ardia Sync");
        let turn_on = SyncAction::TurnOn {
            folder: sync.to_string_lossy().into_owned(),
        };
        assert!(matches!(run(&context, turn_on), SyncAnswer::Done));

        let refused = save(false);
        assert!(!target.exists(), "written without a yes");
        assert!(
            matches!(&refused, SyncAnswer::Failed(why) if why == KIT_NOT_CONFIRMED),
            "{refused:?}"
        );

        let saved = save(true);
        assert!(
            matches!(&saved, SyncAnswer::Path(Some(path)) if *path == target.to_string_lossy()),
            "{saved:?}"
        );
        let kit = std::fs::read_to_string(&target).unwrap();
        let words = context.engine.recovery_words().unwrap();
        assert!(words.iter().all(|word| kit.contains(word.as_str())));
    }

    #[test]
    fn actions_drive_the_engine_without_appkit() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let sync = folder.path().join("Ardia Sync");
        let engine = make(data.path());
        let stale_tab = SyncAction::OpenRemoteTab {
            window: ardia_state::WindowId::new("w"),
            profile: ardia_state::ProfileId::new("default"),
            device: "removed".into(),
            url: "https://example.com/".into(),
        };
        assert!(matches!(run(&engine, stale_tab), SyncAnswer::Flag(false)));
        let info = match run(
            &engine,
            SyncAction::FolderInfo(Some(sync.to_string_lossy().into_owned())),
        ) {
            SyncAnswer::Folder(Some(info)) => info,
            other => panic!("{other:?}"),
        };
        assert!(!info.exists && !info.has_sync_data);
        assert!(matches!(
            run(&engine, SyncAction::RecoveryKitPreview { width: 168. }),
            SyncAnswer::Image(None)
        ));
        assert!(matches!(
            run(
                &engine,
                SyncAction::TurnOn {
                    folder: sync.to_string_lossy().into_owned()
                }
            ),
            SyncAnswer::Done
        ));
        assert!(
            matches!(run(&engine, SyncAction::FolderInfo(Some(sync.to_string_lossy().into_owned()))), SyncAnswer::Folder(Some(info)) if info.exists && info.has_sync_data)
        );
        let other_dir = tempfile::tempdir().unwrap();
        let other = make(other_dir.path());
        let wrong = ["abandon"; 24].join(" ");
        let answer = run(
            &other,
            SyncAction::EnterPhrase {
                folder: sync.to_string_lossy().into_owned(),
                phrase: PhraseText(wrong),
            },
        );
        assert_eq!(phrase_problem(&answer), Some(&PhraseProblem::Checksum));
        let mut valid = vec!["abandon"; 23];
        valid.push("art");
        let answer = run(
            &other,
            SyncAction::EnterPhrase {
                folder: sync.to_string_lossy().into_owned(),
                phrase: PhraseText(valid.join(" ")),
            },
        );
        assert_eq!(phrase_problem(&answer), Some(&PhraseProblem::Mismatch));
        let answer = run(
            &other,
            SyncAction::EnterPhrase {
                folder: sync.to_string_lossy().into_owned(),
                phrase: PhraseText("one two".into()),
            },
        );
        assert_eq!(phrase_problem(&answer), Some(&PhraseProblem::WordCount(2)));
        assert!(matches!(
            run(&engine, SyncAction::Stop { delete_data: true }),
            SyncAnswer::Done
        ));
        assert!(!crate::sync_engine::vault::has_sync_data(&sync));
    }
}
