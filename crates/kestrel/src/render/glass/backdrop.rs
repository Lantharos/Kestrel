use crate::rect::{Area, Rect};
use crate::render::texture::Textures;
use crate::render::{DrawItem, Material, SeeThroughDraw, ShadowDraw, Shape};

#[derive(Clone, PartialEq)]
struct Layer {
    edge: Option<(crate::render::TitlebarEdge, [u64; 2])>,
    revision: u64,
    destination: Area,
    source: [f32; 4],
    spin: [f32; 2],
    opacity: f32,
    dim: f32,
    pixelated: bool,
    shape: Option<Shape>,
    shadow: Option<ShadowDraw>,
    see_through: Option<SeeThroughDraw>,
}

#[derive(Clone, PartialEq)]
pub(in crate::render) struct Backdrop {
    area: Rect,
    glass: (Material, f32),
    clear: [f32; 4],
    shadow: Option<ShadowDraw>,
    layers: Vec<Layer>,
}

impl Backdrop {
    pub(in crate::render) fn behind(
        textures: &Textures,
        below: &[DrawItem],
        shadow: Option<ShadowDraw>,
        glass: (Material, f32),
        (area, reach): (Rect, Rect),
        clear: [f32; 4],
    ) -> Option<Self> {
        let mut layers = Vec::new();
        for item in below {
            if item.bounds().intersect(reach).is_empty() {
                continue;
            }
            if item.effect.is_some() || item.glass.is_some() {
                return None;
            }
            layers.push(Layer {
                edge: item
                    .edge
                    .map(|edge| (edge, edge.textures().map(|id| textures.get(id).revision))),
                revision: textures.get(item.texture).revision,
                destination: item.destination,
                source: item.source,
                spin: item.spin,
                opacity: item.opacity,
                dim: item.dim,
                pixelated: item.pixelated,
                shape: item.shape,
                shadow: item.shadow,
                see_through: item.see_through,
            });
        }
        Some(Self {
            area,
            glass,
            clear,
            shadow,
            layers,
        })
    }

    pub(in crate::render) fn overlaps(&self, write: Rect) -> bool {
        !self.area.scale_down(2).grow(2).intersect(write).is_empty()
    }
}
