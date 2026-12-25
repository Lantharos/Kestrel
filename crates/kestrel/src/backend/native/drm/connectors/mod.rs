mod edid;
mod monitor;
mod probe;

use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, connector};

use crate::Error;
use crate::backend::Event;
use crate::backend::native::drm::head::Head;
use crate::backend::native::drm::{Drm, stop_waiting};
pub(super) use monitor::{Monitor, display_modes};
use probe::Probe;

pub(crate) enum Detect {
    Every,
    Only(Vec<u32>),
}

impl Detect {
    fn covers(&self, connector: connector::Handle) -> bool {
        match self {
            Self::Every => true,
            Self::Only(named) => named.contains(&connector.into()),
        }
    }
}

impl Drm {
    pub(crate) fn take_over(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        self.set_asleep(false);
        self.follow_monitors(&Detect::Every, events)?;
        self.disable_unused();
        Ok(())
    }

    pub(crate) fn probe(&mut self, detect: &Detect, events: &mut Vec<Event>) -> Result<(), Error> {
        if self.follow_monitors(detect, events)? {
            self.disable_unused();
        }
        Ok(())
    }

    fn follow_monitors(&mut self, detect: &Detect, events: &mut Vec<Event>) -> Result<bool, Error> {
        let resources = self.card.resource_handles()?;
        let mut monitors: Vec<Monitor> = resources
            .connectors()
            .iter()
            .filter_map(|&connector| {
                Monitor::on(&self.card, connector, detect.covers(connector))
                    .ok()
                    .flatten()
            })
            .collect();
        self.disabled.retain(|&handle| {
            let plugged = monitors
                .iter()
                .any(|monitor| monitor.info.handle() == handle);
            if !plugged {
                events.push(Event::OutputRemoved(u32::from(handle)));
            }
            plugged
        });
        monitors.retain(|monitor| !self.disabled.contains(&monitor.info.handle()));
        let mut replugged = false;
        for mut head in std::mem::take(&mut self.heads) {
            let same = monitors
                .iter()
                .position(|monitor| head.shows_on(monitor))
                .map(|at| monitors.remove(at));
            let Some(monitor) = same else {
                events.push(Event::OutputRemoved(head.key()));
                self.log.note(&head.info.name, || "unplugged".to_owned());
                head.destroy(&self.card);
                replugged = true;
                continue;
            };
            if head.follow_monitor(&self.card, monitor) {
                events.push(Event::OutputChanged(head.info.clone()));
                stop_waiting(&mut head, events);
            }
            self.heads.push(head);
        }
        for monitor in monitors {
            let name = monitor.name();
            let head = match self.light(monitor) {
                Ok(head) => head,
                Err(error) => {
                    eprintln!("kestrel: {name} can't be used: {error}");
                    continue;
                }
            };
            eprintln!(
                "kestrel: {} {} {} at {}x{} {:.2} Hz, scale {}%",
                head.info.name,
                head.info.make,
                head.info.model,
                head.info.mode.0,
                head.info.mode.1,
                f64::from(head.info.refresh) / 1000.0,
                head.info.scale_120 * 100 / 120
            );
            events.push(Event::OutputAdded(head.info.clone()));
            self.heads.push(head);
            replugged = true;
        }
        Ok(replugged)
    }

    fn light(&self, monitor: Monitor) -> Result<Head, Error> {
        let assignment = Probe::new(&self.card)?
            .assign(monitor, &self.heads)?
            .ok_or("the graphics card can't drive another display")?;
        Head::new(&self.card, assignment, self.cursor_size)
    }

    fn disable_unused(&self) {
        if let Err(error) = Probe::new(&self.card).and_then(|probe| self.darken_unused(&probe)) {
            eprintln!("kestrel: could not turn off unused displays: {error}");
        }
    }

    fn darken_unused(&self, probe: &Probe<'_>) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        for &crtc in probe.resources.crtcs() {
            if self.heads.iter().any(|head| head.crtc == crtc) {
                continue;
            }
            let props = self.card.props(crtc)?;
            request.add_raw_property(crtc.into(), props.handle("ACTIVE")?, 0);
            request.add_raw_property(crtc.into(), props.handle("MODE_ID")?, 0);
        }
        for &connector in probe.resources.connectors() {
            if self.heads.iter().any(|head| head.connector == connector) {
                continue;
            }
            let Ok(props) = self.card.props(connector) else {
                continue;
            };
            request.add_raw_property(connector.into(), props.handle("CRTC_ID")?, 0);
        }
        for plane in probe.plane_handles() {
            if self.heads.iter().any(|head| head.owns_plane(plane)) {
                continue;
            }
            let props = self.card.props(plane)?;
            request.add_raw_property(plane.into(), props.handle("FB_ID")?, 0);
            request.add_raw_property(plane.into(), props.handle("CRTC_ID")?, 0);
        }
        self.card
            .atomic_commit(AtomicCommitFlags::ALLOW_MODESET, request)?;
        Ok(())
    }

    pub(crate) fn set_enabled(
        &mut self,
        key: u32,
        enabled: bool,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        if enabled {
            if self.disabled.iter().any(|&handle| u32::from(handle) == key) {
                self.disabled.retain(|&handle| u32::from(handle) != key);
                self.probe(&Detect::Only(vec![key]), events)?;
            }
            return Ok(());
        }
        let Some(index) = self.heads.iter().position(|head| head.key() == key) else {
            return Ok(());
        };
        events.push(self.turn_off(index));
        Ok(())
    }

    pub(super) fn turn_off(&mut self, index: usize) -> Event {
        let head = self.heads.remove(index);
        self.log.note(&head.info.name, || "turned off".to_owned());
        self.disabled.push(head.connector);
        let info = head.info.clone();
        head.destroy(&self.card);
        self.disable_unused();
        Event::OutputDisabled(info)
    }
}
