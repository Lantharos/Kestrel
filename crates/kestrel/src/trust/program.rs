use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

use luft_identity::program;

pub(super) fn identify(pidfd: BorrowedFd<'_>, trust: &mut super::Trust) {
    if let Some(program) = program::of_process(pidfd) {
        trust.capture = program.is("/usr/libexec/kestrel-screencast");
        trust.shell = program.is("/usr/libexec/roof/shell");
        trust.keyboard = program.is("/usr/libexec/roof/keyboard");
        trust.tandem = program.is("/usr/libexec/roof/tandem");
    }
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
