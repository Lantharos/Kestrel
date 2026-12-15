use kestrel_protocols::window_overlap::server::{
    kestrel_window_overlap_manager_v1::{self, KestrelWindowOverlapManagerV1},
    kestrel_window_overlap_v1::{self, KestrelWindowOverlapV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::rect::Rect;
use crate::state::State;
use crate::wayland::unconfined;

pub(crate) struct OverlapWatch {
    resource: KestrelWindowOverlapV1,
    output: Option<u32>,
    area: Option<Rect>,
    sent: Option<Vec<Rect>>,
}

impl State {
    pub(crate) fn update_overlaps(&mut self) {
        for index in 0..self.overlaps.len() {
            self.answer_overlap(index);
        }
    }

    fn answer_overlap(&mut self, index: usize) {
        let Some(windows) = self.windows_over(&self.overlaps[index]) else {
            return;
        };
        let watch = &mut self.overlaps[index];
        if watch.sent.as_ref() == Some(&windows) {
            return;
        }
        for part in &windows {
            watch
                .resource
                .window(part.x0, part.y0, part.width(), part.height());
        }
        watch.resource.done();
        watch.sent = Some(windows);
    }

    fn windows_over(&self, watch: &OverlapWatch) -> Option<Vec<Rect>> {
        let area = watch.area?;
        let origin = self
            .outputs
            .iter()
            .find(|output| Some(output.key()) == watch.output)?
            .origin;
        let area = area.translate(origin.0, origin.1);
        Some(
            self.windows
                .stack
                .iter()
                .filter(|window| window.visible())
                .filter_map(|window| {
                    let frame = window.outer(self.windows.frame(window, &self.surfaces)?);
                    let part = frame.intersect(area);
                    (!part.is_empty()).then(|| part.translate(-origin.0, -origin.1))
                })
                .collect(),
        )
    }
}

impl GlobalDispatch<KestrelWindowOverlapManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelWindowOverlapManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelWindowOverlapManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelWindowOverlapManagerV1,
        request: kestrel_window_overlap_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_window_overlap_manager_v1::Request::GetOverlap { id, output } = request {
            state.overlaps.push(OverlapWatch {
                resource: data_init.init(id, ()),
                output: output.data::<u32>().copied(),
                area: None,
                sent: None,
            });
        }
    }
}

impl Dispatch<KestrelWindowOverlapV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &KestrelWindowOverlapV1,
        request: kestrel_window_overlap_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_window_overlap_v1::Request::SetArea {
            x,
            y,
            width,
            height,
        } = request
            && let Some(index) = state
                .overlaps
                .iter()
                .position(|watch| watch.resource == *resource)
        {
            let watch = &mut state.overlaps[index];
            watch.area = Some(Rect::new(x, y, width.max(0), height.max(0)));
            watch.sent = None;
            state.answer_overlap(index);
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelWindowOverlapV1, _: &()) {
        state.overlaps.retain(|watch| watch.resource != *resource);
    }
}
