use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::motion::Kind;
use crate::output::Output;
use crate::state::State;
use crate::windows::LayerSurface;

const FIELD_CLEARANCE: i32 = 16;

impl State {
    pub(crate) fn lift_for_text(&mut self) {
        let wanted = self.wanted_lift();
        let current = self.windows.lift.take();
        if let Some((window, by)) = &current
            && wanted.as_ref().is_none_or(|(next, _)| next != window)
        {
            self.slide(window, *by);
        }
        if let Some((window, by)) = &wanted {
            let lifted = current
                .as_ref()
                .filter(|(was, _)| was == window)
                .map_or(0, |(_, by)| *by);
            self.slide(window, lifted - by);
        }
        self.windows.lift = wanted;
    }

    pub(crate) fn let_go_of_lift(&mut self, window: &ObjectId) {
        if self
            .windows
            .lift
            .as_ref()
            .is_some_and(|(lifted, _)| lifted == window)
        {
            self.windows.lift = None;
        }
    }

    fn slide(&mut self, surface: &ObjectId, by: i32) {
        let Some(window) = self.windows.window_mut(surface) else {
            return;
        };
        if by == 0 || window.maximized || window.fullscreen {
            return;
        }
        window.position.1 += by;
        self.animate(surface, Kind::Slide(by));
    }

    fn wanted_lift(&self) -> Option<(ObjectId, i32)> {
        let input = self.active_text_input()?;
        let (_, y, _, height) = input.current.cursor?;
        let surface = input.focus.as_ref()?;
        let root = self.windows.root_of(surface);
        self.windows
            .window(&root)
            .filter(|window| window.visible() && !window.maximized && !window.fullscreen)?;
        let lifted = self
            .windows
            .lift
            .as_ref()
            .filter(|(window, _)| *window == root)
            .map_or(0, |(_, by)| *by);
        let (_, top) = self.windows.surface_origin(surface)?;
        let field_bottom = top + lifted + y + height + FIELD_CLEARANCE;
        let output = self.output_for(self.window_frame(&root)?.translate(0, lifted))?;
        let keyboard_top = self.input_method_top(output.key())?;
        let by = field_bottom.min(output.rect().y1) - keyboard_top;
        (by > 0).then_some((root, by))
    }

    fn input_method_top(&self, output: u32) -> Option<i32> {
        let fallback = self.outputs.first().map(Output::key);
        self.windows
            .layers
            .iter()
            .filter(|layer| {
                layer.mapped
                    && layer.current.reserves_bottom_overlay()
                    && layer.output.or(fallback) == Some(output)
            })
            .filter(|layer| self.types_text(layer))
            .map(|layer| layer.rect.y0)
            .min()
    }

    pub(in crate::windows) fn types_text(&self, layer: &LayerSurface) -> bool {
        let owner = |client: wayland_server::Client| {
            client
                .get_credentials(&self.display)
                .ok()
                .map(|owner| owner.pid)
        };
        layer.resource.client().and_then(owner).is_some_and(|pid| {
            self.text
                .methods
                .iter()
                .any(|method| method.resource.client().and_then(owner) == Some(pid))
        })
    }
}
