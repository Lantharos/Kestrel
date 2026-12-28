//! Bindings for the Wayland protocols Kestrel publishes, generated from the
//! specifications in the repository's `protocols` folder.

macro_rules! protocols {
    ($($name:ident: $file:tt $(, $($extra:ident)::+)*;)*) => {$(
        protocols!(@module $name, $file, [$($($extra)::+),*]);
    )*};
    (@module $name:ident, $file:tt, $extras:tt) => {
        pub mod $name {
            const _: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $file));
            protocols!(@side "client", client, wayland_client, generate_client_code, $file, $extras);
            protocols!(@side "server", server, wayland_server, generate_server_code, $file, $extras);
        }
    };
    (
        @side $feature:literal, $side:ident, $library:ident, $generate:ident, $file:tt,
        [$($($extra:ident)::+),*]
    ) => {
        #[cfg(feature = $feature)]
        pub mod $side {
            #[allow(clippy::single_component_path_imports)]
            use $library;
            #[allow(unused_imports)]
            use $library::protocol::*;
            $(use wayland_protocols::$($extra::)+$side::*;)*

            pub mod __interfaces {
                #[allow(unused_imports)]
                use $library::protocol::__interfaces::*;
                $(use wayland_protocols::$($extra::)+$side::__interfaces::*;)*
                wayland_scanner::generate_interfaces!($file);
            }
            use self::__interfaces::*;

            wayland_scanner::$generate!($file);
        }
    };
}

protocols! {
    glass: "../../protocols/kestrel-glass-v1.xml";
    toplevel_control: "../../protocols/kestrel-toplevel-control-v1.xml", ext::foreign_toplevel_list::v1;
    decoration: "../../protocols/kestrel-decoration-v1.xml", ext::foreign_toplevel_list::v1, xdg::shell;
    shortcuts: "../../protocols/kestrel-shortcuts-v1.xml";
    lock: "../../protocols/kestrel-lock-v1.xml";
    input_sources: "../../protocols/kestrel-input-sources-v1.xml";
    activation: "../../protocols/kestrel-activation-v1.xml";
    access: "../../protocols/kestrel-access-v1.xml";
    input_mode: "../../protocols/kestrel-input-mode-v1.xml";
    window_overlap: "../../protocols/kestrel-window-overlap-v1.xml";
    window_recordings: "../../protocols/kestrel-window-recordings-v1.xml";
    window_preview: "../../protocols/kestrel-window-preview-v1.xml", ext::foreign_toplevel_list::v1;
    area_capture: "../../protocols/kestrel-area-capture-v1.xml", ext::image_capture_source::v1;
    remote_input: "../../protocols/kestrel-remote-input-v1.xml", ext::image_capture_source::v1;
    window: "../../protocols/kestrel-window-v1.xml", xdg::shell;
    color: "../../protocols/kestrel-color-v1.xml";
    display_hold: "../../protocols/kestrel-display-hold-v1.xml";
    display_power: "../../protocols/kestrel-display-power-v1.xml";
    screen_sharing: "../../protocols/kestrel-screen-sharing-v1.xml";
    alert: "../../protocols/kestrel-alert-v1.xml", xdg::shell;
    alert_shell: "../../protocols/kestrel-alert-shell-v1.xml", ext::foreign_toplevel_list::v1;
    workspaces: "../../protocols/kestrel-workspaces-v1.xml";
    swipes: "../../protocols/kestrel-swipes-v1.xml";
    motion: "../../protocols/kestrel-motion-v1.xml";
    pens: "../../protocols/kestrel-pens-v1.xml";
    semantics: "../../protocols/adler-semantics-v1.xml";
}
