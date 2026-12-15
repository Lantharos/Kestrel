use std::collections::HashMap;

use kestrel_protocols::input_sources::server::kestrel_input_sources_v1::KestrelInputSourcesV1;
use wayland_server::backend::ObjectId;

use crate::backend::Xkb;
use crate::settings::{Source, SourceKind, Sources};
use crate::state::State;
pub(crate) use ibus::Ibus;
use ibus::{Engine, Wanted};
use keymaps::Keymap;

mod ibus;
mod keymaps;
mod lock;

pub(crate) enum KeyboardRequest {
    Keymap(Xkb, u32),
    Group(u32),
}

pub(crate) struct InputSources {
    settings: Sources,
    engines: HashMap<String, Engine>,
    keymaps: Vec<Keymap>,
    current: usize,
    typing: Option<usize>,
    loaded: usize,
    last_layout: Option<usize>,
    preferred: Option<usize>,
    locked: bool,
    locked_from: Option<usize>,
    windows: HashMap<ObjectId, usize>,
    ibus: Ibus,
    pub(crate) listeners: Vec<KestrelInputSourcesV1>,
    pub(crate) requests: Vec<KeyboardRequest>,
}

impl InputSources {
    pub(crate) fn new(settings: Sources, ibus: Ibus) -> Self {
        let mut sources = Self {
            settings: Sources::default(),
            engines: HashMap::new(),
            keymaps: Vec::new(),
            current: 0,
            typing: None,
            loaded: 0,
            last_layout: None,
            preferred: None,
            locked: false,
            locked_from: None,
            windows: HashMap::new(),
            ibus,
            listeners: Vec::new(),
            requests: Vec::new(),
        };
        sources.load(settings);
        sources.requests.clear();
        sources
    }

    pub(crate) fn initial(&self) -> (Xkb, u32) {
        (self.xkb(self.loaded), self.group())
    }

    pub(crate) fn ibus(&self) -> &Ibus {
        &self.ibus
    }

    pub(crate) fn reload(&mut self, settings: Sources) {
        if settings.chosen == self.settings.chosen
            && settings.options == self.settings.options
            && settings.model == self.settings.model
        {
            if settings.per_window != self.settings.per_window {
                self.windows.clear();
            }
            self.settings.per_window = settings.per_window;
            return;
        }
        self.load(settings);
        self.announce_all();
    }

    pub(crate) fn engines_described(&mut self) {
        let Some(engines) = self.ibus.described() else {
            return;
        };
        let engines: HashMap<String, Engine> = engines
            .into_iter()
            .map(|engine| (engine.id.clone(), engine))
            .collect();
        if engines == self.engines {
            return;
        }
        let before = self.typed();
        self.engines = engines;
        if self.typed() != before {
            self.build_keymaps();
        }
        if let Some(preferred) = self.preferred.filter(|&index| self.allowed(index)) {
            self.select(preferred);
        }
        self.announce_all();
    }

    fn load(&mut self, settings: Sources) {
        let chosen = |recent: &Source| settings.chosen.iter().position(|source| source == recent);
        let first = settings.recent.first().and_then(chosen);
        self.last_layout = settings
            .recent
            .iter()
            .filter(|recent| recent.kind == SourceKind::Layout)
            .find_map(chosen);
        self.preferred = first.filter(|&index| settings.chosen[index].kind == SourceKind::Engine);
        self.current = first
            .filter(|_| self.preferred.is_none())
            .or(self.last_layout)
            .or_else(|| {
                settings
                    .chosen
                    .iter()
                    .position(|source| source.kind == SourceKind::Layout)
            })
            .unwrap_or(0);
        self.settings = settings;
        self.typing = None;
        self.locked_from = None;
        self.windows.clear();
        self.build_keymaps();
        self.ibus.preload(
            self.settings
                .chosen
                .iter()
                .filter(|source| source.kind == SourceKind::Engine)
                .map(|source| source.id.clone())
                .collect(),
        );
        self.ibus.want(self.wanted(self.current));
    }

    fn build_keymaps(&mut self) {
        let typed = self.typed();
        self.keymaps = keymaps::split(&typed);
        let typed_source = |index: usize| typed.iter().any(|(source, _)| *source == index);
        self.typing = Some(self.current)
            .filter(|&current| typed_source(current))
            .or(self.typing.filter(|&typing| typed_source(typing)))
            .or(typed.first().map(|(source, _)| *source));
        self.loaded = self.keymap_of(self.typing);
        self.requests
            .push(KeyboardRequest::Keymap(self.xkb(self.loaded), self.group()));
    }

