use kestrel_protocols::workspaces::server::kestrel_workspace_manager_v1::{
    self, KestrelWorkspaceManagerV1,
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;
use crate::wayland::unconfined;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelWorkspaceManagerV1, ()>(5, ());
}

impl GlobalDispatch<KestrelWorkspaceManagerV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }

    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelWorkspaceManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        state.tell_board(&manager);
        let workspaces = &mut state.workspaces;
        manager.workspaces(
            workspaces.ids.len() as u32,
            workspaces.active_index() as u32,
        );
        workspaces.managers.push(manager);
    }
}

impl Dispatch<KestrelWorkspaceManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelWorkspaceManagerV1,
        request: kestrel_workspace_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if state.lock.locked {
            return;
        }
        use kestrel_workspace_manager_v1::Request;
        match request {
            Request::ManageNotes => state.boards.notes.manage(manager),
            Request::PlaceNote { surface, id } => {
                use wayland_server::Resource;
                state.place_note(manager, surface.id(), id);
            }
            kestrel_workspace_manager_v1::Request::TrackBoard { progress } => {
                state.track_board(progress, Some(manager.clone()))
            }
            kestrel_workspace_manager_v1::Request::SetBoard { shown } => {
                state.set_board(shown != 0)
            }
            kestrel_workspace_manager_v1::Request::EnterWindow { identifier } => {
                state.enter_identifier(&identifier)
            }
            kestrel_workspace_manager_v1::Request::Activate { index } => {
                state.switch_workspace(index as usize, false);
            }
            kestrel_workspace_manager_v1::Request::Step { steps } => state.step_workspace(steps),
            kestrel_workspace_manager_v1::Request::Slide { position } => {
                state.slide_to(position as f32);
            }
            kestrel_workspace_manager_v1::Request::Settle { index, velocity } => {
                state.settle_slide(index as usize, velocity as f32);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, manager: &KestrelWorkspaceManagerV1, _: &()) {
        state.boards.notes.disconnect(manager);
        state.stop_tracking_board(manager);
        state.workspaces.managers.retain(|known| known != manager);
    }
}
