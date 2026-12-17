mod buttons;
mod pad;
mod place;
mod tool;

use buttons::Held;
pub(crate) use pad::{Pad, PadObjects};

use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_seat_v2::ZwpTabletSeatV2, zwp_tablet_tool_v2::ZwpTabletToolV2,
    zwp_tablet_v2::ZwpTabletV2,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use kestrel_protocols::pens::server::kestrel_pens_v1::KestrelPensV1;

use crate::backend::TabletEvent;
use crate::backend::tablet::{Axes, DeviceConfig, TabletConfig, TabletInfo, ToolInfo};
use crate::settings::{PenSettings, TabletSettings, tablet_id};
use crate::state::State;

pub(crate) struct Tablet {
    pub(crate) device: u64,
    pub(crate) group: u64,
    pub(crate) info: TabletInfo,
    pub(crate) settings: TabletSettings,
    pub(crate) resources: Vec<ZwpTabletV2>,
}

impl Tablet {
    pub(crate) fn id(&self) -> String {
        tablet_id(self.info.vendor, self.info.product)
    }

    pub(crate) fn resource_for(&self, client_of: &ObjectId) -> Option<&ZwpTabletV2> {
        self.resources
            .iter()
            .find(|tablet| wayland_server::Resource::id(*tablet).same_client_as(client_of))
    }
}

pub(crate) struct Near {
    pub(crate) device: u64,
    pub(crate) axes: Axes,
    pub(crate) focus: Option<ObjectId>,
    pub(crate) emulating: bool,
    pub(crate) tip: bool,
    pub(crate) swallowed: bool,
    pub(crate) hidden: bool,
    pub(crate) serial: u32,
}

pub(crate) struct Tool {
    pub(crate) info: ToolInfo,
    pub(crate) owner: u64,
    pub(crate) resources: Vec<ZwpTabletToolV2>,
    pub(crate) near: Option<Near>,
}

impl Tool {
    pub(crate) fn resources_for<'a>(
        &'a self,
        client_of: &'a ObjectId,
    ) -> impl Iterator<Item = &'a ZwpTabletToolV2> {
        self.resources
            .iter()
            .filter(move |tool| tool.id().same_client_as(client_of))
    }
}

pub(crate) struct Tablets {
    pub(crate) seats: Vec<ZwpTabletSeatV2>,
    pub(crate) tablets: Vec<Tablet>,
    pub(crate) tools: Vec<Tool>,
    pub(crate) pads: Vec<Pad>,
    pub(crate) pen: PenSettings,
    pub(crate) configured: Option<DeviceConfig>,
    pub(crate) pens: Vec<KestrelPensV1>,
    pub(crate) keys: Vec<(u32, u32, bool)>,
    pub(crate) held: Vec<(u64, Held)>,
    pub(crate) erasing: Vec<u64>,
}

impl Tablets {
    pub(crate) fn new(pen: PenSettings) -> Self {
        Self {
            seats: Vec::new(),
            tablets: Vec::new(),
            tools: Vec::new(),
            pads: Vec::new(),
            pen,
            configured: None,
            pens: Vec::new(),
            keys: Vec::new(),
            held: Vec::new(),
            erasing: Vec::new(),
        }
    }

    pub(crate) fn tablet(&self, device: u64) -> Option<&Tablet> {
        self.tablets.iter().find(|tablet| tablet.device == device)
    }

    pub(crate) fn tool(&self, id: u64) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.info.id == id)
    }

    pub(crate) fn tool_mut(&mut self, id: u64) -> Option<&mut Tool> {
        self.tools.iter_mut().find(|tool| tool.info.id == id)
    }

    pub(crate) fn near(&self, id: u64) -> Option<&Near> {
        self.tool(id)?.near.as_ref()
    }

    pub(crate) fn near_mut(&mut self, id: u64) -> Option<&mut Near> {
        self.tool_mut(id)?.near.as_mut()
    }

    pub(crate) fn routed(&self, id: u64) -> u64 {
        if self.erasing.contains(&id) {
            id | 1
        } else {
            id
        }
    }

    fn pen_of(&self, id: u64) -> u64 {
        let pen = id & !1;
        if pen != id && self.erasing.contains(&pen) {
            pen
        } else {
            id
        }
    }

    pub(crate) fn any_near(&self) -> bool {
        self.tools.iter().any(|tool| tool.near.is_some())
    }

    fn device_config(&self) -> DeviceConfig {
        DeviceConfig {
            left_hand: self.pen.left_hand,
            pressure_range: self.pen.pen.range,
            eraser_pressure_range: self.pen.eraser.range,
            eraser_button: if self.pen.eraser_is_button {
                crate::backend::tablet::EraserButton::Button
            } else {
                crate::backend::tablet::EraserButton::Eraser
            },
            tablets: self
                .tablets
                .iter()
                .map(|tablet| TabletConfig {
                    vendor: tablet.info.vendor,
                    product: tablet.info.product,
                    left_handed: tablet.settings.left_handed,
                    area: tablet.settings.area,
                })
                .collect(),
        }
    }
}

