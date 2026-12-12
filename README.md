# Kestrel

Kestrel is the compositor of [Luft](https://luft.computer). It is written in Rust, draws everything with Vulkan and speaks Wayland to apps and to the shell.

For now it runs as a window inside another Wayland desktop, which is how it is developed and tested.

```sh
cargo run -- gtk3-widget-factory
```

Kestrel opens its window, listens on the next free `wayland-N` socket and starts the command given to it there.

## What apps get

- Surfaces with shared-memory and dmabuf buffers, explicit and implicit sync, subsurfaces, viewports and fractional scale
- xdg-shell windows and popups, and layer-shell for the shell's panels and wallpaper. Popups keep 8px from the screen's edges and move in step with the frame that resizes them. The click that dismisses a popup goes no further, and a dismissed popup stays on screen, without input, until its client removes it
- Pointer, keyboard, cursor shapes and the clipboard
- Windows with squircle corners, an outline and a soft shadow, which grow in when they open, fade out when they close and fly to their taskbar button when minimized. Maximized and fullscreen windows are square, and a focused fullscreen window covers the shell's panels
- Title bars drawn by the shell: windows that ask for server-side decorations through `xdg-decoration` get a 40px bar above them, which the shell fills with a surface of its own through `kestrel_decoration_v1` and can open a window menu from, and can be resized from 8px past their edges
- A window list for the shell through `ext_foreign_toplevel_list_v1`, which `kestrel_toplevel_control_v1` extends with activating, minimizing and closing windows, keeping them always on top and with telling Kestrel where each window's button is
- Glass: a client marks the parts of a surface to blur with `ext_background_effect_v1`, and picks its material and rounds its corners, as squircles or quarter circles, with `kestrel_glass_v1`, with the specs in [`protocols`](protocols)
- Glass that follows the light or dark style picked in Settings

## Layout

| Path | Holds |
| --- | --- |
| `crates/kestrel` | The compositor |
| `crates/kestrel-protocols` | Kestrel's own protocols for clients and servers |
| `protocols` | Their XML specs |

## License

MIT or Apache 2.0, at your choice.
