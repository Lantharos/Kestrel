use std::fs;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};

use crate::Error;

const FOLDER: &str = "/tmp/.X11-unix";
const DISPLAYS: std::ops::Range<u32> = 1..64;
const BACKLOG: i32 = 64;

pub(crate) struct Sockets {
    pub(crate) display: u32,
    pub(crate) listener: OwnedFd,
    lock: PathBuf,
    path: PathBuf,
}

impl Sockets {
    pub(crate) fn open() -> Result<Self, Error> {
        fs::create_dir_all(FOLDER)?;
        for display in DISPLAYS {
            let Some(lock) = take_lock(display) else {
                continue;
            };
            let path = PathBuf::from(format!("{FOLDER}/X{display}"));
            match listen(&path) {
                Ok(listener) => {
                    return Ok(Self {
                        display,
                        listener,
                        lock,
                        path,
                    });
                }
                Err(_) => {
                    let _ = fs::remove_file(&lock);
                }
            }
        }
        Err("there is no free X11 display".into())
    }

    pub(crate) fn turn_away(&self) {
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        while poll(
            &mut [PollFd::new(&self.listener, PollFlags::IN)],
            Some(&now),
        )
        .is_ok_and(|waiting| waiting > 0)
            && rustix::net::accept(&self.listener).is_ok()
        {}
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(&self.lock);
    }
}

fn take_lock(display: u32) -> Option<PathBuf> {
    let lock = PathBuf::from(format!("/tmp/.X{display}-lock"));
    for _ in 0..2 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
        {
            Ok(mut file) => {
                writeln!(file, "{:>10}", std::process::id()).ok()?;
                return Some(lock);
            }
            Err(_) if stale(&lock) => {
                fs::remove_file(&lock).ok()?;
            }
            Err(_) => return None,
        }
    }
    None
}

fn stale(lock: &PathBuf) -> bool {
    fs::read_to_string(lock)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .is_some_and(|pid| !PathBuf::from(format!("/proc/{pid}")).exists())
}

fn listen(path: &PathBuf) -> Result<OwnedFd, Error> {
    let _ = fs::remove_file(path);
    let filed = socket()?;
    rustix::net::bind(&filed, &SocketAddrUnix::new(path)?)?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    rustix::net::listen(&filed, BACKLOG)?;
    Ok(filed)
}

fn socket() -> Result<OwnedFd, Error> {
    Ok(rustix::net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?)
}
