use std::collections::HashSet;

use crate::rect::Rect;
use crate::settings::Settings;
use crate::state::State;
use crate::windows::identify;
use crate::xwayland::scale::Space;
use crate::xwayland::wm::Wm;

const DEFAULT_UPSCALED_APPS: [&str; 4] = ["XCalc", "XClock", "XEyes", "Xmessage"];

pub(crate) fn upscaled_apps(settings: &Settings) -> Vec<String> {
    settings
        .string_list("com.lantharos.luft", "x11-upscaled-apps")
        .unwrap_or_else(|| DEFAULT_UPSCALED_APPS.map(str::to_owned).to_vec())
}

impl Wm {
    pub(crate) fn space(&self, window: u32, scale: i32) -> Space {
        match self.upscaled.contains(&self.client_of(window)) {
            true => Space::upscaled(scale),
            false => Space::uniform(scale),
        }
    }

    pub(crate) fn unmanaged_position(&self, window: u32, rect: Rect, scale: i32) -> (i32, i32) {
        let client = self.client_of(window);
        if !self.upscaled.contains(&client) {
            let logical = Space::uniform(scale).logical_rect(rect);
            return (logical.x0, logical.y0);
        }
        let anchors: Vec<Rect> = self
            .stack
            .iter()
            .filter(|id| self.client_of(**id) == client)
            .filter_map(|id| self.windows.get(id))
            .map(|anchor| anchor.geometry)
            .collect();
        let anchor = anchors
            .iter()
            .find(|anchor| anchor.contains(f64::from(rect.x0), f64::from(rect.y0)))
            .or(anchors.first());
        match anchor {
            Some(anchor) => (
                anchor.x0.div_euclid(scale) + rect.x0 - anchor.x0,
                anchor.y0.div_euclid(scale) + rect.y0 - anchor.y0,
            ),
            None => (rect.x0.div_euclid(scale), rect.y0.div_euclid(scale)),
        }
    }
}

impl State {
    pub(crate) fn identify_x11_window(&mut self, id: u32) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let pid = wm.process_of(id).map(|process| process.pid);
        let sandbox = wm.sandbox_of(id);
        if let Some(x11) = wm.windows.get_mut(&id) {
            let class = &x11.properties.class;
            x11.identity = Some(identify(&self.launchers.entries, class, pid, &sandbox));
        }
    }

    pub(crate) fn identify_x11_windows(&mut self) {
        let windows: Vec<u32> = self
            .xwayland
            .wm
            .iter()
            .flat_map(|wm| wm.windows.keys().copied())
            .collect();
        for window in windows {
            self.identify_x11_window(window);
        }
        self.x11_upscaling_changed();
    }

    pub(crate) fn x11_upscaling_changed(&mut self) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let apps = &self.xwayland.upscaled_apps;
        let upscaled: HashSet<u32> = wm
            .windows
            .iter()
            .filter(|(_, x11)| {
                x11.identity
                    .as_ref()
                    .is_some_and(|identity| apps.contains(&identity.app_id))
            })
            .map(|(id, _)| wm.client_of(*id))
            .collect();
        if upscaled == wm.upscaled {
            return;
        }
        wm.upscaled = upscaled;
        let mut changed = Vec::new();
        for (id, x11) in &wm.windows {
            let Some((surface, known)) = x11
                .surface
                .as_ref()
                .and_then(|id| Some((id, self.surfaces.get_mut(id)?)))
            else {
                continue;
            };
            let upscaled = wm.upscaled.contains(&wm.client_of(*id));
            if known.upscaled != upscaled {
                changed.push((surface.clone(), upscaled));
            }
            known.upscaled = upscaled;
            known.scale = wm.space(*id, self.xwayland.scale).density;
        }
        let scale = self.xwayland.scale;
        for (surface, upscaled) in &changed {
            if let Some(window) = self.windows.window_mut(surface) {
                window.size = match upscaled {
                    true => (window.size.0 * scale, window.size.1 * scale),
                    false => (window.size.0 / scale, window.size.1 / scale),
                };
            }
        }
        self.rescale_x11_windows();
        for (surface, _) in changed {
            self.configure_bar(&surface);
            self.configure_sheet(&surface);
            self.window_state_changed(&surface);
        }
    }
}
