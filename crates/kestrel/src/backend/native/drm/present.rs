use std::io;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use drm::Device as _;
use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, framebuffer};
use rustix::io::Errno;

use crate::Error;
use crate::backend::native::drm::device::Card;
use crate::backend::native::drm::head::{Content, Flip, Head};
use crate::rect::Rect;
use crate::render::Presentation;

const FIRST_TRY: Duration = Duration::from_millis(4);
const LONGEST_WAIT: Duration = Duration::from_millis(500);
const PATIENCE: u32 = 8;

pub(super) enum Work {
    Frame(Presentation),
    Planes,
    Updates,
    Vblank,
}

pub(super) struct Waiting {
    pub(super) work: Work,
    pub(super) until: Instant,
}

pub(super) enum Presented {
    Committed,
    Recompose {
        released: Presentation,
        dropped: Vec<u64>,
    },
    Refused {
        released: Presentation,
        lit: bool,
    },
}

impl Head {
    pub(super) fn present(&mut self, card: &Card, frame: Presentation) -> Presented {
        let error = match self.show(card, &frame) {
            Ok(()) => return Presented::Committed,
            Err(error) => error,
        };
        if self.passes(&error) {
            self.wait_to(Work::Frame(frame), &error);
            return Presented::Committed;
        }
        if self.modeset {
            eprintln!(
                "kestrel: {} refused {}x{} at {:.2} Hz: {error}",
                self.info.name,
                self.info.mode.0,
                self.info.mode.1,
                f64::from(self.info.refresh) / 1000.0
            );
            return Presented::Refused {
                released: frame,
                lit: self.next_mode(card),
            };
        }
        if let Some(dropped) = self.refuse_overlays() {
            return Presented::Recompose {
                released: frame,
                dropped,
            };
        }
        self.start_over();
        self.present(card, frame)
    }

    fn show(&mut self, card: &Card, frame: &Presentation) -> Result<(), Error> {
        let framebuffer = self
            .framebuffers
            .get(&frame.target)
            .ok_or("the display driver didn't take the picture")?
            .framebuffer;
        match self.commit_frame(card, framebuffer, frame, true) {
            Err(error) if self.modeset && !self.passes(&error) => {
                self.commit_frame(card, framebuffer, frame, false)
            }
            result => result,
        }
    }

