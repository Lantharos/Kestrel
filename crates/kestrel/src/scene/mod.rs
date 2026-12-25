mod annotation;
pub(crate) use annotation::Annotation;
mod cursor;
mod damage;
mod flash;
mod frame;
mod look;
mod outputs;
mod planes;
mod scanout;
mod seen;
mod slide;
mod tile_preview;
mod window_preview;

use std::collections::{HashMap, HashSet};

use wayland_server::backend::ObjectId;

pub(crate) use cursor::{CursorImage, SoftwareCursor};
pub(crate) use flash::Flash;
pub(crate) use frame::CLEAR;
pub(crate) use look::{Look, Motion, SeeThroughLook};
pub(crate) use planes::Lifted;
pub(crate) use tile_preview::TilePreview;

use crate::rect::{Area, Rect};
use crate::render::{Frosting, GlassPiece, Material, Shape, TextureId};
use crate::seat::Cursor;
use crate::settings::Scheme;
use crate::state::State;
use crate::surface::{DropSpec, Lens, Surface};
use crate::windows::{LAYER_BACKGROUND, LAYER_BOTTOM, LAYER_OVERLAY, LAYER_TOP, Window};

#[derive(Clone, PartialEq)]
pub(crate) struct ElementGlass {
    pub(crate) fade: Option<kestrel_protocols::glass::server::kestrel_glass_v1::DropSide>,
    pub(crate) material: Material,
    pub(crate) wallpaper: bool,
    pub(crate) scheme: Option<Scheme>,
    pub(crate) pieces: Vec<GlassPiece>,
    pub(crate) lenses: Vec<Lens>,
    pub(crate) drop: Option<DropSpec>,
}

#[derive(Clone)]
pub(crate) struct Element {
    pub(crate) surface: ObjectId,
    pub(crate) window: Option<ObjectId>,
    pub(crate) rect: Rect,
    pub(crate) texture: TextureId,
    pub(crate) source: [f32; 4],
    pub(crate) input: bool,
    pub(crate) crop_offset: (i32, i32),
    pub(crate) glass: Option<ElementGlass>,
    pub(crate) look: Option<Look>,
    pub(crate) shadow: bool,
    pub(crate) motion: Motion,
    pub(crate) copy: Option<ObjectId>,
    pub(crate) lane: Option<usize>,
    pub(crate) edge: Option<crate::render::TitlebarEdge>,
    pub(crate) piece: u8,
    pub(crate) board: bool,
    pub(crate) shaped: Option<Area>,
    pub(crate) dim: f32,
}

impl Element {
    pub(crate) fn input_point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        if !self.board {
            return (x, y);
        }
        let m = self.motion;
        let axis = |p: f64, o: f32, d: f32, s: f32| {
            (p - f64::from(o) - f64::from(d)) / f64::from(s) + f64::from(o)
        };
        (
            axis(x, m.origin.0, m.offset.0, m.scale.0),
            axis(y, m.origin.1, m.offset.1, m.scale.1),
        )
    }

    pub(crate) fn live(&self) -> bool {
        self.piece == 0 && !self.surface.is_null()
    }

    pub(crate) fn origin(&self) -> (i32, i32) {
        (
            self.rect.x0 - self.crop_offset.0,
            self.rect.y0 - self.crop_offset.1,
        )
    }

    pub(crate) fn accepts_input(
        &self,
        surfaces: &HashMap<ObjectId, Surface>,
        (x, y): (f64, f64),
    ) -> bool {
        let (x, y) = self.input_point((x, y));
        self.input
            && self.rect.contains(x, y)
            && self.look.is_none_or(|look| look.accepts(x, y))
            && surfaces.get(&self.surface).is_some_and(|surface| {
                let (ox, oy) = self.origin();
                surface.accepts_input(x - f64::from(ox), y - f64::from(oy))
            })
    }

    pub(crate) fn moved(&mut self, motion: Motion) {
        self.motion = Motion {
            opacity: self.motion.opacity * motion.opacity,
            ..motion
        };
    }

    pub(crate) fn shown(&self) -> Area {
        self.motion.apply(Area::of(self.rect))
    }

    pub(crate) fn outline(&self) -> Option<Area> {
        let look = self.look?;
        Some(
            self.shaped
                .unwrap_or_else(|| self.motion.apply(Area::of(look.frame))),
        )
    }

    fn shape(&self) -> Option<Shape> {
        let scale = match self.shaped {
            Some(_) => 1.0,
            None => self.motion.smaller_scale(),
        };
        self.look?.shape(self.outline()?, scale)
    }

    pub(crate) fn bounds(&self) -> Rect {
        let content = self.shown().bounds();
        match self
            .look
            .filter(|_| self.shadow)
            .and_then(|look| look.shadow(self.motion))
        {
            Some(shadow) => content.union(shadow.bounds()),
            None => content,
        }
    }
}

struct WindowPopups<'a> {
    window: &'a Window,
    frame: Rect,
    motion: Motion,
    lane: Option<usize>,
    board: bool,
}

