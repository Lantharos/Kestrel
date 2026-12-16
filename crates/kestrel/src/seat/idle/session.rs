use crate::Error;
use crate::follow::{Bus, Followed, Properties, Service};

const MANAGER: Service = Service {
    bus: Bus::Session,
    name: "org.gnome.SessionManager",
    path: "/org/gnome/SessionManager",
    interface: "org.gnome.SessionManager",
};
const INHIBITED_ACTIONS: &str = "InhibitedActions";
const INHIBIT_IDLE: u32 = 8;

pub(super) fn follow() -> Result<Followed<bool>, Error> {
    Followed::start(MANAGER, idle_inhibited)
}

fn idle_inhibited(properties: &Properties) -> bool {
    properties
        .get(INHIBITED_ACTIONS)
        .and_then(|value| u32::try_from(value).ok())
        .is_some_and(|flags| flags & INHIBIT_IDLE != 0)
}
