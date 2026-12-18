use std::fs::OpenOptions;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::Mutex;

use drm::control::{Device as _, syncobj};

use drm_ffi::{
    DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE, DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_TIMELINE,
    drm_syncobj_handle,
};
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};

use crate::Error;

const FD_TO_HANDLE: Opcode = opcode::read_write::<drm_syncobj_handle>(b'd', 0xC2);

pub(crate) struct RenderNode {
    fd: OwnedFd,
    virtio_fence: Option<Mutex<syncobj::Handle>>,
}

impl AsFd for RenderNode {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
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
        let mut node = Self {
            fd: file.into(),
            virtio_fence: None,
        };
        if drm::Device::get_driver(&node)?.name() == "virtio_gpu" {
            node.virtio_fence = Some(Mutex::new(node.create_syncobj(false)?));
        }
        Ok(node)
    }

    pub(crate) fn virgl_formats(&self) -> Option<VirglFormats> {
        #[repr(C)]
        struct VirtGpuGetCaps {
            cap_set_id: u32,
            cap_set_ver: u32,
            addr: u64,
            size: u32,
            pad: u32,
        }

        const GET_CAPS: Opcode = opcode::read_write::<VirtGpuGetCaps>(b'd', 0x49);
        const VIRGL2: u32 = 2;
        const CAPABILITY_BITS_V2: usize = 688 / size_of::<u32>();
        const QUERY_FORMAT_MODIFIER: u32 = 1 << 19;

        let mut caps = [0u32; CAPABILITY_BITS_V2 + 1];
        let mut request = VirtGpuGetCaps {
            cap_set_id: VIRGL2,
            cap_set_ver: 1,
            addr: caps.as_mut_ptr() as u64,
            size: size_of_val(&caps) as u32,
            pad: 0,
        };
        unsafe { ioctl(&self.fd, Updater::<GET_CAPS, _>::new(&mut request)) }.ok()?;
        if caps[CAPABILITY_BITS_V2] & QUERY_FORMAT_MODIFIER == 0 {
            return None;
        }
        let mut scanout = [0u32; 16];
        scanout.copy_from_slice(&caps[CAPABILITY_BITS_V2 - 16..CAPABILITY_BITS_V2]);
        Some(VirglFormats(scanout))
    }

    pub(crate) fn device_number(&self) -> Result<u64, Error> {
        Ok(rustix::fs::fstat(&self.fd)?.st_rdev)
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
        if let Some(fence) = &self.virtio_fence {
            let binary = fence.lock().expect("virtio fence import");
            self.import_fence(*binary, 0, sync_file.as_fd())?;
            self.syncobj_timeline_transfer(*binary, timeline, 0, point)?;
            Ok(())
        } else {
            self.import_fence(timeline, point, sync_file.as_fd())
        }
    }

    fn import_fence(
        &self,
        handle: syncobj::Handle,
        point: u64,
        sync_file: BorrowedFd<'_>,
    ) -> Result<(), Error> {
        let mut import = drm_syncobj_handle {
            handle: handle.into(),
            flags: DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE,
            fd: sync_file.as_raw_fd(),
            pad: 0,
            point,
        };
        if point != 0 {
            import.flags |= DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_TIMELINE;
        }
        unsafe { ioctl(&self.fd, Updater::<FD_TO_HANDLE, _>::new(&mut import))? };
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

impl Drop for RenderNode {
    fn drop(&mut self) {
        if let Some(fence) = self.virtio_fence.take()
            && let Ok(handle) = fence.into_inner()
        {
            let _ = self.destroy_syncobj(handle);
        }
    }
}

pub(crate) struct VirglFormats([u32; 16]);

impl VirglFormats {
    pub(crate) fn supports(&self, fourcc: u32) -> bool {
        let format = match &fourcc.to_le_bytes() {
            b"AR24" => 1,
            b"XR24" => 2,
            b"AB24" => 67,
            b"XB24" => 134,
            b"AR30" => 131,
            b"XR30" => 233,
            b"AB30" => 8,
            b"XB30" => 308,
            b"AB4H" => 94,
            b"XB4H" => 236,
            _ => return false,
        };
        self.0[format / 32] & (1 << (format % 32)) != 0
    }
}
