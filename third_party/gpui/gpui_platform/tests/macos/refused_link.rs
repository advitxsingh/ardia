use super::*;
use std::time::{Duration, Instant};

struct Changing {
    host: Retained<AnyObject>,
    window: Rc<dyn PlatformWindow>,
    waker: Rc<dyn Fn()>,
    dirty: Rc<Cell<bool>>,
    asked: Rc<Cell<usize>>,
    shown: Rc<RefCell<Vec<Instant>>>,
}

impl Changing {
    fn open(platform: &Rc<dyn Platform>, id: u64, animated: usize) -> Self {
        let host = display_link_host();
        let (window, _) = open_hosted(platform, id, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        gpui_macos::refuse_display_links(&*window).expect("refuse the link");
        let waker = window.frame_waker().expect("the window wakes its frames");
        let dirty = Rc::new(Cell::new(false));
        let asked = Rc::new(Cell::new(0));
        let shown = Rc::new(RefCell::new(Vec::new()));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let (waker, dirty, shown) = (waker.clone(), dirty.clone(), shown.clone());
            let asked = asked.clone();
            move |request| {
                asked.set(asked.get() + 1);
                let Some(window) = window.upgrade() else {
                    return;
                };
                if !dirty.get() && !request.require_presentation {
                    return;
                }
                gpui_macos::wait_for_drawable(&*window).expect("a drawable");
                if window.draw(&first_frame_scene()) {
                    gpui_macos::wait_for_last_frame(&*window).expect("the frame renders");
                    shown.borrow_mut().push(Instant::now());
                    dirty.set(shown.borrow().len() < animated);
                    if dirty.get() {
                        waker();
                    }
                }
            }
        }));
        set_host_visible(&host, true);
        Self {
            host,
            window,
            waker,
            dirty,
            asked,
            shown,
        }
    }

    fn change(&self) {
        self.dirty.set(true);
        (self.waker)();
    }

    fn frames(&self) -> usize {
        self.shown.borrow().len()
    }

    fn shows(&self, wanted: usize) -> bool {
        let give_up = Instant::now() + Duration::from_secs(10);
        while self.frames() < wanted && Instant::now() < give_up {
            run_main_queue(0.001);
        }
        self.frames() >= wanted
    }
}

pub(super) fn run() {
    let platform = MacPlatform::new_attached();
    let mut lost = Vec::new();
    for (name, id, changes, animated, wanted) in [
        ("one change", 148, 1, 0, 1),
        ("two changes in a burst", 149, 2, 0, 2),
        ("an animation", 150, 1, 5, 5),
    ] {
        let window = Changing::open(&platform, id, animated);
        for change in 1..=changes {
            window.change();
            window.shows(change);
        }
        let served = window.shows(wanted);
        let shown = window.shown.borrow().clone();
        let took = shown
            .first()
            .zip(shown.last())
            .map(|(first, last)| *last - *first)
            .unwrap_or_default();
        let state = window.window.debug_state();
        println!(
            "attached_macos: refused {} link, {name}: {} of {wanted} frames shown without input, {took:?} apart",
            state["frame_source"]["kind"],
            shown.len()
        );
        if !served {
            lost.push(name);
        }
        set_host_visible(&window.host, false);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }
    assert!(lost.is_empty(), "never shown without input: {lost:?}");
    a_window_hidden_before_its_frame_gets_it_when_it_is_shown(&platform);
}

fn a_window_hidden_before_its_frame_gets_it_when_it_is_shown(platform: &Rc<dyn Platform>) {
    let window = Changing::open(platform, 153, 2);
    window.change();
    assert!(window.shows(1));
    set_host_visible(&window.host, false);
    let asked = window.asked.get();
    run_main_queue(0.1);
    assert_eq!(
        window.asked.get(),
        asked,
        "a hidden window is asked to draw"
    );
    set_host_visible(&window.host, true);
    assert!(window.shows(2), "{}", window.window.debug_state());
    set_host_visible(&window.host, false);
    drop(window);
    drain_window_teardown(platform.as_ref());
}
