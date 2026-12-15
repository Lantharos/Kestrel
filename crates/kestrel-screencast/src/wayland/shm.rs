use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

pub(crate) struct Shm {
    fd: OwnedFd,
    pointer: *mut std::ffi::c_void,
    len: usize,
}

impl Shm {
    pub(crate) fn new(len: usize) -> rustix::io::Result<Self> {
        let fd = memfd_create("kestrel-screencast", MemfdFlags::CLOEXEC)?;
        ftruncate(&fd, len as u64)?;
        let pointer = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &fd,
                0,
            )?
        };
        Ok(Self { fd, pointer, len })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.pointer.cast(), self.len) }
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.pointer, self.len) };
    }
}
