mod entries;
mod games;
mod launchers;

use std::fs;

use entries::DesktopEntries;
pub(crate) use launchers::Launchers;

use crate::trust::Sandbox;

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

#[derive(Clone)]
pub(crate) struct Identity {
    pub(crate) app_id: String,
    pub(crate) game: bool,
}

pub(crate) fn identify(
    entries: &DesktopEntries,
    class: &Class,
    pid: Option<i32>,
    sandbox: &Sandbox,
) -> Identity {
    let environment = pid
        .and_then(|pid| fs::read(format!("/proc/{pid}/environ")).ok())
        .unwrap_or_default();
    let variables: Vec<&str> = environment
        .split(|&byte| byte == 0)
        .filter_map(|variable| std::str::from_utf8(variable).ok())
        .collect();
    let app_id = games::steam_by_class(class, sandbox)
        .or_else(|| by_class(entries, class, sandbox))
        .or_else(|| games::steam_by_environment(&variables, sandbox))
        .or_else(|| sandbox.app_id().map(str::to_owned))
        .or_else(|| match sandbox {
            Sandbox::Inside(_) => Some(String::new()),
            Sandbox::Outside => class
                .application
                .clone()
                .filter(|application| entries.exists(application)),
        })
        .unwrap_or_else(|| class.class.clone());
    let game = games::is_game(&app_id, class, &variables) || entries.is_game(&app_id);
    Identity { app_id, game }
}

fn by_class(entries: &DesktopEntries, class: &Class, sandbox: &Sandbox) -> Option<String> {
    let allowed = |id: &String| match sandbox {
        Sandbox::Outside => true,
        Sandbox::Inside(sandboxed) => match sandboxed.app_id.as_deref() {
            Some(app) => id.starts_with(&format!("{app}.")) || id == app,
            None => false,
        },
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
