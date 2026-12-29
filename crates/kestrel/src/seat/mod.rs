mod clipboard;
mod drag;
mod gesture;
mod idle;
mod keyboard;
mod pointer;
mod sources;
mod tablet;
mod touch;

pub(crate) use drag::{Drag, DragSource, Target};
pub(crate) use gesture::{Gestures, ShellSwipe};
pub(crate) use idle::Idle;
pub(crate) use keyboard::{Strikes, send_keymap};
pub(crate) use pointer::{AxisEvent, Bound, Constraint, Corners, Motion};
pub(crate) use sources::{Ibus, InputSources, KeyboardRequest};
pub(crate) use tablet::{PadObjects, Tablets};
pub(crate) use touch::Touch;

use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Mutex;
use wayland_protocols::wp::relative_pointer::zv1::server::zwp_relative_pointer_v1::ZwpRelativePointerV1;

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_source_v1::ExtDataControlSourceV1,
};

use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::{
    wl_data_device::WlDataDevice,
    wl_data_source::WlDataSource,
    wl_keyboard::{KeymapFormat, WlKeyboard},
    wl_pointer::WlPointer,
    wl_seat::WlSeat,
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

#[derive(Clone, PartialEq)]
pub(crate) enum Selection {
    Saved(clipboard::Saved),
    Client(WlDataSource),
    Control(ExtDataControlSourceV1),
    X11(u64, Vec<String>),
    X11Drag(Vec<String>),
}

impl Selection {
    pub(crate) fn retire(self) {
        match self {
            Self::Client(source) => source.cancelled(),
            Self::Control(source) => source.cancelled(),
            Self::Saved(data) => data.retire(),
            Self::X11(..) | Self::X11Drag(_) => {}
        }
    }

    pub(crate) fn mime_types(&self) -> Vec<String> {
        match self {
            Self::Saved(data) => data.formats(),
            Self::Client(source) => source
                .data::<std::sync::Mutex<crate::wayland::seat::SourceData>>()
                .map_or_else(Vec::new, |data| {
                    data.lock()
                        .expect("source locks are never poisoned")
                        .mime_types
                        .clone()
                }),
            Self::Control(source) => Self::offered(source),
            Self::X11(_, mime_types) | Self::X11Drag(mime_types) => mime_types.clone(),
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
            Self::Saved(data) => data.send(mime_type, fd),
            Self::Client(source) if source.is_alive() => source.send(mime_type, fd),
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

impl Keymap {
    pub(crate) fn known_format(&self) -> KeymapFormat {
        KeymapFormat::try_from(self.format).unwrap_or(KeymapFormat::XkbV1)
    }
}

pub(crate) struct Seat {
    pub(crate) borrowed: Option<ObjectId>,
    insertion: Option<keyboard::Insertion>,
    inserted: Vec<char>,
    pub(crate) strikes: Strikes,
    pub(crate) seats: Vec<WlSeat>,
    pub(crate) pointers: Vec<WlPointer>,
    pub(crate) smooth_axis: bool,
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
    pub(crate) control_devices: Vec<ExtDataControlDeviceV1>,
    pub(crate) drag: Option<Drag>,
    pub(crate) relative_pointers: Vec<ZwpRelativePointerV1>,
    pub(crate) constraints: Vec<Constraint>,
    pub(crate) host_position: Option<(f64, f64)>,
    pub(crate) outside_host: bool,
}

impl Seat {
    pub(crate) fn new(repeat: (i32, i32)) -> Self {
        Self {
            seats: Vec::new(),
            pointers: Vec::new(),
            smooth_axis: false,
            touch: Touch::default(),
            gestures: Gestures::default(),
            keyboards: Vec::new(),
            position: (0.0, 0.0),
            moved_at: 0,
            borrowed: None,
            pointer_focus: None,
            busy: false,
            buttons: 0,
            keyboard_focus: None,
            insertion: None,
            inserted: Vec::new(),
            keymap: None,
            modifiers: [0; 4],
            pressed: Vec::new(),
            strikes: Strikes::default(),
            swallowed: Vec::new(),
            edge: None,
            repeat,
            cursor: Cursor::Shape(DEFAULT_SHAPE),
            pointer_cursor: None,
            data_devices: Vec::new(),
            selection: None,
            control_devices: Vec::new(),
            drag: None,
            relative_pointers: Vec::new(),
            constraints: Vec::new(),
            host_position: None,
            outside_host: false,
        }
    }

    pub(crate) fn borrowed_by_agent(&self, id: &ObjectId) -> bool {
        self.borrowed
            .as_ref()
            .is_some_and(|window| window.same_client_as(id))
    }

    pub(crate) fn pointers_for(&self, surface: &ObjectId) -> impl Iterator<Item = &WlPointer> {
        self.pointers.iter().filter(move |pointer| {
            !self.borrowed_by_agent(surface) && pointer.id().same_client_as(surface)
        })
    }

    pub(crate) fn attached<'a, T: Resource + 'static>(
        &'a self,
        devices: &'a [T],
        surface: &'a ObjectId,
    ) -> impl Iterator<Item = &'a T> {
        devices.iter().filter(move |device| {
            device.id().same_client_as(surface)
                && device
                    .data::<WlPointer>()
                    .is_some_and(|pointer| self.pointers.contains(pointer))
        })
    }

    pub(crate) fn keyboards_for(&self, surface: &ObjectId) -> impl Iterator<Item = &WlKeyboard> {
        self.keyboards.iter().filter(move |keyboard| {
            !self.borrowed_by_agent(surface) && keyboard.id().same_client_as(surface)
        })
    }
}

impl State {
    pub(crate) fn dragging(&self) -> bool {
        self.seat.drag.as_ref().is_some_and(|drag| !drag.dropped)
    }

    pub(crate) fn touch_drag(&self) -> Option<i32> {
        self.seat.drag.as_ref().filter(|drag| !drag.dropped)?.slot
    }

    pub(crate) fn pointer_dragging(&self) -> bool {
        self.dragging() && self.touch_drag().is_none()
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
        let given = &self.xwayland.cursors.given;
        if given.as_ref().is_some_and(|given| given.surface == *id) {
            self.show_x11_cursor();
        }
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
