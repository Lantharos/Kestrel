use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::scene::Element;
use crate::state::State;

const MAX_RECTS: usize = 32;

impl State {
    pub(super) fn scene_damage(&mut self, elements: &[Element]) -> Vec<Rect> {
        let previous: HashMap<&ObjectId, (usize, Rect)> = self
            .scene
            .elements
            .iter()
            .enumerate()
            .map(|(index, element)| (&element.surface, (index, element.rect)))
            .collect();
        let mut damage = Vec::new();
        for element in elements {
            match previous.get(&element.surface) {
                None => damage.push(element.rect),
                Some((_, rect)) if *rect != element.rect => {
                    damage.push(*rect);
                    damage.push(element.rect);
                }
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
        }
        let current: HashMap<&ObjectId, usize> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| (&element.surface, index))
            .collect();
        for element in &self.scene.elements {
            if !current.contains_key(&element.surface) {
                damage.push(element.rect);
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
                damage.push(now.rect);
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
        damage
    }
}
