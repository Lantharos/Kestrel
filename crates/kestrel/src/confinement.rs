use std::io::ErrorKind;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rustix::process::getuid;
use serde_json::Value;
use wayland_server::Resource;
use xkbcommon::xkb::{Keysym, keysyms};

use crate::Error;
use crate::backend::TouchEvent;
use crate::shortcuts::{ALT, CONTROL, SHIFT, SUPER};
use crate::state::State;
use crate::timer::Timer;

const POLICY: &str = "/run/luft/policy/policy.json";
const CORNER: f64 = 48.0;
const HOLD: Duration = Duration::from_secs(5);

enum Limits {
    Kiosk(Value),
    OneApp,
}

static LIMITS: OnceLock<Limits> = OnceLock::new();

pub(crate) fn read_policy() -> Result<(), Error> {
    let bytes = match std::fs::read(POLICY) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let policy: Value = serde_json::from_slice(&bytes)?;
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    let uid = getuid().as_raw().to_string();
    let Some(user) = passwd.lines().find_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        (fields.nth(1)? == uid).then_some(name)
    }) else {
        return Ok(());
    };
    let kiosk = &policy["kiosk"];
    if kiosk["account"] == user && (kiosk["app"].is_string() || kiosk["site"].is_string()) {
        let _ = LIMITS.set(Limits::Kiosk(kiosk.clone()));
    } else if policy["one-app"]["accounts"]
        .as_array()
        .is_some_and(|users| users.iter().any(|who| who == user))
    {
        let _ = LIMITS.set(Limits::OneApp);
    }
    Ok(())
}

pub(crate) fn kiosk() -> bool {
    matches!(LIMITS.get(), Some(Limits::Kiosk(_)))
}

pub(crate) fn configure(child: &mut Command) {
    child
        .env_remove("KESTREL_KIOSK")
        .env_remove("KESTREL_ONE_APP");
    match LIMITS.get() {
        Some(Limits::Kiosk(policy)) => {
            child.env("KESTREL_KIOSK", policy.to_string());
        }
        Some(Limits::OneApp) => {
            child.env("KESTREL_ONE_APP", "1");
        }
        None => {}
    }
}

struct Hold {
    slot: i32,
    x: f64,
    y: f64,
    ends: Instant,
}

pub(crate) struct Visitor {
    pub(crate) timer: Timer,
    hold: Option<Hold>,
    reset: Option<Duration>,
    deadline: Option<Instant>,
    rtl: bool,
}

impl Visitor {
    pub(crate) fn new() -> Result<Option<Self>, Error> {
        let reset = match LIMITS.get() {
            None => return Ok(None),
            Some(Limits::Kiosk(policy)) => policy["reset-after"]
                .as_u64()
                .filter(|&s| s > 0)
                .map(Duration::from_secs),
            Some(Limits::OneApp) => None,
        };
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|s| !s.is_empty()))
            .unwrap_or_default();
        Ok(Some(Self {
            timer: Timer::new()?,
            hold: None,
            deadline: None,
            reset,
            rtl: matches!(
                locale.split(['_', '.', '-']).next(),
                Some("ar" | "he" | "fa" | "ur" | "yi" | "ps" | "sd" | "ug" | "dv" | "ku")
            ),
        }))
    }

    fn arm(&mut self) {
        self.timer.arm(
            self.hold
                .as_ref()
                .map(|h| h.ends)
                .into_iter()
                .chain(self.deadline)
                .min(),
        );
    }

    pub(crate) fn input(&mut self) {
        if let Some(reset) = self.reset
            && self.deadline.replace(Instant::now() + reset).is_none()
        {
            self.arm();
        }
    }
}

impl State {
    fn request_admin(&self) {
        if !self.lock.locked {
            for manager in self.lock.managers.iter().filter(|m| m.version() >= 4) {
                manager.administrator_requested();
            }
        }
    }

    pub(crate) fn admin_touch(&mut self, event: &TouchEvent) {
        let Some(visitor) = self.visitor.as_ref() else {
            return;
        };
        let hold = match *event {
            TouchEvent::Down { slot, x, y, .. } => {
                let Some(output) = self.main_output() else {
                    return;
                };
                let rect = output.rect();
                let left = if visitor.rtl {
                    f64::from(rect.x1) - CORNER
                } else {
                    f64::from(rect.x0)
                };
                let (left, top) = self.beneath_zoom(rect, (left, f64::from(rect.y0)));
                let size = CORNER / self.zoom_factor();
                if !(left..left + size).contains(&x) || !(top..top + size).contains(&y) {
                    return;
                }
                Some(Hold {
                    slot,
                    x,
                    y,
                    ends: Instant::now() + HOLD,
                })
            }
            TouchEvent::Cancel => None,
            TouchEvent::Up { slot, .. }
                if visitor.hold.as_ref().is_some_and(|h| h.slot == slot) =>
            {
                None
            }
            TouchEvent::Motion { slot, x, y, .. }
                if visitor
                    .hold
                    .as_ref()
                    .is_some_and(|h| h.slot == slot && (x - h.x).hypot(y - h.y) > 8.) =>
            {
                None
            }
            _ => return,
        };
        if let Some(visitor) = &mut self.visitor {
            visitor.hold = hold;
            visitor.arm();
        }
    }

    pub(crate) fn visitor_timer(&mut self) {
        let Some(visitor) = &mut self.visitor else {
            return;
        };
        visitor.timer.fired();
        let now = Instant::now();
        let held = visitor.hold.as_ref().is_some_and(|h| h.ends <= now);
        if held {
            visitor.hold = None;
        }
        if visitor.deadline.is_some_and(|d| d <= now) {
            visitor.deadline = None;
            for manager in self.lock.managers.iter().filter(|m| m.version() >= 4) {
                manager.kiosk_idle();
            }
        }
        visitor.arm();
        if held {
            self.request_admin();
        }
    }

    pub(crate) fn confined_key(&self, active: u8, pressed: [Keysym; 2]) -> Option<bool> {
        self.visitor.as_ref()?;
        let key = |code| pressed.contains(&Keysym::new(code));
        if active == CONTROL | ALT | SHIFT && key(keysyms::KEY_Delete) {
            self.request_admin();
            return Some(true);
        }
        kiosk().then(|| {
            active & SUPER != 0
                || key(keysyms::KEY_Print)
                || (active & ALT != 0 && (key(keysyms::KEY_F4) || key(keysyms::KEY_Tab)))
                || (active & (CONTROL | ALT) == CONTROL | ALT && key(keysyms::KEY_Delete))
        })
    }
}
