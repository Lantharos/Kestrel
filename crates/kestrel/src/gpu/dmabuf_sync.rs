use std::os::fd::{AsFd, FromRawFd, OwnedFd};

use rustix::ioctl::{Opcode, Updater, ioctl, opcode};

const DMA_BUF_SYNC_READ: u32 = 1;

#[repr(C)]
struct ExportSyncFile {
    flags: u32,
    fd: i32,
}

const EXPORT_SYNC_FILE: Opcode = opcode::read_write::<ExportSyncFile>(b'b', 2);

pub(crate) fn writes_fence(dmabuf: impl AsFd) -> rustix::io::Result<OwnedFd> {
    let mut export = ExportSyncFile {
        flags: DMA_BUF_SYNC_READ,
        fd: -1,
    };
    unsafe { ioctl(dmabuf, Updater::<EXPORT_SYNC_FILE, _>::new(&mut export))? };
    Ok(unsafe { OwnedFd::from_raw_fd(export.fd) })
}
