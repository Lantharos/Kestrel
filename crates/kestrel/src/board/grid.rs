use crate::{
    Error,
    rect::Rect,
    render::texture::{ClientFormat, ShmUpload},
    scene::Element,
    settings::Scheme,
    state::State,
};
use wayland_server::backend::ObjectId;

const SIDE: i32 = 512;
const GAP: i32 = 32;

impl State {
    pub(crate) fn prepare_board_grid(&mut self) -> Result<(), Error> {
        if !self.boards.active || self.boards.grid.is_some() {
            return Ok(());
        }
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24")).expect("ARGB8888");
        let texture = self
            .renderer
            .create_shm_texture((SIDE as u32, SIDE as u32), format)?;
        let mut pixels = vec![0u8; (SIDE * SIDE * 4) as usize];
        for y in (GAP / 2..SIDE).step_by(GAP as usize) {
            for x in (GAP / 2..SIDE).step_by(GAP as usize) {
                for dy in -2..2 {
                    for dx in -2..2 {
                        let offset = ((y + dy) * SIDE + x + dx) as usize * 4;
                        let distance = (dx as f32 + 0.5).hypot(dy as f32 + 0.5);
                        let alpha = ((1.75 - distance).clamp(0., 1.) * 255.) as u8;
                        pixels[offset..offset + 4].fill(alpha);
                    }
                }
            }
        }
        self.renderer.begin()?;
        self.renderer.upload(
            texture,
            &ShmUpload {
                pixels: &pixels,
                stride: (SIDE * 4) as u32,
                damage: &[Rect::new(0, 0, SIDE, SIDE)],
            },
        )?;
        self.boards.grid = Some(texture);
        Ok(())
    }

    pub(crate) fn push_board_grid(&self, elements: &mut Vec<Element>) {
        if !self.boards.active {
            return;
        }
        let Some(texture) = self.boards.grid else {
            return;
        };
        let canvas = &self.boards.spaces[&self.workspaces.active];
        let view = canvas.shown_view;
        let screen = canvas.viewport;
        let spacing = GAP as f32 * 2f32.powf(view.scale.log2().rem_euclid(1.));
        let side = (spacing * (SIDE / GAP) as f32).round() as i32;
        let origin = |offset: f32, edge: i32| {
            edge + ((offset - edge as f32).rem_euclid(spacing) - spacing).round() as i32
        };
        let mut lane = 0;
        for y in (origin(view.y, screen.y0)..screen.y1).step_by(side as usize) {
            for x in (origin(view.x, screen.x0)..screen.x1).step_by(side as usize) {
                let rect = Rect::new(x, y, side, side).intersect(screen);
                let uv = |n: i32| n as f32 / side as f32;
                elements.push(Element {
                    surface: ObjectId::null(),
                    window: None,
                    texture,
                    rect,
                    source: [
                        uv(rect.x0 - x),
                        uv(rect.y0 - y),
                        uv(rect.width()),
                        uv(rect.height()),
                    ],
                    input: false,
                    board: false,
                    crop_offset: (0, 0),
                    glass: None,
                    look: None,
                    shadow: false,
                    motion: crate::scene::Motion {
                        opacity: if self.scene.scheme == Scheme::Dark {
                            0.19
                        } else {
                            0.32
                        },
                        ..Default::default()
                    },
                    copy: None,
                    lane: Some(lane),
                    piece: 0,
                    shaped: None,
                    dim: 0.,
                });
                lane += 1;
            }
        }
    }
}
