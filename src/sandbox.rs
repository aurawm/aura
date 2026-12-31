//! wp-security-context. Flatpak and the like open a door of their own for the programs in a
//! sandbox, and aura knows by that who they are.
//!
//! Such a program shows its windows like any other. What concerns the whole session is none
//! of its business: pictures of the screen, what others copy, their windows and the
//! workspaces, typing and clicking for the user, locking the screen, and panels. It does not
//! even hear that there is something of this kind, and has to ask through a portal.

use std::sync::Arc;

use smithay::reexports::wayland_server::Client;
use smithay::wayland::security_context::{
    SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
};
use tracing::{debug, warn};

use crate::handlers::ClientState;
use crate::state::Aura;

/// Whether a program may do everything that the user may.
pub fn is_trusted(client: &Client) -> bool {
    let state = client.get_data::<ClientState>();
    state.is_some_and(|state| state.sandbox.is_none())
}

/// Has the programs that may do everything find a global. The others do not even hear of it.
/// If somebody has to remember who uses it, that goes behind it.
macro_rules! offer_to_trusted {
    ($manager:ty) => {
        $crate::sandbox::offer_to_trusted!($manager, |_state, _manager| {});
    };
    ($manager:ty, |$state:ident, $object:ident| $remember:block) => {
        impl ::smithay::reexports::wayland_server::GlobalDispatch<$manager, ()>
            for $crate::state::Aura
        {
            fn bind(
                $state: &mut Self,
                _display: &::smithay::reexports::wayland_server::DisplayHandle,
                _client: &::smithay::reexports::wayland_server::Client,
                manager: ::smithay::reexports::wayland_server::New<$manager>,
                _data: &(),
                data_init: &mut ::smithay::reexports::wayland_server::DataInit<'_, Self>,
            ) {
                let $object = data_init.init(manager, ());
                $remember
            }

            fn can_view(client: ::smithay::reexports::wayland_server::Client, _data: &()) -> bool {
                $crate::sandbox::is_trusted(&client)
            }
        }
    };
}
pub(crate) use offer_to_trusted;

impl SecurityContextHandler for Aura {
    fn context_created(&mut self, door: SecurityContextListenerSource, context: SecurityContext) {
        debug!(
            "programs come from the sandbox {} of {}",
            context.app_id.as_deref().unwrap_or("without a name"),
            context.sandbox_engine.as_deref().unwrap_or("somebody"),
        );
        let opened = self
            .event_loop
            .insert_source(door, move |stream, _, state| {
                let client = Arc::new(ClientState::from_sandbox(context.clone()));
                if let Err(err) = state.display.insert_client(stream, client) {
                    warn!("cannot accept a client from a sandbox: {err}");
                }
            });
        if let Err(err) = opened {
            warn!("no program can come from a sandbox: {err}");
        }
    }
}

smithay::delegate_security_context!(Aura);
