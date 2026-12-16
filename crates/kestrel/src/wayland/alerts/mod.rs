mod apps;
mod bell;
mod shell;

use kestrel_protocols::alert::server::kestrel_alert_manager_v1::KestrelAlertManagerV1;
use kestrel_protocols::alert::server::kestrel_alert_v1::KestrelAlertV1;
use kestrel_protocols::alert_shell::server::kestrel_alert_sheet_manager_v1::KestrelAlertSheetManagerV1;
use kestrel_protocols::alert_shell::server::kestrel_alert_shell_v1::KestrelAlertShellV1;
use kestrel_protocols::alert_shell::server::kestrel_shell_alert_v1::KestrelShellAlertV1;
use wayland_protocols::xdg::system_bell::v1::server::xdg_system_bell_v1::XdgSystemBellV1;
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{DisplayHandle, Resource};

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<crate::state::State, KestrelAlertManagerV1, ()>(1, ());
    display.create_global::<crate::state::State, KestrelAlertShellV1, ()>(1, ());
    display.create_global::<crate::state::State, KestrelAlertSheetManagerV1, ()>(1, ());
    display.create_global::<crate::state::State, XdgSystemBellV1, ()>(1, ());
}

#[derive(Clone, PartialEq)]
enum Owner {
    Window(ObjectId),
    Client(ClientId),
}

enum Stage {
    Describing,
    Waiting(Owner),
    Presented(Owner, KestrelShellAlertV1),
    Settled,
}

struct Alert {
    resource: KestrelAlertV1,
    parent: Option<ObjectId>,
    title: String,
    message: String,
    buttons: Vec<(String, u32)>,
    field: Option<(String, String)>,
    details: Option<String>,
    titlebar_height: i32,
    stage: Stage,
}

impl Alert {
    fn owner(&self) -> Option<&Owner> {
        match &self.stage {
            Stage::Waiting(owner) | Stage::Presented(owner, _) => Some(owner),
            Stage::Describing | Stage::Settled => None,
        }
    }

    fn presented(&self) -> Option<&KestrelShellAlertV1> {
        match &self.stage {
            Stage::Presented(_, shell) => Some(shell),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Alerts {
    shells: Vec<KestrelAlertShellV1>,
    alerts: Vec<Alert>,
}

impl Alerts {
    fn get_mut(&mut self, resource: &ObjectId) -> Option<&mut Alert> {
        self.alerts
            .iter_mut()
            .find(|alert| alert.resource.id() == *resource)
    }
}
