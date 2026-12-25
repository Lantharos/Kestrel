use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use x11rb::CURRENT_TIME;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};
use x11rb::wrapper::ConnectionExt as _;

use crate::seat::{DragSource, Selection, Target};
use crate::state::State;
use crate::xwayland::selection::NONE;
use crate::xwayland::selection::drag::{ACCEPTED, MORE_TYPES, VERSION};
use crate::xwayland::wm::Wm;

const TYPES_IN_ENTER: usize = 3;
const OUTCOME_SINCE: u32 = 5;

pub(super) struct Over {
    window: u32,
    version: u32,
    waiting: bool,
    next: Option<[u32; 5]>,
    dropped: bool,
}

impl Wm {
    fn drag_version(&self, window: u32) -> Option<u32> {
        self.connection
            .get_property(false, window, self.atoms.XdndAware, AtomEnum::ANY, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .map(|version| version.min(VERSION))
    }

    fn enter_window(&mut self, window: u32, source: &DragSource) {
        let Some(version) = self.drag_version(window) else {
            return;
        };
        let types: Vec<u32> = source
            .offer()
            .mime_types()
            .iter()
            .filter_map(|mime_type| self.target_of(mime_type))
            .collect();
        if !std::mem::replace(&mut self.selections.drags.owned, true) {
            let _ = self.connection.set_selection_owner(
                self.window,
                self.atoms.XdndSelection,
                CURRENT_TIME,
            );
        }
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            self.window,
            self.atoms.XdndTypeList,
            AtomEnum::ATOM,
            &types,
        );
        let actions: Vec<u32> = [DndAction::Copy, DndAction::Move, DndAction::Ask]
            .into_iter()
            .filter(|&action| source.actions().contains(action))
            .map(|action| self.atoms.action(action))
            .collect();
        let _ = self.connection.change_property32(
            PropMode::REPLACE,
            self.window,
            self.atoms.XdndActionList,
            AtomEnum::ATOM,
            &actions,
        );
        let more = if types.len() > TYPES_IN_ENTER {
            MORE_TYPES
        } else {
            0
        };
        let listed = |index: usize| types.get(index).copied().unwrap_or(NONE);
        self.tell(
            window,
            self.atoms.XdndEnter,
            [
                self.window,
                version << 24 | more,
                listed(0),
                listed(1),
                listed(2),
            ],
        );
        self.selections.drags.over = Some(Over {
            window,
            version,
            waiting: false,
            next: None,
            dropped: false,
        });
    }

    pub(super) fn leave_window(&mut self) {
        if let Some(over) = self.selections.drags.over.take()
            && !over.dropped
        {
            self.tell(over.window, self.atoms.XdndLeave, [self.window, 0, 0, 0, 0]);
        }
    }
}

impl State {
    pub(crate) fn enter_x11_target(&mut self, surface: &ObjectId) -> bool {
        if !self
            .surfaces
            .get(surface)
            .is_some_and(|surface| surface.xwayland)
        {
            return false;
        }
        let Some(drag) = &mut self.seat.drag else {
            return true;
        };
        let (Some(source @ DragSource::Client(_)), Some(wm)) =
            (&drag.source, &mut self.xwayland.wm)
        else {
            return true;
        };
        let window = wm
            .windows
            .iter()
            .find(|(_, window)| window.surface.as_ref() == Some(surface))
            .map(|(&id, _)| id);
        if let Some(window) = window {
            wm.enter_window(window, source);
        }
        drag.target = Some(Target::new(surface.clone(), Vec::new(), Vec::new()));
        true
    }

    pub(crate) fn move_over_x11(&mut self, time: u32, (x, y): (f64, f64)) {
        let (Some(drag), Some(wm)) = (&self.seat.drag, &mut self.xwayland.wm) else {
            return;
        };
        let Some(over) = &mut wm.selections.drags.over else {
            return;
        };
        let Some(window) = wm.windows.get(&over.window) else {
            return;
        };
        let x = window.geometry.x0 + x as i32;
        let y = window.geometry.y0 + y as i32;
        let position = [
            wm.window,
            0,
            (x as u32 & 0xffff) << 16 | (y as u32 & 0xffff),
            time,
            wm.atoms.action(drag.source_actions()),
        ];
        if over.waiting {
            over.next = Some(position);
            return;
        }
        over.waiting = true;
        let window = over.window;
        wm.tell(window, wm.atoms.XdndPosition, position);
    }

    pub(crate) fn leave_x11_target(&mut self) {
        if let Some(wm) = &mut self.xwayland.wm {
            wm.leave_window();
        }
    }

    pub(super) fn x11_target_answered(&mut self, data: [u32; 5]) {
        let (Some(drag), Some(wm)) = (&mut self.seat.drag, &mut self.xwayland.wm) else {
            return;
        };
        let Some(over) = wm
            .selections
            .drags
            .over
            .as_mut()
            .filter(|over| over.window == data[0] && !over.dropped)
        else {
            return;
        };
        over.waiting = false;
        if let Some(position) = over.next.take() {
            over.waiting = true;
            let window = over.window;
            wm.tell(window, wm.atoms.XdndPosition, position);
        }
        let (Some(source), Some(target)) = (&drag.source, &mut drag.target) else {
            return;
        };
        let action = if data[1] & ACCEPTED != 0 {
            wm.atoms.named_action(data[4]) & source.actions()
        } else {
            DndAction::empty()
        };
        let accepted = source
            .offer()
            .mime_types()
            .into_iter()
            .next()
            .filter(|_| !action.is_empty());
        if target.accepted != accepted {
            target.accepted.clone_from(&accepted);
            source.target(accepted);
        }
        if target.chosen != action {
            target.chosen = action;
            source.action(action);
        }
    }

    pub(crate) fn drop_on_x11(&mut self) {
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        let Some(over) = &mut wm.selections.drags.over else {
            return;
        };
        over.dropped = true;
        let window = over.window;
        if let Some(position) = over.next.take() {
            wm.tell(window, wm.atoms.XdndPosition, position);
        }
        wm.tell(
            window,
            wm.atoms.XdndDrop,
            [wm.window, 0, self.seat.moved_at, 0, 0],
        );
    }

    pub(super) fn x11_target_finished(&mut self, data: [u32; 5]) {
        let Some(wm) = &self.xwayland.wm else {
            return;
        };
        let over = wm.selections.drags.over.as_ref();
        if let Some(over) = over.filter(|over| over.window == data[0] && over.dropped) {
            let reports_outcome = over.version >= OUTCOME_SINCE;
            self.finish_over_x11(!reports_outcome || data[1] & ACCEPTED != 0);
        }
    }

    pub(crate) fn finish_over_x11(&mut self, performed: bool) {
        if let Some(source) = self
            .seat
            .drag
            .as_ref()
            .and_then(|drag| drag.source.as_ref())
        {
            if performed {
                source.finished();
            } else {
                source.cancelled();
            }
        }
        self.end_drag(performed);
    }

    pub(crate) fn dragged_over_x11(&self) -> Option<Selection> {
        self.xwayland.wm.as_ref()?.selections.drags.over.as_ref()?;
        self.seat
            .drag
            .as_ref()?
            .source
            .as_ref()
            .map(DragSource::offer)
    }
}
