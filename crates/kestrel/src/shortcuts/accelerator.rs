use xkbcommon::xkb::{self, Keysym, keysyms};

pub(crate) const SHIFT: u8 = 1;
pub(crate) const CONTROL: u8 = 2;
pub(crate) const ALT: u8 = 4;
pub(crate) const SUPER: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    Key(Keysym),
    Held,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Accelerator {
    pub(crate) modifiers: u8,
    pub(crate) trigger: Trigger,
}

impl Accelerator {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut modifiers = 0;
        let mut rest = text.trim();
        while let Some(tail) = rest.strip_prefix('<') {
            let (name, after) = tail.split_once('>')?;
            modifiers |= modifier_named(name)?;
            rest = after;
        }
        if rest.is_empty() {
            return (modifiers != 0).then_some(Self {
                modifiers,
                trigger: Trigger::Held,
            });
        }
        let sym = keysym_named(rest)?;
        if let Some(modifier) = modifier_of_key(sym) {
            return Some(Self {
                modifiers: modifiers | modifier,
                trigger: Trigger::Held,
            });
        }
        Some(Self {
            modifiers,
            trigger: Trigger::Key(lower(sym)),
        })
    }
}

fn modifier_named(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "shift" => Some(SHIFT),
        "control" | "ctrl" | "primary" | "ctl" => Some(CONTROL),
        "alt" | "mod1" => Some(ALT),
        "super" | "mod4" | "meta" | "hyper" => Some(SUPER),
        _ => None,
    }
}

fn keysym_named(name: &str) -> Option<Keysym> {
    let exact = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
    let sym = if exact.raw() == keysyms::KEY_NoSymbol {
        xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE)
    } else {
        exact
    };
    (sym.raw() != keysyms::KEY_NoSymbol).then_some(sym)
}

pub(crate) fn lower(sym: Keysym) -> Keysym {
    match sym.key_char() {
        Some(character) if character.is_uppercase() => character
            .to_lowercase()
            .next()
            .map_or(sym, Keysym::from_char),
        _ => sym,
    }
}

pub(crate) fn modifier_of_key(sym: Keysym) -> Option<u8> {
    match sym.raw() {
        keysyms::KEY_Shift_L | keysyms::KEY_Shift_R => Some(SHIFT),
        keysyms::KEY_Control_L | keysyms::KEY_Control_R => Some(CONTROL),
        keysyms::KEY_Alt_L | keysyms::KEY_Alt_R | keysyms::KEY_Meta_L | keysyms::KEY_Meta_R => {
            Some(ALT)
        }
        keysyms::KEY_Super_L
        | keysyms::KEY_Super_R
        | keysyms::KEY_Hyper_L
        | keysyms::KEY_Hyper_R => Some(SUPER),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_gtk_accelerators() {
        assert_eq!(
            Accelerator::parse("<Super><Shift>S"),
            Some(Accelerator {
                modifiers: SUPER | SHIFT,
                trigger: Trigger::Key(Keysym::new(keysyms::KEY_s)),
            })
        );
        assert_eq!(
            Accelerator::parse("<Primary><Alt>Delete").map(|a| a.modifiers),
            Some(CONTROL | ALT)
        );
    }

    #[test]
    fn modifiers_alone_are_held() {
        let held = |modifiers| {
            Some(Accelerator {
                modifiers,
                trigger: Trigger::Held,
            })
        };
        assert_eq!(Accelerator::parse("<Super><Alt>"), held(SUPER | ALT));
        assert_eq!(Accelerator::parse("Super_L"), held(SUPER));
    }

    #[test]
    fn refuses_unknown_names() {
        assert_eq!(Accelerator::parse("<Super>notakey"), None);
        assert_eq!(Accelerator::parse("<Fancy>a"), None);
        assert_eq!(Accelerator::parse(""), None);
    }
}
