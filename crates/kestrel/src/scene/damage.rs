use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::{Area, Rect};
use crate::render::TextureId;
use crate::scene::Element;
use crate::scene::seen::{blend_reach, chroma_reach};
use crate::state::State;
use crate::surface::Standing;

type Key<'a> = (
    &'a ObjectId,
    Option<TextureId>,
    Option<&'a ObjectId>,
    Option<usize>,
    u8,
);

fn key(element: &Element) -> Key<'_> {
    (
        &element.surface,
        (!element.live()).then_some(element.texture),
        element.copy.as_ref(),
        element.lane,
        element.piece,
    )
}

fn edge(element: &Element) -> Option<([f32; 3], i32)> {
    element.edge.map(|edge| (edge.uv, edge.row))
}

impl State {
    fn element_damage(&self, element: &Element, damage: &mut Vec<Rect>) {
        if let Some(surface) = self.surfaces.get(&element.surface)
            && element.live()
            && !surface.damage.is_empty()
        {
            let (x, y) = element.origin();
            let shown = element.shown();
            let pixel = 1.0 / (self.largest_scale() * self.zoom_factor()) as f32;
            let texture = self.renderer.textures.get(element.texture);
            let size = texture.upright_size();
            let mut blend = blend_reach(shown, element.source, size, pixel);
            if texture.format.video {
                blend += chroma_reach(shown, element.source, size);
            }
            let changed = surface
                .damage
                .iter()
                .map(|rect| rect.translate(x, y).intersect(element.rect))
                .filter(|rect| !rect.is_empty());
            if element
                .look
                .is_some_and(|look| look.sampled(element.rect, changed.clone()))
            {
                damage.push(shown.bounds());
            } else {
                damage.extend(changed.map(|rect| {
                    element
                        .motion
                        .apply(Area::of(rect))
                        .grow(blend)
                        .bounds()
                        .intersect(shown.bounds())
                }));
            }
        }
        if let Some(edge) = element.edge
            && let Some(root) = element.window.as_ref().and_then(|id| self.surfaces.get(id))
            && root
                .damage
                .iter()
                .any(|rect| rect.y0 <= edge.row && rect.y1 > edge.row)
        {
            damage.push(element.shown().bounds());
        }
    }

    pub(super) fn scene_damage(
        &mut self,
        elements: &[Element],
        wallpaper: usize,
    ) -> (Vec<Rect>, bool) {
        let mut damage = Vec::new();
        let buried = self.buried(elements, wallpaper);
        let same_layout = self.scene.elements.len() == elements.len()
            && self.scene.elements.iter().zip(elements).all(|(old, new)| {
                key(old) == key(new)
                    && old.rect == new.rect
                    && edge(old) == edge(new)
                    && old.source == new.source
                    && old.look == new.look
                    && old.shadow == new.shadow
                    && old.motion == new.motion
                    && old.shaped == new.shaped
                    && old.dim == new.dim
                    && old.glass == new.glass
            });
        if same_layout {
            for (index, element) in elements.iter().enumerate() {
                if !buried.contains(&index) {
                    self.element_damage(element, &mut damage);
                }
            }
            self.settle_surfaces();
            return (damage, false);
        }
        let previous: HashMap<Key, &Element> = self
            .scene
            .elements
            .iter()
            .map(|element| (key(element), element))
            .collect();
        for (index, element) in elements.iter().enumerate() {
            match previous.get(&key(element)) {
                None => damage.push(element.bounds()),
                Some(old)
                    if old.rect != element.rect
                        || edge(old) != edge(element)
                        || old.source != element.source
                        || old.look != element.look
                        || old.shadow != element.shadow
                        || old.motion != element.motion
                        || old.shaped != element.shaped
                        || old.dim != element.dim =>
                {
                    damage.push(old.bounds());
                    damage.push(element.bounds());
                }
                Some(old) if old.glass != element.glass => damage.push(element.bounds()),
                Some(_) if buried.contains(&index) => {}
                Some(_) => self.element_damage(element, &mut damage),
            }
        }
        let current: HashMap<Key, usize> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| (key(element), index))
            .collect();
        for element in &self.scene.elements {
            if !current.contains_key(&key(element)) {
                damage.push(element.bounds());
            }
        }
        let kept_before: Vec<Key> = self
            .scene
            .elements
            .iter()
            .map(key)
            .filter(|key| current.contains_key(key))
            .collect();
        let kept_now: Vec<&Element> = elements
            .iter()
            .filter(|element| previous.contains_key(&key(element)))
            .collect();
        for (before, now) in kept_before.iter().zip(&kept_now) {
            if *before != key(now) {
                damage.push(now.bounds());
            }
        }
        self.settle_surfaces();
        (damage, true)
    }

    fn settle_surfaces(&mut self) {
        for surface in self.surfaces.values_mut() {
            if !surface.damage.is_empty()
                && let Some(content) = surface.content
            {
                self.renderer.textures.changed(content.texture);
            }
            surface.damage.clear();
            if surface.standing == Standing::New {
                surface.standing = Standing::Hidden;
            }
        }
    }
}
