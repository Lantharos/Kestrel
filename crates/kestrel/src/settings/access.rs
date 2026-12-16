use zvariant::Value;

use crate::settings::Settings;

const INTERFACE: &str = "org.gnome.desktop.interface";
const KESTREL: &str = "com.lantharos.kestrel";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Access {
    pub(crate) locate_pointer: bool,
    pub(crate) shake_pointer: bool,
    pub(crate) animations: bool,
}

impl Settings {
    pub(crate) fn access(&self) -> Access {
        let file = gvdb::read::File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let flag = |schema: &str, key: &str, fallback: bool| {
            let path = format!("/{}/{key}", schema.replace('.', "/"));
            let value = table
                .as_ref()
                .and_then(|table| table.get_value(&path).ok())
                .and_then(|value| value.try_to_owned().ok().map(Value::from))
                .or_else(|| self.schemas.default(schema, key));
            match value {
                Some(Value::Bool(flag)) => flag,
                _ => fallback,
            }
        };
        Access {
            locate_pointer: flag(INTERFACE, "locate-pointer", false),
            shake_pointer: flag(KESTREL, "shake-to-find-pointer", true),
            animations: flag(INTERFACE, "enable-animations", true),
        }
    }
}
