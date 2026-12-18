use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::{Area, Rect};
use crate::render::TextureId;
use crate::scene::Element;
use crate::state::State;

type Key<'a> = (
    &'a ObjectId,
    TextureId,
    Option<&'a ObjectId>,
    Option<usize>,
    u8,
);

fn key(element: &Element) -> Key<'_> {
    (
        &element.surface,
        element.texture,
        element.copy.as_ref(),
        element.lane,
        element.piece,
    )
}

impl State {
    pub(super) fn scene_damage(&mut self, elements: &[Element]) -> Vec<Rect> {
        let previous: HashMap<Key, &Element> = self
            .scene
            .elements
            .iter()
            .map(|element| (key(element), element))
            .collect();
        let mut damage = Vec::new();
        for element in elements {
            match previous.get(&key(element)) {
                None => damage.push(element.bounds()),
                Some(old)
                    if old.rect != element.rect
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
                Some(_) => {
                    if let Some(surface) = self.surfaces.get(&element.surface) {
                        damage.extend(
                            surface
                                .damage
                                .iter()
                                .map(|rect| {
                                    let placed = rect
                                        .translate(element.origin().0, element.origin().1)
                                        .intersect(element.rect);
                                    element.motion.apply(Area::of(placed)).bounds()
                                })
                                .filter(|rect| !rect.is_empty()),
                        );
                    }
                }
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
        for surface in self.surfaces.values_mut() {
            if !surface.damage.is_empty()
                && let Some(content) = surface.content
            {
                self.renderer.textures.changed(content.texture);
            }
            surface.damage.clear();
        }
        damage
    }
}
