//! Shared by the unit tests and, through `tests/common`, the integration tests.

use std::cell::RefCell;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Temporary directory for a database opened through a pool.
///
/// Connections can outlive the test body: r2d2 opens and closes them on its own
/// threads, and the write actor's is closed only when the test's runtime is
/// dropped, after every local. Until then SQLite can create the database again
/// while the directory is being removed, and Windows can't remove a database
/// that is still open. What can't be removed at once is removed when the test's
/// thread ends, after the runtime.
pub struct TestDir(PathBuf);

impl TestDir {
    #[allow(clippy::new_without_default, reason = "creates a directory")]
    pub fn new() -> Self {
        Self(tempfile::tempdir().expect("create temp dir").keep())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if !removed(&self.0) {
            let _ = STILL_OPEN.try_with(|dirs| dirs.0.borrow_mut().push(self.0.clone()));
        }
    }
}

thread_local! {
    static STILL_OPEN: StillOpen = const { StillOpen(RefCell::new(Vec::new())) };
}

struct StillOpen(RefCell<Vec<PathBuf>>);

impl Drop for StillOpen {
    fn drop(&mut self) {
        for dir in self.0.get_mut() {
            for _ in 0..100 {
                if removed(dir) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn removed(dir: &Path) -> bool {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => true,
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}
