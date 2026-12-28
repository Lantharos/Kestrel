use wayland_protocols::xdg::shell::server::xdg_surface;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::surface::RoleChange;

const SCREEN_MARGIN: i32 = 8;
const SLIDE_X: u32 = 1;
const SLIDE_Y: u32 = 2;
const FLIP_X: u32 = 4;
const FLIP_Y: u32 = 8;
const RESIZE_X: u32 = 16;
const RESIZE_Y: u32 = 32;

#[derive(Clone, Copy, Default)]
pub(crate) struct Positioner {
    pub(crate) size: (i32, i32),
    pub(crate) anchor_rect: Rect,
    pub(crate) anchor: u32,
    pub(crate) gravity: u32,
    pub(crate) constraint: u32,
    pub(crate) offset: (i32, i32),
    pub(crate) reactive: bool,
}

fn horizontal(edge: u32) -> i32 {
    match edge {
        3 | 5 | 6 => -1,
        4 | 7 | 8 => 1,
        _ => 0,
    }
}

fn vertical(edge: u32) -> i32 {
    match edge {
        1 | 5 | 7 => -1,
        2 | 6 | 8 => 1,
        _ => 0,
    }
}

fn flip_horizontal(edge: u32) -> u32 {
    match edge {
        3 => 4,
        4 => 3,
        5 => 7,
        7 => 5,
        6 => 8,
        8 => 6,
        other => other,
    }
}

fn flip_vertical(edge: u32) -> u32 {
    match edge {
        1 => 2,
        2 => 1,
        5 => 6,
        6 => 5,
        7 => 8,
        8 => 7,
        other => other,
    }
}

fn axis(
    anchor_start: i32,
    anchor_end: i32,
    anchor: i32,
    gravity: i32,
    size: i32,
    offset: i32,
) -> i32 {
    let point = match anchor {
        -1 => anchor_start,
        1 => anchor_end,
        _ => (anchor_start + anchor_end) / 2,
    };
    offset
        + match gravity {
            -1 => point - size,
            1 => point,
            _ => point - size / 2,
        }
}

impl Positioner {
    fn place_x(&self, anchor: u32, gravity: u32) -> i32 {
        axis(
            self.anchor_rect.x0,
            self.anchor_rect.x1,
            horizontal(anchor),
            horizontal(gravity),
            self.size.0,
            self.offset.0,
        )
    }

    fn place_y(&self, anchor: u32, gravity: u32) -> i32 {
        axis(
            self.anchor_rect.y0,
            self.anchor_rect.y1,
            vertical(anchor),
            vertical(gravity),
            self.size.1,
            self.offset.1,
        )
    }

    pub(crate) fn place(&self, bounds: Rect) -> Rect {
        let (mut width, mut height) = self.size;
        let mut x = self.place_x(self.anchor, self.gravity);
        let mut y = self.place_y(self.anchor, self.gravity);
        let overflows_x = |x: i32, width: i32| x < bounds.x0 || x + width > bounds.x1;
        let overflows_y = |y: i32, height: i32| y < bounds.y0 || y + height > bounds.y1;

        if overflows_x(x, width) && self.constraint & FLIP_X != 0 {
            let flipped = self.place_x(flip_horizontal(self.anchor), flip_horizontal(self.gravity));
            if !overflows_x(flipped, width) {
                x = flipped;
            }
        }
        if overflows_x(x, width) && self.constraint & SLIDE_X != 0 {
            x = x.min(bounds.x1 - width).max(bounds.x0);
        }
        if overflows_x(x, width) && self.constraint & RESIZE_X != 0 {
            let start = x.max(bounds.x0);
            width = (x + width).min(bounds.x1) - start;
            x = start;
        }
        if overflows_y(y, height) && self.constraint & FLIP_Y != 0 {
            let flipped = self.place_y(flip_vertical(self.anchor), flip_vertical(self.gravity));
            if !overflows_y(flipped, height) {
                y = flipped;
            }
        }
        if overflows_y(y, height) && self.constraint & SLIDE_Y != 0 {
            y = y.min(bounds.y1 - height).max(bounds.y0);
        }
        if overflows_y(y, height) && self.constraint & RESIZE_Y != 0 {
            let start = y.max(bounds.y0);
            height = (y + height).min(bounds.y1) - start;
            y = start;
        }
        Rect::new(x, y, width.max(1), height.max(1))
    }
}

impl State {
    fn place_popup(&self, id: &ObjectId) -> Option<Rect> {
        let popup = self.windows.popup(id)?;
        let parent = popup.parent.as_ref()?;
        let origin = self.windows.geometry_origin(parent)?;
        let (width, height) = self.surfaces.get(parent)?.size().unwrap_or_default();
        let anchor = popup.positioner.anchor_rect.translate(origin.0, origin.1);
        let center = (
            f64::from(anchor.x0 + anchor.x1) / 2.0,
            f64::from(anchor.y0 + anchor.y1) / 2.0,
        );
        let output = self
            .outputs
            .iter()
            .find(|output| output.rect().contains(center.0, center.1))
            .or_else(|| self.output_for(Rect::new(origin.0, origin.1, width, height)))?;
        let fullscreen = self
            .windows
            .window(&self.windows.root_of(parent))
            .is_some_and(|window| window.fullscreen);
        let clear_of_bars = !fullscreen && output.usable.contains(center.0, center.1);
        let bounds = if clear_of_bars {
            output.usable
        } else {
            output.rect()
        };
        let bounds = bounds.inset(SCREEN_MARGIN).translate(-origin.0, -origin.1);
        Some(popup.positioner.place(bounds))
    }

