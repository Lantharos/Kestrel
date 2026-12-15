use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::{Area, Rect};
use crate::render::TextureId;
use crate::scene::Element;
use crate::state::State;

type Key<'a> = (&'a ObjectId, TextureId, Option<&'a ObjectId>);

fn key(element: &Element) -> Key<'_> {
    (&element.surface, element.texture, element.copy.as_ref())
}

impl State {
    pub(super) fn scene_damage(&mut self, elements: &[Element]) -> (Vec<Rect>, bool) {
        let previous: HashMap<Key, &Element> = self
            .scene
            .elements
            .iter()
            .map(|element| (key(element), element))
            .collect();
        let mut damage = Vec::new();
        let mut wallpaper_changed = false;
        for element in elements {
            let before = damage.len();
            match previous.get(&key(element)) {
                None => damage.push(element.bounds()),
                Some(old)
                    if old.rect != element.rect
                        || old.background != element.background
                        || old.look != element.look
                        || old.shadow != element.shadow
                        || old.motion != element.motion =>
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
                                        .translate(element.rect.x0, element.rect.y0)
                                        .intersect(element.rect);
                                    element.motion.apply(Area::of(placed)).bounds()
                                })
                                .filter(|rect| !rect.is_empty()),
                        );
                    }
                }
            }
            wallpaper_changed |= element.background && damage.len() > before;
        }
        let current: HashMap<Key, usize> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| (key(element), index))
            .collect();
        for element in &self.scene.elements {
            if !current.contains_key(&key(element)) {
                damage.push(element.bounds());
                wallpaper_changed |= element.background;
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
                wallpaper_changed |= now.background;
            }
        }
        for surface in self.surfaces.values_mut() {
            surface.damage.clear();
        }
        (damage, wallpaper_changed)
    }
}
