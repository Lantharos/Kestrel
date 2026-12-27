use crate::output::Output;
use crate::rect::Rect;
use crate::state::State;
use crate::windows::Window;
use wayland_server::backend::ObjectId;

impl State {
    pub(crate) fn set_fullscreen(&mut self, id: &ObjectId, fullscreen: bool, asked: Option<u32>) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let pinned = crate::confinement::kiosk() && !window.dialog();
        let fullscreen = fullscreen || pinned;
        let asked = if pinned {
            self.main_output().map(Output::key)
        } else {
            asked
        };
        let target = fullscreen
            .then(|| self.fullscreen_target(window, asked))
            .flatten();
        let output = target
            .and_then(|key| self.output(key))
            .map_or_else(Rect::default, Output::rect);
        let flips = window.fullscreen != fullscreen;
        let changes = flips || window.fullscreen_on != target;
        let frame = self.windows.frame(window, &self.surfaces);
        let maximized_area = (!fullscreen && window.maximized).then(|| {
            window.restore.map_or_else(
                || self.window_rects(window).1,
                |rect| self.output_rects_for(rect).1,
            )
        });
        let start = if flips {
            self.begin_morph(id, None)
        } else {
            None
        };
        let window = self.windows.window_mut(id).expect("checked above");
        if flips && fullscreen {
            window.player = window
                .geometry
                .and_then(|geometry| window.playback.player(geometry))
                .map(|player| player.translate(0, window.bar_height()));
        }
        let player = window.player;
        if flips && !fullscreen {
            window.player = None;
            if player.is_some() {
                window.playback.returned();
            }
        }
        if changes {
            window.fullscreen = fullscreen;
            window.fullscreen_on = target;
            if fullscreen {
                if window.restore.is_none() {
                    window.restore = Some(frame.unwrap_or_else(|| {
                        Rect::new(
                            window.position.0,
                            window.position.1,
                            window.size.0,
                            window.size.1,
                        )
                    }));
                }
                window.size = (output.width(), output.height());
                if window.mapped {
                    window.position = (output.x0, output.y0);
                }
            } else if let Some(area) = maximized_area {
                let bar = window.bar_height();
                window.position = (area.x0, area.y0 + bar);
                window.size = (area.width(), area.height() - bar);
            } else if let Some(restore) = window.restore.take() {
                window.size = (restore.width(), restore.height());
                window.position = (restore.x0, restore.y0);
            }
            self.sync_fullscreen_workspace(id);
            self.damaged = true;
            self.recovery.windows_changed();
            self.window_state_changed(id);
        }
        if self
            .windows
            .window(id)
            .is_some_and(|window| window.configured || window.mapped)
        {
            self.configure_window(id);
        }
        self.finish_resize(id, start, fullscreen, true, player);
    }

    pub(crate) fn refresh_fullscreen_outputs(&mut self) {
        let windows: Vec<_> = self
            .windows
            .stack
            .iter()
            .filter(|window| window.fullscreen && window.mapped)
            .map(|window| (window.surface.clone(), window.fullscreen_on))
            .collect();
        for (id, target) in windows {
            if target.is_some_and(|key| self.output(key).is_some()) {
                self.sync_fullscreen_workspace(&id);
            } else if let Some(output) = self.main_output() {
                self.set_fullscreen(&id, true, Some(output.key()));
            }
        }
    }

    fn fullscreen_target(&self, window: &Window, asked: Option<u32>) -> Option<u32> {
        let asked = asked.filter(|&key| self.output(key).is_some());
        let shown = || {
            if window.mapped {
                let rect = Rect::new(
                    window.position.0,
                    window.position.1,
                    window.size.0,
                    window.size.1,
                );
                self.output_for(rect)
            } else {
                let at = window
                    .requested
                    .map_or(self.seat.position, |(x, y)| (f64::from(x), f64::from(y)));
                self.output_at(at)
            }
        };
        asked.or_else(|| shown().map(Output::key))
    }
}
