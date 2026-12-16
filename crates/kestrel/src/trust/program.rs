use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

use luft_identity::program;

const CAPTURE_PROGRAMS: [&str; 1] = ["/usr/libexec/kestrel-screencast"];
const SHELL: &str = "/usr/libexec/roof/shell";

pub(super) fn may_capture(pidfd: BorrowedFd<'_>) -> bool {
    program::of_process(pidfd).is_some_and(|program| {
        CAPTURE_PROGRAMS
            .iter()
            .any(|installed| program.is(installed))
    })
}

pub(super) fn is_shell(pidfd: BorrowedFd<'_>) -> bool {
    program::of_process(pidfd).is_some_and(|program| program.is(SHELL))
}

pub(super) fn peer_pidfd(stream: impl AsFd) -> Option<OwnedFd> {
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
