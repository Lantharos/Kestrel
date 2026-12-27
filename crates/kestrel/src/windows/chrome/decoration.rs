use kestrel_protocols::decoration::server::kestrel_decoration_v1::{self, KestrelDecorationV1};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Window, Windows};

const TITLEBAR: i32 = 30;

pub(crate) struct Bar {
    pub(crate) surface: ObjectId,
    pub(crate) resource: KestrelDecorationV1,
    pub(crate) sent: Option<(u32, u32, kestrel_decoration_v1::State)>,
}

pub(in crate::windows) fn with_bar(frame: Rect, bar: i32) -> Rect {
    Rect {
        y0: frame.y0 - bar,
        ..frame
    }
}

pub(in crate::windows) fn without_bar(outer: Rect, bar: i32) -> Rect {
    with_bar(outer, -bar)
}

impl Window {
    pub(crate) fn bar_height(&self) -> i32 {
        if self.fullscreen {
            0
        } else {
            self.framed_bar_height()
        }
    }

    pub(in crate::windows) fn framed_bar_height(&self) -> i32 {
        if self.decorated { TITLEBAR } else { 0 }
    }

    pub(crate) fn outer(&self, frame: Rect) -> Rect {
        with_bar(frame, self.bar_height())
    }

    fn bar_state(&self) -> kestrel_decoration_v1::State {
        let mut flags = kestrel_decoration_v1::State::empty();
        flags.set(kestrel_decoration_v1::State::Activated, self.activated);
        flags.set(kestrel_decoration_v1::State::Maximized, self.maximized);
        flags
    }
}

impl Windows {
    pub(crate) fn window_of_bar(&self, surface: &ObjectId) -> Option<&Window> {
        self.stack.iter().find(|window| {
            window
                .bar
                .as_ref()
                .is_some_and(|bar| bar.surface == *surface)
        })
    }
}

impl State {
    pub(crate) fn titlebar_edge(
        &self,
        window: &Window,
        bar_width: i32,
    ) -> Option<crate::render::TitlebarEdge> {
        let surface = self.surfaces.get(&window.surface)?;
        let content = surface
            .content
            .filter(|content| self.renderer.textures.is_plain(content.texture))?;
        let (width, height) = surface.size()?;
        let offset = window.geometry.map_or((0, 0), |rect| (rect.x0, rect.y0));
        let [x, y, w, h] = surface.source();
        let u = x + w * offset.0 as f32 / width as f32;
        let v = y + h * offset.1 as f32 / height as f32 + 0.5 / content.buffer_size.1 as f32;
        Some(crate::render::TitlebarEdge {
            texture: content.texture,
            tone: self.tones.shown(&window.surface)?,
            uv: [u, v, w * bar_width as f32 / width as f32],
            row: offset.1,
        })
    }

    pub(crate) fn configure_bar(&mut self, id: &ObjectId) {
        let surface_width = self
            .surfaces
            .get(id)
            .and_then(|surface| surface.size())
            .map(|size| size.0);
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let Some(bar) = &window.bar else {
            return;
        };
        let width = window
            .geometry
            .map(|geometry| geometry.width())
            .or(surface_width)
            .unwrap_or(window.size.0)
            .max(0) as u32;
        let wanted = (width, window.bar_height() as u32, window.bar_state());
        if bar.sent == Some(wanted) {
            return;
        }
        let serial = self.next_serial();
        let window = self.windows.window_mut(id).expect("found above");
        let bar = window.bar.as_mut().expect("found above");
        bar.resource.configure(serial, wanted.0, wanted.1, wanted.2);
        bar.sent = Some(wanted);
    }

    pub(crate) fn show_window_menu(&self, id: &ObjectId, (x, y): (i32, i32)) {
        let Some(window) = self.windows.window(id).filter(|window| window.mapped) else {
            return;
        };
        let Some(bar) = window
            .bar
            .as_ref()
            .filter(|bar| bar.resource.version() >= 2)
        else {
            return;
        };
        let (left, top) = window
            .geometry
            .map_or((0, 0), |geometry| (geometry.x0, geometry.y0));
        bar.resource
            .show_menu(x - left, y - top + window.bar_height());
    }

    pub(crate) fn set_decorated(&mut self, id: &ObjectId, decorated: bool) {
        let Some(usable) = self
            .windows
            .window(id)
            .map(|window| self.window_rects(window).1)
        else {
            return;
        };
        let window = self.windows.window_mut(id).expect("checked above");
        if window.decorated == decorated {
            return;
        }
        let before = window.bar_height();
        window.decorated = decorated;
        let shift = window.bar_height() - before;
        if window.mapped {
            window.position.1 += shift;
        }
        if window.maximized {
            window.size.1 = usable.height() - window.bar_height();
        }
        if window.configured {
            self.configure_window(id);
        }
        self.window_state_changed(id);
        self.damaged = true;
    }

    pub(crate) fn forget_bar(&mut self, surface: &ObjectId) {
        for window in &mut self.windows.stack {
            if window
                .bar
                .as_ref()
                .is_some_and(|bar| bar.surface == *surface)
            {
                window.bar = None;
                self.damaged = true;
            }
        }
    }
}
