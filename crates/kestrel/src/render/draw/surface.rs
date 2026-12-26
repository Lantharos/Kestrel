use ash::vk;

use crate::output::inverse;
use crate::render::draw::Draw;
use crate::render::pipeline::{SOLID, SurfaceDraw, UNCLIPPED};
use crate::render::texture::ClientFormat;
use crate::render::{DrawItem, Effect};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Alpha {
    Blended,
    Ignored,
    Solid,
}

impl Alpha {
    pub(super) fn of(format: ClientFormat) -> Self {
        if format.opaque {
            Self::Ignored
        } else {
            Self::Blended
        }
    }
}

impl Draw<'_> {
    pub(super) fn texture(&mut self, item: &DrawItem) {
        let texture = self.renderer.textures.get(item.texture);
        self.textured(
            item,
            texture.view,
            &[],
            Alpha::of(texture.format),
            item.effect
                .as_ref()
                .filter(|e| !self.capturing || e.captured),
        )
    }

    pub(super) fn textured(
        &mut self,
        item: &DrawItem,
        view: vk::ImageView,
        previous: &[vk::ImageView],
        alpha: Alpha,
        effect: Option<&Effect>,
    ) {
        let (shape, see_through) = (item.shape, item.see_through);
        let texture = self.renderer.textures.get(item.texture);
        let turn = if view == texture.view {
            inverse(texture.transform).into()
        } else {
            0
        };
        let video = texture
            .chroma
            .as_ref()
            .filter(|_| view == texture.view && effect.is_none())
            .map(|chroma| (texture.video, chroma.view));
        let size = self.output;
        let laid = texture.size;
        let edge = item.edge.filter(|_| effect.is_none());
        if let Some(effect) = effect {
            self.bind_effect(item, effect, view, previous);
        } else if let Some(edge) = edge {
            let background = self.renderer.textures.get(edge.texture);
            self.bind_sources(
                self.renderer.pipelines.titlebar,
                view,
                background.view,
                false,
            );
        } else if let Some((_, chroma)) = video {
            let pipelines = &self.renderer.pipelines;
            let pipeline = match alpha {
                Alpha::Solid => pipelines.solid_video,
                Alpha::Blended | Alpha::Ignored => pipelines.video,
            };
            self.bind_sources(pipeline, view, chroma, item.pixelated);
        } else {
            let pipelines = &self.renderer.pipelines;
            let pipeline = match alpha {
                Alpha::Solid => pipelines.solid,
                Alpha::Blended | Alpha::Ignored => pipelines.surface,
            };
            self.bind_sources(pipeline, view, view, item.pixelated);
        }
        self.push(bytemuck::bytes_of(&SurfaceDraw {
            output: [size.0 as f32, size.1 as f32],
            opacity: item.opacity,
            ignore_alpha: if alpha == Alpha::Blended { 0.0 } else { 1.0 },
            destination: if effect.is_some() && (item.bar || size != self.size) {
                [0., 0., size.0 as f32, size.1 as f32]
            } else {
                item.destination.array()
            },
            source: if item.bar && effect.is_some() {
                [0., 0., 1., 1.]
            } else {
                item.source
            },
            shape: shape.map_or([0.0; 4], |shape| shape.area.array()),
            radius: shape.map_or(-1.0, |shape| shape.radius),
            outline: shape.map_or(0.0, |shape| shape.outline),
            round: shape.map_or(0., |shape| shape.profile),
            turn,
            spin: item.spin,
            clip: UNCLIPPED,
            see_through: see_through.map_or([0.0; 2], |see| {
                [see.opacity, f32::from(u8::from(see.keep_text))]
            }),
            sample: if let Some(edge) = edge {
                let [u, v, width] = edge.uv;
                let opaque = self.renderer.textures.get(edge.texture).format.opaque;
                [u, v, width, f32::from(u8::from(opaque))]
            } else if let Some((video, _)) = video {
                video.sample(laid)
            } else {
                see_through.map_or(SOLID, |see| see.sample)
            },
            dim: item.dim,
            black: video.map_or(0.0, |(video, _)| video.black()),
        }));
    }
}
