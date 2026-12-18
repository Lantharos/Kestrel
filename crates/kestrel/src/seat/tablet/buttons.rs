use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_tool_v2::ButtonState;
use xkbcommon::xkb::keysyms;

use kestrel_protocols::pens::server::kestrel_pens_v1::Action;

use crate::backend::tablet::ToolKind;
use crate::settings::{PenAction, PenButton};
use crate::shortcuts::{Accelerator, Trigger};
use crate::state::State;

use super::Tool;

const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_SIDE: u32 = 0x113;
const BTN_EXTRA: u32 = 0x114;
const BTN_FORWARD: u32 = 0x115;
const BTN_BACK: u32 = 0x116;
const BTN_STYLUS3: u32 = 0x149;
const BTN_STYLUS: u32 = 0x14b;
const BTN_STYLUS2: u32 = 0x14c;
const ERASER_TWIN: u64 = 1;
const MODIFIER_KEYS: [(u8, u32); 4] = [
    (crate::shortcuts::SHIFT, keysyms::KEY_Shift_L),
    (crate::shortcuts::CONTROL, keysyms::KEY_Control_L),
    (crate::shortcuts::ALT, keysyms::KEY_Alt_L),
    (crate::shortcuts::SUPER, keysyms::KEY_Super_L),
];

pub(crate) struct Held {
    button: u32,
    sent: Sent,
}

enum Sent {
    Tablet(u32),
    Pointer(u32),
    Keys(Vec<u32>),
    Eraser,
    Nothing,
}

impl State {
    pub(super) fn tool_button(&mut self, id: u64, time: u32, button: u32, pressed: bool) {
        if !pressed {
            if let Some(index) = self
                .tablets
                .held
                .iter()
                .position(|(tool, held)| *tool == id && held.button == button)
            {
                let (_, held) = self.tablets.held.swap_remove(index);
                self.release_pen_button(id, time, held.sent);
            }
            return;
        }
        let Some(tool) = self.tablets.tool(id) else {
            return;
        };
        let sent = match self.button_setting(tool, button).cloned() {
            Some(setting) => self.press_action(id, time, &setting),
            None => self.press_raw(id, time, button),
        };
        self.tablets.held.push((id, Held { button, sent }));
    }

    pub(super) fn release_held(&mut self, id: u64, time: u32) {
        let (released, kept) = std::mem::take(&mut self.tablets.held)
            .into_iter()
            .partition(|(tool, _)| *tool == id);
        self.tablets.held = kept;
        for (_, held) in released {
            if !matches!(held.sent, Sent::Eraser) {
                self.release_pen_button(id, time, held.sent);
            }
        }
    }

    fn button_setting(&self, tool: &Tool, button: u32) -> Option<&PenButton> {
        let pen = &self.tablets.pen;
        match button {
            BTN_STYLUS => Some(&pen.lower),
            BTN_STYLUS2 => Some(&pen.upper),
            BTN_STYLUS3 if tool.info.abilities.eraser_button && pen.eraser_is_button => {
                Some(&pen.eraser_button)
            }
            BTN_STYLUS3 => Some(&pen.third),
            _ => None,
        }
    }

    fn press_action(&mut self, id: u64, time: u32, setting: &PenButton) -> Sent {
        if self.lock.locked {
            return Sent::Nothing;
        }
        match setting.action {
            PenAction::Middle => self.press_button(id, time, BTN_STYLUS, BTN_MIDDLE),
            PenAction::Right => self.press_button(id, time, BTN_STYLUS2, BTN_RIGHT),
            PenAction::Back => self.press_button(id, time, BTN_BACK, BTN_SIDE),
            PenAction::Forward => self.press_button(id, time, BTN_FORWARD, BTN_EXTRA),
            PenAction::Keybinding => self.press_keys(time, &setting.keys),
            PenAction::Eraser => self.start_erasing(id, time),
            PenAction::SwitchMonitor => {
                self.switch_monitor(id);
                Sent::Nothing
            }
            PenAction::Screenshot => self.pen_action(Action::Screenshot),
            PenAction::Notes => self.pen_action(Action::Notes),
            PenAction::Start => self.pen_action(Action::Start),
            PenAction::Nothing => Sent::Nothing,
        }
    }

