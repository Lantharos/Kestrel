use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::OnceLock;

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

static INHERITED: OnceLock<Rlimit> = OnceLock::new();

pub(crate) fn raise() {
    let inherited = *INHERITED.get_or_init(|| getrlimit(Resource::Nofile));
    let most = Rlimit {
        current: inherited.maximum,
        maximum: inherited.maximum,
    };
    if let Err(error) = setrlimit(Resource::Nofile, most) {
        eprintln!("kestrel: could not raise the limit on open files: {error}");
    }
}

pub(crate) fn restore(command: &mut Command) {
    if let Some(&inherited) = INHERITED.get() {
        unsafe {
            command.pre_exec(move || Ok(setrlimit(Resource::Nofile, inherited)?));
        }
    }
}
