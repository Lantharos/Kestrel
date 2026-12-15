use xkbcommon::xkb;

use crate::backend::Xkb;
use crate::shortcuts::latin_layout;

const LAYOUTS_PER_KEYMAP: usize = 4;
const LATIN: &str = "us";

pub(super) struct Keymap {
    pub(super) sources: Vec<usize>,
    pub(super) layouts: Vec<String>,
}

impl Keymap {
    pub(super) fn holds(&self, source: usize) -> bool {
        self.sources.contains(&source)
    }

    pub(super) fn group_of(&self, source: Option<usize>) -> u32 {
        source
            .and_then(|source| self.sources.iter().position(|&held| held == source))
            .unwrap_or(0) as u32
    }
}

pub(super) fn split(typed: &[(usize, String)]) -> Vec<Keymap> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let latin: Vec<bool> = typed
        .iter()
        .map(|(_, layout)| {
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
    while start < typed.len() {
        let mut end = start;
        let mut has_latin = false;
        while end < typed.len() && end - start < LAYOUTS_PER_KEYMAP {
            if end - start == LAYOUTS_PER_KEYMAP - 1 && !has_latin && !latin[end] {
                break;
            }
            has_latin |= latin[end];
            end += 1;
        }
        let (sources, mut layouts): (Vec<usize>, Vec<String>) =
            typed[start..end].iter().cloned().unzip();
        if !has_latin {
            layouts.push(LATIN.into());
        }
        keymaps.push(Keymap { sources, layouts });
        start = end;
    }
    if keymaps.is_empty() {
        keymaps.push(Keymap {
            sources: Vec::new(),
            layouts: vec![LATIN.into()],
        });
    }
    keymaps
}
