use crate::{output::Output, rect::Area, render::DrawItem, state::State};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize)]
struct Pass {
    id: u64,
    divisor: u32,
    data: Arc<[f32]>,
}
#[derive(Deserialize)]
pub(super) struct Update {
    display: u32,
    rect: [f32; 4],
    data: Vec<f32>,
    #[serde(default)]
    atlases: Vec<Option<u64>>,
    #[serde(default)]
    bars: Vec<[f32; 4]>,
    crop: Option<usize>,
    #[serde(default)]
    passes: Vec<Pass>,
    transition: Option<super::transitions::Timing>,
    #[serde(default)]
    watch: bool,
    captured: Option<bool>,
    backdrop: Option<i32>,
    target: Option<String>,
    frame: Option<usize>,
    above: bool,
}
pub(super) struct Layer {
    pub(super) display: u32,
    area: Area,
    data: Arc<[f32]>,
    atlases: Vec<Option<u64>>,
    bars: Vec<[f32; 4]>,
    crop: Option<usize>,
    passes: Vec<Pass>,
    backdrop: Option<i32>,
    target: Option<String>,
    frame: Option<usize>,
    transition: Option<super::transitions::Timing>,
    watch: bool,
    captured: bool,
    pub(super) above: bool,
}
impl Layer {
    pub(super) fn covers(&self, key: u32) -> bool {
        self.transition.is_none() && self.above && self.display == key
    }
}
impl super::Visuals {
    pub(crate) fn on_bar(&self, display: u32, x: f64, y: f64) -> bool {
        self.layers.values().flatten().any(|layer| {
            layer.display == display
                && layer.bars.iter().any(|&[l, t, w, h]| {
                    x >= l as f64 && x < (l + w) as f64 && y >= t as f64 && y < (t + h) as f64
                })
        })
    }
    pub(crate) fn transition(&self, target: &str, opening: bool) -> Option<super::Transition> {
        self.layers.iter().rev().find_map(|(&program, layers)| {
            layers.iter().find_map(|layer| {
                let timing = layer.transition.as_ref()?;
                if layer.target.as_deref() != Some(target)
                    || !(if opening { timing.open } else { timing.close })
                    || timing.progress >= layer.data.len()
                {
                    return None;
                }
                Some(super::Transition {
                    program,
                    data: layer.data.clone(),
                    duration: std::time::Duration::from_millis(timing.duration.clamp(1, 10000)),
                    progress: timing.progress,
                    frame: layer.frame?,
                })
            })
        })
    }

