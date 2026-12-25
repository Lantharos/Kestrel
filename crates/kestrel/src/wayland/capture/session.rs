use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::capture::{Frame, Kind, Phase, Source};
use crate::rect::Rect;
use crate::state::State;
use crate::trust::Permitted;
use crate::wayland::capture::{may_capture, recorder, records_windows};

impl GlobalDispatch<ExtImageCopyCaptureManagerV1, Permitted> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        _: &Permitted,
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, permitted: &Permitted) -> bool {
        records_windows(&client, permitted)
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_image_copy_capture_manager_v1::Request::CreateSession {
                session,
                source,
                options,
            } => {
                let session = data_init.init(session, ());
                let paints_cursor = matches!(options, WEnum::Value(options) if options.contains(Options::PaintCursors));
                match source.data::<Option<Source>>().cloned().flatten() {
                    Some(source) if may_capture(client) => {
                        state.start_capture(session, source, Kind::Picture, paints_cursor, None);
                    }
                    Some(source @ Source::Window(_))
                        if records_windows(client, &state.permitted) =>
                    {
                        let recorder = recorder(client);
                        state.start_capture(
                            session,
                            source,
                            Kind::Picture,
                            paints_cursor,
                            recorder,
                        );
                    }
                    _ => session.stopped(),
                }
            }
            ext_image_copy_capture_manager_v1::Request::CreatePointerCursorSession {
                session,
                source,
                ..
            } => {
                let session = data_init.init(session, ());
                if let Some(source) = source.data::<Option<Source>>().cloned().flatten()
                    && may_capture(client)
                {
                    state.start_pointer(session, source);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let ext_image_copy_capture_session_v1::Request::CreateFrame { frame } = request else {
            return;
        };
        let frame = data_init.init(frame, ());
        let Some(session) = state.captures.session_mut(resource) else {
            frame.failed(ext_image_copy_capture_frame_v1::FailureReason::Stopped);
            return;
        };
        if session.frame.is_some() {
            resource.post_error(
                ext_image_copy_capture_session_v1::Error::DuplicateFrame,
                "the session already has a frame",
            );
            return;
        }
        session.frame = Some(Frame {
            resource: frame,
            buffer: None,
            outdated: Default::default(),
            phase: Phase::Attaching,
            damage: Vec::new(),
            readback: None,
            taken: Default::default(),
        });
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ExtImageCopyCaptureSessionV1, _: &()) {
        state.end_capture(resource);
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let frame = state
            .captures
            .sessions
            .iter_mut()
            .filter_map(|session| session.frame.as_mut())
            .find(|frame| frame.resource == *resource);
        match request {
            ext_image_copy_capture_frame_v1::Request::AttachBuffer { buffer } => {
                if let Some(frame) = frame {
                    if frame.phase != Phase::Attaching {
                        resource.post_error(
                            ext_image_copy_capture_frame_v1::Error::AlreadyCaptured,
                            "the frame was already captured",
                        );
                        return;
                    }
                    frame.buffer = Some(buffer);
                }
            }
            ext_image_copy_capture_frame_v1::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    resource.post_error(
                        ext_image_copy_capture_frame_v1::Error::InvalidBufferDamage,
                        "damage must lie in the buffer",
                    );
                    return;
                }
                if let Some(frame) = frame {
                    frame.outdated.add(Rect {
                        x0: x,
                        y0: y,
                        x1: x.saturating_add(width),
                        y1: y.saturating_add(height),
                    });
                }
            }
            ext_image_copy_capture_frame_v1::Request::Capture => {
                let Some(frame) = frame else {
                    resource.failed(ext_image_copy_capture_frame_v1::FailureReason::Stopped);
                    return;
                };
                if frame.phase != Phase::Attaching {
                    resource.post_error(
                        ext_image_copy_capture_frame_v1::Error::AlreadyCaptured,
                        "the frame was already captured",
                    );
                    return;
                }
                if frame.buffer.is_none() {
                    resource.post_error(
                        ext_image_copy_capture_frame_v1::Error::NoBuffer,
                        "no buffer was attached",
                    );
                    return;
                }
                state.capture_frame(resource);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ExtImageCopyCaptureFrameV1, _: &()) {
        for session in &mut state.captures.sessions {
            if let Some(frame) = session.frame.take_if(|frame| frame.resource == *resource) {
                session.damage.extend(frame.damage);
            }
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_cursor_session_v1::Request::GetCaptureSession { session } =
            request
        {
            let session = data_init.init(session, ());
            state.pointer_image(resource, session);
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        resource: &ExtImageCopyCaptureCursorSessionV1,
        _: &(),
    ) {
        state.end_pointer(resource);
    }
}
