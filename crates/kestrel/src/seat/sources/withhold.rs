use crate::settings::SourceKind;

use super::InputSources;

impl InputSources {
    pub(crate) fn lock(&mut self) {
        self.locked = true;
        self.withhold();
    }

    pub(crate) fn unlock(&mut self) {
        self.locked = false;
        self.release();
    }

    pub(crate) fn secret_field(&mut self, secret: bool) {
        if secret == self.secret {
            return;
        }
        self.secret = secret;
        if secret {
            self.withhold();
        } else {
            self.release();
        }
    }

    pub(super) fn withheld(&self) -> bool {
        self.locked || self.secret
    }

    fn withhold(&mut self) {
        self.fall_back();
        self.announce_all();
    }

    fn fall_back(&mut self) {
        if self.settings.chosen[self.current].kind != SourceKind::Engine {
            return;
        }
        let layouts = self.settings.chosen.iter().enumerate();
        let fallback = self.last_layout.or_else(|| {
            layouts
                .filter(|(_, source)| source.kind == SourceKind::Layout)
                .map(|(index, _)| index)
                .next()
        });
        if let Some(fallback) = fallback {
            let engine = self.current;
            self.select(fallback);
            self.withheld_from = Some(engine);
        }
    }

    fn release(&mut self) {
        if self.withheld() {
            return;
        }
        if let Some(engine) = self.withheld_from.take() {
            self.select(engine);
        }
        self.announce_all();
    }
}
