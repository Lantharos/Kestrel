mod remote;
mod screenshot;
mod stream;
mod wayland;

use std::fmt;
use std::path::PathBuf;
use std::process::ExitCode;

use screenshot::Shot;
use wayland::source::Subject;

#[derive(Debug)]
enum Error {
    Usage,
    Stopped,
    Refused,
    Format,
    NoWindow,
    NoOutput,
    Io(std::io::Error),
    Connect(wayland_client::ConnectError),
    Globals(wayland_client::globals::GlobalError),
    Bind(wayland_client::globals::BindError),
    Dispatch(wayland_client::DispatchError),
    Wayland(wayland_client::backend::WaylandError),
    Png(png::EncodingError),
    PipeWire(pipewire::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage => write!(
                formatter,
                "usage: kestrel-screencast [--output <name> | --area <name> <x> <y> <width> <height> | --region <x> <y> <width> <height> | --window <identifier> | --app-window <app id> <title>]... [--cursor | --cursor-metadata] screenshot [--settled | --quick] <file.png | folder> | stream | record | remote [--confined]"
            ),
            Self::Stopped => write!(formatter, "the display stopped being captured"),
            Self::Refused => write!(formatter, "the display could not be captured"),
            Self::Format => write!(formatter, "the display offers no supported pixel format"),
            Self::NoWindow => write!(formatter, "no open window has that identifier"),
            Self::NoOutput => write!(formatter, "no display has that name"),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Connect(error) => write!(formatter, "{error}"),
            Self::Globals(error) => write!(formatter, "{error}"),
            Self::Bind(error) => write!(formatter, "capturing is not allowed: {error}"),
            Self::Dispatch(error) => write!(formatter, "{error}"),
            Self::Wayland(error) => write!(formatter, "{error}"),
            Self::Png(error) => write!(formatter, "{error}"),
            Self::PipeWire(error) => write!(formatter, "{error}"),
        }
    }
}

macro_rules! from {
    ($($variant:ident($source:ty)),* $(,)?) => {
        $(impl From<$source> for Error {
            fn from(error: $source) -> Self {
                Self::$variant(error)
            }
        })*
    };
}

from!(
    Io(std::io::Error),
    Connect(wayland_client::ConnectError),
    Globals(wayland_client::globals::GlobalError),
    Bind(wayland_client::globals::BindError),
    Dispatch(wayland_client::DispatchError),
    Wayland(wayland_client::backend::WaylandError),
    Png(png::EncodingError),
    PipeWire(pipewire::Error),
);

impl From<rustix::io::Errno> for Error {
    fn from(error: rustix::io::Errno) -> Self {
        Self::Io(error.into())
    }
}

fn main() -> ExitCode {
    luft_dbus::panics::report();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match Subject::parse(&args) {
        Some((subject, [mode, path])) if mode == "screenshot" => {
            screenshot::save(&subject, &PathBuf::from(path), Shot::Kept)
        }
        Some((subject, [mode, flag, path])) if mode == "screenshot" && flag == "--settled" => {
            screenshot::save(&subject, &PathBuf::from(path), Shot::Settled)
        }
        Some((subject, [mode, flag, path])) if mode == "screenshot" && flag == "--quick" => {
            screenshot::save(&subject, &PathBuf::from(path), Shot::Passing)
        }
        Some((subject, [mode])) if mode == "stream" => stream::run(&subject, true),
        Some((subject, [mode])) if mode == "record" => stream::run(&subject, false),
        Some((subject, [mode])) if mode == "remote" => remote::run(&subject, false),
        Some((subject, [mode, flag])) if mode == "remote" && flag == "--confined" => {
            remote::run(&subject, true)
        }
        _ => Err(Error::Usage),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrel-screencast: {error}");
            ExitCode::FAILURE
        }
    }
}
