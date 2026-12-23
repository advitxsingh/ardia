use super::*;
use crate::import::firefox_reads;

pub(in crate::import_run) fn zen_session_failure(
    dir: &Path,
    problem: String,
) -> Option<Result<Vec<ImportedTab>, String>> {
    let gone = problem == crate::import_readers::zen::NO_SESSION
        || (dir.is_dir() && crate::import_readers::zen::session_files(dir).is_empty());
    (!gone).then_some(Err(problem))
}

pub(super) fn read_firefox(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    patience: &Patience<'_>,
) -> ReadProfile {
    use crate::import_readers::{favicons, firefox, firefox_logins, zen};
    let dir = Path::new(&profile.path);
    let mut read = ReadProfile {
        name: profile.name.clone(),
        ..ReadProfile::default()
    };
    if wants(plan, "bookmarks") {
        read.bookmarks = patience.if_there(&patience::BOOKMARKS, dir, firefox_reads, |dir, _| {
            firefox::bookmarks(&dir.join("places.sqlite"))
        });
    }
    if wants(plan, "history") {
        read.history = patience.if_there(&patience::HISTORY, dir, firefox_reads, |dir, _| {
            firefox::history(&dir.join("places.sqlite"))
        });
    }
    let zen_sidebar = definition(&plan.source_id)
        .is_some_and(|d| d.sidebar == ardia_ui::host_data::ImportSidebar::Zen);
    let sidebar = (by_spaces(plan) || (zen_sidebar && wants(plan, "favorites"))).then(|| {
        let (dir, id) = (dir.to_path_buf(), profile.id.clone());
        patience.part(&patience::SIDEBAR, move |_| zen::load(&dir, &id))
    });
    let mut session_icons = Vec::new();
    match sidebar {
        Some(None) => {}
        Some(Some(Ok(sidebar))) if !sidebar.spaces.is_empty() => {
            if wants(plan, "favorites") {
                read.favorites = Some(Ok(sidebar.essentials.clone()));
            }
            read.separate_essentials = Some(sidebar.separate_essentials);
            read.every_container = sidebar
                .spaces
                .iter()
                .map(|s| s.container.unwrap_or(0))
                .collect();
            session_icons = sidebar.favicons.clone();
            read.spaces = Some(Ok(if by_spaces(plan) {
                spaces_wanted(plan, sidebar.spaces)
            } else {
                Vec::new()
            }));
        }
        sidebar if wants(plan, "tabs") => {
            let unread = sidebar.flatten().and_then(Result::err);
            let dir = dir.to_path_buf();
            read.tabs = patience
                .part(&patience::TABS, move |_| match unread {
                    Some(problem) if !firefox_reads(&dir, "tabs") => {
                        zen_session_failure(&dir, problem)
                    }
                    _ => if_present(
                        || firefox_reads(&dir, "tabs"),
                        || firefox::load_session(&dir).map(|session| session.tabs),
                    ),
                })
                .flatten();
        }
        _ => {}
    }
    if wants(plan, "passwords") {
        read.passwords = patience.if_there(&patience::PASSWORDS, dir, firefox_reads, |dir, _| {
            firefox_logins::logins(dir, "")
        });
    }
    if wants(plan, "cookies") {
        let now = ardia_state::store::now_ms() as f64;
        let found = patience.if_there(&patience::COOKIES, dir, firefox_reads, move |dir, _| {
            firefox::cookies(dir, now)
        });
        if let Some(Ok(outcome)) = &found
            && outcome.skipped > 0
        {
            read.notes.push(format!(
                "{} from containers or private windows weren't imported.",
                plural(outcome.skipped, "cookie")
            ));
        }
        read.cookies = found.map(|found| found.map(|outcome| outcome.items));
    }
    let pages = read_pages(&read);
    if !pages.is_empty() {
        let dir = dir.to_path_buf();
        read.favicons = patience
            .part(&patience::ICONS, move |_| {
                let known = favicons::session_icons(&session_icons, &pages);
                favicons::firefox::merged(&dir, &pages, known)
            })
            .unwrap_or_default();
    }
    ardia_telemetry::counts::count("import_firefox_profiles");
    ardia_telemetry::counts::add("import_firefox_favicons", read.favicons.len() as u64);
    read
}
