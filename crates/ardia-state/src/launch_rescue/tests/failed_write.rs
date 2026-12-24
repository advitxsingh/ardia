use super::*;

pub(super) fn no_space() -> PersistError {
    io::Error::from(io::ErrorKind::StorageFull).into()
}

fn next_start(dir: &DataDir) -> DataDir {
    DataDir::new(dir.root())
}

fn the_guard_fires_again(dir: &DataDir) -> GuardNote {
    let folder = dir.root().join(RECOVERY_FOLDER).join("20261222-081600");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("launch-look.json"), b"{}").unwrap();
    JUST_SET_ASIDE
}

#[test]
fn a_session_that_couldnt_be_written_is_tried_again_even_if_the_guard_fires_again() {
    for fires_again in [true, false] {
        let (_folder, dir) = data_dir();
        put_aside(&dir, STAMP, b"set aside");
        let failed = prepare_with(&dir, JUST_SET_ASIDE, |_| {
            assert!(dir.exists(TRIED), "the note comes before the session");
            Err(no_space())
        });
        assert!(failed.is_err());
        assert!(!dir.exists(TRIED) && !dir.exists(SESSION));
        let note = if fires_again {
            the_guard_fires_again(&dir)
        } else {
            UNFINISHED
        };
        assert!(prepare(&next_start(&dir), note).unwrap());
        assert_eq!(saved_session(&dir).unwrap(), b"set aside");
    }
}

#[test]
fn a_note_that_cant_be_cleared_either_stops_only_a_try_after_the_guard_fires_again() {
    for fires_again in [true, false] {
        let (_folder, dir) = data_dir();
        put_aside(&dir, STAMP, b"set aside");
        let failed = prepare_with(&dir, JUST_SET_ASIDE, |_| {
            assert!(dir.fence().close(Duration::from_secs(1)));
            Err(no_space())
        });
        assert!(failed.is_err());
        assert!(dir.exists(TRIED));
        let note = if fires_again {
            the_guard_fires_again(&dir)
        } else {
            UNFINISHED
        };
        assert_eq!(prepare(&next_start(&dir), note).unwrap(), !fires_again);
        assert_eq!(dir.exists(SESSION), !fires_again);
    }
}

#[test]
fn a_session_that_may_have_been_opened_keeps_its_note() {
    let (_folder, dir) = data_dir();
    put_aside(&dir, STAMP, b"set aside");
    let in_place = prepare_with(&dir, JUST_SET_ASIDE, |session| {
        dir.write_atomic(SESSION, session.as_bytes()).unwrap();
        Err(no_space())
    });
    assert!(in_place.is_err());
    assert!(dir.exists(TRIED));

    dir.remove(SESSION).unwrap();
    assert!(prepare_with(&dir, UNFINISHED, |_| Err(no_space())).is_err());
    assert!(dir.exists(TRIED));
}

#[cfg(unix)]
fn made_unreadable(path: &Path) -> Option<impl FnOnce()> {
    use std::os::unix::fs::PermissionsExt;
    let set = move |mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    let reads_anything = unsafe { libc::geteuid() == 0 };
    (!reads_anything).then(|| {
        set(0o000);
        move || set(0o600)
    })
}

#[cfg(windows)]
fn made_unreadable(path: &Path) -> Option<impl FnOnce()> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    let file = options.read(true).share_mode(0).open(path).unwrap();
    Some(move || drop(file))
}

#[test]
fn a_set_aside_session_that_cant_be_read_is_tried_again_at_the_next_start() {
    let (_folder, dir) = data_dir();
    let aside = put_aside(&dir, STAMP, b"set aside");
    let Some(make_readable) = made_unreadable(&aside) else {
        return;
    };
    let failed = prepare(&dir, JUST_SET_ASIDE);
    assert!(matches!(failed, Err(PersistError::Io(_))), "{failed:?}");
    assert!(!dir.exists(TRIED) && !dir.exists(SESSION));
    make_readable();
    assert!(prepare(&next_start(&dir), UNFINISHED).unwrap());
    assert_eq!(saved_session(&dir).unwrap(), b"set aside");
}
