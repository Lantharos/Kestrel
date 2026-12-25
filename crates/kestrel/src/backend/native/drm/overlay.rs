use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, crtc, framebuffer, plane};

use crate::Error;
use crate::backend::native::drm::device::{Card, Props};
use crate::backend::native::drm::head::{Content, Flip, Head};
use crate::backend::native::drm::present::Work;
use crate::backend::{Placed, Placement};
use crate::rect::Rect;

const FIXED_POINT: f64 = 65536.0;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Geometry {
    fourcc: u32,
    modifier: u64,
    size: (u32, u32),
    source: [u64; 4],
    destination: Rect,
}

#[derive(Clone, Copy)]
pub(super) struct Planned {
    key: u64,
    framebuffer: framebuffer::Handle,
    geometry: Geometry,
}

pub(super) enum Flipping {
    Unneeded,
    Committed,
    Refused(Vec<u64>),
}

pub(crate) struct OverlayPlane {
    pub(crate) plane: plane::Handle,
    props: Props,
    formats: Vec<(u32, u64)>,
    pub(super) planned: Option<Planned>,
    pub(super) shown: Option<u64>,
    on_screen: bool,
    tested: Option<Geometry>,
    refused: Vec<Geometry>,
}

impl OverlayPlane {
    pub(crate) fn new(plane: plane::Handle, props: Props, formats: Vec<(u32, u64)>) -> Self {
        Self {
            plane,
            props,
            formats,
            planned: None,
            shown: None,
            on_screen: true,
            tested: None,
            refused: Vec::new(),
        }
    }

    pub(crate) fn formats(&self) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.formats.iter().copied()
    }

    fn add_to(&self, request: &mut AtomicModeReq, crtc: crtc::Handle) -> Result<(), Error> {
        let set = |request: &mut AtomicModeReq, name: &str, value: u64| -> Result<(), Error> {
            request.add_raw_property(self.plane.into(), self.props.handle(name)?, value);
            Ok(())
        };
        let Some(planned) = self.planned else {
            if self.on_screen {
                set(request, "FB_ID", 0)?;
                set(request, "CRTC_ID", 0)?;
            }
            return Ok(());
        };
        let Geometry {
            source,
            destination,
            ..
        } = planned.geometry;
        set(request, "FB_ID", u32::from(planned.framebuffer).into())?;
        set(request, "CRTC_ID", u32::from(crtc).into())?;
        for (name, value) in ["SRC_X", "SRC_Y", "SRC_W", "SRC_H"].into_iter().zip(source) {
            set(request, name, value)?;
        }
        for (name, value) in [
            ("CRTC_X", destination.x0 as i64 as u64),
            ("CRTC_Y", destination.y0 as i64 as u64),
            ("CRTC_W", destination.width() as u64),
            ("CRTC_H", destination.height() as u64),
        ] {
            set(request, name, value)?;
        }
        Ok(())
    }
}

fn geometry(placement: &Placement) -> Geometry {
    let fixed = |value: f64| (value * FIXED_POINT).round() as u64;
    Geometry {
        fourcc: placement.params.fourcc,
        modifier: placement.params.modifier,
        size: placement.params.size,
        source: placement.source.map(fixed),
        destination: placement.destination,
    }
}

impl Head {
    pub(crate) fn place(&mut self, card: &Card, placements: &[Placement]) -> Placed {
        if !placements
            .iter()
            .map(geometry)
            .eq(self.placed.iter().copied())
        {
            self.placed.clear();
            self.placed.extend(placements.iter().map(geometry));
            self.retest_overlays();
        }
        let before: Vec<u64> = self
            .overlays
            .iter_mut()
            .filter_map(|overlay| overlay.planned.take())
            .map(|planned| planned.key)
            .collect();
        let ready = !self.overlays.is_empty()
            && !self.modeset
            && matches!(self.shown, Some(Content::Target(..)));
        let mut accepted = Vec::with_capacity(placements.len());
        let mut next = 0;
        for placement in placements {
            let placed = ready && self.plan(card, placement, &mut next);
            accepted.push(placed);
        }
        let dropped = before.into_iter().filter(|&key| !self.uses(key)).collect();
        Placed { accepted, dropped }
    }

