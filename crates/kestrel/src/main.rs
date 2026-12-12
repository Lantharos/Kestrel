mod backend;
mod event_loop;
mod gpu;
mod motion;
mod output;
mod poller;
mod rect;
mod render;
mod scene;
mod seat;
mod settings;
mod state;
mod surface;
mod wayland;
mod windows;

use std::process::ExitCode;

pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

fn main() -> ExitCode {
    let command: Vec<String> = std::env::args().skip(1).collect();
    match event_loop::run(&command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrel: {error}");
            ExitCode::FAILURE
        }
    }
}
