use std::collections::HashMap;
use std::thread;

use zgvariant::serialized::Context;
use zgvariant::{Endian, Variant, to_bytes};

const SERVICE: &str = "ca.desrt.dconf";
const WRITER: &str = "/ca/desrt/dconf/Writer/user";
const INTERFACE: &str = "ca.desrt.dconf.Writer";

pub(crate) fn write_setting(path: impl Into<String>, value: Option<Variant<'static>>) {
    let path = path.into();
    let named = path.clone();
    let spawned = thread::Builder::new()
        .name("kestrel-dconf".into())
        .spawn(move || {
            if let Err(error) = zbus::block_on(change(&path, value)) {
                eprintln!("kestrel: couldn't save {path}: {error}");
            }
        });
    if let Err(error) = spawned {
        eprintln!("kestrel: couldn't save {named}: {error}");
    }
}

async fn change(path: &str, value: Option<Variant<'static>>) -> zbus::Result<()> {
    let changes = HashMap::from([(path, value)]);
    let bytes = to_bytes(Context::new(Endian::Little, 0), &changes)
        .map_err(|error| zbus::Error::Failure(error.to_string()))?;
    let connection = zbus::Connection::session().await?;
    connection
        .call_method(
            Some(SERVICE),
            WRITER,
            Some(INTERFACE),
            "Change",
            &(bytes.bytes(),),
        )
        .await?;
    Ok(())
}
