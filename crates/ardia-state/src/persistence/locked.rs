use super::platform;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

const PAUSE: Duration = Duration::from_millis(50);
const PAUSES: usize = 20;
const LIMIT: Duration = PAUSE.saturating_mul(PAUSES as u32);

#[derive(Clone)]
pub(super) struct LockWait {
    held: fn(&io::Error) -> bool,
    pause: Arc<dyn Fn(Duration) + Send + Sync>,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
}

impl Default for LockWait {
    fn default() -> Self {
        LockWait {
            held: platform::held_by_another_program,
            pause: Arc::new(std::thread::sleep),
            clock: Arc::new(Instant::now),
        }
    }
}

impl fmt::Debug for LockWait {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LockWait").finish_non_exhaustive()
    }
}

fn open_regular(path: &Path) -> io::Result<Option<File>> {
    match platform::read_options().open(path) {
        Ok(file) if file.metadata()?.is_file() => Ok(Some(file)),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn read_regular(path: &Path, up_to: u64) -> io::Result<Option<Vec<u8>>> {
    #[cfg(test)]
    tests::tried(path);
    let Some(file) = open_regular(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(up_to).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn not_a_regular_file(path: &Path) -> bool {
    path.metadata().is_ok_and(|found| !found.is_file())
}

impl LockWait {
    fn retry<T>(&self, mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        for _ in 0..PAUSES {
            match attempt() {
                Err(e) if (self.held)(&e) => (self.pause)(PAUSE),
                settled => return settled,
            }
        }
        attempt()
    }

    pub(super) fn open(&self, path: &Path) -> io::Result<Option<File>> {
        self.retry(|| open_regular(path))
    }

    pub(super) fn read(&self, path: &Path, up_to: u64) -> io::Result<Option<Vec<u8>>> {
        self.retry(|| read_regular(path, up_to))
    }

    pub(super) fn read_again(&self, path: &Path, up_to: u64) -> io::Result<Option<Vec<u8>>> {
        let mut read = read_regular(path, up_to);
        let started = (self.clock)();
        let in_time = || (self.clock)().saturating_duration_since(started) <= LIMIT;
        let mut failed = false;
        for _ in 0..PAUSES {
            let held = match &read {
                Err(e) if (self.held)(e) => true,
                Err(_) if in_time() && !not_a_regular_file(path) => false,
                _ => break,
            };
            failed |= !held;
            (self.pause)(PAUSE);
            if !held && !in_time() {
                break;
            }
            match read_regular(path, up_to) {
                Ok(None) if failed => {}
                again => read = again,
            }
        }
        read
    }

    pub(super) fn look_again<T>(&self, mut look: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        let mut looked = look();
        let started = (self.clock)();
        for _ in 0..PAUSES {
            let waited = (self.clock)().saturating_duration_since(started);
            if looked.is_ok() || waited > LIMIT {
                break;
            }
            (self.pause)(PAUSE);
            looked = look();
        }
        looked
    }
}
