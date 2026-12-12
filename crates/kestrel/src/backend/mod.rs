mod event;
pub(crate) mod host;

pub(crate) use event::{Event, OutputInfo};

use crate::Error;
use crate::poller::{BACKEND, Poller};
use crate::render::{NewTarget, Presentation};
use crate::state::{CursorRequest, State};
use host::Host;

const INITIAL_SIZE: (u32, u32) = (1280, 800);

pub(crate) enum Backend {
    Host(Host),
}

impl Backend {
    pub(crate) fn open() -> Result<Self, Error> {
        Ok(Self::Host(Host::open(INITIAL_SIZE)?))
    }

    pub(crate) fn main_device(&self) -> u64 {
        match self {
            Self::Host(host) => host.main_device(),
        }
    }

    pub(crate) fn watch(&self, poller: &Poller) -> Result<(), Error> {
        match self {
            Self::Host(host) => poller.watch(host.fd(), BACKEND.start),
        }
    }

    pub(crate) fn dispatch(&mut self, _token: u64) -> Result<Vec<Event>, Error> {
        match self {
            Self::Host(host) => host.dispatch(),
        }
    }

    pub(crate) fn ready(&self, _output: u32) -> bool {
        match self {
            Self::Host(host) => host.ready(),
        }
    }

    pub(crate) fn add_target(&mut self, _output: u32, target: NewTarget) -> Result<(), Error> {
        match self {
            Self::Host(host) => host.add_target(target),
        }
        Ok(())
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        match self {
            Self::Host(host) => host.remove_target(id),
        }
    }

    pub(crate) fn present(&mut self, _output: u32, presentation: Presentation) -> Result<(), Error> {
        match self {
            Self::Host(host) => host.present(presentation),
        }
        Ok(())
    }

    pub(crate) fn request_frame(&mut self, _output: u32) -> Result<(), Error> {
        match self {
            Self::Host(host) => host.request_frame(),
        }
        Ok(())
    }

    pub(crate) fn update_cursor(&mut self, state: &mut State) {
        let requests: Vec<CursorRequest> = state.cursor_requests.drain(..).collect();
        match self {
            Self::Host(host) => {
                for request in requests {
                    match request {
                        CursorRequest::CursorShape(shape) => host.set_cursor_shape(shape),
                        CursorRequest::HideCursor => host.hide_cursor(),
                    }
                }
            }
        }
        state.cursor_moved = false;
    }

    pub(crate) fn flush(&mut self) -> Result<(), Error> {
        match self {
            Self::Host(host) => host.flush(),
        }
    }
}
