use super::{Canvas, ObjectId, Rect, State, View};
use crate::windows::{EDGE_LEFT, EDGE_TOP};

const GAP: i32 = 32;

impl View {
    pub(super) fn project(self, r: Rect) -> Rect {
        Rect::new(
            (self.x + r.x0 as f32 * self.scale).round() as i32,
            (self.y + r.y0 as f32 * self.scale).round() as i32,
            (r.width() as f32 * self.scale).round() as i32,
            (r.height() as f32 * self.scale).round() as i32,
        )
    }

    fn reveal(&mut self, r: Rect, screen: Rect) {
        let visible = screen.inset(32);
        let shown = self.project(r);
        if shown.width() > visible.width() || shown.height() > visible.height() {
            *self = Self::fit(screen, r, 1.);
            return;
        }
        self.x += (visible.x0 - shown.x0).max(0) as f32 - (shown.x1 - visible.x1).max(0) as f32;
        self.y += (visible.y0 - shown.y0).max(0) as f32 - (shown.y1 - visible.y1).max(0) as f32;
    }
}

fn area(r: Rect) -> i64 {
    i64::from(r.width()) * i64::from(r.height())
}

impl Canvas {
    fn free_spot(&self, wanted: Rect) -> Rect {
        let free = |r: Rect| {
            self.boxes
                .values()
                .all(|other| r.inset(-GAP).intersect(*other).is_empty())
        };
        if free(wanted) {
            return wanted;
        }
        let (w, h) = (wanted.width(), wanted.height());
        let mut best = wanted;
        let mut distance = i64::MAX;
        for r in self.boxes.values() {
            for x in [r.x1 + GAP, r.x0 - w - GAP, r.x0, r.x1 - w, wanted.x0] {
                for y in [r.y1 + GAP, r.y0 - h - GAP, r.y0, r.y1 - h, wanted.y0] {
                    let d = i64::from(x - wanted.x0).pow(2) + i64::from(y - wanted.y0).pow(2);
                    let candidate = Rect::new(x, y, w, h);
                    if d < distance && free(candidate) {
                        best = candidate;
                        distance = d
                    }
                }
            }
        }
        best
    }

    fn fit_box(&mut self, id: &ObjectId, (width, height): (i32, i32), edges: u32) {
        let old = self.boxes[id];
        if (old.width(), old.height()) == (width, height) {
            return;
        }
        let x = if edges & EDGE_LEFT != 0 {
            old.x1 - width
        } else {
            old.x0
        };
        let y = if edges & EDGE_TOP != 0 {
            old.y1 - height
        } else {
            old.y0
        };
        self.move_window(id, Rect::new(x, y, width, height));
    }

