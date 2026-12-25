use std::time::{Duration, Instant};

use drm::Device as _;

use crate::backend::native::drm::device::Card;
use crate::backend::native::drm::head::Head;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Vblank {
    Unwanted,
    Requested(u32),
    Due(Instant),
}

impl Vblank {
    pub(super) fn due(self) -> Option<Instant> {
        match self {
            Self::Due(at) => Some(at),
            Self::Unwanted | Self::Requested(_) => None,
        }
    }
}

impl Head {
    pub(super) fn blanking(&self) -> Option<Duration> {
        if self.modeset || self.vrr {
            return None;
        }
        let (_, _, columns) = self.mode.hsync();
        let (_, _, lines) = self.mode.vsync();
        let hidden = u64::from(columns) * u64::from(lines.saturating_sub(self.mode.size().1));
        Some(Duration::from_micros(
            hidden * 1000 / u64::from(self.mode.clock().max(1)),
        ))
    }

    pub(super) fn request_vblank(&mut self, card: &Card) {
        if self.busy() || self.modeset || self.asleep || self.vblank != Vblank::Unwanted {
            return;
        }
        let requested = card.wait_vblank(
            drm::VblankWaitTarget::Relative(1),
            drm::VblankWaitFlags::EVENT,
            self.pipe,
            u32::from(self.crtc) as usize,
        );
        self.vblank = match requested {
            Ok(reply) => Vblank::Requested(reply.frame()),
            Err(_) => {
                Vblank::Due(Instant::now() + Duration::from_secs(1000) / self.info.refresh.max(1))
            }
        };
    }

    pub(super) fn vblank_passed(&mut self, sequence: u32) -> bool {
        let reached = matches!(
            self.vblank,
            Vblank::Requested(wanted) if sequence.wrapping_sub(wanted) as i32 >= 0
        );
        reached && self.take_vblank()
    }

    pub(super) fn vblank_due(&mut self, now: Instant) -> bool {
        self.vblank.due().is_some_and(|due| due <= now) && self.take_vblank()
    }

    fn take_vblank(&mut self) -> bool {
        self.vblank = Vblank::Unwanted;
        self.in_flight.is_none()
    }
}
