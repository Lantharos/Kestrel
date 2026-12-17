use std::env;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::SavedWindow;

#[derive(Serialize, Deserialize)]
struct Session {
    update: bool,
    windows: Vec<SavedWindow>,
}

fn folder() -> Option<PathBuf> {
    let root = env::var_os("KESTREL_SESSION_DIR")
        .or_else(|| env::var_os("XDG_STATE_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    Some(root.join("kestrel/session"))
}

pub(crate) fn save_session(mut windows: Vec<SavedWindow>, update: bool) -> io::Result<()> {
    let folder = folder().ok_or_else(|| io::Error::other("Missing state directory"))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    windows.retain(|window| {
        window.primary && !window.app_id.is_empty() && !window.app_id.contains('/')
    });
    for window in &mut windows {
        window.title.clear();
        window.pid = 0;
    }
    let page = serde_json::to_string(&Session { update, windows })?;
    super::note::write(&folder, &page)
}

pub(super) fn take(reopen: bool) -> Vec<SavedWindow> {
    let Some(folder) = folder() else {
        return Vec::new();
    };
    let path = folder.join(super::note::NOTE);
    let Ok(data) = fs::read(&path) else {
        return Vec::new();
    };
    let _ = fs::remove_file(path);
    match serde_json::from_slice::<Session>(&data) {
        Ok(session) if session.update || reopen => session.windows,
        _ => Vec::new(),
    }
}

pub(super) fn autostarts(id: &str) -> bool {
    let user = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let dirs = env::var_os("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    let name = format!("{}.desktop", id.trim_end_matches(".desktop"));
    user.into_iter()
        .chain(env::split_paths(&dirs))
        .find_map(|folder| fs::read_to_string(folder.join("autostart").join(&name)).ok())
        .is_some_and(|entry| {
            !entry.lines().any(|line| {
                matches!(
                    line.trim(),
                    "Hidden=true" | "X-GNOME-Autostart-enabled=false"
                )
            })
        })
}
