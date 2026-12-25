use wayland_protocols::xdg::shell::server::xdg_surface;
use wayland_protocols::xdg::shell::server::xdg_toplevel::State as ToplevelState;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::motion::Kind;
use crate::rect::Rect;
use crate::state::State;
use crate::windows::decoration::without_bar;
use crate::windows::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP, Shell, Window};

impl State {
    pub(crate) fn toplevel_committed(&mut self, id: &ObjectId) {
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        let drawn = surface.content.map(|content| content.buffer_size);
        let has_content = drawn.is_some();
        let surface_size = surface.size();
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if !window.configured {
            if has_content && let Shell::Xdg { xdg_surface, .. } = &window.shell {
                xdg_surface.post_error(
                    xdg_surface::Error::UnconfiguredBuffer,
                    "a buffer was attached before the first configure",
                );
                return;
            }
            if crate::confinement::kiosk() {
                if window.parent.is_none() {
                    self.set_fullscreen(id, true, None);
                }
            } else {
                self.place_returning(id);
            }
            self.configure_window(id);
            return;
        }
        if let Some(geometry) = window.pending_geometry.take() {
            window.geometry = Some(geometry);
        }
        if let (Shell::X11(x11), Some(drawn)) = (&window.shell, drawn) {
            window.geometry = self.xwayland.drawn_geometry(*x11, drawn);
        }
        if window.activated
            && !window.game
            && !window.fullscreen
            && self.animations == crate::settings::Animations::Full
        {
            window
                .playback
                .observe(&surface.damage, window.committed_size);
        }
        let mapped = window.mapped;
        let size = window
            .geometry
            .map(|geometry| (geometry.width(), geometry.height()))
            .or(surface_size);
        if let Some(size) = size
            && window.committed_size != size
        {
            window.committed_size = size;
            if !window.resizing {
                self.recovery.windows_changed();
            }
        }
        match (has_content, mapped) {
            (true, false) => self.map_window(id, size.unwrap_or((0, 0))),
            (false, true) => {
                self.unmap_window(id);
                if let Some(window) = self.windows.window_mut(id) {
                    window.configured = false;
                }
            }
            (true, true) => self.follow_resize(id, size.unwrap_or((0, 0))),
            (false, false) => {}
        }
        self.configure_bar(id);
        self.configure_sheet(id);
    }

    fn map_window(&mut self, id: &ObjectId, size: (i32, i32)) {
        let (_, usable) = self.pointer_output_rects();
        let Some((output, bar)) = self
            .windows
            .window(id)
            .map(|window| (self.window_rects(window).0, window.bar_height()))
        else {
            return;
        };
        let usable = self
            .windows
            .window(id)
            .and_then(|window| window.requested)
            .map_or(usable, |(x, y)| {
                self.output_rects_for(Rect::new(x, y, size.0, size.1)).1
            });
        let outer = (size.0, size.1 + bar);
        let placed = self.place_new(id, outer);
        let maximize = self.wants_auto_maximize(id, outer);
        let Some(index) = self
            .windows
            .stack
            .iter()
            .position(|window| window.surface == *id)
        else {
            return;
        };
        let mut window = self.windows.stack.remove(index);
        window.mapped = true;
        window.position = if window.fullscreen {
            (output.x0, output.y0)
        } else if window.maximized {
            (usable.x0, usable.y0 + bar)
        } else if let Some(position) = window.requested.take() {
            super::place::fit_position(usable, position, size, bar)
        } else {
            (placed.0, placed.1 + bar)
        };
        self.windows.stack.push(window);
        self.adopt_window(id);
        self.list_window(id);
        self.animate(id, Kind::Open);
        self.dim_parent_of(id);
        if maximize {
            self.set_maximized(id, true);
        }
        let away = self.windows.window(id).is_some_and(|window| window.away);
        if !away && self.may_focus_new(id) {
            self.focus(Some(id.clone()));
        } else {
            self.open_behind_focus(id);
        }
        self.damaged = true;
        self.recovery.windows_changed();
        self.window_returned(id);
        if self.windows.window(id).is_some_and(|w| w.fullscreen) {
            self.sync_fullscreen_workspace(id);
        }
    }

