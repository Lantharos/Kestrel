use wayland_server::backend::ObjectId;

use crate::scene::Element;
use crate::state::State;
use crate::windows::Window;

pub(in crate::scene) struct Lanes {
    output: u32,
    pub(in crate::scene) shifts: Vec<(usize, f32)>,
}

impl State {
    pub(in crate::scene) fn slide_lanes(&self) -> Option<Lanes> {
        let slide = self
            .workspaces
            .slide
            .as_ref()
            .filter(|slide| slide.fade.is_none())?;
        let output = self.main_output()?;
        let width = output.rect().width() as f32;
        let last = self.workspaces.ids.len() - 1;
        let position = slide.position;
        let mut shifts: Vec<(usize, f32)> = [position.floor(), position.ceil()]
            .into_iter()
            .filter(|lane| (0.0..=last as f32).contains(lane))
            .map(|lane| (lane as usize, ((lane - position) * width).round()))
            .collect();
        shifts.dedup_by_key(|(lane, _)| *lane);
        Some(Lanes {
            output: output.key(),
            shifts,
        })
    }

    pub(in crate::scene) fn push_sliding_root(
        &self,
        root: &ObjectId,
        lanes: &Option<Lanes>,
        elements: &mut Vec<Element>,
    ) {
        let on_main = |lanes: &Lanes| {
            self.windows
                .layers
                .iter()
                .find(|layer| layer.surface == *root)
                .is_some_and(|layer| layer.output == Some(lanes.output))
        };
        let Some(lanes) = lanes.as_ref().filter(|lanes| on_main(lanes)) else {
            self.push_root(root, elements);
            return;
        };
        for &(lane, shift) in &lanes.shifts {
            let start = elements.len();
            self.push_root(root, elements);
            for element in &mut elements[start..] {
                element.motion.offset.0 += shift;
                element.lane = Some(lane);
                element.input &= shift == 0.0;
            }
        }
    }

    pub(in crate::scene) fn lane_of(&self, window: &Window) -> Option<usize> {
        self.workspaces.slide.as_ref()?;
        if self.slides_still(window) {
            return None;
        }
        self.workspaces.index_of(window.workspace)
    }
}

pub(in crate::scene) fn wallpaper_layers(elements: &[Element]) -> impl Iterator<Item = &Element> {
    let first = elements.iter().find_map(|element| element.lane);
    elements
        .iter()
        .filter(move |element| element.lane.is_none() || element.lane == first)
}
