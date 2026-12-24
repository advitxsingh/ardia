use std::path::{Path, PathBuf};

use ardia_import_core::BookmarkNode;
use ardia_state::import::{BookmarkSource, import_bookmarks_bytes};
use serde_json::Value;

use crate::plist::{COCOA_EPOCH_SECONDS, Plist, parse_binary};
use crate::sqlite::Snapshot;
use crate::{Credential, HistoryEntry, is_web_url};

pub const FULL_DISK_ACCESS_NEEDED: &str = "Ardia needs Full Disk Access to read Safari's data.";
pub const NOT_AN_EXPORT: &str =
    "This doesn't look like a Safari export. Choose the .zip file Safari saved.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SafariProfile {
    pub name: Option<String>,
    pub history: Vec<HistoryEntry>,
    pub extensions: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SafariData {
    pub bookmarks: Option<BookmarkNode>,
    pub credentials: Vec<Credential>,
    pub cards: Vec<crate::ImportedCard>,
    pub profiles: Vec<SafariProfile>,
    pub unread: Vec<&'static str>,
}

impl SafariData {
    pub fn history(&self) -> Vec<HistoryEntry> {
        self.profiles
            .iter()
            .find(|p| p.name.is_none())
            .or_else(|| self.profiles.first())
            .map(|p| p.history.clone())
            .unwrap_or_default()
    }

    fn lose(&mut self, kind: &'static str) {
        if !self.unread.contains(&kind) {
            self.unread.push(kind);
        }
    }