    pub(crate) fn unmap_window(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if !window.mapped {
            return;
        }
        self.window_left_workspace(id);
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let shown = !window.minimized && !window.away;
        window.mapped = false;
        window.suspended = false;
        window.minimized = false;
        self.forget_motions(id);
        if shown
            && let Some(depth) = self
                .windows
                .stack
                .iter()
                .position(|window| window.surface == *id)
        {
            self.leave_ghost(id, depth);
        }
        self.leave_fullscreen_workspace(id);
        self.close_sheet(id);
        self.cancel_alerts_on(id);
        self.unlist_window(id);
        self.recovery.windows_changed();
        self.dim_parent_of(id);
        let children: Vec<ObjectId> = self
            .windows
            .popups
            .iter()
            .filter(|popup| popup.parent.as_ref() == Some(id))
            .map(|popup| popup.surface.clone())
            .collect();
        for child in children {
            self.dismiss_popup(&child);
        }
        self.refocus();
        self.damaged = true;
    }

    fn follow_resize(&mut self, id: &ObjectId, size: (i32, i32)) {
        let Some(grab) = &self.windows.grab else {
            return;
        };
        let Some((anchor, edges)) = grab.resize_anchor(id) else {
            return;
        };
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let (x, y) = window.position;
        let left = edges & EDGE_LEFT != 0;
        let top = edges & EDGE_TOP != 0;
        let position = (
            if left { anchor.x1 - size.0 } else { x },
            if top { anchor.y1 - size.1 } else { y },
        );
        if position != window.position {
            window.position = position;
            self.damaged = true;
        }
    }

    pub(crate) fn set_parent(&mut self, id: &ObjectId, parent: Option<ObjectId>) {
        let parent = parent.filter(|candidate| {
            let mut current = Some(candidate.clone());
            let mut depth = 0;
            while let Some(ancestor) = current {
                if ancestor == *id || depth >= 32 {
                    return false;
                }
                depth += 1;
                current = self
                    .windows
                    .window(&ancestor)
                    .and_then(|window| window.parent.clone());
            }
            self.windows.window(candidate).is_some()
        });
        if let Some(window) = self.windows.window_mut(id) {
            window.parent = parent;
        }
    }

    pub(crate) fn close_window(&mut self, id: &ObjectId) {
        self.check_alive(id);
        match self.windows.window(id).map(|window| &window.shell) {
            Some(Shell::Xdg { toplevel, .. }) => toplevel.close(),
            Some(Shell::X11(window)) => {
                let window = *window;
                self.xwayland.close(window);
            }
            None => {}
        }
    }

    pub(crate) fn configure_window(&mut self, id: &ObjectId) {
        let serial = self.next_serial();
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.visible() && self.display_power.on {
            window.suspended = false;
        }
        let mut states = Vec::new();
        let tiled = if window.maximized || window.fullscreen {
            0
        } else if !self.rounded_windows || (self.gapless_tiles && window.tile_output.is_some()) {
            EDGE_TOP | EDGE_LEFT | EDGE_BOTTOM | EDGE_RIGHT
        } else {
            window.snapped.map_or(0, |snapped| snapped.edges)
        };
        let tiled_states =
            matches!(&window.shell, Shell::Xdg { toplevel, .. } if toplevel.version() >= 2);
        for (enabled, state) in [
            (window.maximized, ToplevelState::Maximized),
            (window.fullscreen, ToplevelState::Fullscreen),
            (window.resizing, ToplevelState::Resizing),
            (
                window.activated || self.remote.agent.target.as_ref() == Some(id),
                ToplevelState::Activated,
            ),
            (window.suspended, ToplevelState::Suspended),
            (
                tiled_states && tiled & EDGE_LEFT != 0,
                ToplevelState::TiledLeft,
            ),
            (
                tiled_states && tiled & EDGE_RIGHT != 0,
                ToplevelState::TiledRight,
            ),
            (
                tiled_states && tiled & EDGE_TOP != 0,
                ToplevelState::TiledTop,
            ),
            (
                tiled_states && tiled & EDGE_BOTTOM != 0,
                ToplevelState::TiledBottom,
            ),
        ] {
            if enabled {
                states.extend_from_slice(&u32::from(state).to_ne_bytes());
            }
        }
        if let Shell::Xdg {
            xdg_surface,
            toplevel,
        } = &window.shell
        {
            toplevel.configure(window.size.0, window.size.1, states);
            xdg_surface.configure(serial);
        }
        window.configured = true;
        self.configure_bar(id);
        self.configure_sheet(id);
    }

