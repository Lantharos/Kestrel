use std::collections::HashMap;
use std::sync::LazyLock;

use crate::backend::native::drm::head::{Content, Head};

static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var_os("KESTREL_LOG_PLANES").is_some());

#[derive(Default)]
pub(crate) struct PlaneLog(HashMap<String, String>);

impl PlaneLog {
    pub(crate) fn note(&mut self, subject: &str, describe: impl FnOnce() -> String) {
        self.note_with(subject, || (describe(), String::new()));
    }

    pub(crate) fn note_with(&mut self, subject: &str, describe: impl FnOnce() -> (String, String)) {
        if !*ENABLED {
            return;
        }
        let (line, detail) = describe();
        if self.0.get(subject) == Some(&line) {
            return;
        }
        eprintln!("kestrel: {subject}: {line}{detail}");
        self.0.insert(subject.to_owned(), line);
    }
}

impl Head {
    pub(super) fn describe(&self) -> String {
        let primary = match self.shown {
            Some(Content::Client(_)) => "a client buffer",
            Some(Content::Target(..)) => "the composited picture",
            None => "nothing",
        };
        let overlays = self
            .overlays
            .iter()
            .filter(|overlay| overlay.shown.is_some())
            .count();
        let cursor = match &self.cursor {
            Some(cursor) if cursor.shown() => "showing",
            Some(_) => "empty",
            None => "missing",
        };
        let refresh = match (self.vrr_capable(), self.vrr) {
            (false, _) => "fixed, variable unsupported",
            (true, false) => "fixed",
            (true, true) => "variable",
        };
        let (width, height) = self.info.mode;
        format!(
            "{width}x{height} at {:.2} Hz, primary plane shows {primary}, {overlays} of {} overlay planes in use, cursor plane {cursor}, refresh {refresh}",
            f64::from(self.info.refresh) / 1000.0,
            self.overlays.len()
        )
    }
}
