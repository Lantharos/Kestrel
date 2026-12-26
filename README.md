# Kestrel

Kestrel is the compositor of [Luft](https://luft.computer). It is written in Rust, draws everything with Vulkan and speaks Wayland to apps and to [Roof](https://github.com/Lantharos/Roof), the shell.

## Try it

Kestrel builds with a few small crates from [Luft](https://github.com/Lantharos/Luft) in a checkout next to it:

```sh
git clone https://github.com/Lantharos/Luft ../luft
```

Inside another Wayland desktop it runs as a window:

```sh
cargo run -- gtk3-widget-factory
```

From a text console it takes over the displays and input devices of the seat:

```sh
kestrel roof
```

[The Vulkan compositor](https://docs.luft.computer/inside/desktop/vulkan-compositor/) covers what it does and the protocols it offers.

## Frame budgets

This workload alternates two opaque 1280 × 800 buffers for 180 frame callbacks on a private headless display. It needs a Vulkan render node, a session bus and Python 3.

```sh
cargo build --release --locked -p kestrel --bin kestrel --example frames
report=$(mktemp -d)/frames.json
KESTREL_PROFILE="$report" dbus-run-session -- target/release/kestrel \
  --headless --virtual-monitor 1280x800 -- "$PWD/target/release/examples/frames"
python3 tools/budget.py "$report" --gpu-mib 64 --min-frames 180 --max-submissions 190
```

The GPU submission allowance covers the workload plus startup and teardown. Use a memory limit appropriate to the resolution and workload for other runs. The peak counts Kestrel’s own Vulkan allocations, including staging buffers. Imported client memory and driver overhead are excluded.

For an interactive run, set `KESTREL_PROFILE` to a new file path when starting Kestrel. It writes JSON at clean exit. Each output mode keeps the latest 8,192 samples per metric. Timings are in microseconds. Idle time between frames stays out of the samples.

| Metric | Interval | p95 budget |
| --- | --- | --- |
| `render_us` | Start of rendering through backend submission, shared by outputs in a batch | One refresh |
| `frame_us` | Start of rendering through the backend frame event | Two refreshes |
| `input_us` | First backend input while an output needs a frame through its frame event, including waits for a free target | Three refreshes |
| `blocked_us` | Waiting for a render target until the next dispatch starts | Report only |

The input measurement describes compositor scheduling. It excludes application response and panel scanout. Pass `--require-input` for interactive runs that should have samples on every output. Frame events on nested and headless backends come from the parent compositor and a timer respectively. Use a native session to measure display hardware and direct scanout.

## Layout

| Path | Holds |
| --- | --- |
| `crates/kestrel` | The compositor |
| `crates/kestrel-protocols` | Kestrel's own Wayland protocols for clients and servers |
| `crates/kestrel-screencast` | Screenshots, screencasts and remote control for luft-portal |
| `protocols` | The protocols' XML specs |

## License

MIT or Apache 2.0, at your choice.