    fn commit_frame(
        &mut self,
        card: &Card,
        framebuffer: framebuffer::Handle,
        frame: &Presentation,
        complete: bool,
    ) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        if self.modeset {
            self.add_modeset(&mut request)?;
        }
        let primary = self.primary.into();
        request.add_raw_property(
            primary,
            self.primary_props.handle("FB_ID")?,
            u32::from(framebuffer).into(),
        );
        request.add_raw_property(
            primary,
            self.primary_props.handle("IN_FENCE_FD")?,
            frame.fence.as_raw_fd() as u64,
        );
        self.add_overlays(&mut request)?;
        self.add_vrr(&mut request)?;
        if complete {
            self.add_cursor(&mut request);
            self.add_color(&mut request, self.modeset)?;
        }
        let damage_blob = self.damage_blob(card, &frame.damage, &mut request)?;
        if let Err(error) = self.commit(card, request) {
            if let Some(blob) = damage_blob {
                let _ = card.destroy_property_blob(blob);
            }
            return Err(error.into());
        }
        if complete {
            self.updates_committed(card);
        } else {
            self.keep_color_pending();
        }
        self.content_committed(Flip {
            content: Some(Content::Target(frame.target, frame.release)),
            damage_blob,
            overlays: Some(self.planned_overlays()),
        });
        Ok(())
    }

    pub(super) fn commit(&self, card: &Card, request: AtomicModeReq) -> io::Result<()> {
        let flags = AtomicCommitFlags::NONBLOCK | AtomicCommitFlags::PAGE_FLIP_EVENT;
        if !self.modeset {
            return card.atomic_commit(flags, request);
        }
        card.atomic_commit(flags, request.clone()).or_else(|error| {
            if error.kind() != io::ErrorKind::InvalidInput {
                return Err(error);
            }
            card.atomic_commit(flags | AtomicCommitFlags::ALLOW_MODESET, request)
        })
    }

    pub(super) fn content_committed(&mut self, flip: Flip) {
        self.vrr = self.wants_vrr && self.vrr_capable();
        if std::mem::take(&mut self.modeset) {
            self.settled.push((self.wanted, true));
        }
        self.fallback = None;
        self.committed(flip);
    }

    pub(super) fn committed(&mut self, flip: Flip) {
        self.attempts = 0;
        self.in_flight = Some(flip);
    }

    fn damage_blob(
        &self,
        card: &Card,
        damage: &[Rect],
        request: &mut AtomicModeReq,
    ) -> Result<Option<u64>, Error> {
        if self.modeset || !self.primary_props.has("FB_DAMAGE_CLIPS") || damage.is_empty() {
            return Ok(None);
        }
        let clips: Vec<[i32; 4]> = damage
            .iter()
            .map(|rect| [rect.x0, rect.y0, rect.x1, rect.y1])
            .collect();
        let blob: u64 = card.create_property_blob(clips.as_slice())?.into();
        request.add_raw_property(
            self.primary.into(),
            self.primary_props.handle("FB_DAMAGE_CLIPS")?,
            blob,
        );
        Ok(Some(blob))
    }

    fn updates_pending(&self) -> bool {
        (self.cursor_dirty && self.cursor.is_some()) || self.color_pending()
    }

    pub(super) fn updates_committed(&mut self, card: &Card) {
        self.cursor_committed();
        self.color_committed(card);
    }

    pub(super) fn flush_updates(&mut self, card: &Card) -> bool {
        if !self.updates_pending() || self.busy() || self.modeset || self.asleep {
            return true;
        }
        let Err(error) = self.commit_updates(card) else {
            return true;
        };
        if self.passes(&error) {
            self.wait_to(Work::Updates, &error);
            return true;
        }
        if self.refuse_overlays().is_some() {
            return false;
        }
        let cursor = self.cursor_dirty && self.cursor.is_some();
        if cursor && (!self.color_pending() || self.refuses_cursor(card)) {
            eprintln!(
                "kestrel: {} refused the cursor, drawing it instead: {error}",
                self.info.name
            );
            if let Some(cursor) = self.cursor.take() {
                cursor.destroy(card);
            }
        } else {
            eprintln!(
                "kestrel: {} refused its colours, drawing them instead: {error}",
                self.info.name
            );
            self.color_refused(card);
        }
        false
    }

    fn commit_updates(&mut self, card: &Card) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        self.add_cursor(&mut request);
        self.add_color(&mut request, false)?;
        self.commit(card, request)?;
        self.updates_committed(card);
        self.committed(Flip {
            content: None,
            damage_blob: None,
            overlays: None,
        });
        Ok(())
    }

    fn refuses_cursor(&self, card: &Card) -> bool {
        let mut request = AtomicModeReq::new();
        self.add_cursor(&mut request);
        card.atomic_commit(AtomicCommitFlags::TEST_ONLY, request)
            .is_err()
    }

    pub(super) fn request_vblank(&mut self, card: &Card) {
        if self.busy() || self.modeset || self.asleep {
            return;
        }
        let requested = card.wait_vblank(
            drm::VblankWaitTarget::Relative(1),
            drm::VblankWaitFlags::EVENT,
            self.pipe,
            u32::from(self.crtc) as usize,
        );
        if requested.is_ok() {
            self.vblank_requested = true;
        } else {
            self.waiting = Some(Waiting {
                work: Work::Vblank,
                until: Instant::now() + Duration::from_secs(1000) / self.info.refresh.max(1),
            });
        }
    }

    pub(super) fn passes(&self, error: &Error) -> bool {
        let Some(code) = error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::raw_os_error)
        else {
            return false;
        };
        match Errno::from_raw_os_error(code) {
            Errno::BUSY | Errno::ACCESS | Errno::PERM | Errno::AGAIN | Errno::INTR => true,
            Errno::INVAL | Errno::NOSPC | Errno::RANGE | Errno::OPNOTSUPP => false,
            _ => self.attempts < PATIENCE,
        }
    }

    pub(super) fn wait_to(&mut self, work: Work, error: &Error) {
        if self.attempts == 0 {
            eprintln!(
                "kestrel: {} isn't ready, trying again: {error}",
                self.info.name
            );
        }
        let delay = (FIRST_TRY * (1 << self.attempts.min(PATIENCE))).min(LONGEST_WAIT);
        self.attempts += 1;
        self.waiting = Some(Waiting {
            work,
            until: Instant::now() + delay,
        });
    }

    pub(super) fn stop_waiting(&mut self) -> Option<(u32, u64)> {
        self.attempts = 0;
        match self.waiting.take()?.work {
            Work::Frame(frame) => Some((frame.target, frame.release)),
            Work::Planes | Work::Updates | Work::Vblank => None,
        }
    }
}