#[derive(Default)]
pub(crate) struct Scene {
    pub(crate) elements: Vec<Element>,
    pub(crate) wallpaper: usize,
    pub(crate) frosting: Frosting,
    pub(crate) scheme: Scheme,
}

impl Scene {
    pub(crate) fn forget(&mut self, gone: &HashSet<TextureId>) {
        let kept = |element: &Element| {
            !gone.contains(&element.texture)
                && element
                    .edge
                    .is_none_or(|edge| !gone.contains(&edge.texture))
        };
        let wallpaper = &self.elements[..self.wallpaper];
        self.wallpaper = wallpaper.iter().filter(|element| kept(element)).count();
        self.elements.retain(kept);
    }

    pub(crate) fn shows(&self, texture: TextureId) -> bool {
        self.elements.iter().any(|element| {
            element.texture == texture || element.edge.is_some_and(|edge| edge.texture == texture)
        })
    }

    pub(crate) fn hit(
        &self,
        surfaces: &HashMap<ObjectId, Surface>,
        (x, y): (f64, f64),
    ) -> Option<ObjectId> {
        self.elements
            .iter()
            .rev()
            .find(|element| element.accepts_input(surfaces, (x, y)))
            .map(|element| element.surface.clone())
    }
}

impl State {
    pub(crate) fn global_origin(&self, surface: &ObjectId) -> Option<(i32, i32)> {
        self.scene
            .elements
            .iter()
            .find(|element| element.surface == *surface && element.copy.is_none())
            .map(Element::origin)
    }

    fn build_scene(&self) -> (Vec<Element>, usize) {
        let mut elements = Vec::with_capacity(self.scene.elements.len());
        let mut wallpaper = 0;
        if !self.lock.locked || self.lock.revealed {
            wallpaper = self.push_session(&mut elements);
        }
        if self.lock.locked {
            for element in &mut elements {
                element.input = false;
            }
            for surface in self.lock.shown() {
                if let Some(origin) = self.lock_surface_origin(surface) {
                    self.push_tree(&surface.surface, origin, &mut elements, true);
                }
            }
            for layer in self.over_lock() {
                self.push_root(&layer.surface, &mut elements);
            }
        }
        elements.extend(self.click_countdown());
        let cursor = elements.len();
        self.push_cursor(&mut elements);
        self.warp_cursor(&mut elements, wallpaper, cursor);
        (elements, wallpaper)
    }

    fn push_session(&self, elements: &mut Vec<Element>) -> usize {
        let layers = |level: u32| {
            self.windows
                .layers
                .iter()
                .filter(move |layer| layer.mapped && layer.current.layer == level)
                .map(|layer| layer.surface.clone())
        };
        let lanes = self.slide_lanes();
        for root in layers(LAYER_BACKGROUND) {
            self.push_sliding_root(&root, &lanes, elements);
        }
        let wallpaper = elements.len();
        for root in layers(LAYER_BOTTOM) {
            if !self.boards.notes.contains(&root) {
                self.push_sliding_root(&root, &lanes, elements);
            }
        }
        let shifts = lanes.as_ref().map(|l| l.shifts.as_slice());
        self.push_board_grid(elements, shifts);
        self.push_board_notes(elements, shifts);
        let covered = self.fullscreen_outputs();
        let first = self.outputs.first().map(|output| output.key());
        let top = |beneath: bool| {
            let covered = &covered;
            self.windows.layers.iter().filter(move |layer| {
                let output = layer.output.or(first);
                layer.mapped
                    && layer.current.layer == LAYER_TOP
                    && output.is_some_and(|key| covered.contains(&key)) == beneath
            })
        };
        for layer in top(true) {
            self.push_root(&layer.surface, elements);
        }
        self.push_windows(elements);
        for layer in top(false) {
            self.push_root(&layer.surface, elements);
        }
        for unmanaged in &self.windows.unmanaged {
            let start = elements.len();
            self.push_tree(
                &unmanaged.surface,
                unmanaged.position,
                elements,
                !unmanaged.drag_icon,
            );
            if self.boards.active
                && let Some(motion) = self.board_popup(&unmanaged.surface, unmanaged.position)
            {
                for element in &mut elements[start..] {
                    element.board = true;
                    element.moved(motion)
                }
            }
        }
        for layer in self
            .windows
            .layers
            .iter()
            .filter(|layer| layer.mapped && layer.current.layer == LAYER_OVERLAY)
        {
            let start = elements.len();
            self.push_root(&layer.surface, elements);
            if layer.passive {
                for element in &mut elements[start..] {
                    element.input = false;
                }
            }
        }
        elements.extend(self.screen_flash());
        self.observation_outline(elements);
        for popup in &self.text.popups {
            if let Some(origin) = self.input_popup_origin(popup, elements) {
                self.push_tree(&popup.surface, origin, elements, false);
            }
        }
        if let Some(drag) = &self.seat.drag
            && let Some(icon) = &drag.icon
            && let Some(surface) = self.surfaces.get(icon)
        {
            let origin = (
                drag.position.0.floor() as i32 + surface.offset.0,
                drag.position.1.floor() as i32 + surface.offset.1,
            );
            self.push_tree(icon, origin, elements, false);
        }
        wallpaper
    }

