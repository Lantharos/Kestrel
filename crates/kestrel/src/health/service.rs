use std::io;
use std::sync::Arc;
use std::thread;

use zbus::fdo::RequestNameFlags;
use zbus::{Connection, interface};

use super::Shared;

const NAME: &str = "com.lantharos.Kestrel";
const PATH: &str = "/com/lantharos/Kestrel/Health";

struct Service(Arc<Shared>);

#[cfg_attr(test, luft_dbus_macros::introspect)]
#[interface(name = "com.lantharos.Kestrel.Health")]
impl Service {
    fn check(&self) -> (u64, bool) {
        (self.0.presentation_wait_ms(), self.0.recovering())
    }
}

pub(super) fn start(
    shared: Arc<Shared>,
    strikes: crate::seat::Strikes,
    peer: std::os::unix::net::UnixDatagram,
) -> io::Result<()> {
    thread::Builder::new()
        .name("kestrel-health".into())
        .spawn(move || {
            if let Err(error) = zbus::block_on(serve(shared, strikes, peer)) {
                eprintln!("kestrel: the health check can't be served: {error}");
            }
        })?;
    Ok(())
}

async fn serve(
    shared: Arc<Shared>,
    strikes: crate::seat::Strikes,
    peer: std::os::unix::net::UnixDatagram,
) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    super::idle::serve(&connection, shared.activity.clone()).await?;
    super::windows::serve(&connection, shared.windows.clone()).await?;
    connection.object_server().at(PATH, Service(shared)).await?;
    connection
        .request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    let (sounds, graphics) = futures_lite::future::zip(
        strikes.follow(&connection),
        crate::visuals::follow(&connection, peer),
    )
    .await;
    if let Err(error) = graphics {
        eprintln!("kestrel: graphics: {error}");
    }
    if let Err(error) = sounds {
        eprintln!("kestrel: input sounds: {error}");
    }
    std::future::pending::<()>().await;
    Ok(())
}
