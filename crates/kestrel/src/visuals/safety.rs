use crate::{render::DrawItem, state::State};
use std::time::{Duration, Instant};

const SLOW: Duration = Duration::from_millis(250);
const STUCK: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub(crate) struct Monitor {
    candidate: Option<(u64, f32)>,
    probe: Option<(u64, u64, Instant)>,
    measured: Option<Instant>,
    slow: usize,
}

impl Monitor {
    pub(crate) fn observe(&mut self, items: &[DrawItem]) {
        if self.probe.is_some()
            || (self.slow == 0
                && self
                    .measured
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2)))
        {
            return;
        }
        for item in items {
            let Some(effect) = &item.effect else {
                continue;
            };
            if !effect.watch {
                continue;
            }
            let area = item.destination.width * item.destination.height;
            let cost = area * (1 + effect.passes.len()) as f32;
            if self.candidate.is_none_or(|(_, best)| cost >= best) {
                self.candidate = Some((effect.program, cost));
            }
        }
    }

    pub(crate) fn submitted(&mut self, token: u64) {
        if let Some((program, _)) = self.candidate.take() {
            self.probe = Some((program, token, Instant::now()));
        }
    }

    fn finished(&mut self, token: u64) -> Option<u64> {
        let (program, waiting, started) = self.probe?;
        if token != waiting {
            return None;
        }
        self.probe = None;
        self.measured = Some(Instant::now());
        let elapsed = started.elapsed();
        self.slow = if elapsed >= SLOW { self.slow + 1 } else { 0 };
        if self.slow < 3 && elapsed < STUCK {
            return None;
        }
        self.slow = 0;
        Some(program)
    }
}

impl State {
    pub(crate) fn check_effects(&mut self, token: u64) {
        if let Some(program) = self.visuals.monitor.finished(token) {
            self.update_layers(program, Vec::new());
            self.renderer.remove_effect(program);
            let _ = self
                .visuals
                .socket
                .send(serde_json::json!({"slow":program}).to_string().as_bytes());
        }
    }
}
