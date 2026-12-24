use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Weak};

use ardia_engine::macos::{HostedWindowRoutes, SuperCall};
use ardia_engine::{KeyEvent, Modifiers};
use ardia_state::shortcuts::{Shortcut, ShortcutMap};
use gpui_platform::macos_hosted_window;
use objc2::{MainThreadOnly, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventType, NSNormalWindowLevel, NSWindow, NSWindowCollectionBehavior,
    NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::NSArray;

use crate::coordinator::AppCoordinator;
use crate::mac_switcher_keys::{mac_key_event_shortcut, option_character_command};

const TOGGLE_SIDEBAR: &str = "toggleSidebar";
const WINDOW_CYCLE_KEY_CODE: u16 = 50;
const CLAIMED_FORWARD: u8 = 1 << 0;
const CLAIMED_REVERSE: u8 = 1 << 1;

static CLAIMED_WINDOW_CYCLE: AtomicU8 = AtomicU8::new(0);

pub fn set_window_cycle_claimed(forward: bool, reverse: bool) {
    let bits = (u8::from(forward) * CLAIMED_FORWARD) | (u8::from(reverse) * CLAIMED_REVERSE);
    CLAIMED_WINDOW_CYCLE.store(bits, Ordering::Relaxed);
}

fn is_window_cycle_claimed(reverse: bool) -> bool {
    let bit = if reverse {
        CLAIMED_REVERSE
    } else {
        CLAIMED_FORWARD
    };
    (CLAIMED_WINDOW_CYCLE.load(Ordering::Relaxed) & bit) != 0
}

fn is_window_cycle_shortcut(key_code: u16, modifiers: Modifiers) -> bool {
    key_code == WINDOW_CYCLE_KEY_CODE
        && (modifiers.chord() == Modifiers::COMMAND
            || modifiers.chord() == Modifiers::COMMAND | Modifiers::SHIFT)
}

fn participates_in_cycle(window: &NSWindow) -> bool {
    let behavior = window.collectionBehavior();
    !behavior.contains(NSWindowCollectionBehavior::IgnoresCycle)
        && (window.level() == NSNormalWindowLevel
            || behavior.contains(NSWindowCollectionBehavior::ParticipatesInCycle))
        && window.isVisible()
        && !window.isMiniaturized()
        && window.isOnActiveSpace()
        && window.canBecomeKeyWindow()
        && window.parentWindow().is_none()
        && window.attachedSheet().is_none()
        && !window.styleMask().contains(NSWindowStyleMask::FullScreen)
}

fn cycle_window(current: &NSWindow, reverse: bool) -> bool {
    let app = NSApplication::sharedApplication(current.mtm());
    if app.modalWindow().is_some() || !participates_in_cycle(current) {
        return false;
    }
    let windows: Retained<NSArray<NSWindow>> = unsafe { msg_send![&*app, orderedWindows] };
    let mut others = windows
        .iter()
        .filter(|w| !std::ptr::eq(&**w, current) && participates_in_cycle(w));
    let Some(next) = others.next() else {
        return false;
    };
    if let Some(last) = others.last() {
        if reverse {
            last.makeKeyAndOrderFront(None);
            return true;
        }
        current.orderWindow_relativeTo(NSWindowOrderingMode::Below, last.windowNumber());
    }
    next.makeKeyAndOrderFront(None);
    true
}

#[derive(Default)]
struct SidebarPresses {
    first: Option<((isize, Shortcut), f64)>,
    newest: f64,
}

impl SidebarPresses {
    fn completes_pair(
        &mut self,
        press: (isize, Shortcut),
        at: f64,
        is_repeat: bool,
        interval: f64,
    ) -> bool {
        if is_repeat || at <= self.newest {
            return false;
        }
        self.newest = at;
        let second = self
            .first
            .take()
            .is_some_and(|(earlier, first)| earlier == press && at - first <= interval);
        if !second {
            self.first = Some((press, at));
        }
        second
    }
}

thread_local! {
    static SIDEBAR_KEYS: RefCell<Option<(Weak<AppCoordinator>, ShortcutMap)>> =
        const { RefCell::new(None) };
    static SIDEBAR_PRESSES: RefCell<SidebarPresses> =
        const { RefCell::new(SidebarPresses { first: None, newest: 0.0 }) };
}

pub(crate) fn set_sidebar_keys(coordinator: Weak<AppCoordinator>, map: ShortcutMap) {
    SIDEBAR_KEYS.set(Some((coordinator, map)));
}

fn sidebar_key_owner(event: &NSEvent) -> Option<(Arc<AppCoordinator>, Shortcut)> {
    let pressed = mac_key_event_shortcut(&KeyEvent {
        characters_ignoring_modifiers: event.charactersIgnoringModifiers()?.to_string(),
        modifiers: Modifiers(event.modifierFlags().bits() as u32),
        ..KeyEvent::default()
    })?;
    if option_character_command(TOGGLE_SIDEBAR, &pressed) {
        return None;
    }
    SIDEBAR_KEYS.with_borrow(|keys| {
        let (coordinator, map) = keys.as_ref()?;
        let owner = (map.command_for(&pressed) == Some(TOGGLE_SIDEBAR))
            .then(|| coordinator.upgrade())??;
        Some((owner, pressed))
    })
}

fn runs_second_sidebar_press(window: &NSWindow, event: &NSEvent) -> bool {
    let Some((owner, shortcut)) = sidebar_key_owner(event) else {
        return false;
    };
    owner.sidebar_page_focused(window) == Some(true)
        && SIDEBAR_PRESSES.with_borrow_mut(|presses| {
            presses.completes_pair(
                (event.windowNumber(), shortcut),
                event.timestamp(),
                event.isARepeat(),
                NSEvent::doubleClickInterval(),
            )
        })
        && NSApplication::sharedApplication(window.mtm())
            .mainMenu()
            .is_some_and(|menu| menu.performKeyEquivalent(event))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GpuiInputRoutes;

impl HostedWindowRoutes for GpuiInputRoutes {
    fn send_event(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: SuperCall<'_, ()>,
    ) {
        unsafe { macos_hosted_window::send_event(window, event, || call_super.call()) }
    }

    fn key_down(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: SuperCall<'_, ()>,
    ) {
        unsafe { macos_hosted_window::key_down(window, event, || call_super.call()) }
    }

    fn make_first_responder(
        &self,
        window: NonNull<c_void>,
        responder: Option<NonNull<c_void>>,
        call_super: SuperCall<'_, bool>,
    ) -> bool {
        unsafe {
            macos_hosted_window::make_first_responder(window, responder, || call_super.call())
        }
    }

    fn perform_key_equivalent(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: SuperCall<'_, bool>,
    ) -> bool {
        let native_event = unsafe { event.cast::<NSEvent>().as_ref() };
        let current = unsafe { window.cast::<NSWindow>().as_ref() };
        if native_event.r#type() == NSEventType::KeyDown
            && runs_second_sidebar_press(current, native_event)
        {
            return true;
        }
        let modifiers = Modifiers(native_event.modifierFlags().bits() as u32);
        if native_event.r#type() == NSEventType::KeyDown
            && is_window_cycle_shortcut(native_event.keyCode(), modifiers)
            && !is_window_cycle_claimed(modifiers.contains(Modifiers::SHIFT))
        {
            if call_super.call() || cycle_window(current, modifiers.contains(Modifiers::SHIFT)) {
                return true;
            }
            return unsafe { macos_hosted_window::perform_key_equivalent(window, event, || false) };
        }
        unsafe { macos_hosted_window::perform_key_equivalent(window, event, || call_super.call()) }
    }
}

pub fn key_and_main_windows() -> [Option<usize>; 2] {
    use objc2::runtime::AnyObject;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSApp: *mut AnyObject;
    }

    if unsafe { libc::pthread_main_np() } == 0 {
        return [None, None];
    }
    let app = unsafe { NSApp };
    if app.is_null() {
        return [None, None];
    }
    let key: *mut AnyObject = unsafe { objc2::msg_send![app, keyWindow] };
    let main: *mut AnyObject = unsafe { objc2::msg_send![app, mainWindow] };
    [key, main].map(|window| (!window.is_null()).then_some(window as usize))
}

#[cfg(test)]
mod tests {
    use super::{
        Modifiers, Shortcut, SidebarPresses, is_window_cycle_claimed, is_window_cycle_shortcut,
        set_window_cycle_claimed,
    };

    #[test]
    fn window_cycle_uses_the_physical_key_across_keyboard_layouts() {
        let cmd = Modifiers::COMMAND;
        assert!(is_window_cycle_shortcut(50, cmd));
        assert!(is_window_cycle_shortcut(50, cmd | Modifiers::SHIFT));
        assert!(is_window_cycle_shortcut(50, cmd | Modifiers::CAPS_LOCK));
        assert!(!is_window_cycle_shortcut(50, Modifiers::NONE));
        assert!(!is_window_cycle_shortcut(49, cmd));
        for extra in [Modifiers::OPTION, Modifiers::CONTROL, Modifiers::FUNCTION] {
            assert!(!is_window_cycle_shortcut(50, cmd | extra));
            assert!(!is_window_cycle_shortcut(
                50,
                cmd | Modifiers::SHIFT | extra
            ));
        }
    }

    #[test]
    fn only_a_quick_second_press_in_the_same_window_completes_a_sidebar_pair() {
        let mut presses = SidebarPresses::default();
        for (window, keys, at, is_repeat, second, why) in [
            (
                1,
                "⌘S",
                10.0,
                false,
                false,
                "a first press goes to the page",
            ),
            (
                1,
                "⌘S",
                10.0,
                false,
                false,
                "the first press delivered again",
            ),
            (1, "⌘S", 10.1, true, false, "a key repeat"),
            (1, "⌘S", 10.5, false, true, "a second press at the interval"),
            (1, "⌘S", 10.0, false, false, "the first press back late"),
            (1, "⌘S", 10.6, false, false, "a third press starts over"),
            (2, "⌘S", 10.7, false, false, "a press in another window"),
            (2, "⌘S", 11.3, false, false, "a press after the interval"),
            (2, "⌘S", 11.4, false, true, "a quick press after a slow one"),
            (2, "⌘S", 11.5, false, false, "a new first press"),
            (2, "⇧⌘F", 11.6, false, false, "another sidebar shortcut"),
            (2, "⇧⌘F", 11.7, false, true, "that shortcut again"),
        ] {
            let shortcut = Shortcut::parse_glyphs(keys).unwrap();
            assert_eq!(
                presses.completes_pair((window, shortcut), at, is_repeat, 0.5),
                second,
                "{why}"
            );
        }
    }

    #[test]
    fn claimed_window_cycle_directions_track_forward_and_reverse_separately() {
        set_window_cycle_claimed(true, false);
        assert!(is_window_cycle_claimed(false));
        assert!(!is_window_cycle_claimed(true));
        set_window_cycle_claimed(false, true);
        assert!(!is_window_cycle_claimed(false));
        assert!(is_window_cycle_claimed(true));
        set_window_cycle_claimed(false, false);
        assert!(!is_window_cycle_claimed(false));
        assert!(!is_window_cycle_claimed(true));
    }
}
