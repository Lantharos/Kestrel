use wayland_server::backend::ObjectId;

use crate::rect::Area;
use crate::scene::Element;
use crate::state::State;
use crate::surface::Region;

const SAME_SIZE: f32 = 1.01;

pub(super) fn blend_reach(
    shown: Area,
    [_, _, u, v]: [f32; 4],
    (width, height): (u32, u32),
    pixel: f32,
) -> f32 {
    let texel = (shown.width / (u * width as f32)).max(shown.height / (v * height as f32));
    if texel <= pixel * SAME_SIZE {
        0.0
    } else {
        (texel - pixel) * 0.5
    }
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
                        let area = element.bounds().intersect(reach);
                        !area.is_empty() && !covered.covers(area)
                    });
                if index > first {
                    self.cover_opaque(element, &mut covered);
                }
                visible.then_some(&element.surface)
            })
    }

    fn cover_opaque(&self, element: &Element, covered: &mut Region) {
        let plain = element.motion.opacity >= 1.0
            && element.shown() == Area::of(element.rect)
            && element
                .look
                .is_none_or(|look| !look.rounded() && look.see_through.is_none());
        let Some(surface) = self
            .surfaces
            .get(&element.surface)
            .filter(|_| plain && element.copy.is_none())
        else {
            return;
        };
        let whole = surface.content.is_some_and(|content| {
            content.texture == element.texture
                && self.renderer.textures.get(content.texture).format.opaque
        });
        if whole {
            covered.add(element.rect);
            return;
        }
        for rect in surface.opaque.iter().flat_map(Region::rects) {
            covered.add(
                rect.translate(element.origin().0, element.origin().1)
                    .intersect(element.rect),
            );
        }
    }
}
