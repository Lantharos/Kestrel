use std::cmp::Reverse;

use drm::control::{Device as _, Mode, ModeFlags, ModeTypeFlags, connector};
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::DisplayMode;
use crate::backend::native::drm::connectors::edid::{self, Identity};
use crate::backend::native::drm::device::{Card, Props};
use crate::backend::native::drm::mode::display_mode;

const LINK_BAD: u64 = 1;
const BOTTOM_UP: u64 = 1;
const LEFT_UP: u64 = 2;
const RIGHT_UP: u64 = 3;

pub(crate) struct Monitor {
    pub(crate) info: connector::Info,
    pub(crate) props: Props,
    pub(crate) identity: Option<Identity>,
}

impl Monitor {
    pub(crate) fn on(
        card: &Card,
        connector: connector::Handle,
        detect: bool,
    ) -> Result<Option<Self>, Error> {
        if !card.connected(connector, detect)? {
            return Ok(None);
        }
        let info = card.get_connector(connector, false)?;
        if info.modes().is_empty() {
            return Ok(None);
        }
        let props = card.props(connector)?;
        let identity = props
            .value("EDID")
            .filter(|&blob| blob != 0)
            .and_then(|blob| card.get_property_blob(blob).ok())
            .and_then(|bytes| edid::identify(&bytes));
        Ok(Some(Self {
            info,
            props,
            identity,
        }))
    }

    pub(crate) fn name(&self) -> String {
        format!(
            "{}-{}",
            self.info.interface().as_str(),
            self.info.interface_id()
        )
    }

    pub(crate) fn make(&self) -> &str {
        self.identity
            .as_ref()
            .map_or("Unknown", |identity| &identity.make)
    }

    pub(crate) fn model(&self) -> &str {
        self.identity
            .as_ref()
            .map_or("Display", |identity| &identity.model)
    }

    pub(crate) fn serial(&self) -> &str {
        self.identity
            .as_ref()
            .map_or("", |identity| &identity.serial)
    }

    pub(crate) fn link_failed(&self) -> bool {
        self.props.value("link-status") == Some(LINK_BAD)
    }

    pub(crate) fn vrr_capable(&self) -> bool {
        self.props.value("vrr_capable") == Some(1)
    }

    pub(crate) fn mounted(&self) -> Transform {
        match self.props.value("panel orientation") {
            Some(BOTTOM_UP) => Transform::_180,
            Some(LEFT_UP) => Transform::_90,
            Some(RIGHT_UP) => Transform::_270,
            _ => Transform::Normal,
        }
    }

    pub(crate) fn best_mode(&self) -> Mode {
        let modes = self.info.modes();
        let flagged = |mode: &Mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED);
        let preferred = modes.iter().find(|mode| flagged(mode)).unwrap_or(&modes[0]);
        *modes
            .iter()
            .filter(|mode| {
                mode.size() == preferred.size() && !mode.flags().contains(ModeFlags::INTERLACE)
            })
            .max_by_key(|mode| {
                let hertz = (display_mode(mode).refresh + 500) / 1000;
                (hertz, flagged(mode), Reverse(mode.clock()))
            })
            .unwrap_or(preferred)
    }
}

pub(crate) fn display_modes(modes: &[Mode]) -> Vec<DisplayMode> {
    let mut listed: Vec<DisplayMode> = Vec::with_capacity(modes.len());
    for mode in modes.iter().map(display_mode) {
        if !listed.contains(&mode) {
            listed.push(mode);
        }
    }
    listed
}
