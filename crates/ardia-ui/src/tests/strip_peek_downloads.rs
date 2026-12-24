use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, point, px, size};

use super::ambient_frames::step;
use super::support::{Browser, FRAME, SteppedClock, top_strip};
use crate::mock::HostCall;
use crate::sidebar::motion_clock;
use crate::sidebar::tab_strip::{PEEK_CLOSE_DEBOUNCE, PEEK_IN, with_peek};

fn finished_download() -> ardia_state::downloads::Download {
    ardia_state::downloads::Download {
        id: ardia_state::DownloadId::new("sample-1"),
        url: "https://files.example/sample.pdf".into(),
        filename: "sample.pdf".into(),
        path: "/tmp/sample.pdf".into(),
        state: ardia_state::downloads::DownloadState::Finished,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 13.0,
        total: 13.0,
        speed: 0.0,
        mime_type: "application/pdf".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        tab: None,
        extra: Default::default(),
    }
}

fn anchor_in(json: &str) -> Option<[f32; 4]> {
    let json = serde_json::from_str::<serde_json::Value>(json).ok()?;
    Some(std::array::from_fn(|i| {
        json["anchor"][i].as_f64().unwrap_or(f64::NAN) as f32
    }))
}

fn shown_anchor(browser: &Browser) -> Option<[f32; 4]> {
    browser
        .host
        .calls()
        .iter()
        .rev()
        .find_map(|call| match call {
            HostCall::ShowPopover(json) => anchor_in(json),
            _ => None,
        })
}

fn latest_anchor(browser: &Browser) -> Option<[f32; 4]> {
    browser
        .host
        .calls()
        .iter()
        .rev()
        .find_map(|call| match call {
            HostCall::ShowPopover(json) | HostCall::UpdatePopover(json) => anchor_in(json),
            _ => None,
        })
}

fn points_at(anchor: [f32; 4], button: Bounds<Pixels>) -> bool {
    let drawn = [
        button.origin.x,
        button.origin.y,
        button.size.width,
        button.size.height,
    ];
    anchor
        .iter()
        .zip(drawn)
        .all(|(a, b)| (a - f32::from(b)).abs() <= 1.0)
}

fn peek_out(browser: &Browser) -> bool {
    with_peek(&browser.window, |peek| peek.out)
}

#[gpui::test]
fn downloads_opened_from_the_peeked_strip_point_at_its_button_and_hold_the_peek(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(cx, SettingsPatch::new().set("autoHideTabs", true));
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.upsert_download(cx, finished_download());
    browser.host.set_native_popovers(true);
    browser.redraw(cx);
    browser
        .visual(cx)
        .simulate_mouse_move(point(px(200.0), px(2.0)), None, Modifiers::none());
    assert!(
        peek_out(&browser),
        "hovering the top edge peeks the hidden strip"
    );
    motion_clock::advance(PEEK_IN);
    browser.land_downloads(cx);
    let button = browser.drawn(cx, "downloads-button");

    browser.set_popover(cx, Some(Popover::Downloads));
    cx.run_until_parked();
    browser.redraw(cx);
    let anchor = shown_anchor(&browser).expect("Downloads opens as a native popover");
    assert!(
        points_at(anchor, button),
        "the popover's arrow anchors on the peeked strip's Downloads button: anchor {anchor:?}, button {button:?}"
    );

    browser.visual(cx).simulate_event(gpui::MouseExitEvent {
        position: point(px(1100.0), px(-4.0)),
        ..Default::default()
    });
    motion_clock::advance(PEEK_CLOSE_DEBOUNCE);
    browser.redraw(cx);
    browser.redraw(cx);
    assert!(
        peek_out(&browser),
        "the strip stays peeked while the pointer is in the Downloads popover"
    );
    assert!(browser.bounds(cx, "strip-peek").is_some());

    browser
        .visual(cx)
        .simulate_mouse_move(point(px(400.0), px(400.0)), None, Modifiers::none());
    browser.set_popover(cx, None);
    cx.run_until_parked();
    browser.redraw(cx);
    with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "closing Downloads with the pointer away lets the strip leave"
        );
    });
}

#[gpui::test]
fn open_downloads_follow_their_button_on_the_frame_after_it_moves(cx: &mut TestAppContext) {
    const SETTLE_FRAMES: usize = 30;
    let _clock = SteppedClock::start();
    let settle = |browser: &Browser, cx: &mut TestAppContext| {
        for _ in 0..SETTLE_FRAMES {
            step(browser, cx, FRAME);
        }
    };
    let browser = top_strip(cx);
    browser.upsert_download(cx, finished_download());
    browser.host.set_native_popovers(true);
    browser.set_popover(cx, Some(Popover::Downloads));
    settle(&browser, cx);
    let before = browser.drawn(cx, "downloads-button");
    let anchor = latest_anchor(&browser).expect("Downloads opens as a native popover");
    assert!(points_at(anchor, before), "{anchor:?} {before:?}");

    let [width, height] = crate::window::DEFAULT_SIZE;
    browser
        .visual(cx)
        .simulate_resize(size(px(width + 120.0), px(height)));
    step(&browser, cx, FRAME);
    let after = browser.drawn(cx, "downloads-button");
    assert!(
        after.left() - before.left() > px(100.0),
        "widening the window moves the button: {before:?} {after:?}"
    );
    let anchor = latest_anchor(&browser).expect("Downloads stay native");
    assert!(
        points_at(anchor, after),
        "the open popover follows its button: anchor {anchor:?}, button {after:?}"
    );
    let calls = browser.host.calls();
    let shows = calls
        .iter()
        .filter(|call| matches!(call, HostCall::ShowPopover(_)))
        .count();
    assert_eq!(shows, 1, "the popover moves without reopening");
    assert!(
        !calls
            .iter()
            .any(|call| matches!(call, HostCall::ClosePopover)),
        "the popover stays open while its button moves"
    );

    settle(&browser, cx);
    let roots = browser.view(cx, |view| view.root_renders());
    settle(&browser, cx);
    assert_eq!(
        browser.view(cx, |view| view.root_renders()),
        roots,
        "a button at rest leaves the browser window spliced"
    );
}
