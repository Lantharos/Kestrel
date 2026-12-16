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

const WM: &str = "/org/gnome/desktop/wm/keybindings/";
const KESTREL: &str = "/com/lantharos/kestrel/keybindings/";
const NUMBERED: usize = 12;
const SHELL_NUMBERED: usize = 10;

fn bindings() -> Vec<(String, WorkspaceKey, Vec<String>)> {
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
    let owned = |defaults: &[&str]| defaults.iter().map(|text| text.to_string()).collect();
    let mut bindings: Vec<(String, WorkspaceKey, Vec<String>)> = fixed
        .iter()
        .map(|(key, action, defaults)| (format!("{WM}{key}"), *action, owned(defaults)))
        .collect();
    for number in 1..=NUMBERED {
        let first = number == 1;
        bindings.push((
            format!("{WM}switch-to-workspace-{number}"),
            WorkspaceKey::Switch(Target::Number(number - 1)),
            if first {
                owned(&["<Super>Home"])
            } else {
                Vec::new()
            },
        ));
        bindings.push((
            format!("{WM}move-to-workspace-{number}"),
            WorkspaceKey::Move(Target::Number(number - 1)),
            if first {
                owned(&["<Super><Shift>Home"])
            } else {
                Vec::new()
            },
        ));
    }
    for number in 1..=SHELL_NUMBERED {
        bindings.push((
            format!("{KESTREL}workspace-{number}"),
            WorkspaceKey::Switch(Target::Number(number - 1)),
            vec![format!("<Super>{}", number % 10)],
        ));
    }
    bindings
}

pub(crate) fn read(settings: &Settings) -> Vec<(Accelerator, WorkspaceKey)> {
    let bindings = bindings();
    let paths: Vec<String> = bindings.iter().map(|(path, ..)| path.clone()).collect();
    let chosen = settings.string_lists(&paths);
    bindings
        .into_iter()
        .zip(chosen)
        .flat_map(|((_, key, defaults), chosen)| {
            chosen
                .unwrap_or(defaults)
                .into_iter()
                .filter_map(|text| Accelerator::parse(&text))
                .map(move |accelerator| (accelerator, key))
        })
        .collect()
}

impl State {
    pub(crate) fn press_workspace_key(
        &mut self,
        key: WorkspaceKey,
        window: Option<wayland_server::backend::ObjectId>,
    ) {
        let active = self.workspaces.active_index();
        let last = self.workspaces.ids.len() - 1;
        match key {
            WorkspaceKey::Switch(target) => {
                let index = match target {
                    Target::Left => active.saturating_sub(1),
                    Target::Right => (active + 1).min(last),
                    Target::Number(index) => index,
                    Target::Last => last,
                };
                if index <= last {
                    self.switch_workspace(index, true);
                }
            }
            WorkspaceKey::Move(target) => {
                let Some(window) = window.filter(|id| {
                    self.windows
                        .window(id)
                        .is_some_and(|window| !self.everywhere(window))
                }) else {
                    return;
                };
                let index = match target {
                    Target::Left if active == 0 => {
                        if !self.prepend_workspace() {
                            return;
                        }
                        0
                    }
                    Target::Left => active - 1,
                    Target::Right => (active + 1).min(last),
                    Target::Number(index) => index,
                    Target::Last => last,
                };
                let Some(&target) = self.workspaces.ids.get(index) else {
                    return;
                };
                self.windows
                    .window_mut(&window)
                    .expect("checked above")
                    .workspace = target;
                self.workspaces.moving = Some(window.clone());
                self.switch_workspace(index, true);
                self.focus(Some(window));
            }
        }
    }
}
