use kestrel_protocols::window_recordings::server::{
    kestrel_window_recording_v1::KestrelWindowRecordingV1,
    kestrel_window_recordings_v1::KestrelWindowRecordingsV1,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::capture::Session;
use crate::state::State;

pub(crate) struct Recording {
    app_id: String,
    told: Vec<KestrelWindowRecordingV1>,
}

impl Recording {
    pub(crate) fn new(app_id: String) -> Self {
        Self {
            app_id,
            told: Vec::new(),
        }
    }

    pub(super) fn end(session: &mut Session) {
        for told in session
            .recording
            .take()
            .into_iter()
            .flat_map(|recording| recording.told)
        {
            if told.is_alive() {
                told.ended();
            }
        }
    }
}

impl State {
    pub(super) fn announce_recording(&mut self, session: &mut Session) {
        self.captures.watchers.retain(Resource::is_alive);
        let resource = session.resource.id();
        if let Some(recording) = &mut session.recording {
            for watcher in &self.captures.watchers {
                recording.tell(&self.display, watcher, resource.clone());
            }
        }
    }

    pub(crate) fn watch_recordings(&mut self, watcher: KestrelWindowRecordingsV1) {
        self.captures.watchers.retain(Resource::is_alive);
        for session in &mut self.captures.sessions {
            let resource = session.resource.id();
            if let Some(recording) = &mut session.recording {
                recording.tell(&self.display, &watcher, resource);
            }
        }
        self.captures.watchers.push(watcher);
    }

    pub(crate) fn stop_recording(&mut self, session: &ObjectId) {
        if let Some(session) = self
            .captures
            .sessions
            .iter_mut()
            .find(|candidate| candidate.resource.id() == *session)
        {
            self.cursor_moved |= session.stop();
        }
    }
}

impl Recording {
    fn tell(
        &mut self,
        display: &wayland_server::DisplayHandle,
        watcher: &KestrelWindowRecordingsV1,
        session: ObjectId,
    ) {
        let Some(client) = watcher.client() else {
            return;
        };
        let Ok(told) = client.create_resource::<KestrelWindowRecordingV1, ObjectId, State>(
            display,
            watcher.version(),
            session,
        ) else {
            return;
        };
        watcher.recording(&told, self.app_id.clone());
        self.told.push(told);
    }
}
