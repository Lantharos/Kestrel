use std::collections::HashMap;
use std::ops::Range;

use kestrel_protocols::input_sources::server::kestrel_input_sources_v1::KestrelInputSourcesV1;
use wayland_server::backend::ObjectId;
use xkbcommon::xkb;

use crate::backend::Xkb;
use crate::settings::Sources;
use crate::shortcuts::latin_layout;
use crate::state::State;

const LAYOUTS_PER_KEYMAP: usize = 4;
const LATIN: &str = "us";

pub(crate) enum KeyboardRequest {
    Keymap(Xkb, u32),
    Group(u32),
}

struct Keymap {
    sources: Range<usize>,
    adds_latin: bool,
}

pub(crate) struct InputSources {
    settings: Sources,
    keymaps: Vec<Keymap>,
    current: usize,
    loaded: usize,
    windows: HashMap<ObjectId, usize>,
    pub(crate) listeners: Vec<KestrelInputSourcesV1>,
    pub(crate) requests: Vec<KeyboardRequest>,
}

impl InputSources {
    pub(crate) fn new(settings: Sources) -> Self {
        let mut sources = Self {
            settings: Sources::default(),
            keymaps: Vec::new(),
            current: 0,
            loaded: 0,
            windows: HashMap::new(),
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

    pub(crate) fn reload(&mut self, settings: Sources) {
        if settings.layouts == self.settings.layouts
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
        for listener in &self.listeners {
            self.announce(listener);
        }
    }

    fn load(&mut self, settings: Sources) {
        self.keymaps = split(&settings.layouts);
        self.current = settings
            .recent
            .first()
            .and_then(|recent| settings.layouts.iter().position(|layout| layout == recent))
            .unwrap_or(0);
        self.settings = settings;
        self.windows.clear();
        self.loaded = self.keymap_of(self.current);
        self.requests
            .push(KeyboardRequest::Keymap(self.xkb(self.loaded), self.group()));
    }

    pub(crate) fn announce(&self, listener: &KestrelInputSourcesV1) {
        for layout in &self.settings.layouts {
            listener.source(layout.clone());
        }
        listener.current(self.current as u32);
        listener.done();
    }

    fn select(&mut self, index: usize) {
        if index >= self.settings.layouts.len() || index == self.current {
            return;
        }
        self.current = index;
        let keymap = self.keymap_of(index);
        self.requests.push(if keymap == self.loaded {
            KeyboardRequest::Group(self.group())
        } else {
            self.loaded = keymap;
            KeyboardRequest::Keymap(self.xkb(keymap), self.group())
        });
        for listener in &self.listeners {
            listener.current(index as u32);
            listener.done();
        }
    }

    pub(crate) fn forget(&mut self, window: &ObjectId) {
        self.windows.remove(window);
    }

    fn keymap_of(&self, index: usize) -> usize {
        self.keymaps
            .iter()
            .position(|keymap| keymap.sources.contains(&index))
            .expect("every source belongs to a keymap")
    }

    fn group(&self) -> u32 {
        (self.current - self.keymaps[self.loaded].sources.start) as u32
    }

    fn xkb(&self, keymap: usize) -> Xkb {
        let Keymap {
            sources,
            adds_latin,
        } = &self.keymaps[keymap];
        let mut layouts = self.settings.layouts[sources.clone()].to_vec();
        if *adds_latin {
            layouts.push(LATIN.into());
        }
        Xkb {
            layouts,
            options: self.settings.options.clone(),
            model: self.settings.model.clone(),
        }
    }
}

fn split(layouts: &[String]) -> Vec<Keymap> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let latin: Vec<bool> = layouts
        .iter()
        .map(|layout| {
            let xkb = Xkb {
                layouts: vec![layout.clone()],
                ..Xkb::default()
            };
            xkb.compile(&context)
                .is_ok_and(|keymap| latin_layout(&keymap).is_some())
        })
        .collect();
    let mut keymaps = Vec::new();
    let mut start = 0;
    while start < layouts.len() {
        let mut end = start;
        let mut has_latin = false;
        while end < layouts.len() && end - start < LAYOUTS_PER_KEYMAP {
            if end - start == LAYOUTS_PER_KEYMAP - 1 && !has_latin && !latin[end] {
                break;
            }
            has_latin |= latin[end];
            end += 1;
        }
        keymaps.push(Keymap {
            sources: start..end,
            adds_latin: !has_latin,
        });
        start = end;
    }
    keymaps
}

impl State {
    pub(crate) fn activate_input_source(&mut self, index: usize) {
        self.input_sources.select(index);
        self.remember_window_source();
    }

    pub(crate) fn next_input_source(&mut self) {
        let count = self.input_sources.settings.layouts.len();
        self.activate_input_source((self.input_sources.current + 1) % count);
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
