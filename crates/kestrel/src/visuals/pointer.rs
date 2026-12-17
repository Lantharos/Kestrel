use crate::{backend::TouchEvent, state::State};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

#[derive(Deserialize)]
pub(super) struct Region {
    display: u32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}
#[derive(Default)]
pub(super) struct Pointers {
    pub(super) areas: Vec<Region>,
    inside: HashMap<i32, (f64, f64)>,
    pressed: HashMap<i32, u64>,
}
impl State {
    pub(crate) fn visual_touch(&mut self, event: &TouchEvent) -> bool {
        match *event {
            TouchEvent::Down { time, slot, x, y } => {
                self.visual_pointer(slot + 1, time, (x, y), "down")
            }
            TouchEvent::Motion { time, slot, x, y } => {
                self.visual_pointer(slot + 1, time, (x, y), "move")
            }
            TouchEvent::Up { time, slot } => self
                .visuals
                .pointers
                .inside
                .get(&(slot + 1))
                .copied()
                .is_some_and(|pos| self.visual_pointer(slot + 1, time, pos, "up")),
            TouchEvent::Cancel => {
                self.visuals.pointers.inside.clear();
                self.visuals.pointers.pressed.clear();
                false
            }
            TouchEvent::Frame => false,
        }
    }
    pub(crate) fn visual_pointer(
        &mut self,
        id: i32,
        time: u32,
        pos: (f64, f64),
        phase: &str,
    ) -> bool {
        let v = &mut self.visuals;
        let p = &mut v.pointers;
        if !v.listening || self.lock.locked {
            p.inside.clear();
            p.pressed.clear();
            return false;
        }
        if p.areas.is_empty() && v.sprites.is_empty() && p.inside.is_empty() {
            return false;
        }
        let Some(o) = self
            .outputs
            .iter()
            .find(|o| o.rect().contains(pos.0, pos.1))
        else {
            return false;
        };
        let (x, y) = (pos.0 - f64::from(o.origin.0), pos.1 - f64::from(o.origin.1));
        let display = o.key();
        let held = p.pressed.get(&id).copied();
        let hit = v.sprites.values().rev().find(|s| {
            if s.display != display || !s.pressable || s.opacity <= 0. {
                return false;
            }
            let [left, top, w, h] = s.rect;
            let (dx, dy) = (x as f32 - left - w * 0.5, y as f32 - top - h * 0.5);
            let [c, s] = s.spin;
            (dx * c + dy * s).abs() < w * 0.5 && (dy * c - dx * s).abs() < h * 0.5
        });
        let in_area = p.areas.iter().any(|a| {
            a.display == display && x >= a.x && x < a.x + a.width && y >= a.y && y < a.y + a.height
        });
        let bare = (hit.is_some() || in_area)
            && self.scene.hit(&self.surfaces, pos).is_none_or(|surface| {
                self.scene.elements[..self.scene.wallpaper]
                    .iter()
                    .any(|e| e.surface == surface)
            });
        let mut phase = phase;
        if held.is_none() && !bare && !hit.is_some_and(|s| s.lifted) {
            if p.inside.remove(&id).is_none() {
                return false;
            }
            phase = "gone";
        } else if phase == "up" && id != 0 {
            p.inside.remove(&id);
        } else {
            p.inside.insert(id, pos);
        }
        let sprite = held.or_else(|| hit.map(|s| s.id));
        let consume = match phase {
            "down" if let Some(sprite) = sprite => {
                p.pressed.insert(id, sprite);
                true
            }
            "up" => p.pressed.remove(&id).is_some(),
            _ => held.is_some(),
        };
        let event = json!({"pointer":{"id":id,"kind":if id==0{"mouse"}else{"touch"},"phase":phase,"display":display,"time":time,"x":x,"y":y,"sprite":sprite}});
        let _ = v.socket.send(event.to_string().as_bytes());
        consume
    }
}
