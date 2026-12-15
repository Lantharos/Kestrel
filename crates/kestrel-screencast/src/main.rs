mod capture;
mod screenshot;
mod shm;
mod source;
mod stream;

use std::fmt;
use std::path::PathBuf;
use std::process::ExitCode;

use source::Target;

#[derive(Debug)]
enum Error {
    Usage,
    Stopped,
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
                "usage: kestrel-screencast [--output <name> | --window <identifier>] screenshot <file.png> | stream"
            ),
            Self::Stopped => write!(formatter, "the display stopped being captured"),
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (target, command) = match args.as_slice() {
        [flag, identifier, command @ ..] if flag == "--window" => {
            (Target::Window(identifier.clone()), command)
        }
        [flag, name, command @ ..] if flag == "--output" => {
            (Target::Output(Some(name.clone())), command)
        }
        command => (Target::Output(None), command),
    };
    let result = match command {
        [mode, path] if mode == "screenshot" => screenshot::save(&target, &PathBuf::from(path)),
        [mode] if mode == "stream" => stream::run(&target),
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
