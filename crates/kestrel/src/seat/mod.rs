mod constraint;
mod corners;
mod drag;
mod gesture;
mod idle;
mod insert;
mod keyboard;
mod pointer;
mod sources;
mod strikes;
pub(crate) use strikes::Strikes;
mod swipe;
mod tablet;
mod touch;

pub(crate) use constraint::{Bound, Constraint, Motion};
pub(crate) use corners::Corners;
pub(crate) use drag::Drag;
pub(crate) use gesture::Gestures;
pub(crate) use idle::Idle;
pub(crate) use pointer::AxisEvent;
pub(crate) use sources::{Ibus, InputSources, KeyboardRequest};
pub(crate) use swipe::ShellSwipe;
pub(crate) use tablet::{PadObjects, Tablets};
pub(crate) use touch::Touch;

use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Mutex;
use wayland_protocols::wp::relative_pointer::zv1::server::zwp_relative_pointer_v1::ZwpRelativePointerV1;

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_source_v1::ExtDataControlSourceV1,
};
use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};

use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::{
    wl_data_device::WlDataDevice, wl_data_source::WlDataSource, wl_keyboard::WlKeyboard,
    wl_pointer::WlPointer, wl_seat::WlSeat,
};

use crate::state::{CursorRequest, State};
use crate::windows::Edge;

pub(crate) const DEFAULT_SHAPE: u32 = 1;
const PROGRESS_SHAPE: u32 = 5;
pub(crate) const PEN_SHAPE: u32 = 0x100;

#[derive(Clone, PartialEq)]
pub(crate) enum Cursor {
    Shape(u32),
    Surface {
        surface: ObjectId,
        hotspot: (i32, i32),
        base_offset: (i32, i32),
    },
    Hidden,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Board {
    Clipboard,
    Primary,
}

#[derive(Clone, PartialEq)]
pub(crate) enum Selection {
    Client(WlDataSource),
    Primary(ZwpPrimarySelectionSourceV1),
    Control(ExtDataControlSourceV1),
    X11(Vec<String>),
}

impl Selection {
    pub(crate) fn mime_types(&self) -> Vec<String> {
        match self {
            Self::Client(source) => source
                .data::<std::sync::Mutex<crate::wayland::seat::SourceData>>()
                .map_or_else(Vec::new, |data| {
                    data.lock()
                        .expect("source locks are never poisoned")
                        .mime_types
                        .clone()
                }),
            Self::Primary(source) => Self::offered(source),
            Self::Control(source) => Self::offered(source),
            Self::X11(mime_types) => mime_types.clone(),
        }
    }

    fn offered(source: &impl Resource) -> Vec<String> {
        source
            .data::<Mutex<Vec<String>>>()
            .map_or_else(Vec::new, |mime_types| {
                mime_types
                    .lock()
                    .expect("source locks are never poisoned")
                    .clone()
            })
    }

    pub(crate) fn send(&self, mime_type: String, fd: BorrowedFd<'_>) {
        match self {
            Self::Client(source) if source.is_alive() => source.send(mime_type, fd),
            Self::Primary(source) if source.is_alive() => source.send(mime_type, fd),
            Self::Control(source) if source.is_alive() => source.send(mime_type, fd),
            _ => {}
        }
    }
}

pub(crate) struct Keymap {
    pub(crate) format: u32,
    pub(crate) fd: OwnedFd,
    pub(crate) size: u32,
}

pub(crate) struct Seat {
    insertion: Option<insert::Insertion>,
    pub(crate) strikes: strikes::Strikes,
    pub(crate) seats: Vec<WlSeat>,
    pub(crate) pointers: Vec<WlPointer>,
    pub(crate) touch: Touch,
    pub(crate) gestures: Gestures,
    pub(crate) keyboards: Vec<WlKeyboard>,
    pub(crate) position: (f64, f64),
    pub(crate) moved_at: u32,
    pub(crate) pointer_focus: Option<ObjectId>,
    pub(crate) busy: bool,
    pub(crate) buttons: u32,
    pub(crate) keyboard_focus: Option<ObjectId>,
    pub(crate) keymap: Option<Keymap>,
    pub(crate) modifiers: [u32; 4],
    pub(crate) pressed: Vec<u32>,
    pub(crate) swallowed: Vec<u32>,
    pub(crate) edge: Option<Edge>,
    pub(crate) repeat: (i32, i32),
    pub(crate) cursor: Cursor,
    pub(crate) pointer_cursor: Option<Cursor>,
    pub(crate) data_devices: Vec<WlDataDevice>,
    pub(crate) selection: Option<Selection>,
    pub(crate) primary_devices: Vec<ZwpPrimarySelectionDeviceV1>,
    pub(crate) primary: Option<Selection>,
    pub(crate) control_devices: Vec<ExtDataControlDeviceV1>,
    pub(crate) drag: Option<Drag>,
    pub(crate) relative_pointers: Vec<ZwpRelativePointerV1>,
    pub(crate) constraints: Vec<Constraint>,
    pub(crate) host_position: Option<(f64, f64)>,
}

impl Seat {
    pub(crate) fn new(repeat: (i32, i32)) -> Self {
        Self {
            seats: Vec::new(),
            pointers: Vec::new(),
            touch: Touch::default(),
            gestures: Gestures::default(),
            keyboards: Vec::new(),
            position: (0.0, 0.0),
            moved_at: 0,
            pointer_focus: None,
            busy: false,
            buttons: 0,
            keyboard_focus: None,
            insertion: None,
            keymap: None,
            modifiers: [0; 4],
            pressed: Vec::new(),
            strikes: strikes::Strikes::default(),
            swallowed: Vec::new(),
            edge: None,
            repeat,
            cursor: Cursor::Shape(DEFAULT_SHAPE),
            pointer_cursor: None,
            data_devices: Vec::new(),
            selection: None,
            primary_devices: Vec::new(),
            primary: None,
            control_devices: Vec::new(),
            drag: None,
            relative_pointers: Vec::new(),
            constraints: Vec::new(),
            host_position: None,
        }
    }

