use std::time::Duration;

use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;

use crate::render::TextureId;
use crate::state::State;
use crate::surface::{BufferData, Pending, Surface, SyncPoint};

#[derive(Default)]
pub(crate) struct Commit {
    pub(super) state: Pending,
    pub(super) stack: Option<Vec<ObjectId>>,
    pub(super) children: Vec<Child>,
}

pub(crate) struct Child {
    pub(super) id: ObjectId,
    pub(super) position: Option<(i32, i32)>,
    pub(super) commit: Option<Commit>,
}

pub(crate) struct Unshown {
    pub(super) buffer: WlBuffer,
    pub(super) release: Option<SyncPoint>,
    pub(super) blocker: Option<u64>,
}

impl Commit {
    pub(super) fn ready(&self, barrier: bool) -> bool {
        self.state.timing.target.is_none()
            && !(self.state.timing.wait && barrier)
            && !self.blocked()
    }

    pub(super) fn paced(&self, barrier: bool) -> bool {
        self.state.timing.target.is_some() || self.state.timing.wait && barrier
    }

    pub(crate) fn target(&self) -> Option<Duration> {
        self.state.timing.target
    }

    pub(super) fn reach_target(&mut self) {
        self.state.timing.target = None;
    }

    fn commits(&self) -> impl Iterator<Item = &Commit> {
        self.children
            .iter()
            .filter_map(|child| child.commit.as_ref())
    }

    fn commits_mut(&mut self) -> impl Iterator<Item = &mut Commit> {
        self.children
            .iter_mut()
            .filter_map(|child| child.commit.as_mut())
    }

    fn blocked(&self) -> bool {
        self.state.blocker.is_some() || self.commits().any(Self::blocked)
    }

    fn unblock(&mut self, token: u64) {
        self.state.blocker = self.state.blocker.filter(|&blocker| blocker != token);
        for commit in self.commits_mut() {
            commit.unblock(token);
        }
    }

    fn blockers(&self, tokens: &mut Vec<u64>) {
        tokens.extend(self.state.blocker);
        for commit in self.commits() {
            commit.blockers(tokens);
        }
    }

    fn contains(&self, id: &ObjectId) -> bool {
        self.children.iter().any(|child| {
            child
                .commit
                .as_ref()
                .is_some_and(|commit| child.id == *id || commit.contains(id))
        })
    }

    fn holds(&self, wanted: &dyn Fn(&WlBuffer) -> bool) -> bool {
        matches!(&self.state.buffer, Some(Some(buffer)) if wanted(buffer))
            || self.commits().any(|commit| commit.holds(wanted))
    }

    pub(super) fn merge(&mut self, newer: Self, unshown: &mut Vec<Unshown>) {
        self.state.merge(newer.state, unshown);
        if newer.stack.is_some() {
            self.stack = newer.stack;
        }
        for child in newer.children {
            let Some(known) = self.children.iter_mut().find(|known| known.id == child.id) else {
                self.children.push(child);
                continue;
            };
            known.position = child.position.or(known.position);
            match (&mut known.commit, child.commit) {
                (Some(older), Some(newer)) => older.merge(newer, unshown),
                (older @ None, newer) => *older = newer,
                (Some(_), None) => {}
            }
        }
    }

    fn take(&mut self, id: &ObjectId) -> Option<Self> {
        match self.children.iter().position(|child| child.id == *id) {
            Some(index) => self.children.swap_remove(index).commit,
            None => self.commits_mut().find_map(|commit| commit.take(id)),
        }
    }

    fn abandon(mut self, unshown: &mut Vec<Unshown>) {
        self.state.timing.discard();
        unshown.extend(self.state.take_buffer());
        for child in self.children {
            if let Some(commit) = child.commit {
                commit.abandon(unshown);
            }
        }
    }
}

impl Surface {
    pub(super) fn commits(&self) -> impl Iterator<Item = &Commit> {
        self.queue.iter().chain(&self.cached)
    }

    pub(super) fn commits_mut(&mut self) -> impl Iterator<Item = &mut Commit> {
        self.queue.iter_mut().chain(&mut self.cached)
    }

    pub(crate) fn children(&self) -> Vec<ObjectId> {
        let id = self.resource.id();
        self.stack
            .iter()
            .filter(|&child| *child != id)
            .cloned()
            .collect()
    }
}

impl State {
    pub(super) fn gather(
        &mut self,
        id: &ObjectId,
        synchronized: bool,
        commit: &mut Commit,
        unshown: &mut Vec<Unshown>,
    ) {
        let children = match self.surfaces.get(id) {
            Some(surface) => surface.children(),
            None => return,
        };
        for id in children {
            let Some(surface) = self.surfaces.get_mut(&id) else {
                continue;
            };
            let Some(subsurface) = &mut surface.subsurface else {
                continue;
            };
            let position = subsurface.pending_position.take();
            let mut held = None;
            if synchronized || subsurface.synchronized {
                let mut nested = Commit::default();
                let mut waiting = surface.queue.drain(..).chain(surface.cached.take());
                held = waiting.next().map(|mut first| {
                    waiting.for_each(|newer| first.merge(newer, unshown));
                    first
                });
                self.gather(&id, true, &mut nested, unshown);
                if !nested.children.is_empty() {
                    held.get_or_insert_default().merge(nested, unshown);
                }
            }
            if let Some(held) = &mut held {
                let timing = &mut held.state.timing;
                timing.wait = false;
                commit.state.timing.target = commit.state.timing.target.max(timing.target.take());
            }
            if position.is_some() || held.is_some() {
                commit.children.push(Child {
                    id,
                    position,
                    commit: held,
                });
            }
        }
    }