    pub(crate) fn has_targets(&self) -> bool {
        self.sprites.values().any(|s| s.target.is_some())
            || self
                .layers
                .values()
                .flatten()
                .any(|p| p.target.is_some() || (p.backdrop.is_some() && !p.bars.is_empty()))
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
                u.passes.len() + u.atlases.len() <= 8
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

                    atlases: u.atlases,
                    bars: u.bars,
                    crop: u.crop.filter(|&offset| {
                        offset.saturating_add(if u.backdrop.is_some() { 4 } else { 5 })
                            <= u.data.len()
                            && u.passes.iter().all(|p| offset + 4 <= p.data.len())
                    }),
                    passes: u.passes,
                    transition: u.transition,
                    watch: u.watch,
                    captured: u.captured.unwrap_or(true),
                    backdrop: u.backdrop,
                    target: u.target,
                    frame: u
                        .frame
                        .filter(|&offset| offset.saturating_add(4) <= u.data.len()),
                    data: u.data.into(),
                }
            })
            .collect();
        let previous = std::mem::replace(old, next);
        if self.visuals.warps.contains_key(&id)
            && previous
                .iter()
                .map(|p| p.display)
                .ne(old.iter().map(|p| p.display))
        {
            self.cursor_moved = true;
        }
        for part in previous.iter().chain(old.iter()) {
            if part.transition.is_some() {
                continue;
            }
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
        if old.iter().any(|part| part.transition.is_some()) {
            self.start_transitions();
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
        let mut filter = None;
        let mut bar_glass = None;
        for (&id, parts) in &self.visuals.layers {
            'part: for part in parts
                .iter()
                .filter(|p| p.display == output.key() && p.transition.is_none())
            {
                let Some(mut effect) = self.renderer.effect(id, &part.data) else {
                    continue;
                };
                for key in &part.atlases {
                    let texture = if let Some(key) = key {
                        let Some(Some(sheet)) = self.visuals.sheets.get(key) else {
                            continue 'part;
                        };
                        sheet.texture
                    } else {
                        base
                    };
                    effect.pictures.push(texture);
                }
                for pass in &part.passes {
                    if let Some(stage) = self.renderer.effect(pass.id, &pass.data) {
                        effect.passes.push((pass.divisor, stage));
                    }
                }
                effect.backdrop = part.backdrop;
                effect.watch = part.watch;
                effect.captured = part.captured;
                if let Some(target) = &part.target {
                    let Some(position) = items
                        .iter()
                        .rposition(|item| item.window.as_deref() == Some(target))
                    else {
                        continue;
                    };
                    if let Some(index) = part.frame {
                        effect.frame = Some((index, [0.; 4]));
                        if let Some(mut earlier) = items[position].effect.take() {
                            if earlier.progress.is_some() {
                                earlier.passes.push((1, effect));
                                items[position].effect = Some(earlier);
                                continue;
                            }
                            effect.passes = std::mem::take(&mut earlier.passes);
                            effect.passes.push((1, earlier));
                        }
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
                if part.backdrop.is_some() {
                    let bars: Vec<_> = part
                        .bars
                        .iter()
                        .map(|&[x, y, width, height]| {
                            place(Area {
                                x: x + output.origin.0 as f32,
                                y: y + output.origin.1 as f32,
                                width,
                                height,
                            })
                            .bounds()
                        })
                        .collect();
                    filter = Some((item, effect, bars, part.above, part.crop));
                    continue;
                }
                if !part.above
                    && !part.bars.is_empty()
                    && let Some(offset) = part.crop
                {
                    let panes = bar_glass.get_or_insert_with(|| {
                        items
                            .iter()
                            .filter(|item| item.bar)
                            .filter_map(|item| item.glass.as_ref().filter(|glass| glass.wallpaper))
                            .flat_map(|glass| &glass.pieces)
                            .filter(|piece| piece.shade.is_none())
                            .copied()
                            .collect::<Vec<_>>()
                    });
                    for &piece in panes.iter() {
                        if piece.rect.intersect(destination.bounds()).is_empty() {
                            continue;
                        }
                        let mut layer = DrawItem::plain(base, destination, item.source);
                        let mut masked = effect.clone();
                        masked.bar_mask = Some((offset, piece));
                        layer.effect = Some(masked);
                        items.insert(at, layer);
                        at += 1;
                    }
                }
                item.effect = Some(effect);
                if part.above {
                    items.push(item);
                } else {
                    items.insert(at, item);
                    at += 1;
                }
            }
        }
        if let Some((mut item, effect, bars, above, crop)) = filter {
            if !above
                && let Some(offset) = crop
                && !bars.is_empty()
                && let Some(index) = items.iter().rposition(|item| item.bar)
            {
                let reach = effect.backdrop.unwrap_or_default();
                let intersects = items[at.min(index)..index].iter().any(|item| {
                    item.window.is_some()
                        && bars.iter().any(|&bar| {
                            !item
                                .destination
                                .bounds()
                                .intersect(bar.grow(reach))
                                .is_empty()
                        })
                });
                if !intersects {
                    let first = at;
                    for i in first..=index {
                        if items[i].bar {
                            items[at..=i].rotate_right(1);
                            at += 1;
                        }
                    }
                    item.effect = Some(effect);
                    items.insert(at, item);
                    return;
                }
                for bar in items.iter_mut().filter(|item| item.bar) {
                    let area = bar.destination;
                    let screen = item.destination;
                    let crop = [
                        (area.x - screen.x) / screen.width,
                        (area.y - screen.y) / screen.height,
                        area.width / screen.width,
                        area.height / screen.height,
                    ];
                    let mut foreground = effect.clone();
                    foreground
                        .clips
                        .push(area.bounds().grow(reach).intersect(screen.bounds()));
                    for (_, pass) in &mut foreground.passes {
                        pass.frame = Some((offset, crop));
                    }
                    foreground.frame = Some((offset, crop));
                    if let Some(glass) = &mut bar.glass
                        && let Some(warp) = self.visuals.warps.get(&effect.program)
                    {
                        warp.glass(screen, glass);
                    }
                    bar.effect = Some(foreground);
                }
            }
            item.effect = Some(effect);
            if above {
                items.push(item)
            } else {
                items.insert(at, item)
            }
        }
    }
}
