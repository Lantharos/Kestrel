use std::os::fd::OwnedFd;

use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::output::map_rect;
use crate::rect::Rect;
use crate::render::blur::Level;
use crate::render::draw::{Draw, TargetDraw, Turn};
use crate::render::output::{Slot, View};
use crate::render::readback::Target;
use crate::render::{
    CANVAS, Damage, DrawItem, Drawn, FRAMES_IN_FLIGHT, Material, Pass, Presentation, Renderer,
    Wallpaper, glass,
};

impl Renderer {
    pub(crate) fn render(&mut self, slot: Slot, pass: &Pass) -> Result<bool, Error> {
        let id = slot.view;
        self.flush_copies();
        let readbacks = self.readbacks.targets(pass.readbacks, self.serial);
        let mut view = self.views.remove(&id).expect("outputs keep their view");
        let result = self.render_view(slot, &mut view, pass, readbacks);
        self.views.insert(id, view);
        result
    }

    fn render_view(
        &mut self,
        slot: Slot,
        view: &mut View,
        pass: &Pass,
        mut readbacks: Vec<Target>,
    ) -> Result<bool, Error> {
        let Pass {
            items,
            damage,
            clear,
            spin,
            ..
        } = *pass;
        let logical = view.logical();
        let full = Rect::new(0, 0, logical.0 as i32, logical.1 as i32);
        self.ready_glass(view, items, &pass.wallpaper, clear)?;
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
            return Ok(false);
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
        let panes = glass::panes(items, full);
        glass::spread_damage(&panes, &mut damage);
        let changed: Damage = damage.iter().copied().collect();
        let frame_number = view.history.record(changed.clone());
        if !readbacks.is_empty()
            && items
                .iter()
                .any(|item| item.effect.as_ref().is_some_and(|effect| !effect.captured))
        {
            let fresh = view.capture.is_none();
            if fresh {
                view.capture = Some((
                    Level::new(&self.gpu, logical, view.format.vk, CANVAS)?,
                    frame_number,
                ));
            }
            let (canvas, rendered) = view.capture.as_mut().expect("capture canvas");
            let paint = if fresh {
                Damage::whole(full)
            } else {
                glass::spread_regions(&panes, view.history.since(Some(*rendered), full))
            };
            let mut draw = Draw::new(self, logical, view.blur.as_mut());
            draw.capturing = true;
            if !paint.regions().is_empty() {
                draw.record_canvas(items, canvas, fresh, paint.regions(), clear);
            }
            draw.read_back(canvas.image, logical, &super::draw::SAMPLED, &readbacks);
            *rendered = frame_number;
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
        let mut missed = glass::spread_regions(&panes, view.history.since(rendered, full));
        let output = TargetDraw::new(&self.gpu, view, index, readbacks)?;
        let tone = view.tone.map(|tone| {
            let texture = self.textures.get_mut(tone);
            texture.last_used = self.serial;
            texture.view
        });
        if view.transform == Transform::Normal && spin.is_none() && tone.is_none() {
            view.canvas_stale = view.canvas.is_some();
            Draw::new(self, logical, view.blur.as_mut()).record(
                items,
                output,
                missed.regions(),
                clear,
            );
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
                glass::spread_regions(&panes, changed)
            };
            let map = |rect| map_rect(view.transform, rect, (logical.0 as i32, logical.1 as i32));
            missed.map(map);
            let turn = Turn {
                transform: view.transform,
                tone,
                regions: missed.regions(),
                size: view.size,
            };
            let mut draw = Draw::new(self, logical, view.blur.as_mut());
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
    ) -> Result<(), Error> {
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
            return Ok(());
        }
        if self.grain.is_none() && glass().any(|glass| glass.material != Material::Rina) {
            self.prepare_grain()?;
        }
        let size = view.logical();
        let format = view.format.vk;
        let blur = view.blur.get_or_insert_default();
        let mut retired = Vec::new();
        blur.prepare(&self.gpu, size, format, items, self.serial, &mut retired)?;
        let frosting = glass()
            .filter(|glass| glass.wallpaper)
            .fold(wallpaper.frosting, |frosting, glass| {
                frosting.with(glass.material, glass.frost)
            });
        if blur
            .frosted
            .follow(&self.gpu, frosting, size, format, &mut retired)?
        {
            blur.frosted.stale = true;
        }
        let serial = self.serial;
        self.retired_levels
            .extend(retired.into_iter().map(|level| (serial, level)));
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
        Ok(())
    }
}
