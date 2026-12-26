use super::{Element, Error, Motion, ObjectId, Rect, State, TextureId, Window};
use crate::gpu::unless_lost;
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use std::{io::Write, os::unix::net::UnixStream, sync::mpsc, thread};

static TEXT: luft_i18n::Localizer =
    luft_i18n::Localizer::new(&[("en", include_str!("../../../../locales/en/tandem.ftl"))]);
pub(super) const HEIGHT: u32 = 68;
const PAD: u32 = 30;

pub(super) struct Label {
    pub(super) pixels: Vec<u8>,
    pub(super) width: u32,
}
struct Loading {
    signal: UnixStream,
    labels: mpsc::Receiver<[Label; 2]>,
}

#[derive(Default)]
pub(super) struct Strip {
    loading: Option<Loading>,
    images: Option<[(TextureId, i32); 2]>,
}

impl Strip {
    pub(super) fn forget_pictures(&mut self) {
        self.images = None;
    }
}

fn render(
    fonts: &mut FontSystem,
    cache: &mut SwashCache,
    family: &str,
    paused: bool,
    message: Option<(&str, Option<[u8; 3]>)>,
) -> Label {
    let (status, hint) = if paused {
        ("tandem-paused", "tandem-resume")
    } else {
        ("tandem-active", "tandem-take-over")
    };
    let title = TEXT.t(status);
    let key = TEXT.t(hint);
    let (title, gap, key) = message.map_or((title.as_str(), "     ", key.as_str()), |(m, _)| {
        (m, "", "")
    });
    let mut text = Buffer::new(fonts, Metrics::new(26., HEIGHT as f32));
    let attrs = Attrs::new()
        .family(Family::Name(family))
        .weight(Weight::SEMIBOLD);
    let light = attrs
        .clone()
        .weight(Weight::MEDIUM)
        .color(Color::rgb(220, 230, 255));
    text.set_rich_text(
        [(title, attrs.clone()), (gap, attrs.clone()), (key, light)],
        &attrs,
        Shaping::Advanced,
        None,
    );
    text.shape_until_scroll(fonts, false);
    let width = text
        .layout_runs()
        .map(|run| run.line_w.ceil() as u32)
        .max()
        .unwrap_or(0)
        + PAD * 2;
    let accent = message.and_then(|(_, color)| color);
    let base = if let Some([r, g, b]) = accent {
        [b, g, r, 255]
    } else if paused {
        [70u8, 55, 47, 255]
    } else {
        [190u8, 80, 47, 255]
    };
    let mut pixels = base.repeat((width * HEIGHT) as usize);
    for y in 0..20 {
        for x in 0..20 {
            let alpha = (20.5 - (19.5 - x as f32).hypot(19.5 - y as f32)).clamp(0., 1.);
            for col in [x, width - 1 - x] {
                let i = ((y * width + col) * 4) as usize;
                if message.is_some() {
                    let bottom = (((HEIGHT - 1 - y) * width + col) * 4) as usize;
                    for v in &mut pixels[bottom..bottom + 4] {
                        *v = (*v as f32 * alpha).round() as u8;
                    }
                }
                for v in &mut pixels[i..i + 4] {
                    *v = (*v as f32 * alpha).round() as u8;
                }
            }
        }
    }
    let [b, g, r, _] = base;
    let linear = |c: u8| {
        let v = f32::from(c) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let foreground = if luminance > 0.179 { 0 } else { 255 };
    text.draw(
        fonts,
        cache,
        Color::rgb(foreground, foreground, foreground),
        |x, y, w, h, color| {
            for row in y..y + h as i32 {
                for col in x + PAD as i32..x + PAD as i32 + w as i32 {
                    if !(0..HEIGHT as i32).contains(&row) || !(0..width as i32).contains(&col) {
                        continue;
                    }
                    let i = (row as usize * width as usize + col as usize) * 4;
                    let a = u32::from(color.a());
                    for (v, c) in pixels[i..i + 3]
                        .iter_mut()
                        .zip([color.b(), color.g(), color.r()])
                    {
                        *v = ((u32::from(*v) * (255 - a) + u32::from(c) * a) / 255) as u8;
                    }
                }
            }
        },
    );
    Label { pixels, width }
}

pub(super) fn message(font: &str, text: &str, accent: Option<[u8; 3]>) -> Label {
    let family = font.rsplit_once(' ').map_or(font, |(name, _)| name);
    thread_local! {static FONTS:std::cell::RefCell<(FontSystem,SwashCache)>=std::cell::RefCell::new((FontSystem::new(),SwashCache::new()));}
    FONTS
        .with_borrow_mut(|(fonts, cache)| render(fonts, cache, family, false, Some((text, accent))))
}
impl State {
    pub(super) fn load_strip(&mut self) -> Result<(), Error> {
        let strip = &mut self.annotation.strip;
        if strip.images.is_some() || strip.loading.is_some() {
            return Ok(());
        }
        let (signal, mut wake) = UnixStream::pair()?;
        let (send, labels) = mpsc::channel();
        let font = self.settings.desktop().font_name;
        self.poller.watch(&signal, crate::poller::TANDEM_LABELS)?;
        thread::Builder::new()
            .name("tandem-labels".into())
            .spawn(move || {
                let family = font
                    .rsplit_once(' ')
                    .map_or(font.as_str(), |(name, _)| name);
                let mut fonts = FontSystem::new();
                let mut cache = SwashCache::new();
                let images = [false, true]
                    .map(|paused| render(&mut fonts, &mut cache, family, paused, None));
                if send.send(images).is_ok() {
                    let _ = wake.write_all(&[1]);
                }
            })?;
        strip.loading = Some(Loading { signal, labels });
        Ok(())
    }

    pub(crate) fn strip_ready(&mut self) -> Result<(), Error> {
        let Some(loading) = self.annotation.strip.loading.take() else {
            return Ok(());
        };
        self.poller.unwatch(&loading.signal)?;
        let [active, paused] = loading.labels.recv()?;
        let uploaded = self.upload_label(&active).and_then(|active| {
            self.upload_label(&paused)
                .inspect_err(|_| self.renderer.textures.remove(active.0))
                .map(|paused| [active, paused])
        });
        match unless_lost(uploaded)? {
            Ok(images) => {
                self.annotation.strip.images = Some(images);
                self.damaged = true;
            }
            Err(error) => eprintln!("kestrel: a window's labels can't be shown: {error}"),
        }
        Ok(())
    }

    fn upload_label(&mut self, label: &Label) -> Result<(TextureId, i32), Error> {
        let texture = self
            .renderer
            .create_picture((label.width, HEIGHT), &label.pixels)?;
        Ok((texture, label.width as i32 / 2))
    }

    pub(super) fn draw_strip(
        &self,
        window: &Window,
        frame: Rect,
        motion: Motion,
        elements: &mut Vec<Element>,
    ) {
        if !window.tandem_paused
            && self.seat.borrowed.as_ref() != Some(&window.surface)
            && self.protected_menu() != Some(&window.surface)
        {
            return;
        }
        let Some(images) = self.annotation.strip.images else {
            return;
        };
        let (texture, width) = images[usize::from(window.tandem_paused)];
        let (bounds, work) = self.output_rects_for(frame);
        let width = width.min(bounds.width());
        let x = (frame.x0 + (frame.width() - width) / 2).clamp(bounds.x0, bounds.x1 - width);
        let height = HEIGHT as i32 / 2;
        let y = if frame.y0 - height >= work.y0 {
            frame.y0 - height
        } else {
            frame.y0.max(bounds.y0)
        };
        elements.push(Element {
            board: false,
            surface: ObjectId::null(),
            window: None,
            rect: Rect::new(x, y, width, height),
            texture,
            source: [0., 0., 1., 1.],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: None,
            shadow: false,
            motion,
            copy: None,
            lane: None,
            edge: None,
            piece: 0,
            shaped: None,
            dim: 0.,
        });
    }
}
