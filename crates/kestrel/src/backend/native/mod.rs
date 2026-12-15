mod cursor;
mod drm;
mod input;
mod master;
mod session;

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::rc::Rc;

use libseat::SeatEvent;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::{DisplayMode, Event};
use crate::output::{map_point, oriented};
use crate::poller::{BACKEND, Poller};
use crate::render::Presentation;
use crate::render::texture::DmabufParams;
use crate::scene::CursorImage;
use crate::seat::DEFAULT_SHAPE;
use crate::settings::Layout;
use crate::state::{CursorRequest, State};
use cursor::Theme;
use drm::Drm;
use input::{Action, Input};
use master::MasterWait;
use session::Session;

const SESSION: u64 = BACKEND.start;
const DISPLAY: u64 = BACKEND.start + 1;
const INPUT: u64 = BACKEND.start + 2;
const HOTPLUG: u64 = BACKEND.start + 3;
const MASTER: u64 = BACKEND.start + 4;
const SOFTWARE_CURSOR_LIMIT: (u32, u32) = (512, 512);

pub(crate) struct Native {
    session: Rc<RefCell<Session>>,
    drm: Drm,
    input: Input,
    master: MasterWait,
    hotplug: udev::MonitorSocket,
    theme: Theme,
    shape: Option<u32>,
    drawn: HashMap<u32, (u32, u32, Transform)>,
    software: Option<Option<(u32, u32)>>,
    pending: Vec<Event>,
}