    pub(crate) fn board(&self, board: Board) -> &Option<Selection> {
        match board {
            Board::Clipboard => &self.selection,
            Board::Primary => &self.primary,
        }
    }

    fn board_mut(&mut self, board: Board) -> &mut Option<Selection> {
        match board {
            Board::Clipboard => &mut self.selection,
            Board::Primary => &mut self.primary,
        }
    }

    pub(crate) fn replace_selection(
        &mut self,
        board: Board,
        selection: Option<Selection>,
    ) -> Option<Selection> {
        std::mem::replace(self.board_mut(board), selection)
    }

    pub(crate) fn pointers_for(&self, surface: &ObjectId) -> impl Iterator<Item = &WlPointer> {
        self.pointers
            .iter()
            .filter(move |pointer| pointer.id().same_client_as(surface))
    }

    pub(crate) fn keyboards_for(&self, surface: &ObjectId) -> impl Iterator<Item = &WlKeyboard> {
        self.keyboards
            .iter()
            .filter(move |keyboard| keyboard.id().same_client_as(surface))
    }
}

impl State {
    pub(crate) fn dragging(&self) -> bool {
        self.seat.drag.as_ref().is_some_and(|drag| !drag.dropped)
    }

    pub(crate) fn seat_cursor_request(&self) -> CursorRequest {
        cursor_request(&self.seat.cursor, self.seat.busy)
    }

    pub(crate) fn refresh_cursor(&mut self) {
        let wanted = self
            .seat
            .pointer_cursor
            .clone()
            .unwrap_or_else(|| self.seat.cursor.clone());
        self.set_cursor(wanted);
    }

    fn over_app(&self) -> bool {
        self.seat.pointer_focus.as_ref().is_some_and(|focus| {
            let root = self.windows.root_of(&self.root_surface(focus));
            self.windows.window(&root).is_some()
        })
    }

    pub(crate) fn set_cursor(&mut self, cursor: Cursor) {
        match &mut self.seat.pointer_cursor {
            Some(wanted) => {
                let hidden = cursor == Cursor::Hidden;
                *wanted = cursor;
                self.show_pen_cursor(hidden);
            }
            None => self.show_cursor(cursor),
        }
    }

    pub(crate) fn show_pen_cursor(&mut self, hidden: bool) {
        if self.seat.pointer_cursor.is_none() {
            self.seat.pointer_cursor = Some(self.seat.cursor.clone());
        }
        self.show_cursor(if hidden {
            Cursor::Hidden
        } else {
            Cursor::Shape(PEN_SHAPE)
        });
    }

    pub(crate) fn hide_pen_cursor(&mut self) {
        if let Some(cursor) = self.seat.pointer_cursor.take() {
            self.show_cursor(cursor);
        }
    }

    fn show_cursor(&mut self, cursor: Cursor) {
        let busy = cursor == Cursor::Shape(DEFAULT_SHAPE)
            && self.activation.launches.any()
            && !self.over_app();
        if self.seat.cursor == cursor && self.seat.busy == busy {
            return;
        }
        self.seat.busy = busy;
        let was_surface = matches!(self.seat.cursor, Cursor::Surface { .. });
        self.cursor_requests.push(cursor_request(&cursor, busy));
        if was_surface || matches!(cursor, Cursor::Surface { .. }) {
            self.damaged = true;
        }
        self.seat.cursor = cursor;
        self.cursor_image_changed();
    }

    pub(crate) fn cursor_committed(&mut self, id: &ObjectId) {
        if matches!(&self.seat.cursor, Cursor::Surface { surface, .. } if surface == id) {
            self.cursor_requests.push(CursorRequest::Surface);
        }
    }

    pub(crate) fn seat_forget(&mut self, id: &ObjectId) {
        self.drag_forget(id);
        self.touch_forget(id);
        self.gesture_forget(id);
        self.constraints_forget(id);
        if self.seat.pointer_focus.as_ref() == Some(id) {
            self.seat.pointer_focus = None;
            self.set_cursor(Cursor::Shape(DEFAULT_SHAPE));
        }
        if self.seat.keyboard_focus.as_ref() == Some(id) {
            self.seat.keyboard_focus = None;
            self.text_focus_moved(Some(id), None);
        }
        if matches!(&self.seat.cursor, Cursor::Surface { surface, .. } if surface == id) {
            self.set_cursor(Cursor::Shape(DEFAULT_SHAPE));
        }
        if matches!(&self.seat.pointer_cursor, Some(Cursor::Surface { surface, .. }) if surface == id)
        {
            self.seat.pointer_cursor = Some(Cursor::Shape(DEFAULT_SHAPE));
        }
        self.tablet_forget(id);
    }
}

fn cursor_request(cursor: &Cursor, busy: bool) -> CursorRequest {
    match cursor {
        Cursor::Shape(_) if busy => CursorRequest::CursorShape(PROGRESS_SHAPE),
        Cursor::Shape(shape) => CursorRequest::CursorShape(*shape),
        Cursor::Surface { .. } => CursorRequest::Surface,
        Cursor::Hidden => CursorRequest::HideCursor,
    }
}
