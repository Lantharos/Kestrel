use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};

use crate::Error;
use crate::backend::{Event, TouchEvent};

const MILLI: u64 = 1000;
const FRESH: u64 = 1500 * MILLI;
const SETTLING: u64 = 4500 * MILLI;
const SETTLING_HOLD: u64 = 450 * MILLI;
const EDGE_HOLD: u64 = 150 * MILLI;
const LONE_HOLD: u64 = 80 * MILLI;
const PAIR_WINDOW: u64 = 80 * MILLI;
const PAIR_HOLD: u64 = 500 * MILLI;

const ZONE_BEHIND_MM: f64 = 50.0;
const ZONE_AHEAD_MM: f64 = 140.0;
const ZONE_ABOVE_MM: f64 = 45.0;
const ZONE_BELOW_MM: f64 = 95.0;
const EDGE_MM: f64 = 20.0;
const CROWD_MM: f64 = 50.0;
const DRAG_MM: f64 = 6.0;
const STILL_MM: f64 = 2.0;
const PAIR_MIN_MM: f64 = 10.0;
const PAIR_MAX_MM: f64 = 70.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Dropped,
    AtEdge,
    Settling,
    Lone,
    Paired,
}

struct Screen {
    group: u64,
    size_mm: (f64, f64),
}

struct Pen {
    group: u64,
    near: bool,
    position: (f64, f64),
    left: u64,
}

struct Held {
    partner: Option<i32>,
    begin: u64,
    verdict: Verdict,
    start_mm: (f64, f64),
    size_mm: (f64, f64),
    travel_mm: f64,
    ended: bool,
    events: Vec<(u64, TouchEvent)>,
    deadline: Option<u64>,
}

impl Held {
    fn millimetres(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (x * self.size_mm.0, y * self.size_mm.1)
    }
}

pub(crate) struct Palm {
    timer: OwnedFd,
    pub(super) left_hand: bool,
    screens: HashMap<u64, Screen>,
    pen: Option<Pen>,
    held: HashMap<i32, Held>,
}

