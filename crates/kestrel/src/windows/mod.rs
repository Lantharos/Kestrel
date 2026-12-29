mod alive;
mod chrome;
mod effects;
mod family;
mod focus;
mod grab;
mod identity;
mod layer;
mod place;
mod popup;
mod toplevel;
mod video;

use wayland_protocols::xdg::shell::server::{
    xdg_popup::XdgPopup, xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel,
};
use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;
use wayland_server::backend::ObjectId;

pub(crate) use alive::{Alive, Pings};
pub(crate) use chrome::{Bar, Sheet, SheetColor, Tones};
pub(crate) use grab::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP, Edge, Grab, Resize, Snapped};
pub(crate) use identity::{Class, DesktopEntries, Identity, identify};
pub(crate) use layer::{
    KEYBOARD_EXCLUSIVE, KEYBOARD_ON_DEMAND, LAYER_BACKGROUND, LAYER_BOTTOM, LAYER_OVERLAY,
    LAYER_TOP, LayerState,
};
pub(crate) use popup::Positioner;

use crate::output::Home;
use crate::rect::Rect;
use crate::remote::AgentUse;
use crate::state::State;
use crate::surface::{Role, RoleChange};
use crate::wayland::toplevels::Listing;

pub(crate) enum Shell {
    Xdg {
        xdg_surface: XdgSurface,
        toplevel: XdgToplevel,
    },
    X11(u32),
}

pub(crate) struct Window {
    pub(crate) surface: ObjectId,
    pub(crate) opened: u32,
    pub(crate) shell: Shell,
    pub(crate) position: (i32, i32),
    pub(crate) geometry: Option<Rect>,
    pub(crate) requested_geometry: Option<Rect>,
    pub(crate) configured: bool,
    pub(crate) mapped: bool,
    pub(crate) maximized: bool,
    playback: video::Playback,
    player: Option<Rect>,
    pub(crate) fullscreen: bool,
    pub(crate) fullscreen_on: Option<u32>,
    pub(crate) activated: bool,
    focused_at: u64,
    pub(crate) suspended: bool,
    pub(crate) resize: Option<Resize>,
    pub(crate) size: (i32, i32),
    pub(crate) restore: Option<Rect>,
    pub(crate) snapped: Option<Snapped>,
    pub(crate) grid: grab::Grid,
    pub(crate) floating: Option<Rect>,
    pub(crate) parked: bool,
    pub(crate) tile_output: Option<u32>,
    pub(crate) home: Option<Home>,
    pub(crate) committed_size: (i32, i32),
    pub(crate) work_area: Option<(Rect, bool)>,
    pub(crate) min_size: (i32, i32),
    pub(crate) max_size: (i32, i32),
    pub(crate) minimized: bool,
    parent_minimized: bool,
    pub(crate) icon: Option<(ObjectId, Rect)>,
    pub(crate) listing: Listing,
    pub(crate) decorated: bool,
    pub(crate) always_on_top: bool,
    pub(crate) bar: Option<Bar>,
    pub(crate) urgent: bool,
    pub(crate) launched: Option<u64>,
    pub(crate) launch: Option<String>,
    pub(crate) requested: Option<(i32, i32)>,
    pub(crate) pid: Option<i32>,
    pub(crate) class: Option<Class>,
    pub(crate) game: bool,
    pub(crate) placement: Option<Placement>,
    pub(crate) alive: Alive,
    pub(crate) sheet: Option<Sheet>,
    pub(crate) tandem: bool,
    pub(crate) tandem_home: Option<u64>,
    pub(crate) tandem_paused: bool,
    pub(crate) agent_use: Option<AgentUse>,
    pub(crate) workspace: u64,
    pub(crate) sticky: bool,
    pub(crate) away: bool,
    pub(crate) parent: Option<ObjectId>,
    pub(crate) told: Option<(i32, u32)>,
    pub(crate) x11_dialog: bool,
    pub(crate) x11_utility: bool,
    pub(crate) modal: bool,
    pub(crate) parent_frame: Option<Rect>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Placement {
    pub(crate) skip_window_list: bool,
    pub(crate) keep_above: bool,
}

impl Window {
    pub(crate) fn new(surface: ObjectId, shell: Shell, opened: u32) -> Self {
        Self {
            surface,
            opened,
            shell,
            position: (0, 0),
            geometry: None,
            requested_geometry: None,
            configured: false,
            mapped: false,
            maximized: false,
            playback: Default::default(),
            player: None,
            fullscreen: false,
            fullscreen_on: None,
            activated: false,
            focused_at: 0,
            suspended: false,
            resize: None,
            size: (0, 0),
            restore: None,
            snapped: None,
            grid: grab::Grid::default(),
            floating: None,
            parked: false,
            tile_output: None,
            home: None,
            committed_size: (0, 0),
            work_area: None,
            min_size: (0, 0),
            max_size: (0, 0),
            minimized: false,
            parent_minimized: false,
            icon: None,
            listing: Listing {
                identifier: format!("kestrel-{opened}"),
                ..Listing::default()
            },
            decorated: false,
            always_on_top: false,
            bar: None,
            urgent: false,
            launched: None,
            launch: None,
            requested: None,
            pid: None,
            class: None,
            game: false,
            placement: None,
            alive: Alive::default(),
            sheet: None,
            tandem: false,
            tandem_home: None,
            tandem_paused: false,
            agent_use: None,
            workspace: 0,
            sticky: false,
            away: false,
            parent: None,
            told: None,
            x11_dialog: false,
            x11_utility: false,
            modal: false,
            parent_frame: None,
        }
    }

