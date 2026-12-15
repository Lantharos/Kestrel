use x11rb::connection::Connection;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Shell, Window};
use crate::xwayland::wm::atoms::Atoms;

impl State {
    pub(crate) fn sync_xwayland(&mut self) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let atoms = wm.atoms;
        let mut stack = Vec::with_capacity(wm.stack.len());
        for window in &self.windows.stack {
            let Shell::X11(id) = window.shell else {
                continue;
            };
            let Some(x11) = wm.windows.get(&id).filter(|_| window.mapped) else {
                continue;
            };
            stack.push(id);
            let rect = x11.properties.outer(Rect::new(
                window.position.0,
                window.position.1,
                window.size.0,
                window.size.1,
            ));
            if x11.geometry != rect {
                wm.configure(id, rect);
            }
            wm.set_net_state(id, net_state(&atoms, window));
        }
        let focus = self
            .windows
            .focused
            .as_ref()
            .and_then(|focused| self.windows.window(focused))
            .filter(|window| window.visible())
            .and_then(|window| match window.shell {
                Shell::X11(id) => Some(id),
                Shell::Xdg { .. } => None,
            });
        if focus != wm.focus {
            wm.set_focus(focus);
        }
        if stack != wm.stack {
            wm.restack(stack);
        }
        let _ = wm.connection.flush();
    }
}

fn net_state(atoms: &Atoms, window: &Window) -> Vec<u32> {
    [
        (window.maximized, atoms._NET_WM_STATE_MAXIMIZED_VERT),
        (window.maximized, atoms._NET_WM_STATE_MAXIMIZED_HORZ),
        (window.fullscreen, atoms._NET_WM_STATE_FULLSCREEN),
        (window.minimized, atoms._NET_WM_STATE_HIDDEN),
        (window.activated, atoms._NET_WM_STATE_FOCUSED),
        (window.urgent, atoms._NET_WM_STATE_DEMANDS_ATTENTION),
    ]
    .into_iter()
    .filter_map(|(enabled, atom)| enabled.then_some(atom))
    .collect()
}
