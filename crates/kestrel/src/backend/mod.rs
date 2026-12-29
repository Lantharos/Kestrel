pub(crate) mod cursor;
mod event;
mod headless;
pub(crate) mod host;
mod keyboard;
mod native;
mod planes;
pub(crate) mod tablet;
mod touch;

pub(crate) use event::{DisplayMode, DisplayRequest, Event, KeysFeature, OutputInfo};
pub(crate) use keyboard::{Xkb, sealed_memfd};
pub(crate) use planes::{Placed, Placement};
pub(crate) use tablet::TabletEvent;
pub(crate) use touch::{Gesture, GestureEvent, TouchEvent};

use std::time::Duration;

use crate::Error;
use crate::color::Correction;
use crate::gpu::ScreenMemory;
use crate::poller::{BACKEND, KEYS, Poller};
use crate::render::texture::DmabufParams;
use crate::render::{NewTarget, Presentation};
use crate::settings::{KeyboardAccess, Settings};
use crate::state::State;
use headless::Headless;
use host::Host;
use native::Native;

const INITIAL_SIZE: (u32, u32) = (1280, 800);

pub(crate) enum Choice {
    Automatic,
    Nested,
    Tandem((u32, u32), (i32, i32)),
    Native,
    Headless {
        size: (u32, u32),
        physical_mm: (i32, i32),
    },
}

pub(crate) enum Backend {
    Host(Box<Host>),
    Native(Box<Native>),
    Headless(Box<Headless>),
}

fn nested_outputs() -> u32 {
    std::env::var("KESTREL_NESTED_OUTPUTS")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(1)
}

impl Backend {
    pub(crate) fn open(
        choice: Choice,
        xkb: &Xkb,
        group: u32,
        settings: &Settings,
    ) -> Result<Self, Error> {
        let nested = match choice {
            Choice::Tandem(size, physical_mm) => {
                return Ok(Self::Host(Box::new(Host::open(
                    size,
                    1,
                    xkb,
                    group,
                    Some(physical_mm),
                )?)));
            }
            Choice::Headless { size, physical_mm } => {
                return Ok(Self::Headless(Box::new(Headless::open(
                    size,
                    physical_mm,
                    xkb,
                    group,
                )?)));
            }
            Choice::Nested => true,
            Choice::Native => false,
            Choice::Automatic => std::env::var_os("WAYLAND_DISPLAY").is_some(),
        };
        Ok(if nested {
            Self::Host(Box::new(Host::open(
                INITIAL_SIZE,
                nested_outputs(),
                xkb,
                group,
                None,
            )?))
        } else {
            Self::Native(Box::new(Native::open(xkb, group, settings.pointing())?))
        })
    }

    pub(crate) fn is_headless(&self) -> bool {
        matches!(self, Self::Headless(_))
    }

    pub(crate) fn main_device(&self) -> Result<u64, Error> {
        match self {
            Self::Host(host) => Ok(host.main_device()),
            Self::Headless(headless) => Ok(headless.main_device()),
            Self::Native(native) => native.main_device(),
        }
    }

    pub(crate) fn scanout_device(&self) -> Result<Option<u64>, Error> {
        match self {
            Self::Host(_) | Self::Headless(_) => Ok(None),
            Self::Native(native) => native.main_device().map(Some),
        }
    }

    pub(crate) fn screen_memory(&self) -> Result<Option<ScreenMemory>, Error> {
        match self {
            Self::Host(_) | Self::Headless(_) => Ok(None),
            Self::Native(native) => native.screen_memory().map(Some),
        }
    }

    pub(crate) fn scan_out(
        &mut self,
        output: u32,
        buffer: u64,
        params: &DmabufParams,
        tears: bool,
    ) -> Result<bool, Error> {
        match self {
            Self::Host(_) | Self::Headless(_) => Ok(false),
            Self::Native(native) => native.scan_out(output, buffer, params, tears),
        }
    }

    pub(crate) fn place(&mut self, output: u32, placements: &[Placement]) -> Placed {
        match self {
            Self::Host(_) | Self::Headless(_) => Placed::none(placements.len()),
            Self::Native(native) => native.place(output, placements),
        }
    }

