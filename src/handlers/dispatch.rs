//! Smithay delegates these requests directly to protocol objects. Intercept requests that
//! have no compositor veto hook before the delegate can publish data or install a constraint.
use std::any::Any;

use smithay::reexports::wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1 as ext_device, ext_data_control_manager_v1 as ext_manager,
};
use smithay::reexports::wayland_protocols::wp::pointer_constraints::zv1::server::zwp_pointer_constraints_v1 as constraints;
use smithay::reexports::wayland_protocols::wp::primary_selection::zv1::server::zwp_primary_selection_device_v1 as primary;
use smithay::reexports::wayland_protocols_wlr::data_control::v1::server::{
    zwlr_data_control_device_v1 as wlr_device, zwlr_data_control_manager_v1 as wlr_manager,
};
use smithay::wayland::{Dispatch2, GlobalDispatch2};
use wayland_server::backend::ClientId;
use wayland_server::protocol::wl_data_device;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::swayward::State;

// Like delegate_dispatch2!, except that the request path can consult compositor state.
impl<I, U> Dispatch<I, U> for State
where
    I: Resource,
    I::Request: 'static,
    U: Dispatch2<I, Self>,
{
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &I,
        request: I::Request,
        data: &U,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let mut request = Some(request);
        if state.swayward.is_locked() && deny_while_locked(&mut request, init) {
            return;
        }
        data.request(state, client, resource, request.unwrap(), dh, init);
    }

    fn destroyed(state: &mut Self, client: ClientId, resource: &I, data: &U) {
        data.destroyed(state, client, resource);
    }
}

impl<I: Resource, U: GlobalDispatch2<I, Self>> GlobalDispatch<I, U> for State {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<I>,
        data: &U,
        init: &mut DataInit<'_, Self>,
    ) {
        data.bind(state, dh, client, resource, init);
    }

    fn can_view(client: Client, data: &U) -> bool {
        data.can_view(&client)
    }
}

fn deny_while_locked(request: &mut dyn Any, init: &mut DataInit<'_, State>) -> bool {
    if let Some(request) = request.downcast_mut::<Option<wlr_manager::Request>>() {
        if matches!(request, Some(wlr_manager::Request::GetDataDevice { .. })) {
            let Some(wlr_manager::Request::GetDataDevice { id, .. }) = request.take() else {
                unreachable!();
            };
            init.init(id, InertObject).finished();
            return true;
        }
    }
    if let Some(request) = request.downcast_mut::<Option<ext_manager::Request>>() {
        if matches!(request, Some(ext_manager::Request::GetDataDevice { .. })) {
            let Some(ext_manager::Request::GetDataDevice { id, .. }) = request.take() else {
                unreachable!();
            };
            init.init(id, InertObject).finished();
            return true;
        }
    }
    if let Some(request) = request.downcast_mut::<Option<constraints::Request>>() {
        if matches!(
            request,
            Some(
                constraints::Request::LockPointer { .. }
                    | constraints::Request::ConfinePointer { .. }
            )
        ) {
            match request.take().unwrap() {
                constraints::Request::LockPointer { id, .. } => {
                    init.init(id, InertObject);
                }
                constraints::Request::ConfinePointer { id, .. } => {
                    init.init(id, InertObject);
                }
                _ => unreachable!(),
            }
            return true;
        }
    }

    // SelectionHandler::new_selection is only a notification. Returning from it does
    // not keep Smithay from updating and broadcasting the selection.
    // Existing client-backed offers are dispatched by Smithay's private ObjectData,
    // not Dispatch2. Revoking Receive on those offers requires a Smithay change.
    matches!(
        request.downcast_ref(),
        Some(Some(wl_data_device::Request::SetSelection { .. }))
    ) || matches!(
        request.downcast_ref(),
        Some(Some(primary::Request::SetSelection { .. }))
    ) || matches!(
        request.downcast_ref(),
        Some(Some(
            wlr_device::Request::SetSelection { .. }
                | wlr_device::Request::SetPrimarySelection { .. }
        ))
    ) || matches!(
        request.downcast_ref(),
        Some(Some(
            ext_device::Request::SetSelection { .. }
                | ext_device::Request::SetPrimarySelection { .. }
        ))
    )
}

// Wayland new_id arguments must be initialized; rejected objects accept teardown but
// have no seat, selection, or pointer-constraint state.
struct InertObject;

impl<I: Resource> Dispatch2<I, State> for InertObject {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &I,
        _request: I::Request,
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, State>,
    ) {
    }
}
