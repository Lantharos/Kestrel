mod launches;
mod process;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use wayland_server::backend::{ClientId, ObjectId};

use crate::Error;
use crate::state::State;
use crate::wayland::ClientState;

pub(crate) use launches::Launches;

const RECENT_INPUTS: usize = 32;
const TOKEN_LIFETIME: Duration = Duration::from_secs(60);
const TOKENS_PER_CLIENT: usize = 64;

struct Token {
    name: String,
    owner: Option<ClientId>,
    inputs: u64,
    made: Instant,
}

struct Delivery {
    serial: u32,
    client: ClientId,
    inputs: u64,
    shortcut: bool,
}

pub(crate) struct Activation {
    pub(crate) inputs: u64,
    recent: VecDeque<Delivery>,
    tokens: Vec<Token>,
    next: u64,
    previous: Option<(i32, Instant)>,
    pub(crate) launches: Launches,
}

impl Activation {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            inputs: 0,
            recent: VecDeque::new(),
            tokens: Vec::new(),
            next: 0,
            previous: None,
            launches: Launches::new()?,
        })
    }

    pub(crate) fn pressed(&mut self) {
        self.inputs += 1;
    }

    pub(crate) fn delivered(&mut self, serial: u32, client: ClientId) {
        self.remember(serial, client, false);
    }

    pub(crate) fn shortcut_delivered(&mut self, serial: u32, client: ClientId) {
        self.remember(serial, client, true);
    }

    fn remember(&mut self, serial: u32, client: ClientId, shortcut: bool) {
        if self.recent.len() == RECENT_INPUTS {
            self.recent.pop_front();
        }
        self.recent.push_back(Delivery {
            serial,
            client,
            inputs: self.inputs,
            shortcut,
        });
    }

    pub(crate) fn answers_input(&self, serial: u32, client: &ClientId) -> bool {
        let mut latest_first = self
            .recent
            .iter()
            .rev()
            .filter(|delivery| delivery.client == *client)
            .enumerate();
        latest_first.any(|(age, delivery)| {
            delivery.serial == serial
                && (delivery.inputs == self.inputs || delivery.shortcut && age == 0)
        })
    }

    pub(crate) fn make_token(&mut self, serial: Option<(u32, ClientId)>) -> String {
        let owner = serial.as_ref().map(|(_, client)| client.clone());
        let inputs = serial.and_then(|(serial, client)| {
            self.recent
                .iter()
                .find(|delivery| delivery.serial == serial && delivery.client == client)
                .map(|delivery| delivery.inputs)
                .filter(|inputs| *inputs == self.inputs)
        });
        self.store_token(owner, inputs)
    }

    fn make_current_token(&mut self) -> String {
        self.store_token(None, Some(self.inputs))
    }

    fn store_token(&mut self, owner: Option<ClientId>, inputs: Option<u64>) -> String {
        self.next += 1;
        let name = random_token(self.next);
        let Some(inputs) = inputs else {
            return name;
        };
        let made = Instant::now();
        self.tokens
            .retain(|token| made.duration_since(token.made) < TOKEN_LIFETIME);
        let mut owned = (0..self.tokens.len()).filter(|&index| self.tokens[index].owner == owner);
        if let Some(oldest) = owned.next()
            && owned.count() + 1 >= TOKENS_PER_CLIENT
        {
            self.tokens.remove(oldest);
        }
        self.tokens.push(Token {
            name: name.clone(),
            owner,
            inputs,
            made,
        });
        name
    }

    fn take(&mut self, token: &str) -> Option<u64> {
        let index = self.tokens.iter().position(|held| held.name == token)?;
        Some(self.tokens.remove(index).inputs)
    }
}

pub(crate) fn random_token(fallback: u64) -> String {
    let mut bytes = [0u8; 16];
    let got = unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
    if got != bytes.len() as isize {
        let pid = std::process::id();
        bytes[..4].copy_from_slice(&pid.to_ne_bytes());
        bytes[8..].copy_from_slice(&fallback.to_ne_bytes());
    }
    let mut token = String::with_capacity(40);
    token.push_str("kestrel-");
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{byte:02x}");
    }
    token
}

impl State {
    pub(crate) fn activate_with_token(&mut self, token: &str, surface: &ObjectId, shell: bool) {
        let launched = self.activation.take(token);
        let root = self.windows.root_of(surface);
        if self
            .windows
            .window(&root)
            .is_none_or(|window| window.mapped)
        {
            self.launch_used(token);
        }
        let inputs = self.activation.inputs;
        if self
            .windows
            .layers
            .iter()
            .any(|layer| layer.surface == root)
        {
            if shell || launched == Some(inputs) {
                self.focus_layer(&root);
            }
            return;
        }
        let Some(window) = self.windows.window_mut(&root) else {
            return;
        };
        if !window.mapped {
            window.launched = launched.or(window.launched);
            window.launch = Some(token.to_owned());
            return;
        }
        if window.activated {
            return;
        }
        if launched == Some(inputs) {
            self.activate_window(&root);
        } else {
            self.set_urgent(&root, true);
        }
    }

    pub(crate) fn may_focus_new(&self, id: &ObjectId) -> bool {
        let Some(window) = self.windows.window(id) else {
            return false;
        };
        let nothing_focused = self.windows.focused.as_ref().is_none_or(|focused| {
            self.windows
                .window(focused)
                .is_none_or(|focused| !focused.visible())
        });
        let owns_focus = self
            .seat
            .keyboard_focus
            .as_ref()
            .is_some_and(|focus| focus.same_client_as(id));
        let since = window.launched.or_else(|| {
            self.display
                .get_client(id.clone())
                .ok()?
                .get_data::<ClientState>()
                .map(|client| client.inputs)
        });
        nothing_focused || owns_focus || since == Some(self.activation.inputs)
    }

    pub(crate) fn set_urgent(&mut self, id: &ObjectId, urgent: bool) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.urgent != urgent {
            window.urgent = urgent;
            self.window_state_changed(id);
        }
    }
}
