use crate::Error;
use crate::backend::Backend;
use crate::gpu::is_device_lost;
use crate::state::State;

const MOST_LOST_FRAMES: u32 = 3;

#[derive(Default)]
pub(crate) struct Faults {
    gpu_lost: bool,
    lost_frames: u32,
}

impl Faults {
    pub(crate) fn frame_submitted(&mut self) {
        self.lost_frames = 0;
    }
}

impl State {
    pub(crate) fn survive(&mut self, result: Result<(), Error>) {
        if let Err(error) = result {
            eprintln!("kestrel: {error}");
            self.faults.gpu_lost |= is_device_lost(&error);
        }
    }

    pub(super) fn draw(&mut self, backend: &mut Backend, holds_back: bool) -> Result<bool, Error> {
        self.health.frame_started();
        let drawn = if self.faults.gpu_lost {
            Ok(())
        } else if holds_back {
            self.prepare()
        } else {
            self.render(backend)
        };
        if let Err(error) = drawn {
            self.faults.lost_frames += 1;
            if self.faults.lost_frames > MOST_LOST_FRAMES {
                return Err(error);
            }
            eprintln!("kestrel: a frame couldn't be drawn: {error}");
            self.faults.gpu_lost = true;
        }
        let start_over = std::mem::take(&mut self.faults.gpu_lost);
        if start_over {
            self.recover_gpu(backend)?;
        }
        Ok(start_over)
    }
}
