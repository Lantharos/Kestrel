mod display;
mod fullscreen;
mod keys;
mod scroll;
mod slide;
mod swipe;
mod tandem;
mod tracker;

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use kestrel_protocols::workspaces::server::kestrel_workspace_manager_v1::KestrelWorkspaceManagerV1;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use wayland_server::backend::ObjectId;

pub(crate) use keys::{WorkspaceKey, read as read_keys};
pub(crate) use scroll::Scroll;
pub(crate) use slide::Slide;
use swipe::Swipe;

use crate::Error;
use crate::rect::Rect;
use crate::state::State;
use crate::windows::Window;

const POINTED_HOLD: Duration = Duration::from_millis(683);

pub(crate) struct Workspaces {
    pub(crate) agent_scopes: std::collections::HashSet<String>,
    pub(crate) ids: Vec<u64>,
    pub(crate) active: u64,
    fullscreen: Vec<fullscreen::Fullscreen>,
    next: u64,
    pub(crate) managers: Vec<KestrelWorkspaceManagerV1>,
    told: (usize, usize),
    prepended: bool,
    held_until: Option<Instant>,
    grace: Vec<(u64, Instant)>,
    timer: OwnedFd,
    pub(crate) board_scale: Option<Instant>,
    pub(crate) slide: Option<Slide>,
    pub(crate) moving: Option<ObjectId>,
    pub(crate) scroll: Scroll,
    swipe: Option<Swipe>,
    pub(crate) dirty: bool,
}

impl Workspaces {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            agent_scopes: Default::default(),
            ids: vec![1],
            active: 1,
            fullscreen: Vec::new(),
            next: 2,
            managers: Vec::new(),
            told: (1, 0),
            prepended: false,
            held_until: None,
            grace: Vec::new(),
            board_scale: None,
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            slide: None,
            moving: None,
            scroll: Scroll::default(),
            swipe: None,
            dirty: true,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.as_fd()
    }

    pub(crate) fn index_of(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|&known| known == id)
    }

    pub(crate) fn active_index(&self) -> usize {
        self.index_of(self.active).unwrap_or(0)
    }

    fn create(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn held(&self) -> bool {
        self.slide.is_some() || self.held_until.is_some() || self.swipe.is_some()
    }

    pub(crate) fn defer_board_scale(&mut self) {
        self.board_scale = Some(Instant::now() + Duration::from_millis(160));
        self.arm()
    }
    fn arm(&self) {
        let wait = self
            .grace
            .iter()
            .map(|&(_, until)| until)
            .chain(self.held_until)
            .chain(self.board_scale)
            .min()
            .map_or(Duration::ZERO, |until| {
                until
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1))
            });
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec::try_from(wait).expect("workspace waits fit a timespec"),
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec)
            .expect("the workspace timer can always be armed");
    }

    fn keep_for(&mut self, workspace: u64, wait: Duration) {
        self.grace.push((workspace, Instant::now() + wait));
        self.arm();
    }

    fn hold(&mut self) {
        self.held_until = Some(Instant::now() + POINTED_HOLD);
        self.arm();
    }
}

impl State {
    pub(crate) fn workspaces_timer(&mut self) {
        let mut expirations = [0; 8];
        let _ = rustix::io::read(&self.workspaces.timer, &mut expirations);
        let now = Instant::now();
        let workspaces = &mut self.workspaces;
        if workspaces.board_scale.is_some_and(|at| at <= now) {
            workspaces.board_scale = None;
            self.damaged = true;
            self.boards.refresh_scale = true;
        }
        workspaces.grace.retain(|&(_, until)| until > now);
        if workspaces.held_until.is_some_and(|until| until <= now) {
            workspaces.held_until = None;
            workspaces.prepended = false;
        }
        workspaces.arm();
        workspaces.dirty = true;
    }

    pub(crate) fn everywhere(&self, window: &Window) -> bool {
        window.sticky
            || self.windows.ancestors(window).any(|parent| parent.sticky)
            || (!window.tandem && window.tandem_home.is_none() && !self.on_main_output(window))
    }

    fn on_main_output(&self, window: &Window) -> bool {
        let Some(main) = self.main_output().map(|output| output.key()) else {
            return true;
        };
        self.window_output(window) == Some(main)
    }

