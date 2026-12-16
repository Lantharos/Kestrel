use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_pad_dial_v2::ZwpTabletPadDialV2,
    zwp_tablet_pad_group_v2::ZwpTabletPadGroupV2,
    zwp_tablet_pad_ring_v2::{self, ZwpTabletPadRingV2},
    zwp_tablet_pad_strip_v2::{self, ZwpTabletPadStripV2},
    zwp_tablet_pad_v2::{ButtonState, ZwpTabletPadV2},
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::backend::tablet::PadInfo;
use crate::state::State;

const STRIP_RANGE: f64 = 65535.0;

pub(crate) struct PadObjects {
    pub(crate) pad: ZwpTabletPadV2,
    pub(crate) groups: Vec<ZwpTabletPadGroupV2>,
    pub(crate) rings: Vec<ZwpTabletPadRingV2>,
    pub(crate) strips: Vec<ZwpTabletPadStripV2>,
    pub(crate) dials: Vec<ZwpTabletPadDialV2>,
}

pub(crate) struct Pad {
    pub(crate) device: u64,
    pub(crate) info: PadInfo,
    pub(crate) tablet: Option<u64>,
    pub(crate) focus: Option<ObjectId>,
    pub(crate) modes: Vec<u32>,
    pub(crate) objects: Vec<PadObjects>,
    touching: Vec<bool>,
}

impl Pad {
    fn objects_for(&self, client_of: &ObjectId) -> impl Iterator<Item = &PadObjects> {
        self.objects
            .iter()
            .filter(move |objects| objects.pad.id().same_client_as(client_of))
    }
}

impl State {
    pub(super) fn pad_added(&mut self, device: u64, info: PadInfo) {
        let modes = info.groups.iter().map(|group| group.mode).collect();
        let touching = vec![false; (info.rings + info.strips) as usize];
        self.tablets.pads.push(Pad {
            device,
            info,
            tablet: None,
            focus: None,
            modes,
            objects: Vec::new(),
            touching,
        });
        for seat in self.tablets.seats.clone() {
            self.introduce_pad(&seat, device);
        }
        self.pads_follow_tablets();
    }

    pub(super) fn pad_removed(&mut self, device: u64) {
        let Some(index) = self
            .tablets
            .pads
            .iter()
            .position(|pad| pad.device == device)
        else {
            return;
        };
        let pad = self.tablets.pads.swap_remove(index);
        for objects in &pad.objects {
            objects.pad.removed();
        }
    }

    pub(super) fn pads_follow_tablets(&mut self) {
        for index in 0..self.tablets.pads.len() {
            let group = self.tablets.pads[index].info.tablet_group;
            let tablet = self
                .tablets
                .tablets
                .iter()
                .find(|tablet| tablet.group == group)
                .map(|tablet| tablet.device);
            if self.tablets.pads[index].tablet != tablet {
                self.leave_pad(index);
                self.tablets.pads[index].tablet = tablet;
            }
        }
        self.pads_follow_focus();
    }

    pub(crate) fn pads_follow_focus(&mut self) {
        let focus = self.seat.keyboard_focus.clone();
        for index in 0..self.tablets.pads.len() {
            let pad = &self.tablets.pads[index];
            let wanted = focus.clone().filter(|focus| {
                pad.objects_for(focus).next().is_some()
                    && pad
                        .tablet
                        .and_then(|device| self.tablets.tablet(device))
                        .is_some_and(|tablet| tablet.resource_for(focus).is_some())
            });
            if pad.focus == wanted {
                continue;
            }
            self.leave_pad(index);
            if let Some(surface) = wanted {
                self.enter_pad(index, surface);
            }
        }
    }

    fn enter_pad(&mut self, index: usize, surface: ObjectId) {
        let serial = self.next_serial();
        let pad = &self.tablets.pads[index];
        let (Some(tablet), Some(known)) = (
            pad.tablet.and_then(|device| self.tablets.tablet(device)),
            self.surfaces.get(&surface),
        ) else {
            return;
        };
        let Some(tablet) = tablet.resource_for(&surface) else {
            return;
        };
        let time = self.now();
        for objects in pad.objects_for(&surface) {
            objects.pad.enter(serial, tablet, &known.resource);
            for (group, mode) in objects.groups.iter().zip(&pad.modes) {
                group.mode_switch(time, serial, *mode);
            }
        }
        self.tablets.pads[index].focus = Some(surface);
    }

