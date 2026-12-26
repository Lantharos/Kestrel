use std::sync::{Arc, Mutex};

use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self, Error as ParamsError, Flags},
    zwp_linux_dmabuf_v1,
};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::render::texture::{ClientFormat, DmabufParams, DmabufPlane};
use crate::state::State;
use crate::surface::{BufferData, DmabufBuffer};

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
            zwp_linux_dmabuf_v1::Request::GetDefaultFeedback { id } => {
                let feedback = data_init.init(id, ());
                state.dmabuf_feedback.send(&feedback, None);
            }
            zwp_linux_dmabuf_v1::Request::GetSurfaceFeedback { id, surface } => {
                let feedback = data_init.init(id, ());
                state.follow_feedback(surface.id(), feedback);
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
        use zwp_linux_buffer_params_v1::Request;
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
                flags,
            } => {
                let Some(planes) = params.take() else {
                    resource.post_error(ParamsError::AlreadyUsed, "these params were used");
                    return;
                };
                match state.import(planes, width, height, format, flags) {
                    Ok(data) => {
                        let Ok(buffer) =
                            client.create_resource::<WlBuffer, BufferData, State>(display, 1, data)
                        else {
                            return;
                        };
                        resource.created(&buffer);
                    }
                    Err((ParamsError::InvalidWlBuffer, _)) => resource.failed(),
                    Err((code, error)) => resource.post_error(code, error),
                }
            }
            Request::CreateImmed {
                buffer_id,
                width,
                height,
                format,
                flags,
            } => {
                let Some(planes) = params.take() else {
                    resource.post_error(ParamsError::AlreadyUsed, "these params were used");
                    return;
                };
                match state.import(planes, width, height, format, flags) {
                    Ok(data) => {
                        data_init.init(buffer_id, data);
                    }
                    Err((code, error)) => resource.post_error(code, error),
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
        flags: WEnum<Flags>,
    ) -> Result<BufferData, (ParamsError, String)> {
        let invalid = |error: String| (ParamsError::InvalidWlBuffer, error);
        let bottom_up = match flags.into_result() {
            Ok(flags) if !flags.intersects(Flags::Interlaced | Flags::BottomFirst) => {
                flags.contains(Flags::YInvert)
            }
            _ => return Err(invalid("interlaced pictures are not supported".into())),
        };
        planes.sort_by_key(|(index, ..)| *index);
        let modifier = planes
            .first()
            .map(|(.., modifier)| *modifier)
            .ok_or_else(|| invalid("no planes".into()))?;
        let known = self.dmabuf_feedback.find(fourcc, modifier);
        let (Some(known), Some(format)) = (known, ClientFormat::from_fourcc(fourcc)) else {
            return Err(invalid("unsupported format and modifier".into()));
        };
        let contiguous = planes
            .iter()
            .enumerate()
            .all(|(index, (plane, ..))| *plane == index as u32);
        if !contiguous || planes.len() != known.planes as usize || width <= 0 || height <= 0 {
            return Err(invalid("incomplete or invalid planes".into()));
        }
        let params = DmabufParams {
            size: (width as u32, height as u32),
            fourcc,
            modifier,
            bottom_up,
            planes: planes.into_iter().map(|(_, plane, _)| plane).collect(),
        };
        if params
            .reaches_past_its_end(format)
            .map_err(|error| invalid(error.to_string()))?
        {
            return Err((
                ParamsError::OutOfBounds,
                "the picture reaches past the end of its buffer".into(),
            ));
        }
        let texture = self
            .renderer
            .import_dmabuf(&params)
            .map_err(|error| invalid(error.to_string()))?;
        let dmabuf = Arc::new(DmabufBuffer { params, texture });
        self.dmabufs.insert(texture, dmabuf.clone());
        Ok(BufferData::Dmabuf(dmabuf))
    }
}
