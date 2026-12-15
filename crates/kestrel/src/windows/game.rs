use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const STEAM_CLASS: &str = "steam_app_";
const STEAM_FLATPAK: &str = "com.valvesoftware.Steam";
const STEAM_VARIABLES: [&str; 2] = ["SteamGameId=", "SteamAppId="];
const LAUNCHER_VARIABLES: [&str; 3] = ["SteamGameId=", "LUTRIS_GAME_UUID=", "HEROIC_APP_NAME="];

pub(crate) struct Identity {
    pub(crate) app_id: String,
    pub(crate) game: bool,
}

pub(crate) fn identify(app_id: &str, pid: Option<i32>) -> Identity {
    let environment = pid
        .and_then(|pid| fs::read(format!("/proc/{pid}/environ")).ok())
        .unwrap_or_default();
    let variables: Vec<&str> = environment
        .split(|&byte| byte == 0)
        .filter_map(|variable| std::str::from_utf8(variable).ok())
        .collect();
    let steam = pid
        .is_none_or(steam_may_run)
        .then(|| {
            steam_game(app_id.strip_prefix(STEAM_CLASS)).or_else(|| steam_launched(&variables))
        })
        .flatten();
    let app_id = steam.map_or_else(|| app_id.to_owned(), |game| format!("{STEAM_CLASS}{game}"));
    let game = game_class(&app_id) || launched_as_game(&variables) || listed_as_game(&app_id);
    Identity { app_id, game }
}

fn steam_game(id: Option<&str>) -> Option<&str> {
    id.filter(|id| !id.is_empty() && *id != "0" && id.bytes().all(|byte| byte.is_ascii_digit()))
}

fn steam_launched<'a>(variables: &[&'a str]) -> Option<&'a str> {
    STEAM_VARIABLES.iter().find_map(|prefix| {
        variables
            .iter()
            .find_map(|variable| steam_game(variable.strip_prefix(prefix)))
    })
}

fn steam_may_run(pid: i32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")) {
        Ok(info) => info
            .lines()
            .any(|line| line == format!("name={STEAM_FLATPAK}")),
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}

fn game_class(app_id: &str) -> bool {
    let lowered = app_id.to_ascii_lowercase();
    lowered.starts_with(STEAM_CLASS) || lowered == "gamescope"
}

fn launched_as_game(variables: &[&str]) -> bool {
    variables.iter().any(|variable| {
        LAUNCHER_VARIABLES
            .iter()
            .any(|prefix| variable.starts_with(prefix))
    })
}

fn listed_as_game(app_id: &str) -> bool {
    if app_id.is_empty() || app_id.contains('/') {
        return false;
    }
    let file = format!("{app_id}.desktop");
    data_dirs()
        .iter()
        .find_map(|dir| fs::read_to_string(dir.join("applications").join(&file)).ok())
        .is_some_and(|entry| categories(&entry).any(|category| category == "Game"))
}

fn categories(entry: &str) -> impl Iterator<Item = &str> {
    entry
        .lines()
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix("Categories="))
        .unwrap_or_default()
        .split(';')
}

fn data_dirs() -> Vec<PathBuf> {
    let home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")));
    let system =
        env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    home.into_iter()
        .chain(
            system
                .split(':')
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
        )
        .collect()
}
