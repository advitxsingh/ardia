use crate::state::BrowserState;
use crate::windows::WindowKind;

pub fn open_file_title(state: &BrowserState, window: &str) -> Option<&'static str> {
    if state.window(window)?.kind == WindowKind::LittleArdia {
        return Some("Open in Ardia");
    }
    state.shown_peek(window).map(|_| "Open Peek as Tab")
}
