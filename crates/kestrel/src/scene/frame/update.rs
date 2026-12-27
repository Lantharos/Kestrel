use crate::Error;
use crate::gpu::unless_lost;
use crate::rect::Rect;
use crate::render::Damage;
use crate::scene::Element;
use crate::scene::build::wallpaper_layers;
use crate::state::State;

const MAX_RECTS: usize = 32;
type Preparation = fn(&mut State) -> Result<(), Error>;
const PREPARATIONS: [Preparation; 6] = [
    State::prepare_tile_preview,
    State::prepare_flash,
    State::prepare_board_grid,
    State::prepare_annotation,
    State::prepare_countdown,
    State::prepare_tones,
];

impl State {
    pub(super) fn update_scene(&mut self) -> Result<bool, Error> {
        self.damaged = false;
        self.sync_board();
        self.advance_motions();
        if self.snapshots_pending() {
            self.renderer.begin()?;
            self.take_snapshots()?;
        }
        for prepare in PREPARATIONS {
            if let Err(error) = unless_lost(prepare(self))? {
                eprintln!("kestrel: a part of the desktop can't be drawn: {error}");
            }
        }
        let (elements, wallpaper) = self.build_scene();
        for index in 0..self.outputs.len() {
            if self.wallpaper_changed(&elements[..wallpaper], self.outputs[index].rect()) {
                self.outputs[index].wallpaper_changed = true;
            }
        }
        self.changed_windows(&elements);
        let (mut damage, layout_changed) = self.scene_damage(&elements, wallpaper);
        if self.scene.scheme != self.scheme {
            self.scene.scheme = self.scheme;
            damage.extend(
                elements
                    .iter()
                    .filter(|element| element.glass.is_some())
                    .map(Element::bounds),
            );
        }
        self.scene.elements = elements;
        self.scene.wallpaper = wallpaper;
        self.scene_changed_under_pointer(&damage);
        self.scene.frosting = self.frosting();
        self.tell_input_popups();
        if std::mem::take(&mut self.boards.refresh_scale) || layout_changed {
            self.update_surface_outputs();
            self.refresh_feedback();
        }
        let zoom = self.zoom();
        for output in &mut self.outputs {
            let bounds = output.rect();
            output.damage.extend(
                damage
                    .iter()
                    .map(|&rect| zoom.map_or(rect, |view| view.on_screen(rect)))
                    .map(|rect| rect.intersect(bounds))
                    .filter(|rect| !rect.is_empty()),
            );
            if output.damage.len() > MAX_RECTS {
                let compact: Damage = output.damage.drain(..).collect();
                output.damage.extend_from_slice(compact.regions());
            }
            output.settled = output.damage.is_empty();
        }
        Ok(layout_changed)
    }

    fn wallpaper_changed(&self, wallpaper: &[Element], bounds: Rect) -> bool {
        let shown = |element: &&Element| !element.rect.intersect(bounds).is_empty();
        let mut before =
            wallpaper_layers(&self.scene.elements[..self.scene.wallpaper]).filter(shown);
        for new in wallpaper_layers(wallpaper).filter(shown) {
            let Some(old) = before.next() else {
                return true;
            };
            if old.surface != new.surface
                || old.texture != new.texture
                || old.rect != new.rect
                || old.source != new.source
                || old.motion.opacity != new.motion.opacity
                || self
                    .surfaces
                    .get(&new.surface)
                    .is_some_and(|surface| !surface.damage.is_empty())
            {
                return true;
            }
        }
        before.next().is_some()
    }
}
