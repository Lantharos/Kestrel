use std::os::fd::OwnedFd;

use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::gpu::unless_lost;
use crate::output::map_rect;
use crate::rect::Rect;
use crate::render::draw::{Draw, TargetDraw, Turn};
use crate::render::glass::Level;
use crate::render::glass::Pane;
use crate::render::output::{Slot, View};
use crate::render::readback::Target;
use crate::render::{
    CANVAS, Damage, DrawItem, Drawn, FRAMES_IN_FLIGHT, Material, Pass, Presentation, Renderer,
    Wallpaper, glass,
};

pub(crate) enum Rendered {
    Unchanged,
    Drawn { captured: bool, changed: Damage },
}

impl Renderer {
    pub(crate) fn render(&mut self, slot: Slot, pass: &Pass) -> Result<Rendered, Error> {
        let id = slot.view;
        self.flush_copies();
        let mut view = self.views.remove(&id).expect("outputs keep their view");
        let result = self.render_view(slot, &mut view, pass);
        self.views.insert(id, view);
        result
    }

    fn render_view(&mut self, slot: Slot, view: &mut View, pass: &Pass) -> Result<Rendered, Error> {
        let Pass {
            items,
            damage,
            clear,
            spin,
            ..
        } = *pass;
        let logical = view.logical();
        let full = Rect::new(0, 0, logical.0 as i32, logical.1 as i32);
        let flat = !self.ready_glass(view, items, &pass.wallpaper, clear)?;
        if std::mem::replace(&mut view.flat, flat) != flat {
            view.resized = true;
        }
        let mut damage: Vec<Rect> = if view.resized || spin.is_some() {
            vec![full]
        } else {
            damage
                .iter()
                .map(|rect| rect.intersect(full))
                .filter(|rect| !rect.is_empty())
                .collect()
        };
        if damage.is_empty() && !view.recolor {
            return Ok(Rendered::Unchanged);
        }
        let reach = items
            .iter()
            .filter_map(|i| i.effect.as_ref()?.backdrop)
            .max()
            .unwrap_or(0);
        if reach > 0 {
            for rect in &mut damage {
                *rect = rect.grow(reach).intersect(full);
            }
        }
        let panes = glass::panes(&self.textures, items, full, clear);
        let kept = glass::kept(&panes, view.blur.as_ref().filter(|_| !flat));
        glass::spread_damage(&panes, &kept, &mut damage);
        let changed: Damage = damage.iter().copied().collect();
        let frame_number = view.history.record(changed.clone());
        let mut readbacks = self.readbacks.targets(
            pass.readbacks
                .iter()
                .filter(|readback| changed.touches(readback.watched)),
            self.serial,
        );
        let mut captured = true;
        if !readbacks.is_empty()
            && items
                .iter()
                .any(|item| item.effect.as_ref().is_some_and(|effect| !effect.captured))
        {
            captured = self.capture_apart(view, items, &panes, clear, &readbacks, frame_number)?;
            readbacks.clear();
        } else if view
            .capture
            .as_ref()
            .is_some_and(|(_, frame)| frame_number - frame > 8)
            && let Some((canvas, _)) = view.capture.take()
        {
            self.retired_levels.push((self.serial, canvas));
        }
        self.prepare_target(view, &slot)?;
        let Slot { view: id, index } = slot;
        if view.recolor {
            view.last_recolor = frame_number;
        }
        let rendered = view.targets[index]
            .rendered
            .filter(|&frame| frame >= view.last_recolor);
        let kept = glass::kept(&panes, view.blur.as_ref().filter(|_| !flat));
        let mut missed = view.history.since(rendered, full);
        let output = TargetDraw::new(&self.gpu, view, index, readbacks)?;
        let tone = view.tone.map(|tone| {
            let texture = self.textures.get_mut(tone);
            texture.last_used = self.serial;
            texture.view
        });
        if view.transform == Transform::Normal && spin.is_none() && tone.is_none() {
            view.canvas_stale = view.canvas.is_some();
            missed = glass::spread_regions(&panes, kept, missed);
            let mut draw = Draw::new(self, logical, view.blur.as_mut().filter(|_| !flat));
            draw.panes = &panes;
            draw.record(items, output, missed.regions(), clear);
        } else {
            if view.canvas.is_none() {
                view.canvas = Some(Level::new(&self.gpu, logical, view.format.vk, CANVAS)?);
                view.canvas_stale = true;
            }
            let fresh = std::mem::take(&mut view.canvas_stale);
            let canvas = view.canvas.as_ref().expect("the canvas was just made");
            let paint = if fresh || spin.is_some() {
                Damage::whole(full)
            } else {
                glass::spread_regions(&panes, kept, changed.clone())
            };
            let map = |rect| map_rect(view.transform, rect, (logical.0 as i32, logical.1 as i32));
            missed.map(map);
            let turn = Turn {
                transform: view.transform,
                tone,
                regions: missed.regions(),
                size: view.size,
            };
            let mut draw = Draw::new(self, logical, view.blur.as_mut().filter(|_| !flat));
            draw.panes = &panes;
            if !paint.regions().is_empty() {
                draw.record_canvas(items, canvas, fresh, paint.regions(), clear);
            }
            match spin {
                Some(spin) => draw.spin(canvas, output, turn, spin),
                None => draw.turn(canvas, output, turn),
            }
        }
        if view.recolor {
            damage.clear();
            damage.push(full);
        }
        if view.transform != Transform::Normal {
            for rect in &mut damage {
                *rect = map_rect(view.transform, *rect, (logical.0 as i32, logical.1 as i32));
            }
        }
        view.recolor = false;
        view.targets[index].rendered = Some(frame_number);
        view.resized = false;
        self.drawn.push(Drawn {
            view: id,
            index,
            damage,
        });
        Ok(Rendered::Drawn { captured, changed })
    }

