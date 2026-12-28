mod buffer;
mod commit;
pub(crate) mod damage;
mod destroy;
mod preview;
mod queue;
mod recover;
mod region;
mod state;
mod timing;

use std::collections::VecDeque;

use wayland_protocols::wp::color_representation::v1::server::wp_color_representation_surface_v1::WpColorRepresentationSurfaceV1;
use wayland_protocols::wp::fractional_scale::v1::server::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::server::wp_viewport::WpViewport;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_callback::WlCallback;
use wayland_server::protocol::wl_output::Transform;
use wayland_server::protocol::wl_surface::WlSurface;

pub(crate) use crate::wayland::Committed;
pub(crate) use crate::wayland::glass::Glass;
pub(crate) use buffer::{BufferData, DmabufBuffer, ShmBuffer, ShmPool};
pub(crate) use preview::WindowPreview;
pub(crate) use queue::Commit;
pub(crate) use region::Region;
pub(crate) use state::{
    Corner, DropSpec, Lens, Outline, Pending, PreviewChange, RoleChange, StatedColor, SyncPoint,
    ViewportSource,
};
pub(crate) use timing::{PendingTiming, Shown, Timing};

use crate::output::{bottom_up, oriented};
use crate::rect::Rect;
use crate::render::TextureId;
use crate::render::texture::Video;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    None,
    Subsurface,
    Toplevel,
    Popup,
    Layer,
    Decoration,
    Sheet,
    Lock,
    Cursor,
    DragIcon,
    InputPopup,
    Xwayland,
    Unmanaged,
}

#[derive(Clone, Copy)]
pub(crate) struct Content {
    pub(crate) texture: TextureId,
    pub(crate) buffer_size: (u32, u32),
    pub(crate) opaque: bool,
    pub(crate) bottom_up: bool,
}

impl Content {
    pub(super) fn laid(&self, transform: Transform) -> Transform {
        if self.bottom_up {
            bottom_up(transform)
        } else {
            transform
        }
    }
}

pub(crate) enum Attached {
    Shm(WlBuffer),
    Dmabuf {
        buffer: WlBuffer,
        release: Option<SyncPoint>,
    },
}

impl Attached {
    pub(crate) fn buffer(&self) -> &WlBuffer {
        match self {
            Self::Shm(buffer) | Self::Dmabuf { buffer, .. } => buffer,
        }
    }
}

