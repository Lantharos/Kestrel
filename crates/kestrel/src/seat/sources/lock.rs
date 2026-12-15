use crate::settings::SourceKind;

use super::InputSources;

impl InputSources {
    pub(crate) fn lock(&mut self) {
        if self.locked {
            return;
        }
        self.locked = true;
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
            self.locked_from = Some(engine);
        }
    }

    pub(crate) fn unlock(&mut self) {
        self.locked = false;
        if let Some(engine) = self.locked_from.take() {
            self.select(engine);
        }
    }
}
