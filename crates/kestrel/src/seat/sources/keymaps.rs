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

struct Layout {
    source: usize,
    id: String,
    latin: bool,
}

fn usable(typed: Vec<(usize, String)>) -> Vec<Layout> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    typed
        .into_iter()
        .filter_map(|(source, id)| {
            let xkb = Xkb {
                layouts: vec![id.clone()],
                ..Xkb::default()
            };
            let Ok(keymap) = xkb.compile(&context) else {
                eprintln!("kestrel: leaving out the keyboard layout {id}, which doesn't compile");
                return None;
            };
            Some(Layout {
                source,
                id,
                latin: latin_layout(&keymap).is_some(),
            })
        })
        .collect()
}

pub(super) fn split(typed: Vec<(usize, String)>) -> Vec<Keymap> {
    let usable = usable(typed);
    let mut keymaps = Vec::new();
    let mut start = 0;
    while start < usable.len() {
        let mut end = start;
        let mut has_latin = false;
        while end < usable.len() && end - start < LAYOUTS_PER_KEYMAP {
            if end - start == LAYOUTS_PER_KEYMAP - 1 && !has_latin && !usable[end].latin {
                break;
            }
            has_latin |= usable[end].latin;
            end += 1;
        }
        let (sources, mut layouts): (Vec<usize>, Vec<String>) = usable[start..end]
            .iter()
            .map(|layout| (layout.source, layout.id.clone()))
            .unzip();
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

#[cfg(test)]
mod tests {
    use super::split;

    fn layouts(typed: &[&str]) -> Vec<(Vec<usize>, Vec<String>)> {
        let typed = typed.iter().map(|&id| id.to_owned()).enumerate().collect();
        split(typed)
            .into_iter()
            .map(|keymap| (keymap.sources, keymap.layouts))
            .collect()
    }

    #[test]
    fn a_layout_that_does_not_compile_is_left_out() {
        assert_eq!(
            layouts(&["al", "nowhere", "de+nodeadkeys"]),
            [(vec![0, 2], vec!["al".into(), "de+nodeadkeys".into()])]
        );
    }

    #[test]
    fn something_always_types() {
        assert_eq!(layouts(&["nowhere"]), [(vec![], vec!["us".into()])]);
    }

    #[test]
    fn a_keymap_without_latin_letters_gets_us() {
        assert_eq!(
            layouts(&["gr", "bg"]),
            [(vec![0, 1], vec!["gr".into(), "bg".into(), "us".into()])]
        );
    }
}
