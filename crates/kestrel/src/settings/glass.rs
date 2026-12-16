use zvariant::Value;

use crate::Error;
use crate::follow::{Bus, Followed, Properties, Service};
use crate::render::Material;
use crate::settings::{Palette, Settings, palette};

const SCHEMA: &str = "com.lantharos.kestrel.glass";
const POWER_PROFILES: Service = Service {
    bus: Bus::System,
    name: "net.hadess.PowerProfiles",
    path: "/net/hadess/PowerProfiles",
    interface: "net.hadess.PowerProfiles",
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct GlassChoice {
    pub(crate) window: Material,
    pub(crate) transient: Material,
    pub(crate) taskbar: Material,
    pub(crate) see_through: Material,
    pub(crate) rina_frost: f32,
    pub(crate) blurs_wallpaper: bool,
    pub(crate) wallpaper_on_power_saver: bool,
}

pub(crate) struct GlassFeeds {
    pub(crate) power_saver: Followed<bool>,
    pub(crate) palette: Followed<Palette>,
}

impl GlassFeeds {
    pub(crate) fn follow() -> Result<Self, Error> {
        Ok(Self {
            power_saver: Followed::start(POWER_PROFILES, power_saver)?,
            palette: Followed::start(palette::APPEARANCE, Palette::read)?,
        })
    }
}

fn power_saver(properties: &Properties) -> bool {
    properties
        .get("ActiveProfile")
        .and_then(|value| <&str>::try_from(value).ok())
        == Some("power-saver")
}

impl Settings {
    pub(crate) fn glass(&self) -> GlassChoice {
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let value = |key: &str| {
            let path = format!("/{}/{key}", SCHEMA.replace('.', "/"));
            table
                .as_ref()
                .and_then(|table| table.get_value(&path).ok())
                .and_then(|value| value.try_to_owned().ok().map(Value::from))
                .or_else(|| self.schemas.default(SCHEMA, key))
        };
        let material = |key: &str| match value(key) {
            Some(Value::Str(nick)) if nick == "maris" => Material::Maris,
            Some(Value::Str(nick)) if nick == "rina" => Material::Rina,
            _ => Material::Luca,
        };
        GlassChoice {
            window: material("windows"),
            transient: material("surfaces"),
            taskbar: material("taskbar"),
            see_through: material("see-through"),
            rina_frost: match value("rina-frost") {
                Some(Value::F64(frost)) => frost.clamp(0.0, 1.0) as f32,
                _ => 0.0,
            },
            blurs_wallpaper: !matches!(value("blurs"), Some(Value::Str(nick)) if nick == "everything"),
            wallpaper_on_power_saver: !matches!(
                value("wallpaper-on-power-saver"),
                Some(Value::Bool(false))
            ),
        }
    }
}
