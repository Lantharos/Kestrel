use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::Error;
use crate::wayland::capture::{Capture, Constraints, Outcome};
use crate::wayland::shm::Shm;

const FIRST_CHANGE: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(2);

type Shot = (Constraints, Vec<u8>);

impl Capture {
    /// Captures what is shown once it stops changing: after the first change
    /// that comes within a second, once nothing changed for a moment, and
    /// after two seconds at the latest.
    pub(crate) fn settled_shot(&mut self) -> Result<Shot, Error> {
        let started = Instant::now();
        let mut last = self.shot()?;
        let mut wait = FIRST_CHANGE;
        loop {
            let left = LONGEST.saturating_sub(started.elapsed());
            match self.shot_before(Instant::now() + wait.min(left))? {
                Some(shot) => last = shot,
                None => return Ok(last),
            }
            wait = QUIET;
        }
    }

    fn shot_before(&mut self, deadline: Instant) -> Result<Option<Shot>, Error> {
        let constraints = self.constraints().clone();
        let shm = Shm::new(constraints.len())?;
        let buffer = self.shm_buffer(&shm, &constraints);
        self.capture(&buffer)?;
        let shot = loop {
            match self.dispatch()? {
                Outcome::Ready => break Some((constraints, shm.bytes().to_vec())),
                Outcome::Failed => break None,
                Outcome::Pending => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.cancel();
                break None;
            }
            let backend = self.connection().backend();
            let display = backend.poll_fd();
            let timeout = Timespec::try_from(left).expect("waits are short");
            poll(&mut [PollFd::new(&display, PollFlags::IN)], Some(&timeout))?;
        };
        buffer.destroy();
        Ok(shot)
    }
}
