use std::collections::HashMap;
use std::thread;

use zbus::Connection;
use zgvariant::serialized::Context;
use zgvariant::{Endian, Variant, to_bytes};

use super::pen::TABLETS;

pub(crate) fn write_tablet_output(id: String, output: Option<[String; 3]>) {
    let spawned = thread::Builder::new()
        .name("kestrel-tablet-output".into())
        .spawn(move || {
            if let Err(error) = zbus::block_on(change(format!("{TABLETS}{id}/output"), output)) {
                eprintln!("kestrel: the tablet's display could not be saved: {error}");
            }
        });
    if let Err(error) = spawned {
        eprintln!("kestrel: the tablet's display could not be saved: {error}");
    }
}

async fn change(key: String, output: Option<[String; 3]>) -> zbus::Result<()> {
    let value = output.map(|output| Variant::from(output.to_vec()));
    let change = HashMap::from([(key.as_str(), value)]);
    let bytes = to_bytes(Context::new(Endian::Little, 0), &change)
        .map_err(|error| zbus::Error::Failure(error.to_string()))?;
    Connection::session()
        .await?
        .call_method(
            Some("ca.desrt.dconf"),
            "/ca/desrt/dconf/Writer/user",
            Some("ca.desrt.dconf.Writer"),
            "Change",
            &(bytes.bytes()),
        )
        .await?;
    Ok(())
}
