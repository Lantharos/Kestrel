use std::time::Duration;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::gpu::dmabuf_sync;
use crate::state::State;
use crate::surface::damage::Mapping;
use crate::surface::{BufferData, Pending};

pub(crate) struct Queued {
    pending: Pending,
    blocker: Option<u64>,
}

impl Queued {
    fn ready(&self, barrier: bool) -> bool {
        self.blocker.is_none()
            && self.pending.timing.target.is_none()
            && !(self.pending.timing.wait && barrier)
    }

    pub(crate) fn target(&self) -> Option<Duration> {
        self.pending.timing.target
    }

    pub(crate) fn reach_target(&mut self) {
        self.pending.timing.target = None;
    }
}

impl State {
    pub(crate) fn commit(&mut self, id: &ObjectId) {
        let Some(surface) = self.surfaces.get_mut(id) else {
            return;
        };
        let mut pending = std::mem::take(&mut surface.pending);
        if self.outputs.is_empty() {
            pending.timing.target = None;
        }
        let blocker = self.blocker_for(id, &pending);
        let surface = self
            .surfaces
            .get_mut(id)
            .expect("the surface was found above");
        if surface.queue.len() >= 64 {
            if let Some(token) = blocker {
                self.blockers.remove(&token);
                self.poller.forget(token);
            }
            return;
        }
        surface.queue.push_back(Queued { pending, blocker });
        self.drain(id);
    }

    pub(crate) fn unblock(&mut self, token: u64) -> bool {
        let Some(id) = self.blockers.remove(&token) else {
            return false;
        };
        self.poller.forget(token);
        if let Some(surface) = self.surfaces.get_mut(&id) {
            for queued in &mut surface.queue {
                if queued.blocker == Some(token) {
                    queued.blocker = None;
                }
            }
            self.drain(&id);
        }
        true
    }

    pub(crate) fn forget_blockers(&mut self, id: &ObjectId) {
        let tokens: Vec<u64> = self
            .blockers
            .iter()
            .filter(|(_, surface)| *surface == id)
            .map(|(&token, _)| token)
            .collect();
        for token in tokens {
            self.blockers.remove(&token);
            self.poller.forget(token);
        }
    }

    fn blocker_for(&mut self, id: &ObjectId, pending: &Pending) -> Option<u64> {
        let Some(Some(buffer)) = &pending.buffer else {
            return None;
        };
        let fence = match (&pending.acquire, buffer.data::<BufferData>()) {
            (Some(acquire), _) => {
                let eventfd = rustix::event::eventfd(
                    0,
                    rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
                )
                .ok()?;
                acquire
                    .timeline
                    .notify_when_signalled(acquire.point, std::os::fd::AsFd::as_fd(&eventfd))
                    .inspect_err(|error| eprintln!("kestrel: acquire point: {error}"))
                    .ok()?;
                eventfd
            }
            (None, Some(BufferData::Dmabuf(dmabuf))) => {
                let fence = dmabuf_sync::writes_fence(&dmabuf.params.planes[0].fd).ok()?;
                if is_signalled(&fence) {
                    return None;
                }
                fence
            }
            _ => return None,
        };
        let token = self
            .poller
            .own(fence)
            .inspect_err(|error| eprintln!("kestrel: watching a fence: {error}"))
            .ok()?;
        self.blockers.insert(token, id.clone());
        Some(token)
    }

    pub(crate) fn drain(&mut self, id: &ObjectId) {
        while let Some(surface) = self.surfaces.get_mut(id)
            && surface
                .queue
                .front()
                .is_some_and(|queued| queued.ready(surface.timing.barrier))
        {
            let queued = surface.queue.pop_front().expect("the front was checked");
            if self.is_synchronized(id) {
                let surface = self
                    .surfaces
                    .get_mut(id)
                    .expect("the surface was found above");
                match &mut surface.cached {
                    Some(cached) => cached.merge(queued.pending),
                    None => surface.cached = Some(queued.pending),
                }
            } else {
                self.apply_state(id, queued.pending);
            }
        }
    }

    pub(crate) fn is_synchronized(&self, id: &ObjectId) -> bool {
        let mut current = self.surfaces.get(id);
        while let Some(subsurface) = current.and_then(|surface| surface.subsurface.as_ref()) {
            if subsurface.synchronized {
                return true;
            }
            current = self.surfaces.get(&subsurface.parent);
        }
        false
    }

