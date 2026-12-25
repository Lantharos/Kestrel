use wayland_server::backend::ObjectId;
use x11rb::properties::{WmClass, WmHints, WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, GetPropertyReply};

use crate::rect::Rect;
use crate::windows::{Class, Identity};
use crate::xwayland::scale::Space;
use crate::xwayland::wm::Wm;
use crate::xwayland::wm::atoms::Atoms;

const MOTIF_DECORATIONS: u32 = 2;
const TEXT_LIMIT: usize = 512;

pub(crate) struct X11Window {
    pub(crate) override_redirect: bool,
    pub(crate) geometry: Rect,
    pub(crate) serial: Option<u64>,
    pub(crate) surface: Option<ObjectId>,
    pub(crate) properties: Properties,
    pub(crate) identity: Option<Identity>,
    pub(crate) wants: Wants,
    pub(crate) edges: Option<u32>,
    pub(crate) net_state: Vec<u32>,
}

impl X11Window {
    pub(crate) fn new(override_redirect: bool, geometry: Rect) -> Self {
        Self {
            override_redirect,
            geometry,
            serial: None,
            surface: None,
            properties: Properties::default(),
            identity: None,
            wants: Wants::default(),
            net_state: Vec::new(),
            edges: None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Wants {
    pub(crate) maximized: bool,
    pub(crate) fullscreen: bool,
    pub(crate) modal: bool,
    pub(crate) above: bool,
}

impl Wants {
    pub(crate) fn asked(self, names: &[u32], atoms: &Atoms, wanted: impl Fn(bool) -> bool) -> Self {
        let named = |name: u32| names.contains(&name);
        let choose = |named: bool, current: bool| if named { wanted(current) } else { current };
        Self {
            maximized: choose(
                named(atoms._NET_WM_STATE_MAXIMIZED_VERT)
                    || named(atoms._NET_WM_STATE_MAXIMIZED_HORZ),
                self.maximized,
            ),
            fullscreen: choose(named(atoms._NET_WM_STATE_FULLSCREEN), self.fullscreen),
            modal: choose(named(atoms._NET_WM_STATE_MODAL), self.modal),
            above: choose(named(atoms._NET_WM_STATE_ABOVE), self.above),
        }
    }
}

pub(crate) struct Logical {
    pub(crate) inner: Rect,
    pub(crate) geometry: Option<Rect>,
    pub(crate) increment: (i32, i32),
    pub(crate) base: (i32, i32),
    pub(crate) min_size: (i32, i32),
    pub(crate) max_size: (i32, i32),
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Properties {
    pub(crate) title: String,
    pub(crate) net_name: bool,
    pub(crate) class: Class,
    pub(crate) decorations: bool,
    pub(crate) normal: bool,
    pub(crate) dialog: bool,
    pub(crate) utility: bool,
    pub(crate) delete: bool,
    pub(crate) take_focus: bool,
    pub(crate) ping: bool,
    pub(crate) input: bool,
    pub(crate) urgent: bool,
    pub(crate) increment: (i32, i32),
    pub(crate) base: (i32, i32),
    pub(crate) min_size: (i32, i32),
    pub(crate) max_size: (i32, i32),
    pub(crate) positioned: bool,
    pub(crate) margins: [i32; 4],
    pub(crate) group: Option<u32>,
    pub(crate) startup: Option<String>,
    pub(crate) transient_for: Option<u32>,
}

impl Properties {
    pub(crate) fn framed(&self) -> bool {
        self.decorations && self.normal
    }

    pub(crate) fn outer(&self, inner: Rect) -> Rect {
        let [left, right, top, bottom] = self.margins;
        Rect::new(
            inner.x0 - left,
            inner.y0 - top,
            inner.width() + left + right,
            inner.height() + top + bottom,
        )
    }

    pub(crate) fn inner(&self, outer: Rect) -> Rect {
        let [left, right, top, bottom] = self.margins;
        Rect::new(
            outer.x0 + left,
            outer.y0 + top,
            outer.width() - left - right,
            outer.height() - top - bottom,
        )
    }

    pub(crate) fn logical(&self, outer: Rect, space: Space) -> Logical {
        Logical {
            inner: space.logical_rect(self.inner(outer)),
            geometry: self
                .geometry(outer)
                .map(|geometry| Space::uniform(space.density).logical_rect(geometry)),
            increment: space.logical_size(self.increment),
            base: space.logical_size(self.base),
            min_size: space.logical_size(self.min_size),
            max_size: space.logical_size(self.max_size),
        }
    }

    fn geometry(&self, outer: Rect) -> Option<Rect> {
        let inner = self.inner(outer);
        (self.margins != [0; 4]).then(|| {
            Rect::new(
                inner.x0 - outer.x0,
                inner.y0 - outer.y0,
                inner.width(),
                inner.height(),
            )
        })
    }
}

fn text(value: &[u8]) -> String {
    let ended = value
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(value.len());
    let mut text = String::from_utf8_lossy(&value[..ended]).into_owned();
    text.truncate(text.floor_char_boundary(TEXT_LIMIT));
    text
}

impl Wm {
    pub(crate) fn read_all(&self, window: u32) -> Properties {
        let mut properties = Properties {
            decorations: true,
            normal: true,
            dialog: false,
            utility: false,
            input: true,
            ..Properties::default()
        };
        for atom in [
            AtomEnum::WM_NAME.into(),
            self.atoms._NET_WM_NAME,
            AtomEnum::WM_CLASS.into(),
            AtomEnum::WM_HINTS.into(),
            AtomEnum::WM_NORMAL_HINTS.into(),
            AtomEnum::WM_TRANSIENT_FOR.into(),
            self.atoms.WM_PROTOCOLS,
            self.atoms._MOTIF_WM_HINTS,
            self.atoms._NET_WM_WINDOW_TYPE,
            self.atoms._GTK_FRAME_EXTENTS,
            self.atoms._GTK_APPLICATION_ID,
            self.atoms._NET_STARTUP_ID,
        ] {
            self.read(window, atom, &mut properties);
        }
        properties
    }

    pub(crate) fn read(&self, window: u32, atom: u32, properties: &mut Properties) {
        let atoms = &self.atoms;
        match atom {
            atom if atom == u32::from(AtomEnum::WM_NAME) => {
                if !properties.net_name
                    && let Some(reply) = self.property(window, atom)
                {
                    properties.title = text(&reply.value);
                }
            }
            atom if atom == atoms._NET_WM_NAME => {
                if let Some(reply) = self.property(window, atom) {
                    properties.net_name = true;
                    properties.title = text(&reply.value);
                }
            }
            atom if atom == u32::from(AtomEnum::WM_CLASS) => {
                if let Some(class) = WmClass::get(&self.connection, window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok().flatten())
                {
                    properties.class.instance = text(class.instance());
                    properties.class.class = text(class.class());
                }
            }
            atom if atom == u32::from(AtomEnum::WM_HINTS) => {
                if let Some(hints) = WmHints::get(&self.connection, window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok().flatten())
                {
                    properties.input = hints.input.unwrap_or(true);
                    properties.urgent = hints.urgent;
                    properties.group = hints.window_group;
                }
            }
            atom if atom == u32::from(AtomEnum::WM_NORMAL_HINTS) => {
                if let Some(hints) = WmSizeHints::get_normal_hints(&self.connection, window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok().flatten())
                {
                    properties.min_size = hints.min_size.unwrap_or((0, 0));
                    properties.increment = hints.size_increment.unwrap_or_default();
                    properties.base = hints.base_size.unwrap_or(properties.min_size);
                    properties.max_size = hints.max_size.unwrap_or((0, 0));
                    properties.positioned = matches!(
                        hints.position,
                        Some((WmSizeHintsSpecification::UserSpecified, ..))
                            | Some((WmSizeHintsSpecification::ProgramSpecified, ..))
                    );
                }
            }
            atom if atom == u32::from(AtomEnum::WM_TRANSIENT_FOR) => {
                properties.transient_for = self.atoms_of(window, atom).first().copied();
            }
            atom if atom == atoms.WM_PROTOCOLS => {
                let protocols = self.atoms_of(window, atom);
                properties.delete = protocols.contains(&atoms.WM_DELETE_WINDOW);
                properties.take_focus = protocols.contains(&atoms.WM_TAKE_FOCUS);
                properties.ping = protocols.contains(&atoms._NET_WM_PING);
            }
            atom if atom == atoms._MOTIF_WM_HINTS => {
                let hints: Vec<u32> = self
                    .property(window, atom)
                    .and_then(|reply| reply.value32().map(Iterator::collect))
                    .unwrap_or_default();
                properties.decorations = match hints.as_slice() {
                    [flags, _, decorations, ..] if flags & MOTIF_DECORATIONS != 0 => {
                        *decorations != 0
                    }
                    _ => true,
                };
            }
            atom if atom == atoms._NET_WM_WINDOW_TYPE => {
                let kind = self.atoms_of(window, atom).first().copied();
                properties.dialog = kind == Some(atoms._NET_WM_WINDOW_TYPE_DIALOG);
                properties.utility = kind == Some(atoms._NET_WM_WINDOW_TYPE_UTILITY);
                properties.normal = properties.dialog
                    || kind.is_none_or(|kind| kind == atoms._NET_WM_WINDOW_TYPE_NORMAL);
            }
            atom if atom == atoms._GTK_FRAME_EXTENTS => {
                properties.margins = match self.atoms_of(window, atom)[..] {
                    [left, right, top, bottom] => {
                        [left, right, top, bottom].map(|margin| margin as i32)
                    }
                    _ => [0; 4],
                };
            }
            atom if atom == atoms._GTK_APPLICATION_ID => {
                properties.class.application =
                    self.property(window, atom).map(|reply| text(&reply.value));
            }
            atom if atom == atoms._NET_STARTUP_ID => {
                properties.startup = [Some(window), properties.group]
                    .into_iter()
                    .flatten()
                    .find_map(|window| self.property(window, atom))
                    .map(|reply| text(&reply.value));
            }
            _ => {}
        }
    }

    pub(crate) fn is_drag_icon(&self, window: u32) -> bool {
        self.atoms_of(window, self.atoms._NET_WM_WINDOW_TYPE)
            .contains(&self.atoms._NET_WM_WINDOW_TYPE_DND)
    }

    fn property(&self, window: u32, atom: u32) -> Option<GetPropertyReply> {
        self.connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, 4096)
            .ok()?
            .reply()
            .ok()
            .filter(|reply| reply.format != 0)
    }

    fn atoms_of(&self, window: u32, atom: u32) -> Vec<u32> {
        self.property(window, atom)
            .and_then(|reply| reply.value32().map(Iterator::collect))
            .unwrap_or_default()
    }
}
