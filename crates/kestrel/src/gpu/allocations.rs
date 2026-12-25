use std::collections::HashMap;

use ash::vk;

use super::Gpu;
use crate::Error;

const ORDINARY: vk::MemoryPropertyFlags = vk::MemoryPropertyFlags::from_raw(
    vk::MemoryPropertyFlags::DEVICE_LOCAL.as_raw()
        | vk::MemoryPropertyFlags::HOST_VISIBLE.as_raw()
        | vk::MemoryPropertyFlags::HOST_COHERENT.as_raw()
        | vk::MemoryPropertyFlags::HOST_CACHED.as_raw(),
);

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

    pub(crate) fn allocate_for(
        &self,
        requirements: vk::MemoryRequirements,
        preferred: &[vk::MemoryPropertyFlags],
    ) -> Result<(vk::DeviceMemory, vk::MemoryPropertyFlags), Error> {
        let types = &self.memory.memory_types[..self.memory.memory_type_count as usize];
        let mut untried = requirements.memory_type_bits;
        let mut failed: Error = "no memory type fits this resource".into();
        for &wanted in preferred {
            for (index, kind) in types.iter().enumerate() {
                let flags = kind.property_flags;
                if untried & (1 << index) == 0
                    || !flags.contains(wanted)
                    || !ORDINARY.contains(flags)
                {
                    continue;
                }
                untried &= !(1 << index);
                match self.allocate(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(requirements.size)
                        .memory_type_index(index as u32),
                ) {
                    Ok(memory) => return Ok((memory, flags)),
                    Err(
                        error @ (vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
                        | vk::Result::ERROR_OUT_OF_HOST_MEMORY),
                    ) => failed = error.into(),
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Err(failed)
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
