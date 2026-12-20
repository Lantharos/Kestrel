use super::{Canvas, ObjectId, Rect, State};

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
    fn fit(screen: Rect, bounds: Rect, limit: f32) -> Self {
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
    pub(super) fn sync(&mut self, state: &State, screen: Rect) {
        let resized = self.viewport != screen;
        self.viewport = screen;
        let mut visible = 0;
        let mut changed = false;
        let columns = (state.windows.stack.iter().filter(|w| w.visible()).count() as f32)
            .sqrt()
            .ceil() as usize;
        let mut row = 0;
        let mut x = 0;
        let mut bottom = 0;
        for w in &state.windows.stack {
            if !w.visible() || !w.listed() || state.everywhere(w) {
                continue;
            }
            let Some(frame) = state.windows.frame(w, &state.surfaces).map(|r| w.outer(r)) else {
                continue;
            };
            visible += 1;
            let previous = self.boxes.get(&w.surface).copied();
            if previous.is_some_and(|r| r.width() == frame.width() && r.height() == frame.height())
            {
                continue;
            }
            let mut target = Rect::new(x, row, frame.width(), frame.height());
            if let Some(old) = previous {
                target = Rect::new(old.x0, old.y0, frame.width(), frame.height())
            }
            while let Some(right) = self
                .boxes
                .iter()
                .filter(|(id, r)| **id != w.surface && !r.inset(-32).intersect(target).is_empty())
                .map(|(_, r)| r.x1)
                .max()
            {
                target = target.translate(right + 32 - target.x0, 0);
            }
            bottom = bottom.max(target.y1);
            x = target.x1 + 32;
            self.boxes.insert(w.surface.clone(), target);
            if self.boxes.len().is_multiple_of(columns) {
                row = bottom + 32;
                x = 0
            }
            changed = true;
        }
        if visible != self.boxes.len() {
            self.boxes.retain(|id, _| {
                state
                    .windows
                    .window(id)
                    .is_some_and(|w| w.visible() && w.listed() && !state.everywhere(w))
            });
        }
        if let Some(r) = self.entered.as_ref().and_then(|id| self.boxes.get(id)) {
            self.view = View::fit(screen, *r, 4.);
            return;
        }
        if self.entered.take().is_some() {
            self.overview = None;
            self.fit = true
        }
        if changed || resized || self.fit {
            let bounds = self
                .boxes
                .values()
                .copied()
                .reduce(Rect::union)
                .unwrap_or(screen);
            self.view = View::fit(screen, bounds, 1.);
            self.fit = false;
        }
    }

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
        self.shown_view = View {
            x: mix(from.x, self.view.x),
            y: mix(from.y, self.view.y),
            scale: mix(from.scale, self.view.scale),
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
