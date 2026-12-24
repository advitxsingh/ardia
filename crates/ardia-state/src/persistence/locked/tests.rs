use super::*;
use crate::persistence::DataDir;
use crate::persistence::session::{
    BACKUP_EVERY_MS, DAILY_BACKUPS_KEPT, LoadOptions, Loaded, SESSION, SessionData, SessionFiles,
    SessionSource, load,
};
use crate::persistence::test_support::TRIES;
use parking_lot::Mutex;
use serde_json::json;
use std::fs;

const NOW: i64 = 1_795_656_501_578;
const BACKUP: &str = "session-backup-1.json";
const RECOVERY: &str = "session-recovery.json";

type Release = Box<dyn FnOnce() + Send>;
type Lock = fn(&Path) -> Release;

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
fn with_mode(path: &Path, held: u32, released: u32) -> Release {
    use std::os::unix::fs::PermissionsExt;
    let set = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    set(path, held);
    let path = path.to_path_buf();
    Box::new(move || set(&path, released))
}

#[cfg(unix)]
fn no_access(path: &Path) -> Release {
    with_mode(path, 0o000, 0o600)
}

#[cfg(unix)]
fn unlistable(path: &Path) -> Release {
    with_mode(path, 0o300, 0o700)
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
    held: Arc<Mutex<Vec<(usize, Release)>>>,
    pauses: Arc<Mutex<Vec<Duration>>>,
}

impl Locked {
    fn release(&self) {
        let held = std::mem::take(&mut *self.held.lock());
        held.into_iter().for_each(|(_, release)| release());
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        self.release();
    }
}

fn locked(files: &[(&str, &str)], name: &str, lock: (Lock, i32), released_at: usize) -> Locked {
    holding(files, &[(name, lock, released_at)], Duration::ZERO)
}

fn holding(files: &[(&str, &str)], holds: &[(&str, (Lock, i32), usize)], slow: Duration) -> Locked {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
    }
    let held = Arc::new(Mutex::new(Vec::new()));
    for (name, (lock, code), released_at) in holds {
        let path = dir.path().join(name);
        held.lock().push((*released_at, lock(&path)));
        assert_eq!(fs::read(&path).unwrap_err().raw_os_error(), Some(*code));
    }
    let pauses = Arc::new(Mutex::new(Vec::<Duration>::new()));
    let mut data = DataDir::new(dir.path());
    let (holding, seen) = (Arc::clone(&held), Arc::clone(&pauses));
    let (paused, begun) = (Arc::clone(&pauses), Instant::now());
    data.locks = LockWait {
        held: HELD,
        pause: Arc::new(move |pause| {
            let mut seen = seen.lock();
            seen.push(pause);
            let mut holding = holding.lock();
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut *holding)
                .into_iter()
                .partition(|(released_at, _)| *released_at == seen.len());
            *holding = later;
            due.into_iter().for_each(|(_, release)| release());
        }),
        clock: Arc::new(move || {
            let paused: Duration = paused.lock().iter().sum();
            begun + paused + slow * TRIES.with_borrow(Vec::len) as u32
        }),
    };
    Locked {
        _dir: dir,
        data,
        held,
        pauses,
    }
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
        locked.release();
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

#[cfg(unix)]
#[test]
fn a_damaged_session_waits_for_backups_that_can_t_be_listed_yet() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let older = backup("older");
    let files = [(SESSION, "{broken"), (BACKUP, older.as_str())];
    let folder = (unlistable as Lock, libc::EACCES);
    let opened = |data: &DataDir| {
        let (url, loaded) = open(data);
        assert_eq!(url, "https://older.example/");
        let name = BACKUP.to_owned();
        let source = SessionSource::Backup { name, age_days: 0 };
        assert_eq!(loaded.report.source, source);
        assert_eq!(loaded.report.backups_unlisted, None);
    };
    let unlisted = |released_at| {
        let mut locked = locked(&files, "", folder, released_at);
        locked.data.locks.held = platform::held_by_another_program;
        locked
    };
    for released_at in 1..=PAUSES {
        let locked = unlisted(released_at);
        opened(&locked.data);
        assert_eq!(locked.pauses.lock().len(), released_at);
    }
    let locked = unlisted(usize::MAX);
    let fresh = load(&locked.data, LoadOptions::default(), NOW, |data| (data, 0));
    assert_eq!(fresh.report.source, SessionSource::Fresh);
    assert!(fresh.report.problem.is_some());
    assert!(fresh.report.backups_unlisted.is_some());
    let waited: Duration = locked.pauses.lock().iter().sum();
    assert_eq!(waited, Duration::from_secs(1));
    locked.release();
    opened(&locked.data);
}

