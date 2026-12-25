mod buffers;
mod params;
mod pointer;

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::{Duration, Instant};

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

use kestrel_protocols::screen_sharing::client::{
    kestrel_screen_share_v1::KestrelScreenShareV1,
    kestrel_screen_sharing_v1::KestrelScreenSharingV1,
};
use wayland_client::delegate_noop;

use crate::Error;
use crate::stream::buffers::{Allocator, Slot};
use crate::stream::params::{Chosen, Memory};
use crate::wayland::capture::{Capture, Constraints, Events, Outcome, Outdated};
use crate::wayland::cursor::CursorImage;
use crate::wayland::source::{CursorMode, Subject};

const CURSOR_INTERVAL: Duration = Duration::from_millis(8);

struct Streamer {
    capture: Capture,
    _share: Option<KestrelScreenShareV1>,
    cursor: Option<CursorImage>,
    allocator: Allocator,
    constraints: Constraints,
    memory: Option<Memory>,
    slots: HashMap<*mut pw_buffer, Slot>,
    in_flight: Option<*mut pw_buffer>,
    streaming: bool,
    announced: bool,
    retry: OwnedFd,
    pace: Duration,
    captured: Option<Instant>,
    cursor_sent: Option<Instant>,
    delivered: bool,
}

pub(crate) fn run(subject: &Subject, shared: bool) -> Result<(), Error> {
    let target = subject.target().ok_or(Error::Usage)?;
    let mut capture = Capture::new(&target, subject.cursor == CursorMode::Embedded)?;
    let share = if shared {
        let sharing: KestrelScreenSharingV1 =
            capture.globals.bind(&capture.queue.handle(), 1..=1, ())?;
        let share = sharing.share(&capture.queue.handle(), ());
        capture.queue.flush()?;
        Some(share)
    } else {
        None
    };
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
        _share: share,
        cursor,
        allocator,
        constraints,
        memory: None,
        slots: HashMap::new(),
        in_flight: None,
        streaming: false,
        announced: false,
        retry,
        pace: Duration::ZERO,
        captured: None,
        cursor_sent: None,
        delivered: false,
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
                let trigger = streamer.borrow_mut().state_changed(stream, state);
                match trigger {
                    Ok(true) => {
                        let _ = stream.trigger_process();
                    }
                    Ok(false) => {}
                    Err(error) => fail(error),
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
        .process({
            let streamer = streamer.clone();
            let fail = fail.clone();
            move |stream, _| {
                if let Err(error) = streamer.borrow_mut().kick(stream) {
                    fail(error);
                }
            }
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
            let trigger = streamer.borrow_mut().forward(&stream);
            match trigger {
                Ok(true) => {
                    let _ = stream.trigger_process();
                }
                Ok(false) => {}
                Err(error) => fail(error),
            }
        }
    });
    let _retry = main_loop.loop_().add_io(retry_poll, IoFlags::IN, {
        let stream = stream.clone();
        move |timer| {
            let _ = rustix::io::read(&*timer, &mut [0; 8]);
            let _ = stream.trigger_process();
            let sent = {
                let mut streamer = streamer.borrow_mut();
                streamer
                    .kick(&stream)
                    .map(|()| streamer.send_cursor(&stream))
            };
            match sent {
                Ok(true) => {
                    let _ = stream.trigger_process();
                }
                Ok(false) => {}
                Err(error) => fail(error),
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

    fn state_changed(&mut self, stream: &Stream, state: StreamState) -> Result<bool, Error> {
        if state == StreamState::Paused && !self.announced {
            self.announced = true;
            let (width, height) = self.constraints.size;
            let serial = stream.properties().get("object.serial").unwrap_or("0");
            let mapping = self.capture.target.mapping_id();
            println!("{} {serial} {width} {height} {mapping}", stream.node_id());
        }
        let entered = state == StreamState::Streaming && !self.streaming;
        self.streaming = state == StreamState::Streaming;
        if entered && self.delivered {
            self.refresh()?;
        }
        self.kick(stream)?;
        Ok(entered)
    }

    fn refresh(&mut self) -> Result<(), Error> {
        self.capture.restart()?;
        match self.in_flight {
            Some(buffer) => self.request(buffer),
            None => Ok(()),
        }
    }

    fn format_changed(&mut self, stream: &Stream, format: &Pod) -> Result<(), Error> {
        let mut params = match params::chosen(format).ok_or(Error::Format)? {
            Chosen::Unfixed(wanted) => match self.allocator.fixate(&self.constraints, &wanted) {
                Some(modifier) => params::fixed_formats(&self.constraints, modifier),
                None => params::formats(&self.constraints, None),
            },
            Chosen::Memory(memory) => {
                self.pace = params::frame_interval(format);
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

    fn forward(&mut self, stream: &Stream) -> Result<bool, Error> {
        let outcome = self.capture.dispatch()?;
        if let Some(cursor) = self.cursor.as_mut() {
            cursor.service(&mut self.capture)?;
        }
        if self.capture.take_changed() {
            self.renegotiate(stream)?;
            return Ok(false);
        }
        let delivered = match (outcome, self.in_flight) {
            (Outcome::Ready, Some(buffer)) => {
                self.in_flight = None;
                self.filled(buffer);
                self.send(stream, buffer, true);
                true
            }
            (Outcome::Failed, Some(buffer)) => {
                self.request(buffer)?;
                false
            }
            _ => false,
        };
        self.kick(stream)?;
        Ok(delivered || self.send_cursor(stream))
    }

    fn request(&mut self, buffer: *mut pw_buffer) -> Result<(), Error> {
        let slot = self.slots.get_mut(&buffer).ok_or(Error::Format)?;
        self.capture.capture(&slot.buffer, &slot.outdated)?;
        slot.outdated = Outdated::Whole;
        Ok(())
    }

    fn filled(&mut self, buffer: *mut pw_buffer) {
        for (&other, slot) in &mut self.slots {
            if other == buffer {
                slot.outdated = Outdated::Areas(Vec::new());
            } else {
                slot.outdated.add(&self.capture.events.picture.damage);
            }
        }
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
        let early = self
            .captured
            .map(|at| self.pace.saturating_sub(at.elapsed()))
            .filter(|wait| !wait.is_zero());
        if let Some(wait) = early {
            self.arm(wait);
            return Ok(());
        }
        let Some(buffer) = self.dequeue(stream) else {
            return Ok(());
        };
        self.request(buffer)?;
        self.in_flight = Some(buffer);
        self.captured = Some(Instant::now());
        Ok(())
    }

    fn arm(&self, after: Duration) {
        let timer = Itimerspec {
            it_interval: Timespec::default(),
            it_value: Timespec {
                tv_sec: after.as_secs() as i64,
                tv_nsec: i64::from(after.subsec_nanos()),
            },
        };
        let _ = timerfd_settime(&self.retry, TimerfdTimerFlags::empty(), &timer);
    }

    fn dequeue(&self, stream: &Stream) -> Option<*mut pw_buffer> {
        let buffer = unsafe { stream.dequeue_raw_buffer() };
        if !buffer.is_null() && self.slots.contains_key(&buffer) {
            return Some(buffer);
        }
        None
    }

    fn send_cursor(&mut self, stream: &Stream) -> bool {
        let moved = self
            .capture
            .events
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.moved);
        if !moved || !self.streaming || self.slots.len() < 2 || self.in_flight.is_none() {
            return false;
        }
        let early = self
            .cursor_sent
            .map(|sent| CURSOR_INTERVAL.saturating_sub(sent.elapsed()))
            .filter(|wait| !wait.is_zero());
        if let Some(wait) = early {
            self.arm(wait);
            return false;
        }
        let Some(buffer) = self.dequeue(stream) else {
            return false;
        };
        self.cursor_sent = Some(Instant::now());
        self.send(stream, buffer, false);
        true
    }

    fn send(&mut self, stream: &Stream, buffer: *mut pw_buffer, picture: bool) {
        let spa = unsafe { (*buffer).buffer };
        let data = unsafe { &mut *(*spa).datas };
        let chunk = unsafe { &mut *data.chunk };
        chunk.size = if picture { data.maxsize } else { 0 };
        self.delivered |= picture;
        if let (Some(image), Some(cursor)) =
            (self.cursor.as_mut(), self.capture.events.cursor.as_mut())
        {
            pointer::describe(spa, cursor, image);
            cursor.moved = false;
        }
        unsafe { stream.queue_raw_buffer(buffer) };
    }
}

delegate_noop!(Events: ignore KestrelScreenSharingV1);
delegate_noop!(Events: KestrelScreenShareV1);
