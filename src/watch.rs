use crate::entry::DirEntryJson;
use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;

#[derive(Debug, Serialize, Clone)]
pub struct ChangeEvent {
    pub event: &'static str,
    pub path: String,
    pub entry: Option<DirEntryJson>,
}

/// An active filesystem watch on one directory. Dropping this stops the
/// underlying OS watcher and its pump thread (the thread's receive loop
/// ends once the watcher, which owns the sending half, is dropped).
pub struct WatcherEntry {
    pub tx: broadcast::Sender<String>,
    _watcher: RecommendedWatcher,
}

pub fn start_watcher(root: PathBuf, recursive: bool) -> notify::Result<WatcherEntry> {
    let (tx, _rx) = broadcast::channel::<String>(256);
    let tx_for_thread = tx.clone();

    let (raw_tx, raw_rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(raw_tx)?;

    let mode = if recursive {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    };
    watcher.watch(&root, mode)?;

    std::thread::spawn(move || {
        for res in raw_rx {
            let event = match res {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("watch error: {e}");
                    continue;
                }
            };

            // The inotify backend reports a rename as up to three raw events for
            // the same cookie: Name(From), Name(To), and a redundant Name(Both)
            // that repeats both paths. We map From/To individually to remove/create
            // and skip Both entirely, so each rename yields exactly one remove and
            // one create instead of duplicate, ambiguous "modify" pairs.
            match event.kind {
                EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => continue,
                EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                    emit_all(&tx_for_thread, "remove", &event.paths);
                }
                EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                    emit_all(&tx_for_thread, "create", &event.paths);
                }
                EventKind::Modify(ModifyKind::Name(_)) => {
                    // RenameMode::Any / Other: platform gave us no clearer signal.
                    // Best-effort: a path that no longer exists was removed, otherwise treat as created.
                    for path in &event.paths {
                        let kind = if path.exists() { "create" } else { "remove" };
                        emit_all(&tx_for_thread, kind, std::slice::from_ref(path));
                    }
                }
                EventKind::Create(_) => emit_all(&tx_for_thread, "create", &event.paths),
                EventKind::Modify(_) => emit_all(&tx_for_thread, "modify", &event.paths),
                EventKind::Remove(_) => emit_all(&tx_for_thread, "remove", &event.paths),
                _ => continue,
            }
        }
        // Loop exits once `watcher` (holding the only remaining sender) is dropped.
    });

    Ok(WatcherEntry {
        tx,
        _watcher: watcher,
    })
}

fn emit_all(tx: &broadcast::Sender<String>, kind: &'static str, paths: &[PathBuf]) {
    for path in paths {
        let change = build_change_event(kind, path);
        if let Ok(json) = serde_json::to_string(&change) {
            // No receivers connected is not an error; ignore send failures.
            let _ = tx.send(json);
        }
    }
}

fn build_change_event(kind: &'static str, path: &Path) -> ChangeEvent {
    let entry = if kind == "remove" {
        None
    } else {
        DirEntryJson::from_path(path).ok()
    };

    ChangeEvent {
        event: kind,
        path: path.to_string_lossy().into_owned(),
        entry,
    }
}
