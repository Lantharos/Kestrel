use crate::{
    Error,
    gpu::unless_lost,
    rect::Area,
    render::{DrawItem, Renderer, SeeThroughDraw, ShadowDraw, Shape, TextureId},
    scene::Element,
    state::State,
};

#[derive(PartialEq)]
struct Piece {
    texture: TextureId,
    destination: Area,
    source: [f32; 4],
    opacity: f32,
    dim: f32,
    shape: Option<Shape>,
    shadow: Option<ShadowDraw>,
    see_through: Option<SeeThroughDraw>,
}
impl From<&DrawItem> for Piece {
    fn from(item: &DrawItem) -> Self {
        Self {
            texture: item.texture,
            destination: item.destination,
            source: item.source,
            opacity: item.opacity,
            dim: item.dim,
            shape: item.shape,
            shadow: item.shadow,
            see_through: item.see_through,
        }
    }
}

fn shift(parts: &mut [DrawItem], x: f32, y: f32) {
    for part in parts {
        part.destination = part.destination.translate(x, y);
        if let Some(shape) = &mut part.shape {
            shape.area = shape.area.translate(x, y);
        }
        if let Some(shadow) = &mut part.shadow {
            shadow.frame = shadow.frame.translate(x, y);
        }
    }
}

struct Stage {
    texture: TextureId,
    program: u64,
    data: std::sync::Arc<[f32]>,
}

struct Picture {
    stages: Vec<Stage>,
    display: u32,
    window: Option<String>,
    texture: TextureId,
    parts: Vec<Piece>,
    dirty: bool,
    shown: bool,
}

impl Picture {
    fn shade(
        &mut self,
        renderer: &mut Renderer,
        size: (u32, u32),
        effect: &mut crate::render::Effect,
        mut changed: bool,
    ) -> Result<TextureId, Error> {
        let mut source = self.texture;
        for old in self
            .stages
            .drain(effect.passes.len().min(self.stages.len())..)
        {
            renderer.textures.remove(old.texture);
        }
        let local = Area {
            x: 0.,
            y: 0.,
            width: size.0 as f32,
            height: size.1 as f32,
        };
        for (i, (_, mut pass)) in effect.passes.drain(..).enumerate() {
            let cached = self.stages.get_mut(i);
            if !changed
                && let Some(stage) = cached.as_ref()
                && stage.program == pass.program
                && stage.data == pass.data
            {
                source = stage.texture;
                continue;
            }
            changed = true;
            if let (Some((_, rect)), Some((_, target))) = (effect.frame, &mut pass.frame) {
                *target = rect;
            }
            let (program, data) = (pass.program, pass.data.clone());
            let mut item = DrawItem::plain(source, local, [0., 0., 1., 1.]);
            item.effect = Some(pass);
            let items = std::slice::from_mut(&mut item);
            renderer.stage_lenses(items)?;
            let drawn = match cached {
                Some(stage) => renderer
                    .redraw_snapshot(items, size, &mut stage.texture)
                    .map(|()| stage.texture),
                None => renderer.snapshot(items, size),
            };
            let Ok(texture) = unless_lost(drawn)? else {
                self.dirty = true;
                break;
            };
            source = texture;
            let stage = Stage {
                texture,
                program,
                data,
            };
            match self.stages.get_mut(i) {
                Some(known) => *known = stage,
                None => self.stages.push(stage),
            }
        }
        Ok(source)
    }
}

#[derive(Default)]
pub(crate) struct Windows(Vec<Picture>);

impl State {
    pub(crate) fn changed_windows(&mut self, elements: &[Element]) {
        if self.visuals.windows.is_empty() {
            return;
        }
        for element in elements {
            if element.window.is_none()
                || !self
                    .surfaces
                    .get(&element.surface)
                    .is_some_and(|s| !s.damage.is_empty())
            {
                continue;
            }
            for picture in &mut self.visuals.windows.0 {
                if picture
                    .parts
                    .iter()
                    .any(|part| part.texture == element.texture)
                {
                    picture.dirty = true;
                }
            }
        }
    }
}

