use std::collections::HashMap;

use ash::vk;

use super::Gpu;

#[derive(Default)]
pub(crate) struct Allocations {
    live: HashMap<vk::DeviceMemory, u64>,
    bytes: u64,
    pub(crate) peak: u64,
}

impl Gpu {
    pub(crate) fn allocate(
        &self,
        info: &vk::MemoryAllocateInfo<'_>,
    ) -> Result<vk::DeviceMemory, vk::Result> {
        let memory = unsafe { self.device.allocate_memory(info, None)? };
        if let Some(allocations) = &self.allocations {
            let mut usage = allocations.borrow_mut();
            usage.live.insert(memory, info.allocation_size);
            usage.bytes += info.allocation_size;
            usage.peak = usage.peak.max(usage.bytes);
        }
        Ok(memory)
    }

    pub(crate) fn free(&self, memory: vk::DeviceMemory) {
        if let Some(allocations) = &self.allocations {
            let mut usage = allocations.borrow_mut();
            if let Some(bytes) = usage.live.remove(&memory) {
                usage.bytes -= bytes;
            }
        }
        unsafe { self.device.free_memory(memory, None) };
    }
}
