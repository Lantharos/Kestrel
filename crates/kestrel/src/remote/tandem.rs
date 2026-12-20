use crate::state::State;
use std::thread;

const INTERFACE: &str = "com.lantharos.Roof.Tandem";
const PATH: &str = "/com/lantharos/Roof/Tandem";

async fn disable() -> zbus::Result<()> {
    zbus::Connection::session()
        .await?
        .call_method(
            Some(INTERFACE),
            PATH,
            Some(INTERFACE),
            "SetEnabled",
            &(false,),
        )
        .await?;
    Ok(())
}

impl State {
    pub(crate) fn stop_tandem(&mut self) {
        let sessions: Vec<_> = self
            .remote
            .sessions
            .iter()
            .filter(|session| session.confined)
            .map(|session| session.resource.clone())
            .collect();
        for session in sessions {
            self.end_remote(&session);
        }
        let started = thread::Builder::new()
            .name("kestrel-stop-tandem".into())
            .spawn(|| {
                if let Err(error) = zbus::block_on(disable()) {
                    eprintln!("kestrel: could not turn off Tandem: {error}");
                }
            });
        if let Err(error) = started {
            eprintln!("kestrel: could not start Tandem shutdown: {error}");
        }
    }
}
