use zgvariant::Variant;

use crate::settings::Settings;

const SCHEMA: &str = "com.lantharos.luft";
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
        let value = |key: &str| self.value(SCHEMA, key);
        SeeThrough {
            apps: self
                .string_list(SCHEMA, "see-through-apps")
                .unwrap_or_default(),
            opacity: match value("see-through-opacity") {
                Some(Variant::F64(opacity)) => (opacity as f32).clamp(0.2, 0.95),
                _ => DEFAULT_OPACITY,
            },
            keep_text: !matches!(value("see-through-keep-text"), Some(Variant::Bool(false))),
        }
    }
}
