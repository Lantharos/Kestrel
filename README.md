# Kestrel

Kestrel is the compositor of [Luft](https://luft.computer). It is written in Rust, draws everything with Vulkan and speaks Wayland to apps and to the shell.

Inside another Wayland desktop it runs as a window, which is how it is developed:

```sh
cargo run -- gtk3-widget-factory
```

Started from a text console, it takes over the displays, keyboard, mouse and touchpad of the seat through logind or seatd:

```sh
kestrel roof
```

Kestrel picks the window when `WAYLAND_DISPLAY` is set and the console otherwise; `--nested` or `--native` before the command picks one, and `KESTREL_NESTED_OUTPUTS` opens that many windows as separate outputs. Either way it listens on the next free `wayland-N` socket and starts the command given to it there.

## On the console

- Every connected display gets its own output, placed left to right, at its preferred mode and a default scale picked from its size and pixel density
- Arrangements, modes, custom modes, scales, rotations, displays turned off and variable refresh set through `wlr-output-management` are remembered for each set of connected displays and come back when that set does
- A mode the display refuses falls back to the one it had
- Displays plugged in or removed later appear and disappear while Kestrel runs
- Only what changed is drawn, and each display shows its next frame on its own refresh
- A fullscreen window whose buffer the display can show as it is goes straight to the screen without being drawn, and its dmabuf feedback offers the display's own formats while it can
- Other windows that nothing covers go on the display's overlay planes when a test commit accepts them, and are drawn as usual when it doesn't; their dmabuf feedback offers the overlay planes' formats while they qualify
- The pointer is drawn on the display's cursor plane in the cursor theme from `XCURSOR_THEME` and `XCURSOR_SIZE`, or from the app's own cursor surface, and into the picture when a display has no cursor plane or the cursor doesn't fit
- Touchscreens touch the window under the finger, on the built-in display when there is one
- When the GPU resets, Kestrel starts over on a new device and every window stays where it was
- Keys follow every keyboard layout, the model and the layout options picked in Settings, and change as soon as they do. A shell switches between the layouts and IBus input methods through `kestrel_input_sources_v1`, with the active input method's own menu, such as its input modes, and while the screen is locked or a password field has the focus only the layouts are offered; layout toggles in the layout options and, when Settings asks for it, each window remembering its own layout work without one. Nested, Kestrel reads the keys itself so layouts switch there too
- Ctrl+Alt+F1 to F12 switch consoles, and Kestrel gives up and takes back its devices as the console changes
- A display with variable refresh follows a fullscreen game: a window that says it shows a game through `wp_content_type_v1`, or one Kestrel knows as a game because Steam, Lutris or Heroic started it or its desktop entry lists it under games, unless it says it shows a photo or video. With variable refresh set to follow every fullscreen window in Settings, it does. Turning variable refresh off for a display through `wlr-output-management` keeps it at a fixed rate

## What apps get

- Surfaces with shared-memory and dmabuf buffers, explicit and implicit sync, subsurfaces, viewports, fractional scale and content types
- xdg-shell windows and popups, and layer-shell for the shell's panels and wallpaper. Popups keep 8px from the screen's edges and move in step with the frame that resizes them. The click that dismisses a popup goes no further, and a dismissed popup stays on screen, without input, until its client removes it
- Pointer, keyboard, touch, touchpad swipes, pinches and holds, cursor shapes, locking and confining the pointer, relative motion and warping the pointer, the clipboard and the primary selection, and drag and drop between apps and onto the shell's surfaces, with copy, move and ask actions and an icon that follows the pointer
- Locking the session through `ext-session-lock-v1`: while locked only the lock screen's surfaces are shown and get input, and if the lock screen stops, its outputs stay a solid colour until a new one takes over. Once the person is let in, `kestrel_lock_manager_v1` shows the session behind the lock surfaces so they can fade away before unlocking
- The time each frame reached the screen through `wp_presentation`, commits held to the display's refresh through `wp_fifo_v1`, and commits held until a chosen time through `wp_commit_timing_v1`
- Display arrangement, modes, custom modes, scale, rotation, turning displays on and off, and variable refresh through `wlr-output-management`, and each display's place and size in the desktop through `xdg-output`
- Idle notifications through `ext_idle_notify_v1`, timed from the last key press, click, scroll or pointer movement, which a shown window or panel holds off with `zwp_idle_inhibitor_v1`, and so does an app keeping the session awake through the session manager, unless the client asked to follow input alone
- Windows with squircle corners, an outline and a soft shadow, which grow in when they open, fade out when they close and fly to their taskbar button when minimized. Maximized and fullscreen windows are square, and a focused fullscreen window covers the shell's panels
- Dragging a window to the left or right edge fills that half of the screen, to a corner a quarter, and to the top the whole screen, with a glass preview of where it will go. Dragging it away gives it back its size under the pointer. `/org/gnome/mutter/edge-tiling` turns this off
- Title bars drawn by the shell: windows that ask for server-side decorations through `xdg-decoration` get a 40px bar above them, which the shell fills with a surface of its own through `kestrel_decoration_v1` and can open a window menu from, and can be resized from 8px past their edges. Windows with title bars of their own can have a hidden one, so the window menu they ask for with `show_window_menu` opens from the shell too
- Windows come forward through `xdg-activation-v1` only with a token made for the latest key press or click. A window that opens, or asks to come forward, after the person moved on stays behind the window they are using and asks for attention instead. The shell can get a token through `kestrel_activation_v1` for a process started by the app in front. An app launched with a token that names it counts as starting until one of its windows appears or 15 seconds pass: the pointer shows it is busy over the desktop and the shell meanwhile, and `kestrel_activation_v1` tells the shell which apps are starting
- A window list for the shell through `ext_foreign_toplevel_list_v1`, where each window carries the desktop entry it belongs to as its app id (X11 windows matched by `StartupWMClass`, class name or sandbox, Steam games as `steam_app_<id>`), which `kestrel_toplevel_control_v1` extends with activating, minimizing and closing windows, keeping them always on top, hearing which ones want attention, telling Kestrel where each window's button is and passing on the icon each window sets through `xdg-toplevel-icon`, by name or as pixels
- Live pictures of windows inside the shell's layer-shell surfaces through `kestrel_window_preview_v1`, such as the cards of a window switcher. Kestrel draws the window itself there, scaled down to fit, so the picture never passes through the shell
- Shortcuts for the shell through `kestrel_shortcut_manager_v1`, including ones made of held modifiers alone such as Super, after Kestrel's own: switching consoles, and closing, minimizing and maximizing the focused window with the keys picked in Settings. While the session is locked, only shortcuts bound to work on the lock screen do anything. Shortcuts can repeat while their keys are held, each press says which output the pointer is on, and the shell hears when Caps Lock or Num Lock change
- Text fields through `zwp_text_input_v3`, input methods such as IBus and fcitx5 and on-screen keyboards through `zwp_input_method_v2` and `zwp_virtual_keyboard_v1`, all connected at once, with candidate lists placed under the text cursor, or above it at the bottom of the screen, and through `kestrel_input_mode_v1` whether touch was the last input, whether the computer is used as a tablet, following its tablet mode switch, and whether a keyboard can be typed on. A floating window whose text field the keyboard would cover slides up above it while the keyboard is shown
- Apps such as virtual machines and remote desktops can take every shortcut with `zwp_keyboard_shortcuts_inhibit_manager_v1` once the shell, through `kestrel_shortcut_inhibit_prompter_v1`, says the person allowed it, until Super+Escape gives them back
- X11 apps through Xwayland, which starts when one connects to the display Kestrel sets in `DISPLAY` and stops once no X11 app has been left for ten seconds. Their windows get the shell's title bars unless they draw their own, and share focus, stacking, maximizing, fullscreen, attention, the clipboard and the primary selection with Wayland windows, at any size; menus and tooltips show where the app puts them
- X11 apps draw in the pixels of the highest display scale, so apps that scale themselves stay sharp on every display. Kestrel hands them the scale, the fonts, antialiasing, hinting and the cursor theme and size picked in Settings through XSETTINGS and `Xft.dpi` in `RESOURCE_MANAGER`, and updates them as soon as either changes. Apps that never learned to scale are enlarged by Kestrel instead of showing up tiny: those whose app id is in the `/com/lantharos/kestrel/x11-upscaled-apps` setting, which starts with `XCalc`, `XClock`, `XEyes` and `Xmessage`. The shell's window menu adds or removes an app with Enlarge, and `dconf write` adds one by hand, using the app id the window list shows: its desktop entry, or its WM_CLASS class without one. A window enlarged this way switches at once, and `kestrel_toplevel_control_v1` tells the shell which windows are X11 and enlarged
- Screenshots and screencasts of a display or a window through `ext-image-copy-capture-v1`, into shared memory or straight into GPU buffers, with the pointer drawn in when asked or captured on its own as a cursor session, offered only to `/usr/libexec/kestrel-screencast` as the system image installed it, checked once per client through `luft-identity`. A development build also offers it to the `kestrel-screencast` in `KESTREL_BUILDDIR`
- Remote control through `kestrel_remote_input_v1`: a capture client limits a session to the keyboard, pointer or touchscreen and hands Kestrel a socket, which Kestrel answers as an EIS server. Each shared display or window gets its own absolute pointer and touchscreen, mapped to the picture's coordinates, and everything held is released when the session ends
- The clipboard and primary selection through `ext-data-control-v1`, offered only to `/usr/libexec/luft-portal` as the system image installed it, which shares them with remote desktop sessions. A development build also offers it to the `luft-portal` in `KESTREL_LUFT_APPS`
- Glass: a client marks the parts of a surface to blur with `ext_background_effect_v1`, and picks its material and rounds its corners, as squircles or quarter circles, with `kestrel_glass_v1`, with the specs in [`protocols`](protocols)
- Glass that follows the light or dark style picked in Settings

## Screenshots and screencasts

`kestrel-screencast` captures the display named with `--output <connector>`, the window with that `ext-foreign-toplevel-list-v1` identifier with `--window <identifier>`, or the window of an app with `--app-window <app id> <title>`. `--cursor` draws the pointer into the picture, and `--cursor-metadata` sends it beside the picture instead:

```sh
kestrel-screencast screenshot shot.png
kestrel-screencast --output DP-1 stream
kestrel-screencast --output DP-1 remote
```

A screenshot without a target puts every display at its place in the layout, at the largest scale among them, and prints each display's name, position and size. `stream` prints the PipeWire node id, its serial, the picture's width and height and the source's mapping id once the stream is ready, and keeps sending a frame each time the picture changes, up to 60 a second, until it is stopped. Frames go out as DMA-BUFs with the GPU's modifiers when the consumer takes them, and in shared memory otherwise. With `--cursor-metadata` each buffer carries the pointer's position, and its image only when it changes. `remote` prints `ready` once the remote input session exists, and then takes a device mask byte and a socket for each EIS connection on its standard input. luft-portal starts it for apps that ask the ScreenCast, RemoteDesktop and Screenshot portals.

## Layout

| Path | Holds |
| --- | --- |
| `crates/kestrel` | The compositor |
| `crates/kestrel-protocols` | Kestrel's own protocols for clients and servers |
| `crates/kestrel-screencast` | Saves screenshots and shares a display or window as a PipeWire video stream |
| `protocols` | Their XML specs |

## License

MIT or Apache 2.0, at your choice.
