use crate::settings::Settings;
use crate::shortcuts::Accelerator;
use crate::state::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Left,
    Right,
    Number(usize),
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceKey {
    Switch(Target),
    Move(Target),
}

const WM: &str = "org.gnome.desktop.wm.keybindings";
const KESTREL: &str = "com.lantharos.luft.keybindings";
const NUMBERED: usize = 12;
const SHELL_NUMBERED: usize = 10;

pub(crate) fn read(settings: &Settings) -> Vec<(Accelerator, WorkspaceKey)> {
    let fixed: [(&str, WorkspaceKey, &[&str]); 6] = [
        (
            "switch-to-workspace-left",
            WorkspaceKey::Switch(Target::Left),
            &[
                "<Super>Page_Up",
                "<Super>KP_Prior",
                "<Super><Alt>Left",
                "<Control><Alt>Left",
            ],
        ),
        (
            "switch-to-workspace-right",
            WorkspaceKey::Switch(Target::Right),
            &[
                "<Super>Page_Down",
                "<Super>KP_Next",
                "<Super><Alt>Right",
                "<Control><Alt>Right",
            ],
        ),
        (
            "switch-to-workspace-last",
            WorkspaceKey::Switch(Target::Last),
            &["<Super>End"],
        ),
        (
            "move-to-workspace-left",
            WorkspaceKey::Move(Target::Left),
            &[
                "<Super><Shift>Page_Up",
                "<Super><Shift>KP_Prior",
                "<Super><Shift><Alt>Left",
                "<Control><Shift><Alt>Left",
            ],
        ),
        (
            "move-to-workspace-right",
            WorkspaceKey::Move(Target::Right),
            &[
                "<Super><Shift>Page_Down",
                "<Super><Shift>KP_Next",
                "<Super><Shift><Alt>Right",
                "<Control><Shift><Alt>Right",
            ],
        ),
        (
            "move-to-workspace-last",
            WorkspaceKey::Move(Target::Last),
            &["<Super><Shift>End"],
        ),
    ];
    let mut bindings = Vec::new();
    let mut bind = |schema: &str, key: &str, action, defaults: &[&str]| {
        let chosen = settings
            .string_list(schema, key)
            .unwrap_or_else(|| defaults.iter().map(|text| text.to_string()).collect());
        bindings.extend(
            chosen
                .iter()
                .filter_map(|text| Accelerator::parse(text))
                .map(|accel| (accel, action)),
        );
    };
    for (key, action, defaults) in fixed {
        bind(WM, key, action, defaults);
    }
    for number in 1..=NUMBERED {
        let target = Target::Number(number - 1);
        bind(
            WM,
            &format!("switch-to-workspace-{number}"),
            WorkspaceKey::Switch(target),
            if number == 1 { &["<Super>Home"] } else { &[] },
        );
        bind(
            WM,
            &format!("move-to-workspace-{number}"),
            WorkspaceKey::Move(target),
            if number == 1 {
                &["<Super><Shift>Home"]
            } else {
                &[]
            },
        );
    }
    for number in 1..=SHELL_NUMBERED {
        bind(
            KESTREL,
            &format!("workspace-{number}"),
            WorkspaceKey::Switch(Target::Number(number - 1)),
            &[&format!("<Super>{}", number % 10)],
        );
    }
    bindings
}

impl State {
    pub(crate) fn press_workspace_key(
        &mut self,
        key: WorkspaceKey,
        window: Option<wayland_server::backend::ObjectId>,
    ) {
        match key {
            WorkspaceKey::Switch(target) => {
                if let Some(index) = self.workspace_target(target, false) {
                    self.switch_workspace(index, true);
                }
            }
            WorkspaceKey::Move(target) => {
                let Some(window) = window.filter(|id| {
                    self.windows
                        .window(id)
                        .is_some_and(|window| !window.fullscreen && !self.everywhere(window))
                }) else {
                    return;
                };
                let Some(index) = self.workspace_target(target, true) else {
                    return;
                };
                let target = self.workspaces.ids[index];
                self.windows
                    .window_mut(&window)
                    .expect("checked above")
                    .workspace = target;
                self.switch_workspace(index, true);
                if self.workspaces.slide.is_some() {
                    self.workspaces.moving = Some(window.clone());
                }
                self.focus(Some(window));
            }
        }
    }

    fn workspace_target(&mut self, target: Target, moving: bool) -> Option<usize> {
        let spaces = &self.workspaces;
        let active = spaces.active_index();
        let last = spaces.ids.len() - 1;
        match target {
            Target::Number(number) => spaces.numbered(number),
            Target::Last if moving => spaces.index_of(spaces.desktops().last()?),
            Target::Last => Some(last),
            Target::Left if !moving => Some(active.saturating_sub(1)),
            Target::Right if !moving => Some((active + 1).min(last)),
            Target::Left if active == 0 => self.prepend_workspace().then_some(0),
            Target::Left => spaces.numbered(spaces.desktop_number(spaces.active)?.checked_sub(1)?),
            Target::Right => spaces.numbered(spaces.desktop_number(spaces.active)? + 1),
        }
    }
}
