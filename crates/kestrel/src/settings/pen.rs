use gvdb::read::HashTable;
use zvariant::Value;

use crate::settings::Settings;

const PEN: &str = "/com/lantharos/kestrel/pen/";
pub(super) const TABLETS: &str = "/org/gnome/desktop/peripherals/tablets/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PenAction {
    Middle,
    Right,
    Back,
    Forward,
    SwitchMonitor,
    Keybinding,
    Eraser,
    Screenshot,
    Notes,
    Start,
    Nothing,
}

impl PenAction {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "middle" => Self::Middle,
            "right" => Self::Right,
            "back" => Self::Back,
            "forward" => Self::Forward,
            "switch-monitor" => Self::SwitchMonitor,
            "keybinding" => Self::Keybinding,
            "eraser" => Self::Eraser,
            "screenshot" => Self::Screenshot,
            "notes" => Self::Notes,
            "gust" => Self::Start,
            "nothing" => Self::Nothing,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PenButton {
    pub(crate) action: PenAction,
    pub(crate) keys: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Feel {
    pub(crate) curve: [f64; 4],
    pub(crate) range: (f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PenSettings {
    pub(crate) left_hand: bool,
    pub(crate) pen: Feel,
    pub(crate) eraser: Feel,
    pub(crate) lower: PenButton,
    pub(crate) upper: PenButton,
    pub(crate) third: PenButton,
    pub(crate) eraser_is_button: bool,
    pub(crate) eraser_button: PenButton,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TabletSettings {
    pub(crate) output: Option<[String; 3]>,
    pub(crate) keep_aspect: bool,
    pub(crate) area: [f64; 4],
    pub(crate) left_handed: bool,
    pub(crate) relative: bool,
}

pub(crate) fn tablet_id(vendor: u32, product: u32) -> String {
    format!("{vendor:04x}:{product:04x}")
}

impl Settings {
    pub(crate) fn pen(&self) -> PenSettings {
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let read = |key: &str| value(table.as_ref(), &format!("{PEN}{key}"));
        let button = |prefix: &str, fallback: PenAction| PenButton {
            action: match read(&format!("{prefix}-action")) {
                Some(Value::Str(name)) => PenAction::named(&name).unwrap_or(fallback),
                _ => fallback,
            },
            keys: match read(&format!("{prefix}-keybinding")) {
                Some(Value::Str(keys)) => keys.to_string(),
                _ => String::new(),
            },
        };
        let feel = |curve: &str, range: &str| Feel {
            curve: match read(curve).and_then(|value| Vec::<i32>::try_from(value).ok()) {
                Some(points) if points.len() == 4 => {
                    [0, 1, 2, 3].map(|index| f64::from(points[index]).clamp(0.0, 100.0) / 100.0)
                }
                _ => [0.0, 0.0, 1.0, 1.0],
            },
            range: match read(range).and_then(|value| Vec::<i32>::try_from(value).ok()) {
                Some(span) if span.len() == 2 && span[0] < span[1] => (
                    f64::from(span[0]).clamp(0.0, 100.0) / 100.0,
                    f64::from(span[1]).clamp(0.0, 100.0) / 100.0,
                ),
                _ => (0.0, 1.0),
            },
        };
        PenSettings {
            left_hand: matches!(read("hand"), Some(Value::Str(hand)) if hand.as_str() == "left"),
            pen: feel("pressure-curve", "pressure-range"),
            eraser: feel("eraser-pressure-curve", "eraser-pressure-range"),
            lower: button("button", PenAction::Right),
            upper: button("secondary-button", PenAction::Eraser),
            third: button("tertiary-button", PenAction::Middle),
            eraser_is_button: matches!(
                read("eraser-button-mode"),
                Some(Value::Str(mode)) if mode.as_str() == "button"
            ),
            eraser_button: button("eraser-button", PenAction::Right),
        }
    }

    pub(crate) fn tablet(&self, id: &str) -> TabletSettings {
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let read = |key: &str| value(table.as_ref(), &format!("{TABLETS}{id}/{key}"));
        let output = read("output")
            .and_then(|value| Vec::<String>::try_from(value).ok())
            .filter(|output| output.len() == 3 && output.iter().any(|part| !part.is_empty()))
            .map(|output| [output[0].clone(), output[1].clone(), output[2].clone()]);
        TabletSettings {
            output,
            keep_aspect: matches!(read("keep-aspect"), Some(Value::Bool(true))),
            area: match read("area").and_then(|value| Vec::<f64>::try_from(value).ok()) {
                Some(area) if area.len() == 4 => [area[0], area[1], area[2], area[3]],
                _ => [0.0; 4],
            },
            left_handed: matches!(read("left-handed"), Some(Value::Bool(true))),
            relative: matches!(read("mapping"), Some(Value::Str(mapping)) if mapping.as_str() == "relative"),
        }
    }
}

fn value(table: Option<&HashTable<'_, '_>>, path: &str) -> Option<Value<'static>> {
    table?
        .get_value(path)
        .ok()
        .and_then(|value| value.try_to_owned().ok().map(Value::from))
}
