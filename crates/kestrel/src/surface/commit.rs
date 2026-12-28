use wayland_protocols::wp::color_representation::v1::server::wp_color_representation_surface_v1;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::gpu::dmabuf_sync;
use crate::render::Damage;
use crate::state::State;
use crate::surface::damage::{EVERYWHERE, Mapping};
use crate::surface::queue::Child;
use crate::surface::{BufferData, Commit, Pending, Standing};

const MOST_QUEUED: usize = 64;

impl State {
    pub(crate) fn commit(&mut self, id: &ObjectId) {
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        let due =
            surface.pending.timing.target.is_some_and(|target| {
                self.outputs.is_empty() || self.makes_next_refresh(id, target)
            });
        let surface = self
            .surfaces
            .get_mut(id)
            .expect("the surface was found above");
        let mut pending = std::mem::take(&mut surface.pending);
        if due {
            pending.timing.target = None;
        }
        let stack = std::mem::take(&mut surface.restacked).then(|| surface.next_stack.clone());
        pending.blocker = self.blocker_for(&pending);
        let synchronized = self.is_synchronized(id);
        let mut commit = Commit {
            state: pending,
            stack,
            children: Vec::new(),
        };
        let mut unshown = Vec::new();
        self.gather(id, synchronized, &mut commit, &mut unshown);
        self.follow_blockers(id, &commit);
        let surface = self
            .surfaces
            .get_mut(id)
            .expect("the surface was found above");
        let earlier = if synchronized {
            surface.cached.as_mut()
        } else if surface.queue.len() < MOST_QUEUED {
            None
        } else {
            surface.queue.back_mut()
        };
        match earlier {
            Some(earlier) => earlier.merge(commit, &mut unshown),
            None if synchronized => surface.cached = Some(commit),
            None => surface.queue.push_back(commit),
        }
        self.give_back(unshown);
        self.drain(id);
    }

    fn blocker_for(&mut self, pending: &Pending) -> Option<u64> {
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
        self.poller
            .own(fence)
            .inspect_err(|error| eprintln!("kestrel: watching a fence: {error}"))
            .ok()
    }

    pub(crate) fn drain(&mut self, id: &ObjectId) {
        while !self.held_by_parent(id)
            && let Some(surface) = self.surfaces.get_mut(id)
            && surface
                .queue
                .front()
                .is_some_and(|commit| commit.ready(surface.timing.barrier))
        {
            let commit = surface.queue.pop_front().expect("the front was checked");
            self.apply(id, commit);
        }
        self.pace_hidden(id);
    }

    pub(super) fn is_synchronized(&self, id: &ObjectId) -> bool {
        std::iter::once(id)
            .chain(self.ancestors(id).map(|(parent, _)| parent))
            .filter_map(|id| self.surfaces.get(id)?.subsurface.as_ref())
            .any(|subsurface| subsurface.synchronized)
    }