impl Native {
    pub(crate) fn open(layout: &Layout) -> Result<Self, Error> {
        let session = Session::open()?;
        let path = primary_card()?;
        let fd = session.borrow_mut().open_device(&path)?;
        let drm = Drm::new(fd, &path)?;
        let input = Input::new(session.clone(), layout)?;
        let pending = vec![input.keymap_event()?];
        let hotplug = udev::MonitorBuilder::new()?
            .match_subsystem("drm")?
            .listen()?;
        let mut native = Self {
            session,
            drm,
            input,
            master: MasterWait::new()?,
            hotplug,
            theme: Theme::load(),
            shape: Some(DEFAULT_SHAPE),
            drawn: HashMap::new(),
            software: None,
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

    pub(crate) fn set_layout(&mut self, layout: &Layout) -> Result<Vec<Event>, Error> {
        let mut events = Vec::new();
        self.input.set_layout(layout, &mut events)?;
        Ok(events)
    }

    pub(crate) fn main_device(&self) -> Result<u64, Error> {
        self.drm.device_number()
    }

    pub(crate) fn watch(&self, poller: &Poller) -> Result<(), Error> {
        poller.watch(self.session.borrow_mut().fd()?, SESSION)?;
        poller.watch(self.drm.fd(), DISPLAY)?;
        poller.watch(self.input.fd(), INPUT)?;
        poller.watch(self.master.fd(), MASTER)?;
        poller.watch(self.hotplug.as_fd(), HOTPLUG)
    }

    pub(crate) fn dispatch(&mut self, token: u64) -> Result<Vec<Event>, Error> {
        let mut events = std::mem::take(&mut self.pending);
        match token {
            SESSION => self.dispatch_session(&mut events)?,
            DISPLAY => self.drm.dispatch(&mut events)?,
            INPUT => self.dispatch_input(&mut events)?,
            HOTPLUG => {
                let ours = self
                    .hotplug
                    .iter()
                    .any(|event| event.devnode().is_some_and(|node| node == self.drm.path));
                if ours && self.session.borrow().active() && !self.master.waiting() {
                    self.drm.probe(&mut events)?;
                    self.drawn.clear();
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

    fn dispatch_input(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        if let Some(Action::SwitchSession(target)) = self.input.dispatch(events)? {
            self.session.borrow_mut().switch_to(target);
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
                    self.master.stop()?;
                    self.input.suspend();
                    self.drm.pause();
                    self.drawn.clear();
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
            return self.master.try_later();
        }
        self.master.stop()?;
        self.drm.probe(events)?;
        events.push(Event::SessionActive(true));
        Ok(())
    }

    pub(crate) fn set_mode(&mut self, output: u32, mode: DisplayMode) -> Result<Vec<Event>, Error> {
        let mut events = Vec::new();
        self.drm.set_mode(output, mode, &mut events)?;
        Ok(events)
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
    ) -> Result<bool, Error> {
        if !self.session.borrow().active() {
            return Ok(false);
        }
        self.drm.scan_out(output, buffer, params)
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

    pub(crate) fn add_target(
        &mut self,
        output: u32,
        target: crate::render::NewTarget,
    ) -> Result<(), Error> {
        self.drm.add_target(output, target)
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        self.drm.remove_target(id);
    }

    pub(crate) fn present(&mut self, output: u32, presentation: Presentation) -> Result<(), Error> {
        self.drm.present(
            output,
            presentation.target,
            presentation.release,
            presentation.fence,
            &presentation.damage,
        )
    }

    pub(crate) fn request_frame(&mut self, output: u32) -> Result<(), Error> {
        if self.session.borrow().active() {
            self.drm.request_vblank(output)?;
        }
        Ok(())
    }

    pub(crate) fn update_cursor(
        &mut self,
        state: &mut State,
        requests: Vec<CursorRequest>,
        moved: bool,
    ) -> Result<(), Error> {
        for request in requests {
            self.shape = match request {
                CursorRequest::CursorShape(shape) => Some(shape),
                CursorRequest::HideCursor => None,
            };
        }
        if !self.session.borrow().active() {
            return Ok(());
        }
        if self.drm.heads().iter().any(|head| head.cursor.is_none()) {
            return self.update_software_cursor(state, moved);
        }
        if self.software.take().is_some() {
            state.set_software_cursor(None)?;
            self.drawn.clear();
        }
        let (x, y) = state.seat.position;
        let keys: Vec<u32> = self.drm.heads().iter().map(|head| head.info.key).collect();
        for key in keys {
            let Some(output) = state.output(key) else {
                continue;
            };
            let inside = output.rect().contains(x, y);
            let canvas = oriented(output.transform, output.info.mode);
            let position = self.shape.filter(|_| inside).map(|_| {
                let (x, y) = map_point(
                    output.transform,
                    (
                        (x - f64::from(output.origin.0)) * output.scale,
                        (y - f64::from(output.origin.1)) * output.scale,
                    ),
                    (f64::from(canvas.0), f64::from(canvas.1)),
                );
                (x.floor() as i32, y.floor() as i32)
            });
            let wanted = self
                .shape
                .map(|shape| (shape, output.scale_120(), output.transform));
            let picture = match wanted {
                Some(wanted) if position.is_some() && self.drawn.get(&key) != Some(&wanted) => {
                    let fits = self
                        .drm
                        .heads()
                        .iter()
                        .find(|head| head.info.key == key)
                        .and_then(|head| head.cursor.as_ref())
                        .map(|cursor| cursor.size());
                    let picture = fits
                        .and_then(|fits| {
                            self.theme.picture(
                                wanted.0,
                                output.scale,
                                oriented(output.transform, fits),
                            )
                        })
                        .map(|picture| picture.turned(output.transform));
                    self.drawn.insert(key, wanted);
                    picture
                }
                _ => None,
            };
            self.drm.set_cursor(key, picture.as_ref(), position)?;
        }
        Ok(())
    }

    fn update_software_cursor(&mut self, state: &mut State, moved: bool) -> Result<(), Error> {
        if self.software.is_none() {
            let keys: Vec<u32> = self.drm.heads().iter().map(|head| head.info.key).collect();
            for key in keys {
                self.drm.set_cursor(key, None, None)?;
            }
            self.drawn.clear();
        }
        let scale = state.largest_scale();
        let wanted = self
            .shape
            .map(|shape| (shape, (scale * 120.0).round() as u32));
        if self.software != Some(wanted) {
            self.software = Some(wanted);
            let image = wanted
                .and_then(|(shape, _)| self.theme.picture(shape, scale, SOFTWARE_CURSOR_LIMIT))
                .map(|picture| CursorImage {
                    size: picture.size,
                    hotspot: picture.hotspot,
                    pixels: picture.pixels,
                    scale,
                });
            state.set_software_cursor(image)?;
        }
        state.damaged |= moved && state.software_cursor.is_some();
        Ok(())
    }

    pub(crate) fn set_vrr(&mut self, output: u32, wanted: bool) {
        self.drm.set_vrr(output, wanted);
    }
}

fn primary_card() -> Result<PathBuf, Error> {
    let mut enumerator = udev::Enumerator::new()?;
    enumerator.match_subsystem("drm")?;
    enumerator.match_sysname("card[0-9]*")?;
    let mut cards: Vec<(bool, PathBuf)> = enumerator
        .scan_devices()?
        .filter_map(|device| {
            let node = device.devnode()?.to_owned();
            let boot = device
                .parent_with_subsystem("pci")
                .ok()
                .flatten()
                .and_then(|pci| pci.attribute_value("boot_vga").map(|value| value == "1"))
                .unwrap_or(false);
            Some((boot, node))
        })
        .collect();
    cards.sort_by_key(|(boot, _)| !boot);
    cards
        .into_iter()
        .next()
        .map(|(_, node)| node)
        .ok_or_else(|| "there is no graphics card".into())
}
