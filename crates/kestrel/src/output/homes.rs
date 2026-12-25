use wayland_server::backend::ObjectId;

use crate::output::{Output, identity};
use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Snapped, Window};

pub(crate) struct Shown {
    key: u32,
    display: String,
    rect: Rect,
}

impl Shown {
    fn of(output: &Output) -> Self {
        Self {
            key: output.key(),
            display: identity(&output.info),
            rect: output.rect(),
        }
    }

    fn stays_in(&self, displays: &[Self]) -> bool {
        displays
            .iter()
            .any(|shown| shown.key == self.key && shown.display == self.display)
    }
}

struct Move {
    from: Rect,
    by: (i32, i32),
}

impl Move {
    fn of(from: Rect, to: &Shown) -> Self {
        Self {
            from,
            by: (to.rect.x0 - from.x0, to.rect.y0 - from.y0),
        }
    }

    fn for_rect(moves: &[Self], rect: Rect) -> (i32, i32) {
        moves
            .iter()
            .map(|moved| (moved.by, rect.intersect(moved.from).area()))
            .filter(|&(_, area)| area > 0)
            .max_by_key(|&(_, area)| area)
            .map_or((0, 0), |(by, _)| by)
    }
}

#[derive(PartialEq)]
enum Stance {
    Fullscreen(Option<u32>),
    Maximized(Option<u32>),
    Tiled(Option<u32>),
    Snapped(Option<u32>, u32),
    Floating((i32, i32), (i32, i32)),
}

pub(crate) struct Home {
    display: String,
    from: Rect,
    position: (i32, i32),
    size: (i32, i32),
    restore: Option<Rect>,
    floating: Option<Rect>,
    snapped: Option<Snapped>,
    left_as: Stance,
}

impl Window {
    fn shown_on<'a>(&self, displays: &'a [Shown]) -> Option<&'a Shown> {
        let assigned = self.fullscreen_on.or(self.tile_output);
        if let Some(shown) = displays.iter().find(|shown| Some(shown.key) == assigned) {
            return Some(shown);
        }
        let rect = match self.restore {
            Some(restore) if self.maximized || self.fullscreen => restore,
            _ => self.standing_rect(),
        };
        displays
            .iter()
            .map(|shown| (shown, rect.intersect(shown.rect).area()))
            .filter(|&(_, area)| area > 0)
            .max_by_key(|&(_, area)| area)
            .map(|(shown, _)| shown)
    }

    fn standing_rect(&self) -> Rect {
        let ((x, y), (width, height)) = (self.position, self.committed_size);
        Rect::new(x, y, width, height)
    }

    fn stance(&self, displays: &[Shown]) -> Stance {
        let key = self.shown_on(displays).map(|shown| shown.key);
        if self.fullscreen {
            Stance::Fullscreen(key)
        } else if self.maximized {
            Stance::Maximized(key)
        } else if self.floating.is_some() {
            Stance::Tiled(key)
        } else if let Some(snapped) = self.snapped {
            Stance::Snapped(key, snapped.edges)
        } else {
            Stance::Floating(self.position, self.size)
        }
    }

    fn home_on(&self, shown: &Shown, left_as: Stance) -> Home {
        Home {
            display: shown.display.clone(),
            from: shown.rect,
            position: self.position,
            size: self.size,
            restore: self.restore,
            floating: self.floating,
            snapped: self.snapped,
            left_as,
        }
    }

    fn go_home(&mut self, home: Home, shown: &Shown) {
        self.position = home.position;
        self.size = home.size;
        self.restore = home.restore;
        self.floating = home.floating;
        self.snapped = home.snapped;
        self.tile_output = self.tile_output.map(|_| shown.key);
        self.fullscreen_on = self.fullscreen_on.map(|_| shown.key);
        self.follow(&[Move::of(home.from, shown)]);
    }

    fn follow(&mut self, moves: &[Move]) {
        let follow = |rect: Rect| {
            let (x, y) = Move::for_rect(moves, rect);
            rect.translate(x, y)
        };
        let (x, y) = Move::for_rect(moves, self.standing_rect());
        self.position = (self.position.0 + x, self.position.1 + y);
        self.restore = self.restore.map(follow);
        self.floating = self.floating.map(follow);
        self.snapped = self.snapped.map(|snapped| {
            let (x, y) = Move::for_rect(moves, snapped.tile);
            snapped.translate(x, y)
        });
    }
}

impl State {
    pub(super) fn follow_displays(&mut self) -> Vec<ObjectId> {
        let now = self.outputs.iter().map(Shown::of).collect();
        let before = std::mem::replace(&mut self.layouts.shown, now);
        let now = &self.layouts.shown;
        let arrived = |display: &str| {
            now.iter()
                .find(|shown| shown.display == display && !shown.stays_in(&before))
        };
        let successor = |from: &Shown| {
            now.iter()
                .find(|to| to.key == from.key && to.display == from.display)
                .or_else(|| arrived(&from.display))
        };
        let moves: Vec<Move> = before
            .iter()
            .filter_map(|from| Some(Move::of(from.rect, successor(from)?)))
            .filter(|moved| moved.by != (0, 0))
            .collect();
        let mut returned = Vec::new();
        for window in self.windows.stack.iter_mut().filter(|window| window.mapped) {
            let stance = window.stance(&before);
            let home = window.home.take().filter(|home| home.left_as == stance);
            if let Some(home) = home {
                match arrived(&home.display) {
                    Some(shown) => {
                        window.go_home(home, shown);
                        returned.push(window.surface.clone());
                        continue;
                    }
                    None => window.home = Some(home),
                }
            }
            if window.home.is_none()
                && let Some(from) = window.shown_on(&before)
                && successor(from).is_none()
            {
                window.home = Some(window.home_on(from, stance));
            }
            window.follow(&moves);
        }
        returned
    }

    pub(super) fn settle_windows(&mut self, returned: Vec<ObjectId>) {
        for window in &mut self.windows.stack {
            let stance = window.stance(&self.layouts.shown);
            if let Some(home) = &mut window.home {
                home.left_as = stance;
            }
        }
        for id in returned {
            self.configure_window(&id);
        }
        self.recovery.windows_changed();
    }
}
