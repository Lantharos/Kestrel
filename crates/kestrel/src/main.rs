mod access;
mod activation;
mod backend;
mod board;
mod capture;
mod color;
mod confinement;
mod event_loop;
mod follow;
mod gpu;
mod health;
mod limits;
mod loading;
mod lock;
mod motion;
mod options;
mod output;
mod poller;
mod recovery;
mod rect;
mod remote;
mod render;
mod scene;
mod seat;
mod settings;
mod shortcuts;
mod state;
mod surface;
mod timer;
mod trust;
mod visuals;
mod wayland;
mod windows;
mod workspaces;
mod xwayland;

use std::process::ExitCode;

pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

fn main() -> ExitCode {
    luft_dbus::panics::report();
    match options::Options::parse(std::env::args().skip(1)).and_then(event_loop::run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrel: {error}");
            ExitCode::FAILURE
        }
    }
}
