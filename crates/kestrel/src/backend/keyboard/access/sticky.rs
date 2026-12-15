use xkbcommon::xkb;

#[derive(Default)]
pub(crate) struct Sticky {
    depressed: xkb::ModMask,
    pub(crate) latched: xkb::ModMask,
    pub(crate) locked: xkb::ModMask,
}

pub(crate) enum Pressed {
    Kept,
    TurnOff,
}

impl Sticky {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn press(
        &mut self,
        modifier: bool,
        depressed: xkb::ModMask,
        lock: xkb::ModMask,
        two_key_off: bool,
    ) -> Pressed {
        if !modifier {
            return Pressed::Kept;
        }
        if self.depressed != 0 && two_key_off {
            return Pressed::TurnOff;
        }
        self.depressed = depressed & !lock;
        Pressed::Kept
    }

    pub(crate) fn release(&mut self, modifier: bool) -> Option<(xkb::ModMask, xkb::ModMask)> {
        let depressed = std::mem::take(&mut self.depressed);
        if !modifier {
            return (self.latched != 0).then_some((0, self.locked));
        }
        if depressed == 0 {
            return None;
        }
        let (mut latched, mut locked) = (self.latched, self.locked);
        if locked & depressed != 0 {
            locked &= !depressed;
        } else if latched & depressed != 0 {
            locked |= depressed;
            latched &= !depressed;
        } else {
            latched |= depressed;
        }
        Some((latched, locked))
    }
}
