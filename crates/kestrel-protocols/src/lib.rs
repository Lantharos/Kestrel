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
