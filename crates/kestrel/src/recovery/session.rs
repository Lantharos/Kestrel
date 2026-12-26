use std::env;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::lost::names_an_app;
use super::note::{Placement, SavedWindow};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Ending {
    Running,
    Ordinary,
    Update,
}

#[derive(Serialize, Deserialize)]
struct Record {
    ending: Ending,
    windows: Vec<Recorded>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Recorded {
    pub(super) copy: i32,
    #[serde(flatten)]
    pub(super) placement: Placement,
}

#[derive(Default)]
pub(super) struct Session {
    ended: bool,
    written: String,
}

fn folder() -> Option<PathBuf> {
    let root = env::var_os("KESTREL_SESSION_DIR")
        .or_else(|| env::var_os("XDG_STATE_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    Some(root.join("kestrel/session"))
}

impl Session {
    pub(super) fn note(&mut self, windows: Vec<SavedWindow>) {
        if !self.ended
            && let Err(error) = self.save(windows, Ending::Running)
        {
            eprintln!("kestrel: the session couldn't be saved: {error}");
        }
    }

    pub(super) fn end(&mut self, windows: Vec<SavedWindow>, ending: Ending) -> io::Result<()> {
        if !self.ended {
            self.save(windows, ending)?;
            self.ended = true;
        }
        Ok(())
    }

    pub(super) fn resume(&mut self, windows: Vec<SavedWindow>) {
        if self.ended {
            self.ended = false;
            self.note(windows);
        }
    }

    fn save(&mut self, windows: Vec<SavedWindow>, ending: Ending) -> io::Result<()> {
        let mut processes: Vec<i32> = Vec::new();
        let windows = windows
            .into_iter()
            .filter(|window| window.primary && names_an_app(&window.placement.app_id))
            .map(|window| {
                let known = processes.iter().position(|pid| *pid == window.pid);
                let copy = known.unwrap_or_else(|| {
                    processes.push(window.pid);
                    processes.len() - 1
                });
                Recorded {
                    copy: copy as i32,
                    placement: window.placement,
                }
            })
            .collect();
        let page = serde_json::to_string(&Record { ending, windows })?;
        if page == self.written {
            return Ok(());
        }
        let folder = folder().ok_or_else(|| io::Error::other("Missing state directory"))?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        super::note::write(&folder, &page, true)?;
        self.written = page;
        Ok(())
    }
}

pub(super) fn read(reopen: bool) -> Vec<Recorded> {
    let Some(folder) = folder() else {
        return Vec::new();
    };
    let Ok(data) = fs::read(folder.join(super::note::NOTE)) else {
        return Vec::new();
    };
    match serde_json::from_slice::<Record>(&data) {
        Ok(record) if record.ending != Ending::Ordinary || reopen => record.windows,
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
