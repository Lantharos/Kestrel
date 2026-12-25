use crate::settings::Settings;
use crate::shortcuts::accelerator::Accelerator;
use crate::state::State;
use crate::workspaces::{self, DOWN, LEFT, RIGHT, UP, WorkspaceKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    BoardZoomIn,
    BoardZoomOut,
    BoardEnter,
    BoardFit,
    SnapLeft,
    SnapRight,
    Move,
    Resize,
    Close,
    Minimize,
    ToggleMaximized,
    Maximize,
    Unmaximize,
    ToggleFullscreen,
    WindowMenu,
    ToDisplay(u32),
    RestoreShortcuts,
    Relight,
    Workspace(WorkspaceKey),
}

const WM: &str = "org.gnome.desktop.wm.keybindings";
const MUTTER: &str = "org.gnome.mutter.keybindings";
const MUTTER_WAYLAND: &str = "org.gnome.mutter.wayland.keybindings";

const BINDINGS: [(&str, &str, Action, &[&str]); 21] = [
    (
        "com.lantharos.luft.keybindings",
        "board-zoom-in",
        Action::BoardZoomIn,
        &["<Super>equal", "<Super>KP_Add"],
    ),
    (
        "com.lantharos.luft.keybindings",
        "board-zoom-out",
        Action::BoardZoomOut,
        &["<Super>minus", "<Super>KP_Subtract"],
    ),
    (
        "com.lantharos.luft.keybindings",
        "board-enter-window",
        Action::BoardEnter,
        &["<Super>Return", "<Super>KP_Enter"],
    ),
    (
        "com.lantharos.luft.keybindings",
        "board-fit",
        Action::BoardFit,
        &["<Super>0"],
    ),
    (
        "com.lantharos.luft.keybindings",
        "relight-displays",
        Action::Relight,
        &["<Super><Control><Shift>b"],
    ),
    (
        MUTTER,
        "toggle-tiled-left",
        Action::SnapLeft,
        &["<Super>Left"],
    ),
    (
        MUTTER,
        "toggle-tiled-right",
        Action::SnapRight,
        &["<Super>Right"],
    ),
    (WM, "begin-move", Action::Move, &["<Alt>F7"]),
    (WM, "begin-resize", Action::Resize, &["<Alt>F8"]),
    (WM, "close", Action::Close, &["<Alt>F4", "<Super>q"]),
    (WM, "minimize", Action::Minimize, &["<Super>h"]),
    (
        WM,
        "toggle-maximized",
        Action::ToggleMaximized,
        &["<Alt>F10"],
    ),
    (WM, "maximize", Action::Maximize, &["<Super>Up"]),
    (
        WM,
        "unmaximize",
        Action::Unmaximize,
        &["<Super>Down", "<Alt>F5"],
    ),
    (WM, "toggle-fullscreen", Action::ToggleFullscreen, &[]),
    (
        WM,
        "activate-window-menu",
        Action::WindowMenu,
        &["<Alt>space"],
    ),
    (
        WM,
        "move-to-monitor-left",
        Action::ToDisplay(LEFT),
        &["<Super><Shift>Left"],
    ),
    (
        WM,
        "move-to-monitor-right",
        Action::ToDisplay(RIGHT),
        &["<Super><Shift>Right"],
    ),
    (
        WM,
        "move-to-monitor-up",
        Action::ToDisplay(UP),
        &["<Super><Shift>Up"],
    ),
    (
        WM,
        "move-to-monitor-down",
        Action::ToDisplay(DOWN),
        &["<Super><Shift>Down"],
    ),
    (
        MUTTER_WAYLAND,
        "restore-shortcuts",
        Action::RestoreShortcuts,
        &["<Super>Escape"],
    ),
];

