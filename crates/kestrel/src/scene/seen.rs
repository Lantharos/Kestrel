use wayland_server::backend::ObjectId;

use crate::rect::{Area, Rect};
use crate::render::Shape;
use crate::scene::Element;
use crate::state::State;
use crate::surface::Region;

const CORNER_REACH: f32 = 28.0 / 15.0;
const SAME_SIZE: f32 = 1.01;
const CHROMA_TEXELS: f32 = 2.0;

pub(super) fn chroma_reach(shown: Area, source: [f32; 4], size: (u32, u32)) -> f32 {
    CHROMA_TEXELS * texel(shown, source, size)
}

fn texel(shown: Area, [_, _, u, v]: [f32; 4], (width, height): (u32, u32)) -> f32 {
    (shown.width / (u * width as f32)).max(shown.height / (v * height as f32))
}

pub(super) fn blend_reach(shown: Area, source: [f32; 4], size: (u32, u32), pixel: f32) -> f32 {
    let texel = texel(shown, source, size);
    if texel <= pixel * SAME_SIZE {
        0.0
    } else {
        (texel - pixel) * 0.5
    }
}

fn corners(element: &Element, shape: Shape) -> impl Iterator<Item = Rect> {
    let Area {
        x,
        y,
        width,
        height,
    } = shape.area;
    let rounded = element.look.map_or(0, |look| look.corners);
    let reach = (shape.radius * CORNER_REACH).min(width.min(height) * 0.5);
    [
        (x, y),
        (x + width - reach, y),
        (x + width - reach, y + height - reach),
        (x, y + height - reach),
    ]
    .into_iter()
    .enumerate()
    .filter(move |(index, _)| rounded & (1 << index) != 0)
    .map(move |(_, (x, y))| {
        Area {
            x,
            y,
            width: reach,
            height: reach,
        }
        .bounds()
    })
}

impl State {
    pub(super) fn awaiting_frame(&self, output: u32) -> impl Iterator<Item = &ObjectId> {
        let shown = self.output(output);
        let mut covered = Region::default();
        let first = self
            .scene
            .elements
            .iter()
            .position(|element| {
                self.surfaces
                    .get(&element.surface)
                    .is_some_and(|surface| !surface.callbacks.is_empty())
            })
            .unwrap_or(self.scene.elements.len());
        self.scene
            .elements
            .iter()
            .enumerate()
            .skip(first)
            .rev()
            .filter_map(move |(index, element)| {
                let screen = shown?;
                let surface = self.surfaces.get(&element.surface)?;
                if !self.shown_on(&element.surface, output) {
                    return None;
                }
                let visible = !surface.callbacks.is_empty()
                    && (surface.outputs.is_empty() || {
                        let reach = if index < self.scene.wallpaper {
                            screen.usable
                        } else {
                            screen.rect()
                        };
                        let area = element.shown().bounds().intersect(reach);
                        !area.is_empty() && !covered.covers(area)
                    });
                if index > first {
                    for rect in self.opaque_part(element) {
                        covered.add(rect);
                    }
                }
                visible.then_some(&element.surface)
            })
    }

    pub(super) fn solid(
        &self,
        element: &Element,
        shape: Option<Shape>,
        place: impl Fn(Area) -> Area,
    ) -> Vec<Rect> {
        let texture = self.renderer.textures.get(element.texture);
        if element.motion.opacity < 1.0
            || element.look.is_some_and(|look| look.see_through.is_some())
            || !self.renderer.textures.filled(element.texture)
        {
            return Vec::new();
        }
        let shown = place(element.shown());
        let mut whole = shown.inside();
        if let Some(shape) = shape {
            whole = whole.intersect(shape.area.inside());
        }
        let mut solid = if texture.format.opaque || element.edge.is_some() {
            vec![whole]
        } else {
            let Some((surface, (width, height))) = self
                .surfaces
                .get(&element.surface)
                .filter(|_| element.live())
                .and_then(|surface| Some((surface, surface.size()?)))
            else {
                return Vec::new();
            };
            let blend = blend_reach(shown, element.source, texture.upright_size(), 1.0);
            let (x, y) = element.origin();
            let shrink = |at_edge: bool| if at_edge { 0.0 } else { blend };
            surface
                .opaque
                .iter()
                .flat_map(Region::rects)
                .map(|rect| {
                    let area = place(element.motion.apply(Area::of(rect.translate(x, y))));
                    let (left, top) = (shrink(rect.x0 <= 0), shrink(rect.y0 <= 0));
                    Area {
                        x: area.x + left,
                        y: area.y + top,
                        width: area.width - left - shrink(rect.x1 >= width),
                        height: area.height - top - shrink(rect.y1 >= height),
                    }
                    .inside()
                    .intersect(whole)
                })
                .collect()
        };
        for corner in shape.iter().flat_map(|shape| corners(element, *shape)) {
            solid = solid
                .into_iter()
                .flat_map(|part| part.subtract(corner))
                .collect();
        }
        solid.retain(|part| !part.is_empty());
        solid
    }

    fn opaque_part(&self, element: &Element) -> Vec<Rect> {
        match element.lane {
            Some(_) => Vec::new(),
            None => self.solid(element, element.shape(), |area| area),
        }
    }

    pub(super) fn buried(&self, elements: &[Element], wallpaper: usize) -> Vec<usize> {
        let changed = |element: &Element| {
            element.live()
                && self
                    .surfaces
                    .get(&element.surface)
                    .is_some_and(|surface| !surface.damage.is_empty())
        };
        let mut buried = Vec::new();
        let Some(lowest) = elements[wallpaper..]
            .iter()
            .position(changed)
            .filter(|_| self.motions.still() && self.visuals.nothing_shown())
        else {
            return buried;
        };
        let blended = self.zoom().is_some() || self.outputs.iter().any(|o| o.scale.fract() != 0.0);
        let mut covered = Region::default();
        for (index, element) in elements.iter().enumerate().skip(wallpaper + lowest).rev() {
            if changed(element) && covered.covers(element.shown().bounds()) {
                buried.push(index);
            }
            match element.glass.as_ref().filter(|glass| !glass.wallpaper) {
                Some(glass) => {
                    let reach = glass.material.reach(self.glass_choice.rina_frost);
                    covered.subtract(element.bounds().grow(reach));
                }
                None => {
                    for rect in self.opaque_part(element) {
                        covered.add(rect.inset(i32::from(blended)));
                    }
                }
            }
        }
        buried
    }
}