    pub(super) fn arrange(&mut self, state: &State, screen: Rect) {
        let first = self.viewport.is_empty();
        let resized = self.viewport != screen;
        self.viewport = screen;
        let mut count = 0;
        for window in state.windows.stack.iter().rev() {
            if !window.visible()
                || !window.listed()
                || state.everywhere(window)
                || window.parent.is_some()
            {
                continue;
            }
            let Some(frame) = state
                .windows
                .frame(window, &state.surfaces)
                .map(|r| window.outer(r))
            else {
                continue;
            };
            count += 1;
            let (w, h) = (frame.width(), frame.height());
            let id = &window.surface;
            if self.boxes.contains_key(id) {
                self.fit_box(id, (w, h), 0);
                continue;
            }
            let wanted = if first {
                frame
            } else if let Some(r) = self.entered.as_ref().and_then(|id| self.boxes.get(id)) {
                Rect::new(r.x1 + GAP, r.y0 + (r.height() - h) / 2, w, h)
            } else {
                let center = |p: i32, t: f32| ((p as f32 - t) / self.view.scale).round() as i32;
                Rect::new(
                    center(screen.x0 + screen.width() / 2, self.view.x) - w / 2,
                    center(screen.y0 + screen.height() / 2, self.view.y) - h / 2,
                    w,
                    h,
                )
            };
            let placed = self.free_spot(wanted);
            self.boxes.insert(id.clone(), placed);
            if !first && self.entered.is_none() && !self.fit {
                self.view.reveal(placed, screen);
                self.animate = true;
            }
        }
        if count != self.boxes.len() {
            self.boxes.retain(|id, _| {
                state.windows.window(id).is_some_and(|w| {
                    w.visible() && w.listed() && w.parent.is_none() && !state.everywhere(w)
                })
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
        if first || resized || self.fit {
            self.view = self
                .boxes
                .values()
                .copied()
                .chain(state.note_bounds())
                .reduce(Rect::union)
                .map_or(
                    View {
                        x: 0.,
                        y: 0.,
                        scale: 1.,
                    },
                    |bounds| View::fit(screen, bounds, 1.),
                );
            self.fit = false;
        }
    }

    pub(super) fn snap(&self, id: &ObjectId, r: Rect) -> Rect {
        let limit = (12. / self.view.scale).ceil() as i32;
        let mut dx = limit;
        let mut dy = limit;
        for (key, b) in &self.boxes {
            if key == id {
                continue;
            }
            let nearest = |a: i32, b: i32, c: i32, d: i32, current: i32| {
                [c - a, d - b, c - b, d - a, current]
                    .into_iter()
                    .min_by_key(|x| x.abs())
                    .unwrap()
            };
            if r.y0 < b.y1 + limit && b.y0 < r.y1 + limit {
                dx = nearest(r.x0, r.x1, b.x0, b.x1, dx)
            }
            if r.x0 < b.x1 + limit && b.x0 < r.x1 + limit {
                dy = nearest(r.y0, r.y1, b.y0, b.y1, dy)
            }
        }
        r.translate(
            if dx.abs() < limit { dx } else { 0 },
            if dy.abs() < limit { dy } else { 0 },
        )
    }
}

impl State {
    pub(super) fn leave_canvas(&mut self, canvas: &mut Canvas) {
        let Some(output) = self.main_output() else {
            return;
        };
        let usable = output.usable;
        let screen = canvas.viewport;
        let view = canvas.shown_view;
        let mut maximize = canvas
            .entered
            .take()
            .filter(|id| self.windows.window(id).is_some_and(|w| w.visible()));
        let mut placed = Vec::new();
        for w in self.windows.stack.iter().rev() {
            let Some(&r) = canvas.boxes.get(&w.surface) else {
                continue;
            };
            if !w.visible() || self.everywhere(w) {
                continue;
            }
            let shown = view.project(r);
            let visible = area(screen.intersect(shown));
            let fit = View::fit(screen, r, 4.);
            if maximize.is_none()
                && (visible * 5 >= area(screen) * 3
                    || ((fit.scale - view.scale).abs() < 0.005
                        && (fit.x - view.x).abs() < 2.
                        && (fit.y - view.y).abs() < 2.))
            {
                maximize = Some(w.surface.clone());
            }
            let center = |left: i32, size: i32, width: i32, min: i32, max: i32| {
                (left + (size - width) / 2).clamp(min, (max - width).max(min))
            };
            let x = center(shown.x0, shown.width(), r.width(), usable.x0, usable.x1);
            let y = center(shown.y0, shown.height(), r.height(), usable.y0, usable.y1);
            placed.push((w.surface.clone(), x, y, visible * 2 < area(shown)));
        }
        for (id, x, y, hidden) in placed {
            if maximize.as_ref() == Some(&id) {
                continue;
            }
            if hidden || maximize.is_some() {
                self.minimize_window(&id)
            } else if let Some(w) = self.windows.window_mut(&id) {
                w.position = (x, y + w.bar_height());
            }
        }
        if let Some(id) = maximize {
            self.activate_window(&id);
            self.set_maximized(&id, true);
        }
        if let Some(view) = canvas.overview.take() {
            canvas.view = view
        }
        self.workspaces.dirty = true;
    }
}

impl State {
    pub(crate) fn board_box(&self, id: &ObjectId) -> Option<(Rect, f64)> {
        if !self.boards.active {
            return None;
        }
        let c = self.boards.spaces.get(&self.workspaces.active)?;
        Some((*c.boxes.get(id)?, f64::from(c.shown_view.scale)))
    }

    pub(crate) fn fit_board_box(&mut self, id: &ObjectId, edges: u32) {
        if self.board_box(id).is_some()
            && let Some(frame) = self.window_frame(id)
            && let Some(canvas) = self.boards.spaces.get_mut(&self.workspaces.active)
        {
            canvas.fit_box(id, (frame.width(), frame.height()), edges);
        }
    }

    pub(crate) fn move_on_board(
        &mut self,
        id: &ObjectId,
        start: (i32, i32),
        delta: (f64, f64),
    ) -> bool {
        let Some((r, scale)) = self.board_box(id) else {
            return false;
        };
        let c = self.boards.spaces.get_mut(&self.workspaces.active).unwrap();
        let target = Rect::new(
            start.0 + (delta.0 / scale).round() as i32,
            start.1 + (delta.1 / scale).round() as i32,
            r.width(),
            r.height(),
        );
        c.move_window(id, c.snap(id, target));
        self.damaged = true;
        true
    }
}
