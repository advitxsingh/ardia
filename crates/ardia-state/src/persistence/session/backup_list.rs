use super::numbering::backup_seq;
use super::{DAILY_BACKUP, MIGRATION_BACKUP, backup_session, plausible};
use crate::model::Millis;
use crate::persistence::DataDir;
use serde_json::{Map, Value};
use std::io;

pub(super) struct Backup {
    pub(super) name: String,
    seq: u64,
    pub(super) at: Millis,
    pub(super) doc: Map<String, Value>,
}

#[derive(Default)]
pub(super) struct Backups {
    pub(super) parsed: Vec<Backup>,
    pub(super) malformed: Vec<(u64, String)>,
    pub(super) unread: Vec<(u64, String, io::Error)>,
}

impl Backups {
    fn read(&mut self, dir: &DataDir, names: impl Iterator<Item = (u64, String)>, now: Millis) {
        for (seq, name) in names {
            match backup_session(dir, &name) {
                Ok(Some((doc, at))) => self.parsed.push(Backup { name, seq, at, doc }),
                Ok(None) => self.malformed.push((seq, name)),
                Err(problem) => self.unread.push((seq, name, problem)),
            }
        }
        self.parsed
            .sort_by_key(|b| std::cmp::Reverse((plausible(b.at, now), b.at, b.seq)));
        self.malformed
            .sort_by_key(|(seq, _)| std::cmp::Reverse(*seq));
        self.unread.sort_by_key(|(seq, ..)| std::cmp::Reverse(*seq));
    }

    fn read_unread(&mut self, dir: &DataDir, now: Millis, in_time: &dyn Fn() -> bool) {
        for (seq, name, problem) in std::mem::take(&mut self.unread) {
            if in_time() {
                self.read(dir, std::iter::once((seq, name)), now);
            } else {
                self.unread.push((seq, name, problem));
            }
        }
    }
}

pub(super) fn backups(dir: &DataDir, prefixes: &[&str], now: Millis) -> io::Result<Backups> {
    let names = dir.try_list("")?.into_iter().filter_map(|name| {
        let seq = prefixes
            .iter()
            .find_map(|prefix| backup_seq(prefix, &name))?;
        Some((seq, name))
    });
    let mut found = Backups::default();
    found.read(dir, names, now);
    Ok(found)
}

pub(super) fn backups_after_waiting(dir: &DataDir, now: Millis) -> io::Result<Backups> {
    let once = dir.without_lock_waits();
    let list = || backups(&once, &[DAILY_BACKUP, MIGRATION_BACKUP], now);
    dir.locks.retry_until(
        list(),
        |found| found.as_ref().is_ok_and(|found| found.unread.is_empty()),
        |found, in_time| match found {
            Ok(listed) => listed.read_unread(&once, now, in_time),
            Err(_) => *found = list(),
        },
    )
}
