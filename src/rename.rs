//! This program used to be called MiniScope. On first start under the new name, move the
//! old settings and saved map tiles across, and repoint "start at login", so nothing is lost.

use std::path::Path;

/// Move `old` to `new` if only the old one exists. Different disks: copy, then leave the old.
fn carry(old: &Path, new: &Path) {
    if !old.exists() || new.exists() {
        return;
    }
    if let Some(parent) = new.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::rename(old, new).is_err() {
        copy_dir(old, new);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    let _ = std::fs::create_dir_all(to);
    for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            let _ = std::fs::copy(entry.path(), target);
        }
    }
}

pub fn carry_over() {
    if let Some(config) = dirs::config_dir() {
        carry(&config.join("miniscope"), &config.join("hookecho"));
    }
    if let Some(cache) = dirs::cache_dir() {
        carry(&cache.join("miniscope"), &cache.join("hookecho"));
        // Saved map tiles of the other map styles.
        for entry in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(rest) = name.strip_prefix("miniscope") {
                carry(&entry.path(), &cache.join(format!("hookecho{rest}")));
            }
        }
    }
    // Starting at login under the old name: switch it to this program.
    if old_startup_was_on() {
        remove_old_startup();
        let _ = crate::desktop::set_start_at_login(true);
    }
}

#[cfg(not(windows))]
fn old_startup_file() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|c| c.join("autostart/miniscope.desktop"))
}

#[cfg(not(windows))]
fn old_startup_was_on() -> bool {
    old_startup_file().is_some_and(|f| f.exists())
}

#[cfg(not(windows))]
fn remove_old_startup() {
    if let Some(f) = old_startup_file() {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(windows)]
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn old_startup_was_on() -> bool {
    crate::sound::quiet("reg").args(["query", RUN, "/v", "MiniScope"]).output().is_ok_and(|o| o.status.success())
}

#[cfg(windows)]
fn remove_old_startup() {
    let _ = crate::sound::quiet("reg").args(["delete", RUN, "/v", "MiniScope", "/f"]).output();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_folder_moves_once_and_never_overwrites() {
        let root = std::env::temp_dir().join(format!("hookecho-rename-test-{}", std::process::id()));
        let (old, new) = (root.join("miniscope"), root.join("hookecho"));
        std::fs::create_dir_all(old.join("sub")).unwrap();
        std::fs::write(old.join("location.txt"), "41.6,-93.6").unwrap();
        std::fs::write(old.join("sub/x.txt"), "x").unwrap();
        carry(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("location.txt")).unwrap(), "41.6,-93.6");
        assert!(new.join("sub/x.txt").exists() && !old.exists());
        // Old settings appearing again later never replace the new ones.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("location.txt"), "0,0").unwrap();
        carry(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("location.txt")).unwrap(), "41.6,-93.6");
        let _ = std::fs::remove_dir_all(root);
    }
}
