use std::fs::OpenOptions;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

use drm::control::{Device as _, syncobj};

use drm_ffi::{
    DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE, DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_TIMELINE,
    drm_syncobj_handle,
};
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};

use crate::Error;

const FD_TO_HANDLE: Opcode = opcode::read_write::<drm_syncobj_handle>(b'd', 0xC2);

pub(crate) struct RenderNode(OwnedFd);

impl AsFd for RenderNode {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for RenderNode {}
impl drm::control::Device for RenderNode {}

impl RenderNode {
    pub(crate) fn open(minor: i64) -> Result<Self, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("/dev/dri/renderD{minor}"))?;
        Ok(Self(file.into()))
    }

    pub(crate) fn device_number(&self) -> Result<u64, Error> {
        Ok(rustix::fs::fstat(&self.0)?.st_rdev)
    }

    pub(crate) fn import_timeline(&self, fd: BorrowedFd<'_>) -> Result<syncobj::Handle, Error> {
        Ok(self.fd_to_syncobj(fd, false)?)
    }

    pub(crate) fn signal(&self, timeline: syncobj::Handle, point: u64) -> Result<(), Error> {
        Ok(self.syncobj_timeline_signal(&[timeline], &[point])?)
    }

    pub(crate) fn notify_when_signalled(
        &self,
        timeline: syncobj::Handle,
        point: u64,
        eventfd: BorrowedFd<'_>,
    ) -> Result<(), Error> {
        Ok(self.syncobj_eventfd(timeline, point, eventfd, false)?)
    }

    pub(crate) fn create_timeline(&self) -> Result<(syncobj::Handle, OwnedFd), Error> {
        let handle = self.create_syncobj(false)?;
        let fd = self.syncobj_to_fd(handle, false)?;
        Ok((handle, fd))
    }

    pub(crate) fn signal_after(
        &self,
        timeline: syncobj::Handle,
        point: u64,
        sync_file: OwnedFd,
    ) -> Result<(), Error> {
        let mut import = drm_syncobj_handle {
            handle: timeline.into(),
            flags: DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE
                | DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_TIMELINE,
            fd: sync_file.as_raw_fd(),
            pad: 0,
            point,
        };
        unsafe { ioctl(&self.0, Updater::<FD_TO_HANDLE, _>::new(&mut import))? };
        Ok(())
    }

    pub(crate) fn reached(&self, timeline: syncobj::Handle, point: u64) -> Result<bool, Error> {
        let mut signalled = [0];
        self.syncobj_timeline_query(&[timeline], &mut signalled, false)?;
        Ok(signalled[0] >= point)
    }

    pub(crate) fn wait(&self, timeline: syncobj::Handle, point: u64) -> Result<(), Error> {
        self.syncobj_timeline_wait(&[timeline], &[point], i64::MAX, true, true, false)?;
        Ok(())
    }

    pub(crate) fn destroy_timeline(&self, timeline: syncobj::Handle) {
        let _ = self.destroy_syncobj(timeline);
    }
}
