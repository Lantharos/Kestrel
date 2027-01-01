use crate::access::Access;
use crate::activation::Activation;
use crate::backend::cursor::{Animation, Theme};
use crate::capture::Captures;
use crate::color::Color;
use crate::event_loop::{Faults, Pacing};
use crate::motion::Motions;
use crate::settings::{
    Animations, GlassChoice, GlassFeeds, OpenEdges, Palette, Scheme, SeeThrough, Settings,
};
use kestrel_protocols::motion::server::kestrel_motion_v1::KestrelMotionV1;
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1;

use wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1;
use wayland_server::DisplayHandle;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;

use crate::backend::{DisplayRequest, OutputInfo};
use crate::health::Health;
use crate::lock::Lock;
use crate::output::{Handoff, Layouts, Orientation, Output};
use crate::poller::Poller;
use crate::recovery::Recovery;
use crate::render::{Renderer, TextureId};
use crate::scene::{Flash, Scene, SoftwareCursor, TilePreview};
use crate::seat::{Idle, InputSources, Seat, Tablets};
use crate::shortcuts::Shortcuts;
use crate::surface::{Attached, DmabufBuffer, Surface};
use crate::timer::Timer;
use crate::trust::{Permitted, SecurityContexts};
use crate::wayland::DmabufFeedback;
use crate::wayland::alerts::Alerts;
use crate::wayland::capture::ScreenSharing;
use crate::wayland::shell::Foreign;
use crate::wayland::text::Text;
use crate::wayland::toplevels::OverlapWatch;
use crate::wayland::{DisplayManager, DisplayPower, Trials};
use crate::windows::{Launchers, Pings, Windows};
use crate::workspaces::Workspaces;
use crate::xwayland::Xwayland;

pub(crate) enum CursorRequest {
    CursorShape(u32),
    HideCursor,
    Surface,
}

pub(crate) struct State {
    pub(crate) toplevel_lists: Vec<ExtForeignToplevelListV1>,
    pub(crate) overlaps: Vec<OverlapWatch>,
    pub(crate) decoration_managers: usize,
    pub(crate) motions: Motions,
    pub(crate) glass_choice: GlassChoice,
    pub(crate) glass_feeds: GlassFeeds,
    pub(crate) power_saver: bool,
    pub(crate) palette: Palette,
    pub(crate) display: DisplayHandle,
    pub(crate) renderer: Renderer,
    pub(crate) poller: Poller,
    pub(crate) surfaces: HashMap<ObjectId, Surface>,
    pub(crate) dmabufs: HashMap<TextureId, Arc<DmabufBuffer>>,
    pub(crate) orphaned_textures: HashSet<TextureId>,
    pub(crate) dmabuf_feedback: DmabufFeedback,
    pub(crate) frame_fences: VecDeque<(u64, OwnedFd)>,
    pub(crate) frame_tokens: HashMap<u64, (u64, Duration)>,
    pub(crate) releases: Vec<(u64, WlBuffer)>,
    pub(crate) blockers: HashMap<u64, ObjectId>,
    pub(crate) hidden_pace: Timer,
    pub(crate) tandem_pace: Timer,
    pub(crate) syncobj_surfaces: HashMap<ObjectId, WpLinuxDrmSyncobjSurfaceV1>,
    pub(crate) damaged: bool,
    pub(crate) windows: Windows,
    pub(crate) launchers: Launchers,
    pub(crate) pings: Pings,
    pub(crate) alerts: Alerts,
    pub(crate) foreign: Foreign,
    pub(crate) screen_sharing: ScreenSharing,
    pub(crate) lock: Lock,
    pub(crate) visitor: Option<crate::confinement::Visitor>,
    pub(crate) seat: Seat,
    pub(crate) corners: crate::seat::Corners,
    pub(crate) tablets: Tablets,
    pub(crate) text: Text,
    pub(crate) shortcuts: Shortcuts,
    pub(crate) activation: Activation,
    pub(crate) idle: Idle,
    pub(crate) handoff: Handoff,
    pub(crate) outputs: Vec<Output>,
    pub(crate) layouts: Layouts,
    pub(crate) relight: crate::output::Relight,
    pub(crate) tones: crate::windows::Tones,
    pub(crate) withdrawn: crate::output::Withdrawn,
    pub(crate) orientation: Orientation,
    pub(crate) display_requests: Vec<DisplayRequest>,
    pub(crate) disabled_outputs: Vec<OutputInfo>,
    pub(crate) scanned: Vec<(u32, u64)>,
    pub(crate) held: Vec<(u64, Attached, u64)>,
    pub(crate) forgotten_buffers: Vec<u64>,
    pub(crate) display_managers: Vec<DisplayManager>,
    pub(crate) display_serial: u32,
    pub(crate) trials: Trials,
    pub(crate) scene: Scene,
    pub(crate) cursor_requests: Vec<CursorRequest>,
    pub(crate) cursor_moved: bool,
    pub(crate) cursor_on_plane: bool,
    pub(crate) software_cursor: Option<SoftwareCursor>,
    pub(crate) cursor_theme: Theme,
    pub(crate) cursor_animation: Animation,
    pub(crate) access: Access,
    pub(crate) running: bool,
    pub(crate) settings: Settings,
    pub(crate) scheme: Scheme,
    pub(crate) refresh_follows_fullscreen: bool,
    pub(crate) input_sources: InputSources,
    pub(crate) edge_tiling: bool,
    pub(crate) gapless_tiles: bool,
    pub(crate) rounded_windows: bool,
    pub(crate) open_edges: OpenEdges,
    pub(crate) tile_preview: TilePreview,
    pub(crate) flash: Flash,
    pub(crate) annotation: crate::scene::Annotation,
    pub(crate) xwayland: Xwayland,
    pub(crate) captures: Captures,
    pub(crate) remote: crate::remote::Remote,
    pub(crate) permitted: Permitted,
    pub(crate) security_contexts: SecurityContexts,
    pub(crate) recovery: Recovery,
    pub(crate) visuals: crate::visuals::Visuals,
    pub(crate) health: Health,
    pub(crate) faults: Faults,
    pub(crate) pacing: Pacing,
    pub(crate) color: Color,
    pub(crate) display_power: DisplayPower,
    pub(crate) workspaces: Workspaces,
    pub(crate) boards: crate::board::Boards,
    pub(crate) animations: Animations,
    pub(crate) motion_listeners: Vec<KestrelMotionV1>,
    pub(crate) see_through: SeeThrough,
    serial: u32,
    started: Instant,
}

