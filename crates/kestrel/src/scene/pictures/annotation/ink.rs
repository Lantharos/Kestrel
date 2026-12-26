use super::FADE;
use super::{Element, Error, Motion, ObjectId, Rect, State, TextureId, Window, strip};
use crate::gpu::unless_lost;
use std::time::Instant;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
use wayland_server::Resource;

#[derive(Default)]
pub(super) struct Ink {
    worker: Option<Worker>,
    layers: [Layer; 4],
}
#[derive(Default)]
struct Layer {
    pending: Option<Job>,
    placed: bool,
    above: bool,
    image: Option<(ObjectId, TextureId, Rect, std::time::Instant)>,
    generation: u64,
}

struct Worker {
    signal: UnixStream,
    send: mpsc::Sender<Job>,
    done: mpsc::Receiver<(Job, Option<Picture>)>,
    busy: bool,
}

struct Picture {
    rect: Rect,
    pixels: Vec<u8>,
    size: (u32, u32),
}
struct Job {
    accent: Option<[u8; 3]>,
    layer: usize,
    generation: u64,
    id: ObjectId,
    kind: String,
    points: Vec<i32>,
    text: String,
    font: String,
}

impl Ink {
    pub(super) fn forget_pictures(&mut self) {
        for layer in &mut self.layers {
            layer.image = None;
        }
    }
}

impl Job {
    fn render(&self) -> Option<Picture> {
        if matches!(
            self.kind.as_str(),
            "label" | "say" | "caption" | "inside" | "above"
        ) {
            let label = strip::message(&self.font, &self.text, self.accent);
            let x = self.points.first().copied().unwrap_or(0);
            let y = self.points.get(1).copied().unwrap_or(0);
            return Some(Picture {
                rect: Rect::new(x, y, label.width as i32 / 2, strip::HEIGHT as i32 / 2),
                pixels: label.pixels,
                size: (label.width, strip::HEIGHT),
            });
        }
        let mut points = self
            .points
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| (p[0] as f32, p[1] as f32));
        let (x, y) = points.next()?;
        let (a, b) = points.next()?;
        let mut path = PathBuilder::new();
        if self.kind == "circle" {
            path.push_oval(tiny_skia::Rect::from_xywh(
                x.min(a),
                y.min(b),
                (a - x).abs(),
                (b - y).abs(),
            )?);
        } else {
            path.move_to(x, y);
            path.line_to(a, b);
            if self.kind == "arrow" {
                let angle = (b - y).atan2(a - x);
                let length = ((a - x).hypot(b - y) * 0.4).min(16.);
                for turn in [-0.55, 0.55] {
                    path.move_to(a, b);
                    path.line_to(
                        a - length * (angle + turn).cos(),
                        b - length * (angle + turn).sin(),
                    );
                }
            } else {
                for (x, y) in points {
                    path.line_to(x, y)
                }
            }
        }
        let path = path.finish()?;
        let bounds = path.bounds();
        let rect = Rect::new(
            bounds.left().floor() as i32 - 5,
            bounds.top().floor() as i32 - 5,
            bounds.width().ceil() as i32 + 11,
            bounds.height().ceil() as i32 + 11,
        );
        let scale = (1536. / rect.width().max(rect.height()) as f32).min(2.);
        let size = (
            (rect.width() as f32 * scale).ceil() as u32,
            (rect.height() as f32 * scale).ceil() as u32,
        );
        let mut image = Pixmap::new(size.0, size.1)?;
        let transform = Transform::from_row(
            scale,
            0.,
            0.,
            scale,
            -(rect.x0 as f32) * scale,
            -(rect.y0 as f32) * scale,
        );
        let [r, g, b] = self.accent.unwrap_or([76, 101, 255]);
        for (width, color) in [(6., [255, 255, 255, 220]), (3.5, [r, g, b, 255])] {
            let mut paint = Paint::default();
            paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
            let stroke = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            image.stroke_path(&path, &paint, &stroke, transform, None);
        }
        for pixel in image.data_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some(Picture {
            rect,
            pixels: image.take(),
            size,
        })
    }
}

impl State {
    pub(super) fn clear_ink(&mut self) {
        for index in 0..4 {
            self.clear_layer(index)
        }
    }

    pub(super) fn clear_layer(&mut self, index: usize) {
        let ink = &mut self.annotation.ink.layers[index];
        ink.generation = ink.generation.wrapping_add(1);
        ink.pending = None;
        if let Some((_, texture, ..)) = ink.image.take() {
            self.renderer.textures.remove(texture);
            self.damaged = true;
        }
    }