    pub(crate) fn visible(&self) -> bool {
        self.mapped && !self.hidden() && !self.away && !self.parked
    }

    pub(crate) fn hidden(&self) -> bool {
        self.minimized || self.parent_minimized
    }

    pub(crate) fn listed(&self) -> bool {
        !self
            .placement
            .is_some_and(|placement| placement.skip_window_list)
    }
}

pub(crate) struct Popup {
    pub(crate) surface: ObjectId,
    pub(crate) xdg_surface: XdgSurface,
    pub(crate) popup: XdgPopup,
    pub(crate) parent: Option<ObjectId>,
    pub(crate) positioner: Positioner,
    pub(crate) placement: Rect,
    pub(crate) pending_placements: Vec<(u32, Rect)>,
    pub(crate) geometry: Option<Rect>,
    pub(crate) requested_geometry: Option<Rect>,
    pub(crate) configured: bool,
    pub(crate) mapped: bool,
    pub(crate) grabbed: bool,
    pub(crate) handles_parent_press: bool,
    pub(crate) yields: bool,
    pub(crate) agent_grab: bool,
    pub(crate) shared_grab: bool,
    pub(crate) dismissed: bool,
}

impl Popup {
    pub(crate) fn holds_input(&self) -> bool {
        self.grabbed && self.mapped && !self.yields
    }

    pub(crate) fn apply_placement(&mut self, acked: u32) -> bool {
        let Some(index) = self
            .pending_placements
            .iter()
            .rposition(|&(serial, _)| serial == acked)
        else {
            return false;
        };
        let placement = self.pending_placements[index].1;
        self.pending_placements.drain(..=index);
        let moved = self.placement != placement;
        self.placement = placement;
        moved
    }
}

pub(crate) struct Unmanaged {
    pub(crate) surface: ObjectId,
    pub(crate) position: (i32, i32),
    pub(crate) drag_icon: bool,
}

pub(crate) struct LayerSurface {
    pub(crate) surface: ObjectId,
    pub(crate) resource: ZwlrLayerSurfaceV1,
    pub(crate) output: Option<u32>,
    pub(crate) roaming: bool,
    pub(crate) closed: bool,
    pub(crate) requested: LayerState,
    pub(crate) current: LayerState,
    pub(crate) rect: Rect,
    pub(crate) configured_size: Option<(i32, i32)>,
    pub(crate) origin: (i32, i32),
    /// Where it goes once it's drawn at a new size, by the serial it was asked with.
    pub(crate) moving: Vec<(u32, (i32, i32))>,
    pub(crate) committed: bool,
    pub(crate) mapped: bool,
    pub(crate) passive: bool,
    pub(crate) over_lock: bool,
}

#[derive(Default)]
pub(crate) struct Windows {
    pub(crate) stack: Vec<Window>,
    pub(crate) popups: Vec<Popup>,
    pub(crate) layers: Vec<LayerSurface>,
    pub(crate) unmanaged: Vec<Unmanaged>,
    pub(crate) focused: Option<ObjectId>,
    focuses: u64,
    pub(crate) focused_layer: Option<ObjectId>,
    pub(crate) grab: Option<Grab>,
    pub(crate) keyboard_grab: Option<grab::KeyboardGrab>,
    pub(crate) entries: DesktopEntries,
    pub(crate) lift: Option<(ObjectId, i32)>,
}

impl Windows {
    pub(crate) fn window(&self, surface: &ObjectId) -> Option<&Window> {
        self.stack.iter().find(|window| window.surface == *surface)
    }

    pub(crate) fn window_mut(&mut self, surface: &ObjectId) -> Option<&mut Window> {
        self.stack
            .iter_mut()
            .find(|window| window.surface == *surface)
    }

    pub(crate) fn popup(&self, surface: &ObjectId) -> Option<&Popup> {
        self.popups.iter().find(|popup| popup.surface == *surface)
    }

    pub(crate) fn popup_mut(&mut self, surface: &ObjectId) -> Option<&mut Popup> {
        self.popups
            .iter_mut()
            .find(|popup| popup.surface == *surface)
    }

    pub(crate) fn layer_mut(&mut self, surface: &ObjectId) -> Option<&mut LayerSurface> {
        self.layers
            .iter_mut()
            .find(|layer| layer.surface == *surface)
    }

    pub(crate) fn geometry_origin(&self, surface: &ObjectId) -> Option<(i32, i32)> {
        self.geometry_origin_depth(surface, 0)
    }

