use input::event::{EventTrait, pointer::ButtonState};
use std::collections::HashMap;

use input::event::tablet_pad::{
    RingAxisSource, StripAxisSource, TabletPadEvent, TabletPadEventTrait,
};
use input::event::tablet_tool::{
    EraserButtonMode, ProximityState, TabletTool, TabletToolEvent, TabletToolEventTrait,
    TabletToolType, TipState,
};
use input::{AsRaw, Device, DeviceCapability};

use crate::backend::Event;
use crate::backend::tablet::{
    Axes, DeviceConfig, EraserButton, PadGroupInfo, PadInfo, TabletEvent, TabletInfo,
    ToolAbilities, ToolInfo, ToolKind,
};

use super::palm::Palm;
use crate::Error;

const BTN_STYLUS3: u32 = 0x149;
const ERASER_BUTTON_MODES: u32 = 1;

pub(super) fn id_of(device: &Device) -> u64 {
    device.as_raw() as u64
}

pub(super) fn group_of(device: &Device) -> u64 {
    device.device_group().as_raw() as u64
}

fn screen_info(device: &Device) -> crate::backend::tablet::Screen {
    crate::backend::tablet::Screen {
        connector: device.output_name().map(|name| name.into_owned()),
        name: device.name().into_owned(),
        size_mm: device.size(),
        internal: matches!(device.id_bustype(), 0x18 | 0x11 | 0x1c),
    }
}

fn integral_pen(device: &Device) -> bool {
    device.output_name().is_some()
        || unsafe { device.udev_device() }
            .and_then(|node| node.parent())
            .and_then(|input| {
                input
                    .attribute_value("properties")?
                    .to_str()?
                    .split_whitespace()
                    .next_back()?
                    .chars()
                    .last()?
                    .to_digit(16)
            })
            .is_some_and(|bits| bits & 2 != 0)
}

struct Tablet {
    device: Device,
    group: u64,
    direct: bool,
    screen: bool,
}

pub(super) struct Tablets {
    tablets: HashMap<u64, Tablet>,
    pads: Vec<u64>,
    tools: HashMap<u64, (u64, TabletTool)>,
    touchscreens: HashMap<u64, u64>,
    config: DeviceConfig,
    pub(super) palm: Palm,
}

impl Tablets {
    pub(super) fn new() -> Result<Self, Error> {
        Ok(Self {
            tablets: HashMap::new(),
            pads: Vec::new(),
            tools: HashMap::new(),
            touchscreens: HashMap::new(),
            config: DeviceConfig::default(),
            palm: Palm::new()?,
        })
    }

    pub(super) fn added(&mut self, device: &Device, events: &mut Vec<Event>) {
        let id = id_of(device);
        let group = group_of(device);
        if device.has_capability(DeviceCapability::Touch) {
            events.push(Event::TouchscreenAdded {
                device: id,
                group,
                screen: screen_info(device),
            });
            self.touchscreens.insert(id, group);
            self.palm.touchscreen_added(id, group, device.size());
            self.update_screens(events);
        }
        if device.has_capability(DeviceCapability::TabletTool) {
            self.configure_tablet(device);
            let direct = integral_pen(device);
            let screen = direct || self.touchscreens.values().any(|&touch| touch == group);
            self.tablets.insert(
                id,
                Tablet {
                    device: device.clone(),
                    direct,
                    group,
                    screen,
                },
            );
            events.push(Event::Tablet(TabletEvent::Added {
                device: id,
                group,
                info: TabletInfo {
                    panel: direct.then(|| screen_info(device)),
                    name: device.name().into_owned(),
                    vendor: device.id_vendor(),
                    product: device.id_product(),
                    bustype: device.id_bustype(),
                    path: device_node(device),
                    size_mm: device.size(),
                    screen,
                },
            }));
        }
        if device.has_capability(DeviceCapability::TabletPad) {
            self.pads.push(id);
            events.push(Event::Tablet(TabletEvent::PadAdded {
                device: id,
                info: pad_info(device, group),
            }));
        }
    }

    pub(super) fn removed(&mut self, device: &Device, events: &mut Vec<Event>) {
        let id = id_of(device);
        if self.touchscreens.remove(&id).is_some() {
            events.push(Event::TouchscreenRemoved(id));
            self.palm.touchscreen_removed(id);
            self.update_screens(events);
        }
        if self.tablets.remove(&id).is_some() {
            self.tools
                .retain(|_, (owner, tool)| *owner != id || tool.is_unique());
            events.push(Event::Tablet(TabletEvent::Removed { device: id }));
        }
        if let Some(index) = self.pads.iter().position(|&pad| pad == id) {
            self.pads.swap_remove(index);
            events.push(Event::Tablet(TabletEvent::PadRemoved { device: id }));
        }
    }

