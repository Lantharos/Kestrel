use std::sync::{Arc, Mutex};

use wayland_protocols_wlr::output_management::v1::server::{
    zwlr_output_configuration_head_v1::{self, ZwlrOutputConfigurationHeadV1},
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
};
use wayland_server::protocol::wl_output::Transform;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource, WEnum};

use crate::backend::DisplayMode;
use crate::output::Placement;
use crate::state::State;

const MAX_SCALE: f64 = 4.0;

#[derive(Default)]
pub(crate) struct HeadRequest {
    mode: Option<DisplayMode>,
    position: Option<(i32, i32)>,
    scale: Option<f64>,
    unsupported: bool,
}

pub(crate) struct Configuration {
    serial: u32,
    pending: Mutex<Pending>,
}

#[derive(Default)]
struct Pending {
    heads: Vec<(u32, Arc<Mutex<HeadRequest>>)>,
    disabled: bool,
    used: bool,
}

impl Configuration {
    pub(super) fn new(serial: u32) -> Self {
        Self {
            serial,
            pending: Mutex::new(Pending::default()),
        }
    }
}

enum Outcome {
    Succeeded,
    Failed,
    Cancelled,
}

impl State {
    fn configure_displays(&mut self, configuration: &Configuration, apply: bool) -> Outcome {
        if configuration.serial != self.display_serial {
            return Outcome::Cancelled;
        }
        let pending = configuration
            .pending
            .lock()
            .expect("the configuration lock is never poisoned");
        if pending.disabled {
            return Outcome::Failed;
        }
        let mut placements = Vec::with_capacity(pending.heads.len());
        for (key, request) in &pending.heads {
            let request = request
                .lock()
                .expect("the configuration lock is never poisoned");
            let Some(output) = self.output(*key) else {
                return Outcome::Cancelled;
            };
            let current = output.placement();
            let mode = request.mode.unwrap_or(current.mode);
            let scale = request.scale.unwrap_or(output.scale);
            if request.unsupported
                || !output.info.modes.contains(&mode)
                || !(scale > 0.0 && scale <= MAX_SCALE)
            {
                return Outcome::Failed;
            }
            placements.push((
                *key,
                Placement {
                    origin: request.position.unwrap_or(current.origin),
                    scale_120: (scale * 120.0).round() as u32,
                    mode,
                },
            ));
        }
        drop(pending);
        if apply {
            self.remember_layout(placements);
        }
        Outcome::Succeeded
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, Configuration> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwlrOutputConfigurationV1,
        request: zwlr_output_configuration_v1::Request,
        configuration: &Configuration,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let mut pending = configuration
            .pending
            .lock()
            .expect("the configuration lock is never poisoned");
        match request {
            zwlr_output_configuration_v1::Request::EnableHead { id, head } => {
                let key = *head.data::<u32>().expect("heads carry their output");
                let request = Arc::new(Mutex::new(HeadRequest::default()));
                pending.heads.push((key, request.clone()));
                data_init.init(id, request);
            }
            zwlr_output_configuration_v1::Request::DisableHead { .. } => pending.disabled = true,
            zwlr_output_configuration_v1::Request::Apply
            | zwlr_output_configuration_v1::Request::Test => {
                if std::mem::replace(&mut pending.used, true) {
                    resource.post_error(
                        zwlr_output_configuration_v1::Error::AlreadyUsed,
                        "the configuration was already used",
                    );
                    return;
                }
                drop(pending);
                let apply = matches!(request, zwlr_output_configuration_v1::Request::Apply);
                match state.configure_displays(configuration, apply) {
                    Outcome::Succeeded => resource.succeeded(),
                    Outcome::Failed => resource.failed(),
                    Outcome::Cancelled => resource.cancelled(),
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrOutputConfigurationHeadV1, Arc<Mutex<HeadRequest>>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrOutputConfigurationHeadV1,
        request: zwlr_output_configuration_head_v1::Request,
        head: &Arc<Mutex<HeadRequest>>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut head = head
            .lock()
            .expect("the configuration lock is never poisoned");
        match request {
            zwlr_output_configuration_head_v1::Request::SetMode { mode } => {
                head.mode = mode.data::<(u32, DisplayMode)>().map(|(_, mode)| *mode);
            }
            zwlr_output_configuration_head_v1::Request::SetCustomMode { .. } => {
                head.unsupported = true;
            }
            zwlr_output_configuration_head_v1::Request::SetPosition { x, y } => {
                head.position = Some((x, y));
            }
            zwlr_output_configuration_head_v1::Request::SetTransform { transform } => {
                head.unsupported |= transform != WEnum::Value(Transform::Normal);
            }
            zwlr_output_configuration_head_v1::Request::SetScale { scale } => {
                head.scale = Some(scale);
            }
            _ => {}
        }
    }
}
