use zgvariant::Variant;

use crate::settings::Settings;

const INTERFACE: &str = "org.gnome.desktop.interface";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Desktop {
    pub(crate) font_name: String,
    pub(crate) gtk_theme: String,
    pub(crate) icon_theme: String,
    pub(crate) cursor_theme: String,
    pub(crate) cursor_size: i32,
    pub(crate) text_scaling: f64,
    pub(crate) antialiasing: String,
    pub(crate) hinting: String,
    pub(crate) rgba_order: String,
    pub(crate) animations: bool,
}

impl Settings {
    pub(crate) fn desktop(&self) -> Desktop {
        let value = |key: &str| self.value(INTERFACE, key);
        let text = |key: &str, fallback: &str| match value(key) {
            Some(Variant::Str(text)) => text.to_string(),
            _ => fallback.to_owned(),
        };
        Desktop {
            font_name: text("font-name", "Sans 11"),
            gtk_theme: text("gtk-theme", "Adwaita"),
            icon_theme: text("icon-theme", "hicolor"),
            cursor_theme: text("cursor-theme", "default"),
            cursor_size: match value("cursor-size") {
                Some(Variant::I32(size)) if size > 0 => size,
                _ => 24,
            },
            text_scaling: match value("text-scaling-factor") {
                Some(Variant::F64(factor)) if factor > 0.0 => factor,
                _ => 1.0,
            },
            antialiasing: text("font-antialiasing", "grayscale"),
            hinting: text("font-hinting", "slight"),
            rgba_order: text("font-rgba-order", "rgb"),
            animations: !matches!(value("enable-animations"), Some(Variant::Bool(false))),
        }
    }
}