    fn update_screens(&mut self, events: &mut Vec<Event>) {
        for (&id, tablet) in &mut self.tablets {
            let screen = tablet.direct
                || self
                    .touchscreens
                    .values()
                    .any(|&group| group == tablet.group);
            if screen != tablet.screen {
                tablet.screen = screen;
                events.push(Event::Tablet(TabletEvent::Screen { device: id, screen }));
            }
        }
    }

    pub(super) fn configure(&mut self, config: DeviceConfig) {
        if config == self.config {
            return;
        }
        self.config = config;
        self.palm.left_hand = self.config.left_hand;
        for tablet in self.tablets.values() {
            self.configure_tablet(&tablet.device);
        }
        for (_, tool) in self.tools.values() {
            self.configure_tool(tool);
        }
    }

    fn configure_tablet(&self, device: &Device) {
        let chosen = self.config.tablets.iter().find(|tablet| {
            tablet.vendor == device.id_vendor() && tablet.product == device.id_product()
        });
        let mut device = device.clone();
        if device.config_left_handed_is_available() {
            let _ = device.config_left_handed_set(chosen.is_some_and(|tablet| tablet.left_handed));
        }
        if device.config_calibration_has_matrix() {
            let area = chosen.map_or([0.0; 4], |tablet| tablet.area);
            let matrix = match area {
                [0.0, 0.0, 0.0, 0.0] => device.config_calibration_default_matrix(),
                [left, right, top, bottom] => Some(area_matrix(left, right, top, bottom)),
            };
            if let Some(matrix) = matrix {
                let _ = device.config_calibration_set_matrix(matrix);
            }
        }
    }

    fn configure_tool(&self, tool: &TabletTool) {
        if tool.config_pressure_range_is_available() {
            let (minimum, maximum) = if tool.tool_type() == Some(TabletToolType::Eraser) {
                self.config.eraser_pressure_range
            } else {
                self.config.pressure_range
            };
            let _ = tool.config_pressure_range_set(minimum, maximum);
        }
        if tool.config_eraser_button_get_modes() & ERASER_BUTTON_MODES != 0 {
            let mode = match self.config.eraser_button {
                EraserButton::Eraser => EraserButtonMode::Default,
                EraserButton::Button => {
                    let _ = tool.config_eraser_button_set_button(BTN_STYLUS3);
                    EraserButtonMode::Button
                }
            };
            let _ = tool.config_eraser_button_set_mode(mode);
        }
    }

    pub(super) fn tool_event(&mut self, event: TabletToolEvent, events: &mut Vec<Event>) {
        let device = id_of(&event.device());
        let time = event.time();
        let tool = event.tool();
        let tool_id = tool.as_raw() as u64;
        let group = self.tablets.get(&device).map(|tablet| tablet.group);
        let axes = axes_of(&event);
        if let Some(group) = group {
            self.palm.pen_moved(group, axes.position);
        }
        let tablet_event = match event {
            TabletToolEvent::Proximity(proximity) => {
                if !self.tools.contains_key(&tool_id) {
                    self.configure_tool(&tool);
                    self.tools.insert(tool_id, (device, tool.clone()));
                }
                let near = proximity.proximity_state() == ProximityState::In;
                if let Some(group) = group {
                    self.palm.pen_near(group, near, proximity.time_usec());
                }
                TabletEvent::Proximity {
                    device,
                    time,
                    tool: tool_info(&tool),
                    near,
                    axes,
                }
            }
            TabletToolEvent::Axis(_) => TabletEvent::Axis {
                time,
                tool: tool_id,
                axes,
            },
            TabletToolEvent::Tip(tip) => TabletEvent::Tip {
                time,
                tool: tool_id,
                down: tip.tip_state() == TipState::Down,
                axes,
            },
            TabletToolEvent::Button(button) => TabletEvent::Button {
                time,
                tool: tool_id,
                button: button.button(),
                pressed: button.button_state() == ButtonState::Pressed,
            },
            _ => return,
        };
        events.push(Event::Tablet(tablet_event));
    }
}