pub(crate) struct Subsurface {
    pub(crate) parent: ObjectId,
    pub(crate) position: (i32, i32),
    pub(crate) pending_position: Option<(i32, i32)>,
    pub(crate) synchronized: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Shows {
    Unknown,
    Game,
    Media,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Standing {
    #[default]
    Hidden,
    New,
    Placed,
}

pub(crate) struct Surface {
    pub(crate) resource: WlSurface,
    pub(crate) viewport: Option<WpViewport>,
    pub(crate) committed: Committed,
    pub(crate) pending: Pending,
    pub(crate) cached: Option<Commit>,
    pub(crate) queue: VecDeque<Commit>,
    pub(crate) role: Role,
    pub(crate) content: Option<Content>,
    pub(crate) attached: Option<Attached>,
    pub(crate) shm_texture: Option<TextureId>,
    pub(crate) upload: Vec<Rect>,
    pub(crate) stalled: bool,
    pub(crate) scale: i32,
    pub(crate) transform: Transform,
    pub(crate) representation: Option<WpColorRepresentationSurfaceV1>,
    pub(crate) color: Option<StatedColor>,
    pub(crate) chroma_offset: Option<[f32; 2]>,
    pub(crate) viewport_source: Option<ViewportSource>,
    pub(crate) changed_beyond_crop: bool,
    pub(crate) viewport_destination: Option<(i32, i32)>,
    pub(crate) shows: Shows,
    pub(crate) tears: bool,
    pub(crate) tearing_control: bool,
    pub(crate) input: Option<Region>,
    pub(crate) opaque: Option<Region>,
    pub(crate) alpha: f32,
    pub(crate) alpha_modifier: bool,
    pub(crate) blur: Option<Region>,
    pub(crate) corners: Vec<Corner>,
    pub(crate) outlines: Vec<Outline>,
    pub(crate) lenses: Vec<Lens>,
    pub(crate) drop: Option<DropSpec>,
    pub(crate) glass_opacity: f32,
    pub(crate) window_previews: Vec<WindowPreview>,
    pub(crate) effect: bool,
    pub(crate) glass: Option<Glass>,
    pub(crate) damage: Vec<Rect>,
    pub(crate) callbacks: Vec<WlCallback>,
    pub(crate) offset: (i32, i32),
    pub(crate) subsurface: Option<Subsurface>,
    pub(crate) stack: Vec<ObjectId>,
    pub(crate) next_stack: Vec<ObjectId>,
    pub(crate) restacked: bool,
    pub(crate) standing: Standing,
    pub(crate) outputs: Vec<u32>,
    pub(crate) scale_120: u32,
    pub(crate) board_scale: f32,
    pub(crate) fractional_scale: Option<WpFractionalScaleV1>,
    pub(crate) timing: Timing,
    pub(crate) xwayland: bool,
    pub(crate) upscaled: bool,
}

impl Surface {
    pub(crate) fn new(resource: WlSurface, xwayland: bool) -> Self {
        let id = resource.id();
        Self {
            resource,
            viewport: None,
            committed: Committed::default(),
            pending: Pending::default(),
            cached: None,
            queue: VecDeque::new(),
            role: Role::None,
            content: None,
            attached: None,
            shm_texture: None,
            upload: Vec::new(),
            stalled: false,
            scale: 1,
            transform: Transform::Normal,
            representation: None,
            color: None,
            chroma_offset: None,
            viewport_source: None,
            changed_beyond_crop: false,
            viewport_destination: None,
            shows: Shows::Unknown,
            tears: false,
            tearing_control: false,
            input: None,
            opaque: None,
            alpha: 1.0,
            alpha_modifier: false,
            blur: None,
            corners: Vec::new(),
            outlines: Vec::new(),
            lenses: Vec::new(),
            drop: None,
            glass_opacity: 1.0,
            window_previews: Vec::new(),
            effect: false,
            glass: None,
            damage: Vec::new(),
            callbacks: Vec::new(),
            offset: (0, 0),
            subsurface: None,
            stack: vec![id.clone()],
            next_stack: vec![id],
            restacked: false,
            standing: Standing::default(),
            outputs: Vec::new(),
            scale_120: 0,
            board_scale: 1.,
            fractional_scale: None,
            timing: Timing::default(),
            xwayland,
            upscaled: false,
        }
    }

    fn video(&self, content: &Content) -> Video {
        Video::new(
            content.buffer_size.1,
            self.color.and_then(StatedColor::coding),
            self.chroma_offset,
        )
    }

    pub(crate) fn size(&self) -> Option<(i32, i32)> {
        let content = self.content?;
        if let Some(destination) = self.viewport_destination {
            return Some(destination);
        }
        if let Some(source) = self.viewport_source {
            return Some((source.width as i32, source.height as i32));
        }
        let scale = self.scale.max(1) as u32;
        let (width, height) = oriented(self.transform, content.buffer_size);
        Some(((width / scale) as i32, (height / scale) as i32))
    }

    pub(crate) fn source(&self) -> [f32; 4] {
        let Some(content) = self.content else {
            return [0.0, 0.0, 1.0, 1.0];
        };
        let Some(source) = self.viewport_source else {
            return [0.0, 0.0, 1.0, 1.0];
        };
        let scale = f64::from(self.scale.max(1));
        let (width, height) = oriented(self.transform, content.buffer_size);
        let (width, height) = (f64::from(width), f64::from(height));
        [
            (source.x * scale / width) as f32,
            (source.y * scale / height) as f32,
            (source.width * scale / width) as f32,
            (source.height * scale / height) as f32,
        ]
    }

    pub(crate) fn accepts_input(&self, x: f64, y: f64) -> bool {
        let Some((width, height)) = self.size() else {
            return false;
        };
        Rect::new(0, 0, width, height).contains(x, y)
            && self
                .input
                .as_ref()
                .is_none_or(|region| region.contains(x, y))
    }
}
