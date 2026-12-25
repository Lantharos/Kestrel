use ash::vk;

use crate::Error;
use crate::gpu::Gpu;

pub(crate) struct HostBuffer {
    pub(crate) buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    capacity: u64,
    coherent: bool,
}

impl HostBuffer {
    pub(crate) fn new(
        gpu: &Gpu,
        capacity: u64,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, Error> {
        Self::allocate(gpu, capacity, usage, false)
    }

    pub(crate) fn readback(gpu: &Gpu, capacity: u64) -> Result<Self, Error> {
        Self::allocate(gpu, capacity, vk::BufferUsageFlags::TRANSFER_DST, true)
    }

    fn allocate(
        gpu: &Gpu,
        capacity: u64,
        usage: vk::BufferUsageFlags,
        prefer_cached: bool,
    ) -> Result<Self, Error> {
        let device = &gpu.device;
        let buffer = unsafe {
            device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(capacity)
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?
        };
        let mut made = Self {
            buffer,
            memory: vk::DeviceMemory::null(),
            mapped: std::ptr::null_mut(),
            capacity,
            coherent: true,
        };
        if let Err(error) = made.back(gpu, prefer_cached) {
            made.destroy(gpu);
            return Err(error);
        }
        Ok(made)
    }

    fn back(&mut self, gpu: &Gpu, prefer_cached: bool) -> Result<(), Error> {
        let device = &gpu.device;
        let requirements = unsafe { device.get_buffer_memory_requirements(self.buffer) };
        let visible = vk::MemoryPropertyFlags::HOST_VISIBLE;
        let coherent = vk::MemoryPropertyFlags::HOST_COHERENT;
        let cached = vk::MemoryPropertyFlags::HOST_CACHED;
        let preferred = [
            visible | cached | coherent,
            visible | cached,
            visible | coherent,
        ];
        let (memory, flags) = gpu.allocate_for(
            requirements,
            if prefer_cached {
                &preferred
            } else {
                &preferred[2..]
            },
        )?;
        self.memory = memory;
        self.coherent = flags.contains(coherent);
        unsafe {
            device.bind_buffer_memory(self.buffer, memory, 0)?;
            self.mapped = device
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
                .cast();
        }
        Ok(())
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.capacity
    }

    pub(crate) fn slice_mut(&mut self, offset: u64, len: u64) -> &mut [u8] {
        assert!(offset + len <= self.capacity);
        unsafe { std::slice::from_raw_parts_mut(self.mapped.add(offset as usize), len as usize) }
    }

    pub(crate) fn read(&self, gpu: &Gpu, offset: u64, len: u64) -> &[u8] {
        assert!(offset + len <= self.capacity);
        if !self.coherent {
            let range = vk::MappedMemoryRange::default()
                .memory(self.memory)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            let _ = unsafe { gpu.device.invalidate_mapped_memory_ranges(&[range]) };
        }
        unsafe { std::slice::from_raw_parts(self.mapped.add(offset as usize), len as usize) }
    }

    pub(crate) fn destroy(&mut self, gpu: &Gpu) {
        unsafe {
            gpu.device.destroy_buffer(self.buffer, None);
            gpu.free(self.memory);
        }
    }
}
