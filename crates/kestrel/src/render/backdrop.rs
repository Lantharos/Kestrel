use crate::rect::{Area, Rect};
use crate::render::texture::Textures;
use crate::render::{DrawItem, Material, SeeThroughDraw, ShadowDraw, Shape};

#[derive(PartialEq)]
struct Layer {
    edge: Option<(crate::render::TitlebarEdge, u64)>,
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

#[derive(PartialEq)]
pub(super) struct Backdrop {
    area: Rect,
    material: Material,
    clear: [f32; 4],
    shadow: Option<ShadowDraw>,
    layers: Vec<Layer>,
}

impl Backdrop {
    pub(super) fn behind(
        textures: &Textures,
        below: &[&DrawItem],
        shadow: Option<ShadowDraw>,
        material: Material,
        frost: f32,
        area: Rect,
        clear: [f32; 4],
    ) -> Option<Self> {
        let reach = area.grow(material.reach(frost));
        let mut layers = Vec::new();
        for item in below {
            if item.effect.is_some() {
                return None;
            }
            if item.bounds().intersect(reach).is_empty() {
                continue;
            }
            if item.glass.is_some() {
                return None;
            }
            layers.push(Layer {
                edge: item
                    .edge
                    .map(|edge| (edge, textures.get(edge.texture).revision)),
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
            material,
            clear,
            shadow,
            layers,
        })
    }

    pub(super) fn overlaps(&self, write: Rect) -> bool {
        !self.area.scale_down(2).grow(2).intersect(write).is_empty()
    }
}
