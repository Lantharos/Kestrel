//! Bindings for the Wayland protocols Kestrel publishes, generated from the
//! specifications in the repository's `protocols` folder.

pub mod glass {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-glass-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-glass-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-glass-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-glass-v1.xml");
    }
}

pub mod toplevel_control {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!(
                "../../protocols/kestrel-toplevel-control-v1.xml"
            );
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-toplevel-control-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::ext::foreign_toplevel_list::v1::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_protocols::ext::foreign_toplevel_list::v1::server::__interfaces::*;
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!(
                "../../protocols/kestrel-toplevel-control-v1.xml"
            );
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-toplevel-control-v1.xml");
    }
}

pub mod decoration {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;
        use wayland_protocols::xdg::shell::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
            use wayland_protocols::xdg::shell::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-decoration-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-decoration-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::ext::foreign_toplevel_list::v1::server::*;
        use wayland_protocols::xdg::shell::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_protocols::ext::foreign_toplevel_list::v1::server::__interfaces::*;
            use wayland_protocols::xdg::shell::server::__interfaces::*;
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-decoration-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-decoration-v1.xml");
    }
}

pub mod shortcuts {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-shortcuts-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-shortcuts-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-shortcuts-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-shortcuts-v1.xml");
    }
}

pub mod lock {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-lock-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-lock-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-lock-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-lock-v1.xml");
    }
}

pub mod input_sources {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-input-sources-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-input-sources-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-input-sources-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-input-sources-v1.xml");
    }
}

pub mod activation {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-activation-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-activation-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-activation-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-activation-v1.xml");
    }
}

pub mod access {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-access-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-access-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-access-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-access-v1.xml");
    }
}

pub mod input_mode {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-input-mode-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-input-mode-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-input-mode-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-input-mode-v1.xml");
    }
}

pub mod window_overlap {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-window-overlap-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-window-overlap-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-window-overlap-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-window-overlap-v1.xml");
    }
}

pub mod window_recordings {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!(
                "../../protocols/kestrel-window-recordings-v1.xml"
            );
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-window-recordings-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!(
                "../../protocols/kestrel-window-recordings-v1.xml"
            );
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-window-recordings-v1.xml");
    }
}

pub mod window_preview {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-window-preview-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-window-preview-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::ext::foreign_toplevel_list::v1::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_protocols::ext::foreign_toplevel_list::v1::server::__interfaces::*;
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-window-preview-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-window-preview-v1.xml");
    }
}

pub mod area_capture {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;
        use wayland_protocols::ext::image_capture_source::v1::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols::ext::image_capture_source::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-area-capture-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-area-capture-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::ext::image_capture_source::v1::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_protocols::ext::image_capture_source::v1::server::__interfaces::*;
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-area-capture-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-area-capture-v1.xml");
    }
}

pub mod remote_input {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_protocols::ext::image_capture_source::v1::client::*;

        pub mod __interfaces {
            use wayland_protocols::ext::image_capture_source::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-remote-input-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-remote-input-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::ext::image_capture_source::v1::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            use wayland_protocols::ext::image_capture_source::v1::server::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-remote-input-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-remote-input-v1.xml");
    }
}

pub mod window {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_protocols::xdg::shell::client::*;

        pub mod __interfaces {
            use wayland_protocols::xdg::shell::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-window-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-window-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::xdg::shell::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            use wayland_protocols::xdg::shell::server::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-window-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-window-v1.xml");
    }
}

pub mod color {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-color-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-color-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-color-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-color-v1.xml");
    }
}

pub mod display_hold {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-display-hold-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-display-hold-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-display-hold-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-display-hold-v1.xml");
    }
}

pub mod display_power {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-display-power-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-display-power-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-display-power-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-display-power-v1.xml");
    }
}

pub mod screen_sharing {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-screen-sharing-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-screen-sharing-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-screen-sharing-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-screen-sharing-v1.xml");
    }
}

pub mod alert {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_protocols::xdg::shell::client::*;

        pub mod __interfaces {
            use wayland_protocols::xdg::shell::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-alert-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-alert-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::xdg::shell::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            use wayland_protocols::xdg::shell::server::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-alert-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-alert-v1.xml");
    }
}

pub mod alert_shell {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-alert-shell-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-alert-shell-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        use wayland_protocols::ext::foreign_toplevel_list::v1::server::*;
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_protocols::ext::foreign_toplevel_list::v1::server::__interfaces::*;
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-alert-shell-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-alert-shell-v1.xml");
    }
}

pub mod workspaces {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-workspaces-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-workspaces-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-workspaces-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-workspaces-v1.xml");
    }
}

pub mod swipes {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-swipes-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-swipes-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-swipes-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-swipes-v1.xml");
    }
}

pub mod motion {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-motion-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-motion-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-motion-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-motion-v1.xml");
    }
}
pub mod pens {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-pens-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/kestrel-pens-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;

        pub mod __interfaces {
            wayland_scanner::generate_interfaces!("../../protocols/kestrel-pens-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/kestrel-pens-v1.xml");
    }
}

pub mod semantics {
    #[cfg(feature = "client")]
    pub mod client {
        #[allow(clippy::single_component_path_imports)]
        use wayland_client;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/adler-semantics-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("../../protocols/adler-semantics-v1.xml");
    }

    #[cfg(feature = "server")]
    pub mod server {
        #[allow(clippy::single_component_path_imports)]
        use wayland_server;
        use wayland_server::protocol::*;

        pub mod __interfaces {
            use wayland_server::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!("../../protocols/adler-semantics-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_server_code!("../../protocols/adler-semantics-v1.xml");
    }
}
