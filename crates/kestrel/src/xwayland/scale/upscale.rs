use std::collections::HashSet;

use crate::rect::Rect;
use crate::settings::Settings;
use crate::state::State;
use crate::windows::Class;
use crate::xwayland::scale::Space;
use crate::xwayland::wm::Wm;

const UPSCALED_APPS: &str = "/com/lantharos/kestrel/x11-upscaled-apps";
const DEFAULT_UPSCALED_APPS: [&str; 14] = [
    "xcalc", "xclock", "xeyes", "xmessage", "xload", "xmag", "xedit", "xman", "xfontsel", "xlogo",
    "xbiff", "xconsole", "xgc", "editres",
];

pub(crate) fn upscaled_apps(settings: &Settings) -> Vec<String> {
    settings
        .string_lists(&[UPSCALED_APPS.to_owned()])
        .pop()
        .flatten()
        .unwrap_or_else(|| DEFAULT_UPSCALED_APPS.map(str::to_owned).to_vec())
}

fn listed(apps: &[String], class: &Class) -> bool {
    let names = [
        Some(class.instance.to_lowercase()),
        Some(class.class.to_lowercase()),
        class.application.clone(),
    ];
    apps.iter()
        .any(|app| names.iter().flatten().any(|name| name == app))
}

impl Wm {
    fn client(&self, window: u32) -> u32 {
        window & !self.resource_mask
    }

    pub(crate) fn space(&self, window: u32, scale: i32) -> Space {
        match self.upscaled.contains(&self.client(window)) {
            true => Space::upscaled(scale),
            false => Space::uniform(scale),
        }
    }

    pub(crate) fn unmanaged_position(&self, window: u32, rect: Rect, scale: i32) -> (i32, i32) {
        let client = self.client(window);
        if !self.upscaled.contains(&client) {
            let logical = Space::uniform(scale).logical_rect(rect);
            return (logical.x0, logical.y0);
        }
        let anchors: Vec<Rect> = self
            .stack
            .iter()
            .filter(|id| self.client(**id) == client)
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
    pub(crate) fn x11_upscaling_changed(&mut self) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let upscaled: HashSet<u32> = wm
            .windows
            .iter()
            .filter(|(_, x11)| !x11.override_redirect)
            .filter(|(_, x11)| listed(&self.xwayland.upscaled_apps, &x11.properties.class))
            .map(|(id, _)| wm.client(*id))
            .collect();
        if upscaled == wm.upscaled {
            return;
        }
        wm.upscaled = upscaled;
        for (id, x11) in &wm.windows {
            let Some(surface) = x11
                .surface
                .as_ref()
                .and_then(|id| self.surfaces.get_mut(id))
            else {
                continue;
            };
            surface.upscaled = wm.upscaled.contains(&wm.client(*id));
            surface.scale = wm.space(*id, self.xwayland.scale).density;
        }
        self.rescale_x11_windows();
    }
}
