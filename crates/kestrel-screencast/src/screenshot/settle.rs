use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::protocol::wl_buffer::WlBuffer;

use crate::Error;
use crate::wayland::capture::{Capture, Constraints, Outcome, Outdated};
use crate::wayland::shm::Shm;

const FIRST_CHANGE: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(2);

type Shot = (Constraints, Vec<u8>);

struct Scratch {
    constraints: Constraints,
    shm: Shm,
    buffer: WlBuffer,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

impl Capture {
    pub(crate) fn settled_shot(&mut self) -> Result<Shot, Error> {
        let started = Instant::now();
        let mut last = self.shot()?;
        let mut wait = FIRST_CHANGE;
        let mut scratch: Option<Scratch> = None;
        loop {
            let left = LONGEST.saturating_sub(started.elapsed());
            if !self.shot_before(Instant::now() + wait.min(left), &mut scratch, &mut last)? {
                return Ok(last);
            }
            wait = QUIET;
        }
    }

    fn shot_before(
        &mut self,
        deadline: Instant,
        scratch: &mut Option<Scratch>,
        last: &mut Shot,
    ) -> Result<bool, Error> {
        let constraints = self.constraints().clone();
        if scratch
            .as_ref()
            .is_none_or(|kept| kept.constraints != constraints)
        {
            let shm = Shm::new(constraints.len())?;
            let buffer = self.shm_buffer(&shm, &constraints);
            *scratch = Some(Scratch {
                constraints,
                shm,
                buffer,
            });
        }
        let kept = scratch.as_ref().expect("scratch buffer initialized");
        self.capture(&kept.buffer, &Outdated::Whole)?;
        loop {
            match self.dispatch()? {
                Outcome::Ready => {
                    last.0 = kept.constraints.clone();
                    last.1.clear();
                    last.1.extend_from_slice(kept.shm.bytes());
                    return Ok(true);
                }
                Outcome::Failed => return Ok(false),
                Outcome::Pending => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.cancel();
                return Ok(false);
            }
            let backend = self.connection().backend();
            let display = backend.poll_fd();
            let timeout = Timespec::try_from(left).expect("waits are short");
            poll(&mut [PollFd::new(&display, PollFlags::IN)], Some(&timeout))?;
        }
    }
}
