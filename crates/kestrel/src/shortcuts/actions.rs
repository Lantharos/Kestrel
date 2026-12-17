use crate::settings::Settings;
use crate::shortcuts::accelerator::Accelerator;
use crate::state::State;
use crate::workspaces::{self, WorkspaceKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    SnapLeft,
    SnapRight,
    Move,
    Resize,
    Close,
    Minimize,
    ToggleMaximized,
    Maximize,
    Unmaximize,
    RestoreShortcuts,
    Workspace(WorkspaceKey),
}

const WM: &str = "/org/gnome/desktop/wm/keybindings/";
const MUTTER: &str = "/org/gnome/mutter/keybindings/";
const MUTTER_WAYLAND: &str = "/org/gnome/mutter/wayland/keybindings/";

const BINDINGS: [(&str, &str, Action, &[&str]); 10] = [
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
    (
        MUTTER_WAYLAND,
        "restore-shortcuts",
        Action::RestoreShortcuts,
        &["<Super>Escape"],
    ),
];

pub(crate) fn read(settings: &Settings) -> Vec<(Accelerator, Action)> {
    let paths: Vec<String> = BINDINGS
        .iter()
        .map(|(folder, key, ..)| format!("{folder}{key}"))
        .collect();
    let chosen = settings.string_lists(&paths);
    BINDINGS
        .iter()
        .zip(chosen)
        .flat_map(|((_, _, action, defaults), chosen)| {
            let accelerators =
                chosen.unwrap_or_else(|| defaults.iter().map(|text| text.to_string()).collect());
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
    pub(crate) fn unmaskable(self) -> bool {
        self == Self::RestoreShortcuts
    }
}

impl State {
    pub(crate) fn run_action(&mut self, action: Action) -> bool {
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
        let maximized = window.maximized;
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
            Action::RestoreShortcuts | Action::Workspace(_) => unreachable!("handled above"),
        }
        true
    }

    fn keyboard_window(&self) -> Option<wayland_server::backend::ObjectId> {
        let focus = self.seat.keyboard_focus.as_ref()?;
        let root = self.windows.root_of(focus);
        (self.windows.focused.as_ref() == Some(&root)).then_some(root)
    }
}