    pub(crate) fn draw_for_agent(
        &mut self,
        id: &ObjectId,
        kind: String,
        points: Vec<i32>,
        text: String,
    ) {
        let Some(frame) = self.capture_bounds(id) else {
            return;
        };
        if points.len() > 512
            || !points.len().is_multiple_of(2)
            || text.len() > 240
            || text.chars().any(char::is_control)
            || points.as_chunks::<2>().0.iter().any(|p| {
                !(0..frame.width()).contains(&p[0]) || !(0..frame.height()).contains(&p[1])
            })
        {
            return;
        }
        let layer = match kind.as_str() {
            "say" => 1,
            "inside" | "above" => 3,
            _ => 0,
        };
        self.queue_ink(id, layer, kind, points, text);
    }

    pub(crate) fn caption(&mut self, manager: ObjectId, text: String, at: Option<(i32, i32)>) {
        if text.is_empty() {
            self.clear_layer(2);
            return;
        }
        if text.len() <= 240 && !text.chars().any(char::is_control) {
            self.queue_ink(
                &manager,
                2,
                "caption".into(),
                at.map_or_else(Vec::new, |(x, y)| vec![x, y]),
                format!("Tandem · {text}"),
            );
        }
    }

    fn queue_ink(
        &mut self,
        id: &ObjectId,
        layer: usize,
        kind: String,
        points: Vec<i32>,
        text: String,
    ) {
        if layer == 0 {
            self.annotation.mark = None;
        }
        let ink = &mut self.annotation.ink.layers[layer];
        ink.generation = ink.generation.wrapping_add(1);
        ink.pending = Some(Job {
            accent: self.annotation.accent,
            layer,
            generation: ink.generation,
            id: id.clone(),
            kind,
            points,
            text,
            font: self.settings.desktop().font_name,
        });
        self.damaged = true;
    }

    pub(super) fn extend_stroke(&mut self, id: &ObjectId, frame: Rect) {
        let (x, y) = self.seat.position;
        let point = [
            (x as i32 - frame.x0).clamp(0, frame.width() - 1),
            (y as i32 - frame.y0).clamp(0, frame.height() - 1),
        ];
        let stroke = &mut self.annotation.stroke;
        if stroke.ends_with(&point) {
            return;
        }
        if stroke.len() >= 512 {
            let mut i = 0;
            stroke.retain(|_| {
                i += 1;
                (i - 1) % 4 < 2
            });
        }
        stroke.extend(point);
        self.draw_for_agent(
            id,
            "stroke".into(),
            self.annotation.stroke.clone(),
            String::new(),
        );
    }

    pub(super) fn finish_stroke(&mut self, id: &ObjectId) {
        let points = std::mem::take(&mut self.annotation.stroke);
        if !self.lock.locked
            && let Some(w) = self.windows.window(id)
        {
            for control in w.listing.controls.all() {
                if control.version() >= 13 && self.annotation.owner(&control.id()) {
                    control.sketch(points.iter().flat_map(|n| n.to_ne_bytes()).collect());
                }
            }
        }
    }

    pub(super) fn prepare_ink(&mut self) -> Result<(), Error> {
        let ink = &mut self.annotation.ink;
        if ink.layers.iter().all(|l| l.pending.is_none()) {
            return Ok(());
        }
        if ink.worker.is_none() {
            let (signal, mut wake) = UnixStream::pair()?;
            let (send, jobs) = mpsc::channel::<Job>();
            let (reply, done) = mpsc::channel();
            self.poller.watch(&signal, crate::poller::TANDEM_INK)?;
            thread::Builder::new()
                .name("tandem-ink".into())
                .spawn(move || {
                    while let Ok(job) = jobs.recv() {
                        let picture = job.render();
                        if reply.send((job, picture)).is_err() || wake.write_all(&[1]).is_err() {
                            break;
                        }
                    }
                })?;
            ink.worker = Some(Worker {
                signal,
                send,
                done,
                busy: false,
            });
        }
        if let Some(worker) = &mut ink.worker
            && !worker.busy
            && let Some(job) = ink.layers.iter_mut().rev().find_map(|l| l.pending.take())
        {
            worker
                .send
                .send(job)
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
            worker.busy = true;
        }
        Ok(())
    }

