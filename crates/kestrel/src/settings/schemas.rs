use std::env;
use std::path::PathBuf;

use gvdb::read::File;
use zvariant::Value;

pub(super) struct Schemas {
    files: Vec<File<'static>>,
    desktops: Vec<String>,
}

impl Schemas {
    pub(super) fn open() -> Self {
        Self {
            files: compiled()
                .filter_map(|path| File::from_file(&path).ok())
                .collect(),
            desktops: env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .split(':')
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }

    pub(super) fn default(&self, schema: &str, key: &str) -> Option<Value<'static>> {
        for file in &self.files {
            let Ok(table) = file.hash_table() else {
                continue;
            };
            let Ok(keys) = table.get_hash_table(schema) else {
                continue;
            };
            let Value::Structure(info) = keys.get_value(key).ok()? else {
                return None;
            };
            let (default, metadata) = info.fields().split_first()?;
            let value = self.desktop_override(metadata).unwrap_or(default);
            return value.try_to_owned().ok().map(Value::from);
        }
        None
    }

    fn desktop_override<'a>(&self, metadata: &'a [Value<'a>]) -> Option<&'a Value<'a>> {
        for field in metadata {
            let Value::Structure(entry) = field else {
                continue;
            };
            let [Value::U8(b'd'), Value::Dict(overrides)] = entry.fields() else {
                continue;
            };
            for desktop in &self.desktops {
                for (name, value) in overrides.iter() {
                    if let (Value::Str(name), Value::Value(value)) = (name, value)
                        && name.as_str() == desktop
                    {
                        return Some(value);
                    }
                }
            }
        }
        None
    }
}

fn compiled() -> impl Iterator<Item = PathBuf> {
    let data_dirs = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let schema_dirs: Vec<PathBuf> = env::var_os("GSETTINGS_SCHEMA_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            data_dirs
                .split(':')
                .map(|dir| PathBuf::from(dir).join("glib-2.0/schemas")),
        )
        .collect();
    schema_dirs
        .into_iter()
        .map(|dir| dir.join("gschemas.compiled"))
}