    fn typed(&self) -> Vec<(usize, String)> {
        self.settings
            .chosen
            .iter()
            .enumerate()
            .filter_map(|(index, source)| Some((index, self.layout_of(source)?)))
            .collect()
    }

    fn layout_of(&self, source: &Source) -> Option<String> {
        match source.kind {
            SourceKind::Layout => Some(source.id.clone()),
            SourceKind::Engine => self.engines.get(&source.id)?.layout.clone(),
        }
    }

    fn wanted(&self, index: usize) -> Wanted {
        let source = &self.settings.chosen[index];
        match source.kind {
            SourceKind::Layout => Wanted::Layout(source.id.clone()),
            SourceKind::Engine => Wanted::Engine(source.id.clone()),
        }
    }

    fn announce_all(&self) {
        for listener in &self.listeners {
            self.announce(listener);
        }
    }

    pub(crate) fn announce(&self, listener: &KestrelInputSourcesV1) {
        for source in &self.settings.chosen {
            listener.source(source.kind.name().into(), source.id.clone());
            if source.kind == SourceKind::Engine
                && let Some(engine) = self.engines.get(&source.id)
            {
                listener.engine(
                    engine.name.clone(),
                    engine.symbol.clone(),
                    engine.language.clone(),
                );
            }
        }
        listener.current(self.current as u32);
        listener.done();
    }

    fn allowed(&self, index: usize) -> bool {
        self.settings
            .chosen
            .get(index)
            .is_some_and(|source| match source.kind {
                SourceKind::Layout => true,
                SourceKind::Engine => !self.locked && self.engines.contains_key(&source.id),
            })
    }

    fn select(&mut self, index: usize) {
        if !self.allowed(index) || index == self.current {
            return;
        }
        self.preferred = None;
        self.current = index;
        if self.settings.chosen[index].kind == SourceKind::Layout {
            self.last_layout = Some(index);
        }
        if self.layout_of(&self.settings.chosen[index]).is_some() {
            self.typing = Some(index);
            let keymap = self.keymap_of(self.typing);
            self.requests.push(if keymap == self.loaded {
                KeyboardRequest::Group(self.group())
            } else {
                self.loaded = keymap;
                KeyboardRequest::Keymap(self.xkb(keymap), self.group())
            });
        }
        self.ibus.want(self.wanted(index));
        for listener in &self.listeners {
            listener.current(index as u32);
            listener.done();
        }
    }

    pub(crate) fn forget(&mut self, window: &ObjectId) {
        self.windows.remove(window);
    }

    fn keymap_of(&self, source: Option<usize>) -> usize {
        source
            .and_then(|source| self.keymaps.iter().position(|keymap| keymap.holds(source)))
            .unwrap_or(0)
    }

    fn group(&self) -> u32 {
        self.keymaps[self.loaded].group_of(self.typing)
    }

    fn xkb(&self, keymap: usize) -> Xkb {
        Xkb {
            layouts: self.keymaps[keymap].layouts.clone(),
            options: self.settings.options.clone(),
            model: self.settings.model.clone(),
        }
    }
}

impl State {
    pub(crate) fn activate_input_source(&mut self, index: usize) {
        self.input_sources.locked_from = None;
        self.input_sources.select(index);
        self.remember_window_source();
    }

    pub(crate) fn next_input_source(&mut self) {
        let sources = &self.input_sources;
        let count = sources.settings.chosen.len();
        let next = (1..count)
            .map(|step| (sources.current + step) % count)
            .find(|&index| sources.allowed(index));
        if let Some(next) = next {
            self.activate_input_source(next);
        }
    }

    pub(crate) fn input_source_focus_moved(&mut self) {
        if !self.input_sources.settings.per_window {
            return;
        }
        let Some(window) = self.focused_window() else {
            return;
        };
        let index = self
            .input_sources
            .windows
            .get(&window)
            .copied()
            .unwrap_or(0);
        self.activate_input_source(index);
    }

    fn remember_window_source(&mut self) {
        if !self.input_sources.settings.per_window {
            return;
        }
        if let Some(window) = self.focused_window() {
            let current = self.input_sources.current;
            self.input_sources.windows.insert(window, current);
        }
    }

    fn focused_window(&self) -> Option<ObjectId> {
        let focus = self.seat.keyboard_focus.as_ref()?;
        let root = self.windows.root_of(focus);
        self.windows.window(&root).is_some().then_some(root)
    }
}
