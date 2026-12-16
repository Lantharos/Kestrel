use std::collections::HashMap;
use std::thread;

use zgvariant::serialized::Context;
use zgvariant::{Endian, Variant, to_bytes};

const SERVICE: &str = "ca.desrt.dconf";
const WRITER: &str = "/ca/desrt/dconf/Writer/user";
const INTERFACE: &str = "ca.desrt.dconf.Writer";

pub(crate) fn write_flag(path: &'static str, value: bool) {
    let spawned = thread::Builder::new()
        .name("kestrel-dconf".into())
        .spawn(move || {
            if let Err(error) = zbus::block_on(change(path, value)) {
                eprintln!("kestrel: couldn't save {path}: {error}");
            }
        });
    if let Err(error) = spawned {
        eprintln!("kestrel: couldn't save {path}: {error}");
    }
}

async fn change(path: &str, value: bool) -> zbus::Result<()> {
    let changes = HashMap::from([(path, Some(Variant::from(value)))]);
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
