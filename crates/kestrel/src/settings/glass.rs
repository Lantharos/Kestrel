use zvariant::Value;

use crate::render::Material;
use crate::settings::Settings;

const SCHEMA: &str = "com.lantharos.kestrel.glass";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct GlassChoice {
    pub(crate) window: Material,
    pub(crate) transient: Material,
    pub(crate) taskbar: Material,
    pub(crate) rina_frost: f32,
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
            rina_frost: match value("rina-frost") {
                Some(Value::F64(frost)) => frost.clamp(0.0, 1.0) as f32,
                _ => 0.0,
            },
        }
    }
}
