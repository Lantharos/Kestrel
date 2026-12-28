use std::sync::Arc;

use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::{
    wl_buffer::WlBuffer, wl_callback::WlCallback, wl_output::Transform,
};

use crate::gpu::Timeline;
use crate::rect::Rect;
use crate::render::texture::Coding;
use crate::surface::damage;
use crate::surface::queue::Unshown;
use crate::surface::{PendingTiming, Region, Shows};
use crate::windows::LayerState;

#[derive(Clone)]
pub(crate) struct SyncPoint {
    pub(crate) timeline: Arc<Timeline>,
    pub(crate) point: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum StatedColor {
    Rgb,
    Video(Coding),
}

impl StatedColor {
    pub(super) fn fits(self, video: bool) -> bool {
        matches!(self, Self::Video(_)) == video
    }

    pub(super) fn coding(self) -> Option<Coding> {
        match self {
            Self::Rgb => None,
            Self::Video(coding) => Some(coding),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ViewportSource {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corner {
    pub(crate) rect: Rect,
    pub(crate) radius: f32,
    pub(crate) round: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Outline {
    pub(crate) rect: Rect,
    pub(crate) shade: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lens {
    pub(crate) rect: Rect,
    pub(crate) radius: f32,
    pub(crate) round: bool,
    pub(crate) clip: Rect,
    pub(crate) strength: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DropSpec {
    pub(crate) side: DropSide,
    pub(crate) center: i32,
    pub(crate) width: i32,
    pub(crate) depth: i32,
    pub(crate) tip: Option<f32>,
    pub(crate) progress: f32,
}

#[derive(Clone, Copy)]
pub(crate) enum PreviewChange {
    Area(Rect),
    Clip(Rect),
    Opacity(f32),
    Raised,
    Gone,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct RoleChange {
    pub(crate) geometry: Option<Rect>,
    pub(crate) acked: Option<u32>,
    pub(crate) layer: Option<LayerState>,
}

impl RoleChange {
    fn merge(&mut self, newer: Self) {
        self.geometry = newer.geometry.or(self.geometry);
        self.acked = newer.acked.or(self.acked);
        self.layer = newer.layer.or(self.layer);
    }
}

#[derive(Default)]
pub(crate) struct Pending {
    pub(crate) buffer: Option<Option<WlBuffer>>,
    pub(crate) offset: (i32, i32),
    pub(crate) damage: Vec<Rect>,
    pub(crate) buffer_damage: Vec<Rect>,
    pub(crate) input: Option<Option<Region>>,
    pub(crate) opaque: Option<Option<Region>>,
    pub(crate) alpha: Option<f32>,
    pub(crate) blur: Option<Option<Region>>,
    pub(crate) corners: Option<Vec<Corner>>,
    pub(crate) outlines: Option<Vec<Outline>>,
    pub(crate) lenses: Option<Vec<Lens>>,
    pub(crate) drop: Option<Option<DropSpec>>,
    pub(crate) glass_opacity: Option<f32>,
    pub(crate) window_previews: Vec<(ObjectId, PreviewChange)>,
    pub(crate) scale: Option<i32>,
    pub(crate) transform: Option<Transform>,
    pub(crate) color: Option<Option<StatedColor>>,
    pub(crate) chroma_offset: Option<Option<[f32; 2]>>,
    pub(crate) callbacks: Vec<WlCallback>,
    pub(crate) viewport_source: Option<Option<ViewportSource>>,
    pub(crate) viewport_destination: Option<Option<(i32, i32)>>,
    pub(crate) shows: Option<Shows>,
    pub(crate) tears: Option<bool>,
    pub(crate) role: RoleChange,
    pub(crate) acquire: Option<SyncPoint>,
    pub(crate) release: Option<SyncPoint>,
    pub(super) blocker: Option<u64>,
    pub(crate) timing: PendingTiming,
}

impl Pending {
    pub(super) fn take_buffer(&mut self) -> Option<Unshown> {
        Some(Unshown {
            buffer: self.buffer.take()??,
            release: self.release.take(),
            blocker: self.blocker.take(),
        })
    }

    pub(super) fn merge(&mut self, newer: Pending, unshown: &mut Vec<Unshown>) {
        if newer.buffer.is_some() {
            unshown.extend(self.take_buffer());
            self.timing.discard();
            self.buffer = newer.buffer;
            self.acquire = newer.acquire;
            self.release = newer.release;
            self.blocker = newer.blocker;
        }
        self.offset.0 += newer.offset.0;
        self.offset.1 += newer.offset.1;
        let remapped = newer.scale.is_some()
            || newer.transform.is_some()
            || newer.viewport_source.is_some()
            || newer.viewport_destination.is_some();
        if remapped && !self.damage.is_empty() {
            damage::add(&mut self.buffer_damage, damage::EVERYWHERE);
        }
        for rect in newer.damage {
            damage::add(&mut self.damage, rect);
        }
        for rect in newer.buffer_damage {
            damage::add(&mut self.buffer_damage, rect);
        }
        if newer.input.is_some() {
            self.input = newer.input;
        }
        if newer.opaque.is_some() {
            self.opaque = newer.opaque;
        }
        if newer.alpha.is_some() {
            self.alpha = newer.alpha;
        }
        if newer.blur.is_some() {
            self.blur = newer.blur;
        }
        if newer.corners.is_some() {
            self.corners = newer.corners;
        }
        if newer.outlines.is_some() {
            self.outlines = newer.outlines;
        }
        if newer.lenses.is_some() {
            self.lenses = newer.lenses;
        }
        if newer.drop.is_some() {
            self.drop = newer.drop;
        }
        if newer.glass_opacity.is_some() {
            self.glass_opacity = newer.glass_opacity;
        }
        self.window_previews.extend(newer.window_previews);
        if newer.scale.is_some() {
            self.scale = newer.scale;
        }
        self.transform = newer.transform.or(self.transform);
        self.color = newer.color.or(self.color);
        self.chroma_offset = newer.chroma_offset.or(self.chroma_offset);
        self.callbacks.extend(newer.callbacks);
        if newer.viewport_source.is_some() {
            self.viewport_source = newer.viewport_source;
        }
        if newer.viewport_destination.is_some() {
            self.viewport_destination = newer.viewport_destination;
        }
        self.role.merge(newer.role);
        self.timing.merge(newer.timing);
        if newer.shows.is_some() {
            self.shows = newer.shows;
        }
        if newer.tears.is_some() {
            self.tears = newer.tears;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_a_buffer_uploads_what_waited_before_it() {
        let mut waiting = Pending {
            damage: vec![Rect::new(0, 0, 10, 20)],
            ..Pending::default()
        };
        let turned = Pending {
            transform: Some(Transform::_90),
            ..Pending::default()
        };
        waiting.merge(turned, &mut Vec::new());
        assert_eq!(waiting.buffer_damage, [damage::EVERYWHERE]);
    }
}
