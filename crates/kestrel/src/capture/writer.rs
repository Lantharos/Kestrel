use std::ops::Range;
use std::os::fd::OwnedFd;
use std::sync::{Arc, mpsc};
use std::thread;

use rustix::event::{EventfdFlags, eventfd};
use wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1;

use crate::Error;
use crate::gpu::HostBuffer;
use crate::poller::{CAPTURES, Poller};
use crate::rect::Rect;
use crate::state::State;
use crate::surface::ShmPool;

pub(super) struct Job {
    pub(super) frame: ExtImageCopyCaptureFrameV1,
    pub(super) readback: u32,
    pub(super) memory: HostBuffer,
    pub(super) pool: Arc<ShmPool>,
    pub(super) offset: u64,
    pub(super) parts: Vec<Range<usize>>,
}

impl Job {
    fn write(&self) -> bool {
        self.parts.iter().all(|part| {
            let bytes = &self.memory.bytes()[part.clone()];
            self.pool
                .write(self.offset + part.start as u64, bytes)
                .is_ok()
        })
    }
}

pub(crate) struct Writer {
    signal: Arc<OwnedFd>,
    jobs: mpsc::Sender<Job>,
    done: mpsc::Receiver<(Job, bool)>,
    writing: usize,
}

impl Writer {
    fn start(poller: &Poller) -> Result<Self, Error> {
        let signal = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        poller.watch(&signal, CAPTURES)?;
        let (jobs, waiting) = mpsc::channel::<Job>();
        let (finished, done) = mpsc::channel();
        let wake = signal.clone();
        thread::Builder::new()
            .name("captures".into())
            .spawn(move || {
                for job in waiting {
                    let written = job.write();
                    if finished.send((job, written)).is_err()
                        || rustix::io::write(&wake, &1u64.to_ne_bytes()).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            signal,
            jobs,
            done,
            writing: 0,
        })
    }

    pub(super) fn write(&mut self, job: Job) {
        self.jobs
            .send(job)
            .expect("the capture writer keeps running");
        self.writing += 1;
    }
}

pub(super) fn rows(
    changed: impl Iterator<Item = Rect>,
    height: u32,
    stride: u32,
) -> Vec<Range<usize>> {
    let row = |y: i32| y.clamp(0, height as i32) as usize * stride as usize;
    let mut rows: Vec<Range<usize>> = changed
        .map(|rect| row(rect.y0)..row(rect.y1))
        .filter(|rows| !rows.is_empty())
        .collect();
    rows.sort_unstable_by_key(|rows| rows.start);
    rows.dedup_by(|next, last| {
        let joined = next.start <= last.end;
        if joined {
            last.end = last.end.max(next.end);
        }
        joined
    });
    rows
}

impl State {
    pub(super) fn start_writer(&mut self) -> Result<(), Error> {
        if self.captures.writer.is_none() {
            self.captures.writer = Some(Writer::start(&self.poller)?);
        }
        Ok(())
    }

    pub(crate) fn captures_written(&mut self) {
        let Some(writer) = &self.captures.writer else {
            return;
        };
        let _ = rustix::io::read(&writer.signal, &mut [0; 8]);
        while let Some((job, written)) = self
            .captures
            .writer
            .as_ref()
            .and_then(|writer| writer.done.try_recv().ok())
        {
            self.capture_written(job, written);
        }
    }

    pub(crate) fn finish_writing(&mut self) {
        while let Some((job, written)) = self
            .captures
            .writer
            .as_ref()
            .filter(|writer| writer.writing > 0)
            .and_then(|writer| writer.done.recv().ok())
        {
            self.capture_written(job, written);
        }
    }

    fn capture_written(&mut self, job: Job, written: bool) {
        if let Some(writer) = &mut self.captures.writer {
            writer.writing -= 1;
        }
        self.renderer.return_readback(job.readback, job.memory);
        let index = self.captures.sessions.iter().position(|session| {
            session
                .frame
                .as_ref()
                .is_some_and(|frame| frame.resource == job.frame)
        });
        if let Some(index) = index {
            self.finish_capture(index, written);
        }
    }
}
