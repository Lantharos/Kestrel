# Kestrel

Kestrel is the compositor of [Luft](https://luft.computer). It is written in Rust, draws everything with Vulkan and speaks Wayland to apps and to [Roof](https://github.com/Lantharos/Roof), the shell.

## Try it

Inside another Wayland desktop it runs as a window:

```sh
cargo run -- gtk3-widget-factory
```

From a text console it takes over the displays and input devices of the seat:

```sh
kestrel roof
```

[The Vulkan compositor](https://docs.luft.computer/inside/desktop/vulkan-compositor/) covers what it does and the protocols it offers.

## Layout

| Path | Holds |
| --- | --- |
| `crates/kestrel` | The compositor |
| `crates/kestrel-protocols` | Kestrel's own Wayland protocols for clients and servers |
| `crates/kestrel-screencast` | Screenshots, screencasts and remote control for luft-portal |
| `protocols` | The protocols' XML specs |

## License

MIT or Apache 2.0, at your choice.
