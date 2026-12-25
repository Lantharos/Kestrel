use std::ops::{Bound, RangeBounds};

use drm::control::{Device as _, ResourceHandles, crtc, plane};

use crate::Error;
use crate::backend::native::drm::connectors::edid;
use crate::backend::native::drm::connectors::monitor::{Monitor, display_modes};
use crate::backend::native::drm::device::Card;
use crate::backend::native::drm::formats::plane_formats;
use crate::backend::native::drm::head::{Assignment, Head};
use crate::backend::native::drm::mode::display_mode;
use crate::backend::native::drm::overlay::OverlayPlane;
use crate::backend::{DisplayMode, OutputInfo};
use crate::output::default_scale;

pub(crate) const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const OVERLAY: u64 = 0;
const PRIMARY: u64 = 1;
const CURSOR: u64 = 2;

pub(crate) struct Probe<'a> {
    pub(crate) card: &'a Card,
    pub(crate) resources: ResourceHandles,
    planes: Vec<(plane::Handle, plane::Info, u64)>,
}

impl<'a> Probe<'a> {
    pub(crate) fn new(card: &'a Card) -> Result<Self, Error> {
        let planes = card
            .plane_handles()?
            .into_iter()
            .map(|handle| {
                let info = card.get_plane(handle)?;
                let kind = card.props(handle)?.value("type").unwrap_or_default();
                Ok((handle, info, kind))
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            card,
            resources: card.resource_handles()?,
            planes,
        })
    }

    pub(crate) fn plane_handles(&self) -> impl Iterator<Item = plane::Handle> + '_ {
        self.planes.iter().map(|(handle, _, _)| *handle)
    }

    pub(crate) fn assign(
        &self,
        monitor: Monitor,
        heads: &[Head],
    ) -> Result<Option<Assignment>, Error> {
        let used_crtcs: Vec<crtc::Handle> = heads.iter().map(|head| head.crtc).collect();
        let mut crtcs = Vec::new();
        for &encoder in monitor.info.encoders() {
            let encoder = self.card.get_encoder(encoder)?;
            crtcs.extend(self.resources.filter_crtcs(encoder.possible_crtcs()));
        }
        let Some(crtc) = crtcs.into_iter().find(|crtc| !used_crtcs.contains(crtc)) else {
            return Ok(None);
        };
        let pipe = self
            .resources
            .crtcs()
            .iter()
            .position(|&known| known == crtc)
            .expect("the CRTC came from the resources") as u32;
        let plane_of = |kind: u64| {
            self.planes
                .iter()
                .find(|(_, info, plane_kind)| {
                    *plane_kind == kind
                        && self
                            .resources
                            .filter_crtcs(info.possible_crtcs())
                            .contains(&crtc)
                })
                .map(|(handle, _, _)| *handle)
        };
        let Some(primary) = plane_of(PRIMARY) else {
            return Ok(None);
        };
        let mode = monitor.best_mode();
        let physical_mm = monitor
            .info
            .size()
            .map_or((0, 0), |(width, height)| (width as i32, height as i32));
        let primary_info = &self
            .planes
            .iter()
            .find(|(handle, _, _)| *handle == primary)
            .expect("the primary plane came from this list")
            .1;
        let scanout_formats = plane_formats(self.card, &self.card.props(primary)?, primary_info);
        let vrr_capable = monitor.vrr_capable() && self.card.props(crtc)?.has("VRR_ENABLED");
        let overlays = self.overlays(crtc, primary, heads)?;
        let preferred = display_mode(&mode);
        let DisplayMode { size, refresh } = preferred;
        let name = monitor.name();
        let colord = Some(edid::colord_device(monitor.identity.as_ref(), &name));
        let info = OutputInfo {
            key: u32::from(monitor.info.handle()),
            name,
            make: monitor.make().to_owned(),
            model: monitor.model().to_owned(),
            serial: monitor.serial().to_owned(),
            modes: display_modes(monitor.info.modes()),
            refused: Vec::new(),
            preferred,
            physical_mm,
            mounted: monitor.mounted(),
            mode: size,
            refresh,
            scale_120: default_scale(size, physical_mm),
            fourcc: XRGB8888,
            vrr_capable,
            largest: (
                largest(self.resources.supported_fb_width()),
                largest(self.resources.supported_fb_height()),
            ),
            formats: scanout_formats
                .iter()
                .copied()
                .filter(|&(fourcc, _)| fourcc == XRGB8888)
                .collect(),
            scanout_formats,
            overlay_formats: overlays.iter().flat_map(OverlayPlane::formats).collect(),
            colord,
        };
        Ok(Some(Assignment {
            connector: monitor.info.handle(),
            connector_props: monitor.props,
            crtc,
            pipe,
            primary,
            cursor: plane_of(CURSOR),
            overlays,
            mode,
            modes: monitor.info.modes().to_vec(),
            info,
        }))
    }
}

impl Probe<'_> {
    fn overlays(
        &self,
        crtc: crtc::Handle,
        primary: plane::Handle,
        heads: &[Head],
    ) -> Result<Vec<OverlayPlane>, Error> {
        let zpos = |handle: plane::Handle| -> Result<Option<u64>, Error> {
            Ok(self.card.props(handle)?.value("zpos"))
        };
        let floor = zpos(primary)?;
        let mut overlays = Vec::new();
        for (handle, info, kind) in &self.planes {
            let usable = *kind == OVERLAY
                && self
                    .resources
                    .filter_crtcs(info.possible_crtcs())
                    .contains(&crtc)
                && !heads.iter().any(|head| head.owns_plane(*handle));
            if !usable {
                continue;
            }
            let props = self.card.props(*handle)?;
            let level = props.value("zpos");
            if level
                .zip(floor)
                .is_some_and(|(level, floor)| level <= floor)
            {
                continue;
            }
            let formats = plane_formats(self.card, &props, info);
            overlays.push((level, OverlayPlane::new(*handle, props, formats)));
        }
        overlays.sort_by_key(|(level, _)| *level);
        Ok(overlays.into_iter().map(|(_, overlay)| overlay).collect())
    }
}

fn largest(range: impl RangeBounds<u32>) -> u32 {
    match range.end_bound() {
        Bound::Included(&end) => end,
        Bound::Excluded(&end) => end.saturating_sub(1),
        Bound::Unbounded => u32::MAX,
    }
}
