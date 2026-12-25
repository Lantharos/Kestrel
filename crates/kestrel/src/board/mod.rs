mod camera;
mod grid;
mod input;
mod layout;
mod notes;
mod touch;
mod travel;
use crate::{rect::Rect, scene::Motion, state::State, windows::Window};
use camera::View;
use kestrel_protocols::toplevel_control::server::kestrel_toplevel_control_v1::Arrangement;
use kestrel_protocols::workspaces::server::kestrel_workspace_manager_v1::KestrelWorkspaceManagerV1;
use std::collections::HashMap;
use wayland_server::{Resource, backend::ObjectId};

#[derive(Default)]
pub(crate) struct Boards {
    pub(crate) notes: notes::Notes,
    travel: Option<travel::Travel>,
    preview: Option<(u64, Canvas)>,
    pub(crate) progress: f32,
    velocity: travel::Velocity,
    grid: Option<crate::render::TextureId>,
    pub(crate) moving: bool,
    pub(crate) refresh_scale: bool,
    spaces: HashMap<u64, Canvas>,
    pub(crate) active: bool,
    enabled: bool,
    told: (bool, Option<ObjectId>),
    input: input::Input,
    touches: touch::Touches,
}

#[derive(Clone, Default)]
struct Canvas {
    coast: Option<travel::Coast>,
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

    pub(crate) fn forget_grid(&mut self) {
        self.grid = None;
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

    fn commit_board(&mut self, shown: bool) {
        let key = self.workspaces.active;
        let canvas = self.boards.spaces.entry(key).or_default();
        if canvas.shown == shown {
            return;
        }
        canvas.shown = shown;
        canvas.coast = None;
        canvas.glide = None;
        self.boards.active = false;
        self.damaged = true;
        self.boards.input = Default::default();
        if shown {
            canvas.fit = canvas.boxes.is_empty() && !self.boards.notes.occupied(key);
            let ids: Vec<_> = self
                .windows
                .stack
                .iter()
                .filter(|w| {
                    w.mapped && w.listed() && w.parent.is_none() && !w.away && !self.everywhere(w)
                })
                .map(|w| w.surface.clone())
                .collect();
            for id in ids {
                let window = self.windows.window_mut(&id).unwrap();
                let tiled = window.tile_output.is_some();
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
                } else if tiled {
                    self.arrange_toplevel(&id, Arrangement::Float, [0; 4]);
                }
            }
        } else {
            let mut canvas = self.boards.spaces.remove(&key).unwrap();
            self.leave_canvas(&mut canvas);
            self.boards.spaces.insert(key, canvas);
        }
    }

    pub(crate) fn sync_board(&mut self) {
        let was_moving = std::mem::take(&mut self.boards.moving);
        self.advance_board();
        if self.boards.travel.is_none() {
            self.restore_preview();
        }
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
        let shown = self.boards.spaces.get(&key).is_some_and(|c| c.shown);
        if self.boards.travel.is_none() {
            self.boards.progress = u8::from(shown) as f32
        }
        if shown || self.boards.travel.is_some() {
            let mut canvas = self.boards.spaces.remove(&key).unwrap();
            if !self
                .windows
                .stack
                .iter()
                .any(|w| w.visible() && w.fullscreen && !self.everywhere(w))
            {
                active = shown;
                canvas.drift();
                canvas.arrange(self, screen);
                canvas.advance(self.animations);
                self.boards.moving |= canvas.glide.is_some() || canvas.coast.is_some();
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
        self.boards.refresh_scale |= was_moving && !self.boards.moving;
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
        if window.fullscreen
            || window.sticky
            || (!self.boards.active
                && self.boards.travel.is_none()
                && self.workspaces.slide.is_none())
        {
            return None;
        }
        let canvas = self
            .boards
            .spaces
            .get(&window.workspace)
            .filter(|c| c.shown || self.boards.travel.is_some())?;
        let root = window.parent.as_ref().unwrap_or(&window.surface);
        let target = canvas.boxes.get(root)?;
        let frame = if root != &window.surface {
            let parent = self.windows.window(root)?;
            parent.outer(self.windows.frame(parent, &self.surfaces)?)
        } else {
            frame
        };
        let t = if window.workspace == self.workspaces.active {
            self.boards.progress
        } else {
            1.
        };
        let view = canvas.shown_view;
        Some(Motion {
            scale: (1. + (view.scale - 1.) * t, 1. + (view.scale - 1.) * t),
            origin: (frame.x0 as f32, frame.y0 as f32),
            offset: (
                (view.x + target.x0 as f32 * view.scale - frame.x0 as f32) * t,
                (view.y + target.y0 as f32 * view.scale - frame.y0 as f32) * t,
            ),
            opacity: if canvas.entered.as_ref().is_some_and(|id| id != root) {
                1. - 0.28 * t
            } else {
                1.
            },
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
        canvas.coast = None;
        canvas.animate = true;
        canvas.overview.get_or_insert(canvas.view);
        canvas.entered = Some(id.clone());
        self.activate_window(&id);
        self.damaged = true;
        true
    }

    pub(crate) fn board_overview(&mut self) {
        if let Some(canvas) = self.boards.spaces.get_mut(&self.workspaces.active) {
            canvas.coast = None;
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
