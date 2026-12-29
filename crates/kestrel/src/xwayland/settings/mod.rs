mod cursor;
mod encode;
mod gtk;
mod preferences;
mod resources;
mod session;

pub(crate) use session::{Gtk, Session};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};
use x11rb::wrapper::ConnectionExt as _;

pub(crate) use encode::Published;

use crate::settings::Desktop;
use crate::state::State;
use crate::xwayland::scale::upscaled_apps;
use encode::Value;

const BASE_DPI: f64 = 96.0;
const XSETTINGS_DPI_UNIT: f64 = 1024.0;

struct Fonts {
    antialias: i32,
    hinting: i32,
    hint_style: &'static str,
    rgba: String,
}

impl Fonts {
    fn of(desktop: &Desktop) -> Self {
        let (antialias, rgba) = match desktop.antialiasing.as_str() {
            "none" => (0, "none".to_owned()),
            "rgba" => (1, desktop.rgba_order.clone()),
            _ => (1, "none".to_owned()),
        };
        let (hinting, hint_style) = match desktop.hinting.as_str() {
            "none" => (0, "hintnone"),
            "medium" => (1, "hintmedium"),
            "full" => (1, "hintfull"),
            _ => (1, "hintslight"),
        };
        Self {
            antialias,
            hinting,
            hint_style,
            rgba,
        }
    }
}

fn xsettings(desktop: &Desktop, scale: i32, contrast: bool) -> Vec<(&'static str, Value)> {
    let dpi = BASE_DPI * desktop.text_scaling;
    let fonts = Fonts::of(desktop);
    vec![
        ("Gdk/WindowScalingFactor", Value::Integer(scale)),
        (
            "Gdk/UnscaledDPI",
            Value::Integer((dpi * XSETTINGS_DPI_UNIT).round() as i32),
        ),
        (
            "Xft/DPI",
            Value::Integer((dpi * f64::from(scale) * XSETTINGS_DPI_UNIT).round() as i32),
        ),
        ("Xft/Antialias", Value::Integer(fonts.antialias)),
        ("Xft/Hinting", Value::Integer(fonts.hinting)),
        ("Xft/HintStyle", Value::Text(fonts.hint_style.to_owned())),
        ("Xft/RGBA", Value::Text(fonts.rgba)),
        ("Gtk/FontName", Value::Text(desktop.font_name.clone())),
        (
            "Gtk/CursorThemeName",
            Value::Text(desktop.cursor_theme.clone()),
        ),
        (
            "Gtk/CursorThemeSize",
            Value::Integer(desktop.cursor_size * scale),
        ),
        (
            "Gtk/EnableAnimations",
            Value::Integer(desktop.animations.into()),
        ),
        (
            "Net/ThemeName",
            Value::Text(if contrast {
                "HighContrast".into()
            } else {
                desktop.gtk_theme.clone()
            }),
        ),
        ("Net/IconThemeName", Value::Text(desktop.icon_theme.clone())),
    ]
}

fn resources(desktop: &Desktop, scale: i32) -> Vec<(&'static str, String)> {
    let fonts = Fonts::of(desktop);
    let dpi = (BASE_DPI * desktop.text_scaling * f64::from(scale)).round();
    vec![
        ("Xft.dpi", dpi.to_string()),
        ("Xft.antialias", fonts.antialias.to_string()),
        ("Xft.hinting", fonts.hinting.to_string()),
        ("Xft.hintstyle", fonts.hint_style.to_owned()),
        ("Xft.rgba", fonts.rgba),
        ("Xcursor.theme", desktop.cursor_theme.clone()),
        ("Xcursor.size", (desktop.cursor_size * scale).to_string()),
    ]
}

impl State {
    pub(crate) fn x11_settings_changed(&mut self) {
        if self.xwayland.wm.is_none() {
            return;
        }
        self.xwayland.upscaled_apps = upscaled_apps(&self.settings);
        self.x11_upscaling_changed();
        self.learn_x11_cursors();
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let desktop = self.settings.desktop();
        let scale = self.xwayland.scale;
        let atoms = wm.atoms;
        let contrast = self
            .settings
            .get(gtk::A11Y_INTERFACE, "high-contrast")
            .unwrap_or(false);
        let mut values = xsettings(&desktop, scale, contrast);
        gtk::append(
            &mut values,
            &self.settings,
            &self.xwayland.gtk,
            &self.xwayland.session,
        );
        let changed = wm.settings.update(values);
        let session = &mut self.xwayland.session;
        if changed.is_none() && session.resources.is_empty() && session.accessibility.is_empty() {
            return;
        }
        if let Some(bytes) = changed {
            let _ = wm.connection.change_property8(
                PropMode::REPLACE,
                wm.settings_window,
                atoms._XSETTINGS_SETTINGS,
                atoms._XSETTINGS_SETTINGS,
                &bytes,
            );
        }
        let existing = wm
            .connection
            .get_property(
                false,
                wm.root,
                AtomEnum::RESOURCE_MANAGER,
                AtomEnum::STRING,
                0,
                u32::MAX / 4,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| String::from_utf8_lossy(&reply.value).into_owned())
            .unwrap_or_default();
        let preferences = std::mem::take(&mut session.resources);
        let accessibility = std::mem::take(&mut session.accessibility);
        if !accessibility.is_empty() {
            let _ = wm.connection.change_property8(
                PropMode::REPLACE,
                wm.root,
                atoms.AT_SPI_BUS,
                AtomEnum::STRING,
                accessibility.as_bytes(),
            );
        }
        let mut updates = preferences;
        let desktop_resources = resources(&desktop, scale);
        updates.retain(|(name, _)| !desktop_resources.iter().any(|(key, _)| key == name));
        let mut pairs: Vec<_> = updates
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        pairs.extend(desktop_resources);
        let merged = resources::merge(&existing, &pairs);
        if merged != existing {
            let _ = wm.connection.change_property8(
                PropMode::REPLACE,
                wm.root,
                AtomEnum::RESOURCE_MANAGER,
                AtomEnum::STRING,
                merged.as_bytes(),
            );
        }
        cursor::follow_root_cursor(
            wm,
            &desktop.cursor_theme,
            desktop.cursor_size * scale,
            &merged,
        );
        let _ = wm.connection.flush();
    }
}