pub(crate) fn read(settings: &Settings) -> Vec<(Accelerator, Action)> {
    BINDINGS
        .iter()
        .flat_map(|(schema, key, action, defaults)| {
            let accelerators = settings
                .string_list(schema, key)
                .unwrap_or_else(|| defaults.iter().map(|text| text.to_string()).collect());
            accelerators
                .into_iter()
                .filter_map(|text| Accelerator::parse(&text))
                .map(move |accelerator| (accelerator, *action))
        })
        .chain(
            workspaces::read_keys(settings)
                .into_iter()
                .map(|(accelerator, key)| (accelerator, Action::Workspace(key))),
        )
        .collect()
}

impl Action {
    pub(super) fn board_only(self) -> bool {
        matches!(
            self,
            Self::BoardZoomIn | Self::BoardZoomOut | Self::BoardEnter | Self::BoardFit
        )
    }
    pub(crate) fn unmaskable(self) -> bool {
        self == Self::RestoreShortcuts
    }
}

impl State {
    pub(crate) fn run_action(&mut self, action: Action) -> bool {
        if action == Action::Relight {
            self.relight_displays();
            return true;
        }
        if self.boards.active && !self.shortcuts_inhibited() {
            match action {
                Action::BoardZoomIn => self.board_zoom(1.25),
                Action::BoardZoomOut => self.board_zoom(0.8),
                Action::BoardEnter => {
                    if let Some(id) = self.keyboard_window() {
                        self.board_enter(id);
                    }
                }
                Action::BoardFit => self.board_fit(),
                Action::RestoreShortcuts => self.board_overview(),
                Action::SnapLeft => self.board_step(-1., 0.),
                Action::SnapRight => self.board_step(1., 0.),
                Action::Maximize => self.board_step(0., -1.),
                Action::Unmaximize => self.board_step(0., 1.),
                _ => return self.window_action(action),
            }
            return true;
        }
        self.window_action(action)
    }
    fn window_action(&mut self, action: Action) -> bool {
        if action == Action::RestoreShortcuts {
            return self.restore_shortcuts();
        }
        if let Action::Workspace(key) = action {
            let window = self.keyboard_window();
            self.press_workspace_key(key, window);
            return true;
        }
        let Some(id) = self.keyboard_window() else {
            return true;
        };
        let Some(window) = self.windows.window(&id) else {
            return true;
        };
        let (maximized, fullscreen) = (window.maximized, window.fullscreen);
        match action {
            Action::SnapLeft | Action::SnapRight => {
                if !self.edge_tiling {
                    return false;
                }
                self.snap_half(&id, action == Action::SnapRight);
            }
            Action::Move | Action::Resize => self.start_window_keys(&id, action == Action::Resize),
            Action::Close => self.close_window(&id),
            Action::Minimize => self.minimize_window(&id),
            Action::ToggleMaximized => self.set_maximized(&id, !maximized),
            Action::Maximize => self.set_maximized(&id, true),
            Action::Unmaximize if !maximized && window.snapped.is_some() => self.unsnap(&id),
            Action::Unmaximize => self.set_maximized(&id, false),
            Action::ToggleFullscreen => self.set_fullscreen(&id, !fullscreen, None),
            Action::WindowMenu => {
                let corner = window
                    .geometry
                    .map_or((0, 0), |geometry| (geometry.x0, geometry.y0));
                self.show_window_menu(&id, corner);
            }
            Action::ToDisplay(direction) => self.move_to_display(&id, direction),
            Action::BoardZoomIn
            | Action::BoardZoomOut
            | Action::BoardEnter
            | Action::BoardFit
            | Action::Relight
            | Action::RestoreShortcuts
            | Action::Workspace(_) => {
                unreachable!("handled above")
            }
        }
        true
    }

    fn keyboard_window(&self) -> Option<wayland_server::backend::ObjectId> {
        let focus = self.seat.keyboard_focus.as_ref()?;
        let root = self.windows.root_of(focus);
        (self.windows.focused.as_ref() == Some(&root)).then_some(root)
    }
}
