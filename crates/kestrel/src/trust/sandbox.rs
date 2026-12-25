use std::os::fd::BorrowedFd;

use luft_identity::caller::{self, Caller};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sandboxed {
    pub(crate) engine: Option<String>,
    pub(crate) app_id: Option<String>,
    pub(crate) instance_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sandbox {
    Outside,
    Inside(Sandboxed),
}

impl Sandbox {
    pub(crate) fn of_process(pidfd: BorrowedFd<'_>) -> Self {
        match caller::sandboxed(pidfd) {
            Caller::You => Self::Outside,
            Caller::App(app_id) => Self::Inside(Sandboxed {
                app_id: Some(app_id),
                ..Sandboxed::default()
            }),
            Caller::Unknown => Self::unknown(),
        }
    }

    pub(crate) fn unknown() -> Self {
        Self::Inside(Sandboxed::default())
    }

    pub(crate) fn app_id(&self) -> Option<&str> {
        match self {
            Self::Outside => None,
            Self::Inside(sandboxed) => sandboxed.app_id.as_deref(),
        }
    }
}
