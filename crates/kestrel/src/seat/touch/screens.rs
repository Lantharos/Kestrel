use crate::backend::tablet::Screen;
use crate::output::Output;
use crate::seat::tablet::Tablet;
use crate::state::State;
use wayland_server::Resource;

pub(super) struct Touchscreen {
    device: u64,
    group: u64,
    screen: Screen,
    output: Option<u32>,
}

impl Screen {
    fn panel<'a>(&self, outputs: &'a [Output]) -> Option<&'a Output> {
        if let Some(connector) = &self.connector {
            return outputs.iter().find(|output| &output.info.name == connector);
        }
        let built_in = outputs.iter().find(|output| output.built_in());
        if self.internal && built_in.is_some() {
            return built_in;
        }
        let matches = |output: &&Output| {
            let model = &output.info.model;
            !model.is_empty() && model.len() >= 4 && self.name.contains(model)
        };
        if let Some(output) = outputs.iter().find(matches) {
            return Some(output);
        }
        if let Some((width, height)) = self.size_mm {
            let error = |output: &Output| {
                let (x, y) = output.info.physical_mm;
                ((width / f64::from(x) - 1.).abs()).max((height / f64::from(y) - 1.).abs())
            };
            if let Some(output) = outputs
                .iter()
                .filter(|output| error(output) < 0.05)
                .min_by(|a, b| error(a).total_cmp(&error(b)))
            {
                return Some(output);
            }
        }
        let mut external = outputs.iter().filter(|output| !output.built_in());
        if let Some(output) = external.next()
            && external.next().is_none()
        {
            return Some(output);
        }
        built_in.or_else(|| outputs.first())
    }
}

impl Tablet {
    fn configured_output<'a>(&self, outputs: &'a [Output]) -> Option<&'a Output> {
        let [make, model, serial] = self.settings.output.as_ref()?;
        outputs.iter().find(|output| {
            &output.info.make == make
                && &output.info.model == model
                && &output.info.serial == serial
        })
    }
}

impl State {
    pub(crate) fn touchscreen_added(&mut self, device: u64, group: u64, screen: Screen) {
        self.seat.touch.screens.push(Touchscreen {
            device,
            group,
            screen,
            output: None,
        });
        self.map_screens();
        if self.seat.touch.screens.len() == 1 {
            self.announce_touch();
        }
    }

    pub(crate) fn touchscreen_removed(&mut self, device: u64) {
        self.seat
            .touch
            .screens
            .retain(|screen| screen.device != device);
        self.map_screens();
        if self.seat.touch.screens.is_empty() {
            self.announce_touch();
        }
    }

    fn announce_touch(&self) {
        let capabilities = self.seat_capabilities();
        for seat in &self.seat.seats {
            seat.capabilities(capabilities);
        }
    }

    pub(super) fn touchscreen_output(&self, device: u64) -> Option<&Output> {
        let key = self
            .seat
            .touch
            .screens
            .iter()
            .find(|screen| screen.device == device)?
            .output?;
        self.output(key)
    }

    pub(crate) fn tablet_output(&self, tablet: &Tablet) -> Option<&Output> {
        tablet
            .configured_output(&self.outputs)
            .or_else(|| {
                self.seat
                    .touch
                    .screens
                    .iter()
                    .find(|screen| screen.group == tablet.group)
                    .and_then(|screen| self.output(screen.output?))
            })
            .or_else(|| tablet.info.panel.as_ref()?.panel(&self.outputs))
    }

    pub(crate) fn map_screens(&mut self) {
        for screen in &mut self.seat.touch.screens {
            let assigned = self
                .tablets
                .tablets
                .iter()
                .find(|tablet| tablet.group == screen.group)
                .and_then(|tablet| tablet.configured_output(&self.outputs));
            screen.output = assigned
                .or_else(|| screen.screen.panel(&self.outputs))
                .map(Output::key);
        }
        let names = self
            .outputs
            .iter()
            .filter(|output| {
                self.seat
                    .touch
                    .screens
                    .iter()
                    .any(|screen| screen.output == Some(output.key()))
                    || self.tablets.tablets.iter().any(|tablet| {
                        tablet.info.screen
                            && self
                                .tablet_output(tablet)
                                .is_some_and(|chosen| chosen.key() == output.key())
                    })
            })
            .map(|output| output.info.name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if self.seat.touch.direct_outputs == names {
            return;
        }
        for mode in &self.text.input_modes {
            if mode.version() >= 6 {
                mode.direct_outputs(names.clone());
            }
        }
        self.seat.touch.direct_outputs = names;
    }
}
