use std::os::fd::{AsFd, OwnedFd};

use drm::control::Device;
use rustix::event::{EventfdFlags, eventfd};

use crate::Error;
use crate::gpu::Gpu;
use crate::poller::Poller;
use crate::render::Renderer;

use super::{Target, View};

const MAX_TARGETS: usize = 4;

pub(crate) struct Slot {
    pub(crate) view: u32,
    pub(crate) index: usize,
}

pub(super) struct Releases {
    fd: OwnedFd,
    token: u64,
    points: [u64; MAX_TARGETS],
    waiting: bool,
}

impl Releases {
    fn new(poller: &mut Poller) -> Result<Self, Error> {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let token = poller.reserve();
        poller.watch(&fd, token)?;
        Ok(Self {
            fd,
            token,
            points: [0; MAX_TARGETS],
            waiting: false,
        })
    }

    fn arm(&mut self, gpu: &Gpu, targets: &[Target]) -> Result<(), Error> {
        for (target, point) in targets.iter().zip(&mut self.points) {
            if target.point != *point {
                gpu.render_node.notify_when_signalled(
                    target.timeline,
                    target.point,
                    self.fd.as_fd(),
                )?;
                *point = target.point;
            }
        }
        self.waiting = true;
        Ok(())
    }
}

impl View {
    fn waiting(&self) -> bool {
        self.releases.as_ref().is_some_and(|watch| watch.waiting)
    }

    fn newest_free(&self, gpu: &Gpu) -> Result<Option<usize>, Error> {
        let Some(first) = self.targets.first() else {
            return Ok(None);
        };
        let mut timelines = [first.timeline; MAX_TARGETS];
        let mut points = [0; MAX_TARGETS];
        let count = self.targets.len();
        for (timeline, target) in timelines.iter_mut().zip(&self.targets) {
            *timeline = target.timeline;
        }
        gpu.render_node
            .syncobj_timeline_query(&timelines[..count], &mut points[..count], false)?;
        Ok(self
            .targets
            .iter()
            .enumerate()
            .filter(|(index, target)| points[*index] >= target.point)
            .max_by_key(|(_, target)| target.rendered)
            .map(|(index, _)| index))
    }
}

impl Renderer {
    pub(crate) fn waiting_for_target(&self, id: u32) -> bool {
        self.views[&id].waiting()
    }

    pub(crate) fn target_released(&mut self, token: u64) -> Result<(), Error> {
        if let Some(watch) = self
            .views
            .values_mut()
            .filter_map(|view| view.releases.as_mut())
            .find(|watch| watch.token == token)
        {
            rustix::io::read(&watch.fd, &mut [0u8; 8])?;
            watch.waiting = false;
        }
        Ok(())
    }

    pub(crate) fn next_target(
        &mut self,
        id: u32,
        poller: &mut Poller,
    ) -> Result<Option<Slot>, Error> {
        let view = self.views.get_mut(&id).expect("outputs keep their view");
        if view.waiting() {
            return Ok(None);
        }
        let index = match view.newest_free(&self.gpu)? {
            Some(index) => index,
            None if view.targets.len() < MAX_TARGETS => view.targets.len(),
            None => {
                let watch = match &mut view.releases {
                    Some(watch) => watch,
                    None => view.releases.insert(Releases::new(poller)?),
                };
                watch.arm(&self.gpu, &view.targets)?;
                return Ok(None);
            }
        };
        Ok(Some(Slot { view: id, index }))
    }

    pub(in crate::render) fn prepare_target(
        &mut self,
        view: &mut View,
        slot: &Slot,
    ) -> Result<(), Error> {
        if slot.index == view.targets.len() {
            let (target, shared) = Target::new(
                &self.gpu,
                self.next_target,
                slot.view,
                view.size,
                &view.format,
            )?;
            self.next_target += 1;
            view.targets.push(target);
            self.new_targets.push(shared);
        }
        Ok(())
    }
}
