use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::scene::Element;
use crate::state::State;

const MAX_RECTS: usize = 32;

impl State {
    pub(super) fn scene_damage(&mut self, elements: &[Element]) -> (Vec<Rect>, bool) {
        let previous: HashMap<&ObjectId, &Element> = self
            .scene
            .elements
            .iter()
            .map(|element| (&element.surface, element))
            .collect();
        let mut damage = Vec::new();
        let mut wallpaper_changed = false;
        for element in elements {
            let before = damage.len();
            match previous.get(&element.surface) {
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
                                    rect.translate(element.rect.x0, element.rect.y0)
                                        .intersect(element.rect)
                                })
                                .filter(|rect| !rect.is_empty()),
                        );
                    }
                }
            }
            wallpaper_changed |= element.background && damage.len() > before;
        }
        let current: HashMap<&ObjectId, usize> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| (&element.surface, index))
            .collect();
        for element in &self.scene.elements {
            if !current.contains_key(&element.surface) {
                damage.push(element.bounds());
                wallpaper_changed |= element.background;
            }
        }
        let kept_before: Vec<&ObjectId> = self
            .scene
            .elements
            .iter()
            .map(|element| &element.surface)
            .filter(|surface| current.contains_key(surface))
            .collect();
        let kept_now: Vec<&Element> = elements
            .iter()
            .filter(|element| previous.contains_key(&element.surface))
            .collect();
        for (before, now) in kept_before.iter().zip(&kept_now) {
            if **before != now.surface {
                damage.push(now.bounds());
                wallpaper_changed |= now.background;
            }
        }
        for surface in self.surfaces.values_mut() {
            surface.damage.clear();
        }
        if damage.len() > MAX_RECTS {
            let all = damage
                .iter()
                .fold(Rect::default(), |all, rect| all.union(*rect));
            damage = vec![all];
        }
        (damage, wallpaper_changed)
    }
}