    fn plan(&mut self, card: &Card, placement: &Placement, next: &mut usize) -> bool {
        let wanted = geometry(placement);
        let format = (wanted.fourcc, wanted.modifier);
        if !self.overlays[*next..]
            .iter()
            .any(|overlay| overlay.formats.contains(&format))
        {
            return false;
        }
        let Some(framebuffer) = self.client_framebuffer(card, placement.key, placement.params)
        else {
            return false;
        };
        for index in *next..self.overlays.len() {
            let overlay = &self.overlays[index];
            if !overlay.formats.contains(&format) || overlay.refused.contains(&wanted) {
                continue;
            }
            self.overlays[index].planned = Some(Planned {
                key: placement.key,
                framebuffer,
                geometry: wanted,
            });
            if self.overlays[index].tested != Some(wanted)
                && let Err(error) = self.test_planes(card)
            {
                let refused = !self.passes(&error);
                let overlay = &mut self.overlays[index];
                overlay.planned = None;
                if refused {
                    overlay.refused.push(wanted);
                }
                continue;
            }
            self.overlays[index].tested = Some(wanted);
            *next = index + 1;
            return true;
        }
        false
    }

    fn test_planes(&self, card: &Card) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        self.add_overlays(&mut request)?;
        self.add_cursor(&mut request);
        card.atomic_commit(AtomicCommitFlags::TEST_ONLY, request)?;
        Ok(())
    }

    pub(super) fn add_overlays(&self, request: &mut AtomicModeReq) -> Result<(), Error> {
        for overlay in &self.overlays {
            overlay.add_to(request, self.crtc)?;
        }
        Ok(())
    }

    pub(super) fn drop_overlays(&mut self) {
        for overlay in &mut self.overlays {
            overlay.planned = None;
        }
    }

    pub(super) fn planned_overlays(&self) -> Vec<Option<u64>> {
        self.overlays
            .iter()
            .map(|overlay| overlay.planned.map(|planned| planned.key))
            .collect()
    }

    pub(super) fn overlays_on_screen(&self) -> bool {
        self.overlays.iter().any(|overlay| overlay.on_screen)
    }

    pub(super) fn overlays_changed(&self) -> bool {
        self.overlays
            .iter()
            .any(|overlay| overlay.planned.map(|planned| planned.key) != overlay.shown)
    }

    pub(super) fn refuse_overlays(&mut self) -> Option<Vec<u64>> {
        let mut dropped = Vec::new();
        for overlay in &mut self.overlays {
            overlay.tested = None;
            if let Some(planned) = overlay.planned.take() {
                overlay.refused.push(planned.geometry);
                dropped.push(planned.key);
            }
        }
        if dropped.is_empty() {
            return None;
        }
        eprintln!(
            "kestrel: {} refused its overlay planes, drawing them instead",
            self.info.name
        );
        dropped.retain(|&key| !self.uses(key));
        Some(dropped)
    }

    pub(super) fn flip_planes(&mut self, card: &Card) -> Flipping {
        if self.busy() || self.modeset || !self.overlays_changed() {
            return Flipping::Unneeded;
        }
        let Err(error) = self.commit_planes(card) else {
            return Flipping::Committed;
        };
        if self.passes(&error) {
            self.wait_to(Work::Planes, &error);
            return Flipping::Committed;
        }
        Flipping::Refused(self.refuse_overlays().unwrap_or_default())
    }

    fn commit_planes(&mut self, card: &Card) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        self.add_overlays(&mut request)?;
        self.add_cursor(&mut request);
        self.add_color(&mut request, false)?;
        self.commit(card, request)?;
        self.updates_committed(card);
        self.committed(Flip {
            content: None,
            damage_blob: None,
            overlays: Some(self.planned_overlays()),
            torn: false,
        });
        Ok(())
    }

    pub(super) fn overlays_flipped(&mut self, shown: Vec<Option<u64>>) -> Vec<u64> {
        let mut left = Vec::new();
        for (overlay, key) in self.overlays.iter_mut().zip(shown) {
            if let Some(old) = overlay.shown
                && Some(old) != key
            {
                left.push(old);
            }
            overlay.on_screen = key.is_some();
            overlay.shown = key;
        }
        left.retain(|&key| !self.shows(key));
        left
    }

    pub(super) fn shows_on_overlay(&self, key: u64) -> bool {
        self.overlays.iter().any(|overlay| {
            overlay.shown == Some(key) || overlay.planned.is_some_and(|planned| planned.key == key)
        })
    }

    pub(super) fn overlays_paused(&mut self) {
        for overlay in &mut self.overlays {
            overlay.on_screen = true;
        }
        self.retest_overlays();
    }

    pub(super) fn retest_overlays(&mut self) {
        for overlay in &mut self.overlays {
            overlay.tested = None;
            overlay.refused.clear();
        }
    }
}