impl Windows {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn compose(
        &mut self,
        renderer: &mut Renderer,
        display: u32,
        items: &mut Vec<DrawItem>,
    ) -> Result<(), Error> {
        let mut start = 0;
        while start < items.len() {
            let first = &items[start];
            if first.window.is_none()
                && !first.effect.as_ref().is_some_and(|e| e.progress.is_some())
            {
                start += 1;
                continue;
            }
            let mut end = start + 1;
            while first.window.is_some()
                && items
                    .get(end)
                    .is_some_and(|item| item.window == first.window)
            {
                end += 1;
            }
            let Some(mut effect) = items[start..end]
                .iter_mut()
                .rev()
                .find_map(|item| item.effect.take())
            else {
                start = end;
                continue;
            };
            let parts = &mut items[start..end];
            let bounds = parts
                .iter()
                .map(DrawItem::bounds)
                .reduce(crate::rect::Rect::union)
                .expect("one or more pieces");
            let area = Area::of(bounds);
            let frame = parts
                .iter()
                .find_map(|item| item.shape.map(|shape| shape.area))
                .unwrap_or(area);
            if let Some((_, coordinates)) = &mut effect.frame {
                *coordinates = [
                    (frame.x - area.x) / area.width,
                    (frame.y - area.y) / area.height,
                    frame.width / area.width,
                    frame.height / area.height,
                ];
            }
            let size = (bounds.width() as u32, bounds.height() as u32);
            if size.0 == 0 || size.1 == 0 || size.0.saturating_mul(size.1) > 33554432 {
                start = end;
                continue;
            }
            let window = parts[0].window.clone();
            for part in parts.iter_mut() {
                part.effect = None;
            }
            shift(parts, -area.x, -area.y);
            let known = self.0.iter().position(|picture| {
                !picture.shown
                    && display == picture.display
                    && window == picture.window
                    && (window.is_some() || picture.parts[0].texture == parts[0].texture)
            });
            let stale = known.is_none_or(|index| {
                let picture = &self.0[index];
                picture.dirty
                    || picture.parts.len() != parts.len()
                    || picture
                        .parts
                        .iter()
                        .zip(parts.iter())
                        .any(|(known, part)| *known != Piece::from(part))
            });
            let drawn = match known {
                Some(index) if stale => renderer
                    .redraw_snapshot(parts, size, &mut self.0[index].texture)
                    .map(|()| index),
                Some(index) => Ok(index),
                None => renderer.snapshot(parts, size).map(|texture| {
                    self.0.push(Picture {
                        stages: Vec::new(),
                        display,
                        window,
                        texture,
                        parts: Vec::new(),
                        dirty: false,
                        shown: false,
                    });
                    self.0.len() - 1
                }),
            };
            let Ok(index) = unless_lost(drawn)? else {
                shift(parts, area.x, area.y);
                start = end;
                continue;
            };
            let picture = &mut self.0[index];
            picture.shown = true;
            if stale {
                picture.parts.clear();
                picture.parts.extend(parts.iter().map(Piece::from));
                picture.dirty = false;
            }
            let glass = parts.iter_mut().find_map(|item| item.glass.take());
            let texture = picture.shade(renderer, size, &mut effect, stale)?;
            let mut group = DrawItem::plain(texture, area, [0., 0., 1., 1.]);
            group.effect = Some(effect);
            group.glass = glass;
            items.splice(start..end, [group]);
            start += 1;
        }
        self.0.retain_mut(|picture| {
            if picture.display != display {
                return true;
            }
            let shown = std::mem::take(&mut picture.shown);
            if !shown {
                renderer.textures.remove(picture.texture);
                for stage in &picture.stages {
                    renderer.textures.remove(stage.texture);
                }
            }
            shown
        });
        Ok(())
    }

    pub(crate) fn drop_display(&mut self, renderer: &mut Renderer, display: u32) {
        self.0.retain(|picture| {
            if picture.display != display {
                return true;
            }
            renderer.textures.remove(picture.texture);
            for stage in &picture.stages {
                renderer.textures.remove(stage.texture);
            }
            false
        });
    }
}
