use std::sync::Mutex;

use wayland_server::Resource;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_data_source::WlDataSource;

use crate::seat::Selection;
use crate::seat::drag::ACTIONS_SINCE;
use crate::state::State;
use crate::wayland::seat::SourceData;

#[derive(Clone)]
pub(crate) enum DragSource {
    Client(WlDataSource),
    X11(Vec<String>, DndAction),
}

impl DragSource {
    pub(crate) fn offer(&self) -> Selection {
        match self {
            Self::Client(source) => Selection::Client(source.clone()),
            Self::X11(mime_types, _) => Selection::X11Drag(mime_types.clone()),
        }
    }

    pub(crate) fn actions(&self) -> DndAction {
        match self {
            Self::Client(source) => {
                source
                    .data::<Mutex<SourceData>>()
                    .map_or(DndAction::empty(), |data| {
                        data.lock()
                            .expect("source locks are never poisoned")
                            .actions
                    })
            }
            Self::X11(_, actions) => *actions,
        }
    }

    fn client(&self) -> Option<&WlDataSource> {
        match self {
            Self::Client(source) => Some(source),
            Self::X11(..) => None,
        }
    }

    fn client_with_actions(&self) -> Option<&WlDataSource> {
        self.client()
            .filter(|source| source.version() >= ACTIONS_SINCE)
    }

    pub(crate) fn target(&self, mime_type: Option<String>) {
        if let Some(source) = self.client() {
            source.target(mime_type);
        }
    }

    pub(crate) fn action(&self, action: DndAction) {
        if let Some(source) = self.client_with_actions() {
            source.action(action);
        }
    }

    pub(super) fn dropped(&self) {
        if let Some(source) = self.client_with_actions() {
            source.dnd_drop_performed();
        }
    }

    pub(crate) fn finished(&self) {
        if let Some(source) = self.client_with_actions() {
            source.dnd_finished();
        }
    }

    pub(crate) fn cancelled(&self) {
        if let Some(source) = self.client() {
            source.cancelled();
        }
    }
}

impl State {
    pub(crate) fn dragging_from_x11(&self) -> bool {
        self.seat
            .drag
            .as_ref()
            .is_some_and(|drag| !drag.dropped && matches!(drag.source, Some(DragSource::X11(..))))
    }
}
