use wayland_server::backend::ObjectId;

use crate::Error;
use crate::gpu::unless_lost;
use crate::rect::Area;
use crate::render::DrawItem;
use crate::render::Readback;
use crate::state::State;
use crate::windows::SheetColor;

const DEEPEST_FROM_TOP: i32 = 8;
const BYTES: u64 = 4;

impl State {
    pub(crate) fn sheet_samples_due(&self) -> bool {
        self.windows.stack.iter().any(|window| {
            window
                .sheet
                .as_ref()
                .is_some_and(|sheet| sheet.color == SheetColor::Wanted)
        })
    }

    pub(crate) fn sample_sheets(&mut self) -> Result<(), Error> {
        let wanted: Vec<ObjectId> = self
            .windows
            .stack
            .iter()
            .filter(|window| {
                window
                    .sheet
                    .as_ref()
                    .is_some_and(|sheet| sheet.color == SheetColor::Wanted)
            })
            .map(|window| window.surface.clone())
            .collect();
        for id in wanted {
            let sampled = unless_lost(self.sample_sheet(&id))?;
            let Some(sheet) = self
                .windows
                .window_mut(&id)
                .and_then(|window| window.sheet.as_mut())
            else {
                continue;
            };
            match sampled {
                Ok(readback) => {
                    sheet.color = SheetColor::Reading(readback, self.renderer.serial());
                }
                Err(_) => {
                    sheet.color = SheetColor::Known;
                    self.configure_sheet(&id);
                }
            }
        }
        Ok(())
    }

    fn sample_sheet(&mut self, id: &ObjectId) -> Result<u32, Error> {
        let items = self.sample_items(id);
        let readback = Readback {
            id: self.renderer.create_readback(BYTES)?,
            row_length: 1,
            region: None,
            watched: None,
        };
        if let Err(error) = self.renderer.capture(&items, (1, 1), &readback) {
            self.renderer.drop_readback(readback.id);
            return Err(error);
        }
        Ok(readback.id)
    }

    pub(crate) fn deliver_sheet_samples(&mut self) {
        let completed = self.renderer.completed();
        let read: Vec<(ObjectId, u32)> = self
            .windows
            .stack
            .iter()
            .filter_map(|window| match window.sheet.as_ref()?.color {
                SheetColor::Reading(readback, serial) if serial <= completed => {
                    Some((window.surface.clone(), readback))
                }
                _ => None,
            })
            .collect();
        for (id, readback) in read {
            let pixel = self.renderer.read(readback, BYTES).map(|bytes| {
                let [blue, green, red, _] = <[u8; 4]>::try_from(bytes).unwrap_or_default();
                (red, green, blue)
            });
            self.renderer.drop_readback(readback);
            let Some(sheet) = self
                .windows
                .window_mut(&id)
                .and_then(|window| window.sheet.as_mut())
            else {
                continue;
            };
            sheet.color = SheetColor::Known;
            if let Some((red, green, blue)) = pixel {
                sheet.resource.color(red.into(), green.into(), blue.into());
            }
            self.configure_sheet(&id);
        }
    }

    fn sample_items(&self, id: &ObjectId) -> Vec<DrawItem> {
        let Some(window) = self.windows.window(id) else {
            return Vec::new();
        };
        let (Some(frame), Some(origin), Some(sheet)) = (
            self.windows.frame(window, &self.surfaces),
            self.windows.surface_origin(&window.surface),
            window.sheet.as_ref(),
        ) else {
            return Vec::new();
        };
        let point = (
            frame.x0 + frame.width() / 2,
            frame.y0 + (sheet.top / 2).max(DEEPEST_FROM_TOP),
        );
        let mut elements = Vec::new();
        self.push_tree(&window.surface, origin, &mut elements, false);
        elements
            .into_iter()
            .map(|element| {
                let destination = Area::of(element.rect.translate(-point.0, -point.1));
                DrawItem {
                    edge: element.edge,
                    ..DrawItem::plain(element.texture, destination, element.source)
                }
            })
            .collect()
    }
}
