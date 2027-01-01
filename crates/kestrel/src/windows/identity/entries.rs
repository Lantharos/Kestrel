use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const VENDOR_PREFIXES: [&str; 4] = ["gnome-", "fedora-", "mozilla-", "debian-"];

#[derive(Clone, Default, PartialEq)]
pub(crate) struct DesktopEntries {
    ids: HashSet<String>,
    startup: HashMap<String, String>,
    games: HashSet<String>,
}

struct Scanned {
    id: String,
    startup: Option<String>,
    shown: bool,
    game: bool,
}

impl DesktopEntries {
    pub(super) fn read(folders: &[PathBuf]) -> Self {
        let mut entries = Self::default();
        let mut hidden = HashSet::new();
        for scanned in folders.iter().flat_map(|folder| scan(folder)) {
            if !entries.ids.insert(scanned.id.clone()) {
                continue;
            }
            if scanned.game {
                entries.games.insert(scanned.id.clone());
            }
            if !scanned.shown {
                hidden.insert(scanned.id.clone());
            }
            let Some(class) = scanned.startup else {
                continue;
            };
            let replaces = entries.startup.get(&class).is_none_or(|known| {
                scanned.id == class || (scanned.shown && hidden.contains(known))
            });
            if replaces {
                entries.startup.insert(class, scanned.id);
            }
        }
        entries
    }

    pub(crate) fn exists(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub(crate) fn is_game(&self, id: &str) -> bool {
        self.games.contains(id)
    }

    pub(crate) fn by_startup_class(&self, class: &str) -> Option<&str> {
        self.startup.get(class).map(String::as_str)
    }

    pub(crate) fn by_class(&self, class: &str) -> Option<String> {
        let canonical = class.to_ascii_lowercase().replace(' ', "-");
        [class, canonical.as_str()].into_iter().find_map(|name| {
            std::iter::once(String::new())
                .chain(VENDOR_PREFIXES.map(str::to_owned))
                .map(|prefix| format!("{prefix}{name}"))
                .find(|id| self.exists(id))
        })
    }
}

fn scan(folder: &Path) -> Vec<Scanned> {
    let Ok(listing) = fs::read_dir(folder) else {
        return Vec::new();
    };
    listing
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            let id = path.file_stem()?.to_str()?.to_owned();
            (path.extension()? == "desktop").then_some(())?;
            Some(read(id, &fs::read_to_string(&path).ok()?))
        })
        .collect()
}

fn read(id: String, text: &str) -> Scanned {
    let mut scanned = Scanned {
        id,
        startup: None,
        shown: true,
        game: false,
    };
    let main = text
        .lines()
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    for line in main {
        match line.split_once('=') {
            Some(("StartupWMClass", class)) => scanned.startup = Some(class.to_owned()),
            Some(("NoDisplay" | "Hidden", "true")) => scanned.shown = false,
            Some(("Categories", categories)) => {
                scanned.game = categories.split(';').any(|category| category == "Game");
            }
            _ => {}
        }
    }
    scanned
}

pub(super) fn folders() -> Vec<PathBuf> {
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
        .map(|dir| dir.join("applications"))
        .collect()
}
