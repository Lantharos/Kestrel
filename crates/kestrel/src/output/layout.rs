use std::fs;
use std::path::PathBuf;

use crate::backend::DisplayMode;
use crate::output::Output;
use crate::settings::config_dir;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub(crate) origin: (i32, i32),
    pub(crate) scale_120: u32,
    pub(crate) mode: DisplayMode,
}

struct Saved {
    set: String,
    identity: String,
    placement: Placement,
}

pub(crate) struct Layouts {
    path: Option<PathBuf>,
    saved: Vec<Saved>,
}

impl Layouts {
    pub(crate) fn load() -> Self {
        let path = config_dir().map(|folder| folder.join("kestrel/displays"));
        let saved = path
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|text| text.lines().filter_map(parse).collect())
            .unwrap_or_default();
        Self { path, saved }
    }

    pub(crate) fn placement(&self, set: &str, identity: &str) -> Option<Placement> {
        self.saved
            .iter()
            .find(|saved| saved.set == set && saved.identity == identity)
            .map(|saved| saved.placement)
    }

    pub(crate) fn remember(&mut self, set: &str, placements: Vec<(String, Placement)>) {
        self.saved.retain(|saved| saved.set != set);
        self.saved
            .extend(placements.into_iter().map(|(identity, placement)| Saved {
                set: set.to_owned(),
                identity,
                placement,
            }));
        let Some(path) = &self.path else {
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

pub(crate) fn identity(output: &Output) -> String {
    let info = &output.info;
    let identity = if info.serial.is_empty() {
        format!("{} {} {}", info.make, info.model, info.name)
    } else {
        format!("{} {} {}", info.make, info.model, info.serial)
    };
    identity.replace(['\t', '\n'], " ")
}

pub(crate) fn monitor_set(outputs: &[Output]) -> String {
    let mut identities: Vec<String> = outputs.iter().map(identity).collect();
    identities.sort();
    identities.join(" + ")
}

fn format(saved: &Saved) -> String {
    let Placement {
        origin,
        scale_120,
        mode,
    } = saved.placement;
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        saved.set,
        saved.identity,
        origin.0,
        origin.1,
        scale_120,
        mode.size.0,
        mode.size.1,
        mode.refresh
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
    Some(Saved {
        set,
        identity,
        placement: Placement {
            origin,
            scale_120,
            mode: DisplayMode { size, refresh },
        },
    })
}
