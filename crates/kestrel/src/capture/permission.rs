use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};

use luft_identity::program;

const CAPTURE_PROGRAMS: [&str; 1] = ["/usr/libexec/kestrel-screencast"];

pub(crate) fn allowed(stream: impl AsFd) -> bool {
    peer_pidfd(stream)
        .and_then(|pidfd| program::of_process(pidfd.as_fd()))
        .is_some_and(|program| CAPTURE_PROGRAMS.iter().any(|path| program.is(path)))
}

fn peer_pidfd(stream: impl AsFd) -> Option<OwnedFd> {
    let mut pidfd: libc::c_int = -1;
    let mut len = size_of::<libc::c_int>() as libc::socklen_t;
    let got = unsafe {
        libc::getsockopt(
            stream.as_fd().as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            (&raw mut pidfd).cast(),
            &raw mut len,
        )
    };
    (got == 0 && pidfd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(pidfd) })
}
