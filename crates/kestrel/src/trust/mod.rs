mod context;
mod permitted;
mod program;
mod sandbox;

use std::os::fd::AsFd;

use luft_identity::permissions::{BACKGROUND_CLIPBOARD, FULL_ACCESS, WINDOW_CAPTURE};

pub(crate) use context::{SecurityContexts, create_global};
pub(crate) use permitted::Permitted;
pub(crate) use program::runs_kestrel;
pub(crate) use sandbox::{Sandbox, Sandboxed};

pub(crate) struct Trust {
    pub(crate) sandbox: Sandbox,
    pub(crate) confined: bool,
    pub(crate) capture: bool,
    pub(crate) shell: bool,
    pub(crate) keyboard: bool,
    pub(crate) tandem: bool,
}

impl Trust {
    pub(crate) fn outside() -> Self {
        Self {
            sandbox: Sandbox::Outside,
            confined: false,
            capture: false,
            shell: false,
            keyboard: false,
            tandem: false,
        }
    }

    pub(crate) fn of_peer(stream: impl AsFd, permitted: &Permitted) -> Self {
        let Some(pidfd) = program::peer_pidfd(stream) else {
            return Self::of_sandbox(Sandbox::unknown(), permitted);
        };
        let mut trust = Self::of_sandbox(Sandbox::of_process(pidfd.as_fd()), permitted);
        if trust.sandbox == Sandbox::Outside {
            program::identify(pidfd.as_fd(), &mut trust);
        }
        trust
    }

    pub(crate) fn of_context(sandboxed: Sandboxed, permitted: &Permitted) -> Self {
        Self::of_sandbox(Sandbox::Inside(sandboxed), permitted)
    }

    pub(crate) fn of_sandbox(sandbox: Sandbox, permitted: &Permitted) -> Self {
        let full_access = sandbox
            .app_id()
            .is_some_and(|app| permitted.allows(&FULL_ACCESS, app));
        Self {
            confined: sandbox != Sandbox::Outside && !full_access,
            sandbox,
            capture: false,
            shell: false,
            keyboard: false,
            tandem: false,
        }
    }

    pub(crate) fn may_record_windows(&self, permitted: &Permitted) -> bool {
        !self.confined
            || self
                .sandbox
                .app_id()
                .is_some_and(|app| permitted.allows(&WINDOW_CAPTURE, app))
    }

    pub(crate) fn may_share_clipboard(&self, permitted: &Permitted) -> bool {
        !self.confined
            || self
                .sandbox
                .app_id()
                .is_some_and(|app| permitted.allows(&BACKGROUND_CLIPBOARD, app))
    }
}
