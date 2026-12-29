use wayland_server::backend::ObjectId;

use crate::backend::cursor::KnownPictures;
use crate::loading::Loading;
use crate::seat::Cursor;
use crate::state::State;
use crate::timer::monotonic;
use crate::xwayland::CURSORS;

#[derive(Default)]
pub(crate) struct Cursors {
    pub(crate) given: Option<Given>,
    theme: String,
    known: KnownPictures,
    loading: Option<Loading<KnownPictures>>,
}

pub(crate) struct Given {
    pub(crate) surface: ObjectId,
    pub(crate) hotspot: (i32, i32),
    pub(crate) base_offset: (i32, i32),
}

impl State {
    pub(crate) fn learn_x11_cursors(&mut self) {
        let theme = self.settings.desktop().cursor_theme;
        let cursors = &mut self.xwayland.cursors;
        if cursors.theme == theme {
            return;
        }
        cursors.theme.clone_from(&theme);
        let loading = Loading::start("kestrel-x11-cursors", move || {
            KnownPictures::of_theme(&theme)
        })
        .and_then(|loading| {
            self.poller.watch(&loading.ready, CURSORS)?;
            Ok(loading)
        });
        match loading {
            Ok(loading) => cursors.loading = Some(loading),
            Err(error) => eprintln!("kestrel: X11 cursors keep their own size: {error}"),
        }
    }

    pub(crate) fn x11_cursors_learned(&mut self) {
        let cursors = &mut self.xwayland.cursors;
        if let Some(loading) = cursors.loading.take() {
            cursors.known.learn(loading.finish());
            self.show_x11_cursor();
        }
    }

    pub(crate) fn show_x11_cursor(&mut self) {
        let cursors = &self.xwayland.cursors;
        let (Some(given), Some(focus)) = (&cursors.given, &self.seat.pointer_focus) else {
            return;
        };
        if !focus.same_client_as(&given.surface) {
            return;
        }
        let density = self.surface_x11_scale(focus);
        let Some(surface) = self.surfaces.get_mut(&given.surface) else {
            return;
        };
        surface.upscaled = density != self.xwayland.scale;
        surface.scale = density;
        let cursor = match cursors.known.shape_on(surface) {
            Some(shape) => {
                let now = monotonic();
                for callback in surface.callbacks.drain(..) {
                    callback.done(now.as_millis() as u32);
                }
                Cursor::Shape(shape)
            }
            None => Cursor::Surface {
                surface: given.surface.clone(),
                hotspot: (given.hotspot.0 / density, given.hotspot.1 / density),
                base_offset: given.base_offset,
            },
        };
        self.set_cursor(cursor);
    }
}
