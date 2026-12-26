use std::collections::HashMap;
use std::os::fd::BorrowedFd;

use kestrel_protocols::input_sources::server::kestrel_input_sources_v1::{
    Checked, KestrelInputSourcesV1,
};
use wayland_server::backend::ObjectId;

use crate::backend::Xkb;
use crate::settings::{Folder, Source, SourceKind, Sources};
use crate::state::State;
pub(crate) use ibus::Ibus;
use ibus::{Engine, Property, Update, Wanted};
use keymaps::Keymap;

mod ibus;
mod keymaps;
mod withhold;

pub(crate) enum KeyboardRequest {
    ConsumeHeld(
        kestrel_protocols::shortcuts::server::kestrel_shortcut_v1::KestrelShortcutV1,
        u32,
    ),
    Keymap(Xkb, u32),
    Group(u32),
    NumLock(bool),
}

pub(crate) struct InputSources {
    settings: Sources,
    engines: HashMap<String, Engine>,
    properties: Vec<Property>,
    keymaps: Vec<Keymap>,
    current: usize,
    typing: Option<usize>,
    loaded: usize,
    last_layout: Option<usize>,
    preferred: Option<usize>,
    locked: bool,
    secret: bool,
    withheld_from: Option<usize>,
    windows: HashMap<ObjectId, usize>,
    ibus: Ibus,
    connected: bool,
    layouts: Folder,
    pub(crate) listeners: Vec<KestrelInputSourcesV1>,
    pub(crate) requests: Vec<KeyboardRequest>,
}

impl InputSources {
    pub(crate) fn new(settings: Sources, ibus: Ibus, layouts: Folder) -> Self {
        let mut sources = Self {
            settings: Sources::default(),
            engines: HashMap::new(),
            properties: Vec::new(),
            keymaps: Vec::new(),
            current: 0,
            typing: None,
            loaded: 0,
            last_layout: None,
            preferred: None,
            locked: false,
            secret: false,
            withheld_from: None,
            windows: HashMap::new(),
            ibus,
            connected: false,
            layouts,
            listeners: Vec::new(),
            requests: Vec::new(),
        };
        sources.load(settings);
        sources.requests.clear();
        sources
            .requests
            .extend(sources.settings.num_lock.map(KeyboardRequest::NumLock));
        sources
    }

    pub(crate) fn initial(&self) -> (Xkb, u32) {
        (self.xkb(self.loaded), self.group())
    }

    pub(crate) fn ibus(&self) -> &Ibus {
        &self.ibus
    }

    pub(crate) fn custom_layouts_fd(&self) -> BorrowedFd<'_> {
        self.layouts.fd()
    }

    pub(crate) fn custom_layouts_changed(&mut self) {
        let changed = self.layouts.changed();
        let file = |layout: &str| {
            layout
                .split('+')
                .next()
                .is_some_and(|file| changed.contains(file))
        };
        if self.typed().iter().any(|(_, layout)| file(layout)) {
            self.build_keymaps();
        }
    }

    pub(crate) fn reload(&mut self, settings: Sources) {
        if let Some(on) = settings
            .num_lock
            .filter(|&on| self.settings.num_lock != Some(on))
        {
            self.requests.push(KeyboardRequest::NumLock(on));
        }
        self.settings.num_lock = settings.num_lock;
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

    fn update(&mut self, update: Update) {
        match update {
            Update::Connected(connected) => self.connected = connected,
            Update::Engines(engines) => self.engines_described(engines),
            Update::Properties(properties) => {
                self.properties = properties;
                self.announce_current();
            }
        }
    }

    pub(crate) fn activate_property(&self, key: String, checked: bool) {
        self.ibus.activate(key, checked);
    }

    fn engines_described(&mut self, engines: Vec<Engine>) {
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
        self.withheld_from = None;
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
        self.keymaps = keymaps::split(self.typed());
        self.typing = Some(self.current)
            .filter(|&current| self.types(current))
            .or(self.typing.filter(|&typing| self.types(typing)))
            .or(self.keymaps[0].sources.first().copied());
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
                && !self.withheld()
                && let Some(engine) = self.engines.get(&source.id)
            {
                listener.engine(
                    engine.name.clone(),
                    engine.symbol.clone(),
                    engine.language.clone(),
                );
            }
        }
        self.send_current(listener);
    }

    fn announce_current(&self) {
        for listener in &self.listeners {
            self.send_current(listener);
        }
    }

    fn send_current(&self, listener: &KestrelInputSourcesV1) {
        listener.current(self.current as u32);
        if self.uses_engine() {
            send_properties(listener, &self.properties, 0);
        }
        listener.done();
    }

    fn allowed(&self, index: usize) -> bool {
        self.settings
            .chosen
            .get(index)
            .is_some_and(|source| match source.kind {
                SourceKind::Layout => true,
                SourceKind::Engine => !self.withheld() && self.engines.contains_key(&source.id),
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
        if self.types(index) {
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
        self.announce_current();
    }

    pub(crate) fn offers_engines(&self) -> bool {
        let engine = |source: &Source| source.kind == SourceKind::Engine;
        self.connected && self.settings.chosen.iter().any(engine)
    }

    pub(crate) fn uses_engine(&self) -> bool {
        self.settings.chosen[self.current].kind == SourceKind::Engine
    }

    pub(crate) fn forget(&mut self, window: &ObjectId) {
        self.windows.remove(window);
    }

    fn types(&self, source: usize) -> bool {
        self.keymaps.iter().any(|keymap| keymap.holds(source))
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
    pub(crate) fn ibus_changed(&mut self) {
        for update in self.input_sources.ibus.updates() {
            self.input_sources.update(update);
            self.follow_input_methods();
        }
    }

    pub(crate) fn activate_input_source(&mut self, index: usize) {
        self.input_sources.withheld_from = None;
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

fn send_properties(listener: &KestrelInputSourcesV1, properties: &[Property], depth: u32) {
    let flag = |on: bool| if on { Checked::Yes } else { Checked::No };
    for property in properties.iter().filter(|property| property.visible) {
        listener.property(
            depth,
            property.kind,
            property.key.clone(),
            property.label.clone(),
            property.symbol.clone(),
            flag(property.checked),
            property.sensitive.into(),
        );
        send_properties(listener, &property.children, depth + 1);
    }
}
