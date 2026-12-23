use std::collections::VecDeque;
use std::ffi::CString;
use std::os::fd::IntoRawFd as _;
use std::ptr::NonNull;

use ardia_engine::engine_api::ARDIA_ENGINE_OK;
use gpui_platform::HostWaylandDisplay;

use super::*;

type Reply = unsafe extern "C" fn(*mut c_void, *const c_char);

#[derive(Default)]
struct Engine {
    calls: Vec<(String, Value, u64)>,
    watch: Option<Reply>,
    file_drag: Option<Reply>,
    tasks: VecDeque<(unsafe extern "C" fn(*mut c_void), *mut c_void)>,
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::default();
}

unsafe extern "C" fn call(
    verb: *const c_char,
    args: *const c_char,
    window: u64,
    reply: Reply,
    _context: *mut c_void,
) {
    let verb = unsafe { CStr::from_ptr(verb) }.to_str().unwrap().to_owned();
    let args = serde_json::from_slice(unsafe { CStr::from_ptr(args) }.to_bytes()).unwrap();
    ENGINE.with_borrow_mut(|engine| {
        match verb.as_str() {
            "wayland.watchDrags" => engine.watch = Some(reply),
            "wayland.dragFiles" => engine.file_drag = Some(reply),
            other => panic!("unexpected {other}"),
        }
        engine.calls.push((verb, args, window));
    });
}

unsafe extern "C" fn post(
    _delay: u64,
    task: unsafe extern "C" fn(*mut c_void),
    context: *mut c_void,
) -> i32 {
    ENGINE.with_borrow_mut(|engine| engine.tasks.push_back((task, context)));
    ARDIA_ENGINE_OK
}

unsafe extern "C" fn no_watch(
    _fd: i32,
    _interest: u32,
    _ready: unsafe extern "C" fn(*mut c_void, i32, u32),
    _context: *mut c_void,
) -> u64 {
    0
}

unsafe extern "C" fn no_unwatch(_watch: u64) {}

fn table() -> Rc<TableLoop> {
    ENGINE.take();
    stop();
    let table = Rc::new(TableLoop {
        post_task: post,
        watch_fd: no_watch,
        unwatch_fd: no_unwatch,
        wayland_display: Some(unsafe { HostWaylandDisplay::new(NonNull::dangling()) }),
        set_display_dispatch: None,
        host_call: Some(call),
        detach_window: None,
        stopped: Cell::new(false),
        this: RefCell::new(Weak::new()),
    });
    *table.this.borrow_mut() = Rc::downgrade(&table);
    table
}

fn answer(reply: Reply, json: &str) {
    let json = CString::new(json).unwrap();
    unsafe { reply(std::ptr::null_mut(), json.as_ptr()) };
}

fn drag_over_the_app(json: &str) {
    let reply = ENGINE.with_borrow_mut(|engine| engine.watch.take().expect("the app watches"));
    answer(reply, json);
}

fn run_tasks() {
    while let Some((task, context)) = ENGINE.with_borrow_mut(|engine| engine.tasks.pop_front()) {
        unsafe { task(context) };
    }
}

#[test]
fn a_drag_over_the_apps_surfaces_reaches_gpui_in_order_and_is_watched_again() {
    let table = table();
    let heard: Rc<RefCell<Vec<HostDrag>>> = Rc::default();
    table.watch_drags(Box::new({
        let heard = heard.clone();
        move |drag| heard.borrow_mut().push(drag)
    }));
    let file = std::fs::File::open("/dev/null").unwrap().into_raw_fd();
    drag_over_the_app(&format!(
        r#"{{"event":"enter","surface":"9999999999999999","x":1.5,"y":2,"files":{file}}}"#
    ));
    assert!(heard.borrow().is_empty());
    run_tasks();
    drag_over_the_app(r#"{"event":"motion","surface":"0","x":3,"y":4,"files":-1}"#);
    run_tasks();
    drag_over_the_app(r#"{"event":"drop","surface":"0","x":0,"y":0,"files":-1}"#);
    run_tasks();
    drag_over_the_app(r#"{"event":"leave","surface":"0","x":0,"y":0,"files":-1}"#);
    run_tasks();
    assert!(matches!(
        heard.borrow().as_slice(),
        [
            HostDrag::Entered {
                surface: 9999999999999999,
                x: 1.5,
                y: 2.,
                ..
            },
            HostDrag::Moved { x: 3., y: 4. },
            HostDrag::Dropped,
            HostDrag::Left,
        ]
    ));
    assert!(ENGINE.with_borrow(|engine| engine.watch.is_some()));
    assert!(table.can_start_file_drag());
}

#[test]
fn an_engine_that_cannot_watch_drags_is_never_asked_to_drag_files() {
    let table = table();
    table.watch_drags(Box::new(|_| {}));
    drag_over_the_app(r#"{"error":"unsupported"}"#);
    run_tasks();
    assert!(!table.can_start_file_drag());
    assert!(!table.start_file_drag(7, 8, 9, "file:///a\r\n".into(), Box::new(|| {})));
    assert!(ENGINE.with_borrow(|engine| engine.watch.is_none() && engine.calls.len() == 1));
}

#[test]
fn a_file_drag_ends_once_on_a_later_turn_of_the_engines_loop() {
    let table = table();
    table.watch_drags(Box::new(|_| {}));
    let ended: Rc<Cell<u32>> = Rc::default();
    let start = || {
        let ended = ended.clone();
        table.start_file_drag(
            7,
            8,
            9,
            "file:///a%20b\r\n".into(),
            Box::new(move || ended.set(ended.get() + 1)),
        )
    };
    assert!(start());
    assert!(!start(), "one drag at a time");
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.calls.last().cloned()),
        Some((
            "wayland.dragFiles".into(),
            json!({"origin": "8", "serial": "9", "uris": "file:///a%20b\r\n"}),
            7
        ))
    );
    let reply = ENGINE.with_borrow_mut(|engine| engine.file_drag.take().unwrap());
    answer(reply, r#"{"surface":"0","x":0,"y":0}"#);
    assert_eq!(ended.get(), 0);
    run_tasks();
    assert_eq!(ended.get(), 1);
    assert!(start());
}
