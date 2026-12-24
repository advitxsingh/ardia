use super::{SettingsWindowView, call};
use crate::login_check::{LoginCheck, passwords_locked_detail};
use crate::platform_copy::PLATFORM;
use crate::settings::data::SettingsCall;
use ardia_state::ProfileId;
use gpui::Context;

pub(super) fn ask(
    view: &mut SettingsWindowView,
    profile: ProfileId,
    cx: &mut Context<SettingsWindowView>,
) {
    view.sub.unlock_refused = None;
    let asked = SettingsCall::UnlockPasswords(profile.clone());
    call(view, asked, cx, move |view, result, _| {
        if let Ok(reply) = result {
            view.sub.unlock_refused = (reply["unlocked"] == false).then_some(profile);
        }
    });
}

pub(super) fn locked_detail(view: &SettingsWindowView, profile: &ProfileId) -> &'static str {
    let refused = view.sub.unlock_refused.as_ref() == Some(profile);
    let note = LoginCheck::UnlockPasswords
        .flatpak_note()
        .filter(|_| refused);
    crate::i18n::t(note.unwrap_or(passwords_locked_detail(PLATFORM)))
}
