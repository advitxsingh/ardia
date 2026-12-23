use ardia_state::Topics;
use gpui::{Context, Window};

use super::ImportWindowView;

impl ImportWindowView {
    pub(super) fn follow_window(window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active()
                && (view.waits_for_access() || view.missing_source().is_some())
            {
                view.host
                    .import_command(crate::host::ImportCommand::RefreshBrowsers);
                cx.notify();
            }
        })
        .detach();
        crate::look::follow_system(window, cx, |view, window, cx| {
            view.sync(Topics::SETTINGS, window, cx)
        })
        .detach();
    }
}
