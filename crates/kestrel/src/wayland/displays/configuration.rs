use std::sync::{Arc, Mutex};

use wayland_protocols_wlr::output_management::v1::server::{
    zwlr_output_configuration_head_v1::{self, ZwlrOutputConfigurationHeadV1},
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::AdaptiveSyncState,
};
use wayland_server::protocol::wl_output::Transform;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource, WEnum};

use crate::backend::{DisplayMode, OutputInfo};
use crate::output::{Placement, identity};
use crate::state::State;

const MAX_SCALE: f64 = 4.0;

#[derive(Default)]
pub(crate) struct HeadRequest {
    mode: Option<DisplayMode>,
    custom: bool,
    position: Option<(i32, i32)>,
    scale: Option<f64>,
    transform: Option<Transform>,
    adaptive_sync: Option<bool>,
    invalid: bool,
}

pub(crate) struct Configuration {
    serial: u32,
    pending: Mutex<Pending>,
}

#[derive(Default)]
struct Pending {
    heads: Vec<(u32, Arc<Mutex<HeadRequest>>)>,
    disabled: Vec<u32>,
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

enum Refusal {
    Failed,
    Cancelled,
}

impl State {
    fn placements(&self, configuration: &Configuration) -> Result<Vec<(u32, Placement)>, Refusal> {
        if configuration.serial != self.display_serial {
            return Err(Refusal::Cancelled);
        }
        let pending = configuration
            .pending
            .lock()
            .expect("the configuration lock is never poisoned");
        if pending.heads.is_empty() {
            return Err(Refusal::Failed);
        }
        let mut placements = Vec::with_capacity(pending.heads.len() + pending.disabled.len());
        for (key, request) in &pending.heads {
            let request = request
                .lock()
                .expect("the configuration lock is never poisoned");
            let Some((info, current)) = self.placement_of(*key) else {
                return Err(Refusal::Cancelled);
            };
            let mode = request.mode.unwrap_or(current.mode);
            let custom_mode = request.custom || (current.custom_mode && mode == current.mode);
            let scale = request
                .scale
                .unwrap_or(f64::from(current.scale_120) / 120.0);
            let adaptive_sync = request.adaptive_sync.unwrap_or(current.adaptive_sync);
            if request.invalid
                || !(custom_mode || info.modes.contains(&mode))
                || mode.size.0 > info.largest.0
                || mode.size.1 > info.largest.1
                || !(scale > 0.0 && scale <= MAX_SCALE)
                || (request.adaptive_sync == Some(true) && !info.vrr_capable)
            {
                return Err(Refusal::Failed);
            }
            placements.push((
                *key,
                Placement {
                    origin: request.position.unwrap_or(current.origin),
                    scale_120: (scale * 120.0).round() as u32,
                    mode,
                    custom_mode,
                    transform: request.transform.unwrap_or(current.transform),
                    enabled: true,
                    adaptive_sync,
                },
            ));
        }
        for &key in &pending.disabled {
            let Some((_, current)) = self.placement_of(key) else {
                return Err(Refusal::Cancelled);
            };
            placements.push((
                key,
                Placement {
                    enabled: false,
                    ..current
                },
            ));
        }
        Ok(placements)
    }

    fn placement_of(&self, key: u32) -> Option<(&OutputInfo, Placement)> {
        if let Some(output) = self.output(key) {
            return Some((&output.info, output.placement()));
        }
        let info = self.disabled_outputs.iter().find(|info| info.key == key)?;
        let saved = self.layouts.placement(&self.monitor_set(), &identity(info));
        Some((
            info,
            saved.unwrap_or(Placement {
                origin: (self.layout_bounds().x1, 0),
                scale_120: info.scale_120,
                mode: info.preferred,
                custom_mode: false,
                transform: Transform::Normal,
                enabled: false,
                adaptive_sync: true,
            }),
        ))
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
            zwlr_output_configuration_v1::Request::DisableHead { head } => {
                pending
                    .disabled
                    .push(*head.data::<u32>().expect("heads carry their output"));
            }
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
                match state.placements(configuration) {
                    Ok(placements) if apply => state.try_layout(resource, placements),
                    Ok(_) => resource.succeeded(),
                    Err(Refusal::Failed) => resource.failed(),
                    Err(Refusal::Cancelled) => resource.cancelled(),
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
            zwlr_output_configuration_head_v1::Request::SetCustomMode {
                width,
                height,
                refresh,
            } => {
                head.invalid |= width <= 0 || height <= 0 || refresh < 0;
                head.custom = true;
                head.mode = Some(DisplayMode {
                    size: (width.max(0) as u32, height.max(0) as u32),
                    refresh: refresh.max(0) as u32,
                });
            }
            zwlr_output_configuration_head_v1::Request::SetPosition { x, y } => {
                head.position = Some((x, y));
            }
            zwlr_output_configuration_head_v1::Request::SetTransform { transform } => {
                match transform {
                    WEnum::Value(transform) => head.transform = Some(transform),
                    WEnum::Unknown(_) => head.invalid = true,
                }
            }
            zwlr_output_configuration_head_v1::Request::SetScale { scale } => {
                head.scale = Some(scale);
            }
            zwlr_output_configuration_head_v1::Request::SetAdaptiveSync { state } => {
                head.adaptive_sync = Some(state == WEnum::Value(AdaptiveSyncState::Enabled));
            }
            _ => {}
        }
    }
}
