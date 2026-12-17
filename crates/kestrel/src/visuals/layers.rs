use crate::{output::Output, rect::Area, render::DrawItem, state::State};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize)]
struct Pass {
    id: u64,
    divisor: u32,
    data: Vec<f32>,
}
#[derive(Deserialize)]
pub(super) struct Update {
    display: u32,
    rect: [f32; 4],
    data: Vec<f32>,
    atlas: Option<u64>,
    #[serde(default)]
    passes: Vec<Pass>,
    captured: Option<bool>,
    backdrop: Option<i32>,
    target: Option<String>,
    #[serde(default)]
    replace: bool,
    above: bool,
}
pub(super) struct Layer {
    display: u32,
    area: Area,
    data: Arc<[f32]>,
    atlas: Option<u64>,
    passes: Vec<Pass>,
    backdrop: Option<i32>,
    target: Option<String>,
    replace: bool,
    captured: bool,
    pub(super) above: bool,
}
impl Layer {
    pub(super) fn covers(&self, key: u32) -> bool {
        self.above && self.display == key
    }
}
impl super::Visuals {
    pub(crate) fn has_targets(&self) -> bool {
        self.layers.values().flatten().any(|p| p.target.is_some())
    }
}
impl State {
    pub(super) fn update_layers(&mut self, id: u64, updates: Vec<Update>) {
        let Some(old) = self.visuals.layers.get_mut(&id) else {
            return;
        };
        let next = updates
            .into_iter()
            .filter(|u| {
                u.passes.len() <= 8
                    && u.passes.iter().all(|pass| {
                        matches!(pass.divisor, 1 | 2 | 4 | 8)
                            && !pass.data.is_empty()
                            && pass.data.len() <= 4096
                            && pass.data.len().is_multiple_of(4)
                    })
                    && !u.data.is_empty()
                    && u.data.len() <= 4096
                    && u.data.len().is_multiple_of(4)
            })
            .map(|u| {
                let [x, y, width, height] = u.rect;
                Layer {
                    display: u.display,
                    area: Area {
                        x,
                        y,
                        width,
                        height,
                    },
                    above: u.above,
                    data: u.data.into(),
                    atlas: u.atlas,
                    passes: u.passes,
                    captured: u.captured.unwrap_or(true),
                    backdrop: u.backdrop,
                    target: u.target,
                    replace: u.replace,
                }
            })
            .collect();
        let previous = std::mem::replace(old, next);
        for part in previous.iter().chain(old.iter()) {
            if let Some(o) = self.outputs.iter_mut().find(|o| o.key() == part.display) {
                let r = part
                    .area
                    .bounds()
                    .translate(o.origin.0, o.origin.1)
                    .intersect(o.rect());
                if !r.is_empty() && o.damage.last() != Some(&r) {
                    o.damage.push(r);
                }
            }
        }
    }
    pub(super) fn program_results(&mut self) {
        for (id, error) in self.renderer.effect_results() {
            if let Some(reason) = &error {
                eprintln!("kestrel: shader {id}: {reason}");
            }
            let _ = self
                .visuals
                .socket
                .send(json!({"program":id,"error":error}).to_string().as_bytes());
        }
    }
    pub(crate) fn draw_layers(
        &self,
        output: &Output,
        place: impl Fn(Area) -> Area,
        items: &mut Vec<DrawItem>,
        mut at: usize,
    ) {
        if self.visuals.layers.is_empty() || at == 0 {
            return;
        }
        let base = items[0].texture;
        for (&id, parts) in &self.visuals.layers {
            for part in parts.iter().filter(|p| p.display == output.key()) {
                let Some(mut effect) = self.renderer.effect(id, &part.data) else {
                    continue;
                };
                let base = match part.atlas {
                    Some(key) => {
                        let Some(Some(texture)) = self.visuals.sheets.get(&key) else {
                            continue;
                        };
                        *texture
                    }
                    None => base,
                };
                for pass in &part.passes {
                    if let Some(stage) =
                        self.renderer.effect(pass.id, &Arc::from(pass.data.clone()))
                    {
                        effect.passes.push((pass.divisor, stage));
                    }
                }
                effect.backdrop = part.backdrop;
                effect.captured = part.captured;
                if let Some(target) = &part.target {
                    let Some(position) = items
                        .iter()
                        .rposition(|item| item.window.as_deref() == Some(target))
                    else {
                        continue;
                    };
                    if part.replace {
                        items[position].effect = Some(effect);
                        continue;
                    }
                    let destination = place(
                        part.area
                            .translate(output.origin.0 as f32, output.origin.1 as f32),
                    );
                    let mut item = DrawItem::plain(base, destination, [0., 0., 1., 1.]);
                    item.effect = Some(effect);
                    items.insert(position + 1, item);
                    continue;
                }
                let destination = place(
                    part.area
                        .translate(output.origin.0 as f32, output.origin.1 as f32),
                );
                let mut item = DrawItem::plain(base, destination, [0., 0., 1., 1.]);
                item.effect = Some(effect);
                if part.above {
                    items.push(item);
                } else {
                    items.insert(at, item);
                    at += 1;
                }
            }
        }
    }
}
