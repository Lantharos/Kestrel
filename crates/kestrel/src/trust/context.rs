use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::sync::{Arc, Mutex};

use wayland_protocols::wp::security_context::v1::server::{
    wp_security_context_manager_v1::{self, WpSecurityContextManagerV1},
    wp_security_context_v1::{self, WpSecurityContextV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Sandboxed, Trust};
use crate::state::State;
use crate::wayland::{ClientState, unconfined};

pub(crate) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, WpSecurityContextManagerV1, ()>(1, ());
}

struct Context {
    listener: UnixListener,
    close: OwnedFd,
    sandboxed: Sandboxed,
}

type Pending = Mutex<Option<Context>>;

#[derive(Default)]
pub(crate) struct SecurityContexts {
    listening: HashMap<u64, Context>,
    closing: HashMap<u64, u64>,
}

impl State {
    fn listen_for_sandbox(&mut self, context: Context) {
        let listening = self.poller.reserve();
        let closing = self.poller.reserve();
        let watched = context
            .listener
            .set_nonblocking(true)
            .map_err(Into::into)
            .and_then(|()| self.poller.watch(&context.listener, listening))
            .and_then(|()| self.poller.watch(&context.close, closing));
        if let Err(error) = watched {
            eprintln!("kestrel: a sandbox engine's socket can't be listened on: {error}");
            return;
        }
        self.security_contexts.listening.insert(listening, context);
        self.security_contexts.closing.insert(closing, listening);
    }

    pub(crate) fn security_context_ready(&mut self, token: u64) -> bool {
        if let Some(listening) = self.security_contexts.closing.remove(&token) {
            if let Some(context) = self.security_contexts.listening.remove(&listening) {
                let _ = self.poller.unwatch(&context.listener);
                let _ = self.poller.unwatch(&context.close);
            }
            return true;
        }
        let Some(context) = self.security_contexts.listening.get(&token) else {
            return false;
        };
        while let Ok((stream, _)) = context.listener.accept() {
            let client = ClientState {
                inputs: self.activation.inputs,
                xwayland: false,
                trust: Trust::of_context(context.sandboxed.clone(), &self.permitted),
            };
            if let Err(error) = self.display.insert_client(stream, Arc::new(client)) {
                eprintln!("kestrel: a sandboxed app couldn't connect: {error}");
            }
        }
        true
    }
}

impl GlobalDispatch<WpSecurityContextManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpSecurityContextManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<WpSecurityContextManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpSecurityContextManagerV1,
        request: wp_security_context_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let wp_security_context_manager_v1::Request::CreateListener {
            id,
            listen_fd,
            close_fd,
        } = request
        else {
            return;
        };
        if !rustix::net::sockopt::socket_acceptconn(&listen_fd).unwrap_or(false) {
            data_init.init(id, Mutex::new(None));
            manager.post_error(
                wp_security_context_manager_v1::Error::InvalidListenFd,
                "listen_fd is not a listening socket",
            );
            return;
        }
        data_init.init(
            id,
            Mutex::new(Some(Context {
                listener: UnixListener::from(listen_fd),
                close: close_fd,
                sandboxed: Sandboxed::default(),
            })),
        );
    }
}

impl Dispatch<WpSecurityContextV1, Pending> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpSecurityContextV1,
        request: wp_security_context_v1::Request,
        pending: &Pending,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut pending = pending.lock().expect("never poisoned");
        if matches!(request, wp_security_context_v1::Request::Destroy) {
            return;
        }
        let Some(context) = pending.as_mut() else {
            resource.post_error(
                wp_security_context_v1::Error::AlreadyUsed,
                "the security context was already committed",
            );
            return;
        };
        let (field, value) = match request {
            wp_security_context_v1::Request::SetSandboxEngine { name } => {
                (&mut context.sandboxed.engine, name)
            }
            wp_security_context_v1::Request::SetAppId { app_id } => {
                (&mut context.sandboxed.app_id, app_id)
            }
            wp_security_context_v1::Request::SetInstanceId { instance_id } => {
                (&mut context.sandboxed.instance_id, instance_id)
            }
            wp_security_context_v1::Request::Commit => {
                let context = pending.take().expect("checked above");
                state.listen_for_sandbox(context);
                return;
            }
            _ => return,
        };
        if field.is_some() {
            resource.post_error(
                wp_security_context_v1::Error::AlreadySet,
                "the security context metadata was already set",
            );
            return;
        }
        *field = Some(value);
    }
}