    fn geometry_origin_depth(&self, surface: &ObjectId, depth: usize) -> Option<(i32, i32)> {
        if depth >= 32 {
            return None;
        }
        if let Some(window) = self.window(surface) {
            return window.mapped.then_some(window.position);
        }
        if let Some(window) = self.window_of_bar(surface) {
            return window
                .mapped
                .then_some((window.position.0, window.position.1 - window.bar_height()));
        }
        if let Some((window, sheet)) = self.window_of_sheet(surface) {
            return window
                .mapped
                .then_some((window.position.0, window.position.1 + sheet.top));
        }
        if let Some(popup) = self.popup(surface) {
            let parent = self.geometry_origin_depth(popup.parent.as_ref()?, depth + 1)?;
            return popup.mapped.then_some((
                parent.0.saturating_add(popup.placement.x0),
                parent.1.saturating_add(popup.placement.y0),
            ));
        }
        if let Some(unmanaged) = self.unmanaged.iter().find(|item| item.surface == *surface) {
            return Some(unmanaged.position);
        }
        let layer = self.layers.iter().find(|layer| layer.surface == *surface)?;
        layer.mapped.then_some(layer.origin)
    }

    pub(crate) fn surface_origin(&self, surface: &ObjectId) -> Option<(i32, i32)> {
        let (x, y) = self.geometry_origin(surface)?;
        let geometry = self
            .window(surface)
            .and_then(|window| window.geometry)
            .or_else(|| self.popup(surface).and_then(|popup| popup.geometry));
        Some(match geometry {
            Some(geometry) => (x - geometry.x0, y - geometry.y0),
            None => (x, y),
        })
    }

    pub(crate) fn frame(
        &self,
        window: &Window,
        surfaces: &std::collections::HashMap<ObjectId, crate::surface::Surface>,
    ) -> Option<Rect> {
        let (width, height) = match window.geometry {
            Some(geometry) => (geometry.width(), geometry.height()),
            None => surfaces.get(&window.surface)?.size()?,
        };
        Some(Rect::new(
            window.position.0,
            window.position.1,
            width,
            height,
        ))
    }

    pub(crate) fn root_of(&self, surface: &ObjectId) -> ObjectId {
        let mut current = surface.clone();
        let mut depth = 0;
        while depth < 32
            && let Some(parent) = self.popup(&current).and_then(|popup| popup.parent.clone())
        {
            if parent == current {
                break;
            }
            current = parent;
            depth += 1;
        }
        match self
            .window_of_bar(&current)
            .or_else(|| self.window_of_sheet(&current).map(|(window, _)| window))
        {
            Some(window) => window.surface.clone(),
            None => current,
        }
    }

    pub(crate) fn popups_of<'a>(&'a self, root: &'a ObjectId) -> impl Iterator<Item = &'a Popup> {
        self.popups
            .iter()
            .filter(move |popup| popup.mapped && self.root_of(&popup.surface) == *root)
    }
}

impl State {
    pub(crate) fn role_committed(&mut self, id: &ObjectId, change: RoleChange, detached: bool) {
        let Some(role) = self.surfaces.get(id).map(|surface| surface.role) else {
            return;
        };
        match role {
            Role::Toplevel => self.toplevel_committed(id, change),
            Role::Popup => self.popup_committed(id, change),
            Role::Layer => self.layer_committed(id, change.layer, detached),
            Role::Lock => self.lock_surface_committed(id),
            Role::Xwayland => self.xwayland_committed(id),
            Role::Sheet => {
                self.damaged = true;
                self.refocus();
            }
            Role::Decoration | Role::Unmanaged | Role::InputPopup => self.damaged = true,
            Role::Cursor => self.cursor_committed(id),
            Role::DragIcon | Role::Subsurface | Role::None => {}
        }
    }

    pub(crate) fn windows_forget(&mut self, id: &ObjectId) {
        if self.remote.agent.target.as_ref() == Some(id) {
            self.clear_agent();
        }
        self.forget_bar(id);
        self.forget_sheet(id);
        self.let_go_of_lift(id);
        if self.windows.window(id).is_some() {
            self.stop_captures(&crate::capture::Source::Window(id.clone()));
            self.input_sources.forget(id);
            self.foreign_forget(id);
            self.unmap_window(id);
            self.windows.stack.retain(|window| window.surface != *id);
        }
        if self.windows.popup(id).is_some() {
            self.dismiss_popups_above(id);
            self.windows.popups.retain(|popup| popup.surface != *id);
            self.refocus();
        }
        self.windows.unmanaged.retain(|item| item.surface != *id);
        if self.windows.layers.iter().any(|layer| layer.surface == *id) {
            self.windows.layers.retain(|layer| layer.surface != *id);
            self.arrange();
            self.refocus();
        }
        if self
            .windows
            .grab
            .as_ref()
            .is_some_and(|grab| grab.window() == id)
        {
            self.windows.grab = None;
            self.windows.keyboard_grab = None;
        }
        self.damaged = true;
    }
}
