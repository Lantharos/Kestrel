use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::{Area, Rect};
use crate::render::{GlassPiece, Material, Shape, TextureId, TitlebarEdge};
use crate::scene::{Look, Motion};
use crate::settings::Scheme;
use crate::surface::{DropSpec, Lens, Surface};

#[derive(Clone, PartialEq)]
pub(crate) struct ElementGlass {
    pub(crate) material: Material,
    pub(crate) frost: f32,
    pub(crate) opacity: f32,
    pub(crate) wallpaper: bool,
    pub(crate) scheme: Option<Scheme>,
    pub(crate) pieces: Vec<GlassPiece>,
    pub(crate) lenses: Vec<Lens>,
    pub(crate) drop: Option<DropSpec>,
    /// The glass the drop hangs on.
    pub(crate) foot: Option<GlassPiece>,
}

#[derive(Clone)]
pub(crate) struct Element {
    pub(crate) surface: ObjectId,
    pub(crate) window: Option<ObjectId>,
    pub(crate) rect: Rect,
    pub(crate) texture: TextureId,
    pub(crate) source: [f32; 4],
    pub(crate) input: bool,
    pub(crate) crop_offset: (i32, i32),
    pub(crate) glass: Option<ElementGlass>,
    pub(crate) look: Option<Look>,
    pub(crate) shadow: bool,
    pub(crate) motion: Motion,
    pub(crate) copy: Option<ObjectId>,
    pub(crate) lane: Option<usize>,
    pub(crate) edge: Option<TitlebarEdge>,
    pub(crate) piece: u8,
    pub(crate) board: bool,
    pub(crate) shaped: Option<Area>,
    pub(crate) dim: f32,
}

impl Element {
    pub(crate) fn input_point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        if !self.board {
            return (x, y);
        }
        let m = self.motion;
        let axis = |p: f64, o: f32, d: f32, s: f32| {
            (p - f64::from(o) - f64::from(d)) / f64::from(s) + f64::from(o)
        };
        (
            axis(x, m.origin.0, m.offset.0, m.scale.0),
            axis(y, m.origin.1, m.offset.1, m.scale.1),
        )
    }

    pub(crate) fn live(&self) -> bool {
        self.piece == 0 && !self.surface.is_null()
    }

    pub(crate) fn origin(&self) -> (i32, i32) {
        (
            self.rect.x0 - self.crop_offset.0,
            self.rect.y0 - self.crop_offset.1,
        )
    }

    pub(crate) fn accepts_input(
        &self,
        surfaces: &HashMap<ObjectId, Surface>,
        (x, y): (f64, f64),
    ) -> bool {
        let (x, y) = self.input_point((x, y));
        self.input
            && self.rect.contains(x, y)
            && self.look.is_none_or(|look| look.accepts(x, y))
            && surfaces.get(&self.surface).is_some_and(|surface| {
                let (ox, oy) = self.origin();
                surface.accepts_input(x - f64::from(ox), y - f64::from(oy))
            })
    }

    pub(crate) fn moved(&mut self, motion: Motion) {
        self.motion = Motion {
            opacity: self.motion.opacity * motion.opacity,
            ..motion
        };
    }

    pub(crate) fn shown(&self) -> Area {
        self.motion.apply(Area::of(self.rect))
    }

    pub(crate) fn resting(&self) -> bool {
        self.shown() == Area::of(self.rect)
    }

    pub(crate) fn outline(&self) -> Option<Area> {
        let look = self.look?;
        Some(
            self.shaped
                .unwrap_or_else(|| self.motion.apply(Area::of(look.frame))),
        )
    }

    pub(super) fn shape(&self) -> Option<Shape> {
        let scale = match self.shaped {
            Some(_) => 1.0,
            None => self.motion.smaller_scale(),
        };
        self.look?.shape(self.outline()?, scale)
    }

    pub(crate) fn bounds(&self) -> Rect {
        let content = self.shown().bounds();
        match self
            .look
            .filter(|_| self.shadow)
            .and_then(|look| look.shadow(self.motion))
        {
            Some(shadow) => content.union(shadow.bounds()),
            None => content,
        }
    }
}
