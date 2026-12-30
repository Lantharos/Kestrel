use wayland_server::backend::ObjectId;

use super::window_preview::crop_elements;
use crate::rect::{Area, Rect};
use crate::render::GlassPiece;
use crate::scene::{Element, ElementGlass, Motion, SeeThroughLook};
use crate::state::State;
use crate::windows::Window;

struct WindowPopups<'a> {
    window: &'a Window,
    frame: Rect,
    motion: Motion,
    lane: Option<usize>,
    board: bool,
}

impl State {
    pub(super) fn push_windows(&self, elements: &mut Vec<Element>) {
        let now = self.motions.now;
        let peeked = now.map_or(1.0, |now| self.peek_opacity(now));
        let mut ghosts = self.motions.ghosts.iter().peekable();
        let mut held: Vec<(usize, WindowPopups)> = Vec::new();
        for (depth, window) in self.windows.stack.iter().enumerate() {
            while let Some((_, popups)) = held.pop_if(|(last, _)| *last < depth) {
                self.push_window_popups(&popups, elements);
            }
            while let Some(ghost) = ghosts.next_if(|ghost| ghost.depth <= depth) {
                elements.extend(ghost.element(now));
            }
            let shift = self.slide_shift(window);
            if shift.is_none() && !self.shows_while_hidden(&window.surface) {
                continue;
            }
            let Some(frame) = self
                .windows
                .frame(window, &self.surfaces)
                .map(|frame| window.outer(frame))
            else {
                continue;
            };
            let board = self.board_motion(window, frame);
            let mut motion = board.unwrap_or_else(|| self.window_motion(&window.surface, frame));
            motion.opacity *= peeked;
            motion.offset.0 += shift.unwrap_or(0.0);
            motion.opacity *= self.slide_opacity(&window.surface);
            let lane = self.lane_of(window);
            let dim = self.dim_of(&window.surface);
            elements.extend(self.tile_preview_below(&window.surface));
            let morph = self.motions.morphs.get(&window.surface).zip(now);
            if let Some((morph, now)) = morph {
                morph.push_backdrop(&window.surface, now, elements);
            }
            let start = elements.len();
            self.push_window(window, frame, elements, window.visible());
            if let Some((clip, radius)) = morph.and_then(|(m, now)| m.resize_clip(now)) {
                let clip = clip.translate(shift.unwrap_or_default() as i32, 0);
                crop_elements(elements, start, motion, clip);
                for e in &mut elements[start..] {
                    e.shaped = Some(Area::of(clip));
                    if let Some(look) = &mut e.look
                        && radius > look.radius
                    {
                        look.radius = radius;
                        look.corners = 15;
                    }
                }
            }
            for (index, element) in elements[start..].iter_mut().enumerate() {
                element.shadow = index == 0;
                element.board = board.is_some();
                element.moved(motion);
                element.lane = lane;
                element.dim = dim;
            }
            if self.outputs.len() > 1
                && let Some(output) = window.tile_output.and_then(|key| self.output(key))
            {
                crop_elements(elements, start, motion, output.rect());
            }
            if let Some(mut flash) = self.window_flash(window, frame) {
                flash.motion = Motion {
                    opacity: flash.motion.opacity * motion.opacity,
                    ..motion
                };
                elements.push(flash);
            }
            if let Some((morph, now)) = morph {
                morph.push_foreground(&window.surface, now, motion, elements);
            }
            let popups = WindowPopups {
                window,
                frame,
                motion,
                lane,
                board: board.is_some(),
            };
            let last = if popups.board || self.windows.popups_of(&window.surface).next().is_none() {
                depth
            } else {
                self.windows.last_dialog(depth)
            };
            if last == depth {
                self.push_window_popups(&popups, elements);
            } else {
                held.push((last, popups));
            }
            if board.is_some()
                && lane.is_some()
                && let Some(output) = self.main_output()
            {
                let screen = output.rect();
                let clip = screen
                    .translate(shift.unwrap_or_default() as i32, 0)
                    .intersect(screen);
                crop_elements(elements, start, motion, clip);
            }
        }
        for (_, popups) in held.iter().rev() {
            self.push_window_popups(popups, elements);
        }
        for ghost in ghosts {
            elements.extend(ghost.element(now));
        }
    }

