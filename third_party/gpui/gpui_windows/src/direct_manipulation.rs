use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use gpui::*;
use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::*,
    Graphics::{DirectManipulation::*, Gdi::*},
    System::Com::*,
    UI::{Input::Pointer::*, WindowsAndMessaging::*},
};

use crate::*;

/// Default viewport size in pixels. The actual content size doesn't matter
/// because we're using the viewport only for gesture recognition, not for
/// visual output.
const DEFAULT_VIEWPORT_SIZE: i32 = 1000;

const GLIDE_UPDATES_TO_MEASURE_VELOCITY: usize = 2;

pub(crate) struct DirectManipulationHandler {
    manager: IDirectManipulationManager,
    pub(crate) update_manager: IDirectManipulationUpdateManager,
    pub(crate) viewport: IDirectManipulationViewport,
    _handler_cookie: u32,
    window: HWND,
    scale_factor: Rc<Cell<f32>>,
    pending_events: Rc<RefCell<Vec<PlatformInput>>>,
    pub(crate) fast_manipulation: crate::fast::frame_schedule::ManipulationFrames,
}

impl DirectManipulationHandler {
    pub fn new(
        window: HWND,
        scale_factor: f32,
        fast_frame_request: Arc<crate::fast::frame_schedule::FrameRequest>,
    ) -> Result<Self> {
        unsafe {
            let manager: IDirectManipulationManager =
                CoCreateInstance(&DirectManipulationManager, None, CLSCTX_INPROC_SERVER)?;

            let update_manager: IDirectManipulationUpdateManager = manager.GetUpdateManager()?;

            let viewport: IDirectManipulationViewport = manager.CreateViewport(None, window)?;

            let configuration = DIRECTMANIPULATION_CONFIGURATION_INTERACTION
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA
                | DIRECTMANIPULATION_CONFIGURATION_RAILS_X
                | DIRECTMANIPULATION_CONFIGURATION_RAILS_Y
                | DIRECTMANIPULATION_CONFIGURATION_SCALING;
            viewport.ActivateConfiguration(configuration)?;

            viewport.SetViewportOptions(
                DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE
                    | DIRECTMANIPULATION_VIEWPORT_OPTIONS_DISABLEPIXELSNAPPING,
            )?;

            let mut rect = RECT {
                left: 0,
                top: 0,
                right: DEFAULT_VIEWPORT_SIZE,
                bottom: DEFAULT_VIEWPORT_SIZE,
            };
            viewport.SetViewportRect(&mut rect)?;

            manager.Activate(window)?;
            viewport.Enable()?;

            let scale_factor = Rc::new(Cell::new(scale_factor));
            let pending_events = Rc::new(RefCell::new(Vec::new()));

            let event_handler: IDirectManipulationViewportEventHandler =
                DirectManipulationEventHandler::new(
                    window,
                    Rc::clone(&scale_factor),
                    Rc::clone(&pending_events),
                    Arc::clone(&fast_frame_request),
                )
                .into();

            let handler_cookie = viewport.AddEventHandler(Some(window), &event_handler)?;

            update_manager.Update(None)?;

            Ok(Self {
                manager,
                update_manager,
                viewport,
                _handler_cookie: handler_cookie,
                window,
                scale_factor,
                pending_events,
                fast_manipulation: crate::fast::frame_schedule::ManipulationFrames::new(
                    fast_frame_request,
                ),
            })
        }
    }

    pub fn set_scale_factor(&self, scale_factor: f32) {
        self.scale_factor.set(scale_factor);
    }

    pub fn on_pointer_hit_test(&self, wparam: WPARAM) {
        unsafe {
            let pointer_id = wparam.loword() as u32;
            let mut pointer_type = POINTER_INPUT_TYPE::default();
            if GetPointerType(pointer_id, &mut pointer_type).is_ok() && pointer_type == PT_TOUCHPAD
            {
                self.viewport.SetContact(pointer_id).log_err();
                crate::fast::frame_schedule::ManipulationFrames::contact(&self.fast_manipulation);
            }
        }
    }

