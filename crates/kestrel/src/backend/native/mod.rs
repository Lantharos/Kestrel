mod cursor;
mod drm;
mod input;
mod master;
mod session;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use libseat::SeatEvent;

use crate::Error;
use crate::backend::Xkb;
use crate::backend::keyboard::KeyAction;
use crate::backend::{DisplayMode, Event, Placed, Placement};
use crate::color::Correction;
use crate::gpu::ScreenMemory;
use crate::poller::{BACKEND, Poller};
use crate::render::texture::DmabufParams;
use crate::render::{NewTarget, Presentation};
use crate::state::{CursorRequest, State};
use cursor::Pointer;
use drm::{Detect, Drm};
use input::Input;
use input::Pointing;
use master::MasterWait;
use session::Session;

const SESSION: u64 = BACKEND.start;
const DISPLAY: u64 = BACKEND.start + 1;
const INPUT: u64 = BACKEND.start + 2;
const HOTPLUG: u64 = BACKEND.start + 3;
const MASTER: u64 = BACKEND.start + 4;
const PALM: u64 = BACKEND.start + 5;
const RETRY: u64 = BACKEND.start + 6;

pub(crate) struct Native {
    session: Rc<RefCell<Session>>,
    drm: Drm,
    pub(crate) input: Input,
    master: MasterWait,
    hotplug: udev::MonitorSocket,
    pointer: Pointer,
    pending: Vec<Event>,
}

impl Native {
    pub(crate) fn open(xkb: &Xkb, group: u32, pointing: Pointing) -> Result<Self, Error> {
        let session = Session::open()?;
        let path = primary_card()?;
        let fd = session.borrow_mut().open_device(&path)?;
        let drm = Drm::new(fd, &path)?;
        let input = Input::new(session.clone(), xkb, group, pointing)?;
        let pending = vec![input.keyboard.keymap_event()?];
        let hotplug = udev::MonitorBuilder::new()?
            .match_subsystem("drm")?
            .listen()?;
        let mut native = Self {
            session,
            drm,
            input,
            master: MasterWait::new()?,
            hotplug,
            pointer: Pointer::new(),
            pending,
        };
        let mut queued = std::mem::take(&mut native.pending);
        native.dispatch_input(&mut queued)?;
        if native.session.borrow().active() {
            native.take_over(&mut queued)?;
        }
        native.dispatch_session(&mut queued)?;
        native.pending = queued;
        Ok(native)
    }

    pub(crate) fn leave_greeter_frame(&mut self) {
        if self.session.borrow().active() {
            self.drm.leave_greeter_frame();
        }
    }

    pub(crate) fn main_device(&self) -> Result<u64, Error> {
        self.drm.device_number()
    }

    pub(crate) fn screen_memory(&self) -> Result<ScreenMemory, Error> {
        self.drm.screen_memory()
    }

    pub(crate) fn watch(&self, poller: &Poller) -> Result<(), Error> {
        poller.watch(self.session.borrow_mut().fd()?, SESSION)?;
        poller.watch(self.drm.fd(), DISPLAY)?;
        poller.watch(self.drm.retry_fd(), RETRY)?;
        poller.watch(self.input.fd(), INPUT)?;
        poller.watch(self.master.fd(), MASTER)?;
        poller.watch(self.input.palm_fd(), PALM)?;
        poller.watch(self.hotplug.as_fd(), HOTPLUG)
    }

    pub(crate) fn dispatch(&mut self, token: u64) -> Result<Vec<Event>, Error> {
        let mut events = std::mem::take(&mut self.pending);
        match token {
            SESSION => self.dispatch_session(&mut events)?,
            DISPLAY => self.drm.dispatch(&mut events)?,
            INPUT => self.dispatch_input(&mut events)?,
            PALM => self.input.palm_expired(&mut events),
            RETRY => self.drm.retry(&mut events),
            HOTPLUG => {
                if let Some(detect) = self.replugged()
                    && self.session.borrow().active()
                    && !self.master.waiting()
                {
                    self.drm.probe(&detect, &mut events)?;
                    self.pointer.forget();
                }
            }
            MASTER => {
                self.master.drain();
                if self.session.borrow().active() {
                    self.take_over(&mut events)?;
                }
            }
            _ => {}
        }
        Ok(events)
    }

    fn replugged(&self) -> Option<Detect> {
        let connectors: Vec<Option<u32>> = self
            .hotplug
            .iter()
            .filter(|event| event.devnode().is_some_and(|node| node == self.drm.path))
            .map(|event| event.property_value("CONNECTOR")?.to_str()?.parse().ok())
            .collect();
        if connectors.is_empty() {
            return None;
        }
        let named: Option<Vec<u32>> = connectors.into_iter().collect();
        Some(named.map_or(Detect::Every, Detect::Only))
    }

    fn dispatch_input(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        match self.input.dispatch(events)? {
            Some(_) if crate::confinement::kiosk() => {}
            Some(KeyAction::SwitchSession(target)) => self.session.borrow_mut().switch_to(target),
            Some(KeyAction::Terminate) => events.push(Event::Close),
            None => {}
        }
        Ok(())
    }

    fn dispatch_session(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        loop {
            let changes = self.session.borrow_mut().dispatch()?;
            if changes.is_empty() {
                return Ok(());
            }
            self.apply_session_changes(changes, events)?;
        }
    }

