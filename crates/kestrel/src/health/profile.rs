use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;

use serde_json::{Value, json};

use crate::Error;
use crate::backend::OutputInfo;
use crate::gpu::Gpu;

use super::now_us;

const SAMPLES: usize = 8192;

#[derive(Default)]
struct Times(VecDeque<u64>);

impl Times {
    fn add(&mut self, micros: u64) {
        if self.0.len() == SAMPLES {
            self.0.pop_front();
        }
        self.0.push_back(micros);
    }

    fn summary(&mut self) -> Value {
        let samples = self.0.make_contiguous();
        if samples.is_empty() {
            return Value::Null;
        }
        samples.sort_unstable();
        let at = |percent: usize| samples[(samples.len() * percent).div_ceil(100) - 1];
        json!({ "samples": samples.len(), "p50": at(50), "p95": at(95), "p99": at(99), "max": samples.last() })
    }
}

pub(crate) enum Path {
    Composite,
    Scanout,
    Overlay,
}

#[derive(Default)]
struct Output {
    composited: u64,
    scanout: u64,
    overlay: u64,
    render: Times,
    frame: Times,
    input: Times,
    stalled: Times,
}

#[derive(Ord, PartialOrd, Eq, PartialEq, Clone, Copy)]
struct Mode {
    key: u32,
    size: (u32, u32),
    refresh: u32,
}

struct Pending {
    mode: Mode,
    start: u64,
    input: Option<u64>,
}

pub(crate) struct Profile {
    file: File,
    modes: BTreeMap<Mode, Output>,
    pending: HashMap<u32, Pending>,
    blocked: HashMap<u32, u64>,
    deferred_input: HashMap<u32, u64>,
    input: Option<u64>,
    renders: u64,
    wakes: u64,
    submissions: u64,
}

impl Profile {
    pub(super) fn open() -> Result<Option<Box<Self>>, Error> {
        let Some(path) = std::env::var_os("KESTREL_PROFILE") else {
            return Ok(None);
        };
        Ok(Some(Box::new(Self {
            file: File::create_new(path)?,
            modes: BTreeMap::new(),
            pending: HashMap::new(),
            blocked: HashMap::new(),
            deferred_input: HashMap::new(),
            input: None,
            renders: 0,
            wakes: 0,
            submissions: 0,
        })))
    }

    pub(crate) fn input(&mut self) {
        self.input.get_or_insert_with(now_us);
    }

    pub(crate) fn defer_input(&mut self, outputs: &[crate::output::Output]) {
        let input = self.input.take();
        for output in outputs {
            if output.damage.is_empty() && !output.recolored {
                self.deferred_input.remove(&output.key());
            } else if let Some(time) = input {
                self.deferred_input.entry(output.key()).or_insert(time);
            }
        }
    }

    pub(crate) fn submitted(&mut self) {
        self.submissions += 1;
    }

    pub(crate) fn blocked(&mut self, key: u32) {
        self.blocked.entry(key).or_insert_with(now_us);
    }

    pub(super) fn dispatched(&mut self, info: &OutputInfo, path: Path, start: u64) {
        let mode = Mode {
            key: info.key,
            size: info.mode,
            refresh: info.refresh,
        };
        let output = self.modes.entry(mode).or_default();
        match path {
            Path::Composite => output.composited += 1,
            Path::Scanout => output.scanout += 1,
            Path::Overlay => output.overlay += 1,
        }
        if let Some(blocked) = self.blocked.remove(&info.key) {
            output.stalled.add(start.saturating_sub(blocked));
        }
        self.pending.insert(
            info.key,
            Pending {
                mode,
                start,
                input: self.deferred_input.remove(&info.key).or(self.input),
            },
        );
    }

    pub(super) fn flushed(&mut self, start: u64) {
        self.wakes += 1;
        let mut elapsed = None;
        for pending in self
            .pending
            .values()
            .filter(|pending| pending.start == start)
        {
            self.modes
                .get_mut(&pending.mode)
                .unwrap()
                .render
                .add(*elapsed.get_or_insert_with(|| now_us() - start));
            self.renders += 1;
        }
    }

    pub(crate) fn frame(&mut self, key: u32) {
        let Some(pending) = self.pending.remove(&key) else {
            return;
        };
        let now = now_us();
        let output = self.modes.get_mut(&pending.mode).unwrap();
        output.frame.add(now - pending.start);
        if let Some(input) = pending.input {
            output.input.add(now - input);
        }
    }

    pub(crate) fn removed(&mut self, key: u32) {
        self.pending.remove(&key);
        self.blocked.remove(&key);
        self.deferred_input.remove(&key);
    }

    pub(crate) fn write(&mut self, gpu: &Gpu) -> Result<(), Error> {
        let outputs = self
            .modes
            .iter_mut()
            .map(|(mode, output)| {
                json!({
                    "key": mode.key,
                    "size": mode.size,
                    "refresh_millihz": mode.refresh,
                    "composited": output.composited,
                    "scanout": output.scanout,
                    "overlay_only": output.overlay,
                    "render_us": output.render.summary(),
                    "frame_us": output.frame.summary(),
                    "input_us": output.input.summary(),
                    "blocked_us": output.stalled.summary(),
                })
            })
            .collect::<Vec<_>>();
        let report = json!({
            "iterations": self.wakes,
            "dispatched": self.renders,
            "gpu_submissions": self.submissions,
            "peak_allocated_bytes": gpu.allocations.as_ref().unwrap().borrow().peak,
            "outputs": outputs,
        });
        serde_json::to_writer_pretty(&self.file, &report)?;
        Ok(())
    }
}
