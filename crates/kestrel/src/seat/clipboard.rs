use super::Selection;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use std::{
    io::Read,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use wayland_server::{Resource, backend::ObjectId};

const LIMIT: usize = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub(crate) struct Saved(Arc<Contents>);

struct Contents {
    formats: Vec<String>,
    requests: std::sync::Mutex<Option<mpsc::SyncSender<(String, OwnedFd)>>>,
}

impl PartialEq for Saved {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Saved {
    pub(crate) fn retire(&self) {
        self.0.requests.lock().unwrap().take();
    }

    pub(super) fn formats(&self) -> Vec<String> {
        self.0.formats.clone()
    }
    pub(super) fn send(&self, mime: String, fd: BorrowedFd<'_>) {
        if let Ok(fd) = fd.try_clone_to_owned()
            && let Some(requests) = self.0.requests.lock().unwrap().as_ref()
        {
            let _ = requests.try_send((mime, fd));
        }
    }
}

impl Selection {
    pub(crate) fn save_for_switch(&self, window: &ObjectId) -> Option<Self> {
        let Self::Client(source) = self else {
            return None;
        };
        if !source.id().same_client_as(window) {
            return None;
        }
        let mut formats = self.mime_types();
        formats.dedup();
        if formats.is_empty() || formats.len() > 16 {
            return None;
        }
        let mut streams = Vec::new();
        for mime in &formats {
            let (read, write) = UnixStream::pair().ok()?;
            read.set_read_timeout(Some(TIMEOUT)).ok()?;
            source.send(mime.clone(), write.as_fd());
            streams.push((mime.clone(), read));
        }
        let (requests, serve) = mpsc::sync_channel::<(String, OwnedFd)>(8);
        std::thread::Builder::new()
            .name("tandem-selection".into())
            .spawn(move || {
                let mut data = Vec::new();
                let mut remaining = LIMIT;
                for (mime, stream) in streams {
                    let mut bytes = Vec::new();
                    if stream
                        .take(remaining as u64 + 1)
                        .read_to_end(&mut bytes)
                        .is_ok()
                        && bytes.len() <= remaining
                    {
                        remaining -= bytes.len();
                        data.push((mime, bytes));
                    }
                }
                for (mime, fd) in serve {
                    if let Some((_, bytes)) = data.iter().find(|(name, _)| *name == mime) {
                        write_data(&fd, bytes)
                    }
                }
            })
            .ok()?;
        Some(Self::Saved(Saved(Arc::new(Contents {
            formats,
            requests: std::sync::Mutex::new(Some(requests)),
        }))))
    }
}

fn write_data(fd: &OwnedFd, mut bytes: &[u8]) {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    let Ok(flags) = fcntl_getfl(fd) else { return };
    if fcntl_setfl(fd, flags | OFlags::NONBLOCK).is_err() {
        return;
    }
    let deadline = Instant::now() + TIMEOUT;
    while !bytes.is_empty() {
        match rustix::io::write(fd, bytes) {
            Ok(0) => return,
            Ok(n) => bytes = &bytes[n..],
            Err(Errno::AGAIN) => {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                    return;
                };
                let Ok(timeout) = Timespec::try_from(left) else {
                    return;
                };
                if !matches!(
                    poll(&mut [PollFd::new(fd, PollFlags::OUT)], Some(&timeout)),
                    Ok(1)
                ) {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}