impl State {
    pub(crate) fn new(
        display: DisplayHandle,
        renderer: Renderer,
        poller: Poller,
        settings: Settings,
        input_sources: InputSources,
        permitted: Permitted,
        recovery: Recovery,
    ) -> Result<Self, crate::Error> {
        let dmabuf_feedback = DmabufFeedback::new(&renderer)?;
        let seat = Seat::new(settings.keyboard_repeat());
        let (visuals, peer) = crate::visuals::Visuals::open()?;
        let idle = Idle::new(&settings)?;
        let health = Health::serve(
            idle.activity.clone(),
            seat.strikes.clone(),
            peer,
            recovery.writer.clone(),
        )?;
        let desktop = settings.desktop();
        Ok(Self {
            toplevel_lists: Vec::new(),
            overlaps: Vec::new(),
            decoration_managers: 0,
            motions: Motions::default(),
            glass_choice: settings.glass(),
            glass_feeds: GlassFeeds::follow()?,
            power_saver: false,
            palette: Palette::default(),
            display,
            renderer,
            poller,
            surfaces: HashMap::new(),
            dmabufs: HashMap::new(),
            orphaned_textures: HashSet::new(),
            dmabuf_feedback,
            frame_fences: VecDeque::new(),
            frame_tokens: HashMap::new(),
            releases: Vec::new(),
            blockers: HashMap::new(),
            hidden_pace: Timer::new()?,
            tandem_pace: Timer::new()?,
            syncobj_surfaces: HashMap::new(),
            damaged: true,
            windows: Windows::default(),
            launchers: Launchers::follow()?,
            pings: Pings::new()?,
            alerts: Alerts::default(),
            foreign: Foreign::default(),
            screen_sharing: ScreenSharing::default(),
            lock: Lock::default(),
            visitor: crate::confinement::Visitor::new()?,
            seat,
            corners: crate::seat::Corners::new(settings.hot_corners())?,
            tablets: Tablets::new(settings.pen()),
            text: Text::new()?,
            shortcuts: Shortcuts::new(&settings)?,
            activation: Activation::new()?,
            idle,
            handoff: Handoff::default(),
            outputs: Vec::new(),
            layouts: Layouts::load(),
            relight: crate::output::Relight::new()?,
            tones: crate::windows::Tones::new()?,
            withdrawn: crate::output::Withdrawn::new()?,
            orientation: Orientation::new(settings.orientation_locked())?,
            display_requests: Vec::new(),
            disabled_outputs: Vec::new(),
            scanned: Vec::new(),
            held: Vec::new(),
            forgotten_buffers: Vec::new(),
            display_managers: Vec::new(),
            display_serial: 0,
            trials: Trials::new()?,
            scene: Scene::default(),
            cursor_requests: Vec::new(),
            cursor_moved: true,
            cursor_on_plane: false,
            software_cursor: None,
            cursor_theme: Theme::load(&desktop.cursor_theme, desktop.cursor_size as u32),
            cursor_animation: Animation::new()?,
            access: Access::new(settings.access())?,
            running: true,
            scheme: settings.scheme(),
            refresh_follows_fullscreen: settings.refresh_follows_fullscreen(),
            input_sources,
            edge_tiling: settings.edge_tiling(),
            gapless_tiles: settings.gapless_tiles(),
            rounded_windows: settings.rounded_windows(),
            open_edges: settings.open_edges(),
            animations: settings.animations(),
            motion_listeners: Vec::new(),
            see_through: settings.see_through(),
            tile_preview: TilePreview::default(),
            flash: Flash::default(),
            boards: crate::board::Boards::new(&settings),
            annotation: Default::default(),
            settings,
            xwayland: Xwayland::default(),
            captures: Captures::default(),
            remote: crate::remote::Remote::default(),
            permitted,
            security_contexts: SecurityContexts::default(),
            recovery,
            health,
            faults: Faults::default(),
            pacing: Pacing::new()?,
            visuals,
            color: Color::default(),
            display_power: DisplayPower::default(),
            workspaces: Workspaces::new()?,

            serial: 0,
            started: Instant::now(),
        })
    }

