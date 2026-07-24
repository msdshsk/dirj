use crate::watch::{start_watcher, WatcherEntry};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

/// Registry of active per-directory watchers, keyed by canonicalized path.
/// Multiple subscribers to the same directory share one underlying OS watcher.
/// A background sweeper drops watchers that no longer have any subscribers.
#[derive(Clone, Default)]
pub struct WatchRegistry {
    inner: Arc<Mutex<HashMap<PathBuf, Arc<WatcherEntry>>>>,
}

impl WatchRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a receiver subscribed to change events for `root`, starting a
    /// new watcher if one for this path doesn't already exist.
    pub fn subscribe(
        &self,
        root: PathBuf,
        recursive: bool,
    ) -> notify::Result<broadcast::Receiver<String>> {
        let mut map = self.inner.lock().unwrap();
        if let Some(entry) = map.get(&root) {
            return Ok(entry.tx.subscribe());
        }

        let entry = Arc::new(start_watcher(root.clone(), recursive)?);
        let rx = entry.tx.subscribe();
        map.insert(root, entry);
        Ok(rx)
    }

    /// Periodically removes watchers with zero subscribers, which drops
    /// them (stopping the underlying OS watcher and its pump thread).
    pub fn spawn_sweeper(&self, interval: Duration) {
        let registry = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(interval).await;
                let mut map = registry.inner.lock().unwrap();
                map.retain(|_, entry| entry.tx.receiver_count() > 0);
            }
        });
    }
}
