use crate::{output::Output, scene::Element, state::State};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) enum Warp {
    Screen,
    Desktop(Vec<[u16; 2]>),
}

fn mapped(grid: &[[u16; 2]], x: f64, y: f64) -> [f64; 2] {
    let side = grid.len().isqrt();
    if side < 2 || side * side != grid.len() {
        return [x, y];
    }
    let cell = |v: f64| {
        let p = v * (side - 1) as f64;
        let index = (p as usize).min(side - 2);
        (index, p - index as f64)
    };
    let (col, u) = cell(x);
    let (row, v) = cell(y);
    std::array::from_fn(|axis| {
        let sample = |line: usize| {
            let i = line * side + col;
            f64::from(grid[i][axis]) * (1. - u) + f64::from(grid[i + 1][axis]) * u
        };
        (sample(row) * (1. - v) + sample(row + 1) * v) / f64::from(u16::MAX)
    })
}

impl State {
    fn cursor_warp(&self) -> Option<(&Output, &Warp)> {
        if self.lock.locked || self.visuals.warps.is_empty() {
            return None;
        }
        let (x, y) = self.seat.position;
        let output = self.outputs.iter().find(|o| o.rect().contains(x, y))?;
        self.visuals.warps.iter().rev().find_map(|(id, warp)| {
            self.visuals
                .layers
                .get(id)?
                .iter()
                .any(|part| part.display == output.key())
                .then_some((output, warp))
        })
    }

    pub(crate) fn paint_cursor(&self) -> bool {
        self.captures.paint_cursors() || self.cursor_warp().is_some()
    }

    pub(crate) fn refresh_cursor_warp(&mut self) {
        self.cursor_moved |= !self.visuals.warps.is_empty();
    }

    pub(crate) fn plane_cursor_position(&self) -> Option<(f64, f64)> {
        if self.captures.paint_cursors() {
            return None;
        }
        match self.cursor_warp() {
            Some((_, Warp::Screen)) => None,
            Some((output, Warp::Desktop(grid))) => Some(self.desktop_position(
                output,
                grid,
                &self.scene.elements[self.scene.wallpaper..],
            )),
            None => Some(self.seat.position),
        }
    }

    pub(crate) fn warp_cursor(&self, elements: &mut [Element], wallpaper: usize, start: usize) {
        if start == elements.len() {
            return;
        }
        let Some((output, Warp::Desktop(grid))) = self.cursor_warp() else {
            return;
        };
        let (x, y) = self.desktop_position(output, grid, &elements[wallpaper..start]);
        let point = self.seat.position;
        for element in &mut elements[start..] {
            element.motion.offset.0 += (x.floor() - point.0.floor()) as f32;
            element.motion.offset.1 += (y.floor() - point.1.floor()) as f32;
        }
    }

    fn desktop_position(
        &self,
        output: &Output,
        grid: &[[u16; 2]],
        elements: &[Element],
    ) -> (f64, f64) {
        let point = self.seat.position;
        let x = point.0 - f64::from(output.origin.0);
        let y = point.1 - f64::from(output.origin.1);
        if let Some(hit) = elements
            .iter()
            .rev()
            .find(|e| e.accepts_input(&self.surfaces, point))
        {
            if !self.visuals.on_bar(output.key(), x, y) {
                return point;
            }
            let root = self.root_surface(&hit.surface);
            if !self
                .windows
                .layers
                .iter()
                .any(|l| l.mapped && l.surface == root)
            {
                return point;
            }
        }
        let w = f64::from(output.rect().width());
        let h = f64::from(output.rect().height());
        let [u, v] = mapped(grid, x / w, y / h);
        (
            f64::from(output.origin.0) + (u * w).min(w - 1.),
            f64::from(output.origin.1) + (v * h).min(h - 1.),
        )
    }
}

impl Warp {
    pub(super) fn glass(&self, screen: crate::rect::Area, glass: &mut crate::render::GlassDraw) {
        use crate::rect::Area;
        let Self::Desktop(grid) = self else { return };
        let point = |x: f32, y: f32| {
            let [u, v] = mapped(
                grid,
                f64::from((x - screen.x) / screen.width),
                f64::from((y - screen.y) / screen.height),
            );
            [
                screen.x + u as f32 * screen.width,
                screen.y + v as f32 * screen.height,
            ]
        };
        let projected = |r: Area| {
            let cx = r.x + r.width * 0.5;
            let cy = r.y + r.height * 0.5;
            let [x, _] = point(r.x, cy);
            let [_, y] = point(cx, r.y);
            Area {
                x,
                y,
                width: point(r.x + r.width, cy)[0] - x,
                height: point(cx, r.y + r.height)[1] - y,
            }
        };
        for piece in &mut glass.pieces {
            piece.rect = projected(Area::of(piece.rect)).bounds();
        }
        if let Some(mut drop) = glass.drop {
            drop.rect = glass.pieces.pop().expect("the drop follows its pane").rect;
            glass.drop = drop.join(&mut glass.pieces);
        }
        for lens in &mut glass.lenses {
            lens.area = projected(lens.area);
            lens.clip = projected(Area::of(lens.clip)).bounds();
        }
    }
}
