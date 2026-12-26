use super::encode::Value;
use super::session::{Gtk, Session};
use crate::settings::Settings;

const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
const BACKGROUND: &str = "org.gnome.desktop.background";
const INTERFACE: &str = "org.gnome.desktop.interface";
const SOUND: &str = "org.gnome.desktop.sound";
const PRIVACY: &str = "org.gnome.desktop.privacy";
const WM: &str = "org.gnome.desktop.wm.preferences";
const A11Y: &str = "org.gnome.desktop.a11y";
pub(super) const A11Y_INTERFACE: &str = "org.gnome.desktop.a11y.interface";
const COLOR_PALETTE: &str = "black:white:gray50:red:purple:blue:light blue:green:yellow:orange:lavender:brown:goldenrod4:dodger blue:pink:light green:gray10:gray30:gray75:gray90";

const TRANSLATIONS: [(&str, &str, &str); 19] = [
    (MOUSE, "double-click", "Net/DoubleClickTime"),
    (MOUSE, "drag-threshold", "Net/DndDragThreshold"),
    (BACKGROUND, "show-desktop-icons", "Gtk/ShellShowsDesktop"),
    (INTERFACE, "gtk-key-theme", "Gtk/KeyThemeName"),
    (INTERFACE, "cursor-blink", "Net/CursorBlink"),
    (INTERFACE, "cursor-blink-time", "Net/CursorBlinkTime"),
    (INTERFACE, "cursor-blink-timeout", "Gtk/CursorBlinkTimeout"),
    (
        INTERFACE,
        "gtk-enable-primary-paste",
        "Gtk/EnablePrimaryPaste",
    ),
    (INTERFACE, "overlay-scrolling", "Gtk/OverlayScrolling"),
    (SOUND, "theme-name", "Net/SoundThemeName"),
    (SOUND, "event-sounds", "Net/EnableEventSounds"),
    (
        SOUND,
        "input-feedback-sounds",
        "Net/EnableInputFeedbackSounds",
    ),
    (PRIVACY, "recent-files-max-age", "Gtk/RecentFilesMaxAge"),
    (PRIVACY, "remember-recent-files", "Gtk/RecentFilesEnabled"),
    (
        WM,
        "action-double-click-titlebar",
        "Gtk/TitlebarDoubleClick",
    ),
    (
        WM,
        "action-middle-click-titlebar",
        "Gtk/TitlebarMiddleClick",
    ),
    (WM, "action-right-click-titlebar", "Gtk/TitlebarRightClick"),
    (A11Y, "always-show-text-caret", "Gtk/KeynavUseCaret"),
    (A11Y_INTERFACE, "show-status-shapes", "Gtk/ShowStatusShapes"),
];

const FIXED: [(&str, i32); 10] = [
    ("Gtk/MenuImages", 0),
    ("Gtk/ButtonImages", 0),
    ("Gtk/ShowInputMethodMenu", 0),
    ("Gtk/ShowUnicodeMenu", 0),
    ("Gtk/AutoMnemonics", 1),
    ("Gtk/DialogsUseHeader", 1),
    ("Gtk/ShellShowsAppMenu", 0),
    ("Gtk/CanChangeAccels", 0),
    ("Gtk/TimeoutInitial", 200),
    ("Gtk/TimeoutRepeat", 20),
];

const FIXED_STRINGS: [(&str, &str); 8] = [
    ("Gtk/ColorPalette", COLOR_PALETTE),
    ("Net/FallbackIconTheme", "gnome"),
    ("Gtk/ToolbarStyle", "both-horiz"),
    ("Gtk/ToolbarIconSize", "large"),
    ("Gtk/ColorScheme", ""),
    ("Gtk/IMPreeditStyle", "callback"),
    ("Gtk/IMStatusStyle", "callback"),
    ("Gtk/MenuBarAccel", "F10"),
];
pub(super) fn append(
    values: &mut Vec<(&'static str, Value)>,
    settings: &Settings,
    gtk: &Gtk,
    session: &Session,
) {
    values.extend(FIXED.map(|(name, value)| (name, Value::Integer(value))));
    values.extend(FIXED_STRINGS.map(|(name, value)| (name, Value::Text(value.to_owned()))));
    for (schema, key, name) in TRANSLATIONS {
        let value = match settings.value(schema, key) {
            Some(zgvariant::Variant::Bool(enabled)) => Value::Integer(enabled.into()),
            Some(zgvariant::Variant::I32(number)) => Value::Integer(number),
            Some(zgvariant::Variant::Str(text)) => Value::Text(text.to_string()),
            _ => continue,
        };
        values.push((name, value));
    }
    let module = settings
        .get::<String>(INTERFACE, "gtk-im-module")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "ibus".to_owned());
    let layout = settings
        .get::<String>(WM, "button-layout")
        .unwrap_or_default();
    values.push(("Gtk/IMModule", Value::Text(module)));
    values.push(("Gtk/DecorationLayout", Value::Text(button_layout(&layout))));
    values.push(("Gtk/SessionBusId", Value::Text(session.bus_id.clone())));
    values.push(("Gtk/Modules", Value::Text(gtk.modules.clone())));
    values.push(("Fontconfig/Timestamp", Value::Integer(gtk.timestamp)));
}

fn button_layout(layout: &str) -> String {
    layout
        .split(':')
        .take(2)
        .map(|side| {
            side.split(',')
                .filter_map(|button| match button {
                    "menu" => Some("icon"),
                    "appmenu" => Some("menu"),
                    "minimize" | "maximize" | "close" => Some(button),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join(":")
}
