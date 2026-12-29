use std::os::fd::OwnedFd;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use rustix::pipe::{PipeFlags, pipe_with};

use crate::Error;

pub(crate) struct Loading<T> {
    pub(crate) ready: OwnedFd,
    result: Receiver<T>,
}

impl<T: Default + Send + 'static> Loading<T> {
    pub(crate) fn start(
        thread: &str,
        load: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Self, Error> {
        let (ready, signal) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
        let (sender, result) = mpsc::channel();
        thread::Builder::new().name(thread.into()).spawn(move || {
            let _ = sender.send(load());
            drop(signal);
        })?;
        Ok(Self { ready, result })
    }

    pub(crate) fn finish(self) -> T {
        self.result.try_recv().unwrap_or_default()
    }
}
