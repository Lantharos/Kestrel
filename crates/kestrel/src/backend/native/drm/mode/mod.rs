mod cvt;

use drm::control::{Device as _, Mode};

use crate::Error;
use crate::backend::DisplayMode;
use crate::backend::native::drm::connectors::{Monitor, display_modes};
use crate::backend::native::drm::device::Card;
use crate::backend::native::drm::head::Head;
use cvt::reduced_blanking;

pub(crate) fn display_mode(mode: &Mode) -> DisplayMode {
    let (width, height) = mode.size();
    let (_, _, htotal) = mode.hsync();
    let (_, _, vtotal) = mode.vsync();
    DisplayMode {
        size: (u32::from(width), u32::from(height)),
        refresh: (u64::from(mode.clock()) * 1_000_000
            / (u64::from(htotal) * u64::from(vtotal)).max(1)) as u32,
    }
}

impl Head {
    pub(crate) fn set_mode(&mut self, card: &Card, wanted: DisplayMode) -> bool {
        if wanted.size.0 > self.info.largest.0 || wanted.size.1 > self.info.largest.1 {
            self.refuse(wanted);
            return false;
        }
        let mode = self
            .modes
            .iter()
            .find(|mode| display_mode(mode) == wanted)
            .copied()
            .unwrap_or_else(|| reduced_blanking(wanted.size.0, wanted.size.1, wanted.refresh));
        let shown = display_mode(&mode);
        self.info
            .refused
            .retain(|refused| *refused != wanted && *refused != shown);
        if display_mode(&self.mode) == shown {
            self.wanted = wanted;
            if !self.modeset {
                self.settled.push((wanted, true));
            }
            return false;
        }
        let previous = self.mode;
        if let Err(error) = self.use_mode(card, mode, wanted) {
            eprintln!(
                "kestrel: {} couldn't change its mode: {error}",
                self.info.name
            );
            self.refuse(wanted);
            return false;
        }
        if !self.modes.contains(&mode) {
            self.modes.push(mode);
            self.info.modes.push(shown);
        }
        self.fallback.get_or_insert(previous);
        true
    }

    pub(super) fn follow_monitor(&mut self, card: &Card, monitor: Monitor) -> bool {
        let failed = monitor.link_failed();
        let vrr_capable = monitor.vrr_capable() && self.crtc_props.has("VRR_ENABLED");
        let preferred = display_mode(&monitor.best_mode());
        let mut modes = monitor.info.modes().to_vec();
        let lost = !modes.contains(&self.mode);
        if lost && !failed {
            modes.push(self.mode);
        }
        self.connector_props = monitor.props;
        let changed = modes != self.modes
            || vrr_capable != self.info.vrr_capable
            || preferred != self.info.preferred;
        if changed {
            self.info.modes = display_modes(&modes);
            self.info.vrr_capable = vrr_capable;
            self.info.preferred = preferred;
            self.info.refused.clear();
            self.modes = modes;
        }
        if failed {
            eprintln!(
                "kestrel: {} lost its link, starting it again",
                self.info.name
            );
            if !lost || !self.next_mode(card) {
                self.start_over();
            }
        }
        changed || failed
    }

    pub(super) fn next_mode(&mut self, card: &Card) -> bool {
        let refused = self.mode;
        self.refuse(self.wanted);
        self.refuse(display_mode(&refused));
        while let Some(next) = self.best_left(&refused) {
            let shown = display_mode(&next);
            match self.use_mode(card, next, shown) {
                Ok(()) => return true,
                Err(_) => self.refuse(shown),
            }
        }
        false
    }

    fn best_left(&mut self, refused: &Mode) -> Option<Mode> {
        let left = |mode: &Mode| !self.info.refused.contains(&display_mode(mode));
        self.fallback.take().filter(left).or_else(|| {
            self.modes
                .iter()
                .filter(|mode| left(mode))
                .max_by_key(|mode| {
                    let DisplayMode { size, refresh } = display_mode(mode);
                    (
                        mode.clock() <= refused.clock(),
                        mode.size() == refused.size(),
                        u64::from(size.0) * u64::from(size.1),
                        refresh,
                    )
                })
                .copied()
        })
    }

    fn refuse(&mut self, mode: DisplayMode) {
        if !self.info.refused.contains(&mode) {
            self.info.refused.push(mode);
            self.settled.push((mode, false));
        }
    }

    fn use_mode(&mut self, card: &Card, mode: Mode, wanted: DisplayMode) -> Result<(), Error> {
        let blob = card.create_property_blob(&mode)?.into();
        let _ = card.destroy_property_blob(std::mem::replace(&mut self.mode_blob, blob));
        let shown = display_mode(&mode);
        self.mode = mode;
        self.wanted = wanted;
        self.info.mode = shown.size;
        self.info.refresh = shown.refresh;
        self.start_over();
        Ok(())
    }
}
