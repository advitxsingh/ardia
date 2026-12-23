use super::SessionFiles;
use std::collections::HashSet;

const MAX_BACKUP_SEQ: u64 = 9_999_999_999_999_999;

pub(super) fn backup_seq(prefix: &str, name: &str) -> Option<u64> {
    let digits = name.strip_prefix(prefix)?.strip_suffix(".json")?;
    let plain = (1..=16).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| digits.parse().ok()).flatten()
}

pub(super) fn next_seq(used: &HashSet<u64>) -> u64 {
    let after_newest = used.iter().max().map_or(1, |m| m.saturating_add(1));
    if after_newest <= MAX_BACKUP_SEQ {
        return after_newest;
    }
    (1..=MAX_BACKUP_SEQ)
        .find(|seq| !used.contains(seq))
        .unwrap_or(after_newest)
}

impl SessionFiles {
    pub(super) fn used_seqs(&self, prefix: &str) -> std::io::Result<HashSet<u64>> {
        let names = self.dir.try_list(prefix)?;
        Ok(names.iter().filter_map(|n| backup_seq(prefix, n)).collect())
    }
}