    pub fn update(&self) {
        crate::fast::frame_schedule::update_manipulation(self);
    }

    pub fn drain_events(&self) -> Vec<PlatformInput> {
        std::mem::take(&mut *self.pending_events.borrow_mut())
    }
}

impl Drop for DirectManipulationHandler {
    fn drop(&mut self) {
        unsafe {
            self.viewport.Stop().log_err();
            self.viewport.Abandon().log_err();
            self.manager.Deactivate(self.window).log_err();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureKind {
    None,
    Scroll,
    Coast,
    Pinch,
}

#[windows_core::implement(IDirectManipulationViewportEventHandler)]
struct DirectManipulationEventHandler {
    window: HWND,
    scale_factor: Rc<Cell<f32>>,
    gesture_kind: Cell<GestureKind>,
    last_scale: Cell<f32>,
    last_x_offset: Cell<f32>,
    last_y_offset: Cell<f32>,
    scroll_phase: Cell<TouchPhase>,
    glide_updates_until_coast: Cell<usize>,
    momentum_phase: Cell<ScrollPhase>,
    pending_events: Rc<RefCell<Vec<PlatformInput>>>,
    fast_frame_request: Arc<crate::fast::frame_schedule::FrameRequest>,
}

impl DirectManipulationEventHandler {
    fn new(
        window: HWND,
        scale_factor: Rc<Cell<f32>>,
        pending_events: Rc<RefCell<Vec<PlatformInput>>>,
        fast_frame_request: Arc<crate::fast::frame_schedule::FrameRequest>,
    ) -> Self {
        Self {
            window,
            scale_factor,
            gesture_kind: Cell::new(GestureKind::None),
            last_scale: Cell::new(1.0),
            last_x_offset: Cell::new(0.0),
            last_y_offset: Cell::new(0.0),
            scroll_phase: Cell::new(TouchPhase::Started),
            glide_updates_until_coast: Cell::new(0),
            momentum_phase: Cell::new(ScrollPhase::Began),
            pending_events,
            fast_frame_request,
        }
    }

    fn end_gesture(&self) {
        match self.gesture_kind.replace(GestureKind::None) {
            GestureKind::Scroll => {
                self.push_scroll(Point::default(), TouchPhase::Ended, ScrollPhase::None)
            }
            GestureKind::Coast => {
                self.push_scroll(Point::default(), TouchPhase::Moved, ScrollPhase::Ended)
            }
            GestureKind::Pinch => self.push_pinch(0.0, TouchPhase::Ended),
            GestureKind::None => {}
        }
    }

    fn push_scroll(
        &self,
        delta: Point<Pixels>,
        touch_phase: TouchPhase,
        momentum_phase: ScrollPhase,
    ) {
        let event = ScrollEvent {
            position: self.mouse_position(),
            delta: ScrollDelta::Pixels(delta),
            modifiers: current_modifiers(),
            touch_phase,
            source: ScrollSource::Pointer,
            momentum_phase,
            ..Default::default()
        };
        self.pending_events
            .borrow_mut()
            .push(PlatformInput::Scroll(event));
    }

    fn push_pinch(&self, delta: f32, phase: TouchPhase) {
        let event = PinchEvent {
            position: self.mouse_position(),
            delta,
            modifiers: current_modifiers(),
            phase,
            ..Default::default()
        };
        self.pending_events
            .borrow_mut()
            .push(PlatformInput::Pinch(event));
    }

    fn mouse_position(&self) -> Point<Pixels> {
        let scale_factor = self.scale_factor.get();
        unsafe {
            let mut point: POINT = std::mem::zeroed();
            let _ = GetCursorPos(&mut point);
            let _ = ScreenToClient(self.window, &mut point);
            logical_point(point.x as f32, point.y as f32, scale_factor)
        }
    }
}

impl IDirectManipulationViewportEventHandler_Impl for DirectManipulationEventHandler_Impl {
    fn OnViewportStatusChanged(
        &self,
        viewport: windows_core::Ref<'_, IDirectManipulationViewport>,
        current: DIRECTMANIPULATION_STATUS,
        previous: DIRECTMANIPULATION_STATUS,
    ) -> windows_core::Result<()> {
        if current == previous {
            return Ok(());
        }
        crate::fast::frame_schedule::FrameRequest::request(&self.fast_frame_request);

        // A new gesture interrupted inertia, so end the old sequence.
        if current == DIRECTMANIPULATION_RUNNING && previous == DIRECTMANIPULATION_INERTIA {
            self.end_gesture();
        }

        self.glide_updates_until_coast
            .set(if current == DIRECTMANIPULATION_INERTIA {
                GLIDE_UPDATES_TO_MEASURE_VELOCITY
            } else {
                0
            });

        if current == DIRECTMANIPULATION_READY {
            self.end_gesture();

            // Reset the content transform so the viewport is ready for the next gesture.
            // ZoomToRect triggers a second RUNNING -> READY cycle, so prevent an infinite loop here.
            if self.last_scale.get() != 1.0
                || self.last_x_offset.get() != 0.0
                || self.last_y_offset.get() != 0.0
            {
                if let Some(viewport) = viewport.as_ref() {
                    unsafe {
                        viewport
                            .ZoomToRect(
                                0.0,
                                0.0,
                                DEFAULT_VIEWPORT_SIZE as f32,
                                DEFAULT_VIEWPORT_SIZE as f32,
                                false,
                            )
                            .log_err();
                    }
                }
            }

            self.last_scale.set(1.0);
            self.last_x_offset.set(0.0);
            self.last_y_offset.set(0.0);
        }

        Ok(())
    }

    fn OnViewportUpdated(
        &self,
        _viewport: windows_core::Ref<'_, IDirectManipulationViewport>,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnContentUpdated(
        &self,
        _viewport: windows_core::Ref<'_, IDirectManipulationViewport>,
        content: windows_core::Ref<'_, IDirectManipulationContent>,
    ) -> windows_core::Result<()> {
        let content = content.as_ref().ok_or(E_POINTER)?;

        // Get the 6-element content transform: [scale, 0, 0, scale, tx, ty]
        let mut xform = [0.0f32; 6];
        unsafe {
            content.GetContentTransform(&mut xform)?;
        }

        let scale = xform[0];
        let scale_factor = self.scale_factor.get();
        let x_offset = xform[4] / scale_factor;
        let y_offset = xform[5] / scale_factor;

        if scale == 0.0 {
            return Ok(());
        }

        let last_scale = self.last_scale.get();
        let last_x = self.last_x_offset.get();
        let last_y = self.last_y_offset.get();

        if float_equals(scale, last_scale)
            && float_equals(x_offset, last_x)
            && float_equals(y_offset, last_y)
        {
            return Ok(());
        }

        // Direct Manipulation reports both translation and scale in every content update.
        // Translation values can shift during a pinch due to the zoom center shifting.
        // We classify each gesture as either scroll or pinch and only emit one type of event.
        // We allow Scroll -> Pinch (a pinch can start with a small pan) but not the reverse.
        if !float_equals(scale, 1.0) {
            if self.gesture_kind.get() != GestureKind::Pinch {
                self.end_gesture();
                self.gesture_kind.set(GestureKind::Pinch);
                self.push_pinch(0.0, TouchPhase::Started);
            }
        } else if self.gesture_kind.get() == GestureKind::None {
            self.gesture_kind.set(GestureKind::Scroll);
            self.scroll_phase.set(TouchPhase::Started);
        }

        let delta = point(px(x_offset - last_x), px(y_offset - last_y));
        match self.gesture_kind.get() {
            GestureKind::Scroll => {
                let touch_phase = self.scroll_phase.replace(TouchPhase::Moved);
                self.push_scroll(delta, touch_phase, ScrollPhase::None);
                let remaining = self.glide_updates_until_coast.get();
                self.glide_updates_until_coast
                    .set(remaining.saturating_sub(1));
                if remaining == 1 {
                    self.end_gesture();
                    self.gesture_kind.set(GestureKind::Coast);
                    self.momentum_phase.set(ScrollPhase::Began);
                }
            }
            GestureKind::Coast => {
                let momentum_phase = self.momentum_phase.replace(ScrollPhase::Changed);
                self.push_scroll(delta, TouchPhase::Moved, momentum_phase);
            }
            GestureKind::Pinch => self.push_pinch(scale / last_scale - 1.0, TouchPhase::Moved),
            GestureKind::None => {}
        }

        self.last_scale.set(scale);
        self.last_x_offset.set(x_offset);
        self.last_y_offset.set(y_offset);

        Ok(())
    }
}

fn float_equals(f1: f32, f2: f32) -> bool {
    const EPSILON_SCALE: f32 = 0.00001;
    (f1 - f2).abs() < EPSILON_SCALE * f1.abs().max(f2.abs()).max(EPSILON_SCALE)
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, ffi::c_void, rc::Rc, sync::Arc};

    use gpui::{
        PlatformInput, ScrollDelta,
        ScrollPhase::{self, Began, Changed, Ended as Settled, None as Touching},
        TouchPhase::{self, Ended, Moved, Started},
    };
    use windows::{
        Win32::{
            Foundation::{E_NOTIMPL, HWND, RECT},
            Graphics::DirectManipulation::{
                DIRECTMANIPULATION_INERTIA as INERTIA, DIRECTMANIPULATION_READY as READY,
                DIRECTMANIPULATION_RUNNING as RUNNING, DIRECTMANIPULATION_STATUS,
                IDirectManipulationContent, IDirectManipulationContent_Impl,
                IDirectManipulationViewportEventHandler,
            },
        },
        core::{GUID, IUnknown, Ref, Result, implement},
    };

    use super::DirectManipulationEventHandler;
    use crate::fast::frame_schedule::{FrameRequest, FrameWake};

    #[implement(IDirectManipulationContent)]
    struct PannedContent {
        x: f32,
    }

    impl IDirectManipulationContent_Impl for PannedContent_Impl {
        fn GetContentRect(&self) -> Result<RECT> {
            Err(E_NOTIMPL.into())
        }

        fn SetContentRect(&self, _: *const RECT) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetViewport(&self, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetTag(&self, _: *const GUID, _: *mut *mut c_void, _: *mut u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn SetTag(&self, _: Ref<IUnknown>, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetOutputTransform(&self, _: *mut f32, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetContentTransform(&self, matrix: *mut f32, count: u32) -> Result<()> {
            unsafe { std::slice::from_raw_parts_mut(matrix, count as usize) }
                .copy_from_slice(&[1.0, 0.0, 0.0, 1.0, self.x, 0.0]);
            Ok(())
        }

        fn SyncContentTransform(&self, _: *const f32, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
    }

    enum Step {
        Status(DIRECTMANIPULATION_STATUS),
        Pan(f32),
    }
    use Step::{Pan, Status};

    fn emitted(steps: &[Step]) -> Vec<(TouchPhase, ScrollPhase, f32)> {
        let pending = Rc::default();
        let handler: IDirectManipulationViewportEventHandler = DirectManipulationEventHandler::new(
            HWND::default(),
            Rc::new(Cell::new(1.0)),
            Rc::clone(&pending),
            Arc::new(FrameRequest::new(Arc::new(FrameWake::default()))),
        )
        .into();
        let mut previous = READY;
        for step in steps {
            match *step {
                Status(current) => {
                    unsafe { handler.OnViewportStatusChanged(None, current, previous) }.unwrap();
                    previous = current;
                }
                Pan(x) => {
                    let content: IDirectManipulationContent = PannedContent { x }.into();
                    unsafe { handler.OnContentUpdated(None, &content) }.unwrap();
                }
            }
        }
        pending
            .take()
            .into_iter()
            .map(|event| match event {
                PlatformInput::Scroll(event) => match event.delta {
                    ScrollDelta::Pixels(delta) => {
                        (event.touch_phase, event.momentum_phase, f32::from(delta.x))
                    }
                    ScrollDelta::Lines(_) => panic!("a touchpad pan scrolls by pixels"),
                },
                _ => panic!("a pan only scrolls"),
            })
            .collect()
    }

    #[test]
    fn a_scroll_ends_when_the_fingers_lift_and_inertia_is_momentum() {
        for (case, steps, expected) in [
            (
                "two updates before the lift",
                vec![
                    Status(RUNNING),
                    Pan(10.0),
                    Pan(30.0),
                    Status(INERTIA),
                    Pan(45.0),
                    Pan(55.0),
                    Pan(62.0),
                    Pan(65.0),
                    Status(READY),
                ],
                vec![
                    (Started, Touching, 10.0),
                    (Moved, Touching, 20.0),
                    (Moved, Touching, 15.0),
                    (Moved, Touching, 10.0),
                    (Ended, Touching, 0.0),
                    (Moved, Began, 7.0),
                    (Moved, Changed, 3.0),
                    (Moved, Settled, 0.0),
                ],
            ),
            (
                "one update before the lift",
                vec![
                    Status(RUNNING),
                    Pan(-40.0),
                    Status(INERTIA),
                    Pan(-60.0),
                    Pan(-70.0),
                    Pan(-75.0),
                    Status(READY),
                ],
                vec![
                    (Started, Touching, -40.0),
                    (Moved, Touching, -20.0),
                    (Moved, Touching, -10.0),
                    (Ended, Touching, 0.0),
                    (Moved, Began, -5.0),
                    (Moved, Settled, 0.0),
                ],
            ),
            (
                "no update before the lift",
                vec![
                    Status(RUNNING),
                    Status(INERTIA),
                    Pan(10.0),
                    Pan(25.0),
                    Pan(30.0),
                    Status(READY),
                ],
                vec![
                    (Started, Touching, 10.0),
                    (Moved, Touching, 15.0),
                    (Ended, Touching, 0.0),
                    (Moved, Began, 5.0),
                    (Moved, Settled, 0.0),
                ],
            ),
            (
                "a new touch while coasting",
                vec![
                    Status(RUNNING),
                    Pan(10.0),
                    Status(INERTIA),
                    Pan(20.0),
                    Pan(25.0),
                    Pan(28.0),
                    Status(RUNNING),
                    Pan(40.0),
                    Status(READY),
                ],
                vec![
                    (Started, Touching, 10.0),
                    (Moved, Touching, 10.0),
                    (Moved, Touching, 5.0),
                    (Ended, Touching, 0.0),
                    (Moved, Began, 3.0),
                    (Moved, Settled, 0.0),
                    (Started, Touching, 12.0),
                    (Ended, Touching, 0.0),
                ],
            ),
            (
                "a new touch after one glide update",
                vec![
                    Status(RUNNING),
                    Pan(10.0),
                    Status(INERTIA),
                    Pan(20.0),
                    Status(RUNNING),
                    Pan(30.0),
                    Pan(40.0),
                    Status(READY),
                ],
                vec![
                    (Started, Touching, 10.0),
                    (Moved, Touching, 10.0),
                    (Ended, Touching, 0.0),
                    (Started, Touching, 10.0),
                    (Moved, Touching, 10.0),
                    (Ended, Touching, 0.0),
                ],
            ),
            (
                "one glide update, the viewport reset, then the same again",
                vec![
                    Status(RUNNING),
                    Pan(10.0),
                    Status(INERTIA),
                    Pan(20.0),
                    Status(READY),
                    Status(RUNNING),
                    Pan(0.0),
                    Status(READY),
                    Status(RUNNING),
                    Pan(10.0),
                    Status(INERTIA),
                    Pan(20.0),
                    Status(READY),
                ],
                vec![
                    (Started, Touching, 10.0),
                    (Moved, Touching, 10.0),
                    (Ended, Touching, 0.0),
                    (Started, Touching, 10.0),
                    (Moved, Touching, 10.0),
                    (Ended, Touching, 0.0),
                ],
            ),
        ] {
            assert_eq!(emitted(&steps), expected, "{case}");
        }
    }
}
