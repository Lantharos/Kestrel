use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::time::Duration;

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;
const FRAMES: usize = 180;

struct Run {
    surface: wl_surface::WlSurface,
    buffers: Vec<wl_buffer::WlBuffer>,
    sent: usize,
    finished: bool,
}

impl Run {
    fn present(&mut self, queue: &QueueHandle<Self>) {
        if self.sent == FRAMES {
            self.finished = true;
            return;
        }
        let buffer = &self.buffers[self.sent % self.buffers.len()];
        self.surface.attach(Some(buffer), 0, 0);
        self.surface.damage_buffer(0, 0, WIDTH, HEIGHT);
        self.surface.frame(queue, ());
        self.surface.commit();
        self.sent += 1;
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Run {
    fn event(
        run: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        run.present(queue);
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Run {
    fn event(
        run: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            if run.sent == 0 {
                run.present(queue);
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Run {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Run {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Run: wl_compositor::WlCompositor);
delegate_noop!(Run: ignore wl_surface::WlSurface);
delegate_noop!(Run: ignore wl_buffer::WlBuffer);
delegate_noop!(Run: ignore wl_shm::WlShm);
delegate_noop!(Run: wl_shm_pool::WlShmPool);
delegate_noop!(Run: ignore xdg_toplevel::XdgToplevel);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut events) = registry_queue_init::<Run>(&connection)?;
    let queue = events.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&queue, 4..=6, ())?;
    let wm: xdg_wm_base::XdgWmBase = globals.bind(&queue, 1..=6, ())?;
    let shm: wl_shm::WlShm = globals.bind(&queue, 1..=1, ())?;
    let surface = compositor.create_surface(&queue, ());
    let role = wm.get_xdg_surface(&surface, &queue, ());
    let window = role.get_toplevel(&queue, ());
    window.set_title("Frame timing".into());
    window.set_fullscreen(None);
    surface.commit();
    let mut file = File::from(memfd_create("frames", MemfdFlags::CLOEXEC)?);
    const LENGTH: i32 = WIDTH * HEIGHT * 4;
    for color in [[20, 32, 56, 255], [24, 36, 60, 255]] {
        file.write_all(&color.repeat((WIDTH * HEIGHT) as usize))?;
    }
    let pool = shm.create_pool(file.as_fd(), LENGTH * 2, &queue, ());
    let buffers = [0, LENGTH].map(|offset| {
        pool.create_buffer(
            offset,
            WIDTH,
            HEIGHT,
            WIDTH * 4,
            wl_shm::Format::Xrgb8888,
            &queue,
            (),
        )
    });
    pool.destroy();
    let mut run = Run {
        surface,
        buffers: buffers.into(),
        sent: 0,
        finished: false,
    };
    while !run.finished {
        events.blocking_dispatch(&mut run)?;
    }
    std::thread::sleep(Duration::from_millis(500));
    Ok(())
}
