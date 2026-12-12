use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Arc;

use drm::control::syncobj;

use crate::Error;
use crate::gpu::RenderNode;

pub(crate) struct Timeline {
    node: Arc<RenderNode>,
    handle: syncobj::Handle,
}

impl Timeline {
    pub(crate) fn import(node: &Arc<RenderNode>, fd: BorrowedFd<'_>) -> Result<Self, Error> {
        Ok(Self {
            handle: node.import_timeline(fd)?,
            node: node.clone(),
        })
    }

    pub(crate) fn notify_when_signalled(
        &self,
        point: u64,
        eventfd: BorrowedFd<'_>,
    ) -> Result<(), Error> {
        self.node.notify_when_signalled(self.handle, point, eventfd)
    }

    pub(crate) fn signal(&self, point: u64) -> Result<(), Error> {
        self.node.signal(self.handle, point)
    }

    pub(crate) fn signal_after(&self, point: u64, sync_file: OwnedFd) -> Result<(), Error> {
        self.node.signal_after(self.handle, point, sync_file)
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.node.destroy_timeline(self.handle);
    }
}
