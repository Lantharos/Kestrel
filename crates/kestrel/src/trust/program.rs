use std::fs::{self, File};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use luft_identity::program;

pub(super) fn identify(pidfd: BorrowedFd<'_>, trust: &mut super::Trust) {
    if let Some(program) = program::of_process(pidfd) {
        trust.capture = program.is("/usr/libexec/kestrel-screencast");
        trust.shell = program.is("/usr/libexec/roof/shell");
        trust.keyboard = program.is("/usr/libexec/roof/keyboard");
        trust.tandem = program.is("/usr/libexec/roof/tandem");
    }
}

pub(crate) fn runs_kestrel(pid: i32) -> bool {
    let Ok(peer) = File::open(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let same = peer.metadata().is_ok_and(|peer| {
        fs::metadata("/proc/self/exe")
            .is_ok_and(|us| (peer.dev(), peer.ino()) == (us.dev(), us.ino()))
    });
    same || program::is_installed_file(peer.into(), Path::new("/usr/bin/kestrel"))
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