    fn push_window_popups(&self, popups: &WindowPopups, elements: &mut Vec<Element>) {
        let start = elements.len();
        for popup in self.windows.popups_of(&popups.window.surface) {
            if let Some(origin) = self.windows.surface_origin(&popup.surface) {
                self.push_tree(&popup.surface, origin, elements, !popup.dismissed);
            }
        }
        for element in &mut elements[start..] {
            element.board = popups.board;
            element.window = Some(popups.window.surface.clone());
            element.moved(popups.motion);
            element.lane = popups.lane;
        }
        self.window_annotation(popups.window, popups.frame, popups.motion, elements);
    }

    pub(crate) fn target_elements<'a>(
        &'a self,
        id: &ObjectId,
        scratch: &'a mut Vec<Element>,
    ) -> &'a [Element] {
        let Some(window) = self.windows.window(id) else {
            return &[];
        };
        if !window.away {
            return &self.scene.elements;
        }
        if !self.lock.locked
            && let Some(frame) = self.window_frame(id)
        {
            self.push_window(window, frame, scratch, true);
            let start = scratch.len();
            for popup in self.windows.popups_of(id).filter(|p| !p.dismissed) {
                if let Some(origin) = self.windows.surface_origin(&popup.surface) {
                    self.push_tree(&popup.surface, origin, scratch, true);
                }
            }
            for e in &mut scratch[start..] {
                e.window = Some(id.clone())
            }
        }
        scratch
    }

    pub(in crate::scene) fn push_window(
        &self,
        window: &Window,
        frame: Rect,
        elements: &mut Vec<Element>,
        input: bool,
    ) {
        let mut look = self.window_look(window, frame);
        let see_through = self.see_through.chosen(&window.listing.app_id);
        look.see_through = see_through.then_some(SeeThroughLook {
            opacity: self.see_through.opacity,
            keep_text: self.see_through.keep_text,
        });
        let start = elements.len();
        if let Some(bar) = &window.bar
            && window.bar_height() > 0
            && let Some(origin) = self.windows.surface_origin(&bar.surface)
        {
            self.push_tree(&bar.surface, origin, elements, input);
            if let Some(title) = elements[start..]
                .iter_mut()
                .find(|e| e.surface == bar.surface)
            {
                title.edge = self
                    .titlebar_edge(window, title.rect.width())
                    .map(|edge| edge.across(title.source));
            }
        }
        if let Some(origin) = self.windows.surface_origin(&window.surface) {
            self.push_tree(&window.surface, origin, elements, input);
        }
        if let Some(sheet) = &window.sheet
            && let Some(origin) = self.windows.surface_origin(&sheet.surface)
        {
            self.push_tree(&sheet.surface, origin, elements, input);
        }
        for element in &mut elements[start..] {
            element.window = Some(window.surface.clone());
            element.look = Some(look);
            if let Some(glass) = &mut element.glass {
                look.fill_corners(&mut glass.pieces);
                glass.frost = self.glass_choice.window_frost;
            }
        }
        if see_through && let Some(first) = elements.get_mut(start) {
            let piece = GlassPiece {
                rect: frame,
                radius: 0.,
                round: false,
                shade: None,
            };
            let wallpaper = self.power_saver && self.glass_choice.wallpaper_on_power_saver;
            match &mut first.glass {
                Some(glass) => {
                    glass.wallpaper = wallpaper;
                    glass.pieces.insert(0, piece);
                }
                None => {
                    first.glass = Some(ElementGlass {
                        material: self.glass_choice.material,
                        frost: self.glass_choice.window_frost,
                        opacity: 1.0,
                        wallpaper,
                        scheme: None,
                        pieces: vec![piece],
                        lenses: Vec::new(),
                        drop: None,
                        foot: None,
                    })
                }
            }
        }
    }
}