    pub(crate) fn settings_changed(&mut self) {
        self.settings.drain();
        self.idle.configure(&self.settings);
        self.board_settings_changed();
        self.corners
            .set_enabled(&self.outputs, self.settings.hot_corners());
        self.shortcuts.reload(&self.settings);
        self.refresh_follows_fullscreen = self.settings.refresh_follows_fullscreen();
        self.edge_tiling = self.settings.edge_tiling();
        let gapless_tiles = self.settings.gapless_tiles();
        let rounded = self.settings.rounded_windows();
        let corners_changed = rounded != self.rounded_windows;
        let open_edges = self.settings.open_edges();
        if self.open_edges != open_edges {
            self.open_edges = open_edges;
            self.damaged = true;
        }
        if corners_changed || self.gapless_tiles != gapless_tiles {
            self.rounded_windows = rounded;
            self.damaged = true;
            self.gapless_tiles = gapless_tiles;
            let tiled: Vec<_> = self
                .windows
                .stack
                .iter()
                .filter(|window| window.mapped && (corners_changed || window.tile_output.is_some()))
                .map(|window| window.surface.clone())
                .collect();
            for id in tiled {
                self.configure_window(&id);
            }
        }
        self.set_animations(self.settings.animations());
        let scheme = self.settings.scheme();
        if scheme != self.scheme {
            self.scheme = scheme;
            self.damaged = true;
        }
        self.glass_choice_changed(self.settings.glass());
        let see_through = self.settings.see_through();
        if see_through != self.see_through {
            self.see_through = see_through;
            for output in &mut self.outputs {
                output.damage_all();
            }
            self.damaged = true;
        }
        self.x11_settings_changed();
        let desktop = self.settings.desktop();
        if self
            .cursor_theme
            .follow(&desktop.cursor_theme, desktop.cursor_size as u32)
        {
            self.cursor_moved = true;
        }
        self.access_settings_changed();
        let sources = self.settings.sources();
        self.input_sources.reload(sources);
        self.follow_input_methods();
        self.orientation_lock_changed();
        self.tablet_settings_changed();
    }

    pub(crate) fn session_active(&mut self, active: bool) {
        self.corners.cancel();
        self.cancel_click();
        if active {
            for output in &mut self.outputs {
                output.damage_all();
            }
            self.damaged = true;
            self.cursor_moved = true;
            if self.display_power.on {
                self.retry_displays();
            }
            self.set_display_power(true);
            self.idle.input();
        }
    }

    pub(crate) fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub(crate) fn now(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }
}
