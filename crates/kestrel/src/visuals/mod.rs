mod layers;
mod transitions;
pub(crate) use transitions::Transition;
mod pointer;
mod safety;
mod sheets;
mod warp;
mod window;
use crate::{
    Error,
    output::Output,
    rect::{Area, Rect},
    render::DrawItem,
    state::State,
};
use futures_lite::StreamExt;
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::os::unix::net::UnixDatagram;
use std::time::Duration;
use zbus::{Connection, proxy};

#[proxy(
    interface = "com.lantharos.Roof.Extensions",
    default_service = "com.lantharos.Roof.Extensions",
    default_path = "/com/lantharos/Roof/Extensions"
)]
trait Host {
    fn connect_graphics(&self, socket: zbus::Fd<'_>) -> zbus::Result<()>;
}

pub(crate) async fn follow(connection: &Connection, peer: UnixDatagram) -> zbus::Result<()> {
    let host = HostProxy::new(connection).await?;
    let mut owners = host.inner().receive_owner_changed().await?;
    loop {
        let _ = peer.send(br#"{"reset":true}"#);
        let _ = host.connect_graphics((&peer).into()).await;
        if owners.next().await.is_none() {
            return Ok(());
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Batch {
    insert: Option<String>,
    popup: Option<(u64, Option<(f64, f64)>)>,
    reset: bool,
    compiled: bool,
    program: Option<(u64, String)>,
    warp: Option<warp::Warp>,
    layers: Vec<(u64, Vec<layers::Update>)>,
    unload: Vec<u64>,
    areas: Option<Vec<pointer::Region>>,
    listen: Option<bool>,
    frame: bool,
    sheets: Vec<(u64, String)>,
    ready: bool,
    forget: Vec<u64>,
    sprites: Vec<Sprite>,
    remove: Vec<u64>,
}
#[derive(Deserialize)]
struct Sprite {
    id: u64,
    sheet: u64,
    display: u32,
    rect: [f32; 4],
    uv: [f32; 4],
    opacity: f32,
    lifted: bool,
    target: Option<String>,
    pressable: bool,
    smooth: bool,
    spin: [f32; 2],
}
impl Sprite {
    fn area(&self, output: &Output) -> Area {
        let [x, y, width, height] = self.rect;
        Area {
            x: x + output.origin.0 as f32,
            y: y + output.origin.1 as f32,
            width,
            height,
        }
    }
}
pub(crate) struct Visuals {
    pub(crate) socket: UnixDatagram,
    pending: bool,
    pub(crate) windows: window::Windows,
    pub(crate) monitor: safety::Monitor,
    resting: bool,
    peer: UnixDatagram,
    layers: BTreeMap<u64, Vec<layers::Layer>>,
    warps: BTreeMap<u64, warp::Warp>,
    pointers: pointer::Pointers,
    listening: bool,
    previous: Vec<u8>,
    sprites: BTreeMap<u64, Sprite>,
    sheets: BTreeMap<u64, Option<sheets::Sheet>>,
    loader: sheets::Loader,
    buffer: Vec<u8>,
}
impl Visuals {
    pub(crate) fn open() -> Result<(Self, UnixDatagram), Error> {
        let (socket, peer) = UnixDatagram::pair()?;
        socket.set_nonblocking(true)?;
        peer.set_nonblocking(true)?;
        let loader = sheets::Loader::new(peer.try_clone()?);
        Ok((
            Self {
                socket,
                pending: false,
                windows: Default::default(),
                resting: false,
                monitor: Default::default(),
                peer: peer.try_clone()?,
                layers: BTreeMap::new(),
                warps: BTreeMap::new(),
                pointers: Default::default(),
                listening: false,
                previous: Vec::new(),
                sprites: BTreeMap::new(),
                sheets: BTreeMap::new(),
                loader,
                buffer: vec![0; 196608],
            },
            peer,
        ))
    }
    fn start_over(&mut self) {
        self.pending = false;
        self.monitor = Default::default();
        self.pointers = Default::default();
        self.listening = false;
        self.previous.clear();
    }
    pub(crate) fn forget_pictures(&mut self) {
        self.layers.clear();
        self.warps.clear();
        self.sprites.clear();
        self.sheets.clear();
        self.windows = Default::default();
        self.start_over();
        let _ = self.socket.send(br#"{"connected":true}"#);
    }
    pub(crate) fn wake(&mut self) {
        if self.resting {
            self.resting = false;
            let _ = self.socket.send(br#"{"resting":false}"#);
        }
    }

    pub(crate) fn tick(&mut self, time: Duration, resting: bool) {
        self.resting = resting;
        self.pending = self
            .socket
            .send(
                json!({"time":time.as_secs_f64(),"resting":resting})
                    .to_string()
                    .as_bytes(),
            )
            .is_err();
    }
    pub(crate) fn nothing_shown(&self) -> bool {
        self.layers.is_empty()
            && self.warps.is_empty()
            && self.sprites.is_empty()
            && self.windows.is_empty()
    }
    pub(crate) fn layers_empty(&self) -> bool {
        self.layers.is_empty()
    }
    pub(crate) fn above(&self, key: u32) -> bool {
        self.layers
            .values()
            .flatten()
            .any(|layer| layer.covers(key))
            || self.sprites.values().any(|s| s.display == key && s.lifted)
    }
    pub(crate) fn draw(
        &self,
        output: &Output,
        place: impl Fn(Area) -> Area,
        items: &mut Vec<DrawItem>,
        mut at: usize,
    ) {
        for sprite in self
            .sprites
            .values()
            .filter(|s| s.display == output.key() && s.opacity > 0.)
        {
            let Some(Some(texture)) = self.sheets.get(&sprite.sheet) else {
                continue;
            };
            let mut item = DrawItem::plain(texture.texture, place(sprite.area(output)), sprite.uv);
            item.pixelated = !sprite.smooth;
            item.opacity = sprite.opacity;
            item.spin = sprite.spin;
            if sprite.lifted {
                items.push(item)
            } else if let Some(target) = &sprite.target {
                if let Some(index) = items
                    .iter()
                    .rposition(|item| item.window.as_ref() == Some(target))
                {
                    items.insert(index + 1, item);
                }
            } else {
                items.insert(at, item);
                at += 1;
            }
        }
    }
}
fn geometry(rect: Rect, output: &Output) -> serde_json::Value {
    json!({"x":rect.x0-output.origin.0,"y":rect.y0-output.origin.1,"width":rect.width(),"height":rect.height()})
}
impl State {
    pub(crate) fn needs_visual_layout(&self) -> bool {
        self.visuals.listening && self.visuals.previous.is_empty()
    }
    pub(crate) fn visual_frame_due(&self, output: u32) -> bool {
        self.visuals.pending
            && !self.lock.locked
            && self.main_output().is_some_and(|o| o.key() == output)
    }
    pub(crate) fn visual_layout(&mut self) {
        if !self.visuals.listening || self.lock.locked {
            return;
        }
        let primary = self.main_output().map(Output::key);
        let screens: Vec<_> = self
            .outputs
            .iter()
            .map(|output| self.visual_display(output, primary == Some(output.key())))
            .collect();
        let bytes = serde_json::to_vec(&json!({"screens":screens})).expect("screen geometry");
        if bytes != self.visuals.previous && self.visuals.socket.send(&bytes).is_ok() {
            self.visuals.previous = bytes
        }
    }

    fn visual_display(&self, output: &Output, primary: bool) -> serde_json::Value {
        let mut fullscreen = false;
        let mut windows = Vec::new();
        for window in self.windows.stack.iter().rev().filter(|w| w.visible()) {
            let Some(rect) = self.window_frame(&window.surface) else {
                continue;
            };
            if rect.intersect(output.rect()).is_empty() {
                continue;
            }
            fullscreen |= window.fullscreen;
            let kind = if window.x11_utility {
                "utility"
            } else if window.parent.is_some() || window.x11_dialog {
                "dialog"
            } else {
                "normal"
            };
            let mut item = geometry(rect, output);
            item["id"] = json!(window.listing.identifier);
            item["info"] = json!({
                "appId": window.listing.app_id,
                "maximized": window.maximized,
                "fullscreen": window.fullscreen,
                "focused": window.activated,
                "kind": kind
            });
            item["radii"] = json!(self.window_look(window, rect).radii());
            windows.push(item);
        }
        let panels: Vec<_> = self
            .windows
            .popups
            .iter()
            .filter_map(|popup| {
                if !popup.mapped || popup.dismissed {
                    return None;
                }
                let parent = popup.parent.as_ref()?;
                if !self
                    .windows
                    .layers
                    .iter()
                    .any(|layer| layer.surface == *parent && layer.mapped)
                {
                    return None;
                }
                let (x, y) = self.windows.geometry_origin(&popup.surface)?;
                let bounds = popup.geometry.unwrap_or(popup.placement);
                let rect = Rect::new(x, y, bounds.width(), bounds.height());
                (!rect.intersect(output.rect()).is_empty()).then(|| geometry(rect, output))
            })
            .collect();
        json!({
            "panels": panels,
            "index": output.key(), "id": output.info.name, "primary": primary,
            "x": output.origin.0, "y": output.origin.1,
            "width": output.rect().width(), "height": output.rect().height(),
            "workArea": geometry(output.usable, output), "scale": output.scale,
            "fullscreen": fullscreen, "windows": windows, "taskbar": []
        })
    }

    fn damage_sprite(&mut self, s: &Sprite) {
        let zoom = self.zoom();
        if let Some(o) = self.output_mut(s.display) {
            let r = s.area(o).rotated_bounds(s.spin);
            let r = zoom.map_or(r, |v| v.on_screen(r)).intersect(o.rect());
            if !r.is_empty() {
                o.damage.push(r);
            }
        }
    }
    fn popup_position(&self, id: u64, point: Option<(f64, f64)>) {
        let (x, y) = point.unwrap_or(self.seat.position);
        let display = self
            .outputs
            .iter()
            .find(|screen| screen.rect().contains(x, y))
            .or_else(|| self.main_output());
        let Some(output) = display else { return };
        let location = json!({
            "popup": {
                "id": id, "display": output.info.name,
                "x": x.round() as i32 - output.origin.0, "y": y.round() as i32 - output.origin.1,
                "work": geometry(output.usable, output)
            }
        });
        let _ = self.visuals.socket.send(location.to_string().as_bytes());
    }

    pub(crate) fn update_visuals(&mut self) -> Result<(), Error> {
        while let Ok(n) = self.visuals.socket.recv(&mut self.visuals.buffer) {
            let Ok(mut batch) = serde_json::from_slice::<Batch>(&self.visuals.buffer[..n]) else {
                continue;
            };
            if let Some(text) = batch.insert {
                self.insert_extension_text(text);
            }
            if batch.reset {
                batch.unload.extend(self.visuals.layers.keys());
                batch.remove.extend(self.visuals.sprites.keys());
                batch.forget.extend(self.visuals.sheets.keys());
                self.visuals.start_over();
            }
            if let Some((id, point)) = batch.popup
                && !self.lock.locked
            {
                self.popup_position(id, point);
            }
            if batch.compiled {
                self.program_results();
            }
            for id in batch.unload {
                self.update_layers(id, Vec::new());
                self.visuals.layers.remove(&id);
                self.visuals.warps.remove(&id);
                self.renderer.remove_effect(id);
            }
            if let Some((id, source)) = batch.program {
                self.visuals.layers.insert(id, Vec::new());
                if let Some(warp) = batch.warp {
                    self.visuals.warps.insert(id, warp);
                }
                self.renderer
                    .compile_effect(id, source, self.visuals.peer.try_clone()?);
            }
            for (id, updates) in batch.layers {
                self.update_layers(id, updates);
            }
            if let Some(areas) = batch.areas {
                self.visuals.pointers.areas = areas;
            }
            if let Some(listen) = batch.listen {
                self.visuals.listening = listen;
                self.visuals.previous.clear();
                if listen {
                    self.visual_layout();
                }
            }
            self.visuals.pending |= batch.frame;
            for id in batch.remove {
                if let Some(old) = self.visuals.sprites.remove(&id) {
                    self.damage_sprite(&old);
                }
            }
            for id in batch.forget {
                if let Some(Some(old)) = self.visuals.sheets.remove(&id) {
                    self.renderer.textures.remove(old.texture);
                }
            }
            for (id, path) in batch.sheets {
                self.visuals.sheets.insert(id, None);
                self.visuals.loader.load(id, path);
            }
            if batch.ready {
                self.upload_sheets();
            }
            for sprite in batch.sprites {
                self.damage_sprite(&sprite);
                if let Some(old) = self.visuals.sprites.insert(sprite.id, sprite) {
                    self.damage_sprite(&old);
                }
            }
        }
        Ok(())
    }
}