    pub(crate) fn configure_popup(&mut self, id: &ObjectId, token: Option<u32>) {
        let Some(placement) = self.place_popup(id) else {
            self.dismiss_popup(id);
            return;
        };
        let serial = self.next_serial();
        let Some(popup) = self.windows.popup_mut(id) else {
            return;
        };
        popup.pending_placements.push((serial, placement));
        if let Some(token) = token {
            popup.popup.repositioned(token);
        }
        popup.popup.configure(
            placement.x0,
            placement.y0,
            placement.width(),
            placement.height(),
        );
        popup.xdg_surface.configure(serial);
        popup.configured = true;
        self.damaged = true;
    }

    pub(crate) fn popups_follow(&mut self) {
        for index in 0..self.windows.popups.len() {
            let popup = &self.windows.popups[index];
            if !popup.positioner.reactive || !popup.mapped || popup.dismissed {
                continue;
            }
            let id = popup.surface.clone();
            let told = popup
                .pending_placements
                .last()
                .map_or(popup.placement, |&(_, placement)| placement);
            if self.place_popup(&id).is_some_and(|wanted| wanted != told) {
                self.configure_popup(&id, None);
            }
        }
    }

    pub(crate) fn popup_committed(&mut self, id: &ObjectId, change: RoleChange) {
        let has_content = self
            .surfaces
            .get(id)
            .is_some_and(|surface| surface.content.is_some());
        let Some(popup) = self.windows.popup_mut(id) else {
            return;
        };
        popup.requested_geometry = change.geometry.or(popup.requested_geometry);
        if !popup.configured {
            if has_content {
                popup.xdg_surface.post_error(
                    xdg_surface::Error::UnconfiguredBuffer,
                    "a buffer was attached before the first configure",
                );
                return;
            }
            self.configure_popup(id, None);
            return;
        }
        let parent = popup.parent.clone();
        let parent_mapped =
            parent.is_some_and(|parent| self.windows.geometry_origin(&parent).is_some());
        let geometry = self.effective_geometry(id);
        let Some(popup) = self.windows.popup_mut(id) else {
            return;
        };
        if geometry.is_some() {
            popup.geometry = geometry;
        }
        let moved = change
            .acked
            .is_some_and(|serial| popup.apply_placement(serial));
        if has_content && !popup.mapped && parent_mapped {
            popup.mapped = true;
            if popup.grabbed {
                self.refocus();
            }
        } else if !has_content && popup.mapped {
            self.unmap_popup(id);
        }
        if moved {
            self.surfaces_moved_under_pointer();
        }
        self.damaged = true;
    }

    pub(crate) fn dismiss_popup(&mut self, id: &ObjectId) {
        self.dismiss_popups_above(id);
        if let Some(popup) = self.windows.popup_mut(id)
            && !popup.dismissed
        {
            popup.dismissed = true;
            popup.grabbed = false;
            popup.agent_grab = false;
            popup.shared_grab = false;
            popup.popup.popup_done();
        }
        self.refocus();
        self.damaged = true;
    }

    pub(crate) fn yield_popup(&mut self, id: &ObjectId, yielding: bool) {
        if let Some(popup) = self.windows.popup_mut(id)
            && popup.yields != yielding
        {
            popup.yields = yielding;
            self.refocus();
        }
    }

    fn unmap_popup(&mut self, id: &ObjectId) {
        self.dismiss_popups_above(id);
        if let Some(popup) = self.windows.popup_mut(id) {
            popup.configured = false;
            popup.pending_placements.clear();
            popup.mapped = false;
            popup.grabbed = false;
            popup.agent_grab = false;
            popup.shared_grab = false;
        }
        self.refocus();
        self.damaged = true;
    }

    pub(crate) fn dismiss_popups_above(&mut self, id: &ObjectId) {
        let children: Vec<ObjectId> = self
            .windows
            .popups
            .iter()
            .filter(|popup| popup.parent.as_ref() == Some(id) && popup.mapped && !popup.dismissed)
            .map(|popup| popup.surface.clone())
            .collect();
        for child in children {
            self.dismiss_popup(&child);
        }
    }

    pub(crate) fn popup_over_layer(&self, layer: &ObjectId) -> Option<ObjectId> {
        if !self
            .windows
            .layers
            .iter()
            .any(|known| known.surface == *layer)
        {
            return None;
        }
        self.windows
            .popups
            .iter()
            .rev()
            .find(|popup| {
                popup.holds_input()
                    && popup.parent.as_ref() == Some(layer)
                    && popup.surface.same_client_as(layer)
            })
            .map(|popup| popup.surface.clone())
    }

    pub(crate) fn popup_parent_pressed(&mut self, popup: &ObjectId) {
        if self
            .windows
            .popup(popup)
            .is_some_and(|popup| popup.handles_parent_press)
        {
            self.dismiss_popups_above(popup);
        } else {
            self.dismiss_grabbed_popups();
        }
    }

    pub(crate) fn dismiss_grabbed_popups(&mut self) -> bool {
        let grabbed: Vec<ObjectId> = self
            .windows
            .popups
            .iter()
            .filter(|popup| popup.holds_input())
            .map(|popup| popup.surface.clone())
            .collect();
        for id in grabbed.iter().rev() {
            self.dismiss_popup(id);
        }
        !grabbed.is_empty()
    }
}
