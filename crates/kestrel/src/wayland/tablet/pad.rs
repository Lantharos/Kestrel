use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_pad_dial_v2::{self, ZwpTabletPadDialV2},
    zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2},
    zwp_tablet_pad_ring_v2::{self, ZwpTabletPadRingV2},
    zwp_tablet_pad_strip_v2::{self, ZwpTabletPadStripV2},
    zwp_tablet_pad_v2::{self, ZwpTabletPadV2},
    zwp_tablet_seat_v2::ZwpTabletSeatV2,
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};

use crate::seat::PadObjects;
use crate::state::State;

const DIAL_SINCE: u32 = 2;

impl State {
    pub(crate) fn introduce_pad(&mut self, seat: &ZwpTabletSeatV2, device: u64) {
        let Some(client) = seat.client() else {
            return;
        };
        let Some(pad) = self
            .tablets
            .pads
            .iter_mut()
            .find(|pad| pad.device == device)
        else {
            return;
        };
        let create = Part {
            client: &client,
            display: &self.display,
            version: seat.version(),
            device,
        };
        let Some(resource) = create.part::<ZwpTabletPadV2>() else {
            return;
        };
        seat.pad_added(&resource);
        if let Some(path) = &pad.info.path {
            resource.path(path.clone());
        }
        resource.buttons(pad.info.buttons);
        let mut objects = PadObjects {
            pad: resource.clone(),
            groups: Vec::new(),
            rings: Vec::new(),
            strips: Vec::new(),
            dials: Vec::new(),
        };
        let (mut rings, mut strips, mut dials) = (Vec::new(), Vec::new(), Vec::new());
        for info in &pad.info.groups {
            let Some(group) = create.part::<ZwpTabletPadGroupV2>() else {
                continue;
            };
            resource.group(&group);
            group.buttons(
                info.buttons
                    .iter()
                    .flat_map(|button| button.to_ne_bytes())
                    .collect(),
            );
            for &ring in &info.rings {
                if let Some(object) = create.part() {
                    group.ring(&object);
                    rings.push((ring, object));
                }
            }
            for &strip in &info.strips {
                if let Some(object) = create.part() {
                    group.strip(&object);
                    strips.push((strip, object));
                }
            }
            if group.version() >= DIAL_SINCE {
                for &dial in &info.dials {
                    if let Some(object) = create.part() {
                        group.dial(&object);
                        dials.push((dial, object));
                    }
                }
            }
            group.modes(info.modes);
            group.done();
            objects.groups.push(group);
        }
        resource.done();
        objects.rings = in_order(rings);
        objects.strips = in_order(strips);
        objects.dials = in_order(dials);
        pad.objects.push(objects);
    }
}

struct Part<'a> {
    client: &'a Client,
    display: &'a DisplayHandle,
    version: u32,
    device: u64,
}

impl Part<'_> {
    fn part<I: Resource + 'static>(&self) -> Option<I>
    where
        State: Dispatch<I, u64>,
    {
        self.client
            .create_resource::<I, u64, State>(self.display, self.version, self.device)
            .ok()
    }
}

fn in_order<T>(mut indexed: Vec<(u32, T)>) -> Vec<T> {
    indexed.sort_by_key(|(index, _)| *index);
    indexed.into_iter().map(|(_, object)| object).collect()
}

impl Dispatch<ZwpTabletPadV2, u64> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpTabletPadV2,
        _: zwp_tablet_pad_v2::Request,
        _: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpTabletPadV2, device: &u64) {
        if let Some(pad) = state
            .tablets
            .pads
            .iter_mut()
            .find(|pad| pad.device == *device)
        {
            pad.objects.retain(|objects| objects.pad != *resource);
        }
    }
}

macro_rules! pad_part {
    ($interface:ty, $module:ident) => {
        impl Dispatch<$interface, u64> for State {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &$interface,
                _: $module::Request,
                _: &u64,
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
            }
        }
    };
}

pad_part!(ZwpTabletPadGroupV2, zwp_tablet_pad_group_v2);
pad_part!(ZwpTabletPadRingV2, zwp_tablet_pad_ring_v2);
pad_part!(ZwpTabletPadStripV2, zwp_tablet_pad_strip_v2);
pad_part!(ZwpTabletPadDialV2, zwp_tablet_pad_dial_v2);
