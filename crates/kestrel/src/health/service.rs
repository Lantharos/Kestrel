use std::io;
use std::sync::Arc;
use std::thread;

use zbus::fdo::RequestNameFlags;
use zbus::{Connection, interface};

use super::Shared;

const NAME: &str = "com.lantharos.Kestrel";
const PATH: &str = "/com/lantharos/Kestrel/Health";

struct Service(Arc<Shared>);

#[interface(name = "com.lantharos.Kestrel.Health")]
impl Service {
    fn check(&self) -> (u64, bool) {
        (self.0.presentation_wait_ms(), self.0.recovering())
    }
}

pub(super) fn start(shared: Arc<Shared>) -> io::Result<()> {
    thread::Builder::new()
        .name("kestrel-health".into())
        .spawn(move || {
            if let Err(error) = zbus::block_on(serve(shared)) {
                eprintln!("kestrel: the health check can't be served: {error}");
            }
        })?;
    Ok(())
}

async fn serve(shared: Arc<Shared>) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    connection.object_server().at(PATH, Service(shared)).await?;
    connection
        .request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    std::future::pending::<()>().await;
    Ok(())
}
