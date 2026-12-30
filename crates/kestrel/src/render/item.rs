use kestrel_protocols::glass::server::kestrel_glass_v1::DropSide;

use crate::rect::{Area, Rect};
use crate::render::pipeline::UPRIGHT;
use crate::render::texture::Textures;
use crate::render::{Effect, GlassLens, Lenses, Material, Readback, Spin, TextureId, Wallpaper};

pub(crate) struct Pass<'a> {
    pub(crate) items: &'a [DrawItem],
    pub(crate) wallpaper: Wallpaper<'a>,
    pub(crate) damage: &'a [Rect],
    pub(crate) clear: [f32; 4],
    pub(crate) readbacks: &'a [Readback],
    pub(crate) spin: Option<Spin>,
}

pub(crate) struct DrawItem {
    pub(crate) edge: Option<TitlebarEdge>,
    pub(crate) effect: Option<Effect>,
    pub(crate) window: Option<String>,
    pub(crate) spin: [f32; 2],
    pub(crate) pixelated: bool,
    pub(crate) bar: bool,
    pub(crate) texture: TextureId,
    pub(crate) destination: Area,
    pub(crate) source: [f32; 4],
    pub(crate) opacity: f32,
    pub(crate) dim: f32,
    pub(crate) glass: Option<GlassDraw>,
    pub(crate) shape: Option<Shape>,
    pub(crate) shadow: Option<ShadowDraw>,
    pub(crate) see_through: Option<SeeThroughDraw>,
    pub(crate) solid: Vec<Rect>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SeeThroughDraw {
    pub(crate) opacity: f32,
    pub(crate) keep_text: bool,
    pub(crate) sample: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TitlebarEdge {
    pub(crate) texture: TextureId,
    pub(crate) tone: TextureId,
    pub(crate) uv: [f32; 3],
    pub(crate) row: i32,
}

impl TitlebarEdge {
    pub(crate) fn textures(self) -> [TextureId; 2] {
        [self.texture, self.tone]
    }

    pub(crate) fn sample(self, textures: &Textures) -> [f32; 4] {
        let [u, v, width] = self.uv;
        let opaque = textures.get(self.texture).format.opaque;
        [u, v, width, f32::from(u8::from(opaque))]
    }

    pub(crate) fn across(self, [x, _, shown, _]: [f32; 4]) -> Self {
        let [u, v, width] = self.uv;
        let width = width / shown;
        Self {
            uv: [u - x * width, v, width],
            ..self
        }
    }
}

impl DrawItem {
    pub(crate) fn textures(&self) -> impl Iterator<Item = TextureId> {
        let effects = self.effect.iter().flat_map(|effect| {
            std::iter::once(effect).chain(effect.passes.iter().map(|(_, pass)| pass))
        });
        std::iter::once(self.texture)
            .chain(self.edge.into_iter().flat_map(TitlebarEdge::textures))
            .chain(effects.flat_map(|effect| effect.pictures.iter().copied()))
    }

    pub(crate) fn plain(texture: TextureId, destination: Area, source: [f32; 4]) -> Self {
        Self {
            texture,
            destination,
            spin: UPRIGHT,
            pixelated: false,
            bar: false,
            edge: None,
            effect: None,
            window: None,
            source,
            opacity: 1.0,
            dim: 0.0,
            glass: None,
            shape: None,
            shadow: None,
            see_through: None,
            solid: Vec::new(),
        }
    }

    pub(super) fn solid_within(&self, region: Rect) -> bool {
        let shown = self.destination.rotated_bounds(self.spin).intersect(region);
        self.effect.is_none()
            && self
                .solid
                .iter()
                .any(|solid| solid.intersect(shown) == shown)
    }

    pub(crate) fn bounds(&self) -> Rect {
        let content = self.destination.rotated_bounds(self.spin);
        if self.bar
            && let Some(reach) = self.effect.as_ref().and_then(|e| e.backdrop)
        {
            return content.grow(reach);
        }
        match &self.shadow {
            Some(shadow) => content.union(shadow.bounds()),
            None => content,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Shape {
    pub(crate) area: Area,
    pub(crate) radius: f32,
    pub(crate) outline: f32,
    pub(crate) profile: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ShadowDraw {
    pub(crate) frame: Area,
    pub(crate) radius: f32,
    pub(crate) blur: f32,
    pub(crate) offset: f32,
    pub(crate) alpha: f32,
}

impl ShadowDraw {
    pub(crate) fn caster(self) -> Area {
        self.frame.translate(0.0, self.offset)
    }

    pub(crate) fn extent(self) -> Area {
        self.caster().grow(self.blur * 1.5)
    }

    pub(crate) fn bounds(self) -> Rect {
        self.extent().bounds()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassPiece {
    pub(crate) rect: Rect,
    pub(crate) radius: f32,
    pub(crate) round: bool,
    pub(crate) shade: Option<f32>,
}

/// The surface a drop hangs on: how far its edge runs to either side of the
/// drop, how thick it is and how its corners turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DropFoot {
    pub(crate) before: f32,
    pub(crate) after: f32,
    pub(crate) thickness: f32,
    pub(crate) radius: f32,
    pub(crate) round: bool,
    /// How much of the drop's rect lies past that edge.
    pub(crate) past: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlassDrop {
    pub(crate) rect: Rect,
    pub(crate) side: DropSide,
    pub(crate) foot: DropFoot,
    pub(crate) tip: Option<f32>,
    pub(crate) progress: f32,
}

pub(crate) struct GlassDraw {
    pub(crate) drop: Option<GlassDrop>,
    pub(crate) material: Material,
    pub(crate) wallpaper: bool,
    pub(crate) wallpaper_shift: f32,
    pub(crate) wallpaper_stretch: f32,
    pub(crate) pieces: Vec<GlassPiece>,
    pub(crate) lenses: Vec<GlassLens>,
    pub(crate) staged: Option<Lenses>,
    pub(crate) shade: [f32; 3],
    pub(crate) tint: [f32; 3],
    pub(crate) blend: [f32; 2],
    pub(crate) opacity: f32,
    pub(crate) scale: f32,
    pub(crate) frost: f32,
}
