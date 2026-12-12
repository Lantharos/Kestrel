use std::os::fd::{AsFd, OwnedFd};
use std::sync::Mutex;

use rustix::fs::{MemfdFlags, SealFlags};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::Error;
use crate::render::Renderer;
use crate::render::texture::{DmabufParams, DmabufPlane, ImportableModifier};
use crate::state::State;
use crate::surface::{BufferData, DmabufBuffer};

pub(crate) struct DmabufFeedback {
    table: OwnedFd,
    table_size: u32,
    modifiers: Vec<ImportableModifier>,
    device: u64,
}

impl DmabufFeedback {
    pub(crate) fn new(renderer: &Renderer) -> Result<Self, Error> {
        let modifiers = renderer.importable_modifiers().to_vec();
        let mut bytes = Vec::with_capacity(modifiers.len() * 16);
        for modifier in &modifiers {
            bytes.extend_from_slice(&modifier.fourcc.to_ne_bytes());
            bytes.extend_from_slice(&0u32.to_ne_bytes());
            bytes.extend_from_slice(&modifier.modifier.to_ne_bytes());
        }
        let table = rustix::fs::memfd_create(
            "kestrel-dmabuf-formats",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?;
        rustix::io::write(&table, &bytes)?;
        rustix::fs::fcntl_add_seals(
            &table,
            SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL,
        )?;
        Ok(Self {
            table,
            table_size: bytes.len() as u32,
            modifiers,
            device: renderer.gpu().render_device,
        })
    }

    fn send(&self, feedback: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1) {
        let device = self.device.to_ne_bytes().to_vec();
        feedback.format_table(self.table.as_fd(), self.table_size);
        feedback.main_device(device.clone());
        feedback.tranche_target_device(device);
        feedback.tranche_flags(zwp_linux_dmabuf_feedback_v1::TrancheFlags::empty());
        feedback.tranche_formats(
            (0..self.modifiers.len() as u16)
                .flat_map(u16::to_ne_bytes)
                .collect(),
        );
        feedback.tranche_done();
        feedback.done();
    }

    fn find(&self, fourcc: u32, modifier: u64) -> Option<&ImportableModifier> {
        self.modifiers
            .iter()
            .find(|known| known.fourcc == fourcc && known.modifier == modifier)
    }
}

impl GlobalDispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let dmabuf = data_init.init(resource, ());
        if dmabuf.version() < 4 {
            for modifier in &state.dmabuf_feedback.modifiers {
                dmabuf.modifier(
                    modifier.fourcc,
                    (modifier.modifier >> 32) as u32,
                    modifier.modifier as u32,
                );
            }
        }
    }
}

impl Dispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        request: zwp_linux_dmabuf_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_linux_dmabuf_v1::Request::CreateParams { params_id } => {
                data_init.init(
                    params_id,
                    Mutex::new(Some(Vec::<(u32, DmabufPlane, u64)>::new())),
                );
            }
            zwp_linux_dmabuf_v1::Request::GetDefaultFeedback { id }
            | zwp_linux_dmabuf_v1::Request::GetSurfaceFeedback { id, .. } => {
                let feedback = data_init.init(id, ());
                state.dmabuf_feedback.send(&feedback);
            }
            _ => {}
        }
    }
}

type Params = Mutex<Option<Vec<(u32, DmabufPlane, u64)>>>;

impl Dispatch<zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, Params> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        request: zwp_linux_buffer_params_v1::Request,
        params: &Params,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwp_linux_buffer_params_v1::{Error as ParamsError, Request};
        let mut params = params.lock().expect("params locks are never poisoned");
        match request {
            Request::Add {
                fd,
                plane_idx,
                offset,
                stride,
                modifier_hi,
                modifier_lo,
            } => {
                let Some(planes) = params.as_mut() else {
                    resource.post_error(ParamsError::AlreadyUsed, "these params were used");
                    return;
                };
                if plane_idx > 3 || planes.iter().any(|(index, ..)| *index == plane_idx) {
                    resource.post_error(ParamsError::PlaneSet, "this plane is already set");
                    return;
                }
                let modifier = (u64::from(modifier_hi) << 32) | u64::from(modifier_lo);
                planes.push((plane_idx, DmabufPlane { fd, offset, stride }, modifier));
            }
            Request::Create {
                width,
                height,
                format,
                ..
            } => {
                let Some(planes) = params.take() else {
                    resource.post_error(ParamsError::AlreadyUsed, "these params were used");
                    return;
                };
                match state.import(planes, width, height, format) {
                    Ok(data) => {
                        let Ok(buffer) = client
                            .create_resource::<WlBuffer, BufferData, State>(display, 1, data.0)
                        else {
                            return;
                        };
                        state.dmabuf_textures.insert(buffer.id(), data.1);
                        resource.created(&buffer);
                    }
                    Err(_) => resource.failed(),
                }
            }
            Request::CreateImmed {
                buffer_id,
                width,
                height,
                format,
                ..
            } => {
                let Some(planes) = params.take() else {
                    resource.post_error(ParamsError::AlreadyUsed, "these params were used");
                    return;
                };
                match state.import(planes, width, height, format) {
                    Ok((data, texture)) => {
                        let buffer = data_init.init(buffer_id, data);
                        state.dmabuf_textures.insert(buffer.id(), texture);
                    }
                    Err(error) => resource.post_error(ParamsError::InvalidWlBuffer, error),
                }
            }
            _ => {}
        }
    }
}

impl State {
    fn import(
        &mut self,
        mut planes: Vec<(u32, DmabufPlane, u64)>,
        width: i32,
        height: i32,
        fourcc: u32,
    ) -> Result<(BufferData, crate::render::TextureId), String> {
        planes.sort_by_key(|(index, ..)| *index);
        let modifier = planes
            .first()
            .map(|(.., modifier)| *modifier)
            .ok_or("no planes")?;
        let known = self
            .dmabuf_feedback
            .find(fourcc, modifier)
            .ok_or("unsupported format and modifier")?;
        let contiguous = planes
            .iter()
            .enumerate()
            .all(|(index, (plane, ..))| *plane == index as u32);
        if !contiguous || planes.len() != known.planes as usize || width <= 0 || height <= 0 {
            return Err("incomplete or invalid planes".into());
        }
        let params = DmabufParams {
            size: (width as u32, height as u32),
            fourcc,
            modifier,
            planes: planes.into_iter().map(|(_, plane, _)| plane).collect(),
        };
        let texture = self
            .renderer
            .import_dmabuf(&params)
            .map_err(|error| error.to_string())?;
        Ok((BufferData::Dmabuf(DmabufBuffer { params }), texture))
    }
}

impl Dispatch<zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        _: zwp_linux_dmabuf_feedback_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
