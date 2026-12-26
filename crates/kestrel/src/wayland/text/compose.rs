use std::env;
use std::ffi::OsString;
use std::os::fd::BorrowedFd;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use xkbcommon::xkb::compose::{self, FeedResult, Status, Table};
use xkbcommon::xkb::{self, Keysym};

use crate::Error;
use crate::settings::Folder;
use crate::shortcuts::{ALT, CONTROL, SHIFT, SUPER};
use crate::state::State;

const FOLDER: &str = "keyboards";
const FILE: &str = "Compose";
const STANDARD: &str = "en_US.UTF-8";
const UNNAMED: &str = "·";
const LONGEST_CODE: usize = 6;

struct Loaded(Table);

unsafe impl Send for Loaded {}

#[derive(Default, PartialEq, Eq, Debug)]
enum Entry {
    #[default]
    None,
    Keys(Vec<Keysym>),
    Code(String),
}

#[derive(Default, PartialEq, Eq, Debug)]
struct Step {
    text: String,
    taken: bool,
}

impl Step {
    fn taken() -> Self {
        Self {
            text: String::new(),
            taken: true,
        }
    }
}

#[derive(Default)]
struct Sequence {
    state: Option<compose::State>,
    entry: Entry,
}

pub(crate) struct Compose {
    folder: Folder,
    sender: Sender<Loaded>,
    loaded: Receiver<Loaded>,
    sequence: Sequence,
    held: Vec<u32>,
}

impl Compose {
    pub(super) fn new() -> Result<Self, Error> {
        let (sender, loaded) = mpsc::channel();
        let compose = Self {
            folder: Folder::follow(FOLDER)?,
            sender,
            loaded,
            sequence: Sequence::default(),
            held: Vec::new(),
        };
        compose.load()?;
        Ok(compose)
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.folder.fd()
    }

    fn load(&self) -> Result<(), Error> {
        let sender = self.sender.clone();
        thread::Builder::new()
            .name("kestrel-compose".into())
            .spawn(move || {
                if let Some(table) = read() {
                    let _ = sender.send(Loaded(table));
                }
            })?;
        Ok(())
    }

    pub(super) fn stop(&mut self) {
        self.sequence.stop();
    }

    pub(super) fn leave(&mut self) {
        self.sequence.stop();
        self.held.clear();
    }
}

impl Sequence {
    fn new(table: &Table) -> Self {
        Self {
            state: Some(compose::State::new(table, compose::STATE_NO_FLAGS)),
            entry: Entry::None,
        }
    }

    fn stop(&mut self) {
        self.entry = Entry::None;
        if let Some(state) = &mut self.state {
            state.reset();
        }
    }

    fn press(&mut self, symbol: Keysym, latin: Keysym, modifiers: u8) -> Step {
        if symbol.is_modifier_key() {
            return Step::default();
        }
        if let Entry::Code(code) = &mut self.entry {
            let (entry, text) = spell(std::mem::take(code), symbol, latin);
            self.entry = entry;
            return Step { text, taken: true };
        }
        if modifiers == CONTROL | SHIFT && latin == Keysym::u {
            self.stop();
            self.entry = Entry::Code(String::new());
            return Step::taken();
        }
        if modifiers & (CONTROL | ALT | SUPER) != 0 {
            self.stop();
            return Step::default();
        }
        self.feed(symbol)
    }

