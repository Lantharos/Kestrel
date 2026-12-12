use std::os::fd::OwnedFd;

use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
};

use crate::backend::host::state::HostState as State;

const TABLE_ENTRY_BYTES: usize = 16;

pub(crate) struct DmabufFormats {
    pub(crate) main_device: u64,
    pub(crate) preferred: Vec<(u32, u64)>,
}

#[derive(Default)]
pub(crate) struct FeedbackBuilder {
    table: Vec<(u32, u64)>,
    main_device: u64,
    tranche_device: u64,
    tranche: Vec<(u32, u64)>,
    preferred: Vec<(u32, u64)>,
}

impl FeedbackBuilder {
    fn read_table(&mut self, fd: OwnedFd, size: u32) {
        let size = size as usize;
        let Ok(mapped) = (unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                size,
                rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::PRIVATE,
                &fd,
                0,
            )
        }) else {
            return;
        };
        let bytes = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), size) };
        let (entries, _) = bytes.as_chunks::<TABLE_ENTRY_BYTES>();
        self.table = entries
            .iter()
            .map(|entry| {
                let (format, rest) = entry.split_first_chunk::<4>().expect("sixteen bytes");
                let (_, modifier) = rest.split_last_chunk::<8>().expect("twelve bytes");
                (u32::from_ne_bytes(*format), u64::from_ne_bytes(*modifier))
            })
            .collect();
        unsafe { rustix::mm::munmap(mapped, size).expect("the table was mapped above") };
    }

    fn finish(&mut self) -> DmabufFormats {
        DmabufFormats {
            main_device: self.main_device,
            preferred: std::mem::take(&mut self.preferred),
        }
    }
}

fn device_number(bytes: &[u8]) -> u64 {
    bytes.try_into().map(u64::from_ne_bytes).unwrap_or_default()
}

impl Dispatch<zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_linux_dmabuf_feedback_v1::Event;
        let feedback = &mut state.feedback;
        match event {
            Event::FormatTable { fd, size } => feedback.read_table(fd, size),
            Event::MainDevice { device } => feedback.main_device = device_number(&device),
            Event::TrancheTargetDevice { device } => {
                feedback.tranche_device = device_number(&device)
            }
            Event::TrancheFormats { indices } => {
                let table = &feedback.table;
                feedback.tranche.extend(
                    indices
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .filter_map(|index| table.get(u16::from_ne_bytes(*index) as usize)),
                );
            }
            Event::TrancheDone => {
                let tranche = std::mem::take(&mut feedback.tranche);
                if feedback.tranche_device == feedback.main_device {
                    feedback.preferred.extend(tranche);
                }
            }
            Event::Done => state.formats = Some(feedback.finish()),
            _ => {}
        }
    }
}

delegate_noop!(State: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1);
delegate_noop!(State: ignore zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1);
