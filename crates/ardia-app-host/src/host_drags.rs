use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_void};
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui_platform::{HostDrag, HostLoop as _};
use serde_json::{Value, json};

use super::TableLoop;

type Listener = Box<dyn FnMut(HostDrag)>;
type Ended = Box<dyn FnOnce()>;

thread_local! {
    static TABLE: RefCell<Weak<TableLoop>> = const { RefCell::new(Weak::new()) };
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
    static FILE_DRAG: RefCell<Option<Ended>> = const { RefCell::new(None) };
    static ENGINE_DRAGS_FILES: Cell<bool> = const { Cell::new(false) };
    static STARTING: Cell<bool> = const { Cell::new(false) };
}

impl TableLoop {
    fn reaches_wayland_engine(&self) -> bool {
        !self.stopped.get() && self.host_call.is_some() && self.wayland_display.is_some()
    }

    fn ask_for_drag(&self) {
        self.call_host("wayland.watchDrags", "{}", 0, dragged);
    }

    pub(super) fn listen_for_drags(&self, listener: Listener) {
        if !self.reaches_wayland_engine() {
            return;
        }
        TABLE.set(self.this.borrow().clone());
        LISTENER.set(Some(listener));
        ENGINE_DRAGS_FILES.set(true);
        self.ask_for_drag();
    }

    pub(super) fn can_drag_files(&self) -> bool {
        self.reaches_wayland_engine() && ENGINE_DRAGS_FILES.get()
    }

    pub(super) fn drag_files(
        &self,
        window: u64,
        origin: u64,
        serial: u32,
        uri_list: String,
        ended: Ended,
    ) -> bool {
        if !self.can_drag_files() || FILE_DRAG.with_borrow(Option::is_some) {
            return false;
        }
        FILE_DRAG.set(Some(ended));
        let args = json!({
            "origin": origin.to_string(),
            "serial": serial.to_string(),
            "uris": uri_list,
        });
        STARTING.set(true);
        self.call_host(
            "wayland.dragFiles",
            &args.to_string(),
            window,
            files_dragged,
        );
        STARTING.set(false);
        FILE_DRAG.with_borrow(Option::is_some)
    }
}

pub(super) fn stop() {
    TABLE.take();
    ENGINE_DRAGS_FILES.set(false);
    drop(LISTENER.take());
    drop(FILE_DRAG.take());
}

fn parse_drag(json: &str) -> Option<HostDrag> {
    let value: Value = serde_json::from_str(json).ok()?;
    let event = value.get("event")?.as_str()?;
    let at = |key| value.get(key).and_then(Value::as_f64).map(|at| at as f32);
    let files = value
        .get("files")
        .and_then(Value::as_i64)
        .and_then(|fd| i32::try_from(fd).ok())
        .filter(|fd| *fd >= 0)
        .map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    match event {
        "enter" => Some(HostDrag::Entered {
            surface: value.get("surface")?.as_str()?.parse().ok()?,
            x: at("x")?,
            y: at("y")?,
            files: files?,
        }),
        "motion" => Some(HostDrag::Moved {
            x: at("x")?,
            y: at("y")?,
        }),
        "leave" => Some(HostDrag::Left),
        "drop" => Some(HostDrag::Dropped),
        _ => None,
    }
}

fn tell(drag: HostDrag) {
    let Some(mut listener) = LISTENER.take() else {
        return;
    };
    if catch_unwind(AssertUnwindSafe(|| listener(drag))).is_err() {
        log::error!("a GPUI drag notice panicked on the engine's loop");
    }
    LISTENER.set(Some(listener));
}

unsafe extern "C" fn dragged(_context: *mut c_void, json: *const c_char) {
    let drag = (!json.is_null())
        .then(|| unsafe { CStr::from_ptr(json) }.to_string_lossy())
        .and_then(|json| parse_drag(&json));
    let Some(drag) = drag else {
        ENGINE_DRAGS_FILES.set(false);
        return;
    };
    let Some(table) = TABLE.with_borrow(Weak::upgrade) else {
        return;
    };
    let rearm = Rc::downgrade(&table);
    table.post_task(
        Duration::ZERO,
        Box::new(move || {
            tell(drag);
            if let Some(table) = rearm.upgrade() {
                table.ask_for_drag();
            }
        }),
    );
}

unsafe extern "C" fn files_dragged(_context: *mut c_void, _json: *const c_char) {
    let Some(ended) = FILE_DRAG.take() else {
        return;
    };
    if STARTING.get() {
        return;
    }
    if let Some(table) = TABLE.with_borrow(Weak::upgrade) {
        table.post_task(Duration::ZERO, ended);
    }
}

#[cfg(test)]
#[path = "host_drags/tests.rs"]
mod tests;