    fn feed(&mut self, symbol: Keysym) -> Step {
        let Some(state) = &mut self.state else {
            return Step::default();
        };
        if state.feed(symbol) == FeedResult::Ignored {
            return Step::default();
        }
        match state.status() {
            Status::Nothing => Step::default(),
            Status::Composing => {
                match &mut self.entry {
                    Entry::Keys(keys) => keys.push(symbol),
                    entry => *entry = Entry::Keys(vec![symbol]),
                }
                Step::taken()
            }
            Status::Composed => {
                let text = state
                    .utf8()
                    .or_else(|| state.keysym()?.key_char().map(String::from))
                    .unwrap_or_default();
                state.reset();
                self.entry = Entry::None;
                Step { text, taken: true }
            }
            Status::Cancelled => {
                state.reset();
                let table = state.compose_table();
                let Entry::Keys(keys) = std::mem::take(&mut self.entry) else {
                    return Step::default();
                };
                if matches!(symbol, Keysym::BackSpace | Keysym::Escape) {
                    return Step::taken();
                }
                let accents: String = keys
                    .iter()
                    .filter_map(|&key| spacing(&table, key))
                    .collect();
                let next = self.feed(symbol);
                match typed(symbol) {
                    _ if accents.is_empty() => next,
                    Some(character) if !next.taken => Step {
                        text: format!("{accents}{character}"),
                        taken: true,
                    },
                    _ => Step {
                        text: accents + &next.text,
                        ..next
                    },
                }
            }
        }
    }

    fn shown(&self) -> Option<String> {
        match (&self.entry, &self.state) {
            (Entry::Code(code), _) => Some(format!("u{code}")),
            (Entry::Keys(keys), Some(state)) => {
                let table = state.compose_table();
                let text: String = keys
                    .iter()
                    .filter_map(|&key| {
                        spacing(&table, key).or_else(|| typed(key).map(String::from))
                    })
                    .collect();
                Some(if text.is_empty() {
                    UNNAMED.into()
                } else {
                    text
                })
            }
            _ => None,
        }
    }
}

fn read() -> Option<Table> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(env::var_os)
        .find(|value| !value.is_empty())
        .unwrap_or_else(|| STANDARD.into());
    [locale, OsString::from(STANDARD)]
        .iter()
        .find_map(|locale| Table::new_from_locale(&context, locale, compose::COMPILE_NO_FLAGS).ok())
}

fn typed(symbol: Keysym) -> Option<char> {
    symbol.key_char().filter(|character| {
        !character.is_control() && !matches!(character, '\u{e000}'..='\u{f8ff}')
    })
}

fn spacing(table: &Table, symbol: Keysym) -> Option<String> {
    let mut state = compose::State::new(table, compose::STATE_NO_FLAGS);
    state.feed(symbol);
    state.feed(Keysym::space);
    (state.status() == Status::Composed)
        .then(|| state.utf8())
        .flatten()
}

fn spell(mut code: String, symbol: Keysym, latin: Keysym) -> (Entry, String) {
    match symbol {
        Keysym::Escape => return (Entry::None, String::new()),
        Keysym::BackSpace if code.pop().is_none() => return (Entry::None, String::new()),
        Keysym::space | Keysym::Return | Keysym::KP_Enter => {
            let character = u32::from_str_radix(&code, 16)
                .ok()
                .and_then(char::from_u32)
                .filter(|character| !character.is_control());
            return (Entry::None, character.map(String::from).unwrap_or_default());
        }
        _ => {}
    }
    let digit = [symbol, latin]
        .into_iter()
        .filter_map(Keysym::key_char)
        .find(char::is_ascii_hexdigit);
    code.extend(digit.filter(|_| code.len() < LONGEST_CODE));
    (Entry::Code(code), String::new())
}

impl State {
    pub(crate) fn compose_file_changed(&mut self) {
        if self.text.compose.folder.changed().contains(FILE)
            && let Err(error) = self.text.compose.load()
        {
            eprintln!("kestrel: the Compose file can't be read: {error}");
        }
    }

    pub(crate) fn compose_key(&mut self, key: u32, pressed: bool) -> bool {
        let compose = &mut self.text.compose;
        if !pressed {
            let held = compose.held.len();
            compose.held.retain(|&taken| taken != key);
            return compose.held.len() < held;
        }
        if let Some(Loaded(table)) = compose.loaded.try_iter().last() {
            compose.sequence = Sequence::new(&table);
        }
        let Some(symbols) = &self.shortcuts.symbols else {
            return false;
        };
        let Some(secret) = self.active_text_input().map(|input| input.current.secret()) else {
            return false;
        };
        let modifiers = self.seat.modifiers;
        let [_, latin] = symbols.symbols(key, modifiers[3]);
        let symbol = symbols.typed(key, modifiers);
        let modifiers = symbols.modifiers(modifiers);
        let compose = &mut self.text.compose;
        let composing = compose.sequence.entry != Entry::None;
        let step = compose.sequence.press(symbol, latin, modifiers);
        if step.taken {
            compose.held.push(key);
        } else if !composing {
            return false;
        }
        let preedit = compose.sequence.shown().filter(|_| !secret).map(|text| {
            let end = text.len() as i32;
            (text, end, end)
        });
        let text = Some(step.text).filter(|text| !text.is_empty());
        self.send_to_field(false, preedit, None, text);
        step.taken
    }
}

