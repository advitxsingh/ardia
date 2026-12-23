use gpui::{App, Context, Global, Subscription, Window};

thread_local! {
    pub(super) static DISPLAY_OPTIONS: std::cell::Cell<DisplayOptions> = const { std::cell::Cell::new(DisplayOptions {increase_contrast: false, reduce_transparency: false}) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayOptions {
    pub increase_contrast: bool,
    pub reduce_transparency: bool,
}

impl Global for DisplayOptions {}

impl DisplayOptions {
    pub fn apply(self, cx: &mut App) {
        if DISPLAY_OPTIONS.replace(self) != self || !cx.has_global::<Self>() {
            cx.set_global(self);
            cx.refresh_windows();
        }
    }
}

pub fn follow_system<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    restyle: fn(&mut V, &mut Window, &mut Context<V>),
) -> Subscription {
    Subscription::join(
        cx.observe_window_appearance(window, restyle),
        cx.observe_global_in::<DisplayOptions>(window, restyle),
    )
}
