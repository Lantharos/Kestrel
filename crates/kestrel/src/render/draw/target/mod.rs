mod readback;
mod snapshot;
mod spin;
mod tone;
mod turn;

pub(crate) use spin::{Picture, Spin};
pub(crate) use tone::Blend;
pub(crate) use turn::Turn;

use ash::vk;

use crate::Error;
use crate::gpu::Gpu;
use crate::rect::Rect;
use crate::render::CANVAS;
use crate::render::draw::{ATTACHMENT, Access, Draw, SHARED, access, attachment};
use crate::render::glass::Level;
use crate::render::output::View;
use crate::render::readback::Target;
use readback::{DISCARDED, LAYERS};

const SOURCE: Access = access(
    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_READ,
    vk::QUEUE_FAMILY_IGNORED,
);

fn destination(family: u32) -> Access {
    access(
        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        vk::PipelineStageFlags2::COPY,
        vk::AccessFlags2::TRANSFER_WRITE,
        family,
    )
}

struct Scanout {
    image: vk::Image,
    fresh: bool,
}

pub(crate) struct TargetDraw {
    pub(super) image: vk::Image,
    pub(super) view: vk::ImageView,
    pub(super) readbacks: Vec<Target>,
    fresh: bool,
    scanout: Option<Scanout>,
}

impl TargetDraw {
    pub(crate) fn new(
        gpu: &Gpu,
        output: &mut View,
        index: usize,
        readbacks: Vec<Target>,
    ) -> Result<Self, Error> {
        let target = &output.targets[index];
        let fresh = target.rendered.is_none();
        if let Some(view) = target.view {
            return Ok(Self {
                image: target.image,
                view,
                readbacks,
                fresh,
                scanout: None,
            });
        }
        let scanout = Some(Scanout {
            image: target.image,
            fresh,
        });
        let fresh = output.composition.is_none();
        let composition = match &output.composition {
            Some(level) => level,
            None => {
                output
                    .composition
                    .insert(Level::new(gpu, output.size, output.format.vk, CANVAS)?)
            }
        };
        Ok(Self {
            image: composition.image,
            view: composition.view,
            readbacks,
            fresh,
            scanout,
        })
    }

    pub(super) fn acquire(&self, family: u32) -> (Access, Access) {
        if self.fresh {
            (DISCARDED, ATTACHMENT)
        } else if self.scanout.is_some() {
            (SOURCE, ATTACHMENT)
        } else {
            (SHARED, attachment(family))
        }
    }
}

impl Draw<'_> {
    pub(super) fn finish_target(&self, target: TargetDraw, regions: &[Rect]) {
        let family = self.renderer.gpu.family;
        let Some(scanout) = target.scanout else {
            self.barrier(target.image, &attachment(family), &SHARED);
            return;
        };
        self.barrier(target.image, &ATTACHMENT, &SOURCE);
        let written = destination(family);
        if scanout.fresh {
            self.barrier(
                scanout.image,
                &DISCARDED,
                &destination(vk::QUEUE_FAMILY_IGNORED),
            );
        } else {
            self.barrier(scanout.image, &SHARED, &written);
        }
        let mut copies = [vk::ImageCopy::default(); crate::render::Damage::CAPACITY];
        for (copy, region) in copies.iter_mut().zip(regions) {
            let offset = vk::Offset3D {
                x: region.x0,
                y: region.y0,
                z: 0,
            };
            *copy = vk::ImageCopy::default()
                .src_subresource(LAYERS)
                .src_offset(offset)
                .dst_subresource(LAYERS)
                .dst_offset(offset)
                .extent(vk::Extent3D {
                    width: region.width() as u32,
                    height: region.height() as u32,
                    depth: 1,
                });
        }
        unsafe {
            self.renderer.gpu.device.cmd_copy_image(
                self.cmd,
                target.image,
                SOURCE.layout,
                scanout.image,
                written.layout,
                &copies[..regions.len()],
            )
        };
        self.barrier(scanout.image, &written, &SHARED);
    }
}