    pub(super) fn follow_blockers(&mut self, id: &ObjectId, commit: &Commit) {
        let mut tokens = Vec::new();
        commit.blockers(&mut tokens);
        for token in tokens {
            self.blockers.insert(token, id.clone());
        }
    }

    pub(crate) fn unblock(&mut self, token: u64) -> bool {
        let Some(id) = self.blockers.remove(&token) else {
            return false;
        };
        self.poller.forget(token);
        if let Some(surface) = self.surfaces.get_mut(&id) {
            for commit in surface.commits_mut() {
                commit.unblock(token);
            }
            self.drain(&id);
        }
        true
    }

    pub(super) fn held_by_parent(&self, id: &ObjectId) -> bool {
        self.ancestors(id)
            .any(|(_, surface)| surface.queue.iter().any(|commit| commit.contains(id)))
    }

    pub(crate) fn ancestors(&self, id: &ObjectId) -> impl Iterator<Item = (&ObjectId, &Surface)> {
        let above = |id: &ObjectId| {
            let parent = &self.surfaces.get(id)?.subsurface.as_ref()?.parent;
            Some((parent, self.surfaces.get(parent)?))
        };
        std::iter::successors(above(id), move |(parent, _)| above(parent))
    }

    pub(crate) fn take_back(&mut self, id: &ObjectId) -> Vec<ObjectId> {
        let above: Vec<ObjectId> = self
            .ancestors(id)
            .filter(|(_, surface)| surface.commits().any(|commit| commit.contains(id)))
            .map(|(parent, _)| parent.clone())
            .collect();
        for parent in &above {
            let taken: Vec<Commit> = self
                .surfaces
                .get_mut(parent)
                .into_iter()
                .flat_map(Surface::commits_mut)
                .filter_map(|commit| commit.take(id))
                .collect();
            for commit in taken.into_iter().rev() {
                self.follow_blockers(id, &commit);
                if let Some(surface) = self.surfaces.get_mut(id) {
                    surface.queue.push_front(commit);
                }
            }
        }
        above
    }

    pub(crate) fn settle(&mut self, id: &ObjectId) {
        if self.is_synchronized(id) {
            return;
        }
        let Some(surface) = self.surfaces.get_mut(id) else {
            return;
        };
        let cached = surface.cached.take();
        surface.queue.extend(cached);
        let children = surface.children();
        self.drain(id);
        for child in children {
            self.settle(&child);
        }
    }

    pub(super) fn abandon_commits(&mut self, surface: &mut Surface) {
        let mut unshown = Vec::new();
        for commit in surface.queue.drain(..).chain(surface.cached.take()) {
            commit.abandon(&mut unshown);
        }
        self.give_back(unshown);
    }

    pub(super) fn give_back(&mut self, unshown: Vec<Unshown>) {
        for Unshown {
            buffer,
            release,
            blocker,
        } in unshown
        {
            if let Some(token) = blocker {
                self.blockers.remove(&token);
                self.poller.forget(token);
            }
            if let Some(release) = release {
                if let Err(error) = release.timeline.signal(release.point) {
                    eprintln!("kestrel: release point: {error}");
                }
            } else if !self.in_use(&buffer) {
                buffer.release();
            }
            if let Some(BufferData::Dmabuf(dmabuf)) = buffer.data::<BufferData>() {
                self.retire_texture(dmabuf.texture);
            }
        }
    }

    fn in_use(&self, buffer: &WlBuffer) -> bool {
        self.releases.iter().any(|(_, known)| known == buffer)
            || self.held.iter().any(|(_, held, _)| held.buffer() == buffer)
            || self.surfaces.values().any(|surface| {
                surface
                    .attached
                    .as_ref()
                    .is_some_and(|attached| attached.buffer() == buffer)
                    || surface
                        .commits()
                        .any(|commit| commit.holds(&|known| known == buffer))
            })
    }

    pub(crate) fn retire_texture(&mut self, texture: TextureId) {
        if !self.orphaned_textures.contains(&texture) {
            return;
        }
        let shows = |buffer: &WlBuffer| matches!(buffer.data::<BufferData>(), Some(BufferData::Dmabuf(dmabuf)) if dmabuf.texture == texture);
        let used = self.scanned.iter().any(|&(_, key)| key == texture.raw())
            || self.surfaces.values().any(|surface| {
                surface
                    .content
                    .is_some_and(|content| content.texture == texture)
                    || surface.commits().any(|commit| commit.holds(&shows))
            });
        if !used {
            self.orphaned_textures.remove(&texture);
            self.dmabufs.remove(&texture);
            self.renderer.textures.remove(texture);
            self.forgotten_buffers.push(texture.raw());
        }
    }
}
