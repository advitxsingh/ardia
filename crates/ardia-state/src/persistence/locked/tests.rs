use super::*;
use crate::launch_rescue::{self, GuardNote, RECOVERY_FOLDER};
use crate::persistence::DataDir;
use crate::persistence::session::{
    BACKUP_EVERY_MS, LoadOptions, Loaded, SESSION, SessionData, SessionSource, load,
    older_build_document,
};
use parking_lot::Mutex;
use serde_json::json;
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;

const NOW: i64 = 1_795_656_501_578;
const BACKUP: &str = "session-backup-1.json";
const RECOVERY: &str = "session-recovery.json";

thread_local! {
    static TRIES: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn tried(path: &Path) {
    TRIES.with_borrow_mut(|tries| tries.push(path.to_path_buf()));
}

type Release = Box<dyn FnOnce() + Send>;
type Lock = fn(&Path) -> Release;
type Place = fn(&Path);

#[cfg(windows)]
fn whole_file(path: &Path) -> Release {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    let file = options.read(true).share_mode(0).open(path).unwrap();
    Box::new(move || drop(file))
}

#[cfg(windows)]
fn every_byte(path: &Path) -> Release {
    let file = File::open(path).unwrap();
    file.lock().unwrap();
    Box::new(move || file.unlock().unwrap())
}

#[cfg(windows)]
const LOCKS: [(Lock, i32); 2] = [(whole_file, 32), (every_byte, 33)];
#[cfg(windows)]
const HELD: fn(&io::Error) -> bool = platform::held_by_another_program;

#[cfg(unix)]
fn no_access(path: &Path) -> Release {
    use std::os::unix::fs::PermissionsExt;
    let before = fs::metadata(path).unwrap().permissions();
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    let path = path.to_path_buf();
    Box::new(move || fs::set_permissions(&path, before).unwrap())
}

#[cfg(unix)]
const LOCKS: [(Lock, i32); 1] = [(no_access, libc::EACCES)];
#[cfg(unix)]
const HELD: fn(&io::Error) -> bool = |e| e.kind() == io::ErrorKind::PermissionDenied;

fn session(name: &str) -> String {
    json!({
        "version": 11,
        "profiles": {"default": {"id": "default", "name": "Personal", "color": "plum", "createdAt": 0}},
        "profileOrder": ["default"],
        "windows": [{
            "id": "w1",
            "kind": "main",
            "profileId": "default",
            "tabIds": ["t1"],
            "activeTabIds": {"default": "t1"},
            "createdAt": 1,
        }],
        "windowOrder": ["w1"],
        "tabs": [{
            "id": "t1",
            "windowId": "w1",
            "profileId": "default",
            "url": format!("https://{name}.example/"),
            "title": name,
            "page": {"kind": "idle"},
            "createdAt": 1,
            "lastActiveAt": 2,
        }],
    })
    .to_string()
}

fn backup(name: &str) -> String {
    let at = NOW - BACKUP_EVERY_MS / 2;
    format!("{{\"backupAt\":{at},\"session\":{}}}", session(name))
}

struct Locked {
    _dir: tempfile::TempDir,
    data: DataDir,
    release: Arc<Mutex<Option<Release>>>,
    pauses: Arc<Mutex<Vec<Duration>>>,
}

fn clock(
    pauses: &Arc<Mutex<Vec<Duration>>>,
    slow: Duration,
) -> Arc<dyn Fn() -> Instant + Send + Sync> {
    let (pauses, begun) = (Arc::clone(pauses), Instant::now());
    Arc::new(move || {
        let paused: Duration = pauses.lock().iter().sum();
        begun + paused + slow * TRIES.with_borrow(Vec::len) as u32
    })
}

fn locked(files: &[(&str, &str)], name: &str, lock: (Lock, i32), released_at: usize) -> Locked {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let path = dir.path().join(name);
    let release = Arc::new(Mutex::new(Some((lock.0)(&path))));
    assert_eq!(fs::read(&path).unwrap_err().raw_os_error(), Some(lock.1));
    let pauses = Arc::new(Mutex::new(Vec::new()));
    let mut data = DataDir::new(dir.path());
    let (held, seen) = (Arc::clone(&release), Arc::clone(&pauses));
    data.locks = LockWait {
        held: HELD,
        pause: Arc::new(move |pause| {
            let mut seen = seen.lock();
            seen.push(pause);
            if seen.len() == released_at
                && let Some(release) = held.lock().take()
            {
                release();
            }
        }),
        clock: clock(&pauses, Duration::ZERO),
    };
    Locked {
        _dir: dir,
        data,
        release,
        pauses,
    }
}

fn unreadable(
    files: &[(&str, &str)],
    name: &str,
    lock: (Lock, i32),
    released_at: usize,
    slow: Duration,
) -> Locked {
    let mut locked = locked(files, name, lock, released_at);
    locked.data.locks.held = |_| false;
    locked.data.locks.clock = clock(&locked.pauses, slow);
    TRIES.set(Vec::new());
    locked
}

#[cfg(unix)]
fn reads_anything() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
fn reads_anything() -> bool {
    false
}

fn open(data: &DataDir) -> (String, Loaded<SessionData>) {
    let loaded = load(data, LoadOptions::default(), NOW, |data| (data, 0));
    assert_eq!(loaded.report.dropped_rows, 0);
    let url = loaded.value.tabs.values().next().unwrap().url.clone();
    (url, loaded)
}

#[test]
fn a_session_locked_for_a_moment_still_opens_and_is_not_replaced() {
    let (newest, older) = (session("newest"), backup("older"));
    let files = [(SESSION, newest.as_str()), (BACKUP, older.as_str())];
    for lock in LOCKS {
        for released_at in [1, PAUSES / 2, PAUSES] {
            let locked = locked(&files, SESSION, lock, released_at);
            let (url, mut loaded) = open(&locked.data);
            assert_eq!(url, "https://newest.example/");
            assert_eq!(loaded.report.source, SessionSource::Primary);
            assert_eq!(locked.pauses.lock().len(), released_at);
            loaded.files.save(&session("next"), NOW).unwrap();
            assert!(locked.data.list("session-unreadable-").is_empty());
        }
    }
}

#[test]
fn a_lock_that_outlasts_the_wait_opens_the_backup_and_keeps_the_session_aside() {
    let (newest, older) = (session("newest"), backup("older"));
    let files = [(SESSION, newest.as_str()), (BACKUP, older.as_str())];
    for lock in LOCKS {
        let locked = locked(&files, SESSION, lock, usize::MAX);
        let (url, mut loaded) = open(&locked.data);
        assert_eq!(url, "https://older.example/");
        assert_eq!(loaded.report.problem, Some("unreadable"));
        let waited: Duration = locked.pauses.lock().iter().sum();
        assert_eq!(waited, Duration::from_secs(1));
        assert!(loaded.files.save(&session("next"), NOW).is_err());
        locked.release.lock().take().unwrap()();
        loaded.files.save(&session("next"), NOW).unwrap();
        let aside = locked.data.list("session-unreadable-");
        assert_eq!(aside.len(), 1);
        let kept = locked.data.read(&aside[0], newest.len()).unwrap();
        assert_eq!(kept, Some(newest.clone().into_bytes()));
    }
}

#[test]
fn backups_and_the_recovery_file_wait_out_a_lock_too() {
    let (recovery, older) = (session("recovery"), backup("older"));
    for lock in LOCKS {
        for (name, text) in [(RECOVERY, &recovery), (BACKUP, &older)] {
            let files = [(SESSION, "{ cut"), (name, text.as_str())];
            let locked = locked(&files, name, lock, 2);
            let (_, loaded) = open(&locked.data);
            assert!(
                matches!(&loaded.report.source, SessionSource::Backup { name: opened, .. } if opened == name)
            );
            assert_eq!(locked.pauses.lock().len(), 2);
        }
    }
}

#[test]
fn a_session_file_that_fails_to_read_for_a_moment_still_opens() {
    if reads_anything() {
        return;
    }
    let (newest, older, older_build) = (session("newest"), backup("older"), older_build_document());
    let recovery = SessionSource::Backup {
        name: RECOVERY.to_owned(),
        age_days: 0,
    };
    for (first, name, source) in [
        (newest.as_str(), SESSION, SessionSource::Primary),
        (
            "{\"version\":999}",
            older_build.as_str(),
            SessionSource::OlderBuild,
        ),
        ("{ cut", RECOVERY, recovery),
    ] {
        let files = [
            (SESSION, first),
            (name, newest.as_str()),
            (BACKUP, older.as_str()),
        ];
        for lock in LOCKS {
            for released_at in [1, PAUSES] {
                let locked = unreadable(&files, name, lock, released_at, Duration::ZERO);
                let (url, mut loaded) = open(&locked.data);
                assert_eq!(url, "https://newest.example/");
                assert_eq!(loaded.report.source, source);
                assert_eq!(locked.pauses.lock().len(), released_at);
                loaded.files.save(&session("next"), NOW).unwrap();
                let aside = locked.data.list("session-unreadable-");
                assert_eq!(aside.len(), usize::from(name == RECOVERY));
            }
        }
    }
}

#[test]
fn a_session_that_never_reads_is_not_tried_past_the_limit() {
    if reads_anything() {
        return;
    }
    assert_eq!(LIMIT, Duration::from_secs(1));
    let (newest, older) = (session("newest"), backup("older"));
    let files = [(SESSION, newest.as_str()), (BACKUP, older.as_str())];
    for lock in LOCKS {
        for (slow, tries) in [
            (Duration::ZERO, PAUSES + 1),
            (Duration::from_millis(300), 4),
            (Duration::from_secs(10), 2),
        ] {
            let locked = unreadable(&files, SESSION, lock, usize::MAX, slow);
            let (url, loaded) = open(&locked.data);
            assert_eq!(url, "https://older.example/");
            assert_eq!(loaded.report.problem, Some("unreadable"));
            let session = locked.data.path(SESSION).unwrap();
            let tried = TRIES.take().iter().filter(|path| **path == session).count();
            assert_eq!(tried, tries, "{slow:?}");
            assert_eq!(*locked.pauses.lock(), vec![PAUSE; tries - 1]);
            locked.release.lock().take().unwrap()();
        }
    }
}

#[test]
fn a_set_aside_session_is_read_again_before_a_backup_opens_instead() {
    if reads_anything() {
        return;
    }
    let (newest, older) = (session("newest"), backup("older"));
    let aside = format!("{RECOVERY_FOLDER}/20261222-081500/{SESSION}");
    let files = [(aside.as_str(), newest.as_str()), (BACKUP, older.as_str())];
    let just_set_aside = GuardNote {
        set_aside: true,
        settled_before: false,
    };
    for lock in LOCKS {
        for (released_at, pauses, url, source) in [
            (1, 1, "https://newest.example/", SESSION),
            (usize::MAX, PAUSES, "https://older.example/", BACKUP),
        ] {
            let locked = unreadable(&files, &aside, lock, released_at, Duration::ZERO);
            let dir = locked.data.clone();
            let opened =
                launch_rescue::open(dir, LoadOptions::default(), Some(just_set_aside)).unwrap();
            assert_eq!(locked.pauses.lock().len(), pauses);
            let from = match &opened.report.source {
                SessionSource::Primary => SESSION,
                SessionSource::Backup { name, .. } => name.as_str(),
                other => panic!("opened {other:?}"),
            };
            assert_eq!(from, source);
            assert!(opened.tabs_unloaded);
            let state = opened.store.snapshot();
            let urls = state.tabs.values().map(|tab| tab.url.as_str());
            let saved: Vec<&str> = urls.filter(|url| !url.is_empty()).collect();
            assert_eq!(saved, [url]);
            let release = locked.release.lock().take();
            if let Some(release) = release {
                release();
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn a_failed_search_for_the_set_aside_session_is_not_an_empty_one() {
    if reads_anything() {
        return;
    }
    let [older, newest, later] = ["20261221-081500", "20261222-081500", "20261223-081500"]
        .map(|stamp| format!("{RECOVERY_FOLDER}/{stamp}"));
    let sessions = [&older, &newest].map(|folder| format!("{folder}/{SESSION}"));
    let texts = [session("older"), session("newest")];
    let files = [
        (sessions[0].as_str(), texts[0].as_str()),
        (sessions[1].as_str(), texts[1].as_str()),
    ];
    for (folder, released_at, pauses, reopens) in [
        (newest.as_str(), 1, 1, true),
        (RECOVERY_FOLDER, 1, 1, true),
        (newest.as_str(), usize::MAX, PAUSES, false),
        (RECOVERY_FOLDER, usize::MAX, PAUSES, false),
        (older.as_str(), usize::MAX, 0, true),
    ] {
        let locked = unreadable(&files, folder, LOCKS[0], released_at, Duration::ZERO);
        let start = |set_aside| {
            let note = GuardNote {
                set_aside,
                settled_before: false,
            };
            launch_rescue::open(locked.data.clone(), LoadOptions::default(), Some(note)).unwrap()
        };
        let opened = start(true);
        assert_eq!(locked.pauses.lock().len(), pauses, "{folder}");
        assert_eq!(opened.problem.is_none(), reopens, "{folder}");
        assert_eq!(opened.tabs_unloaded, reopens, "{folder}");
        assert_eq!(locked.data.exists(launch_rescue::TRIED), reopens);
        let state = opened.store.snapshot();
        let urls = state.tabs.values().map(|tab| tab.url.as_str());
        let saved: Vec<&str> = urls.filter(|url| !url.is_empty()).collect();
        let expected: &[&str] = if reopens {
            &["https://newest.example/"]
        } else {
            &[]
        };
        assert_eq!(saved, expected, "{folder}");
        drop(opened);
        let release = locked.release.lock().take();
        if let Some(release) = release {
            release();
        }
        if !reopens {
            continue;
        }
        fs::create_dir(locked.data.root().join(&later)).unwrap();
        for (folder, pauses) in [
            (older.as_str(), 0),
            (newest.as_str(), 0),
            (later.as_str(), 0),
            (RECOVERY_FOLDER, PAUSES),
        ] {
            locked.pauses.lock().clear();
            let release = no_access(&locked.data.root().join(folder));
            assert!(start(false).tabs_unloaded, "{folder}");
            assert_eq!(locked.pauses.lock().len(), pauses, "{folder}");
            release();
        }
    }
}

#[cfg(unix)]
#[test]
fn a_session_that_fails_to_read_then_is_locked_and_vanishes_opens_the_backup() {
    if reads_anything() {
        return;
    }
    let (newest, older) = (session("newest"), backup("older"));
    let files = [(SESSION, newest.as_str()), (BACKUP, older.as_str())];
    let mut locked = unreadable(&files, SESSION, LOCKS[0], usize::MAX, Duration::ZERO);
    let (path, pauses) = (locked.data.path(SESSION).unwrap(), Mutex::new(0));
    locked.data.locks.held = |e| e.raw_os_error() == Some(libc::ELOOP);
    locked.data.locks.pause = Arc::new(move |_| {
        let mut pauses = pauses.lock();
        *pauses += 1;
        if *pauses <= 2 {
            fs::remove_file(&path).unwrap();
        }
        if *pauses == 1 {
            std::os::unix::fs::symlink(&path, &path).unwrap();
        }
    });
    let (url, loaded) = open(&locked.data);
    assert!(!locked.data.exists(SESSION));
    assert_eq!(url, "https://older.example/");
    assert_eq!(loaded.report.problem, Some("unreadable"));
}

#[test]
fn a_damaged_missing_or_irregular_session_is_not_waited_for() {
    let cases: [(Place, Option<&str>); 3] = [
        (|path| fs::write(path, "{ cut").unwrap(), Some("invalid")),
        (|path| fs::create_dir(path).unwrap(), Some("unreadable")),
        (|_| {}, None),
    ];
    for (place, problem) in cases {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(BACKUP), backup("older")).unwrap();
        place(&dir.path().join(SESSION));
        let mut data = DataDir::new(dir.path());
        data.locks.pause = Arc::new(move |_| panic!("waited for {problem:?}"));
        let loaded = load(&data, LoadOptions::default(), NOW, |data| (data, 0));
        assert_eq!(loaded.report.problem, problem);
        let fresh = loaded.report.source == SessionSource::Fresh;
        assert_eq!(fresh, problem.is_none());
    }
}

#[test]
fn only_a_windows_lock_is_waited_out() {
    let wait = LockWait {
        held: platform::held_by_another_program,
        pause: Arc::new(|_| {}),
        ..LockWait::default()
    };
    for code in 0..2000 {
        let mut attempts = 0;
        let outcome = wait.retry(|| {
            attempts += 1;
            Err::<(), _>(io::Error::from_raw_os_error(code))
        });
        assert_eq!(outcome.unwrap_err().raw_os_error(), Some(code));
        let waits = cfg!(windows) && matches!(code, 32 | 33);
        assert_eq!(attempts, if waits { PAUSES + 1 } else { 1 }, "error {code}");
    }
}