    pub(crate) fn set_maximized(&mut self, id: &ObjectId, maximized: bool) {
        if maximized && self.boards.active && self.board_enter(id.clone()) {
            return;
        }
        let Some((usable, frame)) = self.windows.window(id).map(|window| {
            (
                self.window_rects(window).1,
                self.windows.frame(window, &self.surfaces),
            )
        }) else {
            return;
        };
        let window = self.windows.window_mut(id).expect("checked above");
        if window.maximized == maximized {
            if !window.configured {
                return;
            }
            self.configure_window(id);
            return;
        }
        if window.fullscreen {
            window.maximized = maximized;
            self.window_state_changed(id);
            self.configure_window(id);
            return;
        }
        let start = self.begin_morph(id, None);
        let window = self.windows.window_mut(id).expect("checked above");
        window.maximized = maximized;
        window.always_on_top &= !maximized;
        if maximized {
            window.restore = Some(frame.unwrap_or_else(|| {
                Rect::new(
                    window.position.0,
                    window.position.1,
                    window.size.0,
                    window.size.1,
                )
            }));
            let bar = window.bar_height();
            window.size = (usable.width(), usable.height() - bar);
            if window.mapped {
                window.position = (usable.x0, usable.y0 + bar);
            }
        } else if let Some(restore) = window.restore.take() {
            window.size = (restore.width(), restore.height());
            window.position = (restore.x0, restore.y0);
        } else {
            window.size = (0, 0);
        }
        self.damaged = true;
        self.window_state_changed(id);
        if self
            .windows
            .window(id)
            .is_some_and(|window| window.configured || window.mapped)
        {
            self.configure_window(id);
        }
        self.finish_resize(id, start, maximized, false, None);
    }

    pub(crate) fn window_rects(&self, window: &Window) -> (Rect, Rect) {
        if let Some(output) = window
            .fullscreen_on
            .filter(|_| window.fullscreen)
            .and_then(|key| self.output(key))
        {
            return (output.rect(), output.usable);
        }
        let covering = window.maximized || window.fullscreen;
        let rect = match (window.snapped, window.restore) {
            (Some(snapped), _) => snapped.tile,
            (None, Some(restore)) if covering => restore,
            _ => self.target_frame(&window.surface).unwrap_or_default(),
        };
        self.output_rects_for(rect)
    }

    pub(crate) fn fit_windows(&mut self) {
        let rects: Vec<(Rect, Rect)> = self
            .windows
            .stack
            .iter()
            .map(|window| self.window_rects(window))
            .collect();
        let mut resized = Vec::new();
        for (window, (output, usable)) in self.windows.stack.iter_mut().zip(rects) {
            let bar = window.framed_bar_height();
            let covering = window.maximized || window.fullscreen;
            let tile = window.snapped.as_mut().and_then(|snapped| {
                let before = snapped.tile;
                snapped.refit(usable);
                (snapped.tile != before).then(|| without_bar(snapped.tile, bar))
            });
            if let Some(tile) = tile.filter(|_| covering) {
                window.restore = Some(tile);
            }
            let target = if window.fullscreen {
                output
            } else if window.maximized {
                without_bar(usable, bar)
            } else if let Some(tile) = tile {
                tile
            } else {
                continue;
            };
            let (position, size) = ((target.x0, target.y0), (target.width(), target.height()));
            if window.position == position && window.size == size {
                continue;
            }
            window.position = position;
            window.size = size;
            resized.push(window.surface.clone());
        }
        for id in resized {
            self.configure_window(&id);
        }
    }
}
