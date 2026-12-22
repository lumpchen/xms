//! Keeps the index fresh: watches every source folder and, after the file system has been
//! quiet for a moment, kicks off an incremental scan (unchanged files are skipped by size+mtime).

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Manager};
use xms_core::{is_skipped_dir_name, is_temp_file_name, Library, DEFAULT_EXTENSIONS};

/// Wait this long after the last change before scanning (editors and downloads write in bursts).
const QUIET: Duration = Duration::from_secs(2);

pub struct Watch {
    tx: Mutex<Sender<()>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
}

/// Starts the debounce thread. Call [`rewatch`] to (re)attach to the current sources.
pub fn init(app: &AppHandle) -> Watch {
    let (tx, rx) = mpsc::channel::<()>();
    let app = app.clone();
    std::thread::spawn(move || {
        // block for the first event, then wait until things go quiet
        while rx.recv().is_ok() {
            while rx.recv_timeout(QUIET).is_ok() {}
            crate::trigger_scan(&app);
        }
    });
    Watch { tx: Mutex::new(tx), watcher: Mutex::new(None) }
}

/// Does a change at `path` (under `root`) deserve a rescan?
fn relevant(path: &std::path::Path, root: &std::path::Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else { return false };
    if rel.components().any(|c| is_skipped_dir_name(&c.as_os_str().to_string_lossy())) {
        return false;
    }
    // opening a document makes its editor write/delete lock files: not a reason to rescan
    if path.file_name().is_some_and(|n| is_temp_file_name(&n.to_string_lossy())) {
        return false;
    }
    match path.extension() {
        // a file: only the formats we collect
        Some(e) => {
            let e = e.to_string_lossy().to_lowercase();
            DEFAULT_EXTENSIONS.iter().any(|x| *x == e)
        }
        // no extension: probably a folder being created/moved/removed
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::relevant;
    use std::path::Path;

    #[test]
    fn filters_noise() {
        let root = Path::new("/docs");
        assert!(relevant(Path::new("/docs/a/report.PDF"), root));
        assert!(relevant(Path::new("/docs/newfolder"), root));
        assert!(!relevant(Path::new("/docs/a/movie.mp4"), root));
        assert!(!relevant(Path::new("/docs/proj/target/debug/x.pdf"), root));
        assert!(!relevant(Path::new("/docs/.git/HEAD.txt"), root));
        assert!(!relevant(Path::new("/other/a.pdf"), root));
        assert!(!relevant(Path::new("/docs/~$report.docx"), root));
    }
}

/// Replace the watcher with one covering the sources currently in the library.
pub fn rewatch(app: &AppHandle) {
    let state = app.state::<crate::AppState>();
    let roots: Vec<PathBuf> = match Library::open(&state.db).and_then(|l| l.list_sources()) {
        Ok(s) => s.into_iter().map(|s| PathBuf::from(s.path)).collect(),
        Err(_) => return,
    };
    let tx = state.watch.tx.lock().unwrap().clone();
    let cb_roots = roots.clone();
    let made = notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
        Ok(ev) => {
            if matches!(ev.kind, EventKind::Access(_)) {
                return;
            }
            if ev.paths.iter().any(|p| cb_roots.iter().any(|r| relevant(p, r))) {
                let _ = tx.send(());
            }
        }
        // e.g. the OS event buffer overflowed: some changes were lost, so rescan to be safe
        Err(_) => {
            let _ = tx.send(());
        }
    });
    let mut watcher = match made {
        Ok(w) => w,
        Err(_) => return,
    };
    for r in &roots {
        // a missing/unreadable folder just isn't watched
        let _ = watcher.watch(r, RecursiveMode::Recursive);
    }
    *state.watch.watcher.lock().unwrap() = Some(watcher);
}
