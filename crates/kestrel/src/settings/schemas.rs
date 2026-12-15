use std::env;
use std::path::PathBuf;

use gvdb::read::File;
use zvariant::Value;

pub(super) struct Schemas {
    file: Option<File<'static>>,
}

impl Schemas {
    pub(super) fn open() -> Self {
        Self {
            file: compiled().find_map(|path| File::from_file(&path).ok()),
        }
    }

    pub(super) fn default(&self, schema: &str, key: &str) -> Option<Value<'static>> {
        let table = self.file.as_ref()?.hash_table().ok()?;
        let keys = table.get_hash_table(schema).ok()?;
        let Value::Structure(info) = keys.get_value(key).ok()? else {
            return None;
        };
        let default = info.fields().first()?.try_to_owned().ok()?;
        Some(default.into())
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