pub(super) fn pad_event(event: TabletPadEvent, events: &mut Vec<Event>) {
    let device = id_of(&event.device());
    let time = event.time();
    let pad_event = match event {
        TabletPadEvent::Button(button) => TabletEvent::PadButton {
            device,
            time,
            button: button.button_number(),
            pressed: button.button_state() == input::event::tablet_pad::ButtonState::Pressed,
            group: button.mode_group().index(),
            mode: button.mode(),
        },
        TabletPadEvent::Ring(ring) => TabletEvent::PadRing {
            device,
            time,
            ring: ring.number(),
            angle: Some(ring.position()).filter(|angle| *angle >= 0.0),
            finger: ring.source() == RingAxisSource::Finger,
        },
        TabletPadEvent::Strip(strip) => TabletEvent::PadStrip {
            device,
            time,
            strip: strip.number(),
            position: Some(strip.position()).filter(|position| *position >= 0.0),
            finger: strip.source() == StripAxisSource::Finger,
        },
        TabletPadEvent::Dial(dial) => TabletEvent::PadDial {
            device,
            time,
            dial: dial.number(),
            value120: dial.dial_v120() as i32,
        },
        _ => return,
    };
    events.push(Event::Tablet(pad_event));
}

fn axes_of(event: &impl TabletToolEventTrait) -> Axes {
    Axes {
        position: (event.x_transformed(1), event.y_transformed(1)),
        delta: (event.dx(), event.dy()),
        pressure: event.pressure_has_changed().then(|| event.pressure()),
        distance: event.distance_has_changed().then(|| event.distance()),
        tilt: (event.tilt_x_has_changed() || event.tilt_y_has_changed())
            .then(|| (event.tilt_x(), event.tilt_y())),
        rotation: event.rotation_has_changed().then(|| event.rotation()),
        slider: event.slider_has_changed().then(|| event.slider_position()),
        wheel: event
            .wheel_has_changed()
            .then(|| (event.wheel_delta(), event.wheel_delta_discrete() as i32)),
    }
}

fn tool_info(tool: &TabletTool) -> ToolInfo {
    ToolInfo {
        id: tool.as_raw() as u64,
        kind: match tool.tool_type() {
            Some(TabletToolType::Eraser) => ToolKind::Eraser,
            Some(TabletToolType::Brush) => ToolKind::Brush,
            Some(TabletToolType::Pencil) => ToolKind::Pencil,
            Some(TabletToolType::Airbrush) => ToolKind::Airbrush,
            Some(TabletToolType::Mouse) => ToolKind::Mouse,
            Some(TabletToolType::Lens) => ToolKind::Lens,
            _ => ToolKind::Pen,
        },
        serial: tool.serial(),
        hardware_id: tool.tool_id(),
        unique: tool.is_unique(),
        abilities: ToolAbilities {
            tilt: tool.has_tilt(),
            pressure: tool.has_pressure(),
            distance: tool.has_distance(),
            rotation: tool.has_rotation(),
            slider: tool.has_slider(),
            wheel: tool.has_wheel(),
            eraser_button: tool.config_eraser_button_get_modes() & ERASER_BUTTON_MODES != 0,
        },
    }
}

fn pad_info(device: &Device, group: u64) -> PadInfo {
    let count = |number: i32| number.max(0) as u32;
    let rings = count(device.tablet_pad_number_of_rings());
    let strips = count(device.tablet_pad_number_of_strips());
    let buttons = count(device.tablet_pad_number_of_buttons());
    let dials =
        count(unsafe { input::ffi::libinput_device_tablet_pad_get_num_dials(device.as_raw_mut()) });
    let groups = (0..count(device.tablet_pad_number_of_mode_groups()))
        .filter_map(|index| device.tablet_pad_mode_group(index))
        .map(|group| PadGroupInfo {
            buttons: (0..buttons)
                .filter(|&button| group.has_button(button))
                .collect(),
            rings: (0..rings).filter(|&ring| group.has_ring(ring)).collect(),
            strips: (0..strips)
                .filter(|&strip| group.has_strip(strip))
                .collect(),
            dials: (0..dials).filter(|&dial| group.has_dial(dial)).collect(),
            modes: group.number_of_modes(),
            mode: group.mode(),
        })
        .collect();
    PadInfo {
        path: device_node(device),
        buttons,
        rings,
        strips,
        groups,
        tablet_group: group,
    }
}

fn device_node(device: &Device) -> Option<String> {
    let udev = unsafe { device.udev_device() }?;
    Some(udev.devnode()?.to_string_lossy().into_owned())
}

fn area_matrix(left: f64, right: f64, top: f64, bottom: f64) -> [f32; 6] {
    let scale_x = 1.0 / (1.0 - (left + right));
    let scale_y = 1.0 / (1.0 - (top + bottom));
    [
        scale_x as f32,
        0.0,
        (-left * scale_x) as f32,
        0.0,
        scale_y as f32,
        (-top * scale_y) as f32,
    ]
}
