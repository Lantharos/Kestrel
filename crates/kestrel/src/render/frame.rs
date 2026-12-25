use std::os::fd::{FromRawFd, OwnedFd};

use ash::vk;
use ash::vk::TaggedStructure;

use crate::Error;
use crate::gpu::Gpu;

pub(crate) struct Frame {
    pool: vk::CommandPool,
    pub(crate) cmd: vk::CommandBuffer,
    pub(crate) fence: vk::Fence,
    pub(crate) rendered: vk::Semaphore,
    pub(crate) serial: u64,
}

impl Frame {
    pub(crate) fn new(gpu: &Gpu) -> Result<Self, Error> {
        let device = &gpu.device;
        let pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT)
                    .queue_family_index(gpu.family),
                None,
            )?
        };
        let cmd = unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0]
        };
        let fence = unsafe {
            device.create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )?
        };
        Ok(Self {
            pool,
            cmd,
            fence,
            rendered: exportable_semaphore(gpu)?,
            serial: 0,
        })
    }

    pub(crate) fn begin(&self, gpu: &Gpu) -> Result<(), Error> {
        self.wait(gpu)?;
        unsafe {
            gpu.device.reset_fences(&[self.fence])?;
            gpu.device
                .reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())?;
            gpu.device.begin_command_buffer(
                self.cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
        }
        Ok(())
    }

    pub(crate) fn submit(&mut self, gpu: &Gpu, serial: u64) -> Result<OwnedFd, Error> {
        let signals = [vk::SemaphoreSubmitInfo::default()
            .semaphore(self.rendered)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let commands = [vk::CommandBufferSubmitInfo::default().command_buffer(self.cmd)];
        unsafe {
            gpu.device.end_command_buffer(self.cmd)?;
            gpu.device.queue_submit2(
                gpu.queue,
                &[vk::SubmitInfo2::default()
                    .command_buffer_infos(&commands)
                    .signal_semaphore_infos(&signals)],
                self.fence,
            )?;
        }
        self.serial = serial;
        let fd = unsafe {
            gpu.semaphore_fd.get_semaphore_fd(
                &vk::SemaphoreGetFdInfoKHR::default()
                    .semaphore(self.rendered)
                    .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD),
            )?
        };
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub(crate) fn wait(&self, gpu: &Gpu) -> Result<(), vk::Result> {
        unsafe { gpu.device.wait_for_fences(&[self.fence], true, u64::MAX) }
    }

    pub(crate) fn is_done(&self, gpu: &Gpu) -> bool {
        unsafe { gpu.device.get_fence_status(self.fence) }.unwrap_or(false)
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        unsafe {
            gpu.device.destroy_semaphore(self.rendered, None);
            gpu.device.destroy_fence(self.fence, None);
            gpu.device.destroy_command_pool(self.pool, None);
        }
    }
}

fn exportable_semaphore(gpu: &Gpu) -> Result<vk::Semaphore, Error> {
    let mut export = vk::ExportSemaphoreCreateInfo::default()
        .handle_types(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
    Ok(unsafe {
        gpu.device
            .create_semaphore(&vk::SemaphoreCreateInfo::default().push(&mut export), None)?
    })
}