    fn profile_mut(&mut self, name: Option<String>) -> &mut SafariProfile {
        match self.profiles.iter().position(|p| p.name == name) {
            Some(index) => &mut self.profiles[index],
            None => {
                self.profiles.push(SafariProfile {
                    name,
                    ..SafariProfile::default()
                });
                self.profiles.last_mut().expect("just pushed")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafariTab {
    pub url: String,
    pub title: String,
    pub window: usize,
    pub active: bool,
}

pub fn tabs(file: &Path) -> Vec<SafariTab> {
    let Some(top) = crate::pulse::read(file)
        .ok()
        .and_then(|bytes| parse_binary(&bytes))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (window, entry) in top
        .get("SessionWindows")
        .map(Plist::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let selected = entry
            .get("SelectedTabIndex")
            .and_then(Plist::as_int)
            .unwrap_or(0);
        for (index, tab) in entry
            .get("TabStates")
            .map(Plist::as_array)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let Some(url) = tab
                .get("TabURL")
                .and_then(Plist::as_str)
                .filter(|u| is_web_url(u))
            else {
                continue;
            };
            out.push(SafariTab {
                url: url.to_owned(),
                title: tab
                    .get("TITLE")
                    .and_then(Plist::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                window,
                active: index as i64 == selected,
            });
        }
    }
    out
}

pub fn directory(home: &Path) -> PathBuf {
    home.join("Library/Safari")
}

pub fn has_access(home: &Path) -> bool {
    let dir = directory(home);
    ["Bookmarks.plist", "History.db"]
        .iter()
        .map(|name| dir.join(name))
        .filter(|file| file.exists())
        .any(|file| std::fs::File::open(file).is_ok())
}

fn role(mut node: BookmarkNode, source: &Plist) -> BookmarkNode {
    let id = source
        .get("WebBookmarkIdentifier")
        .or_else(|| source.get("Title"))
        .and_then(Plist::as_str)
        .unwrap_or_default();
    let (role, title) = match id {
        "BookmarksBar" => ("toolbar", Some("Bookmarks Bar")),
        "BookmarksMenu" => ("menu", Some("Bookmarks Menu")),
        "com.apple.ReadingList" => ("readingList", Some("Reading List")),
        _ => ("other", None),
    };
    node.role = Some(role.to_owned());
    if let Some(title) = title {
        node.title = title.to_owned();
    }
    node
}

fn bookmark(source: &Plist) -> Option<BookmarkNode> {
    bookmark_at(source, 0)
}

fn bookmark_at(source: &Plist, depth: usize) -> Option<BookmarkNode> {
    if depth >= 64 {
        return None;
    }
    match source.get("WebBookmarkType").and_then(Plist::as_str)? {
        "WebBookmarkTypeLeaf" => {
            let url = source
                .get("URLString")
                .and_then(Plist::as_str)
                .filter(|u| !u.is_empty())?;
            let title = source
                .get("URIDictionary")
                .and_then(|d| d.get("title"))
                .and_then(Plist::as_str)
                .unwrap_or(url);
            let added = source
                .get("ReadingList")
                .and_then(|r| r.get("DateAdded"))
                .and_then(Plist::unix_ms)
                .and_then(crate::bounded_timestamp_ms);
            Some(BookmarkNode::link(title, url, added))
        }
        "WebBookmarkTypeList" => {
            let kids: Vec<BookmarkNode> = source
                .get("Children")
                .map(Plist::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(|child| bookmark_at(child, depth + 1))
                .collect();
            if kids.is_empty() && source.get("WebBookmarkIdentifier").is_some() {
                return None;
            }
            let title = source
                .get("Title")
                .and_then(Plist::as_str)
                .unwrap_or_default();
            Some(BookmarkNode::folder(title, kids, None))
        }
        _ => None,
    }
}

pub fn bookmarks(file: &Path) -> Result<BookmarkNode, String> {
    let bytes = crate::pulse::read(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "No Safari bookmarks".to_owned()
        } else {
            format!("Couldn't read Bookmarks.plist: {e}")
        }
    })?;
    let top = parse_binary(&bytes).ok_or("Bookmarks.plist isn't a Safari bookmarks file")?;
    let children = top
        .get("Children")
        .map(Plist::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|child| bookmark(child).map(|node| role(node, child)))
        .collect();
    Ok(BookmarkNode::folder("Bookmarks", children, None))
}

pub fn history(file: &Path) -> Result<Vec<HistoryEntry>, String> {
    if !file.exists() {
        return Err("No Safari history".into());
    }
    let db = Snapshot::copying(file)?;
    if !db.table_exists("history_items") || !db.table_exists("history_visits") {
        return Err("History.db isn't a Safari history database".into());
    }
    let sql = "SELECT i.url AS url, i.visit_count AS visit_count, MAX(v.visit_time) AS visit_time, \
               (SELECT title FROM history_visits WHERE history_item = i.id AND title IS NOT NULL \
                ORDER BY visit_time DESC LIMIT 1) AS title \
               FROM history_items i JOIN history_visits v ON v.history_item = i.id \
               GROUP BY i.id ORDER BY visit_time DESC";
    let mut out = Vec::new();
    db.query(sql, |row| {
        if let Some(url) = row.text("url").filter(|u| is_web_url(u)) {
            let seconds = row.int("visit_time").unwrap_or(0);
            out.push(HistoryEntry {
                url,
                title: row.text("title").unwrap_or_default(),
                visits: row
                    .int("visit_count")
                    .unwrap_or(1)
                    .clamp(1, i64::from(u32::MAX)) as u32,
                last_visit_ms: if seconds > 0 {
                    crate::bounded_timestamp_ms((seconds as f64 + COCOA_EPOCH_SECONDS) * 1000.0)
                        .unwrap_or(0.0)
                } else {
                    0.0
                },
            });
        }
        true
    })?;
    Ok(out)
}

pub fn profile_name(file: &str) -> Option<String> {
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    for separator in [" - ", "_"] {
        if let Some(at) = stem.find(separator) {
            let name = stem[at + separator.len()..].trim();
            return (!name.is_empty()).then(|| name.to_owned());
        }
    }
    None
}

pub fn export_history(rows: &[Value]) -> Vec<HistoryEntry> {
    let mut out: Vec<HistoryEntry> = rows
        .iter()
        .filter_map(|row| {
            let url = row.get("url")?.as_str().filter(|u| is_web_url(u))?;
            if row.get("destination_url").is_some() {
                return None;
            }
            let micros = row.get("time_usec").and_then(Value::as_i64).unwrap_or(0);
            let visits = row
                .get("visit_count")
                .or_else(|| row.get("visits_count"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            Some(HistoryEntry {
                url: url.to_owned(),
                title: row
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                visits: visits.clamp(1, u64::from(u32::MAX)) as u32,
                last_visit_ms: if micros > 0 {
                    crate::bounded_timestamp_ms(micros as f64 / 1000.0).unwrap_or(0.0)
                } else {
                    0.0
                },
            })
        })
        .collect();
    out.sort_by(|a, b| b.last_visit_ms.total_cmp(&a.last_visit_ms));
    out
}

fn names_bookmarks(name: &str) -> bool {
    let file = Path::new(name);
    let html = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    html && file
        .file_stem()
        .is_some_and(|stem| stem.to_string_lossy().to_lowercase().contains("bookmark"))
}

fn unread_json_kind(name: &str, data: &[u8]) -> Option<&'static str> {
    let name = name.to_lowercase();
    if data.windows(9).any(|w| w == b"\"history\"") || name.starts_with("history") {
        Some("history")
    } else {
        name.starts_with("payment").then_some("cards")
    }
}

pub fn parse_export(mut files: Vec<(String, Vec<u8>)>) -> Result<SafariData, String> {
    files.retain(|(name, _)| !name.starts_with('.'));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = SafariData::default();
    let mut recognised = false;
    let mut given: Vec<&'static str> = Vec::new();
    let mut doubtful: Vec<&'static str> = Vec::new();
    for (name, data) in files {
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "html" | "htm" => {
                let text = String::from_utf8_lossy(&data);
                if !text.to_lowercase().contains("netscape-bookmark-file") {
                    if data.is_empty() || names_bookmarks(&name) {
                        out.lose("bookmarks");
                    }
                    continue;
                }
                recognised = true;
                match import_bookmarks_bytes(BookmarkSource::NetscapeHtml, &data) {
                    Ok(parsed) => match out.bookmarks.as_mut() {
                        None => out.bookmarks = Some(parsed),
                        Some(existing) => existing
                            .children
                            .get_or_insert_with(Vec::new)
                            .extend(parsed.children.unwrap_or_default()),
                    },
                    Err(_) => out.lose("bookmarks"),
                }
            }
            "csv" => {
                recognised = true;
                let text = String::from_utf8_lossy(&data);
                match crate::csv::passwords(&text) {
                    Ok(found) => {
                        given.push("passwords");
                        out.credentials.extend(found);
                    }
                    Err(_) if data.is_empty() => out.lose("passwords"),
                    Err(_) => doubtful.push("passwords"),
                }
            }
            "json" => {
                if data.windows(15).any(|w| w == b"\"payment_cards\"") {
                    recognised = true;
                    match crate::payment_cards(&data) {
                        Ok(found) => {
                            given.push("cards");
                            out.cards.extend(found);
                        }
                        Err(_) => out.lose("cards"),
                    }
                    continue;
                }
                let Ok(top) = serde_json::from_slice::<Value>(&data) else {
                    let extensions = name.to_lowercase().starts_with("extensions");
                    match unread_json_kind(&name, &data) {
                        Some(kind) => out.lose(kind),
                        None if data.is_empty() && !extensions => {
                            doubtful.extend(["history", "cards"]);
                        }
                        None => {}
                    }
                    continue;
                };
                let kind = top
                    .pointer("/metadata/data_type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if top.get("history").is_some() {
                            "history".into()
                        } else if top.get("extensions").is_some() {
                            "extensions".into()
                        } else {
                            String::new()
                        }
                    });
                let profile = profile_name(&name);
                match kind.as_str() {
                    "history" => {
                        recognised = true;
                        let entries = match top.get("history") {
                            Some(Value::Array(rows)) => export_history(rows),
                            Some(_) => {
                                out.lose("history");
                                continue;
                            }
                            None => Vec::new(),
                        };
                        if profile.is_none() {
                            given.push("history");
                        }
                        out.profile_mut(profile).history.extend(entries);
                    }
                    "extensions" => {
                        recognised = true;
                        let names: Vec<String> = top
                            .get("extensions")
                            .and_then(Value::as_array)
                            .map(|list| {
                                list.iter()
                                    .filter_map(|e| {
                                        e.get("display_name")?.as_str().map(str::to_owned)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.profile_mut(profile).extensions.extend(names);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    for kind in doubtful {
        if !given.contains(&kind) {
            out.lose(kind);
        }
    }
    if !recognised && out.unread.is_empty() {
        return Err(NOT_AN_EXPORT.into());
    }
    Ok(out)
}

fn empty_if_unreadable(read: std::io::Result<Vec<u8>>) -> Option<Vec<u8>> {
    match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        read => Some(read.unwrap_or_default()),
    }
}

pub fn load_export(path: &Path) -> Result<SafariData, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !path.exists() {
        return Err(format!("{name} doesn't exist"));
    }
    let mut files = Vec::new();
    if path.is_dir() {
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                let file = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    stack.push(file);
                } else if kind.is_file() {
                    let file_name = entry.file_name().to_string_lossy().into_owned();
                    if let Some(bytes) = empty_if_unreadable(crate::pulse::read(&file)) {
                        files.push((file_name, bytes));
                    }
                }
            }
        }
    } else {
        let data = crate::pulse::read(path).map_err(|e| format!("Couldn't read {name}: {e}"))?;
        let archive = crate::zip::Archive::open(&data)?;
        for entry in &archive.entries {
            if entry.name.ends_with('/') || entry.name.starts_with("__MACOSX/") {
                continue;
            }
            let base = entry
                .name
                .rsplit('/')
                .next()
                .unwrap_or(&entry.name)
                .to_owned();
            files.push((base, archive.extract(entry).unwrap_or_default()));
        }
    }
    parse_export(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn direct_bookmarks_keep_roles_titles_and_reading_list_dates() {
        let tree = bookmarks(&fixture("home/Library/Safari/Bookmarks.plist")).unwrap();
        let roles: Vec<Option<&str>> = tree
            .children
            .as_ref()
            .unwrap()
            .iter()
            .map(|c| c.role.as_deref())
            .collect();
        assert!(roles.contains(&Some("toolbar")));
        assert!(roles.contains(&Some("readingList")));
        let bar = &tree.children.as_ref().unwrap()[0];
        assert_eq!(bar.title, "Bookmarks Bar");
        assert!(tree.link_count() >= 3);
        let reading = tree
            .children
            .as_ref()
            .unwrap()
            .iter()
            .find(|c| c.role.as_deref() == Some("readingList"))
            .unwrap();
        assert!(reading.children.as_ref().unwrap()[0].date_added.is_some());
    }

    #[test]
    fn last_session_tabs_are_read_per_window() {
        let found = tabs(&fixture("home/Library/Safari/LastSession.plist"));
        assert!(!found.is_empty());
        assert!(found.iter().all(|t| is_web_url(&t.url)));
        assert!(tabs(&fixture("nope.plist")).is_empty());
    }

    #[test]
    fn direct_history_reads_web_urls_newest_first() {
        let entries = history(&fixture("home/Library/Safari/History.db")).unwrap();
        assert!(!entries.is_empty());
        assert!(entries.iter().all(|e| is_web_url(&e.url) && e.visits >= 1));
        assert!(
            entries
                .windows(2)
                .all(|w| w[0].last_visit_ms >= w[1].last_visit_ms)
        );
    }

    #[test]
    fn the_export_reads_the_same_from_the_zip_and_the_folder() {
        for path in ["safari/Safari Export", "safari/Safari Export.zip"] {
            let data = load_export(&fixture(path)).unwrap();
            assert!(
                data.bookmarks.as_ref().is_some_and(|b| b.link_count() > 0),
                "{path}"
            );
            assert!(!data.credentials.is_empty());
            assert!(data.history().iter().all(|e| is_web_url(&e.url)));
            assert!(
                !data
                    .history()
                    .iter()
                    .any(|e| e.url == "https://maps.apple.example/"),
                "redirect sources are skipped"
            );
            assert!(
                data.profiles
                    .iter()
                    .any(|p| p.name.as_deref() == Some("Work"))
            );
            assert!(
                data.profiles
                    .iter()
                    .any(|p| p.extensions.contains(&"Example Blocker".to_owned()))
            );
        }
        assert_eq!(
            load_export(&fixture("safari/not-an-export.zip")).unwrap_err(),
            NOT_AN_EXPORT
        );
    }

    #[test]
    fn the_export_imports_the_unnamed_profiles_history_only() {
        let data = load_export(&fixture("safari/Safari Export")).unwrap();
        let work = data
            .profiles
            .iter()
            .find(|p| p.name.as_deref() == Some("Work"))
            .unwrap();
        let main = data.profiles.iter().find(|p| p.name.is_none()).unwrap();
        assert_eq!(data.history(), main.history);
        assert!(
            work.history
                .iter()
                .all(|w| !data.history().iter().any(|e| e.url == w.url))
        );
        let only_work = SafariData {
            profiles: vec![work.clone()],
            ..SafariData::default()
        };
        assert_eq!(only_work.history(), work.history);
    }

    const KINDS: [&str; 4] = ["bookmarks", "history", "passwords", "cards"];

    fn healthy() -> Vec<(String, Vec<u8>)> {
        [
            "Bookmarks.html",
            "History.json",
            "Passwords.csv",
            "PaymentCards.json",
        ]
        .map(|name| {
            let file = fixture("safari/Safari Export").join(name);
            (name.to_owned(), std::fs::read(file).unwrap())
        })
        .to_vec()
    }

    fn held(data: &SafariData) -> [usize; 4] {
        [
            data.bookmarks.as_ref().map_or(0, BookmarkNode::link_count),
            data.history().len(),
            data.credentials.len(),
            data.cards.len(),
        ]
    }

    fn without(counts: [usize; 4], kind: usize) -> [usize; 4] {
        let mut counts = counts;
        counts[kind] = 0;
        counts
    }

    #[test]
    fn a_file_that_cant_be_read_loses_its_kind_and_keeps_the_rest() {
        let files = healthy();
        let whole = parse_export(files.clone()).unwrap();
        let all = held(&whole);
        assert!(whole.unread.is_empty() && !all.contains(&0), "{all:?}");
        for (at, kind) in KINDS.into_iter().enumerate() {
            let mut missing = files.clone();
            let (name, bytes) = missing.remove(at);
            let data = parse_export(missing.clone()).unwrap();
            assert!(data.unread.is_empty(), "no {name} is no problem");
            assert_eq!(held(&data), without(all, at));

            let mut damaged = vec![Vec::new(), b"cut off".to_vec()];
            if name.ends_with(".json") {
                damaged.push(bytes[..bytes.len() - 9].to_vec());
                let key = if kind == "cards" {
                    "payment_cards"
                } else {
                    kind
                };
                damaged.push(format!("{{\"{key}\": 7}}").into_bytes());
            }
            for broken in damaged {
                let alone = parse_export(vec![(name.clone(), broken.clone())]).unwrap();
                assert_eq!(
                    (alone.unread.as_slice(), held(&alone)),
                    (&[kind][..], [0; 4])
                );

                let mut beside = missing.clone();
                beside.push((name.clone(), broken.clone()));
                let data = parse_export(beside).unwrap();
                assert_eq!(
                    (data.unread.as_slice(), held(&data)),
                    (&[kind][..], without(all, at))
                );

                let unrelated = kind == "passwords" && !broken.is_empty();
                let lost = if unrelated { vec![] } else { vec![kind] };
                let mut twice = files.clone();
                twice.push((name.replace('.', "_Work."), broken));
                let data = parse_export(twice).unwrap();
                assert_eq!((data.unread.clone(), held(&data)), (lost, all));
            }
        }
    }

    #[test]
    fn an_unreadable_file_with_a_translated_name_still_loses_its_kind() {
        let all = held(&parse_export(healthy()).unwrap());
        let names = [
            "Lesezeichen.html",
            "Verlauf.json",
            "Passwörter.csv",
            "Zahlungskarten.json",
        ];
        let files: Vec<(String, Vec<u8>)> = names
            .into_iter()
            .zip(healthy())
            .map(|(name, (_, bytes))| (name.to_owned(), bytes))
            .collect();
        let read = |files: &[(String, Vec<u8>)]| {
            let data = parse_export(files.to_vec()).unwrap();
            (data.unread.clone(), held(&data))
        };
        assert_eq!(read(&files), (vec![], all));
        for (at, kind) in KINDS.into_iter().enumerate() {
            let mut damaged = files.clone();
            damaged[at].1.clear();
            assert_eq!(read(&damaged), (vec![kind], without(all, at)));
        }

        let other = |name: &str| {
            let file = fixture("safari/Safari Export").join(name);
            std::fs::read(file).unwrap()
        };
        let mut damaged = files.clone();
        damaged[1].1.clear();
        damaged.push(("Verlauf_Work.json".into(), other("History_Work.json")));
        assert_eq!(read(&damaged).0, ["history"], "only Work's history is left");
        damaged.push(("Erweiterungen.json".into(), other("Extensions.json")));
        assert_eq!(read(&damaged), (vec!["history"], without(all, 1)));

        let mut more = files.clone();
        more.push(("Erweiterungen.json".into(), Vec::new()));
        assert_eq!(read(&more), (vec![], all), "history and cards both came");
        more.remove(3);
        assert_eq!(read(&more), (vec!["cards"], without(all, 3)));
        more.remove(1);
        assert_eq!(read(&more).0, ["history", "cards"]);
        more.pop();
        more.push(("Extensions.json".into(), Vec::new()));
        assert!(read(&more).0.is_empty(), "extensions have no step to fail");
    }

    #[test]
    fn an_unrelated_csv_beside_the_passwords_is_no_problem() {
        let budget = ("budget.csv".to_owned(), b"Month,Amount\nMay,3\n".to_vec());
        let alone = parse_export(vec![budget.clone()]).unwrap();
        assert_eq!(alone.unread, ["passwords"]);
        let mut files = healthy();
        let all = held(&parse_export(files.clone()).unwrap());
        files.push(budget);
        let data = parse_export(files).unwrap();
        assert_eq!(held(&data), all);
        assert!(data.unread.is_empty());
    }

    #[test]
    fn a_cut_off_json_file_is_known_by_what_it_still_shows() {
        let unread = |name: &str, bytes: &[u8]| {
            parse_export(vec![(name.into(), bytes.to_vec())]).map(|data| data.unread)
        };
        let not_one = Err(NOT_AN_EXPORT.to_owned());
        assert_eq!(unread("a.json", b"{\"history\": ["), Ok(vec!["history"]));
        assert_eq!(
            unread("a.json", b"{\"payment_cards\": ["),
            Ok(vec!["cards"])
        );
        assert_eq!(unread("a.json", b"{"), not_one);
        assert_eq!(unread("Extensions.json", b"{\"extensions\": ["), not_one);
    }

    #[test]
    fn a_damaged_zip_entry_loses_only_its_own_kind() {
        let zip = std::fs::read(fixture("safari/Safari Export.zip")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Safari Export.zip");
        std::fs::write(&file, &zip).unwrap();
        let all = held(&load_export(&file).unwrap());
        let mut translated = zip.clone();
        let english = b"Safari Export/History.json";
        for at in 0..zip.len() - english.len() {
            if zip[at..].starts_with(english) {
                translated[at..at + english.len()].copy_from_slice(b"Safari Export/Verlauf.json");
            }
        }
        for (zip, name, at) in [
            (&zip, "Bookmarks.html", 0),
            (&zip, "History.json", 1),
            (&zip, "Passwords.csv", 2),
            (&zip, "PaymentCards.json", 3),
            (&translated, "Verlauf.json", 1),
        ] {
            let kind = KINDS[at];
            let entry = format!("Safari Export/{name}").into_bytes();
            let header = zip.windows(entry.len()).position(|w| w == entry).unwrap();
            let mut damaged = zip.clone();
            damaged[header + entry.len() + 40] ^= 0xFF;
            std::fs::write(&file, &damaged).unwrap();
            let data = load_export(&file).unwrap();
            assert_eq!(
                (data.unread.as_slice(), held(&data)),
                (&[kind][..], without(all, at))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_the_export_folder_wont_open_loses_its_kind() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in healthy() {
            std::fs::write(dir.path().join(name), bytes).unwrap();
        }
        let all = held(&load_export(dir.path()).unwrap());
        for (at, ((name, _), kind)) in healthy().into_iter().zip(KINDS).enumerate() {
            let file = dir.path().join(name);
            let allow = |mode| {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            allow(0o000);
            if std::fs::read(&file).is_ok() {
                eprintln!("skipped: a file stays readable with no permissions (running as root?)");
                return;
            }
            let data = load_export(dir.path()).unwrap();
            assert_eq!(
                (data.unread.as_slice(), held(&data)),
                (&[kind][..], without(all, at))
            );
            allow(0o644);
        }
    }

    #[test]
    fn a_file_gone_mid_read_is_no_problem_but_an_unreadable_one_is() {
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(empty_if_unreadable(Err(gone)), None);
        assert_eq!(empty_if_unreadable(Err(denied)), Some(Vec::new()));
    }

    #[test]
    fn export_profile_names_come_from_file_names() {
        assert_eq!(profile_name("History_Work.json"), Some("Work".into()));
        assert_eq!(
            profile_name("History - Personal.json"),
            Some("Personal".into())
        );
        assert_eq!(profile_name("History.json"), None);
    }
}
