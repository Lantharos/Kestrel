use super::{Canvas, ObjectId, Rect};

#[derive(Clone, Copy, Default)]
pub(super) struct View {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

fn center(r: Rect) -> (f32, f32) {
    (
        r.x0 as f32 + r.width() as f32 / 2.,
        r.y0 as f32 + r.height() as f32 / 2.,
    )
}

impl View {
    pub(super) fn fit(screen: Rect, bounds: Rect, limit: f32) -> Self {
        let scale = ((screen.width() - 80) as f32 / bounds.width() as f32)
            .min((screen.height() - 104) as f32 / bounds.height() as f32)
            .clamp(0.08, limit);
        let (x, y) = center(screen);
        let (cx, cy) = center(bounds);
        Self {
            x: x - cx * scale,
            y: y - cy * scale - 12.,
            scale,
        }
    }

    pub(super) fn zoom(&mut self, point: (f64, f64), factor: f32) {
        let scale = (self.scale * factor).clamp(0.08, 4.);
        let ratio = scale / self.scale;
        self.x += (point.0 as f32 - self.x) * (1. - ratio);
        self.y += (point.1 as f32 - self.y) * (1. - ratio);
        self.scale = scale;
    }
}

impl Canvas {
    pub(super) fn neighbor(&self, dx: f32, dy: f32) -> Option<ObjectId> {
        let id = self.entered.as_ref()?;
        let (x, y) = center(*self.boxes.get(id)?);
        self.boxes
            .iter()
            .filter_map(|(other, r)| {
                let (cx, cy) = center(*r);
                let along = (cx - x) * dx + (cy - y) * dy;
                let side = ((cx - x) * dy - (cy - y) * dx).abs();
                (along > 0. && side <= along * 1.732).then_some((along + side * 2., other))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id.clone())
    }
}

impl Canvas {
    pub(super) fn advance(&mut self, animations: crate::settings::Animations) {
        use crate::motion::curve;
        if std::mem::take(&mut self.animate) && animations == crate::settings::Animations::Full {
            self.glide = Some((std::time::Instant::now(), self.shown_view));
        }
        let Some((start, from)) = self.glide else {
            self.shown_view = self.view;
            return;
        };
        let progress = curve::fade(start.elapsed().as_secs_f32(), curve::STANDARD);
        if curve::settled(progress) {
            self.glide = None;
            self.shown_view = self.view;
            return;
        }
        let mix = |a: f32, b: f32| a + (b - a) * progress;
        let scale = from.scale * (self.view.scale / from.scale).powf(progress);
        let axis = |center: f32, a: f32, b: f32| {
            center - mix((center - a) / from.scale, (center - b) / self.view.scale) * scale
        };
        let (cx, cy) = center(self.viewport);
        self.shown_view = View {
            x: axis(cx, from.x, self.view.x),
            y: axis(cy, from.y, self.view.y),
            scale,
        };
    }
}

impl Canvas {
    pub(super) fn move_window(&mut self, id: &ObjectId, target: Rect) {
        self.boxes.insert(id.clone(), target);
        let mut pushed = vec![id.clone()];
        let mut remaining = self.boxes.len() * self.boxes.len();
        while let Some(pusher) = pushed.pop() {
            let anchor = self.boxes[&pusher];
            for (key, r) in &mut self.boxes {
                if key == id || *key == pusher || anchor.inset(-16).intersect(*r).is_empty() {
                    continue;
                }
                if remaining == 0 {
                    return;
                }
                remaining -= 1;
                let options = [
                    (anchor.x0 - 16 - r.x1, 0),
                    (anchor.x1 + 16 - r.x0, 0),
                    (0, anchor.y0 - 16 - r.y1),
                    (0, anchor.y1 + 16 - r.y0),
                ];
                let (dx, dy) = options
                    .into_iter()
                    .min_by_key(|(x, y)| x.abs() + y.abs())
                    .unwrap();
                *r = r.translate(dx, dy);
                pushed.push(key.clone());
            }
        }
    }
}