    fn press_raw(&mut self, id: u64, time: u32, button: u32) -> Sent {
        let routed = self.tablets.routed(id);
        if self.tablets.near(routed).is_some_and(|near| near.emulating) {
            return Sent::Nothing;
        }
        self.send_tablet_button(routed, time, button, true);
        Sent::Tablet(button)
    }

    fn press_button(&mut self, id: u64, time: u32, tablet: u32, pointer: u32) -> Sent {
        let routed = self.tablets.routed(id);
        if self.tablets.near(routed).is_some_and(|near| near.emulating) {
            self.pointer_button(time, pointer, true);
            self.pointer_frame();
            return Sent::Pointer(pointer);
        }
        self.send_tablet_button(routed, time, tablet, true);
        Sent::Tablet(tablet)
    }

    fn press_keys(&mut self, time: u32, binding: &str) -> Sent {
        let Some(accelerator) = Accelerator::parse(binding) else {
            return Sent::Nothing;
        };
        let mut keys: Vec<u32> = MODIFIER_KEYS
            .iter()
            .filter(|(modifier, _)| accelerator.modifiers & modifier != 0)
            .map(|(_, key)| *key)
            .collect();
        if let Trigger::Key(sym) = accelerator.trigger {
            keys.push(sym.raw());
        }
        self.tablets
            .keys
            .extend(keys.iter().map(|&key| (time, key, true)));
        Sent::Keys(keys)
    }

    fn pen_action(&self, action: Action) -> Sent {
        for pens in &self.tablets.pens {
            pens.action(action);
        }
        Sent::Nothing
    }

    fn release_pen_button(&mut self, id: u64, time: u32, sent: Sent) {
        match sent {
            Sent::Tablet(button) => {
                let routed = self.tablets.routed(id);
                self.send_tablet_button(routed, time, button, false);
            }
            Sent::Pointer(button) => {
                self.pointer_button(time, button, false);
                self.pointer_frame();
            }
            Sent::Keys(keys) => self
                .tablets
                .keys
                .extend(keys.iter().rev().map(|&key| (time, key, false))),
            Sent::Eraser => self.stop_erasing(id, time),
            Sent::Nothing => {}
        }
    }

    fn send_tablet_button(&mut self, id: u64, time: u32, button: u32, pressed: bool) {
        let Some(focus) = self.tablets.near(id).and_then(|near| near.focus.clone()) else {
            return;
        };
        let serial = self.next_serial();
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        if let Some(tool) = self.tablets.tool(id) {
            for resource in tool.resources_for(&focus) {
                resource.button(serial, button, state);
            }
        }
        self.tool_frame(id, &focus, time);
    }

    fn start_erasing(&mut self, id: u64, time: u32) -> Sent {
        let Some(tool) = self.tablets.tool(id) else {
            return Sent::Nothing;
        };
        let Some(near) = &tool.near else {
            return Sent::Nothing;
        };
        if tool.info.kind == ToolKind::Eraser || self.tablets.erasing.contains(&id) {
            return Sent::Nothing;
        }
        let (device, axes, tip) = (near.device, near.axes, near.tip);
        let mut twin = tool.info;
        twin.id = id | ERASER_TWIN;
        twin.kind = ToolKind::Eraser;
        if tip {
            self.tool_tip(id, time, false);
        }
        self.tool_away(id, time);
        self.tablets.erasing.push(id);
        self.tool_near(device, time, twin, axes);
        if tip {
            self.tool_tip(twin.id, time, true);
        }
        Sent::Eraser
    }

    fn stop_erasing(&mut self, id: u64, time: u32) {
        let Some(index) = self.tablets.erasing.iter().position(|pen| *pen == id) else {
            return;
        };
        self.tablets.erasing.swap_remove(index);
        let twin = id | ERASER_TWIN;
        let (Some(pen), Some(near)) = (self.tablets.tool(id), self.tablets.near(twin)) else {
            return;
        };
        let (info, device, axes, tip) = (pen.info, near.device, near.axes, near.tip);
        if tip {
            self.tool_tip(twin, time, false);
        }
        self.tool_away(twin, time);
        self.tool_near(device, time, info, axes);
        if tip {
            self.tool_tip(id, time, true);
        }
    }
}