    pub(crate) fn flip_planes(&mut self, output: u32) -> bool {
        match self {
            Self::Host(_) | Self::Headless(_) => false,
            Self::Native(native) => native.flip_planes(output),
        }
    }

    pub(crate) fn forget_client(&mut self, buffer: u64) {
        if let Self::Native(native) = self {
            native.forget_client(buffer);
        }
    }

    pub(crate) fn watch(&mut self, poller: &Poller) -> Result<(), Error> {
        poller.watch(self.keyboard().access.fd(), KEYS)?;
        match self {
            Self::Host(host) => poller.watch(host.fd(), BACKEND.start),
            Self::Headless(headless) => poller.watch(headless.fd(), BACKEND.start),
            Self::Native(native) => native.watch(poller),
        }
    }

    pub(crate) fn input_settings_changed(&mut self, state: &mut State) {
        if !matches!(self, Self::Host(_)) {
            let (rate, delay) = state.settings.keyboard_repeat();
            state.repeat_changed(rate, delay);
        }
        if let Self::Native(native) = self {
            native.input.configure_pointing(state.settings.pointing());
        }
    }

    pub(crate) fn follow_keyboard_access(&mut self, settings: KeyboardAccess) -> Vec<Event> {
        let mut events = Vec::new();
        self.keyboard().follow_access(settings, &mut events);
        events
    }

    pub(crate) fn keyboard_access_due(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.keyboard().access_due(&mut events);
        events
    }

    pub(crate) fn dispatch(&mut self, token: u64) -> Result<Vec<Event>, Error> {
        match self {
            Self::Host(host) => host.dispatch(),
            Self::Headless(headless) => headless.dispatch(),
            Self::Native(native) => native.dispatch(token),
        }
    }

    pub(crate) fn set_keymap(&mut self, xkb: &Xkb, group: u32) -> Result<Vec<Event>, Error> {
        let mut events = Vec::new();
        self.keyboard().set_keymap(xkb, group, &mut events)?;
        Ok(events)
    }

    pub(crate) fn consume_modifiers(&mut self, keys: Vec<u32>) -> Vec<Event> {
        let mut events = Vec::new();
        self.keyboard().consume_modifiers(keys, &mut events);
        events
    }

    pub(crate) fn remote_key(&mut self, time: u32, key: u32, pressed: bool) -> Vec<Event> {
        let mut events = Vec::new();
        self.keyboard().key(time, key, pressed, &mut events);
        events
    }

    pub(crate) fn press_keysym(&mut self, time: u32, keysym: u32, pressed: bool) -> Vec<Event> {
        let mut events = Vec::new();
        let keyboard = self.keyboard();
        if let Some(key) = keyboard.key_for(keysym) {
            keyboard.key(time, key, pressed, &mut events);
        }
        events
    }

    pub(crate) fn configure_tablets(&mut self, config: tablet::DeviceConfig) {
        if let Self::Native(native) = self {
            native.input.configure_tablets(config);
        }
    }

    pub(crate) fn lock_group(&mut self, group: u32) -> Vec<Event> {
        let mut events = Vec::new();
        self.keyboard().lock_group(group, &mut events);
        events
    }

    pub(crate) fn lock_num(&mut self, on: bool) -> Vec<Event> {
        let mut events = Vec::new();
        self.keyboard().lock_num(on, &mut events);
        events
    }

    fn keyboard(&mut self) -> &mut keyboard::Keyboard {
        match self {
            Self::Host(host) => &mut host.keyboard,
            Self::Headless(headless) => &mut headless.keyboard,
            Self::Native(native) => &mut native.input.keyboard,
        }
    }