    fn apply_session_changes(
        &mut self,
        changes: Vec<SeatEvent>,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        for change in changes {
            match change {
                SeatEvent::Disable => {
                    self.master.stop();
                    self.input.suspend();
                    self.drm.pause(events);
                    self.pointer.forget();
                    self.session.borrow_mut().acknowledge_disable()?;
                    events.push(Event::SessionActive(false));
                }
                SeatEvent::Enable => {
                    self.input.resume();
                    self.dispatch_input(events)?;
                    self.take_over(events)?;
                }
            }
        }
        Ok(())
    }

    fn take_over(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        if !self.drm.is_master() {
            self.master.try_later();
            return Ok(());
        }
        self.master.stop();
        self.drm.take_over(events)?;
        events.push(Event::SessionActive(true));
        Ok(())
    }

    pub(crate) fn set_mode(&mut self, output: u32, mode: DisplayMode) -> Vec<Event> {
        let mut events = Vec::new();
        self.drm.set_mode(output, mode, &mut events);
        events
    }

    pub(crate) fn set_enabled(&mut self, output: u32, enabled: bool) -> Result<Vec<Event>, Error> {
        let mut events = Vec::new();
        self.drm.set_enabled(output, enabled, &mut events)?;
        Ok(events)
    }

    pub(crate) fn scan_out(
        &mut self,
        output: u32,
        buffer: u64,
        params: &DmabufParams,
        tears: bool,
    ) -> Result<bool, Error> {
        if !self.session.borrow().active() {
            return Ok(false);
        }
        self.drm.scan_out(output, buffer, params, tears)
    }

    pub(crate) fn place(&mut self, output: u32, placements: &[Placement]) -> Placed {
        if !self.session.borrow().active() {
            return Placed::none(placements.len());
        }
        self.drm.place(output, placements)
    }

    pub(crate) fn flip_planes(&mut self, output: u32) -> bool {
        self.session.borrow().active() && self.drm.flip_planes(output)
    }

    pub(crate) fn forget_client(&mut self, buffer: u64) {
        self.drm.forget_client(buffer);
    }

    pub(crate) fn take_pending(&mut self) -> Vec<Event> {
        self.drm.take_pending()
    }

    pub(crate) fn ready(&self, output: u32) -> bool {
        self.session.borrow().active() && self.drm.ready(output)
    }

    pub(crate) fn add_target(&mut self, output: u32, target: NewTarget) {
        self.drm.add_target(output, target);
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        self.drm.remove_target(id);
    }

    pub(crate) fn present(&mut self, output: u32, presentation: Presentation) {
        self.drm.present(output, presentation);
    }

    pub(crate) fn request_frame(&mut self, output: u32) {
        if self.session.borrow().active() {
            self.drm.request_vblank(output);
        }
    }

    pub(crate) fn blanking(&self, output: u32) -> Option<Duration> {
        self.drm.blanking(output)
    }

    pub(crate) fn updates_pending(&self, output: u32) -> bool {
        self.drm.updates_pending(output)
    }

    pub(crate) fn flush_updates(&mut self, held: impl Fn(u32) -> bool) {
        if self.session.borrow().active() {
            self.drm.flush_updates(held);
        }
    }

    pub(crate) fn update_cursor(
        &mut self,
        state: &mut State,
        requests: Vec<CursorRequest>,
        moved: bool,
    ) -> Result<(), Error> {
        self.pointer.take(requests);
        if !self.session.borrow().active() {
            return Ok(());
        }
        self.pointer.update(&mut self.drm, state, moved)
    }

    pub(crate) fn set_color(
        &mut self,
        output: u32,
        correction: &Correction,
    ) -> Result<bool, Error> {
        self.drm.set_color(output, correction)
    }

    pub(crate) fn set_asleep(&mut self, asleep: bool) {
        if self.session.borrow().active() {
            self.drm.set_asleep(asleep);
        }
    }

    pub(crate) fn set_vrr(&mut self, output: u32, wanted: bool) {
        self.drm.set_vrr(output, wanted);
    }
}

fn primary_card() -> Result<PathBuf, Error> {
    let mut enumerator = udev::Enumerator::new()?;
    enumerator.match_subsystem("drm")?;
    enumerator.match_sysname("card[0-9]*")?;
    let devices: Vec<udev::Device> = enumerator.scan_devices()?.collect();
    let connected: Vec<PathBuf> = devices
        .iter()
        .filter(|device| {
            device
                .attribute_value("status")
                .is_some_and(|status| status == "connected")
        })
        .filter_map(|connector| Some(connector.parent()?.syspath().to_owned()))
        .collect();
    devices
        .iter()
        .filter_map(|device| {
            let node = device.devnode()?.to_owned();
            let shows = connected.iter().any(|card| card == device.syspath());
            let boot = device
                .parent_with_subsystem("pci")
                .ok()
                .flatten()
                .and_then(|pci| pci.attribute_value("boot_vga").map(|value| value == "1"))
                .unwrap_or(false);
            Some(((shows, boot), node))
        })
        .min_by_key(|&(rank, _)| Reverse(rank))
        .map(|(_, node)| node)
        .ok_or_else(|| "there is no graphics card".into())
}
