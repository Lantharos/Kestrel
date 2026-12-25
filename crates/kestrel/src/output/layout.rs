use std::fs;
use std::path::PathBuf;

use wayland_server::protocol::wl_output::Transform;

use crate::backend::{DisplayMode, OutputInfo};
use crate::output::{Shown, from_wire};
use crate::settings::config_dir;
use crate::wayland::Hold;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub(crate) origin: (i32, i32),
    pub(crate) scale_120: u32,
    pub(crate) mode: DisplayMode,
    pub(crate) custom_mode: bool,
    pub(crate) transform: Transform,
    pub(crate) enabled: bool,
    pub(crate) adaptive_sync: bool,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Saved {
    set: String,
    identity: String,
    placement: Placement,
}

pub(crate) struct Layouts {
    path: Option<PathBuf>,
    pub(crate) saved: Vec<Saved>,
    pub(super) primary: Option<u32>,
    pub(super) shown: Vec<Shown>,
    pub(crate) hold: Option<Hold>,
}

impl Layouts {
    pub(crate) fn load() -> Self {
        let path = config_dir().map(|folder| folder.join("kestrel/displays"));
        let login_layout = std::env::var_os("KESTREL_LOGIN_LAYOUT").map(PathBuf::from);
        let saved = login_layout
            .as_ref()
            .or(path.as_ref())
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|text| text.lines().filter_map(parse).collect())
            .unwrap_or_default();
        Self {
            path,
            saved,
            primary: None,
            shown: Vec::new(),
            hold: None,
        }
    }

    pub(super) fn first_enabled(&self, set: &str) -> Option<&str> {
        self.saved
            .iter()
            .find(|entry| entry.set == set && entry.placement.enabled)
            .map(|entry| entry.identity.as_str())
    }

    pub(crate) fn placement(&self, set: &str, identity: &str) -> Option<Placement> {
        self.saved
            .iter()
            .find(|saved| saved.set == set && saved.identity == identity)
            .map(|saved| saved.placement)
    }

    pub(super) fn arrange(&mut self, set: &str, placements: Vec<(String, Placement)>) {
        self.saved.retain(|saved| saved.set != set);
        self.saved
            .extend(placements.into_iter().map(|(identity, placement)| Saved {
                set: set.to_owned(),
                identity,
                placement,
            }));
    }

    pub(crate) fn save(&self) {
        let Some(path) = self.path.as_ref().filter(|_| self.hold.is_none()) else {
            return;
        };
        let text: String = self.saved.iter().map(format).collect();
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(path.with_extension("new"), text))
            .and_then(|()| fs::rename(path.with_extension("new"), path));
        if let Err(error) = written {
            eprintln!("kestrel: could not remember the display layout: {error}");
        }
    }
}

pub(crate) fn identity(info: &OutputInfo) -> String {
    let identity = if info.serial.is_empty() {
        format!("{} {} {}", info.make, info.model, info.name)
    } else {
        format!("{} {} {}", info.make, info.model, info.serial)
    };
    identity.replace(['\t', '\n'], " ")
}

pub(crate) fn monitor_set<'a>(infos: impl Iterator<Item = &'a OutputInfo>) -> String {
    let mut identities: Vec<String> = infos.map(identity).collect();
    identities.sort();
    identities.join(" + ")
}

fn format(saved: &Saved) -> String {
    let Placement {
        origin,
        scale_120,
        mode,
        custom_mode,
        transform,
        enabled,
        adaptive_sync,
    } = saved.placement;
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        saved.set,
        saved.identity,
        origin.0,
        origin.1,
        scale_120,
        mode.size.0,
        mode.size.1,
        mode.refresh,
        u32::from(transform),
        u8::from(enabled),
        u8::from(adaptive_sync),
        u8::from(custom_mode)
    )
}

fn parse(line: &str) -> Option<Saved> {
    let mut fields = line.split('\t');
    let set = fields.next()?.to_owned();
    let identity = fields.next()?.to_owned();
    let mut number = || fields.next()?.parse::<i64>().ok();
    let origin = (number()? as i32, number()? as i32);
    let scale_120 = number()? as u32;
    let size = (number()? as u32, number()? as u32);
    let refresh = number()? as u32;
    let transform = from_wire(number()? as u32);
    let enabled = number()? != 0;
    let adaptive_sync = number()? != 0;
    let custom_mode = number() == Some(1);
    Some(Saved {
        set,
        identity,
        placement: Placement {
            origin,
            scale_120,
            mode: DisplayMode { size, refresh },
            custom_mode,
            transform,
            enabled,
            adaptive_sync,
        },
    })
}