    fn leave_pad(&mut self, index: usize) {
        let Some(focus) = self.tablets.pads[index].focus.take() else {
            return;
        };
        let serial = self.next_serial();
        if let Some(known) = self.surfaces.get(&focus) {
            for objects in self.tablets.pads[index].objects_for(&focus) {
                objects.pad.leave(serial, &known.resource);
            }
        }
    }

    pub(super) fn pad_button(
        &mut self,
        device: u64,
        time: u32,
        button: u32,
        pressed: bool,
        group: u32,
        mode: u32,
    ) {
        let serial = self.next_serial();
        let Some(pad) = self
            .tablets
            .pads
            .iter_mut()
            .find(|pad| pad.device == device)
        else {
            return;
        };
        let switched = pad
            .modes
            .get_mut(group as usize)
            .filter(|current| **current != mode)
            .map(|current| *current = mode)
            .is_some();
        let Some(focus) = pad.focus.clone() else {
            return;
        };
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        for objects in pad.objects_for(&focus) {
            if switched && let Some(group) = objects.groups.get(group as usize) {
                group.mode_switch(time, serial, mode);
            }
            objects.pad.button(time, button, state);
        }
    }

    pub(super) fn pad_ring(
        &mut self,
        device: u64,
        time: u32,
        ring: u32,
        angle: Option<f64>,
        finger: bool,
    ) {
        let Some((touching, objects)) = self.pad_axis(device, ring as usize, angle.is_some())
        else {
            return;
        };
        for ring in objects
            .iter()
            .filter_map(|objects| objects.rings.get(ring as usize))
        {
            match angle {
                Some(angle) => {
                    if touching && finger {
                        ring.source(zwp_tablet_pad_ring_v2::Source::Finger);
                    }
                    ring.angle(angle);
                }
                None => ring.stop(),
            }
            ring.frame(time);
        }
    }

    pub(super) fn pad_strip(
        &mut self,
        device: u64,
        time: u32,
        strip: u32,
        position: Option<f64>,
        finger: bool,
    ) {
        let rings = self
            .tablets
            .pads
            .iter()
            .find(|pad| pad.device == device)
            .map_or(0, |pad| pad.info.rings as usize);
        let Some((touching, objects)) =
            self.pad_axis(device, rings + strip as usize, position.is_some())
        else {
            return;
        };
        for strip in objects
            .iter()
            .filter_map(|objects| objects.strips.get(strip as usize))
        {
            match position {
                Some(position) => {
                    if touching && finger {
                        strip.source(zwp_tablet_pad_strip_v2::Source::Finger);
                    }
                    strip.position((position.clamp(0.0, 1.0) * STRIP_RANGE).round() as u32);
                }
                None => strip.stop(),
            }
            strip.frame(time);
        }
    }

    fn pad_axis(
        &mut self,
        device: u64,
        axis: usize,
        touched: bool,
    ) -> Option<(bool, Vec<&PadObjects>)> {
        let pad = self
            .tablets
            .pads
            .iter_mut()
            .find(|pad| pad.device == device)?;
        let started = touched && !pad.touching.get(axis).copied().unwrap_or(true);
        if let Some(touching) = pad.touching.get_mut(axis) {
            *touching = touched;
        }
        let focus = pad.focus.clone()?;
        let pad = self.tablets.pads.iter().find(|pad| pad.device == device)?;
        Some((started, pad.objects_for(&focus).collect()))
    }

    pub(super) fn pad_dial(&mut self, device: u64, time: u32, dial: u32, value120: i32) {
        let Some(pad) = self.tablets.pads.iter().find(|pad| pad.device == device) else {
            return;
        };
        let Some(focus) = &pad.focus else {
            return;
        };
        for dial in pad
            .objects_for(focus)
            .filter_map(|objects| objects.dials.get(dial as usize))
        {
            dial.delta(value120);
            dial.frame(time);
        }
    }
}
