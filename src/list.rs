use crate::entry::DirEntryJson;
use std::fs;
use std::path::Path;

pub struct ListOptions {
    pub all: bool,
}

pub fn list_dir(path: &Path, opts: &ListOptions) -> std::io::Result<Vec<DirEntryJson>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !opts.all && name_str.starts_with('.') {
            continue;
        }
        entries.push(DirEntryJson::from_path(&entry.path())?);
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

/// Like `list_dir`, but descends into subdirectories too. Returns a flat list
/// (each entry carries its own absolute path; there's no nested tree shape).
pub fn list_dir_recursive(path: &Path, opts: &ListOptions) -> std::io::Result<Vec<DirEntryJson>> {
    let mut entries = list_dir(path, opts)?;
    let mut subdirs: Vec<_> = entries
        .iter()
        .filter(|e| e.is_dir && !e.is_symlink)
        .map(|e| e.path.clone())
        .collect();
    subdirs.sort();
    for subdir in subdirs {
        entries.extend(list_dir_recursive(Path::new(&subdir), opts)?);
    }
    Ok(entries)
}
