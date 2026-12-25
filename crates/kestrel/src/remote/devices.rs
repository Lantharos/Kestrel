use std::os::fd::AsFd;

use reis::eis::{self, device::DeviceType, keyboard::KeymapType};
use reis::enumflags2::BitFlags;
use reis::request::{Device, DeviceCapability, Seat};

use crate::remote::Aim;
use crate::remote::connection::Connection;
use crate::seat::Keymap;

const MAPPING_ID_SINCE: u32 = 2;

#[derive(Default)]
pub(super) struct Devices {
    pub(super) seat: Option<Seat>,
    bound: BitFlags<DeviceCapability>,
    keyboard: Option<Device>,
    pointer: Option<Device>,
    pub(super) screens: Vec<Screen>,
}

pub(super) struct Screen {
    pub(super) aim: Aim,
    size: (u32, u32),
    pub(super) pointer: Option<Device>,
    pub(super) touch: Option<Device>,
}

impl Screen {
    fn remove(self) {
        for device in self.pointer.into_iter().chain(self.touch) {
            device.remove();
        }
    }
}

impl Connection {
    pub(super) fn bind(
        &mut self,
        capabilities: BitFlags<DeviceCapability>,
        aims: &[Aim],
        sizes: &[Option<(u32, u32)>],
        keymap: Option<&Keymap>,
        modifiers: [u32; 4],
    ) {
        let devices = &mut self.devices;
        for device in devices
            .keyboard
            .take()
            .into_iter()
            .chain(devices.pointer.take())
        {
            device.remove();
        }
        for screen in devices.screens.drain(..) {
            screen.remove();
        }
        devices.bound = capabilities & self.allowed;
        let Some(seat) = devices.seat.clone() else {
            return;
        };
        if devices.bound.contains(DeviceCapability::Pointer) {
            let wanted =
                DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll;
            devices.pointer = Some(add(&seat, "pointer", wanted, |_| {}));
        }
        self.update(aims, sizes, keymap, modifiers);
    }

    pub(super) fn update(
        &mut self,
        aims: &[Aim],
        sizes: &[Option<(u32, u32)>],
        keymap: Option<&Keymap>,
        modifiers: [u32; 4],
    ) {
        let devices = &mut self.devices;
        let Some(seat) = devices.seat.clone() else {
            return;
        };
        if devices.bound.contains(DeviceCapability::Keyboard)
            && devices.keyboard.is_none()
            && let Some(keymap) = keymap
        {
            devices.keyboard = Some(keyboard(&seat, keymap));
            self.send_modifiers(modifiers);
        }
        let devices = &mut self.devices;
        let mut kept = Vec::new();
        for screen in devices.screens.drain(..) {
            let current = aims
                .iter()
                .position(|aim| *aim == screen.aim)
                .and_then(|index| sizes[index]);
            if current == Some(screen.size) {
                kept.push(screen);
            } else {
                screen.remove();
            }
        }
        devices.screens = kept;
        for (aim, size) in aims.iter().zip(sizes) {
            let Some(size) = *size else {
                continue;
            };
            if devices.screens.iter().any(|screen| screen.aim == *aim) {
                continue;
            }
            let screen = screen(&seat, devices.bound, aim, size, devices.screens.len());
            devices.screens.push(screen);
        }
    }

    pub(super) fn change_keymap(&mut self, keymap: &Keymap, modifiers: [u32; 4]) {
        let devices = &mut self.devices;
        let Some(old) = devices.keyboard.take() else {
            return;
        };
        old.remove();
        if let Some(seat) = &devices.seat {
            devices.keyboard = Some(keyboard(seat, keymap));
            self.send_modifiers(modifiers);
        }
    }

    pub(super) fn send_modifiers(&self, [depressed, latched, locked, group]: [u32; 4]) {
        let Some(handle) = self.handle() else {
            return;
        };
        if let Some(device) = &self.devices.keyboard
            && let Some(keyboard) = device.interface::<eis::Keyboard>()
        {
            handle.with_next_serial(|serial| {
                keyboard.modifiers(serial, depressed, locked, latched, group);
            });
        }
    }
}

fn screen(
    seat: &Seat,
    bound: BitFlags<DeviceCapability>,
    aim: &Aim,
    size: (u32, u32),
    number: usize,
) -> Screen {
    let place = |device: &Device| {
        let shown = device.device();
        if shown.version() >= MAPPING_ID_SINCE {
            shown.region_mapping_id(&aim.mapping);
        }
        shown.region(0, 0, size.0, size.1, 1.0);
    };
    let pointer = bound.contains(DeviceCapability::PointerAbsolute).then(|| {
        let wanted =
            DeviceCapability::PointerAbsolute | DeviceCapability::Button | DeviceCapability::Scroll;
        add(seat, &format!("screen {number}"), wanted, place)
    });
    let touch = bound.contains(DeviceCapability::Touch).then(|| {
        add(
            seat,
            &format!("touchscreen {number}"),
            DeviceCapability::Touch.into(),
            place,
        )
    });
    Screen {
        aim: aim.clone(),
        size,
        pointer,
        touch,
    }
}

fn keyboard(seat: &Seat, keymap: &Keymap) -> Device {
    add(
        seat,
        "keyboard",
        DeviceCapability::Keyboard.into(),
        |device| {
            if let Some(keyboard) = device.interface::<eis::Keyboard>() {
                keyboard.keymap(KeymapType::Xkb, keymap.size, keymap.fd.as_fd());
            }
        },
    )
}

fn add(
    seat: &Seat,
    name: &str,
    capabilities: BitFlags<DeviceCapability>,
    setup: impl FnOnce(&Device),
) -> Device {
    let device = seat.add_device(Some(name), DeviceType::Virtual, capabilities, setup);
    device.resumed();
    device
}
