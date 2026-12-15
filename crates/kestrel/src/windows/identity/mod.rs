mod entries;
mod games;

use std::fs;
use std::io::ErrorKind;

pub(crate) use entries::DesktopEntries;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Class {
    pub(crate) instance: String,
    pub(crate) class: String,
    pub(crate) application: Option<String>,
}

impl Class {
    pub(crate) fn of(app_id: String) -> Self {
        Self {
            instance: app_id.clone(),
            class: app_id,
            application: None,
        }
    }
}

pub(crate) struct Identity {
    pub(crate) app_id: String,
    pub(crate) game: bool,
}

pub(crate) enum Sandbox {
    None,
    App(String),
    Unknown,
}

pub(crate) fn identify(entries: &mut DesktopEntries, class: &Class, pid: Option<i32>) -> Identity {
    entries.refresh();
    let environment = pid
        .and_then(|pid| fs::read(format!("/proc/{pid}/environ")).ok())
        .unwrap_or_default();
    let variables: Vec<&str> = environment
        .split(|&byte| byte == 0)
        .filter_map(|variable| std::str::from_utf8(variable).ok())
        .collect();
    let sandbox = pid.map_or(Sandbox::None, sandbox_of);
    let app_id = games::steam_by_class(class, &sandbox)
        .or_else(|| by_class(entries, class, &sandbox))
        .or_else(|| games::steam_by_environment(&variables, &sandbox))
        .or_else(|| match &sandbox {
            Sandbox::App(app) => entries.exists(app).then(|| app.clone()),
            _ => None,
        })
        .or_else(|| {
            class
                .application
                .clone()
                .filter(|application| entries.exists(application))
        })
        .unwrap_or_else(|| class.class.clone());
    let game = games::is_game(&app_id, class, &variables) || entries.is_game(&app_id);
    Identity { app_id, game }
}

fn by_class(entries: &DesktopEntries, class: &Class, sandbox: &Sandbox) -> Option<String> {
    let allowed = |id: &String| match sandbox {
        Sandbox::App(app) => id.starts_with(&format!("{app}.")) || id == app,
        _ => true,
    };
    [&class.instance, &class.class]
        .into_iter()
        .filter_map(|name| entries.by_startup_class(name).map(str::to_owned))
        .chain(
            [&class.instance, &class.class]
                .into_iter()
                .filter_map(|name| entries.by_class(name)),
        )
        .find(allowed)
}

fn sandbox_of(pid: i32) -> Sandbox {
    match fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")) {
        Ok(info) => info
            .lines()
            .skip_while(|line| *line != "[Application]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .find_map(|line| line.strip_prefix("name="))
            .map_or(Sandbox::Unknown, |name| Sandbox::App(name.to_owned())),
        Err(error) if error.kind() == ErrorKind::NotFound => Sandbox::None,
        Err(_) => Sandbox::Unknown,
    }
}
