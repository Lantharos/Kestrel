use zvariant::Value;

use crate::settings::Settings;

const APPLICATIONS: &str = "org.gnome.desktop.a11y.applications";
const MAGNIFIER: &str = "org.gnome.desktop.a11y.magnifier";
const KEYBOARD: &str = "org.gnome.desktop.a11y.keyboard";
const INTERFACE: &str = "org.gnome.desktop.interface";
const KESTREL: &str = "com.lantharos.kestrel";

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
pub(crate) struct Access {
    pub(crate) magnifier: Magnifier,
    pub(crate) locate_pointer: bool,
    pub(crate) shake_pointer: bool,
    pub(crate) animations: bool,
    pub(crate) keyboard: KeyboardAccess,
}

impl Settings {
    pub(crate) fn access(&self) -> Access {
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let value = |schema: &str, key: &str| {
            let path = format!("/{}/{key}", schema.replace('.', "/"));
            table
                .as_ref()
                .and_then(|table| table.get_value(&path).ok())
                .and_then(|value| value.try_to_owned().ok().map(Value::from))
                .or_else(|| self.schemas.default(schema, key))
        };
        let flag = |schema: &str, key: &str, fallback: bool| match value(schema, key) {
            Some(Value::Bool(flag)) => flag,
            _ => fallback,
        };
        let millis = |key: &str, fallback: u32| match value(KEYBOARD, key) {
            Some(Value::I32(millis)) => millis.max(0) as u32,
            _ => fallback,
        };
        let keys = |key: &str| flag(KEYBOARD, key, false);
        let tracking = match value(MAGNIFIER, "mouse-tracking") {
            Some(Value::Str(mode)) => match mode.as_str() {
                "none" => Tracking::None,
                "centered" => Tracking::Centered,
                "push" => Tracking::Push,
                _ => Tracking::Proportional,
            },
            _ => Tracking::default(),
        };
        Access {
            magnifier: Magnifier {
                enabled: flag(APPLICATIONS, "screen-magnifier-enabled", false),
                factor: match value(MAGNIFIER, "mag-factor") {
                    Some(Value::F64(factor)) => factor.clamp(1.0, 32.0),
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
