use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;

use futures_channel::oneshot;
use serde::{Deserialize, Serialize};

use super::key::read_key;
use super::session::{Ending, Session};
use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Snapped, Window};

pub(super) const NOTE: &str = "windows.json";
const DRAFT: &str = "windows.json.part";

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct SavedSnap {
    zone: [i32; 4],
    tile: [i32; 4],
    area: [i32; 4],
    edges: u32,
    restore: (i32, i32),
}

impl SavedSnap {
    fn of(snapped: &Snapped) -> Self {
        let sides = |rect: Rect| [rect.x0, rect.y0, rect.width(), rect.height()];
        Self {
            zone: sides(snapped.zone),
            tile: sides(snapped.tile),
            area: sides(snapped.area),
            edges: snapped.edges,
            restore: snapped.restore,
        }
    }

    pub(crate) fn snapped(&self) -> Snapped {
        let rect = |[x, y, width, height]: [i32; 4]| Rect::new(x, y, width, height);
        Snapped {
            zone: rect(self.zone),
            tile: rect(self.tile),
            area: rect(self.area),
            edges: self.edges,
            restore: self.restore,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedWindow {
    pub(crate) pid: i32,
    pub(crate) primary: bool,
    pub(crate) title: String,
    #[serde(flatten)]
    pub(super) placement: Placement,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Placement {
    pub(crate) workspace: usize,
    pub(crate) sticky: bool,
    pub(crate) app_id: String,
    #[serde(default, deserialize_with = "read_key")]
    pub(crate) key: Option<String>,
    pub(crate) opened: u32,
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
    pub(super) fn at_login(placement: Placement) -> Self {
        Self {
            pid: 0,
            primary: true,
            title: String::new(),
            placement,
        }
    }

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
            title: window.listing.title.clone(),
            placement: Placement {
                workspace,
                sticky: window.sticky,
                app_id: window.listing.app_id.clone(),
                key: window.listing.key.clone(),
                opened: window.opened,
                position,
                size,
                maximized: window.maximized,
                fullscreen: window.fullscreen,
                minimized: window.minimized,
                above: window.always_on_top,
                snapped: window.snapped.as_ref().map(SavedSnap::of),
                focused,
            },
        }
    }
}

pub(crate) fn read(folder: &Path) -> Vec<SavedWindow> {
    fs::read(folder.join(NOTE))
        .ok()
        .and_then(|note| serde_json::from_slice(&note).ok())
        .unwrap_or_default()
}

enum Change {
    Windows(Vec<SavedWindow>),
    End(Vec<SavedWindow>, Ending, oneshot::Sender<io::Result<()>>),
    Resume(Vec<SavedWindow>),
}

#[derive(Clone)]
pub(crate) struct Writer(Sender<Change>);

impl Writer {
    pub(super) fn start(folder: PathBuf, durable: bool) -> Self {
        let (pages, waiting) = mpsc::channel();
        thread::spawn(move || {
            let mut session = durable.then(Session::default);
            let mut written = String::new();
            let mut pending = None;
            while let Some(change) = pending.take().or_else(|| waiting.recv().ok()) {
                match change {
                    Change::Windows(mut windows) => {
                        while let Ok(change) = waiting.try_recv() {
                            let Change::Windows(newer) = change else {
                                pending = Some(change);
                                break;
                            };
                            windows = newer;
                        }
                        let page =
                            serde_json::to_string(&windows).expect("windows always serialize");
                        if page != written {
                            match write(&folder, &page, false) {
                                Ok(()) => written = page,
                                Err(error) => eprintln!(
                                    "kestrel: the open windows couldn't be noted: {error}"
                                ),
                            }
                        }
                        if let Some(session) = &mut session {
                            session.note(windows);
                        }
                    }
                    Change::End(windows, ending, done) => {
                        let result = match &mut session {
                            Some(session) => session.end(windows, ending),
                            None => Err(io::Error::other("Not a desktop session")),
                        };
                        let _ = done.send(result);
                    }
                    Change::Resume(windows) => {
                        if let Some(session) = &mut session {
                            session.resume(windows);
                        }
                    }
                }
            }
        });
        Self(pages)
    }

    pub(super) fn write(&self, windows: Vec<SavedWindow>) {
        let _ = self.0.send(Change::Windows(windows));
    }

    pub(crate) async fn end(&self, windows: Vec<SavedWindow>, update: bool) -> io::Result<()> {
        let (done, wait) = oneshot::channel();
        let ending = if update {
            Ending::Update
        } else {
            Ending::Ordinary
        };
        self.0
            .send(Change::End(windows, ending, done))
            .map_err(|_| io::Error::other("Window recorder stopped"))?;
        wait.await.map_err(io::Error::other)?
    }

    pub(crate) fn resume(&self, windows: Vec<SavedWindow>) {
        let _ = self.0.send(Change::Resume(windows));
    }
}

pub(super) fn write(folder: &Path, page: &str, durable: bool) -> io::Result<()> {
    let draft = folder.join(DRAFT);
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&draft)?;
    file.write_all(page.as_bytes())?;
    if durable {
        file.sync_all()?;
    }
    fs::rename(draft, folder.join(NOTE))?;
    if durable {
        File::open(folder)?.sync_all()?;
    }
    Ok(())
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
                let workspace = self
                    .workspaces
                    .desktop_number(window.workspace)
                    .unwrap_or(0);
                Some(SavedWindow::of(window, pid, focused, frame, workspace))
            })
            .collect()
    }
}
