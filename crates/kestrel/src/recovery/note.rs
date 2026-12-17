use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Snapped, Window};

pub(super) const NOTE: &str = "windows.json";
const DRAFT: &str = "windows.json.part";

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct SavedSnap {
    tile: [i32; 4],
    edges: u32,
    restore: (i32, i32),
}

impl SavedSnap {
    fn of(snapped: &Snapped) -> Self {
        let tile = snapped.tile;
        Self {
            tile: [tile.x0, tile.y0, tile.width(), tile.height()],
            edges: snapped.edges,
            restore: snapped.restore,
        }
    }

    pub(crate) fn snapped(&self) -> Snapped {
        let [x, y, width, height] = self.tile;
        Snapped {
            tile: Rect::new(x, y, width, height),
            edges: self.edges,
            restore: self.restore,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedWindow {
    pub(crate) pid: i32,
    pub(crate) primary: bool,
    pub(crate) workspace: usize,
    pub(crate) sticky: bool,
    pub(crate) app_id: String,
    pub(crate) title: String,
    pub(crate) position: (i32, i32),
    pub(crate) size: (i32, i32),
    pub(crate) maximized: bool,
    pub(crate) fullscreen: bool,
    pub(crate) minimized: bool,
    pub(crate) above: bool,
    pub(crate) snapped: Option<SavedSnap>,
    pub(crate) focused: bool,
}

impl SavedWindow {
    fn of(window: &Window, pid: i32, focused: bool, frame: Rect, workspace: usize) -> Self {
        let (position, size) = match window.restore {
            Some(restore) if window.maximized || window.fullscreen => (
                (restore.x0, restore.y0),
                (restore.width(), restore.height()),
            ),
            _ => (window.position, (frame.width(), frame.height())),
        };
        Self {
            pid,
            primary: window.parent.is_none()
                && !window.x11_dialog
                && !window.modal
                && window.listed(),
            workspace,
            sticky: window.sticky,
            app_id: window.listing.app_id.clone(),
            title: window.listing.title.clone(),
            position,
            size,
            maximized: window.maximized,
            fullscreen: window.fullscreen,
            minimized: window.minimized,
            above: window.always_on_top,
            snapped: window.snapped.as_ref().map(SavedSnap::of),
            focused,
        }
    }
}

pub(crate) fn read(folder: &Path) -> Vec<SavedWindow> {
    fs::read(folder.join(NOTE))
        .ok()
        .and_then(|note| serde_json::from_slice(&note).ok())
        .unwrap_or_default()
}

pub(crate) struct Writer {
    pages: Sender<String>,
    written: String,
}

impl Writer {
    pub(crate) fn start(folder: PathBuf) -> Self {
        let (pages, waiting) = mpsc::channel::<String>();
        thread::spawn(move || {
            while let Ok(mut page) = waiting.recv() {
                while let Ok(newer) = waiting.try_recv() {
                    page = newer;
                }
                if let Err(error) = write(&folder, &page) {
                    eprintln!("kestrel: the open windows couldn't be noted: {error}");
                }
            }
        });
        Self {
            pages,
            written: String::new(),
        }
    }

    pub(crate) fn write(&mut self, page: String) {
        if page != self.written {
            self.written = page.clone();
            let _ = self.pages.send(page);
        }
    }
}

pub(super) fn write(folder: &Path, page: &str) -> std::io::Result<()> {
    let draft = folder.join(DRAFT);
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&draft)?
        .write_all(page.as_bytes())?;
    fs::rename(draft, folder.join(NOTE))
}

impl State {
    pub(crate) fn open_windows(&self) -> Vec<SavedWindow> {
        self.windows
            .stack
            .iter()
            .filter(|window| window.mapped)
            .filter_map(|window| {
                let pid = window.pid.filter(|pid| *pid > 0)?;
                let focused = self.windows.focused.as_ref() == Some(&window.surface);
                let frame = self.windows.frame(window, &self.surfaces)?;
                let workspace = self.workspaces.index_of(window.workspace).unwrap_or(0);
                Some(SavedWindow::of(window, pid, focused, frame, workspace))
            })
            .collect()
    }
}
