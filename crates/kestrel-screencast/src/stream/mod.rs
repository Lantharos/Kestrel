mod buffers;
mod params;
mod pointer;

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::Duration;

use pipewire::main_loop::MainLoopRc;
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::Pod;
use pipewire::spa::support::system::IoFlags;
use pipewire::stream::{Stream, StreamFlags, StreamRc, StreamState};
use pipewire::sys::pw_buffer;
use pipewire::{context::ContextRc, keys, properties::properties};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};

use crate::Error;
use crate::stream::buffers::{Allocator, Slot};
use crate::stream::params::{Chosen, Memory};
use crate::wayland::capture::{Capture, Constraints, Outcome};
use crate::wayland::cursor::CursorImage;
use crate::wayland::source::{CursorMode, Subject};

const RETRY: Duration = Duration::from_micros(16_667);

struct Streamer {
    capture: Capture,
    cursor: Option<CursorImage>,
    allocator: Allocator,
    constraints: Constraints,
    memory: Option<Memory>,
    slots: HashMap<*mut pw_buffer, Slot>,
    in_flight: Option<*mut pw_buffer>,
    streaming: bool,
    announced: bool,
    retry: OwnedFd,
}

pub(crate) fn run(subject: &Subject) -> Result<(), Error> {
    let target = subject.target().ok_or(Error::Usage)?;
    let mut capture = Capture::new(&target, subject.cursor == CursorMode::Embedded)?;
    let cursor = match subject.cursor {
        CursorMode::Metadata => Some(CursorImage::start(&mut capture)?),
        _ => None,
    };
    let poll: OwnedFd = capture
        .connection()
        .backend()
        .poll_fd()
        .try_clone_to_owned()?;
    let retry = timerfd_create(
        TimerfdClockId::Monotonic,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;
    let retry_poll = retry.try_clone()?;
    let allocator = Allocator::new(&capture);
    let constraints = capture.constraints().clone();
    let streamer = Rc::new(RefCell::new(Streamer {
        capture,
        cursor,
        allocator,
        constraints,
        memory: None,
        slots: HashMap::new(),
        in_flight: None,
        streaming: false,
        announced: false,
        retry,
    }));

    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let stream = StreamRc::new(
        core,
        "kestrel-screencast",
        properties! {
            *keys::MEDIA_CLASS => "Video/Source",
            *keys::MEDIA_TYPE => "Video",
            *keys::MEDIA_CATEGORY => "Capture",
            *keys::MEDIA_ROLE => "Screen",
        },
    )?;
    let fail = {
        let main_loop = main_loop.clone();
        move |error: Error| {
            eprintln!("kestrel-screencast: {error}");
            main_loop.quit();
        }
    };
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed({
            let streamer = streamer.clone();
            let fail = fail.clone();
            move |stream, _, _, state| {
                if let Err(error) = streamer.borrow_mut().state_changed(stream, state) {
                    fail(error);
                }
            }
        })
        .param_changed({
            let streamer = streamer.clone();
            let fail = fail.clone();
            move |stream, _, id, format| {
                if id != ParamType::Format.as_raw() {
                    return;
                }
                let Some(format) = format else {
                    return;
                };
                if let Err(error) = streamer.borrow_mut().format_changed(stream, format) {
                    fail(error);
                }
            }
        })
        .add_buffer({
            let streamer = streamer.clone();
            let fail = fail.clone();
            move |stream, _, buffer| {
                if let Err(error) = streamer.borrow_mut().add_buffer(stream, buffer) {
                    fail(error);
                }
            }
        })
        .remove_buffer({
            let streamer = streamer.clone();
            move |_, _, buffer| streamer.borrow_mut().remove_buffer(buffer)
        })
        .register()?;

    let formats = streamer.borrow().formats();
    let mut pods: Vec<&Pod> = formats.iter().map(|format| pod(format)).collect();
    stream.connect(
        pipewire::spa::utils::Direction::Output,
        None,
        StreamFlags::DRIVER | StreamFlags::ALLOC_BUFFERS,
        &mut pods,
    )?;

    let _wayland = main_loop.loop_().add_io(poll, IoFlags::IN, {
        let streamer = streamer.clone();
        let stream = stream.clone();
        let fail = fail.clone();
        move |_| {
            if let Err(error) = streamer.borrow_mut().forward(&stream) {
                fail(error);
            }
        }
    });
    let _retry = main_loop.loop_().add_io(retry_poll, IoFlags::IN, {
        let stream = stream.clone();
        move |timer| {
            let _ = rustix::io::read(&*timer, &mut [0; 8]);
            let _ = stream.trigger_process();
            if let Err(error) = streamer.borrow_mut().kick(&stream) {
                fail(error);
            }
        }
    });
    main_loop.run();
    Ok(())
}

fn pod(bytes: &[u8]) -> &Pod {
    Pod::from_bytes(bytes).expect("serialized pods parse")
}

impl Streamer {
    fn formats(&self) -> Vec<Vec<u8>> {
        params::formats(
            &self.constraints,
            self.allocator.modifiers(&self.constraints),
        )
    }

    fn state_changed(&mut self, stream: &Stream, state: StreamState) -> Result<(), Error> {
        if state == StreamState::Paused && !self.announced {
            self.announced = true;
            let (width, height) = self.constraints.size;
            let serial = stream.properties().get("object.serial").unwrap_or("0");
            let mapping = self.capture.target.mapping_id();
            println!("{} {serial} {width} {height} {mapping}", stream.node_id());
        }
        self.streaming = state == StreamState::Streaming;
        self.kick(stream)
    }

    fn format_changed(&mut self, stream: &Stream, format: &Pod) -> Result<(), Error> {
        let mut params = match params::chosen(format).ok_or(Error::Format)? {
            Chosen::Unfixed(wanted) => match self.allocator.fixate(&self.constraints, &wanted) {
                Some(modifier) => params::fixed_formats(&self.constraints, modifier),
                None => params::formats(&self.constraints, None),
            },
            Chosen::Memory(memory) => {
                let buffers = params::buffers(&self.constraints, &memory);
                self.memory = Some(memory);
                std::iter::once(buffers)
                    .chain(self.cursor.is_some().then(params::cursor_meta))
                    .collect()
            }
        };
        let mut pods: Vec<&Pod> = params.iter_mut().map(|param| pod(param)).collect();
        stream.update_params(&mut pods)?;
        Ok(())
    }

    fn add_buffer(&mut self, stream: &Stream, buffer: *mut pw_buffer) -> Result<(), Error> {
        let memory = self.memory.clone().ok_or(Error::Format)?;
        let slot = self
            .allocator
            .slot(&self.capture, &self.constraints, &memory)?;
        unsafe { slot.describe(&mut *(*(*buffer).buffer).datas) };
        self.slots.insert(buffer, slot);
        self.kick(stream)
    }

    fn remove_buffer(&mut self, buffer: *mut pw_buffer) {
        if self.in_flight == Some(buffer) {
            self.in_flight = None;
            self.capture.cancel();
        }
        if let Some(slot) = self.slots.remove(&buffer) {
            slot.buffer.destroy();
        }
    }

    fn forward(&mut self, stream: &Stream) -> Result<(), Error> {
        let outcome = self.capture.dispatch()?;
        if let Some(cursor) = self.cursor.as_mut() {
            cursor.service(&mut self.capture)?;
        }
        if self.capture.take_changed() {
            return self.renegotiate(stream);
        }
        match (outcome, self.in_flight) {
            (Outcome::Ready, Some(buffer)) => {
                self.in_flight = None;
                self.send(stream, buffer, true)?;
            }
            (Outcome::Failed, Some(buffer)) => self.capture.capture(&self.slots[&buffer].buffer)?,
            _ => self.send_cursor(stream)?,
        }
        self.kick(stream)
    }

    fn renegotiate(&mut self, stream: &Stream) -> Result<(), Error> {
        self.constraints = self.capture.constraints().clone();
        self.memory = None;
        self.in_flight = None;
        self.capture.cancel();
        let mut formats = self.formats();
        let mut pods: Vec<&Pod> = formats.iter_mut().map(|format| pod(format)).collect();
        stream.update_params(&mut pods)?;
        Ok(())
    }

    fn kick(&mut self, stream: &Stream) -> Result<(), Error> {
        if !self.streaming || self.in_flight.is_some() || self.slots.is_empty() {
            return Ok(());
        }
        let Some(buffer) = self.dequeue(stream) else {
            return Ok(());
        };
        self.capture.capture(&self.slots[&buffer].buffer)?;
        self.in_flight = Some(buffer);
        Ok(())
    }

    fn dequeue(&self, stream: &Stream) -> Option<*mut pw_buffer> {
        let buffer = unsafe { stream.dequeue_raw_buffer() };
        if !buffer.is_null() && self.slots.contains_key(&buffer) {
            return Some(buffer);
        }
        let retry = Itimerspec {
            it_interval: Timespec::default(),
            it_value: Timespec {
                tv_sec: 0,
                tv_nsec: RETRY.as_nanos() as i64,
            },
        };
        let _ = timerfd_settime(&self.retry, TimerfdTimerFlags::empty(), &retry);
        None
    }

    fn send_cursor(&mut self, stream: &Stream) -> Result<(), Error> {
        let moved = self
            .capture
            .events
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.moved);
        if !moved || !self.streaming {
            return Ok(());
        }
        let Some(buffer) = self.dequeue(stream) else {
            return Ok(());
        };
        self.send(stream, buffer, false)
    }

    fn send(
        &mut self,
        stream: &Stream,
        buffer: *mut pw_buffer,
        picture: bool,
    ) -> Result<(), Error> {
        let spa = unsafe { (*buffer).buffer };
        let data = unsafe { &mut *(*spa).datas };
        let chunk = unsafe { &mut *data.chunk };
        chunk.size = if picture { data.maxsize } else { 0 };
        if let (Some(image), Some(cursor)) =
            (self.cursor.as_mut(), self.capture.events.cursor.as_mut())
        {
            pointer::describe(spa, cursor, image);
            cursor.moved = false;
        }
        unsafe { stream.queue_raw_buffer(buffer) };
        stream.trigger_process()?;
        Ok(())
    }
}
