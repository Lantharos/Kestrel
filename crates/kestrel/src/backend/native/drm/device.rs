use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use drm::control::{Device as _, ResourceHandle, connector, property};
use drm::{ClientCapability, Device as _, DriverCapability};
use drm_ffi::{drm_mode_get_connector, drm_mode_modeinfo};
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};

use crate::Error;

#[repr(C)]
struct CloseFramebuffer {
    id: u32,
    pad: u32,
}

const CLOSE_FB: Opcode = opcode::read_write::<CloseFramebuffer>(b'd', 0xd0);
const GET_CONNECTOR: Opcode = opcode::read_write::<drm_mode_get_connector>(b'd', 0xa7);
const CONNECTED: u32 = 1;

pub(crate) struct Card {
    fd: OwnedFd,
    pub(crate) modifiers: bool,
    pub(super) tears: bool,
}

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

impl Card {
    pub(crate) fn new(fd: OwnedFd) -> Result<Self, Error> {
        let mut card = Self {
            fd,
            modifiers: false,
            tears: false,
        };
        card.set_client_capability(ClientCapability::UniversalPlanes, true)?;
        card.set_client_capability(ClientCapability::Atomic, true)
            .map_err(|_| "the display driver has no atomic modesetting")?;
        let _ = card.set_client_capability(ClientCapability::CursorPlaneHotspot, true);
        let supports = |capability| {
            card.get_driver_capability(capability)
                .is_ok_and(|supported| supported == 1)
        };
        let (modifiers, tears) = (
            supports(DriverCapability::AddFB2Modifiers),
            supports(DriverCapability::AtomicASyncPageFlip),
        );
        card.modifiers = modifiers;
        card.tears = tears;
        Ok(card)
    }

    pub(super) fn close_framebuffer(
        &self,
        handle: drm::control::framebuffer::Handle,
    ) -> rustix::io::Result<()> {
        let mut request = CloseFramebuffer {
            id: handle.into(),
            pad: 0,
        };
        unsafe { ioctl(self, Updater::<CLOSE_FB, _>::new(&mut request))? };
        Ok(())
    }

    pub(super) fn connected(
        &self,
        connector: connector::Handle,
        detect: bool,
    ) -> Result<bool, Error> {
        let mut mode = drm_mode_modeinfo::default();
        let mut request = drm_mode_get_connector {
            connector_id: connector.into(),
            count_modes: u32::from(!detect),
            modes_ptr: &raw mut mode as u64,
            ..Default::default()
        };
        unsafe { ioctl(self, Updater::<GET_CONNECTOR, _>::new(&mut request))? };
        Ok(request.connection == CONNECTED && request.count_modes > 0)
    }

    pub(crate) fn device_number(&self) -> Result<u64, Error> {
        Ok(rustix::fs::fstat(&self.fd)?.st_rdev)
    }

    pub(crate) fn props<H: ResourceHandle>(&self, handle: H) -> Result<Props, Error> {
        let set = self.get_properties(handle)?;
        let (ids, values) = set.as_props_and_values();
        let mut props = Props::default();
        for (&id, &value) in ids.iter().zip(values) {
            let info = self.get_property(id)?;
            let name = info.name().to_string_lossy().into_owned();
            props.handles.insert(name.clone(), id);
            props.values.insert(name, value);
        }
        Ok(props)
    }
}

#[derive(Default, Clone)]
pub(crate) struct Props {
    handles: HashMap<String, property::Handle>,
    values: HashMap<String, u64>,
}

impl Props {
    pub(crate) fn handle(&self, name: &str) -> Result<property::Handle, Error> {
        self.handles
            .get(name)
            .copied()
            .ok_or_else(|| format!("the display driver has no {name} property").into())
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.handles.contains_key(name)
    }

    pub(crate) fn value(&self, name: &str) -> Option<u64> {
        self.values.get(name).copied()
    }
}
