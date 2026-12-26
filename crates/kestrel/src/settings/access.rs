use std::time::Duration;
use zgvariant::Variant;

use crate::settings::Settings;

const APPLICATIONS: &str = "org.gnome.desktop.a11y.applications";
const MAGNIFIER: &str = "org.gnome.desktop.a11y.magnifier";
const MOUSE: &str = "org.gnome.desktop.a11y.mouse";
const KEYBOARD: &str = "org.gnome.desktop.a11y.keyboard";
const INTERFACE: &str = "org.gnome.desktop.interface";
const KESTREL: &str = "com.lantharos.luft";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tracking {
    None,
    Centered,
    #[default]
    Proportional,
    Push,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Magnifier {
    pub(crate) enabled: bool,
    pub(crate) factor: f64,
    pub(crate) tracking: Tracking,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyboardAccess {
    pub(crate) by_keyboard: bool,
    pub(crate) change_beep: bool,
    pub(crate) sticky: bool,
    pub(crate) sticky_beep: bool,
    pub(crate) sticky_two_key_off: bool,
    pub(crate) slow: bool,
    pub(crate) slow_delay: u32,
    pub(crate) slow_beep_press: bool,
    pub(crate) slow_beep_accept: bool,
    pub(crate) slow_beep_reject: bool,
    pub(crate) bounce: bool,
    pub(crate) bounce_delay: u32,
    pub(crate) bounce_beep_reject: bool,
    pub(crate) toggle_beep: bool,
    pub(crate) mouse: bool,
    pub(crate) mouse_max_speed: u32,
    pub(crate) mouse_accel_time: u32,
    pub(crate) mouse_init_delay: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clicks {
    pub(crate) dwell: Option<Duration>,
    pub(crate) secondary: Option<Duration>,
    pub(crate) threshold: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Access {
    pub(crate) clicks: Clicks,
    pub(crate) magnifier: Magnifier,
    pub(crate) locate_pointer: bool,
    pub(crate) shake_pointer: bool,
    pub(crate) animations: bool,
    pub(crate) keyboard: KeyboardAccess,
}

impl Settings {
    pub(crate) fn access(&self) -> Access {
        let flag = |schema: &str, key: &str, fallback: bool| match self.value(schema, key) {
            Some(Variant::Bool(flag)) => flag,
            _ => fallback,
        };
        let millis = |key: &str, fallback: u32| match self.value(KEYBOARD, key) {
            Some(Variant::I32(millis)) => millis.max(0) as u32,
            _ => fallback,
        };
        let keys = |key: &str| flag(KEYBOARD, key, false);
        let tracking = match self.value(MAGNIFIER, "mouse-tracking") {
            Some(Variant::Str(mode)) => match mode.as_str() {
                "none" => Tracking::None,
                "centered" => Tracking::Centered,
                "push" => Tracking::Push,
                _ => Tracking::Proportional,
            },
            _ => Tracking::default(),
        };
        let delay = |key| {
            Duration::from_secs_f64(
                self.get::<f64>(MOUSE, key)
                    .filter(|time| time.is_finite())
                    .unwrap_or(1.2)
                    .clamp(0.2, 3.),
            )
        };
        Access {
            clicks: Clicks {
                dwell: flag(MOUSE, "dwell-click-enabled", false).then(|| delay("dwell-time")),
                secondary: flag(MOUSE, "secondary-click-enabled", false)
                    .then(|| delay("secondary-click-time")),
                threshold: self
                    .get::<i32>(MOUSE, "dwell-threshold")
                    .unwrap_or(10)
                    .max(1)
                    .into(),
            },
            magnifier: Magnifier {
                enabled: flag(APPLICATIONS, "screen-magnifier-enabled", false),
                factor: match self.value(MAGNIFIER, "mag-factor") {
                    Some(Variant::F64(factor)) => factor.clamp(1.0, 32.0),
                    _ => 2.0,
                },
                tracking,
            },
            locate_pointer: flag(INTERFACE, "locate-pointer", false),
            shake_pointer: flag(KESTREL, "shake-to-find-pointer", true),
            animations: flag(INTERFACE, "enable-animations", true),
            keyboard: KeyboardAccess {
                by_keyboard: keys("enable"),
                change_beep: keys("feature-state-change-beep"),
                sticky: keys("stickykeys-enable"),
                sticky_beep: keys("stickykeys-modifier-beep"),
                sticky_two_key_off: keys("stickykeys-two-key-off"),
                slow: keys("slowkeys-enable"),
                slow_delay: millis("slowkeys-delay", 300),
                slow_beep_press: keys("slowkeys-beep-press"),
                slow_beep_accept: keys("slowkeys-beep-accept"),
                slow_beep_reject: keys("slowkeys-beep-reject"),
                bounce: keys("bouncekeys-enable"),
                bounce_delay: millis("bouncekeys-delay", 300),
                bounce_beep_reject: keys("bouncekeys-beep-reject"),
                toggle_beep: keys("togglekeys-enable"),
                mouse: keys("mousekeys-enable"),
                mouse_max_speed: millis("mousekeys-max-speed", 10).max(1),
                mouse_accel_time: millis("mousekeys-accel-time", 300).max(1),
                mouse_init_delay: millis("mousekeys-init-delay", 300),
            },
        }
    }
}
