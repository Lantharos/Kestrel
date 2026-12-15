use crate::trust::Sandbox;
use crate::windows::identity::Class;

const STEAM_CLASS: &str = "steam_app_";
const STEAM_FLATPAK: &str = "com.valvesoftware.Steam";
const STEAM_VARIABLES: [&str; 2] = ["SteamGameId=", "SteamAppId="];
const LAUNCHER_VARIABLES: [&str; 3] = ["SteamGameId=", "LUTRIS_GAME_UUID=", "HEROIC_APP_NAME="];

pub(super) fn steam_by_class(class: &Class, sandbox: &Sandbox) -> Option<String> {
    steam_may_run(sandbox)
        .then(|| steam_game(class.class.strip_prefix(STEAM_CLASS)))
        .flatten()
        .map(|game| format!("{STEAM_CLASS}{game}"))
}

pub(super) fn steam_by_environment(variables: &[&str], sandbox: &Sandbox) -> Option<String> {
    steam_may_run(sandbox)
        .then(|| {
            STEAM_VARIABLES.iter().find_map(|prefix| {
                variables
                    .iter()
                    .find_map(|variable| steam_game(variable.strip_prefix(prefix)))
            })
        })
        .flatten()
        .map(|game| format!("{STEAM_CLASS}{game}"))
}

pub(super) fn is_game(app_id: &str, class: &Class, variables: &[&str]) -> bool {
    let game_class = |name: &str| {
        let lowered = name.to_ascii_lowercase();
        lowered.starts_with(STEAM_CLASS) || lowered == "gamescope"
    };
    game_class(&class.class)
        || game_class(app_id)
        || variables.iter().any(|variable| {
            LAUNCHER_VARIABLES
                .iter()
                .any(|prefix| variable.starts_with(prefix))
        })
}

fn steam_game(id: Option<&str>) -> Option<&str> {
    id.filter(|id| !id.is_empty() && *id != "0" && id.bytes().all(|byte| byte.is_ascii_digit()))
}

fn steam_may_run(sandbox: &Sandbox) -> bool {
    match sandbox {
        Sandbox::Outside => true,
        Sandbox::Inside(_) => sandbox.app_id() == Some(STEAM_FLATPAK),
    }
}
