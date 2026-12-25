mod associate;
mod linger;
mod process;
mod scale;
mod selection;
mod settings;
mod sockets;
mod wm;

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use wayland_server::backend::ObjectId;
use x11rb::connection::Connection;

use crate::Error;
use crate::follow::Followed;
use crate::poller::{Poller, XWAYLAND};
use crate::rect::Rect;
use crate::state::State;
use crate::trust::Sandbox;
use process::Process;
pub(crate) use scale::x11_scale_for;
use sockets::Sockets;
use wm::Wm;

const LISTENING: u64 = XWAYLAND.start;
const READY: u64 = XWAYLAND.start + 1;
const EXITED: u64 = XWAYLAND.start + 2;
const CONNECTION: u64 = XWAYLAND.start + 3;
const LINGERED: u64 = XWAYLAND.start + 4;

const GTK: u64 = XWAYLAND.start + 5;
const SESSION: u64 = XWAYLAND.start + 6;
const CLIPBOARD: u64 = XWAYLAND.start + 7;

pub(crate) struct Xwayland {
    gtk_feed: Option<Followed<settings::Gtk>>,
    gtk: settings::Gtk,
    loading: Option<settings::Loading>,
    session: settings::Session,
    wayland: std::ffi::OsString,
    pub(crate) scale: i32,
    pub(crate) upscaled_apps: Vec<String>,
    sockets: Option<Sockets>,
    process: Option<Process>,
    wm: Option<Wm>,
    linger: Option<OwnedFd>,
    pub(crate) pending_serials: HashMap<ObjectId, u64>,
    committed_serials: HashMap<u64, ObjectId>,
}

impl Default for Xwayland {
    fn default() -> Self {
        Self {
            gtk_feed: None,
            gtk: settings::Gtk::default(),
            loading: None,
            session: settings::Session::default(),
            wayland: std::ffi::OsString::new(),
            scale: 1,
            upscaled_apps: Vec::new(),
            sockets: None,
            process: None,
            wm: None,
            linger: None,
            pending_serials: HashMap::new(),
            committed_serials: HashMap::new(),
        }
    }
}

impl Xwayland {
    pub(crate) fn open(poller: &Poller, wayland: &std::ffi::OsStr) -> Self {
        match Sockets::open().and_then(|sockets| {
            listen(poller, &sockets)?;
            let linger = linger::timer()?;
            poller.watch(&linger, LINGERED)?;
            Ok((sockets, linger))
        }) {
            Ok((sockets, linger)) => Self {
                wayland: wayland.to_owned(),
                sockets: Some(sockets),
                linger: Some(linger),
                ..Self::default()
            },
            Err(error) => {
                eprintln!("kestrel: X11 apps are unavailable: {error}");
                Self::default()
            }
        }
    }

    pub(crate) fn display(&self) -> Option<String> {
        self.sockets
            .as_ref()
            .map(|sockets| format!(":{}", sockets.display))
    }

    pub(crate) fn close(&self, window: u32) {
        if let Some(wm) = &self.wm {
            wm.close(window);
        }
    }

    pub(crate) fn ping(&self, window: u32, serial: u32) -> bool {
        self.wm.as_ref().is_some_and(|wm| wm.ping(window, serial))
    }

    pub(crate) fn force_quit(&self, window: u32) {
        if let Some(wm) = &self.wm {
            wm.force_quit(window);
        }
    }

    pub(crate) fn drawn_geometry(&self, window: u32, drawn: (u32, u32)) -> Option<Rect> {
        let wm = self.wm.as_ref()?;
        let outer = Rect::new(0, 0, drawn.0 as i32, drawn.1 as i32);
        wm.windows
            .get(&window)?
            .properties
            .logical(outer, wm.space(window, self.scale))
            .geometry
    }

    pub(crate) fn sandbox_of(&self, window: u32) -> Sandbox {
        self.wm
            .as_ref()
            .map_or_else(Sandbox::unknown, |wm| wm.sandbox_of(window))
    }
}

fn listen(poller: &Poller, sockets: &Sockets) -> Result<(), Error> {
    poller.watch(&sockets.listener, LISTENING)
}

