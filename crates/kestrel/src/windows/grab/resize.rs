use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use crate::state::State;
use crate::windows::grab::{EDGE_LEFT, EDGE_TOP, Grab};
use crate::windows::{Shell, Window};

const PATIENCE: Duration = Duration::from_millis(100);

enum Stage {
    Shown,
    Asked { serial: u32, at: Instant },
    Drawn,
    LetGo(Option<u32>),
}

pub(crate) struct Resize {
    edges: u32,
    corner: (i32, i32),
    position: (i32, i32),
    size: (i32, i32),
    stage: Stage,
}

impl Resize {
    fn held(&self) -> bool {
        !matches!(self.stage, Stage::LetGo(_))
    }

    pub(in crate::windows) fn asked(&mut self, serial: u32, size: (i32, i32)) {
        self.stage = match self.stage {
            Stage::LetGo(Some(_)) => return,
            Stage::LetGo(None) => Stage::LetGo(Some(serial)),
            _ => Stage::Asked {
                serial,
                at: Instant::now(),
            },
        };
        self.size = size;
    }

    fn answered(&self, shell: &Shell, acked: Option<u32>, size: (i32, i32)) -> bool {
        let (Stage::Asked { serial, .. } | Stage::LetGo(Some(serial))) = self.stage else {
            return false;
        };
        match shell {
            Shell::Xdg { .. } => acked.is_some_and(|acked| acked.wrapping_sub(serial) < 1 << 31),
            Shell::X11(_) => self.held() || size == self.size,
        }
    }
}

impl Window {
    pub(crate) fn resizing(&self) -> bool {
        self.resize.as_ref().is_some_and(Resize::held)
    }

    pub(crate) fn asked_size(&self) -> (i32, i32) {
        self.resize
            .as_ref()
            .filter(|resize| resize.held())
            .map_or(self.size, |resize| resize.size)
    }
}

impl State {
    pub(crate) fn start_resize(&mut self, id: &ObjectId, edges: u32) {
        self.resize_at(id, edges, self.seat.position, None);
    }

    pub(crate) fn resize_at(
        &mut self,
        id: &ObjectId,
        edges: u32,
        pointer: (f64, f64),
        slot: Option<i32>,
    ) {
        if self.touch_grab().is_some() {
            return;
        }
        let surface_size = self.surfaces.get(id).and_then(|surface| surface.size());
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let edges = window.resizable(edges);
        if window.maximized || window.fullscreen || edges == 0 {
            return;
        }
        window.snapped = None;
        let size = window
            .geometry
            .map(|geometry| (geometry.width(), geometry.height()))
            .or(surface_size)
            .unwrap_or((0, 0));
        window.resize = Some(Resize {
            edges,
            corner: (window.position.0 + size.0, window.position.1 + size.1),
            position: window.position,
            size: window.size,
            stage: Stage::Shown,
        });
        self.windows.grab = Some(Grab::Resize {
            window: id.clone(),
            edges,
            pointer,
            slot,
            size,
        });
        self.tell_interaction(id, edges);
    }

    pub(super) fn resize_to(&mut self, id: &ObjectId, size: (i32, i32)) -> bool {
        let Some(window) = self.windows.window_mut(id) else {
            return false;
        };
        if window.size == size {
            return false;
        }
        window.size = size;
        if window
            .resize
            .as_ref()
            .is_some_and(|resize| matches!(resize.stage, Stage::Shown))
        {
            self.configure_window(id);
        }
        true
    }

    pub(super) fn end_resize(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if let Some(resize) = &mut window.resize {
            resize.stage = Stage::LetGo(None);
            resize.position = window.position;
        }
        self.configure_window(id);
    }

    fn resized_on(&self, output: u32) -> Option<&Window> {
        let Some(Grab::Resize { window, .. }) = &self.windows.grab else {
            return None;
        };
        self.windows
            .window(window)
            .filter(|_| self.shown_on(window, output))
    }

    pub(crate) fn resize_waits(&self, output: u32) -> bool {
        self.resized_on(output)
            .is_some_and(|window| window.size != window.asked_size())
    }

    pub(crate) fn resize_shown(&mut self, output: u32) {
        let Some(id) = self.resized_on(output).map(|window| window.surface.clone()) else {
            return;
        };
        let window = self.windows.window_mut(&id).expect("found above");
        let Some(resize) = &mut window.resize else {
            return;
        };
        if matches!(resize.stage, Stage::Asked { at, .. } if at.elapsed() < PATIENCE) {
            return;
        }
        if window.size == resize.size {
            resize.stage = Stage::Shown;
        } else {
            self.configure_window(&id);
        }
    }

    pub(in crate::windows) fn follow_resize(&mut self, id: &ObjectId, size: (i32, i32)) {
        let acked = self.surfaces.get(id).and_then(|surface| surface.acked);
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let Some(mut resize) = window.resize.take() else {
            return;
        };
        if !resize.held() && (window.position != resize.position || window.size != resize.size) {
            return;
        }
        let edges = resize.edges;
        let (x, y) = window.position;
        resize.position = (
            if edges & EDGE_LEFT != 0 {
                resize.corner.0 - size.0
            } else {
                x
            },
            if edges & EDGE_TOP != 0 {
                resize.corner.1 - size.1
            } else {
                y
            },
        );
        window.position = resize.position;
        let answered = resize.answered(&window.shell, acked, size);
        let held = resize.held();
        if held && answered {
            resize.stage = Stage::Drawn;
        }
        if held || !answered {
            window.resize = Some(resize);
        }
        self.fit_board_box(id, edges);
    }
}
