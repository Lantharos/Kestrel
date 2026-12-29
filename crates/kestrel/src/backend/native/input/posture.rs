use input::event::switch::{Switch, SwitchState, SwitchToggleEvent};
use input::{Device, DeviceCapability};

use crate::backend::Event;

const KEYBOARD_INTEGRATION: &str = "LIBINPUT_ATTR_KEYBOARD_INTEGRATION";
const INTERNAL: &str = "internal";
const KEYBOARD: &str = "ID_INPUT_KEYBOARD";
const VENDOR: &str = "ID_VENDOR_ID";
const YUBICO: &str = "1050";
const BUS_TYPE: &str = "id/bustype";
const BUS_I8042: u32 = 0x11;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Touchscreen,
    Pointer,
    TabletSwitch,
    Keyboard { built_in: bool },
}

#[derive(Default)]
pub(super) struct Posture {
    devices: Vec<(Device, Vec<Kind>)>,
    lid_closed: bool,
    switched_to_tablet: bool,
    reported: Option<(bool, bool)>,
}

impl Posture {
    pub(super) fn added(&mut self, device: &Device) {
        let kinds = kinds(device);
        if !kinds.is_empty() {
            self.devices.push((device.clone(), kinds));
        }
    }

    pub(super) fn removed(&mut self, device: &Device) {
        self.devices.retain(|(known, _)| known != device);
    }

    pub(super) fn switched(&mut self, event: &SwitchToggleEvent) {
        let on = event.switch_state() == SwitchState::On;
        match event.switch() {
            Some(Switch::Lid) => {
                self.lid_closed = on;
                self.switched_to_tablet = false;
            }
            Some(Switch::TabletMode) => self.switched_to_tablet = on && !self.lid_closed,
            _ => {}
        }
    }

    pub(super) fn report(&mut self, events: &mut Vec<Event>) {
        let tablet = self.tablet_mode();
        let keyboard = self.kinds().any(|kind| match kind {
            Kind::Keyboard { built_in } => !built_in || !tablet,
            _ => false,
        });
        if self.reported != Some((tablet, keyboard)) {
            self.reported = Some((tablet, keyboard));
            events.push(Event::Posture { tablet, keyboard });
        }
    }

    fn tablet_mode(&self) -> bool {
        if !self.has(Kind::Touchscreen) {
            return false;
        }
        if self.has(Kind::TabletSwitch) {
            return self.switched_to_tablet;
        }
        !self.has(Kind::Pointer)
    }

    fn has(&self, wanted: Kind) -> bool {
        self.kinds().any(|kind| kind == wanted)
    }

    fn kinds(&self) -> impl Iterator<Item = Kind> + '_ {
        self.devices
            .iter()
            .flat_map(|(_, kinds)| kinds.iter().copied())
    }
}

fn kinds(device: &Device) -> Vec<Kind> {
    let mut kinds = Vec::new();
    if device.has_capability(DeviceCapability::Touch) {
        kinds.push(Kind::Touchscreen);
    }
    if device.has_capability(DeviceCapability::Pointer) {
        kinds.push(Kind::Pointer);
    }
    if device.has_capability(DeviceCapability::Switch)
        && device.switch_has_switch(Switch::TabletMode) == Ok(true)
    {
        kinds.push(Kind::TabletSwitch);
    }
    if device.has_capability(DeviceCapability::Keyboard)
        && let Some(udev) = unsafe { device.udev_device() }
        && udev
            .property_value(KEYBOARD)
            .is_some_and(|value| value == "1")
        && udev
            .property_value(VENDOR)
            .is_none_or(|vendor| vendor != YUBICO)
    {
        kinds.push(Kind::Keyboard {
            built_in: built_in(&udev),
        });
    }
    kinds
}

fn built_in(device: &udev::Device) -> bool {
    if let Some(integration) = device.property_value(KEYBOARD_INTEGRATION) {
        return integration == INTERNAL;
    }
    device
        .parent()
        .and_then(|parent| {
            let bus = parent.attribute_value(BUS_TYPE)?.to_str()?;
            u32::from_str_radix(bus.trim(), 16).ok()
        })
        .is_some_and(|bus| bus == BUS_I8042)
}
