use ardia_state::WindowId;
use ardia_ui::window::command_home::{
    brings_an_unseen_window_into_view, only_shows_an_unseen_window,
};

use super::{AppCoordinator, Shell, ShellBackend, ShellEffect};
use crate::menu_bridge::{CommandOutcome, focused_window};

impl AppCoordinator {
    pub(super) fn run_menu_command_in_view(
        &self,
        command: &str,
        arg: Option<&str>,
        cx: &mut gpui::App,
        shown: impl Fn(&mut gpui::Window) -> bool,
    ) -> Result<CommandOutcome, String> {
        if let Some(window) = self.unseen_target(command, cx, shown) {
            ardia_telemetry::counts::count("unseen_window_shown_for_key");
            self.effect(ShellEffect::FocusWindow { window });
            if only_shows_an_unseen_window(command) {
                return Ok(CommandOutcome::Ran);
            }
        }
        self.run_menu_command(command, arg)
    }

    fn unseen_target(
        &self,
        command: &str,
        cx: &mut gpui::App,
        shown: impl Fn(&mut gpui::Window) -> bool,
    ) -> Option<WindowId> {
        if !brings_an_unseen_window_into_view(command)
            || self.config().background
            || (crate::app_commands::is_settings_menu_command(command, None)
                && self.settings_is_key())
        {
            return None;
        }
        let state = self.shown_state();
        let window = focused_window(&state)?;
        let full_screen_page_in_view =
            crate::reconcile::shown_tabs(&state, state.window(window.as_str())?)
                .iter()
                .any(crate::webkit::page::is_in_fullscreen)
                && Shell::shown_windows().iter().any(shows_a_full_screen_page);
        if full_screen_page_in_view {
            return None;
        }
        let handle = self.gpui_window(&window)?;
        let seen = handle.update(cx, |_, window, _| shown(window)).ok()?;
        (!seen).then_some(window)
    }

    pub fn reopen(&self, cx: &mut gpui::App) {
        crate::link_activation::reopened();
        let browser_shown = self.browser_window_shown(cx, Shell::shown_on_this_space);
        ardia_profile::expect::dock_clicked(browser_shown);
        self.dock_clicked(browser_shown, || {
            Shell::shown_windows().iter().any(floats_over_the_app)
        });
    }

    pub fn dock_clicked(&self, browser_shown: bool, past_floating: impl FnOnce() -> bool) {
        if !browser_shown {
            self.reopen_from_dock(past_floating());
        }
    }

    pub(super) fn browser_window_shown(
        &self,
        cx: &mut gpui::App,
        shown: impl Fn(&mut gpui::Window) -> bool,
    ) -> bool {
        self.browser_window_handles().into_iter().any(|handle| {
            handle
                .update(cx, |_, window, _| shown(window))
                .unwrap_or(false)
        })
    }

    fn browser_window_handles(&self) -> Vec<gpui::AnyWindowHandle> {
        let state = self.store().snapshot();
        self.bridge
            .lock()
            .gpui
            .iter()
            .filter(|(window, _)| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .map(|(_, handle)| *handle)
            .collect()
    }

    pub fn reopen_from_dock(&self, past_floating: bool) {
        ardia_telemetry::counts::count("dock_reopens");
        if past_floating {
            ardia_telemetry::counts::count("dock_reopens_past_floating");
        }
        let state = self.store().snapshot();
        let shown = state
            .focus_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned();
        match shown {
            Some(window) => self.effect(ShellEffect::FocusWindow { window }),
            None => {
                self.open_last_window_or_new(crate::last_window::LastWindowSource::Dock);
                self.mark_dirty();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShownWindow {
    pub visible: bool,
    pub miniaturized: bool,
    pub on_active_space: bool,
    pub panel: bool,
    pub ours: bool,
    pub child: bool,
    pub level: isize,
}

pub const FLOATING_WINDOW_LEVEL: isize = 3;

pub fn floats_over_the_app(window: &ShownWindow) -> bool {
    shown_apart_from_ardias_windows(window) && window.level >= FLOATING_WINDOW_LEVEL
}

pub(super) fn shows_a_full_screen_page(window: &ShownWindow) -> bool {
    shown_apart_from_ardias_windows(window) && window.level < FLOATING_WINDOW_LEVEL
}

fn shown_apart_from_ardias_windows(window: &ShownWindow) -> bool {
    window.visible
        && !window.miniaturized
        && window.on_active_space
        && !window.panel
        && !window.ours
        && !window.child
}