impl State {
    pub(crate) fn tablet_event(&mut self, event: TabletEvent) {
        match event {
            TabletEvent::Added {
                device,
                group,
                info,
            } => self.tablet_added(device, group, info),
            TabletEvent::Removed { device } => self.tablet_removed(device),
            TabletEvent::Screen { device, screen } => {
                if let Some(tablet) = self
                    .tablets
                    .tablets
                    .iter_mut()
                    .find(|tablet| tablet.device == device)
                {
                    tablet.info.screen = screen;
                    self.map_screens();
                    self.announce_pens();
                }
            }
            TabletEvent::PadAdded { device, info } => self.pad_added(device, info),
            TabletEvent::PadRemoved { device } => self.pad_removed(device),
            TabletEvent::Proximity {
                device,
                time,
                tool,
                near,
                axes,
            } => {
                if near {
                    self.tool_near(device, time, tool, axes);
                } else {
                    self.tool_gone(tool.id, time);
                }
            }
            TabletEvent::Axis { time, tool, axes } => {
                self.tool_moved(self.tablets.routed(tool), time, axes)
            }
            TabletEvent::Tip {
                time,
                tool,
                down,
                axes,
            } => {
                let routed = self.tablets.routed(tool);
                self.tool_moved(routed, time, axes);
                self.tool_tip(routed, time, down);
            }
            TabletEvent::Button {
                time,
                tool,
                button,
                pressed,
            } => self.tool_button(tool, time, button, pressed),
            TabletEvent::PadButton {
                device,
                time,
                button,
                pressed,
                group,
                mode,
            } => self.pad_button(device, time, button, pressed, group, mode),
            TabletEvent::PadRing {
                device,
                time,
                ring,
                angle,
                finger,
            } => self.pad_ring(device, time, ring, angle, finger),
            TabletEvent::PadStrip {
                device,
                time,
                strip,
                position,
                finger,
            } => self.pad_strip(device, time, strip, position, finger),
            TabletEvent::PadDial {
                device,
                time,
                dial,
                value120,
            } => self.pad_dial(device, time, dial, value120),
        }
    }

    fn tablet_added(&mut self, device: u64, group: u64, info: TabletInfo) {
        let settings = self.settings.tablet(&tablet_id(info.vendor, info.product));
        self.tablets.tablets.push(Tablet {
            device,
            group,
            info,
            settings,
            resources: Vec::new(),
        });
        let seats = self.tablets.seats.clone();
        for seat in &seats {
            self.introduce_tablet(seat, device);
        }
        self.configure_tablets();
        self.announce_pens();
        self.pads_follow_tablets();
    }

    fn tablet_removed(&mut self, device: u64) {
        let gone: Vec<u64> = self
            .tablets
            .tools
            .iter()
            .filter(|tool| tool.near.as_ref().is_some_and(|near| near.device == device))
            .map(|tool| self.tablets.pen_of(tool.info.id))
            .collect();
        let time = self.now();
        for tool in gone {
            self.tool_gone(tool, time);
        }
        self.tablets.tools.retain(|tool| {
            let keep = tool.owner != device || tool.info.unique;
            if !keep {
                for resource in &tool.resources {
                    resource.removed();
                }
            }
            keep
        });
        if let Some(index) = self
            .tablets
            .tablets
            .iter()
            .position(|tablet| tablet.device == device)
        {
            let tablet = self.tablets.tablets.swap_remove(index);
            for resource in &tablet.resources {
                resource.removed();
            }
        }
        self.configure_tablets();
        self.announce_pens();
        self.pads_follow_tablets();
    }

    fn tool_gone(&mut self, id: u64, time: u32) {
        self.release_held(id, time);
        let routed = self.tablets.routed(id);
        self.tablets.erasing.retain(|pen| *pen != id);
        self.tool_away(routed, time);
    }

    pub(crate) fn tablet_settings_changed(&mut self) {
        self.tablets.pen = self.settings.pen();
        for index in 0..self.tablets.tablets.len() {
            let id = self.tablets.tablets[index].id();
            self.tablets.tablets[index].settings = self.settings.tablet(&id);
        }
        self.configure_tablets();
    }

    fn configure_tablets(&mut self) {
        self.tablets.configured = Some(self.tablets.device_config());
        self.map_screens();
    }

    pub(crate) fn tablet_forget(&mut self, surface: &ObjectId) {
        let ids: Vec<u64> = self
            .tablets
            .tools
            .iter()
            .filter(|tool| {
                tool.near
                    .as_ref()
                    .is_some_and(|near| near.focus.as_ref() == Some(surface))
            })
            .map(|tool| tool.info.id)
            .collect();
        for id in ids {
            if let Some(near) = self.tablets.near_mut(id) {
                near.focus = None;
                near.tip = false;
            }
        }
        for pad in &mut self.tablets.pads {
            if pad.focus.as_ref() == Some(surface) {
                pad.focus = None;
            }
        }
    }
}