    pub(crate) fn apply_state(&mut self, id: &ObjectId, pending: Pending) {
        let Some(surface) = self.surfaces.get_mut(id) else {
            return;
        };
        let pending = match surface.xwayland {
            true if surface.upscaled => pending.x11_to_logical(1),
            true => pending.x11_to_logical(self.xwayland.scale),
            false => pending,
        };
        if let Some(scale) = pending.scale {
            surface.scale = scale;
        }
        if let Some(source) = pending.viewport_source {
            surface.viewport_source = source;
        }
        if let Some(destination) = pending.viewport_destination {
            surface.viewport_destination = destination;
        }
        let shows_changed = pending.shows.is_some_and(|shows| shows != surface.shows);
        if let Some(shows) = pending.shows {
            surface.shows = shows;
        }
        if let Some(input) = pending.input {
            surface.input = input;
        }
        if let Some(opaque) = pending.opaque {
            surface.opaque = opaque;
        }
        if let Some(alpha) = pending.alpha {
            surface.alpha = alpha;
        }
        if let Some(blur) = pending.blur {
            surface.blur = blur;
        }
        if let Some(corners) = pending.corners {
            surface.corners = corners;
        }
        if let Some(outlines) = pending.outlines {
            surface.outlines = outlines;
        }
        if let Some(lenses) = pending.lenses {
            surface.lenses = lenses;
        }
        if let Some(drop) = pending.drop {
            surface.drop = drop;
        }
        for (id, change) in pending.window_previews {
            surface.change_window_preview(&id, change);
        }
        surface.offset.0 += pending.offset.0;
        surface.offset.1 += pending.offset.1;
        surface.callbacks.extend(pending.callbacks);
        surface
            .timing
            .apply(pending.timing, pending.buffer.is_some());

        let before = surface.content;
        let size = match &pending.buffer {
            Some(buffer) => buffer
                .as_ref()
                .and_then(|buffer| buffer.data::<BufferData>())
                .map(BufferData::size),
            None => before.map(|content| content.buffer_size),
        };
        let mapping = size.map(|size| {
            Mapping::new(
                size,
                surface.scale.max(1),
                surface.viewport_source,
                surface.viewport_destination,
            )
        });
        let mut buffer_damage = pending.buffer_damage;
        if let Some(mapping) = &mapping {
            surface.damage.extend(
                buffer_damage
                    .iter()
                    .map(|&rect| mapping.to_surface(rect))
                    .chain(pending.damage.iter().copied())
                    .filter(|rect| !rect.is_empty()),
            );
            buffer_damage.extend(pending.damage.iter().map(|&rect| mapping.to_buffer(rect)));
        }

        let detached = matches!(pending.buffer, Some(None));
        if let Some(buffer) = pending.buffer {
            self.apply_buffer(id, buffer, pending.release, buffer_damage);
        } else if let Some(surface) = self.surfaces.get_mut(id)
            && matches!(surface.attached, Some(super::Attached::Shm(_)))
        {
            surface.queue_upload(buffer_damage);
        }
        if let (Some(before), Some(mapping)) = (before, mapping)
            && let Some(surface) = self.surfaces.get_mut(id)
            && surface.content.is_some_and(|now| {
                (now.buffer_size, now.opaque) != (before.buffer_size, before.opaque)
            })
        {
            surface.damage = vec![mapping.whole()];
        }
        self.apply_children(id);
        self.role_committed(id, detached);
        if shows_changed {
            self.window_state_changed(id);
        }
        if !self.captures.sessions.is_empty() {
            self.capture_committed(id);
        }
        self.damaged = true;
    }

    fn apply_children(&mut self, id: &ObjectId) {
        let Some(surface) = self.surfaces.get_mut(id) else {
            return;
        };
        if let Some(stack) = surface.pending_stack.take() {
            surface.stack = stack;
        }
        let children: Vec<ObjectId> = surface
            .stack
            .iter()
            .filter(|child| *child != id)
            .cloned()
            .collect();
        for child in children {
            let Some(surface) = self.surfaces.get_mut(&child) else {
                continue;
            };
            if let Some(subsurface) = &mut surface.subsurface
                && let Some(position) = subsurface.pending_position.take()
            {
                subsurface.position = position;
                self.damaged = true;
            }
            if let Some(cached) = surface.cached.take() {
                self.apply_state(&child, cached);
            }
        }
    }
}

fn is_signalled(fence: &std::os::fd::OwnedFd) -> bool {
    let mut fds = [rustix::event::PollFd::new(
        fence,
        rustix::event::PollFlags::IN,
    )];
    rustix::event::poll(
        &mut fds,
        Some(&rustix::time::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        }),
    )
    .is_ok_and(|ready| ready > 0)
}
