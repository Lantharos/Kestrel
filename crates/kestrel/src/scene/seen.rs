use wayland_server::backend::ObjectId;

use crate::rect::{Area, Rect};
use crate::scene::Element;
use crate::state::State;
use crate::surface::Region;

impl State {
    pub(super) fn seen_on(&self, output: u32) -> Vec<ObjectId> {
        let Some(shown) = self.output(output) else {
            return Vec::new();
        };
        let mut covered = Region::default();
        let mut seen = Vec::new();
        for (index, element) in self.scene.elements.iter().enumerate().rev() {
            if !self.shown_on(&element.surface, output) {
                continue;
            }
            let reach = if index < self.scene.wallpaper {
                shown.usable
            } else {
                shown.rect()
            };
            let area = element.bounds().intersect(reach);
            let outside = self
                .surfaces
                .get(&element.surface)
                .is_some_and(|surface| surface.outputs.is_empty());
            if outside || !area.is_empty() && !covered.covers(area) {
                seen.push(element.surface.clone());
            }
            for rect in self.opaque_part(element) {
                covered.add(rect);
            }
        }
        seen
    }

    fn opaque_part(&self, element: &Element) -> Vec<Rect> {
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
            return Vec::new();
        };
        let whole = surface.content.is_some_and(|content| {
            content.texture == element.texture
                && self.renderer.textures.get(content.texture).format.opaque
        });
        if whole {
            return vec![element.rect];
        }
        surface
            .opaque
            .iter()
            .flat_map(Region::rects)
            .map(|rect| {
                rect.translate(element.rect.x0, element.rect.y0)
                    .intersect(element.rect)
            })
            .filter(|rect| !rect.is_empty())
            .collect()
    }
}
