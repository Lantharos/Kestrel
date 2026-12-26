use std::collections::HashSet;

use kestrel_protocols::activation::server::kestrel_activation_v1::KestrelActivationV1;

use super::key::LONGEST_ENTRY;
use super::note::Placement;
use crate::wayland::strings::{LONGEST_NAME, LONGEST_TEXT};

const MOST_KEYS: usize = LONGEST_TEXT / LONGEST_ENTRY;

pub(super) struct LostApp {
    pub(super) app_id: String,
    windows: Option<String>,
}

impl LostApp {
    pub(super) fn offer(self, listener: &KestrelActivationV1) {
        listener.reopen(self.app_id, self.windows);
    }
}

pub(super) fn names_an_app(app_id: &str) -> bool {
    !app_id.is_empty() && app_id.len() <= LONGEST_NAME && !app_id.contains('/')
}

pub(super) fn lost_apps(gone: &[(i32, &Placement)], returning: &HashSet<&str>) -> Vec<LostApp> {
    let mut seen = HashSet::new();
    gone.iter()
        .map(|(_, placement)| placement.app_id.as_str())
        .filter(|app_id| {
            names_an_app(app_id) && !returning.contains(app_id) && seen.insert(*app_id)
        })
        .flat_map(|app_id| copies(app_id, gone))
        .collect()
}

fn copies(app_id: &str, gone: &[(i32, &Placement)]) -> Vec<LostApp> {
    let mut keyed: Vec<(u32, i32, &str)> = gone
        .iter()
        .filter(|(_, placement)| placement.app_id == app_id)
        .filter_map(|(process, placement)| {
            Some((placement.opened, *process, placement.key.as_deref()?))
        })
        .collect();
    keyed.sort_unstable();
    keyed.truncate(MOST_KEYS);
    let mut processes: Vec<i32> = Vec::new();
    for (_, process, _) in &keyed {
        if !processes.contains(process) {
            processes.push(*process);
        }
    }
    let lost = |windows| LostApp {
        app_id: app_id.to_owned(),
        windows,
    };
    if processes.is_empty() {
        return vec![lost(None)];
    }
    processes
        .into_iter()
        .map(|own| {
            keyed.sort_by_key(|(_, process, _)| *process != own);
            let keys: Vec<&str> = keyed.iter().map(|(_, _, key)| *key).collect();
            lost(Some(keys.join(" ")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(app_id: &str, key: Option<&str>, opened: u32) -> Placement {
        Placement {
            workspace: 0,
            sticky: false,
            app_id: app_id.to_owned(),
            key: key.map(str::to_owned),
            opened,
            position: (0, 0),
            size: (800, 600),
            maximized: false,
            fullscreen: false,
            minimized: false,
            above: false,
            snapped: None,
            focused: false,
        }
    }

    fn starts(gone: &[(i32, &Placement)]) -> Vec<(String, Option<String>)> {
        lost_apps(gone, &HashSet::new())
            .into_iter()
            .map(|app| (app.app_id, app.windows))
            .collect()
    }

    #[test]
    fn each_copy_starts_with_its_own_windows_first() {
        let second = window("org.example.Notes", Some("c"), 3);
        let raised = window("org.example.Notes", Some("b"), 2);
        let first = window("org.example.Notes", Some("a"), 1);
        assert_eq!(
            starts(&[(7, &second), (4, &raised), (4, &first)]),
            [
                ("org.example.Notes".to_owned(), Some("a b c".to_owned())),
                ("org.example.Notes".to_owned(), Some("c a b".to_owned())),
            ]
        );
    }

    #[test]
    fn copies_without_keys_start_once() {
        let one = window("org.example.Player", None, 1);
        let two = window("org.example.Player", None, 2);
        assert_eq!(
            starts(&[(4, &one), (7, &two)]),
            [("org.example.Player".to_owned(), None)]
        );
    }
}
