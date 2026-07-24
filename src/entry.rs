use chrono::{DateTime, Utc};
use serde::Serialize;
use std::fs::Metadata;
use std::path::Path;
use std::time::SystemTime;

#[derive(Debug, Serialize, Clone)]
pub struct DirEntryJson {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<DateTime<Utc>>,
    #[cfg(unix)]
    pub mode: u32,
}

impl DirEntryJson {
    pub fn from_path(path: &Path) -> std::io::Result<Self> {
        let metadata = path.symlink_metadata()?;
        let is_symlink = metadata.is_symlink();
        // Follow symlinks for size/is_dir when possible, fall back to the symlink's own metadata.
        let target_metadata: Metadata = if is_symlink {
            std::fs::metadata(path).unwrap_or_else(|_| metadata.clone())
        } else {
            metadata.clone()
        };

        Ok(DirEntryJson {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            is_dir: target_metadata.is_dir(),
            is_symlink,
            size: target_metadata.len(),
            modified: metadata_modified(&metadata),
            #[cfg(unix)]
            mode: {
                use std::os::unix::fs::PermissionsExt;
                metadata.permissions().mode()
            },
        })
    }
}

fn metadata_modified(metadata: &Metadata) -> Option<DateTime<Utc>> {
    metadata.modified().ok().map(system_time_to_utc)
}

fn system_time_to_utc(time: SystemTime) -> DateTime<Utc> {
    DateTime::<Utc>::from(time)
}
