use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::rc::Rc;

use libseat::{Device, Seat, SeatEvent};

use crate::Error;

pub(crate) struct Session {
    seat: Seat,
    events: Rc<RefCell<Vec<SeatEvent>>>,
    devices: HashMap<RawFd, Device>,
    active: bool,
}

impl Session {
    pub(crate) fn open() -> Result<Rc<RefCell<Self>>, Error> {
        let events = Rc::new(RefCell::new(Vec::new()));
        let queue = events.clone();
        let mut seat = Seat::open(move |_, event| queue.borrow_mut().push(event))?;
        seat.dispatch(0)?;
        let active = events
            .borrow_mut()
            .drain(..)
            .fold(false, |_, event| matches!(event, SeatEvent::Enable));
        eprintln!("kestrel: running on {}", seat.name());
        Ok(Rc::new(RefCell::new(Self {
            seat,
            events,
            devices: HashMap::new(),
            active,
        })))
    }

    pub(crate) fn fd(&mut self) -> Result<BorrowedFd<'_>, Error> {
        Ok(self.seat.get_fd()?)
    }

    pub(crate) fn active(&self) -> bool {
        self.active
    }

    pub(crate) fn dispatch(&mut self) -> Result<Vec<SeatEvent>, Error> {
        self.seat.dispatch(0)?;
        let events: Vec<SeatEvent> = self.events.borrow_mut().drain(..).collect();
        for event in &events {
            self.active = matches!(event, SeatEvent::Enable);
        }
        Ok(events)
    }

    pub(crate) fn acknowledge_disable(&mut self) -> Result<(), Error> {
        Ok(self.seat.disable()?)
    }

    pub(crate) fn open_device(&mut self, path: &Path) -> Result<OwnedFd, Error> {
        let device = self.seat.open_device(&path)?;
        let fd = unsafe { OwnedFd::from_raw_fd(device.as_fd().as_raw_fd()) };
        self.devices.insert(fd.as_raw_fd(), device);
        Ok(fd)
    }

    pub(crate) fn close_device(&mut self, fd: OwnedFd) {
        if let Some(device) = self.devices.remove(&fd.as_raw_fd())
            && let Err(error) = self.seat.close_device(device)
        {
            eprintln!("kestrel: could not release a device: {error}");
        }
    }

    pub(crate) fn switch_to(&mut self, session: i32) {
        if let Err(error) = self.seat.switch_session(session) {
            eprintln!("kestrel: could not switch to session {session}: {error}");
        }
    }
}
