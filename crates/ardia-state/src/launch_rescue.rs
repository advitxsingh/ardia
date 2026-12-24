use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::persistence::session::{LoadOptions, LoadReport, SESSION, SessionFiles};
use crate::persistence::{DataDir, Limits, PersistError};
use crate::store::{BrowserStore, load_state, now_ms};

mod sign_out;
pub use sign_out::SignOut;

pub const RECOVERY_FOLDER: &str = "Recovery";
pub const TRIED: &str = "launch-rescue.json";
const GUARD_HAS_SETTLED_AFTER: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardNote {
    pub set_aside: bool,
    pub settled_before: bool,
}

impl GuardNote {
    pub fn from_facts(facts: &Value) -> Option<GuardNote> {
        if facts.get("profileHeldByAnother")?.as_bool()? {
            return None;
        }
        Some(GuardNote {
            set_aside: facts.get("restoreStateSetAside")?.as_bool()?,
            settled_before: facts.get("unfinishedStartsBefore")?.as_u64()? == 0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan<'a> {
    AsUsual,
    LeaveUnloaded,
    Reopen(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SetAside {
    made: SystemTime,
    stamp: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Try {
    stamp: String,
    known: Vec<String>,
}

impl Try {
    fn of(stamp: &str, found: &[SetAside]) -> Try {
        Try {
            stamp: stamp.to_owned(),
            known: found.iter().map(|one| one.stamp.clone()).collect(),
        }
    }

    fn nothing_set_aside_since(&self, found: &[SetAside]) -> bool {
        found.iter().all(|one| self.known.contains(&one.stamp))
    }
}

fn plan<'a>(
    note: GuardNote,
    tried: Option<&Try>,
    found: &'a [SetAside],
    session_saved: bool,
) -> Plan<'a> {
    let chosen = match tried {
        _ if note.settled_before => None,
        None => found.iter().max(),
        Some(tried) if note.set_aside || !tried.nothing_set_aside_since(found) => None,
        Some(tried) => found.iter().find(|one| one.stamp == tried.stamp),
    };
    match chosen {
        None => Plan::AsUsual,
        Some(chosen) if !session_saved => Plan::Reopen(&chosen.stamp),
        Some(_) if tried.is_some() => Plan::LeaveUnloaded,
        Some(_) => Plan::AsUsual,
    }
}

fn is_stamp(name: &str) -> bool {
    let bytes = name.as_bytes();
    let shaped = bytes.len() == 15
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    let within = |at: usize, low: u8, high: u8| {
        let value = (bytes[at] - b'0') * 10 + (bytes[at + 1] - b'0');
        (low..=high).contains(&value)
    };
    shaped
        && within(4, 1, 12)
        && within(6, 1, 31)
        && within(9, 0, 23)
        && within(11, 0, 59)
        && within(13, 0, 59)
}

fn if_there<T>(looked: io::Result<T>) -> io::Result<Option<T>> {
    match looked {
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(None),
        looked => looked.map(Some),
    }
}

fn set_aside_in(folder: &fs::DirEntry) -> Option<(SetAside, Option<io::Error>)> {
    let stamp = folder.file_name().into_string().ok();
    let stamp = stamp.filter(|name| is_stamp(name))?;
    let mut made = SystemTime::now();
    let looked = fs::symlink_metadata(folder.path()).and_then(|about| {
        made = about.modified().unwrap_or(UNIX_EPOCH);
        if !about.is_dir() {
            return Err(io::ErrorKind::NotFound.into());
        }
        fs::symlink_metadata(folder.path().join(SESSION))
    });
    let problem = if_there(looked).transpose()?.err();
    Some((SetAside { made, stamp }, problem))
}

fn set_aside_sessions(dir: &DataDir) -> io::Result<Vec<(SetAside, Option<io::Error>)>> {
    let recovery = dir.root().join(RECOVERY_FOLDER);
    if !if_there(fs::symlink_metadata(&recovery))?.is_some_and(|found| found.is_dir()) {
        return Ok(Vec::new());
    }
    let mut sessions = Vec::new();
    for folder in fs::read_dir(&recovery)? {
        sessions.extend(set_aside_in(&folder?));
    }
    Ok(sessions)
}

fn search(
    dir: &DataDir,
    note: GuardNote,
    tried: Option<&Try>,
    session_saved: bool,
) -> io::Result<(Vec<SetAside>, Vec<SetAside>)> {
    let known = |one: &SetAside| tried.is_some_and(|tried| tried.known.contains(&one.stamp));
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    let mut problems = Vec::new();
    for (one, problem) in set_aside_sessions(dir)? {
        match problem {
            Some(problem) if !known(&one) => {
                unread.push(one);
                problems.push(problem);
            }
            _ => found.push(one),
        }
    }
    let chosen = match plan(note, tried, &found, session_saved) {
        Plan::Reopen(stamp) => found.iter().find(|one| one.stamp == stamp),
        Plan::AsUsual if tried.is_none() => None,
        _ => return Ok((found, unread)),
    };
    match unread.iter().position(|one| Some(one) > chosen) {
        Some(newer) => Err(problems.swap_remove(newer)),
        None => Ok((found, unread)),
    }
}

fn set_aside_session(dir: &DataDir, stamp: &str) -> io::Result<Option<Vec<u8>>> {
    let folder = dir.subfolder(&Path::new(RECOVERY_FOLDER).join(stamp));
    let session = folder.root().join(SESSION);
    let looked = dir.look_again(|| if_there(fs::symlink_metadata(&session)))?;
    Ok(looked.filter(|found| found.is_file()).map(|_| {
        let read = folder.read_again(SESSION, Limits::SESSION.max_bytes);
        read.ok().flatten().unwrap_or_default()
    }))
}

fn tried(dir: &DataDir) -> Option<Try> {
    match dir.read_json(TRIED, Limits::DOCUMENT) {
        Ok(None) => None,
        Ok(Some(doc)) => Some(Try {
            stamp: doc["setAside"].as_str().unwrap_or_default().to_owned(),
            known: crate::json::strings(doc.get("known")),
        }),
        Err(_) => Some(Try::default()),
    }
}

fn reopen(
    dir: &DataDir,
    stamp: &str,
    found: &[SetAside],
    first_try: bool,
    write_session: impl FnOnce(&str) -> Result<bool, PersistError>,
) -> Result<bool, PersistError> {
    let Some(session) = set_aside_session(dir, stamp)? else {
        return Ok(false);
    };
    let Try { stamp, known } = Try::of(stamp, found);
    let memory = json!({ "setAside": stamp, "known": known }).to_string();
    dir.write_atomic(TRIED, memory.as_bytes())?;
    let written = write_session(&String::from_utf8(session).unwrap_or_default());
    if written.is_err() && first_try && !dir.exists(SESSION) {
        let _ = forget_the_try(dir);
    }
    written
}

fn forget_the_try(dir: &DataDir) -> Result<(), PersistError> {
    if dir.exists(TRIED) {
        dir.remove(TRIED)?;
    }
    Ok(())
}

fn forget_if_settled(dir: &DataDir) -> Result<(), PersistError> {
    if sign_out::start_settled(dir)? {
        forget_the_try(dir)?;
    }
    Ok(())
}

fn forget_later(dir: DataDir, wait: Duration) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("ardia-launch-settled".into())
        .spawn(ardia_platform::scheduling::background(move || {
            std::thread::sleep(wait);
            let _ = forget_if_settled(&dir);
        }))
}

fn prepare(dir: &DataDir, note: GuardNote) -> Result<bool, PersistError> {
    prepare_with(dir, note, |session| {
        SessionFiles::new(dir.clone(), SESSION.to_owned()).write_session(session, now_ms())
    })
}

fn prepare_with(
    dir: &DataDir,
    note: GuardNote,
    write_session: impl FnOnce(&str) -> Result<bool, PersistError>,
) -> Result<bool, PersistError> {
    if note.settled_before {
        return forget_the_try(dir).map(|()| false);
    }
    let before = tried(dir);
    let session_saved = dir.exists(SESSION);
    let search_decides = match &before {
        None => !session_saved,
        Some(tried) => !note.set_aside && is_stamp(&tried.stamp),
    };
    if !search_decides {
        return Ok(false);
    }
    let (found, unread) = match dir.look_again(|| search(dir, note, before.as_ref(), session_saved))
    {
        Err(_) if session_saved => return Ok(true),
        looked => looked?,
    };
    match plan(note, before.as_ref(), &found, session_saved) {
        Plan::AsUsual => Ok(false),
        Plan::LeaveUnloaded => Ok(true),
        Plan::Reopen(stamp) => {
            let all = [found.as_slice(), unread.as_slice()].concat();
            reopen(dir, stamp, &all, before.is_none(), write_session)
        }
    }
}

pub struct Opened {
    pub store: BrowserStore,
    pub report: LoadReport,
    pub tabs_unloaded: bool,
    pub problem: Option<PersistError>,
}

pub fn open(dir: DataDir, options: LoadOptions, note: Option<GuardNote>) -> io::Result<Opened> {
    let prepared = note.map_or(Ok(false), |note| prepare(&dir, note));
    let tabs_unloaded = matches!(prepared, Ok(true));
    let problem = prepared.err();
    if note.is_some() && dir.exists(TRIED) {
        let _ = forget_later(dir.clone(), GUARD_HAS_SETTLED_AFTER);
    }
    if !tabs_unloaded {
        let (store, report) = BrowserStore::open(dir, options)?;
        return Ok(Opened {
            store,
            report,
            tabs_unloaded,
            problem,
        });
    }
    let (as_chosen, _, _) = load_state(&dir, options, now_ms());
    let (store, report) = BrowserStore::open(
        dir,
        LoadOptions {
            restore_tabs_unloaded: Some(true),
            ..options
        },
    )?;
    store.edit(|opened| {
        let mut state = opened.clone();
        Arc::make_mut(&mut state.settings).restore_tabs_unloaded =
            as_chosen.settings.restore_tabs_unloaded;
        Some((state, ()))
    });
    Ok(Opened {
        store,
        report,
        tabs_unloaded,
        problem,
    })
}

#[cfg(test)]
mod tests;
