use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::Command;

use crate::Error;
use crate::backend::Choice;

const PEEK_HOST: &str = "/usr/libexec/roof/peek";
const ROOF_BUILD: &str = "ROOF_BUILDDIR";
const HANDED: [&str; 2] = ["PEEK_OWNER_FD", "PEEK_READY_FD"];

/// The descriptors peek run hands the program of a hidden display, kept
/// from everything else Kestrel starts.
#[derive(Default)]
pub(crate) struct Handed(Vec<OwnedFd>);

impl Handed {
    fn take() -> Result<Self, Error> {
        let mut handed = Vec::new();
        for name in HANDED {
            let Ok(number) = std::env::var(name) else {
                continue;
            };
            let fd = unsafe { OwnedFd::from_raw_fd(number.parse()?) };
            rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
            handed.push(fd);
        }
        Ok(Self(handed))
    }

    pub(crate) fn pass_to(&self, command: &mut Command) {
        let numbers: Vec<RawFd> = self.0.iter().map(AsRawFd::as_raw_fd).collect();
        unsafe {
            command.pre_exec(move || {
                for &fd in &numbers {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
}

pub(crate) struct Options {
    pub(crate) choice: Choice,
    pub(crate) socket: Option<String>,
    pub(crate) command: Vec<String>,
    pub(crate) handed: Handed,
}

impl Options {
    pub(crate) fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Self, Error> {
        let mut options = Self {
            choice: Choice::Automatic,
            socket: None,
            command: Vec::new(),
            handed: Handed::default(),
        };
        let mut headless = false;
        let mut peek = false;
        let mut size = None;
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--native" => options.choice = Choice::Native,
                "--nested" => options.choice = Choice::Nested,
                "--headless" => headless = true,
                "--peek" => peek = true,
                "--virtual-monitor" => {
                    size = Some(parse_size(
                        &arguments.next().ok_or("--virtual-monitor needs a size")?,
                    )?)
                }
                "--wayland-display" => {
                    options.socket = Some(arguments.next().ok_or("--wayland-display needs a name")?)
                }
                "--" => {
                    options.command.extend(arguments.by_ref());
                }
                _ => {
                    options.command.push(argument);
                    options.command.extend(arguments.by_ref());
                }
            }
        }
        if headless {
            options.choice = size.ok_or("--headless needs --virtual-monitor")?;
        }
        if peek {
            if !options.command.is_empty() {
                return Err("--peek starts its own program".into());
            }
            options.command.push(peek_host());
            options.handed = Handed::take()?;
        }
        Ok(options)
    }
}

fn peek_host() -> String {
    std::env::var(ROOF_BUILD).map_or_else(|_| PEEK_HOST.into(), |build| format!("{build}/peek"))
}

fn parse_size(text: &str) -> Result<Choice, Error> {
    let (pixels, physical_mm) = match text.split_once(':') {
        Some((pixels, mm)) => {
            let (w, h) = mm
                .strip_suffix("mm")
                .and_then(|size| size.split_once('x'))
                .ok_or("physical sizes look like 344x194mm")?;
            let size = (w.parse()?, h.parse()?);
            if size.0 <= 0 || size.1 <= 0 {
                return Err("physical size must be positive".into());
            }
            (pixels, size)
        }
        None => (text, (0, 0)),
    };
    let (width, height) = pixels.split_once('x').ok_or("sizes look like 1280x800")?;
    Ok(Choice::Headless {
        size: (width.parse()?, height.parse()?),
        physical_mm,
    })
}
