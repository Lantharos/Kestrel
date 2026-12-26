use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::{Backend, Placement};
use crate::capture::Source;
use crate::output::Output;
use crate::rect::{Area, Rect};
use crate::render::texture::DmabufParams;
use crate::scene::Element;
use crate::state::State;
use crate::surface::{Attached, BufferData};

const MOST_LIFTED: usize = 4;

#[derive(Clone, PartialEq)]
pub(crate) struct Lifted {
    pub(crate) surface: ObjectId,
    pub(crate) rect: Rect,
    pub(crate) buffer: u64,
}

struct Candidate<'a> {
    lifted: Lifted,
    params: &'a DmabufParams,
    source: [f64; 4],
    destination: Rect,
}

fn plain(element: &Element) -> bool {
    element.motion.opacity >= 1.0
        && element.dim == 0.0
        && element.glass.is_none()
        && element.edge.is_none()
        && element.shown() == Area::of(element.rect)
        && element.look.is_none_or(|look| {
            !look.rounded() && !(element.shadow && look.shadow) && look.see_through.is_none()
        })
}

fn physical(output: &Output, rect: Rect) -> Rect {
    let scale = output.scale;
    let place = |value: i32, origin: i32| (f64::from(value - origin) * scale).round() as i32;
    let x0 = place(rect.x0, output.origin.0);
    let y0 = place(rect.y0, output.origin.1);
    let x1 = place(rect.x1, output.origin.0);
    let y1 = place(rect.y1, output.origin.1);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

impl State {
    pub(crate) fn free_on(&self, output: &Output) -> Vec<&Element> {
        let bounds = output.rect();
        if output.info.overlay_formats.is_empty()
            || self.zoom().is_some()
            || output.transform != Transform::Normal
            || self.turning() == Some(output.key())
            || self.captures.watch(&Source::Output(output.key()))
        {
            return Vec::new();
        }
        let glass_reach: Vec<Rect> = self
            .scene
            .elements
            .iter()
            .filter_map(|element| {
                let glass = element.glass.as_ref().filter(|glass| !glass.wallpaper)?;
                let reach = glass.material.reach(self.glass_choice.rina_frost);
                Some(element.bounds().grow(reach))
            })
            .collect();
        let mut above: Vec<Rect> = Vec::new();
        let mut free = Vec::new();
        for element in self.scene.elements.iter().rev() {
            let element_bounds = element.bounds();
            if element_bounds.intersect(bounds).is_empty() {
                continue;
            }
            let alone = element.rect.intersect(bounds) == element.rect
                && plain(element)
                && !above
                    .iter()
                    .chain(&glass_reach)
                    .any(|rect| !rect.intersect(element_bounds).is_empty());
            above.push(element_bounds);
            if alone {
                free.push(element);
                if free.len() == MOST_LIFTED {
                    break;
                }
            }
        }
        free.reverse();
        free
    }

    fn candidates(&self, output: &Output) -> Vec<Candidate<'_>> {
        if self.color.drawn_by_shader(output.key()) {
            return Vec::new();
        }
        self.free_on(output)
            .into_iter()
            .filter_map(|element| self.candidate(output, element))
            .collect()
    }

    fn candidate<'a>(&'a self, output: &Output, element: &Element) -> Option<Candidate<'a>> {
        let surface = self.surfaces.get(&element.surface)?;
        let (Some(content), Some(Attached::Dmabuf { buffer, .. })) =
            (surface.content, &surface.attached)
        else {
            return None;
        };
        if !self.renderer.textures.lies_upright(content.texture) {
            return None;
        }
        let Some(BufferData::Dmabuf(dmabuf)) = buffer.data::<BufferData>() else {
            return None;
        };
        let (width, height) = (
            f64::from(content.buffer_size.0),
            f64::from(content.buffer_size.1),
        );
        let [x, y, w, h] = element.source.map(f64::from);
        let destination = physical(output, element.rect);
        (!destination.is_empty()).then(|| Candidate {
            lifted: Lifted {
                surface: element.surface.clone(),
                rect: element.rect,
                buffer: content.texture.raw(),
            },
            params: &dmabuf.params,
            source: [x * width, y * height, w * width, h * height],
            destination,
        })
    }

    pub(in crate::scene) fn lift(
        &mut self,
        backend: &mut Backend,
        index: usize,
    ) -> Result<bool, Error> {
        if !matches!(backend, Backend::Native(_)) {
            return Ok(true);
        }
        let output = &self.outputs[index];
        let key = output.key();
        let candidates = if self.visuals.above(key) {
            vec![]
        } else {
            self.candidates(output)
        };
        let placements: Vec<Placement> = candidates
            .iter()
            .map(|candidate| Placement {
                key: candidate.lifted.buffer,
                params: candidate.params,
                source: candidate.source,
                destination: candidate.destination,
            })
            .collect();
        let placed = backend.place(key, &placements);
        let lifted: Vec<Lifted> = candidates
            .into_iter()
            .zip(placed.accepted)
            .filter(|(_, accepted)| *accepted)
            .map(|(candidate, _)| candidate.lifted)
            .collect();
        for buffer in placed.dropped {
            self.left_screen(key, buffer);
        }
        for entry in &lifted {
            if !self.scanned.contains(&(key, entry.buffer)) {
                self.scanned.push((key, entry.buffer));
            }
        }
        let output = &mut self.outputs[index];
        let kept: Vec<Rect> = lifted
            .iter()
            .filter(|entry| {
                output
                    .lifted
                    .iter()
                    .any(|old| old.surface == entry.surface && old.rect == entry.rect)
            })
            .map(|entry| entry.rect)
            .collect();
        let moved: Vec<Rect> = output
            .lifted
            .iter()
            .chain(&lifted)
            .map(|entry| entry.rect)
            .filter(|rect| !kept.contains(rect))
            .collect();
        output
            .damage
            .retain(|damage| !kept.iter().any(|rect| rect.intersect(*damage) == *damage));
        output.damage.extend(moved);
        output.lifted = lifted;
        if output.damage.is_empty() && !output.recolored {
            if backend.flip_planes(key) {
                self.queue_presentation(index, crate::health::FramePath::Overlay);
            }
            return Ok(false);
        }
        Ok(true)
    }

    pub(in crate::scene) fn lifted_on(&self, output: &Output, surface: &ObjectId) -> bool {
        output.lifted.iter().any(|entry| &entry.surface == surface)
    }
}
