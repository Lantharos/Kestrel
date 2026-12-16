use zvariant::Value;

use crate::settings::Settings;

const SCHEMA: &str = "com.lantharos.kestrel";
const DEFAULT_OPACITY: f32 = 0.7;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SeeThrough {
    pub(crate) apps: Vec<String>,
    pub(crate) opacity: f32,
    pub(crate) keep_text: bool,
}

impl SeeThrough {
    pub(crate) fn chosen(&self, app_id: &str) -> bool {
        self.apps
            .iter()
            .any(|app| app.strip_suffix(".desktop") == Some(app_id))
    }
}

impl Settings {
    pub(crate) fn see_through(&self) -> SeeThrough {
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let path = |key: &str| format!("/{}/{key}", SCHEMA.replace('.', "/"));
        let value = |key: &str| {
            table
                .as_ref()
                .and_then(|table| table.get_value(&path(key)).ok())
                .and_then(|value| value.try_to_owned().ok().map(Value::from))
                .or_else(|| self.schemas.default(SCHEMA, key))
        };
        SeeThrough {
            apps: table
                .as_ref()
                .and_then(|table| table.get::<Vec<String>>(&path("see-through-apps")).ok())
                .unwrap_or_default(),
            opacity: match value("see-through-opacity") {
                Some(Value::F64(opacity)) => (opacity as f32).clamp(0.2, 0.95),
                _ => DEFAULT_OPACITY,
            },
            keep_text: !matches!(value("see-through-keep-text"), Some(Value::Bool(false))),
        }
    }
}
