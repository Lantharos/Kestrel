use input::{
    AccelProfile, ClickMethod, Device, DeviceCapability, ScrollMethod, SendEventsMode, TapButtonMap,
};

use crate::settings::Settings;

const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
const TOUCHPAD: &str = "org.gnome.desktop.peripherals.touchpad";

#[derive(Clone, Copy, PartialEq)]
struct Pointer {
    speed: f64,
    acceleration: Option<AccelProfile>,
    natural: bool,
    left: bool,
    middle: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Pointing {
    mouse: Pointer,
    pad: Pointer,
    events: SendEventsMode,
    tap: bool,
    drag: bool,
    button_map: Option<TapButtonMap>,
    typing: bool,
    click: Option<ClickMethod>,
    scroll: ScrollMethod,
    pub(super) scroll_speed: f64,
}

impl Settings {
    pub(crate) fn pointing(&self) -> Pointing {
        let mouse_left = self.get(MOUSE, "left-handed").unwrap_or(false);
        let pointer = |schema, left| Pointer {
            speed: self
                .get::<f64>(schema, "speed")
                .unwrap_or_default()
                .clamp(-1., 1.),
            natural: self
                .get(schema, "natural-scroll")
                .unwrap_or(schema == TOUCHPAD),
            left,
            middle: self.get(schema, "middle-click-emulation").unwrap_or(false),
            acceleration: match self.get::<String>(schema, "accel-profile").as_deref() {
                Some("flat") => Some(AccelProfile::Flat),
                Some("adaptive") => Some(AccelProfile::Adaptive),
                _ => None,
            },
        };
        let key = |name| self.get::<String>(TOUCHPAD, name);
        let enabled = |name| self.get(TOUCHPAD, name).unwrap_or(true);
        let left = match key("left-handed").as_deref() {
            Some("left") => true,
            Some("right") => false,
            _ => mouse_left,
        };
        Pointing {
            mouse: pointer(MOUSE, mouse_left),
            pad: pointer(TOUCHPAD, left),
            events: match key("send-events").as_deref() {
                Some("disabled") => SendEventsMode::DISABLED,
                Some("disabled-on-external-mouse") => SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
                _ => SendEventsMode::ENABLED,
            },
            tap: enabled("tap-to-click"),
            drag: enabled("tap-and-drag"),
            button_map: match key("tap-button-map").as_deref() {
                Some("lrm") => Some(TapButtonMap::LeftRightMiddle),
                Some("lmr") => Some(TapButtonMap::LeftMiddleRight),
                _ => None,
            },
            typing: enabled("disable-while-typing"),
            click: match key("click-method").as_deref() {
                Some("areas") => Some(ClickMethod::ButtonAreas),
                Some("fingers") => Some(ClickMethod::Clickfinger),
                _ => None,
            },
            scroll: if enabled("two-finger-scrolling-enabled") {
                ScrollMethod::TwoFinger
            } else if self
                .get(TOUCHPAD, "edge-scrolling-enabled")
                .unwrap_or(false)
            {
                ScrollMethod::Edge
            } else {
                ScrollMethod::NoScroll
            },
            scroll_speed: self.get(TOUCHPAD, "scroll-speed").unwrap_or(1.),
        }
    }
}

pub(super) struct Hardware {
    pub(super) device: Device,
    pub(super) touchpad: bool,
}

impl Hardware {
    pub(super) fn new(device: &Device) -> Option<Self> {
        if !device.has_capability(DeviceCapability::Pointer) {
            return None;
        }
        let udev = unsafe { device.udev_device() }?;
        let tagged = |property: &str| {
            udev.property_value(property)
                .is_some_and(|value| value == "1")
        };
        let touchpad = tagged("ID_INPUT_TOUCHPAD");
        (touchpad || tagged("ID_INPUT_MOUSE") || tagged("ID_INPUT_TRACKBALL")).then(|| Self {
            device: device.clone(),
            touchpad,
        })
    }

    pub(super) fn apply(&mut self, settings: Pointing) {
        let device = &mut self.device;
        let pointer = if self.touchpad {
            settings.pad
        } else {
            settings.mouse
        };
        if device.config_accel_is_available() {
            if let Some(profile) = pointer
                .acceleration
                .or_else(|| device.config_accel_default_profile())
                && device.config_accel_profile() != Some(profile)
                && device.config_accel_profiles().contains(&profile)
            {
                let _ = device.config_accel_set_profile(profile);
            }
            if device.config_accel_speed() != pointer.speed {
                let _ = device.config_accel_set_speed(pointer.speed);
            }
        }
        if device.config_left_handed_is_available() && device.config_left_handed() != pointer.left {
            let _ = device.config_left_handed_set(pointer.left);
        }
        if device.config_middle_emulation_is_available()
            && device.config_middle_emulation_enabled() != pointer.middle
        {
            let _ = device.config_middle_emulation_set_enabled(pointer.middle);
        }
        if device.config_scroll_has_natural_scroll()
            && device.config_scroll_natural_scroll_enabled() != pointer.natural
        {
            let _ = device.config_scroll_set_natural_scroll_enabled(pointer.natural);
        }
        if !self.touchpad {
            return;
        }
        if device.config_send_events_mode() != settings.events
            && device.config_send_events_modes().contains(settings.events)
        {
            let _ = device.config_send_events_set_mode(settings.events);
        }
        if device.config_tap_finger_count() > 0 {
            if device.config_tap_enabled() != settings.tap {
                let _ = device.config_tap_set_enabled(settings.tap);
            }
            if device.config_tap_drag_enabled() != settings.drag {
                let _ = device.config_tap_set_drag_enabled(settings.drag);
            }
            if let Some(map) = settings
                .button_map
                .or_else(|| device.config_tap_default_button_map())
                && device.config_tap_button_map() != Some(map)
            {
                let _ = device.config_tap_set_button_map(map);
            }
        }
        if device.config_dwt_is_available() && device.config_dwt_enabled() != settings.typing {
            let _ = device.config_dwt_set_enabled(settings.typing);
        }
        if let Some(click) = settings
            .click
            .or_else(|| device.config_click_default_method())
            && device.config_click_method() != Some(click)
            && device.config_click_methods().contains(&click)
        {
            let _ = device.config_click_set_method(click);
        }
        if device.config_scroll_method() != Some(settings.scroll)
            && (settings.scroll == ScrollMethod::NoScroll
                || device.config_scroll_methods().contains(&settings.scroll))
        {
            let _ = device.config_scroll_set_method(settings.scroll);
        }
    }
}