    pub(crate) fn apply(&mut self, request: DisplayRequest) -> Result<Vec<Event>, Error> {
        match (self, request) {
            (Self::Host(_) | Self::Headless(_), DisplayRequest::Mode(output, mode)) => {
                Ok(vec![Event::ModeSettled {
                    output,
                    mode,
                    accepted: false,
                }])
            }
            (Self::Host(_) | Self::Headless(_), _) => Ok(Vec::new()),
            (Self::Native(native), DisplayRequest::Mode(output, mode)) => {
                Ok(native.set_mode(output, mode))
            }
            (Self::Native(native), DisplayRequest::Relight(output, mode)) => {
                let mut events = native.set_mode(output, mode);
                events.retain(|event| matches!(event, Event::Frame { .. }));
                Ok(events)
            }
            (Self::Native(native), DisplayRequest::Power(output, enabled)) => {
                native.set_enabled(output, enabled)
            }
            (Self::Native(native), DisplayRequest::Asleep(asleep)) => {
                native.set_asleep(asleep);
                Ok(Vec::new())
            }
        }
    }

    pub(crate) fn take_pending(&mut self) -> Vec<Event> {
        match self {
            Self::Host(_) | Self::Headless(_) => Vec::new(),
            Self::Native(native) => native.take_pending(),
        }
    }

    pub(crate) fn ready(&self, output: u32) -> bool {
        match self {
            Self::Host(host) => host.ready(output),
            Self::Headless(headless) => headless.ready(output),
            Self::Native(native) => native.ready(output),
        }
    }

    pub(crate) fn add_target(&mut self, output: u32, target: NewTarget) {
        match self {
            Self::Host(host) => host.add_target(output, target),
            Self::Headless(_) => {}
            Self::Native(native) => native.add_target(output, target),
        }
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        match self {
            Self::Host(host) => host.remove_target(id),
            Self::Headless(_) => {}
            Self::Native(native) => native.remove_target(id),
        }
    }

    pub(crate) fn present(&mut self, output: u32, presentation: Presentation) {
        match self {
            Self::Host(host) => host.present(output, presentation),
            Self::Headless(headless) => headless.present(output, presentation),
            Self::Native(native) => native.present(output, presentation),
        }
    }

    pub(crate) fn request_frame(&mut self, output: u32) {
        match self {
            Self::Host(host) => host.request_frame(output),
            Self::Headless(headless) => headless.request_frame(output),
            Self::Native(native) => native.request_frame(output),
        }
    }

    pub(crate) fn set_color(
        &mut self,
        output: u32,
        correction: &Correction,
    ) -> Result<bool, Error> {
        match self {
            Self::Host(_) | Self::Headless(_) => Ok(false),
            Self::Native(native) => native.set_color(output, correction),
        }
    }

    pub(crate) fn set_variable_refresh(&mut self, output: u32, wanted: bool) {
        if let Self::Native(native) = self {
            native.set_vrr(output, wanted);
        }
    }

    pub(crate) fn update_cursor(&mut self, state: &mut State) -> Result<(), Error> {
        if state.cursor_requests.is_empty() && !state.cursor_moved {
            return Ok(());
        }
        let requests = std::mem::take(&mut state.cursor_requests);
        let moved = std::mem::take(&mut state.cursor_moved);
        match self {
            Self::Host(host) => host.update_cursor(state, requests, moved),
            Self::Headless(headless) => headless.update_cursor(state, requests, moved),
            Self::Native(native) => native.update_cursor(state, requests, moved),
        }
    }

    pub(crate) fn in_tandem_window(&self) -> bool {
        matches!(self, Self::Host(host) if host.in_tandem_window())
    }

    pub(crate) fn show_agent_use(&mut self, state: &State) {
        if let Self::Host(host) = self {
            host.show_agent_use(state.agent_use());
        }
    }

    pub(crate) fn blanking(&self, output: u32) -> Option<Duration> {
        match self {
            Self::Host(_) => None,
            Self::Headless(_) => Some(Duration::ZERO),
            Self::Native(native) => native.blanking(output),
        }
    }

    pub(crate) fn updates_pending(&self, output: u32) -> bool {
        match self {
            Self::Host(_) | Self::Headless(_) => false,
            Self::Native(native) => native.updates_pending(output),
        }
    }

    pub(crate) fn flush_updates(&mut self, held: impl Fn(u32) -> bool) {
        if let Self::Native(native) = self {
            native.flush_updates(held);
        }
    }

    pub(crate) fn flush(&mut self) -> Result<(), Error> {
        match self {
            Self::Host(host) => host.flush(),
            Self::Native(_) | Self::Headless(_) => Ok(()),
        }
    }
}
