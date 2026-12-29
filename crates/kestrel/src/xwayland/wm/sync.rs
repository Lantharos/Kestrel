use x11rb::connection::Connection;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Shell, Window};
use crate::xwayland::wm::atoms::Atoms;

impl State {
    pub(crate) fn board_popup(
        &self,
        surface: &wayland_server::backend::ObjectId,
        position: (i32, i32),
    ) -> Option<crate::scene::Motion> {
        let wm = self.xwayland.wm.as_ref()?;
        let (&popup, _) = wm
            .windows
            .iter()
            .find(|(_, w)| w.surface.as_ref() == Some(surface))?;
        let mut owners = self.windows.stack.iter().rev().filter_map(|w| {
            let Shell::X11(id) = w.shell else { return None };
            if !w.visible() || (id ^ popup) & !wm.resource_mask != 0 {
                return None;
            }
            let frame = w.outer(self.windows.frame(w, &self.surfaces)?);
            let motion = self.board_motion(w, frame)?;
            Some((
                !frame.contains(position.0 as f64, position.1 as f64),
                motion,
            ))
        });
        owners
            .find_map(|(outside, motion)| (!outside).then_some(motion))
            .or_else(|| {
                let w = self.windows.window(self.windows.focused.as_ref()?)?;
                let Shell::X11(id) = w.shell else { return None };
                if (id ^ popup) & !wm.resource_mask != 0 {
                    return None;
                }
                self.board_motion(w, w.outer(self.windows.frame(w, &self.surfaces)?))
            })
    }

    pub(crate) fn sync_xwayland(&mut self) {
        let scale = self.xwayland.scale;
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let atoms = wm.atoms;
        let mut changed = false;
        let mut stack = Vec::with_capacity(wm.stack.len());
        for window in &self.windows.stack {
            let Shell::X11(id) = window.shell else {
                continue;
            };
            let Some(x11) = wm.windows.get(&id).filter(|_| window.mapped) else {
                continue;
            };
            stack.push(id);
            let (width, height) = window.asked_size();
            let rect = x11.properties.outer(wm.space(id, scale).x11_rect(Rect::new(
                window.position.0,
                window.position.1,
                width,
                height,
            )));
            if x11.geometry != rect {
                wm.configure(id, rect);
                changed = true;
            }
            changed |= wm.set_edges(
                id,
                gtk_edges(window, self.rounded_windows, self.gapless_tiles),
            );
            let (states, len) = net_state(&atoms, window);
            changed |= wm.set_net_state(id, &states[..len]);
        }
        let focus = (!self.lock.locked)
            .then(|| {
                self.windows
                    .focused
                    .as_ref()
                    .and_then(|focused| self.windows.window(focused))
                    .filter(|window| window.visible())
                    .and_then(|window| match window.shell {
                        Shell::X11(id) => Some(id),
                        Shell::Xdg { .. } => None,
                    })
            })
            .flatten();
        if focus != wm.focus || wm.focus_strayed {
            wm.set_focus(focus);
            changed = true;
        }
        if stack != wm.stack {
            wm.restack(stack);
            changed = true;
        }
        if changed {
            let _ = wm.connection.flush();
        }
    }

    pub(crate) fn rescale_x11_windows(&mut self) {
        let scale = self.xwayland.scale;
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let placements: Vec<_> = wm
            .windows
            .iter()
            .map(|(&id, x11)| {
                let position = x11
                    .override_redirect
                    .then(|| wm.unmanaged_position(id, x11.geometry, scale));
                (id, wm.space(id, scale), position)
            })
            .collect();
        for (id, space, position) in placements {
            let x11 = wm.windows.get_mut(&id).expect("listed above");
            let Some(surface) = &x11.surface else {
                continue;
            };
            if let Some(position) = position {
                if let Some(unmanaged) = self
                    .windows
                    .unmanaged
                    .iter_mut()
                    .find(|unmanaged| unmanaged.surface == *surface)
                {
                    unmanaged.position = position;
                }
                continue;
            }
            let logical = x11.properties.logical(x11.geometry, space);
            if let Some(window) = self.windows.window_mut(surface) {
                window.min_size = logical.min_size;
                window.max_size = logical.max_size;
                window.geometry = logical.geometry;
            }
            x11.geometry = Rect::default();
        }
        self.show_x11_cursor();
        self.damaged = true;
    }
}

fn gtk_edges(window: &Window, rounded: bool, gapless: bool) -> u32 {
    use crate::windows::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};
    let fixed = window.maximized || window.fullscreen;
    let square = !rounded || fixed || (gapless && window.tile_output.is_some());
    let snapped = window.snapped.map_or(0, |state| state.edges);
    [EDGE_TOP, EDGE_RIGHT, EDGE_BOTTOM, EDGE_LEFT]
        .into_iter()
        .enumerate()
        .fold(0, |flags, (index, edge)| {
            let tiled = square || snapped & edge != 0;
            let resizable = !fixed && snapped & edge == 0;
            flags | ((u32::from(tiled) | (u32::from(resizable) << 1)) << (index * 2))
        })
}

fn net_state(atoms: &Atoms, window: &Window) -> ([u32; 8], usize) {
    let mut states = [0; 8];
    let mut len = 0;
    for (enabled, atom) in [
        (window.maximized, atoms._NET_WM_STATE_MAXIMIZED_VERT),
        (window.maximized, atoms._NET_WM_STATE_MAXIMIZED_HORZ),
        (window.fullscreen, atoms._NET_WM_STATE_FULLSCREEN),
        (window.hidden(), atoms._NET_WM_STATE_HIDDEN),
        (window.activated, atoms._NET_WM_STATE_FOCUSED),
        (window.urgent, atoms._NET_WM_STATE_DEMANDS_ATTENTION),
        (window.modal, atoms._NET_WM_STATE_MODAL),
        (window.always_on_top, atoms._NET_WM_STATE_ABOVE),
    ] {
        if enabled {
            states[len] = atom;
            len += 1;
        }
    }
    (states, len)
}