    fn capture_apart(
        &mut self,
        view: &mut View,
        items: &[DrawItem],
        panes: &[Pane],
        clear: [f32; 4],
        readbacks: &[Target],
        frame: u64,
    ) -> Result<bool, Error> {
        let logical = view.logical();
        let full = Rect::new(0, 0, logical.0 as i32, logical.1 as i32);
        let fresh = view.capture.is_none();
        if fresh {
            match unless_lost(Level::new(&self.gpu, logical, view.format.vk, CANVAS))? {
                Ok(canvas) => view.capture = Some((canvas, frame)),
                Err(_) => return Ok(false),
            }
        }
        let flat = view.flat;
        let (canvas, rendered) = view.capture.as_mut().expect("capture canvas");
        let paint = if fresh {
            Damage::whole(full)
        } else {
            let missed = view.history.since(Some(*rendered), full);
            glass::spread_regions(panes, vec![false; panes.len()], missed)
        };
        let mut draw = Draw::new(self, logical, view.blur.as_mut().filter(|_| !flat));
        draw.capturing = true;
        draw.panes = panes;
        if !paint.regions().is_empty() {
            draw.record_canvas(items, canvas, fresh, paint.regions(), clear);
        }
        draw.read_back(canvas.image, logical, &super::draw::SAMPLED, readbacks);
        *rendered = frame;
        Ok(true)
    }

    pub(crate) fn submit(&mut self) -> Result<(OwnedFd, Vec<Presentation>), Error> {
        self.flush_copies();
        let rendered = self.frames[self.current].submit(&self.gpu, self.serial)?;
        self.current = (self.current + 1) % FRAMES_IN_FLIGHT;
        self.recording = super::Recording::Idle;
        let mut presentations = Vec::with_capacity(self.drawn.len());
        for drawn in std::mem::take(&mut self.drawn) {
            let Some(view) = self.views.get_mut(&drawn.view) else {
                continue;
            };
            let target = &mut view.targets[drawn.index];
            let acquire = target.point + 1;
            let release = target.point + 2;
            target.point = release;
            self.gpu
                .render_node
                .signal_after(target.timeline, acquire, rendered.try_clone()?)?;
            presentations.push(Presentation {
                view: drawn.view,
                target: target.id,
                acquire,
                release,
                damage: drawn.damage,
                fence: rendered.try_clone()?,
            });
        }
        Ok((rendered, presentations))
    }
}

impl Renderer {
    pub(super) fn ready_glass(
        &mut self,
        view: &mut View,
        items: &[DrawItem],
        wallpaper: &Wallpaper,
        clear: [f32; 4],
    ) -> Result<bool, Error> {
        if wallpaper.changed
            && let Some(blur) = &mut view.blur
        {
            blur.frosted.stale = true;
        }
        let glass = || items.iter().filter_map(|item| item.glass.as_ref());
        let filtered = items
            .iter()
            .any(|i| i.effect.as_ref().is_some_and(|e| e.backdrop.is_some()));
        if view.blur.is_none() && !filtered && glass().next().is_none() {
            return Ok(true);
        }
        if self.grain.is_none()
            && glass().any(|glass| glass.material != Material::Rina)
            && unless_lost(self.prepare_grain())?.is_err()
        {
            return Ok(false);
        }
        let size = view.logical();
        let format = view.format.vk;
        let blur = view.blur.get_or_insert_default();
        let mut retired = Vec::new();
        let frosting = glass()
            .filter(|glass| glass.wallpaper)
            .fold(wallpaper.frosting, |frosting, glass| {
                frosting.with(glass.material, glass.frost)
            });
        let prepared = blur
            .prepare(&self.gpu, size, format, items, self.serial, &mut retired)
            .and_then(|()| {
                blur.frosted
                    .follow(&self.gpu, frosting, size, format, &mut retired)
            });
        let serial = self.serial;
        self.retired_levels
            .extend(retired.into_iter().map(|level| (serial, level)));
        if unless_lost(prepared)?.is_err() {
            return Ok(false);
        }
        if blur.frosted.stale && glass().any(|glass| glass.wallpaper) {
            let half = (size.0 >> 1, size.1 >> 1);
            let shrunk: Vec<DrawItem> = wallpaper
                .items
                .iter()
                .map(|item| DrawItem {
                    opacity: item.opacity,
                    ..DrawItem::plain(item.texture, item.destination.scale(0.5), item.source)
                })
                .collect();
            blur.frosted.stale = false;
            Draw::new(self, half, Some(blur)).frost(&shrunk, clear);
        }
        Ok(true)
    }
}
