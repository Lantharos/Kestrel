use std::os::fd::OwnedFd;

use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::gpu::Gpu;
use crate::output::map_rect;
use crate::rect::Rect;
use crate::render::blur::{BlurImages, Level};
use crate::render::draw::{Draw, TargetDraw, Turn};
use crate::render::output::View;
use crate::render::readback::Target;
use crate::render::{
    CANVAS, DrawItem, Drawn, FRAMES_IN_FLIGHT, Material, Pass, Presentation, Renderer, glass,
};

impl Renderer {
    pub(crate) fn render(&mut self, id: u32, pass: &Pass) -> Result<bool, Error> {
        self.flush_copies();
        let readbacks = self.readbacks.targets(pass.readbacks, self.serial);
        let mut view = self.views.remove(&id).expect("outputs keep their view");
        let result = self.render_view(id, &mut view, pass, readbacks);
        self.views.insert(id, view);
        result
    }

    fn render_view(
        &mut self,
        id: u32,
        view: &mut View,
        pass: &Pass,
        readbacks: Vec<Target>,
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
        ready_glass(&self.gpu, view, items, logical)?;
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
        glass::spread_damage(items, &mut damage, full);
        let changed = damage
            .iter()
            .fold(Rect::default(), |all, rect| all.union(*rect));
        let frame_number = view.history.record(changed);
        let index =
            view.free_target(&self.gpu, &mut self.next_target, id, &mut self.new_targets)?;
        let missed = if view.recolor {
            full
        } else {
            glass::spread_region(
                items,
                view.history.since(view.targets[index].rendered, full),
                full,
            )
        };
        let target = &view.targets[index];
        let output = TargetDraw {
            image: target.image,
            view: target.view,
            fresh: target.rendered.is_none(),
            readbacks,
        };
        let tone = view.tone.map(|tone| {
            let texture = self.textures.get_mut(tone);
            texture.last_used = self.serial;
            texture.view
        });
        if view.transform == Transform::Normal && spin.is_none() && tone.is_none() {
            view.canvas_stale = view.canvas.is_some();
            Draw::new(self, logical, view.blur.as_mut()).record(items, output, missed, clear);
        } else {
            if view.canvas.is_none() {
                view.canvas = Some(Level::new(&self.gpu, logical, view.format.vk, CANVAS)?);
                view.canvas_stale = true;
            }
            let fresh = std::mem::take(&mut view.canvas_stale);
            let canvas = view.canvas.as_ref().expect("the canvas was just made");
            let region = if fresh || spin.is_some() {
                full
            } else {
                glass::spread_region(items, changed, full)
            };
            let turn = Turn {
                transform: view.transform,
                tone,
                region: map_rect(view.transform, missed, (logical.0 as i32, logical.1 as i32)),
                size: view.size,
            };
            let mut draw = Draw::new(self, logical, view.blur.as_mut());
            if !region.is_empty() {
                draw.record_canvas(items, canvas, fresh, region, clear);
            }
            match spin {
                Some(spin) => draw.spin(canvas, output, turn, spin),
                None => draw.turn(canvas, output, turn),
            }
            damage = if view.recolor {
                vec![map_rect(
                    view.transform,
                    full,
                    (logical.0 as i32, logical.1 as i32),
                )]
            } else {
                damage
                    .iter()
                    .map(|rect| {
                        map_rect(view.transform, *rect, (logical.0 as i32, logical.1 as i32))
                    })
                    .collect()
            };
        }
        if view.recolor && view.transform == Transform::Normal && tone.is_none() {
            damage = vec![full];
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
        self.begun = false;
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

pub(super) fn ready_glass(
    gpu: &Gpu,
    view: &mut View,
    items: &[DrawItem],
    size: (u32, u32),
) -> Result<(), Error> {
    let materials = || {
        items
            .iter()
            .filter_map(|item| Some(item.glass.as_ref()?.material))
    };
    if materials().next().is_none() {
        return Ok(());
    }
    let blur = match &mut view.blur {
        Some(blur) => blur,
        None => view
            .blur
            .insert(BlurImages::new(gpu, size, view.format.vk)?),
    };
    if materials().any(|material| material == Material::Rina) {
        blur.add_backdrop(gpu, size, view.format.vk)?;
    }
    Ok(())
}