    pub(crate) fn push_cursor(&self, elements: &mut Vec<Element>) {
        if let Cursor::Surface {
            surface,
            hotspot,
            base_offset,
        } = &self.seat.cursor
            && !self.cursor_on_plane
            && let Some(cursor) = self.surfaces.get(surface)
        {
            let origin = (
                self.seat.position.0.floor() as i32 - hotspot.0 + cursor.offset.0 - base_offset.0,
                self.seat.position.1.floor() as i32 - hotspot.1 + cursor.offset.1 - base_offset.1,
            );
            let start = elements.len();
            self.push_tree(surface, origin, elements, false);
            self.grow_with_pointer(&mut elements[start..]);
        }
        elements.extend(self.software_cursor_element());
    }

    fn push_windows(&self, elements: &mut Vec<Element>) {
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
                window_preview::crop_elements(elements, start, motion, clip);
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
                window_preview::crop_elements(elements, start, motion, output.rect());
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
                window_preview::crop_elements(elements, start, motion, clip);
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

    pub(super) fn push_window(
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
                title.edge = self.titlebar_edge(window, title.rect);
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
                        fade: None,
                        material: self.glass_choice.material,
                        wallpaper,
                        scheme: None,
                        pieces: vec![piece],
                        lenses: Vec::new(),
                        drop: None,
                    })
                }
            }
        }
    }

    fn push_root(&self, root: &ObjectId, elements: &mut Vec<Element>) {
        if let Some(origin) = self.windows.surface_origin(root) {
            self.push_tree(root, origin, elements, true);
            self.push_window_previews(root, origin, elements);
        }
        for popup in self.windows.popups_of(root) {
            if let Some(origin) = self.windows.surface_origin(&popup.surface) {
                self.push_tree(&popup.surface, origin, elements, !popup.dismissed);
                self.push_window_previews(&popup.surface, origin, elements);
            }
        }
    }

    fn glass_of(&self, surface: &Surface, rect: Rect) -> Option<ElementGlass> {
        let region = surface.blur.as_ref().filter(|region| !region.is_empty())?;
        let bounds = Rect::new(0, 0, rect.width(), rect.height());
        let rects: Vec<GlassPiece> = region
            .rects()
            .iter()
            .map(|&piece| {
                let corner = surface
                    .corners
                    .iter()
                    .find(|corner| corner.rect.intersect(piece) == piece);
                GlassPiece {
                    rect: piece.intersect(bounds).translate(rect.x0, rect.y0),
                    radius: corner.map_or(0.0, |corner| corner.radius),
                    round: corner.is_some_and(|corner| corner.round),
                    shade: None,
                }
            })
            .chain(surface.outlines.iter().map(|outline| GlassPiece {
                rect: outline.rect.intersect(bounds).translate(rect.x0, rect.y0),
                radius: 0.0,
                round: false,
                shade: Some(outline.shade),
            }))
            .filter(|piece| !piece.rect.is_empty())
            .collect();
        let material = self.glass_material(surface.glass.as_ref());
        let lenses = match material {
            Material::Rina => surface
                .lenses
                .iter()
                .map(|lens| Lens {
                    rect: lens.rect.translate(rect.x0, rect.y0),
                    clip: lens.clip.intersect(bounds).translate(rect.x0, rect.y0),
                    ..*lens
                })
                .collect(),
            Material::Luca | Material::Maris => Vec::new(),
        };
        (!rects.is_empty()).then(|| ElementGlass {
            material,
            wallpaper: self.wallpaper_glass(),
            fade: surface.glass.as_ref().and_then(|glass| glass.fade),
            scheme: surface.glass.as_ref().and_then(|glass| glass.scheme),
            drop: surface.drop.filter(|_| rects.len() == 1),
            pieces: rects,
            lenses,
        })
    }

    pub(crate) fn push_tree(
        &self,
        id: &ObjectId,
        origin: (i32, i32),
        elements: &mut Vec<Element>,
        input: bool,
    ) {
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        for child in &surface.stack {
            if child == id {
                if let (Some(content), Some((width, height))) = (surface.content, surface.size()) {
                    let rect = Rect::new(origin.0, origin.1, width, height);
                    elements.push(Element {
                        surface: id.clone(),
                        window: None,
                        rect,
                        texture: content.texture,
                        source: surface.source(),
                        input,
                        crop_offset: (0, 0),
                        glass: self.glass_of(surface, rect),
                        look: None,
                        shadow: false,
                        motion: Motion {
                            opacity: surface.alpha,
                            ..Motion::default()
                        },
                        copy: None,
                        lane: None,
                        board: false,
                        edge: None,
                        piece: 0,
                        shaped: None,
                        dim: 0.0,
                    });
                }
                continue;
            }
            let Some(position) = self
                .surfaces
                .get(child)
                .and_then(|child| child.subsurface.as_ref())
                .map(|subsurface| subsurface.position)
            else {
                continue;
            };
            if surface.content.is_some() {
                self.push_tree(
                    child,
                    (origin.0 + position.0, origin.1 + position.1),
                    elements,
                    input,
                );
            }
        }
    }
}
