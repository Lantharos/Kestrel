use zgvariant::Variant;

use crate::Error;
use crate::follow::{Bus, Followed, Properties, Service};
use crate::render::Material;
use crate::settings::{Palette, Settings, palette};

const SCHEMA: &str = "com.lantharos.luft.glass";
const POWER_PROFILES: Service = Service {
    bus: Bus::System,
    name: "net.hadess.PowerProfiles",
    path: "/net/hadess/PowerProfiles",
    interface: "net.hadess.PowerProfiles",
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct GlassChoice {
    pub(crate) material: Material,
    pub(crate) rina_frost: f32,
    pub(crate) window_frost: f32,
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
        let value = |key: &str| self.value(SCHEMA, key);
        let frost = |key: &str| match value(key) {
            Some(Variant::F64(frost)) => frost.clamp(0.0, 1.0) as f32,
            _ => 0.0,
        };
        GlassChoice {
            material: match value("material") {
                Some(Variant::Str(nick)) if nick == "maris" => Material::Maris,
                Some(Variant::Str(nick)) if nick == "rina" => Material::Rina,
                _ => Material::Luca,
            },
            rina_frost: frost("rina-frost"),
            window_frost: frost("rina-window-frost"),
            blurs_wallpaper: !matches!(value("blurs"), Some(Variant::Str(nick)) if nick == "everything"),
            wallpaper_on_power_saver: !matches!(
                value("wallpaper-on-power-saver"),
                Some(Variant::Bool(false))
            ),
        }
    }
}