impl Palm {
    pub(super) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            left_hand: false,
            screens: HashMap::new(),
            pen: None,
            held: HashMap::new(),
        })
    }

    pub(super) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.as_fd()
    }

    pub(super) fn touchscreen_added(&mut self, id: u64, group: u64, size_mm: Option<(f64, f64)>) {
        if let Some(size_mm) = size_mm {
            self.screens.insert(id, Screen { group, size_mm });
        }
    }

    pub(super) fn touchscreen_removed(&mut self, id: u64) {
        self.screens.remove(&id);
    }

    pub(super) fn pen_near(&mut self, group: u64, near: bool, time: u64) {
        if !near {
            if let Some(pen) = self.pen.as_mut().filter(|pen| pen.group == group) {
                pen.near = false;
                pen.left = time;
            }
            return;
        }
        let position = self.pen.as_ref().map_or((0.0, 0.0), |pen| pen.position);
        self.pen = Some(Pen {
            group,
            near: true,
            position,
            left: time,
        });
        let slots: Vec<i32> = self.held.keys().copied().collect();
        for slot in slots {
            self.drop(slot);
        }
        self.rearm();
    }

    pub(super) fn pen_moved(&mut self, group: u64, position: (f64, f64)) {
        if let Some(pen) = self.pen.as_mut().filter(|pen| pen.group == group) {
            pen.position = position;
        }
    }

    pub(super) fn touch(
        &mut self,
        device: u64,
        time: u64,
        event: TouchEvent,
        events: &mut Vec<Event>,
    ) {
        if self.pen.is_none() {
            return events.push(Event::Touch(event));
        }
        let taken = match event {
            TouchEvent::Down { slot, .. } => {
                self.finish(slot, events);
                self.judge(device, time, event)
            }
            TouchEvent::Motion { slot, x, y, .. } => self.follow(slot, time, event, (x, y), events),
            TouchEvent::Up { slot, .. } => self.end(slot, time, event, events),
            TouchEvent::Cancel => {
                self.held.clear();
                false
            }
            TouchEvent::Frame => false,
        };
        if !taken {
            events.push(Event::Touch(event));
        }
        self.rearm();
    }

    pub(super) fn expired(&mut self, events: &mut Vec<Event>) {
        let mut buffer = [0u8; 8];
        let _ = rustix::io::read(&self.timer, &mut buffer);
        let now = now();
        let due: Vec<i32> = self
            .held
            .iter()
            .filter(|(_, held)| held.deadline.is_some_and(|deadline| deadline <= now))
            .map(|(&slot, _)| slot)
            .collect();
        for slot in due {
            let Some(held) = self.held.get_mut(&slot) else {
                continue;
            };
            held.deadline = None;
            match held.verdict {
                Verdict::Paired => self.drop_pair(slot),
                Verdict::Lone => self.drop(slot),
                Verdict::AtEdge if held.travel_mm > STILL_MM => self.drop(slot),
                _ => self.let_through(slot, events),
            }
        }
        self.rearm();
    }

    fn judge(&mut self, device: u64, time: u64, event: TouchEvent) -> bool {
        let (TouchEvent::Down { slot, x, y, .. }, Some(pen), Some(screen)) =
            (&event, &self.pen, self.screens.get(&device))
        else {
            return false;
        };
        let since_pen = if pen.near {
            0
        } else {
            time.saturating_sub(pen.left)
        };
        if since_pen > SETTLING || pen.group != screen.group {
            return false;
        }
        let size_mm = screen.size_mm;
        let start_mm = (x * size_mm.0, y * size_mm.1);
        let pen_mm = (pen.position.0 * size_mm.0, pen.position.1 * size_mm.1);
        let ahead = start_mm.0 - pen_mm.0;
        let below = start_mm.1 - pen_mm.1;
        let fresh = since_pen < FRESH;
        let partner = self.waiting_partner(time, start_mm);
        let verdict = if partner.is_some() {
            Verdict::Paired
        } else if self.crowds_a_palm(start_mm) {
            Verdict::Dropped
        } else if self.in_zone(ahead, below, 0.0) {
            if fresh {
                Verdict::Lone
            } else {
                Verdict::Settling
            }
        } else if fresh && self.in_zone(ahead, below, EDGE_MM) {
            Verdict::AtEdge
        } else {
            return false;
        };
        let slot = *slot;
        let mut held = Held {
            partner,
            begin: time,
            verdict,
            start_mm,
            size_mm,
            travel_mm: 0.0,
            ended: false,
            events: Vec::new(),
            deadline: None,
        };
        if verdict != Verdict::Dropped {
            held.events.push((time, event));
            held.deadline = Some(
                time + match verdict {
                    Verdict::Paired => PAIR_HOLD,
                    Verdict::AtEdge => EDGE_HOLD,
                    Verdict::Lone => LONE_HOLD,
                    _ => SETTLING_HOLD,
                },
            );
        }
        if let Some(partner) = partner.and_then(|partner| self.held.get_mut(&partner)) {
            partner.deadline = None;
            partner.verdict = Verdict::Paired;
            partner.partner = Some(slot);
        }
        self.held.insert(slot, held);
        true
    }

    fn follow(
        &mut self,
        slot: i32,
        time: u64,
        event: TouchEvent,
        position: (f64, f64),
        events: &mut Vec<Event>,
    ) -> bool {
        let Some(held) = self.held.get_mut(&slot) else {
            return false;
        };
        if held.verdict == Verdict::Dropped {
            return true;
        }
        held.events.push((time, event));
        let (x, y) = held.millimetres(position);
        held.travel_mm = held
            .travel_mm
            .max((x - held.start_mm.0).hypot(y - held.start_mm.1));
        match held.verdict {
            Verdict::AtEdge if held.travel_mm >= DRAG_MM => self.let_through(slot, events),
            Verdict::Paired => self.judge_pair(slot, events),
            _ => {}
        }
        true
    }

    fn end(&mut self, slot: i32, time: u64, event: TouchEvent, events: &mut Vec<Event>) -> bool {
        let Some(held) = self.held.get_mut(&slot) else {
            return false;
        };
        if held.verdict == Verdict::Dropped {
            self.held.remove(&slot);
            return true;
        }
        held.events.push((time, event));
        held.ended = true;
        match held.verdict {
            Verdict::AtEdge => self.let_through(slot, events),
            Verdict::Paired => self.drop_pair(slot),
            _ => {}
        }
        true
    }

    fn finish(&mut self, slot: i32, events: &mut Vec<Event>) {
        match self.held.get(&slot).map(|held| held.verdict) {
            Some(Verdict::AtEdge | Verdict::Settling) => self.let_through(slot, events),
            Some(_) => {
                self.held.remove(&slot);
            }
            None => {}
        }
    }

    fn in_zone(&self, ahead: f64, below: f64, grow: f64) -> bool {
        let ahead = if self.left_hand { -ahead } else { ahead };
        (-ZONE_BEHIND_MM - grow..=ZONE_AHEAD_MM + grow).contains(&ahead)
            && (-ZONE_ABOVE_MM - grow..=ZONE_BELOW_MM + grow).contains(&below)
    }

    fn waiting_partner(&self, time: u64, start_mm: (f64, f64)) -> Option<i32> {
        self.held
            .iter()
            .find(|(_, held)| {
                let apart = (held.start_mm.0 - start_mm.0).hypot(held.start_mm.1 - start_mm.1);
                !matches!(held.verdict, Verdict::Dropped | Verdict::Paired)
                    && !held.ended
                    && time.saturating_sub(held.begin) <= PAIR_WINDOW
                    && (PAIR_MIN_MM..=PAIR_MAX_MM).contains(&apart)
            })
            .map(|(&slot, _)| slot)
    }

    fn crowds_a_palm(&mut self, start_mm: (f64, f64)) -> bool {
        let crowded: Vec<i32> = self
            .held
            .iter()
            .filter(|(_, held)| {
                (held.start_mm.0 - start_mm.0).hypot(held.start_mm.1 - start_mm.1) <= CROWD_MM
            })
            .map(|(&slot, _)| slot)
            .collect();
        for &slot in &crowded {
            self.drop(slot);
        }
        !crowded.is_empty()
    }

    fn judge_pair(&mut self, slot: i32, events: &mut Vec<Event>) {
        let Some(partner) = self.partner_of(slot) else {
            return self.drop(slot);
        };
        let moved = |slot| {
            self.held
                .get(&slot)
                .is_some_and(|held| held.travel_mm >= DRAG_MM)
        };
        if moved(slot) && moved(partner) {
            let (first, second) = if self.held[&slot].begin <= self.held[&partner].begin {
                (slot, partner)
            } else {
                (partner, slot)
            };
            self.let_pair_through(first, second, events);
        }
    }

    fn partner_of(&self, slot: i32) -> Option<i32> {
        let partner = self.held.get(&slot)?.partner?;
        let held = self.held.get(&partner)?;
        (held.verdict == Verdict::Paired && held.partner == Some(slot)).then_some(partner)
    }

    fn drop(&mut self, slot: i32) {
        let Some(held) = self.held.get_mut(&slot) else {
            return;
        };
        held.deadline = None;
        held.verdict = Verdict::Dropped;
        held.events.clear();
        if held.ended {
            self.held.remove(&slot);
        }
    }

    fn drop_pair(&mut self, slot: i32) {
        let partner = self.partner_of(slot);
        self.drop(slot);
        if let Some(partner) = partner {
            self.drop(partner);
        }
    }

    fn let_through(&mut self, slot: i32, events: &mut Vec<Event>) {
        if let Some(held) = self.held.remove(&slot) {
            deliver(held.events, events);
        }
    }

    fn let_pair_through(&mut self, first: i32, second: i32, events: &mut Vec<Event>) {
        let (Some(first), Some(second)) = (self.held.remove(&first), self.held.remove(&second))
        else {
            return;
        };
        let mut merged: Vec<(u64, TouchEvent)> = first.events;
        merged.extend(second.events);
        merged.sort_by_key(|(time, _)| *time);
        deliver(merged, events);
    }

    fn rearm(&self) {
        let next = self.held.values().filter_map(|held| held.deadline).min();
        let value = next.map_or(
            Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            |deadline| Timespec {
                tv_sec: (deadline / 1_000_000) as i64,
                tv_nsec: ((deadline % 1_000_000) * 1000) as i64,
            },
        );
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: value,
        };
        let _ = timerfd_settime(&self.timer, TimerfdTimerFlags::ABSTIME, &spec);
    }
}

fn deliver(held: Vec<(u64, TouchEvent)>, events: &mut Vec<Event>) {
    for (_, event) in held {
        events.push(Event::Touch(event));
        events.push(Event::Touch(TouchEvent::Frame));
    }
}

fn now() -> u64 {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    time.tv_sec as u64 * 1_000_000 + time.tv_nsec as u64 / 1000
}
