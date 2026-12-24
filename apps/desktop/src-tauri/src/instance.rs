//! One ThingMaker per data folder.
//!
//! Two on the same folder would each take the other's live jobs for ones a
//! crash left behind, and overwrite each other's lists. The first holds a
//! lock on a file there for as long as it runs; the system lets go of it when
//! the process ends, however it ends. A later one asks the first to show its
//! window, by leaving a file the first looks for, and closes.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    path::Path,
    time::{Duration, Instant},
};

use tauri::AppHandle;

const LOCK_FILE: &str = "instance.lock";
const SHOW_FILE: &str = "instance.show";
/// How long a second ThingMaker waits for the first to answer or to be gone.
/// One that is quitting does not answer, and stopping its agents can take
/// about half a minute; one that is restarting is gone in an instant.
pub const PATIENCE: Duration = Duration::from_secs(45);
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// Takes the folder's lock, or says `None` when a running ThingMaker has it.
/// It is held until the file returned is dropped.
pub fn hold(data_dir: &Path) -> io::Result<Option<File>> {
    std::fs::create_dir_all(data_dir)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => {
            // Meant for the one that had it before.
            let _ = std::fs::remove_file(data_dir.join(SHOW_FILE));
            Ok(Some(file))
        }
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Asks the ThingMaker that has the folder to show its window. Gives the lock
/// if that one ends instead of answering, and `None` once it has answered.
pub fn ask_to_show(data_dir: &Path, patience: Duration) -> Option<File> {
    // Windows only lets the program in front pass that place on.
    #[cfg(windows)]
    // SAFETY: takes a process id or this constant, and touches no memory.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        AllowSetForegroundWindow(ASFW_ANY);
    }
    let show = data_dir.join(SHOW_FILE);
    // Should this fail, there is nobody to wait for: the folder is still taken.
    let _ = std::fs::write(&show, "");
    let started = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(Some(lock)) = hold(data_dir) {
            return Some(lock);
        }
        if !show.exists() || started.elapsed() > patience {
            return None;
        }
    }
}

/// Whether a later ThingMaker asked for this one's window. Asking answers it.
fn asked_to_show(data_dir: &Path) -> bool {
    std::fs::remove_file(data_dir.join(SHOW_FILE)).is_ok()
}

/// Shows the window whenever a later ThingMaker asks. Not while quitting: the
/// later one then waits for this to end and takes over.
pub fn answer(app: &AppHandle, data_dir: &Path) {
    let (app, data_dir) = (app.clone(), data_dir.to_path_buf());
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            if !crate::commands::app::quitting() && asked_to_show(&data_dir) {
                tracing::info!("ThingMaker was opened again; showing the window already open");
                crate::commands::app::show_main_window(&app);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_one_holder_and_is_free_once_let_go() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let first = hold(&data).unwrap().expect("nobody has it");
        assert!(hold(&data).unwrap().is_none());
        drop(first);
        assert!(hold(&data).unwrap().is_some());
    }

    #[test]
    fn a_second_one_gives_way_once_answered() {
        let temp = tempfile::tempdir().unwrap();
        let _first = hold(temp.path()).unwrap().unwrap();
        let data = temp.path().to_path_buf();
        let answering = std::thread::spawn(move || {
            while !asked_to_show(&data) {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        assert!(ask_to_show(temp.path(), PATIENCE).is_none());
        answering.join().unwrap();
        assert!(!asked_to_show(temp.path()), "answered once");
    }

    #[test]
    fn a_restarted_one_takes_over_from_the_one_going_away() {
        let temp = tempfile::tempdir().unwrap();
        let first = hold(temp.path()).unwrap().unwrap();
        let leaving = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        assert!(ask_to_show(temp.path(), PATIENCE).is_some());
        leaving.join().unwrap();
        assert!(!temp.path().join(SHOW_FILE).exists(), "nobody is left to answer it");
    }
}