    pub(crate) fn ink_ready(&mut self) -> Result<(), Error> {
        let Some(mut worker) = self.annotation.ink.worker.take() else {
            return Ok(());
        };
        worker.signal.read_exact(&mut [0])?;
        worker.busy = false;
        let (job, picture) = worker.done.recv()?;
        self.annotation.ink.worker = Some(worker);
        if job.generation == self.annotation.ink.layers[job.layer].generation
            && let Some(picture) = picture
        {
            let texture =
                match unless_lost(self.renderer.create_picture(picture.size, &picture.pixels))? {
                    Ok(texture) => texture,
                    Err(error) => {
                        eprintln!("kestrel: a drawing can't be shown: {error}");
                        return self.prepare_ink();
                    }
                };
            self.clear_layer(job.layer);
            self.agent_activity();
            let lifetime = if job.layer == 0 { 15 } else { 8 };
            let layer = &mut self.annotation.ink.layers[job.layer];
            layer.placed = !job.points.is_empty();
            layer.above = job.kind == "above";
            layer.image = Some((
                job.id,
                texture,
                picture.rect,
                std::time::Instant::now() + std::time::Duration::from_secs(lifetime),
            ));
            self.damaged = true;
        }
        self.prepare_ink()
    }

    pub(super) fn draw_ink(
        &self,
        window: &Window,
        frame: Rect,
        motion: Motion,
        elements: &mut Vec<Element>,
    ) {
        for index in [0, 1, 3] {
            self.draw_layer(index, Some(&window.surface), frame, motion, elements);
        }
    }
    pub(super) fn step_ink(&mut self, now: Instant, animate: bool) -> (bool, Option<Instant>) {
        let mut fading = false;
        let mut deadline: Option<Instant> = None;
        for index in 0..self.annotation.ink.layers.len() {
            let Some((owner, _, _, end)) = &self.annotation.ink.layers[index].image else {
                continue;
            };
            if *end <= now {
                self.clear_layer(index);
                continue;
            }
            let mut next = *end;
            if animate && (index == 2 || self.windows.window(owner).is_some_and(Window::visible)) {
                if now < *end - FADE {
                    next = *end - FADE;
                } else {
                    fading = true;
                }
            }
            deadline = Some(deadline.map_or(next, |d| d.min(next)));
        }
        (fading, deadline)
    }

    pub(super) fn draw_layer(
        &self,
        index: usize,
        owner: Option<&ObjectId>,
        frame: Rect,
        mut motion: Motion,
        elements: &mut Vec<Element>,
    ) {
        let layer = &self.annotation.ink.layers[index];
        let Some((id, texture, rect, until)) = &layer.image else {
            return;
        };
        if owner.is_some_and(|w| w != id) || (index == 2 && !self.annotation.owner(id)) {
            return;
        }
        if self.animate_annotations() {
            motion.opacity *= (until
                .saturating_duration_since(Instant::now())
                .as_secs_f32()
                / FADE.as_secs_f32())
            .min(1.);
        }
        let mut rect = *rect;
        let mut frame = frame;
        if index == 1 {
            let point = self
                .annotation
                .pointer
                .position
                .filter(|_| self.remote.agent.target.as_ref() == Some(id));
            let (x, y) = point.map_or((16, frame.height() - rect.height() - 16), |(x, y)| {
                (x as i32 + 16, y as i32 + 20)
            });
            rect = rect.translate(x, y);
        } else if layer.above {
            let (_, work) = self.output_rects_for(frame);
            let space =
                if self.seat.borrowed.as_ref() == Some(id) || self.protected_menu() == Some(id) {
                    strip::HEIGHT as i32 / 2 + 12
                } else {
                    4
                };
            let top = frame.y0 - rect.height() - space;
            let y = if top >= work.y0 {
                top
            } else {
                frame.y0 + space + 8
            };
            rect = rect.translate(
                frame.x0 - work.x0 + (frame.width() - rect.width()) / 2,
                y - work.y0,
            );
            frame = work;
        } else if index == 3 && !layer.placed {
            rect = rect.translate(
                (frame.width() - rect.width()) / 2,
                frame.height() - rect.height() - 16,
            );
        } else if index == 2 && layer.placed {
            if let Some(output) = self
                .outputs
                .iter()
                .find(|o| o.rect().contains(rect.x0.into(), rect.y0.into()))
            {
                frame = output.rect();
            }
            rect = rect.translate(-frame.x0, -frame.y0);
        } else if index == 2 {
            rect = rect.translate(
                (frame.width() - rect.width()) / 2,
                frame.height() - rect.height() - 88,
            );
        }
        let width = rect.width().min(frame.width());
        let height = rect.height().min(frame.height());
        let rect = Rect::new(
            frame.x0 + rect.x0.clamp(0, frame.width() - width),
            frame.y0 + rect.y0.clamp(0, frame.height() - height),
            width,
            height,
        );
        elements.push(Element {
            board: false,
            surface: ObjectId::null(),
            window: None,
            rect,
            texture: *texture,
            source: [0., 0., 1., 1.],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: None,
            shadow: false,
            motion,
            copy: None,
            lane: None,
            edge: None,
            piece: 0,
            shaped: None,
            dim: 0.,
        });
    }
}
