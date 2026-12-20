mod camera;
mod grid;
mod input;
mod touch;
use crate::{rect::Rect, scene::Motion, state::State, windows::Window};
use camera::View;
use kestrel_protocols::workspaces::server::kestrel_workspace_manager_v1::KestrelWorkspaceManagerV1;
use std::collections::HashMap;
use wayland_server::{Resource, backend::ObjectId};

#[derive(Default)]
pub(crate) struct Boards {
    grid: Option<crate::render::TextureId>,
    pub(crate) moving: bool,
    spaces: HashMap<u64, Canvas>,
    pub(crate) active: bool,
    enabled: bool,
    told: (bool, Option<ObjectId>),
    input: input::Input,
    touches: touch::Touches,
}

#[derive(Default)]
struct Canvas {
    shown: bool,
    boxes: HashMap<ObjectId, Rect>,
    view: View,
    shown_view: View,
    glide: Option<(std::time::Instant, View)>,
    animate: bool,
    entered: Option<ObjectId>,
    overview: Option<View>,
    viewport: Rect,
    fit: bool,
}

impl Boards {
    pub(crate) fn new(settings: &crate::settings::Settings) -> Self {
        Self {
            enabled: settings.get("com.lantharos.luft", "board").unwrap_or(true),
            ..Self::default()
        }
    }
}

impl State {
    pub(crate) fn board_settings_changed(&mut self) {
        self.boards.enabled = self
            .settings
            .get("com.lantharos.luft", "board")
            .unwrap_or(true);
        if !self.boards.enabled {
            for canvas in self.boards.spaces.values_mut() {
                canvas.shown = false;
                canvas.entered = None;
                if let Some(view) = canvas.overview.take() {
                    canvas.view = view;
                }
            }
            self.damaged |= self.boards.active;
        }
    }

    pub(crate) fn tell_board(&self, manager: &KestrelWorkspaceManagerV1) {
        if manager.version() < 3 {
            return;
        }
        let (shown, entered) = &self.boards.told;
        let identifier = entered
            .as_ref()
            .and_then(|id| self.windows.window(id))
            .map(|w| w.listing.identifier.clone())
            .unwrap_or_default();
        manager.board(u32::from(*shown), identifier);
    }

    pub(crate) fn set_board(&mut self, shown: bool) {
        let key = self.workspaces.active;
        if self.lock.locked || crate::confinement::kiosk() || shown && !self.boards.enabled {
            return;
        }
        let canvas = self.boards.spaces.entry(key).or_default();
        if canvas.shown == shown {
            return;
        }
        canvas.shown = shown;
        canvas.glide = None;
        self.boards.active = false;
        self.damaged = true;
        self.boards.input = Default::default();
        if shown {
            canvas.fit = canvas.boxes.is_empty();
            let ids: Vec<_> = self
                .windows
                .stack
                .iter()
                .filter(|w| w.mapped && w.listed() && !w.away && !self.everywhere(w))
                .map(|w| w.surface.clone())
                .collect();
            for id in ids {
                let window = self.windows.window_mut(&id).unwrap();
                let (fullscreen, maximized, snapped) = (
                    window.fullscreen,
                    window.maximized,
                    window.snapped.is_some(),
                );
                if std::mem::take(&mut window.minimized) {
                    self.window_state_changed(&id)
                }
                if fullscreen {
                    self.set_fullscreen(&id, false, None);
                }
                if maximized {
                    self.set_maximized(&id, false);
                }
                if snapped {
                    self.unsnap(&id)
                }
            }
        } else if let Some(id) = canvas.entered.take() {
            if let Some(view) = canvas.overview.take() {
                canvas.view = view
            }
            let others: Vec<_> = canvas
                .boxes
                .keys()
                .filter(|other| **other != id)
                .cloned()
                .collect();
            if self.windows.window(&id).is_some_and(Window::visible) {
                for other in others {
                    if self.windows.window(&other).is_some_and(Window::visible) {
                        self.minimize_window(&other)
                    }
                }
                self.activate_window(&id);
                self.set_maximized(&id, true);
            }
        }
    }

    pub(crate) fn sync_board(&mut self) {
        if self.boards.spaces.is_empty() {
            return;
        }
        let key = self.workspaces.active;
        let Some(screen) = self.main_output().map(|out| out.rect()) else {
            return;
        };
        self.boards
            .spaces
            .retain(|id, _| self.workspaces.ids.contains(id));
        let mut entered = None;
        let mut active = false;
        self.boards.moving = false;
        if self.boards.spaces.get(&key).is_some_and(|c| c.shown) {
            let mut canvas = self.boards.spaces.remove(&key).unwrap();
            if !self
                .windows
                .stack
                .iter()
                .any(|w| w.visible() && w.fullscreen && !self.everywhere(w))
            {
                active = true;
                canvas.sync(self, screen);
                canvas.advance(self.animations);
                self.boards.moving = canvas.glide.is_some();
                entered = canvas.entered.clone();
            } else if let Some(fullscreen) = self
                .windows
                .stack
                .iter()
                .find(|w| w.visible() && w.fullscreen && canvas.boxes.contains_key(&w.surface))
            {
                canvas.overview.get_or_insert(canvas.view);
                canvas.entered = Some(fullscreen.surface.clone());
            }
            self.boards.spaces.insert(key, canvas);
        }
        if !active || self.boards.active != active {
            self.boards.input = Default::default()
        }
        self.boards.active = active;
        if self.boards.told != (active, entered.clone()) {
            self.boards.told = (active, entered);
            for manager in &self.workspaces.managers {
                self.tell_board(manager)
            }
        }
    }

    pub(crate) fn board_motion(&self, window: &Window, frame: Rect) -> Option<Motion> {
        if window.fullscreen || (!self.boards.active && self.workspaces.slide.is_none()) {
            return None;
        }
        let canvas = self
            .boards
            .spaces
            .get(&window.workspace)
            .filter(|c| c.shown)?;
        let target = canvas.boxes.get(&window.surface)?;
        let view = canvas.shown_view;
        Some(Motion {
            scale: (view.scale, view.scale),
            origin: (frame.x0 as f32, frame.y0 as f32),
            offset: (
                view.x + target.x0 as f32 * view.scale - frame.x0 as f32,
                view.y + target.y0 as f32 * view.scale - frame.y0 as f32,
            ),
            opacity: 1.,
        })
    }

    pub(crate) fn enter_identifier(&mut self, identifier: &str) {
        if !self.boards.active {
            return;
        }
        if identifier.is_empty() {
            self.board_overview();
            return;
        }
        if let Some(window) = self
            .windows
            .stack
            .iter()
            .find(|w| w.listing.identifier == identifier)
        {
            self.board_enter(window.surface.clone());
        }
    }

    pub(crate) fn board_enter(&mut self, id: ObjectId) -> bool {
        if !self.boards.active {
            return false;
        }
        let Some(canvas) = self.boards.spaces.get_mut(&self.workspaces.active) else {
            return false;
        };
        if !canvas.boxes.contains_key(&id) {
            return false;
        }
        canvas.animate = true;
        canvas.overview.get_or_insert(canvas.view);
        canvas.entered = Some(id.clone());
        self.activate_window(&id);
        self.damaged = true;
        true
    }

    pub(crate) fn board_overview(&mut self) {
        if let Some(canvas) = self.boards.spaces.get_mut(&self.workspaces.active) {
            canvas.animate = true;
            canvas.entered = None;
            if let Some(view) = canvas.overview.take() {
                canvas.view = view
            } else {
                canvas.fit = true
            }
            self.damaged = true;
        }
    }
}