impl State {
    pub(crate) fn xwayland_event(&mut self, token: u64) {
        let result = match token {
            LISTENING => self.start_xwayland(),
            READY => self.xwayland_ready(),
            EXITED => self.xwayland_exited(),
            CONNECTION => {
                self.dispatch_x11();
                Ok(())
            }
            SESSION => {
                if let Some(loading) = self.xwayland.loading.take() {
                    self.xwayland.session = loading.finish();
                    self.x11_settings_changed();
                }
                Ok(())
            }
            GTK => {
                if let Some(gtk) = self.xwayland.gtk_feed.as_ref().and_then(Followed::latest) {
                    self.xwayland.gtk = gtk;
                    self.x11_settings_changed();
                }
                Ok(())
            }
            LINGERED => self.xwayland_lingered(),
            CLIPBOARD => {
                if let Some(wm) = &mut self.xwayland.wm {
                    wm.expire_transfers();
                }
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            eprintln!("kestrel: Xwayland failed: {error}");
            self.xwayland.wm = None;
            self.xwayland.process = None;
        }
    }

    fn start_xwayland(&mut self) -> Result<(), Error> {
        let Some(sockets) = &self.xwayland.sockets else {
            return Ok(());
        };
        self.poller.unwatch(&sockets.listener)?;
        if self.xwayland.gtk_feed.is_none() {
            let feed = settings::Gtk::follow()?;
            self.poller.watch(feed.fd(), GTK)?;
            self.xwayland.gtk_feed = Some(feed);
        }
        let loading = settings::Loading::start()?;
        self.poller.watch(&loading.ready, SESSION)?;
        self.xwayland.loading = Some(loading);
        let process = Process::spawn(sockets, &mut self.display, self.activation.inputs)?;
        self.poller.watch(&process.ready, READY)?;
        self.poller.watch(&process.exited, EXITED)?;
        self.xwayland.process = Some(process);
        Ok(())
    }

    fn xwayland_ready(&mut self) -> Result<(), Error> {
        let Some(process) = self.xwayland.process.as_mut() else {
            return Ok(());
        };
        self.poller.unwatch(&process.ready)?;
        let Some(stream) = process.wm.take() else {
            return Ok(());
        };
        let wm = Wm::connect(stream)?;
        self.poller.watch(wm.connection.stream(), CONNECTION)?;
        self.poller.watch(wm.transfer_timer.fd(), CLIPBOARD)?;
        if let Some(sockets) = &self.xwayland.sockets {
            match std::process::Command::new("/usr/libexec/ibus-x11")
                .env("DISPLAY", format!(":{}", sockets.display))
                .env("GDK_BACKEND", "x11")
                .env("WAYLAND_DISPLAY", &self.xwayland.wayland)
                .spawn()
            {
                Ok(child) => process.ibus = Some(child),
                Err(error) => eprintln!("kestrel: X11 input methods unavailable: {error}"),
            }
        }
        self.xwayland.wm = Some(wm);
        self.claim_x11_selection();
        self.x11_settings_changed();
        self.x11_windows_changed();
        Ok(())
    }

    fn xwayland_exited(&mut self) -> Result<(), Error> {
        self.xwayland.wm = None;
        self.xwayland.process = None;
        self.xwayland.loading = None;
        self.xwayland.session = settings::Session::default();
        self.xwayland.pending_serials.clear();
        self.xwayland.committed_serials.clear();
        self.forget_x11_selections();
        if let Some(sockets) = &self.xwayland.sockets {
            listen(&self.poller, sockets)?;
        }
        Ok(())
    }

    fn dispatch_x11(&mut self) {
        while let Some(wm) = self.xwayland.wm.as_mut() {
            match wm.connection.poll_for_event() {
                Ok(Some(event)) => self.x11_event(event),
                Ok(None) => break,
                Err(error) => {
                    eprintln!("kestrel: the X11 connection closed: {error}");
                    self.xwayland.wm = None;
                }
            }
        }
        if let Some(wm) = &self.xwayland.wm {
            let _ = wm.connection.flush();
        }
    }

    pub(crate) fn xwayland_committed(&mut self, surface: &ObjectId) {
        let Some(serial) = self.xwayland.pending_serials.remove(surface) else {
            return;
        };
        self.xwayland
            .committed_serials
            .insert(serial, surface.clone());
        let window = self.xwayland.wm.as_ref().and_then(|wm| {
            wm.windows
                .iter()
                .find(|(_, window)| window.serial == Some(serial))
                .map(|(&id, _)| id)
        });
        if let Some(window) = window {
            self.associate(window);
        }
    }

    pub(crate) fn xwayland_forget_surface(&mut self, surface: &ObjectId) {
        self.xwayland.pending_serials.remove(surface);
        self.xwayland
            .committed_serials
            .retain(|_, known| known != surface);
        if let Some(wm) = self.xwayland.wm.as_mut() {
            for window in wm.windows.values_mut() {
                if window.surface.as_ref() == Some(surface) {
                    window.surface = None;
                }
            }
        }
    }
}
