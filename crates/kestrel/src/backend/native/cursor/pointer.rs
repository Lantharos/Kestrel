use std::collections::HashMap;

use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::backend::cursor::{CursorPainter, Picture, surface_picture};
use crate::backend::native::drm::Drm;
use crate::output::{Output, map_point, oriented};
use crate::seat::DEFAULT_SHAPE;
use crate::state::{CursorRequest, State};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Image {
    Shape(u32),
    Surface(u64),
}

#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    image: Image,
    frame: usize,
    scale_120: u32,
    transform: Transform,
    serial: u32,
}

pub(crate) struct Pointer {
    painter: CursorPainter,
    image: Option<Image>,
    generation: u64,
    drawn: HashMap<u32, Drawn>,
}

impl Pointer {
    pub(crate) fn new() -> Self {
        Self {
            painter: CursorPainter::default(),
            image: Some(Image::Shape(DEFAULT_SHAPE)),
            generation: 0,
            drawn: HashMap::new(),
        }
    }

    pub(crate) fn forget(&mut self) {
        self.drawn.clear();
    }

    pub(crate) fn take(&mut self, requests: Vec<CursorRequest>) {
        for request in requests {
            self.image = match request {
                CursorRequest::CursorShape(shape) => Some(Image::Shape(shape)),
                CursorRequest::HideCursor => None,
                CursorRequest::Surface => {
                    self.generation += 1;
                    Some(Image::Surface(self.generation))
                }
            };
        }
    }

    pub(crate) fn update(
        &mut self,
        drm: &mut Drm,
        state: &mut State,
        moved: bool,
    ) -> Result<(), Error> {
        let Some((x, y)) = state.plane_cursor_position().filter(|_| {
            !state.pointer_scaled()
                && !state.color.toned()
                && drm.heads().iter().all(|head| head.cursor.is_some())
        }) else {
            show_on_plane(state, false);
            drm.log
                .note("pointer", || "drawn into the picture".to_owned());
            return self.paint(drm, state, moved);
        };
        if self.painter.stop(state)? {
            self.drawn.clear();
        }
        let mut on_plane = false;
        let mut seen_on = None;
        let heads: Vec<(u32, (u32, u32))> = drm
            .heads()
            .iter()
            .filter_map(|head| Some((head.info.key, head.cursor.as_ref()?.size())))
            .collect();
        for (key, fits) in heads {
            let Some(output) = state.output(key) else {
                continue;
            };
            let inside = output.rect().contains(x, y);
            let (scale, scale_120) = (output.scale, output.scale_120());
            let transform = output.transform;
            let fits = oriented(transform, fits);
            let position = plane_position(output, (x, y));
            let wanted = self.image.filter(|_| inside).map(|image| Drawn {
                image,
                frame: match image {
                    Image::Shape(shape) => state.cursor_frame(shape, scale, fits),
                    Image::Surface(_) => 0,
                },
                scale_120,
                transform,
                serial: state.cursor_theme.serial(),
            });
            let mut picture = None;
            if let Some(wanted) = wanted
                && self.drawn.get(&key) != Some(&wanted)
            {
                picture = self
                    .picture(state, wanted, scale, fits)
                    .map(|picture| picture.turned(transform));
                match picture {
                    Some(_) => self.drawn.insert(key, wanted),
                    None => self.drawn.remove(&key),
                };
            }
            let shown = wanted.is_some() && self.drawn.get(&key) == wanted.as_ref();
            on_plane |= shown && matches!(self.image, Some(Image::Surface(_)));
            let position = shown.then_some(position);
            if let Some(position) = position {
                seen_on = Some((key, position));
            }
            drm.set_cursor(key, picture.as_ref(), position)?;
        }
        show_on_plane(state, on_plane);
        let image = self.image;
        drm.log
            .note_with("pointer", || describe(state, image, seen_on));
        Ok(())
    }

    fn picture(
        &mut self,
        state: &mut State,
        wanted: Drawn,
        scale: f64,
        fits: (u32, u32),
    ) -> Option<Picture> {
        match wanted.image {
            Image::Shape(shape) => state.cursor_theme.picture(shape, scale, fits, wanted.frame),
            Image::Surface(_) => surface_picture(state, scale, fits),
        }
    }

    fn paint(&mut self, drm: &mut Drm, state: &mut State, moved: bool) -> Result<(), Error> {
        if !self.painter.painting() {
            let keys: Vec<u32> = drm.heads().iter().map(|head| head.info.key).collect();
            for key in keys {
                drm.set_cursor(key, None, None)?;
            }
            self.drawn.clear();
        }
        let shape = match self.image {
            Some(Image::Shape(shape)) => Some(shape),
            _ => None,
        };
        self.painter.paint(state, shape, moved)
    }
}

fn plane_position(output: &Output, (x, y): (f64, f64)) -> (i32, i32) {
    let canvas = oriented(output.transform, output.info.mode);
    let (x, y) = map_point(
        output.transform,
        (
            (x - f64::from(output.origin.0)) * output.scale,
            (y - f64::from(output.origin.1)) * output.scale,
        ),
        (f64::from(canvas.0), f64::from(canvas.1)),
    );
    (x.floor() as i32, y.floor() as i32)
}

fn describe(
    state: &State,
    image: Option<Image>,
    seen_on: Option<(u32, (i32, i32))>,
) -> (String, String) {
    let Some((key, (x, y))) = seen_on else {
        return ("not on any cursor plane".to_owned(), String::new());
    };
    let kind = match image {
        Some(Image::Surface(_)) => "app cursor",
        _ => "theme cursor",
    };
    let name = state.output(key).map_or("", |output| &output.info.name);
    (
        format!("{kind} on the cursor plane of {name}"),
        format!(" at {x},{y}"),
    )
}

fn show_on_plane(state: &mut State, on_plane: bool) {
    if state.cursor_on_plane != on_plane {
        state.cursor_on_plane = on_plane;
        state.damaged = true;
    }
}
