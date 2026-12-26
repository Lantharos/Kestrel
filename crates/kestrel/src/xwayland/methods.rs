use std::process::Command;

use rustix::process::{Pid, WaitOptions, waitpid};

use crate::state::State;

const SERVER: &str = "/usr/libexec/ibus-x11";

impl State {
    pub(crate) fn follow_input_methods(&mut self) {
        let offered = self.input_sources.offers_engines();
        let display = self.xwayland.display();
        let xwayland = &mut self.xwayland;
        let (Some(_), Some(process), Some(display)) =
            (&xwayland.wm, &mut xwayland.process, display)
        else {
            return;
        };
        if offered == process.ibus.is_some() {
            return;
        }
        if let Some(mut server) = process.ibus.take() {
            let _ = server.kill();
            reap(vec![Pid::from_child(&server)]);
            return;
        }
        let mut server = Command::new(SERVER);
        server
            .env("DISPLAY", display)
            .env("GDK_BACKEND", "x11")
            .env("WAYLAND_DISPLAY", &xwayland.wayland);
        crate::limits::restore(&mut server);
        match server.spawn() {
            Ok(child) => process.ibus = Some(child),
            Err(error) => eprintln!("kestrel: X11 input methods unavailable: {error}"),
        }
    }
}

pub(super) fn reap(ended: Vec<Pid>) {
    let _ = std::thread::Builder::new()
        .name("kestrel-x11-ended".into())
        .spawn(move || {
            for pid in ended {
                let _ = waitpid(Some(pid), WaitOptions::empty());
            }
        });
}