#[test]
fn a_damaged_session_waits_for_its_newest_backup_to_be_readable() {
    #[cfg(unix)]
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (newer, newest) = ("session-backup-2.json", "session-backup-3.json");
    let texts = ["older", "newer", "newest"].map(backup);
    let files = [
        (SESSION, "{broken"),
        (BACKUP, texts[0].as_str()),
        (newer, texts[1].as_str()),
        (newest, texts[2].as_str()),
    ];
    for lock in LOCKS {
        let unread = |released_at| {
            let mut locked = locked(&files, newest, lock, released_at);
            locked.data.locks.held = platform::held_by_another_program;
            locked
        };
        for released_at in [1, PAUSES] {
            let locked = unread(released_at);
            let (url, loaded) = open(&locked.data);
            assert_eq!(url, "https://newest.example/");
            assert!(loaded.report.backups_unread.is_empty());
            assert_eq!(locked.pauses.lock().len(), released_at);
        }
        let locked = unread(usize::MAX);
        let release_newer = (lock.0)(&locked.data.path(newer).unwrap());
        let (url, loaded) = open(&locked.data);
        release_newer();
        assert_eq!(url, "https://older.example/");
        let problem = io::Error::from_raw_os_error(lock.1).to_string();
        let reported = [newest, newer].map(|name| (name.to_owned(), problem.clone()));
        assert_eq!(loaded.report.backups_unread, reported);
        let waited: Duration = locked.pauses.lock().iter().sum();
        assert_eq!(waited, Duration::from_secs(1));
    }
}

#[cfg(unix)]
#[test]
fn slow_tries_share_one_limit_and_every_backup_is_read_once() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (newer, newest) = ("session-backup-2.json", "session-backup-3.json");
    let texts = ["older", "newer", "newest"].map(backup);
    let files = [
        (SESSION, "{broken"),
        (BACKUP, texts[0].as_str()),
        (newer, texts[1].as_str()),
        (newest, texts[2].as_str()),
    ];
    let (listing, never) = ("", usize::MAX);
    let (slow, instant) = (Duration::from_secs(10), Duration::ZERO);
    for (holds, cost, tries, unread, opened) in [
        (
            vec![(newer, never), (newest, never)],
            slow,
            [1, 2, 1],
            vec![newest, newer],
            Some("older"),
        ),
        (vec![(listing, never)], slow, [2, 0, 0], vec![], None),
        (
            vec![(listing, 1), (newest, never)],
            slow,
            [2, 1, 1],
            vec![newest],
            Some("newer"),
        ),
        (
            vec![(listing, PAUSES / 2), (newest, PAUSES)],
            instant,
            [PAUSES / 2 + 1, PAUSES / 2 + 1, 1],
            vec![],
            Some("newest"),
        ),
    ] {
        let holds: Vec<(&str, (Lock, i32), usize)> = holds
            .into_iter()
            .map(|(name, released_at)| {
                let lock: Lock = if name == listing {
                    unlistable
                } else {
                    no_access
                };
                (name, (lock, libc::EACCES), released_at)
            })
            .collect();
        let mut held = holding(&files, &holds, cost);
        held.data.locks.held = platform::held_by_another_program;
        TRIES.set(Vec::new());
        let loaded = load(&held.data, LoadOptions::default(), NOW, |data| (data, 0));
        let tried = TRIES.take();
        let counted = [listing, newest, newer]
            .map(|name| tried.iter().filter(|t| t.as_str() == name).count());
        assert_eq!(counted, tries);
        let report = &loaded.report;
        let left: Vec<&str> = report
            .backups_unread
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(left, unread);
        assert_eq!(report.backups_unlisted.is_some(), opened.is_none());
        let url = loaded.value.tabs.values().next().map(|tab| tab.url.clone());
        assert_eq!(url, opened.map(|name| format!("https://{name}.example/")));
    }
}

#[test]
fn pruning_keeps_a_backup_that_can_t_be_read() {
    #[cfg(unix)]
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let text = backup("older");
    let names: Vec<String> = (1..=DAILY_BACKUPS_KEPT + 1)
        .map(|n| format!("session-backup-{n}.json"))
        .collect();
    let backups: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), text.as_str())).collect();
    for lock in LOCKS {
        let locked = locked(&backups, BACKUP, lock, usize::MAX);
        let mut files = SessionFiles::new(locked.data.clone(), SESSION.to_owned());
        files.save(&session("next"), NOW + BACKUP_EVERY_MS).unwrap();
        let left = locked.data.list("session-backup-");
        assert!(left.contains(&names[0]));
        assert!(!left.contains(&names[1]));
        assert_eq!(left.len(), DAILY_BACKUPS_KEPT + 1);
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
