use super::*;
use crate::air_traffic;
use crate::omnibox::typed_redirects;
use crate::persistence::documents::{self, BOOKMARKS_CACHE, DOWNLOADS};
use crate::persistence::session::{
    BACKUP_EVERY_MS, LoadOptions, Loaded, SESSION, SessionData, SessionSource, load,
    older_build_document,
};
use crate::persistence::{DataDir, PersistError};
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
type Save = Box<dyn Fn(&DataDir) -> Result<bool, PersistError>>;
type OpenList = fn(&DataDir) -> (usize, Save);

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
    let set = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    set(path, 0o000);
    let path = path.to_path_buf();
    Box::new(move || set(&path, 0o600))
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
        fs::write(dir.path().join(name), text).unwrap();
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
fn a_saved_list_that_fails_to_read_opens_after_a_pause_or_is_kept_aside_once() {
    if reads_anything() {
        return;
    }
    let downloads = json!({
        "version": 3,
        "downloads": [{"id": "a", "state": "finished", "url": "https://x.example/a"}],
    });
    let rules = json!({
        "version": 2,
        "rules": [{
            "id": "r1",
            "enabled": true,
            "from": null,
            "when": {"kind": "any"},
            "profileId": "default",
            "open": "tab",
        }],
    });
    let redirects = json!({
        "version": 1,
        "profiles": {"default": [{"url": "https://a.example/", "targetUrl": "https://b.example/"}]},
    });
    let bookmarks = json!({"version": 1, "trees": {"default": []}});
    let lists: [(&str, String, OpenList); 4] = [
        (DOWNLOADS, downloads.to_string(), |data| {
            let (list, _) = documents::load_downloads(data);
            let found = list.len();
            let save = move |data: &DataDir| {
                documents::save_downloads(data, &list).map(|written| written.is_some())
            };
            (found, Box::new(save))
        }),
        (air_traffic::DOCUMENT, rules.to_string(), |data| {
            let list = documents::load_air_traffic(data);
            let found = list.rules.len();
            let save = move |data: &DataDir| documents::save_air_traffic(data, &list);
            (found, Box::new(save))
        }),
        (typed_redirects::DOCUMENT, redirects.to_string(), |data| {
            let list = documents::load_typed_redirects(data);
            let found = list.profiles().count();
            let save = move |data: &DataDir| documents::save_typed_redirects(data, &list);
            (found, Box::new(save))
        }),
        (BOOKMARKS_CACHE, bookmarks.to_string(), |data| {
            let list = documents::load_bookmarks(data, NOW);
            let found = list.len();
            let save = move |data: &DataDir| documents::save_bookmarks(data, &list);
            (found, Box::new(save))
        }),
    ];
    for (name, text, open_list) in &lists {
        let files = [(*name, text.as_str())];
        let kept = format!("{}-unreadable-", name.trim_end_matches(".json"));
        for lock in LOCKS {
            let locked = unreadable(&files, name, lock, 1, Duration::ZERO);
            let (found, save) = open_list(&locked.data);
            assert_eq!((found, locked.pauses.lock().len()), (1, 1), "{name}");
            assert!(save(&locked.data).unwrap());
            assert!(locked.data.list(&kept).is_empty(), "{name}");

            let locked = unreadable(&files, name, lock, usize::MAX, Duration::ZERO);
            let (found, save) = open_list(&locked.data);
            assert_eq!((found, locked.pauses.lock().len()), (0, PAUSES), "{name}");
            assert!(save(&locked.data).is_err(), "{name}");
            locked.release.lock().take().unwrap()();
            for _ in 0..2 {
                assert!(save(&locked.data).unwrap());
                let aside = locked.data.list(&kept);
                assert_eq!(aside.len(), 1, "{name}");
                let copy = locked.data.read(&aside[0], text.len()).unwrap();
                assert_eq!(copy.as_deref(), Some(text.as_bytes()), "{name}");
            }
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