    fn window_output(&self, window: &Window) -> Option<u32> {
        if let Some(key) = window
            .fullscreen_on
            .filter(|&key| self.output(key).is_some())
        {
            return Some(key);
        }
        if let Some(key) = window.tile_output
            && self.output(key).is_some()
        {
            return Some(key);
        }
        let rect = match window.restore {
            Some(restore) if window.maximized || window.fullscreen => restore,
            _ => self
                .windows
                .frame(window, &self.surfaces)
                .unwrap_or_else(|| Rect::new(window.position.0, window.position.1, 1, 1)),
        };
        self.output_for(rect).map(|output| output.key())
    }

    pub(crate) fn restore_workspace(&mut self, id: &ObjectId, index: usize, sticky: bool) {
        let index = index.min(99);
        while index >= self.workspaces.desktops().count() {
            let workspace = self.workspaces.create();
            self.workspaces.ids.push(workspace);
            self.workspaces.keep_for(workspace, tracker::GRACE);
        }
        if let Some(window) = self.windows.window_mut(id) {
            window.workspace = self
                .workspaces
                .desktops()
                .nth(index)
                .expect("restored desktop");
            window.sticky = sticky;
            self.workspaces.dirty = true;
        }
    }

    pub(crate) fn adopt_window(&mut self, id: &ObjectId) {
        let active = self.workspaces.active;
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let tandem = window.listing.app_id == "com.lantharos.Tandem"
            && window.pid.is_some_and(|pid| {
                use std::os::unix::fs::MetadataExt;
                std::fs::metadata(format!("/proc/{pid}/exe")).is_ok_and(|peer| {
                    std::fs::metadata("/proc/self/exe")
                        .is_ok_and(|us| peer.dev() == us.dev() && peer.ino() == us.ino())
                })
            });
        let agent = !tandem
            && !self.workspaces.agent_scopes.is_empty()
            && window.pid.is_some_and(|pid| {
                std::fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|groups| {
                    groups
                        .lines()
                        .filter_map(|s| s.strip_prefix("0::"))
                        .any(|group| {
                            self.workspaces
                                .agent_scopes
                                .iter()
                                .any(|scope| std::path::Path::new(group).starts_with(scope))
                        })
                })
            });
        let workspace = if agent {
            self.agent_workspace()
        } else if tandem {
            let workspace = self.workspaces.create();
            self.workspaces.ids.push(workspace);
            workspace
        } else {
            window
                .parent
                .as_ref()
                .and_then(|parent| self.windows.window(parent))
                .map(|parent| parent.workspace)
                .or_else(|| self.launch_workspace(&window.listing.app_id))
                .filter(|workspace| self.workspaces.index_of(*workspace).is_some())
                .unwrap_or_else(|| self.workspaces.home(active))
        };
        let follow = workspace != active
            && workspace == self.workspaces.home(active)
            && self.may_focus_new(id);
        let window = self.windows.window_mut(id).expect("checked above");
        window.tandem_home = agent.then_some(active);
        window.tandem = tandem;
        window.workspace = workspace;
        window.away = !window.sticky && workspace != active;
        if follow {
            self.come_to_workspace(id);
        }
        self.workspaces.dirty = true;
    }

    pub(crate) fn window_left_workspace(&mut self, id: &ObjectId) {
        if let Some(window) = self.windows.window(id)
            && self.workspaces.home(window.workspace) == window.workspace
            && window.parent.is_some()
            && window.mapped
        {
            let workspace = window.workspace;
            self.workspaces.keep_for(workspace, tracker::GRACE);
        }
        self.workspaces.dirty = true;
    }

    pub(crate) fn sync_workspaces(&mut self) {
        self.workspaces.dirty = false;
        if self.workspaces.slide.is_none() {
            self.remove_closed_spaces();
        }
        let active = self.workspaces.active;
        let places: Vec<(bool, u32)> = self
            .windows
            .stack
            .iter()
            .map(|window| (self.everywhere(window), self.neighbours(window)))
            .collect();
        let mut refocus = false;
        for (window, &(everywhere, _)) in self.windows.stack.iter_mut().zip(&places) {
            if !window.mapped {
                continue;
            }
            if everywhere {
                window.workspace = active;
            }
            let away = window.workspace != active;
            refocus |= window.away != away && window.mapped;
            window.away = away;
        }
        if !self.workspaces.held() {
            self.check_workspaces();
        }
        self.tell_windows(&places);
        self.sync_work_areas();
        self.tell_workspaces();
        if refocus {
            self.refocus();
            self.damaged = true;
        }
    }

    pub(crate) fn switch_workspace(&mut self, index: usize, pointed: bool) {
        if let Some(&target) = self.workspaces.ids.get(index)
            && target != self.workspaces.active
        {
            let from = self.workspaces.active_index();
            self.workspaces.moving = None;
            self.workspaces.active = target;
            self.boards.active = false;
            self.slide_between(from, index);
            self.sync_workspaces();
        }
        if pointed {
            self.workspaces.hold();
            let (active, count) = (
                self.workspaces.active_index() as u32,
                self.workspaces.ids.len() as u32,
            );
            for manager in &self.workspaces.managers {
                manager.pointed(active, count);
            }
        }
    }

    pub(crate) fn move_window_to_workspace(&mut self, id: &ObjectId, index: usize) {
        let Some(&target) = self.workspaces.ids.get(index) else {
            return;
        };
        let id = &self.windows.blocked_by(id);
        if target != self.workspaces.home(target)
            || self
                .windows
                .window(id)
                .is_none_or(|window| window.fullscreen || self.everywhere(window))
        {
            return;
        }
        self.move_family(id, target);
        let window = self.windows.window_mut(id).expect("checked above");
        if window.tandem_home.take().is_some() {
            self.window_state_changed(id);
        }
        self.sync_workspaces();
        self.damaged = true;
    }

    pub(crate) fn set_sticky(&mut self, id: &ObjectId, sticky: bool) {
        let active = self.workspaces.active;
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.sticky == sticky || window.fullscreen {
            return;
        }
        window.sticky = sticky;
        window.workspace = active;
        self.window_state_changed(id);
        self.sync_workspaces();
    }

    pub(crate) fn come_to_workspace(&mut self, id: &ObjectId) {
        let Some(index) = self
            .windows
            .window(id)
            .filter(|window| window.mapped && !self.everywhere(window))
            .and_then(|window| self.workspaces.index_of(window.workspace))
        else {
            return;
        };
        self.switch_workspace(index, false);
    }

    fn tell_windows(&mut self, places: &[(bool, u32)]) {
        let ids = &self.workspaces.ids;
        for (window, &(everywhere, neighbours)) in self.windows.stack.iter_mut().zip(places) {
            let index = if everywhere {
                -1
            } else {
                ids.iter()
                    .position(|&id| id == window.workspace)
                    .map_or(-1, |index| index as i32)
            };
            if window.told == Some((index, neighbours)) {
                continue;
            }
            window.told = Some((index, neighbours));
            window.listing.controls.send_place(index, neighbours);
        }
    }

    fn tell_workspaces(&mut self) {
        let told = (self.workspaces.ids.len(), self.workspaces.active_index());
        if told == self.workspaces.told {
            return;
        }
        self.workspaces.told = told;
        for manager in &self.workspaces.managers {
            manager.workspaces(told.0 as u32, told.1 as u32);
        }
    }

    fn neighbours(&self, window: &Window) -> u32 {
        let Some(own) = self
            .window_output(window)
            .and_then(|key| self.output(key))
            .map(|output| output.rect())
        else {
            return 0;
        };
        self.outputs
            .iter()
            .map(|output| output.rect())
            .filter(|&other| other != own)
            .map(|other| direction_to(own, other))
            .fold(0, |mask, direction| mask | direction)
    }
}

pub(crate) const UP: u32 = 1;
pub(crate) const DOWN: u32 = 2;
pub(crate) const LEFT: u32 = 4;
pub(crate) const RIGHT: u32 = 8;

pub(crate) fn direction_to(from: Rect, to: Rect) -> u32 {
    let across = to.y0 < from.y1 && from.y0 < to.y1;
    let along = to.x0 < from.x1 && from.x0 < to.x1;
    if across && to.x1 == from.x0 {
        LEFT
    } else if across && to.x0 == from.x1 {
        RIGHT
    } else if along && to.y1 == from.y0 {
        UP
    } else if along && to.y0 == from.y1 {
        DOWN
    } else {
        0
    }
}
