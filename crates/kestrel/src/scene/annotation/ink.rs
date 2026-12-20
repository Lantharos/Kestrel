use super::{Element, Error, Motion, ObjectId, Rect, State, TextureId, Window, strip};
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
    pending: Option<Job>,
    image: Option<(ObjectId, TextureId, Rect, bool)>,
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
    generation: u64,
    id: ObjectId,
    kind: String,
    points: Vec<i32>,
    text: String,
    font: String,
}

impl Job {
    fn render(&self) -> Option<Picture> {
        if matches!(self.kind.as_str(), "label" | "say") {
            let label = strip::message(&self.font, &self.text);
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
        for (width, color) in [(6., [255, 255, 255, 220]), (3.5, [255, 101, 76, 255])] {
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
        Some(Picture {
            rect,
            pixels: image.take(),
            size,
        })
    }
}

impl State {
    pub(super) fn clear_ink(&mut self) {
        let ink = &mut self.annotation.ink;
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
        self.annotation.mark = None;
        let ink = &mut self.annotation.ink;
        ink.generation = ink.generation.wrapping_add(1);
        ink.pending = Some(Job {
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
        if ink.pending.is_none() {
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
            && let Some(job) = ink.pending.take()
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
        let Some(worker) = &mut self.annotation.ink.worker else {
            return Ok(());
        };
        worker.signal.read_exact(&mut [0])?;
        worker.busy = false;
        let (job, picture) = worker.done.recv()?;
        if job.generation == self.annotation.ink.generation
            && let Some(picture) = picture
        {
            let texture =
                self.annotation_texture(picture.size.0, picture.size.1, &picture.pixels)?;
            self.clear_ink();
            self.annotation.ink.image = Some((job.id, texture, picture.rect, job.kind == "say"));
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
        let Some((id, texture, rect, follow)) = &self.annotation.ink.image else {
            return;
        };
        if id != &window.surface {
            return;
        }
        let mut rect = *rect;
        if *follow {
            if self.remote.agent.target.as_ref() != Some(id) {
                return;
            }
            let Some((x, y)) = self.annotation.pointer.position else {
                return;
            };
            rect = rect.translate(x as i32 + 16, y as i32 + 20);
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
            piece: 0,
            shaped: None,
            dim: 0.,
        });
    }
}