    fn apply(&mut self, id: &ObjectId, commit: Commit) {
        let Some(surface) = self.surfaces.get_mut(id) else {
            return;
        };
        let Commit {
            state: pending,
            stack,
            children,
        } = commit;
        let pending = match surface.xwayland {
            true if surface.upscaled => pending.x11_to_logical(1),
            true => pending.x11_to_logical(self.xwayland.scale),
            false => pending,
        };
        if let Some(scale) = pending.scale {
            surface.scale = scale;
        }
        let turned = pending.transform.is_some_and(|transform| {
            transform != std::mem::replace(&mut surface.transform, transform)
        });
        let recolored = pending
            .color
            .is_some_and(|color| color != std::mem::replace(&mut surface.color, color))
            | pending.chroma_offset.is_some_and(|offset| {
                offset != std::mem::replace(&mut surface.chroma_offset, offset)
            });
        let mut buffer_damage = pending.buffer_damage;
        if let Some(source) = pending.viewport_source
            && source != std::mem::replace(&mut surface.viewport_source, source)
            && std::mem::take(&mut surface.changed_beyond_crop)
        {
            buffer_damage.push(EVERYWHERE);
        }
        surface.changed_beyond_crop |=
            surface.viewport_source.is_some() && !pending.damage.is_empty();
        if let Some(destination) = pending.viewport_destination {
            surface.viewport_destination = destination;
        }
        let shows_changed = pending.shows.is_some_and(|shows| shows != surface.shows);
        if let Some(shows) = pending.shows {
            surface.shows = shows;
        }
        if let Some(tears) = pending.tears {
            surface.tears = tears;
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
        if let Some(opacity) = pending.glass_opacity {
            surface.glass_opacity = opacity;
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

        let transform = surface.transform;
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
                transform,
                surface.scale.max(1),
                surface.viewport_source,
                surface.viewport_destination,
            )
        });
        if let Some(mapping) = &mapping {
            surface.damage.extend(
                buffer_damage
                    .iter()
                    .map(|&rect| mapping.to_surface(rect))
                    .chain(pending.damage.iter().copied())
                    .filter(|rect| !rect.is_empty()),
            );
            if surface.damage.len() > Damage::CAPACITY {
                let compact: Damage = surface.damage.drain(..).collect();
                surface.damage.extend_from_slice(compact.regions());
            }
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
        self.describe_picture(id);
        if let (Some(before), Some(mapping)) = (before, mapping)
            && let Some(surface) = self.surfaces.get_mut(id)
            && surface.content.is_some_and(|now| {
                turned
                    || recolored
                    || (now.buffer_size, now.opaque) != (before.buffer_size, before.opaque)
            })
        {
            surface.damage = vec![mapping.whole()];
        }
        if let Some(surface) = self.surfaces.get_mut(id)
            && surface.standing == Standing::Hidden
            && before.is_none()
            && surface.content.is_some()
        {
            surface.standing = Standing::New;
        }
        self.apply_children(id, stack, children);
        self.role_committed(id, pending.role, detached);
        self.watch_playback(id);
        if shows_changed {
            self.window_state_changed(id);
        }
        if !self.captures.sessions.is_empty() {
            self.capture_committed(id);
        }
        self.unsettle(id);
        self.damaged = true;
    }

    pub(super) fn describe_picture(&mut self, id: &ObjectId) {
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        let Some(content) = &surface.content else {
            return;
        };
        let textures = &mut self.renderer.textures;
        let holds_video = textures.get(content.texture).format.video;
        if let Some(representation) = &surface.representation
            && surface.color.is_some_and(|color| !color.fits(holds_video))
        {
            representation.post_error(
                wp_color_representation_surface_v1::Error::PixelFormat,
                "the matrix coefficients don't fit the buffer's format",
            );
        }
        textures.orient(content.texture, content.laid(surface.transform));
        textures.code(content.texture, surface.video(content));
    }

    fn unsettle(&mut self, id: &ObjectId) {
        let Some(surface) = self
            .surfaces
            .get(id)
            .filter(|surface| surface.standing != Standing::Hidden)
        else {
            return;
        };
        for output in &mut self.outputs {
            output.settled &=
                !surface.outputs.is_empty() && !surface.outputs.contains(&output.key());
        }
    }

    fn apply_children(
        &mut self,
        id: &ObjectId,
        stack: Option<Vec<ObjectId>>,
        children: Vec<Child>,
    ) {
        if let Some(mut stack) = stack
            && let Some(surface) = self.surfaces.get_mut(id)
        {
            let current = std::mem::take(&mut surface.stack);
            stack.retain(|child| current.contains(child));
            for child in current {
                if !stack.contains(&child) {
                    stack.push(child);
                }
            }
            surface.stack = stack;
        }
        for child in children {
            if let Some(position) = child.position
                && let Some(surface) = self.surfaces.get_mut(&child.id)
                && let Some(subsurface) = &mut surface.subsurface
                && subsurface.parent == *id
            {
                subsurface.position = position;
            }
            if let Some(commit) = child.commit {
                self.apply(&child.id, commit);
                self.drain(&child.id);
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
