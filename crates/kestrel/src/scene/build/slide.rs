use wayland_server::backend::ObjectId;

use crate::scene::{Element, Motion};
use crate::state::State;
use crate::windows::Window;

pub(in crate::scene) struct Lanes {
    output: u32,
    pub(in crate::scene) shifts: Vec<(usize, f32)>,
    stretch: Option<Motion>,
}

impl State {
    pub(in crate::scene) fn slide_lanes(&self) -> Option<Lanes> {
        let slide = self
            .workspaces
            .slide
            .as_ref()
            .filter(|slide| slide.fade.is_none())?;
        let output = self.main_output()?;
        let screen = output.rect();
        let width = screen.width() as f32;
        let last = self.workspaces.ids.len() - 1;
        let position = slide.position;
        let mut shifts: Vec<(usize, f32)> = [position.floor(), position.ceil()]
            .into_iter()
            .filter(|lane| (0.0..=last as f32).contains(lane))
            .map(|lane| (lane as usize, ((lane - position) * width).round()))
            .collect();
        shifts.dedup_by_key(|(lane, _)| *lane);
        let past = self.workspaces.pulled_past();
        let stretch = (past != 0.0).then(|| Motion {
            scale: (1.0 + past.abs(), 1.0 + past.abs()),
            origin: (
                if past > 0.0 { screen.x1 } else { screen.x0 } as f32,
                (screen.y0 + screen.y1) as f32 * 0.5,
            ),
            ..Motion::default()
        });
        Some(Lanes {
            output: output.key(),
            shifts,
            stretch,
        })
    }

    pub(in crate::scene) fn push_wallpaper(
        &self,
        root: &ObjectId,
        lanes: &Option<Lanes>,
        elements: &mut Vec<Element>,
    ) {
        let start = elements.len();
        self.push_sliding_root(root, lanes, elements);
        let stretch = lanes.as_ref().and_then(|lanes| lanes.stretch);
        for element in &mut elements[start..] {
            if let Some(stretch) = stretch.filter(|_| element.lane.is_some()) {
                element.motion = Motion {
                    opacity: element.motion.opacity,
                    ..stretch
                };
            }
        }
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
