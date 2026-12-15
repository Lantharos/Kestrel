use zvariant::Value;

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
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let value = |key: &str| {
            let path = format!("/{}/{key}", INTERFACE.replace('.', "/"));
            table
                .as_ref()
                .and_then(|table| table.get_value(&path).ok())
                .and_then(|value| value.try_to_owned().ok().map(Value::from))
                .or_else(|| self.schemas.default(INTERFACE, key))
        };
        let text = |key: &str, fallback: &str| match value(key) {
            Some(Value::Str(text)) => text.to_string(),
            _ => fallback.to_owned(),
        };
        Desktop {
            font_name: text("font-name", "Sans 11"),
            gtk_theme: text("gtk-theme", "Adwaita"),
            icon_theme: text("icon-theme", "hicolor"),
            cursor_theme: text("cursor-theme", "default"),
            cursor_size: match value("cursor-size") {
                Some(Value::I32(size)) if size > 0 => size,
                _ => 24,
            },
            text_scaling: match value("text-scaling-factor") {
                Some(Value::F64(factor)) if factor > 0.0 => factor,
                _ => 1.0,
            },
            antialiasing: text("font-antialiasing", "grayscale"),
            hinting: text("font-hinting", "slight"),
            rgba_order: text("font-rgba-order", "rgb"),
            animations: !matches!(value("enable-animations"), Some(Value::Bool(false))),
        }
    }
}
