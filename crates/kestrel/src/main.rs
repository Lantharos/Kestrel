mod access;
mod activation;
mod backend;
mod capture;
mod color;
mod event_loop;
mod follow;
mod gpu;
mod health;
mod lock;
mod motion;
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
mod wayland;
mod windows;
mod xwayland;

use std::process::ExitCode;

pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

fn main() -> ExitCode {
    let mut command: Vec<String> = std::env::args().skip(1).collect();
    let choice = match command.first().map(String::as_str) {
        Some("--native") => backend::Choice::Native,
        Some("--nested") => backend::Choice::Nested,
        _ => backend::Choice::Automatic,
    };
    if !matches!(choice, backend::Choice::Automatic) {
        command.remove(0);
    }
    match event_loop::run(choice, &command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrel: {error}");
            ExitCode::FAILURE
        }
    }
}