#[cfg(test)]
mod tests {
    use xkbcommon::xkb::compose::FORMAT_TEXT_V1;

    use super::*;

    const TABLE: &str = r#"
<dead_acute> <space> : "'"
<dead_acute> <e> : "é"
<dead_grave> <space> : "`"
<dead_grave> <a> : "à"
<Multi_key> <s> <s> : "ß"
<UEC40> <space> : "^"
<UEC40> <a> : "â"
"#;
    const CUSTOM: Keysym = Keysym::new(0x0100_ec40);

    fn sequence() -> Sequence {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = compose::COMPILE_NO_FLAGS;
        let table = Table::new_from_buffer(&context, TABLE, STANDARD, FORMAT_TEXT_V1, flags);
        Sequence::new(&table.expect("the table is right"))
    }

    fn typed(symbols: &[Keysym]) -> (String, bool) {
        let mut sequence = sequence();
        let steps: Vec<Step> = symbols
            .iter()
            .map(|&symbol| sequence.press(symbol, symbol, 0))
            .collect();
        let last = steps.last().is_some_and(|step| step.taken);
        (steps.into_iter().map(|step| step.text).collect(), last)
    }

    #[test]
    fn dead_keys_and_compose_sequences_become_text() {
        assert_eq!(typed(&[Keysym::dead_acute, Keysym::e]), ("é".into(), true));
        assert_eq!(typed(&[CUSTOM, Keysym::a]), ("â".into(), true));
        assert_eq!(
            typed(&[Keysym::Multi_key, Keysym::s, Keysym::s]),
            ("ß".into(), true)
        );
    }

    #[test]
    fn an_accent_that_does_not_fit_is_kept() {
        assert_eq!(typed(&[Keysym::dead_acute, Keysym::x]), ("'x".into(), true));
        assert_eq!(
            typed(&[Keysym::dead_acute, Keysym::dead_grave, Keysym::a]),
            ("'à".into(), true)
        );
        assert_eq!(
            typed(&[Keysym::dead_acute, Keysym::Return]),
            ("'".into(), false)
        );
        assert_eq!(
            typed(&[Keysym::dead_acute, Keysym::BackSpace]),
            (String::new(), true)
        );
    }

    #[test]
    fn a_sequence_is_shown_while_it_is_typed() {
        let mut sequence = sequence();
        let mut shown = |symbol| {
            sequence.press(symbol, symbol, 0);
            sequence.shown()
        };
        assert_eq!(shown(Keysym::dead_acute).as_deref(), Some("'"));
        assert_eq!(shown(Keysym::e), None);
        assert_eq!(shown(Keysym::Multi_key).as_deref(), Some(UNNAMED));
        assert_eq!(shown(Keysym::s).as_deref(), Some("s"));
        assert_eq!(shown(Keysym::s), None);
    }

    #[test]
    fn a_code_is_typed_with_the_modifiers_still_held() {
        let mut sequence = sequence();
        let held = CONTROL | SHIFT;
        assert!(sequence.press(Keysym::U, Keysym::u, held).taken);
        sequence.press(Keysym::exclam, Keysym::_1, held);
        for symbol in [Keysym::f, Keysym::_6, Keysym::_0, Keysym::_0] {
            sequence.press(symbol, symbol, 0);
        }
        assert_eq!(sequence.shown().as_deref(), Some("u1f600"));
        let step = sequence.press(Keysym::space, Keysym::space, 0);
        assert_eq!(step.text, "\u{1f600}");
    }
}
