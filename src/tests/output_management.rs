use wayland_client::protocol::wl_output::Transform;
use swayward_config::Config;

use super::client::{ClientId, OutputConfigurationResult};
use super::Fixture;
use smithay::reexports::wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_head_v1::ZwlrOutputHeadV1, zwlr_output_manager_v1::ZwlrOutputManagerV1,
};

fn output_manager_fixture() -> (
    Fixture,
    ClientId,
    ZwlrOutputManagerV1,
    u32,
    ZwlrOutputHeadV1,
) {
    let mut fixture = Fixture::new();
    fixture.add_output(1, (1920, 1080));
    fixture.niri_state().refresh_ipc_outputs();
    let client = fixture.add_client();
    fixture.roundtrip(client);
    let state = &fixture.client(client).state;
    let manager = state.output_manager.clone().unwrap();
    let serial = *state.output_manager_serials.last().unwrap();
    let head = state.output_heads[0].proxy.clone();
    (fixture, client, manager, serial, head)
}

fn output_head(f: &mut Fixture, client: ClientId, name: &str) -> ZwlrOutputHeadV1 {
    f.client(client)
        .state
        .output_heads
        .iter()
        .find(|head| head.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing output head {name}"))
        .proxy
        .clone()
}

#[test]
fn test_does_not_apply_output_changes() {
    let (mut f, client, manager, serial, head) = output_manager_fixture();
    let qh = f.client(client).qh.clone();
    let config = manager.create_configuration(serial, &qh, ());
    config.disable_head(&head);
    config.test();
    f.roundtrip(client);

    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Succeeded]
    );
    assert!(f.swayward().config.borrow().outputs.0.is_empty());
    assert_eq!(f.swayward().global_space.outputs().count(), 1);
}

#[test]
fn apply_can_disable_the_last_output() {
    let (mut f, client, manager, serial, head) = output_manager_fixture();
    let qh = f.client(client).qh.clone();
    let config = manager.create_configuration(serial, &qh, ());
    config.disable_head(&head);
    config.apply();
    f.roundtrip(client);

    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Succeeded]
    );
    assert!(f.swayward().config.borrow().outputs.0[0].off);
}

#[test]
fn applying_an_outdated_configuration_is_cancelled() {
    let (mut f, client, manager, serial, head) = output_manager_fixture();
    let qh = f.client(client).qh.clone();
    let config = manager.create_configuration(serial, &qh, ());
    config.disable_head(&head);
    f.roundtrip(client);
    let output = f.niri_output(1);
    f.swayward().remove_output(&output);
    f.niri_state().backend.headless().retain_ipc_outputs(&[]);
    f.swayward().ipc_outputs_changed = true;
    f.niri_state().refresh_ipc_outputs();
    f.roundtrip(client);
    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Cancelled]
    );

    config.apply();
    f.roundtrip(client);
    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Cancelled]
    );
}

#[test]
fn removed_head_cannot_be_enabled_by_a_new_configuration() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    f.niri_state().refresh_ipc_outputs();
    let client = f.add_client();
    f.roundtrip(client);

    let (manager, head) = {
        let state = &f.client(client).state;
        (
            state.output_manager.clone().unwrap(),
            state.output_heads[0].proxy.clone(),
        )
    };
    let output = f.niri_output(1);
    f.swayward().remove_output(&output);
    f.niri_state().backend.headless().retain_ipc_outputs(&[]);
    f.swayward().ipc_outputs_changed = true;
    f.niri_state().refresh_ipc_outputs();
    f.roundtrip(client);

    let serial = *f
        .client(client)
        .state
        .output_manager_serials
        .last()
        .unwrap();
    let qh = f.client(client).qh.clone();
    let config = manager.create_configuration(serial, &qh, ());
    config.enable_head(&head, &qh, ());
    config.apply();
    f.double_roundtrip(client);

    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Succeeded]
    );
    assert!(f.swayward().config.borrow().outputs.0.is_empty());
}

fn assert_added_current_mode_is_announced(was_enabled: bool) {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let outputs = f.niri_state().backend.headless().ipc_outputs();
    if !was_enabled {
        outputs
            .lock()
            .unwrap()
            .values_mut()
            .next()
            .unwrap()
            .current_mode = None;
    }
    f.niri_state().refresh_ipc_outputs();
    let client = f.add_client();
    f.roundtrip(client);
    let head = &f.client(client).state.output_heads[0];
    assert_eq!(head.enabled, Some(was_enabled));
    assert_eq!(head.modes.len(), 1);

    {
        let mut outputs = outputs.lock().unwrap();
        let output = outputs.values_mut().next().unwrap();
        output.modes.push(swayward_ipc::Mode {
            width: 1280,
            height: 720,
            refresh_rate: 60_000,
            is_preferred: false,
        });
        output.current_mode = Some(1);
    }
    f.swayward().ipc_outputs_changed = true;
    f.niri_state().refresh_ipc_outputs();
    f.roundtrip(client);
    let head = &f.client(client).state.output_heads[0];
    assert_eq!(head.enabled, Some(true));
    assert_eq!(head.modes.len(), 2);
    assert_eq!(head.current_mode.as_ref(), Some(&head.modes[1]));
}

#[test]
fn added_output_mode_is_announced_when_selected() {
    assert_added_current_mode_is_announced(true);
}

#[test]
fn added_output_mode_is_announced_when_enabling_head() {
    assert_added_current_mode_is_announced(false);
}

#[test]
fn removed_mode_is_rejected_before_it_can_configure_a_head() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    {
        let outputs = f.niri_state().backend.headless().ipc_outputs();
        let mut outputs = outputs.lock().unwrap();
        outputs
            .values_mut()
            .next()
            .unwrap()
            .modes
            .push(swayward_ipc::Mode {
                width: 1280,
                height: 720,
                refresh_rate: 60_000,
                is_preferred: false,
            });
    }
    f.niri_state().refresh_ipc_outputs();
    let client = f.add_client();
    f.roundtrip(client);

    let (manager, head, removed_mode) = {
        let state = &f.client(client).state;
        (
            state.output_manager.clone().unwrap(),
            state.output_heads[0].proxy.clone(),
            state.output_heads[0].modes[1].clone(),
        )
    };
    let outputs = f.niri_state().backend.headless().ipc_outputs();
    let mut outputs = outputs.lock().unwrap();
    let output = outputs.values_mut().next().unwrap();
    output.modes = vec![swayward_ipc::Mode {
        width: 1920,
        height: 1080,
        refresh_rate: 60_000,
        is_preferred: true,
    }];
    output.current_mode = Some(0);
    drop(outputs);
    f.swayward().ipc_outputs_changed = true;
    f.niri_state().refresh_ipc_outputs();
    f.roundtrip(client);

    let serial = *f
        .client(client)
        .state
        .output_manager_serials
        .last()
        .unwrap();
    let qh = f.client(client).qh.clone();
    let config = manager.create_configuration(serial, &qh, ());
    let config_head = config.enable_head(&head, &qh, ());
    config_head.set_mode(&removed_mode);
    f.client(client).connection.flush().unwrap();
    f.dispatch();
    f.client(client).dispatch_unchecked();

    let error = f.client(client).connection.protocol_error().unwrap();
    assert_eq!(error.object_interface, "zwlr_output_configuration_head_v1");
    assert_eq!(error.code, 2);
    assert!(f.swayward().config.borrow().outputs.0.is_empty());
}

#[test]
fn apply_uses_the_persistent_output_config_path() {
    let (mut f, client, manager, serial, head) = output_manager_fixture();
    let mode = f.client(client).state.output_heads[0].modes[0].clone();
    let qh = f.client(client).qh.clone();
    let config = manager.create_configuration(serial, &qh, ());
    let head_config = config.enable_head(&head, &qh, ());
    head_config.set_mode(&mode);
    head_config.set_scale(1.5);
    head_config.set_transform(Transform::_90);
    head_config.set_position(200, 300);
    config.apply();
    f.roundtrip(client);

    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Succeeded]
    );
    {
        let config = f.swayward().config.borrow();
        let output = &config.outputs.0[0];
        assert_eq!(output.name, "headless-1");
        assert_eq!(output.scale.unwrap().0, 1.5);
        assert_eq!(output.transform, swayward_ipc::Transform::_90);
        assert_eq!(
            output.position,
            Some(swayward_config::Position { x: 200, y: 300 })
        );
        assert_eq!(output.mode.as_ref().unwrap().mode.width, 1920);
        assert_eq!(output.mode.as_ref().unwrap().mode.height, 1080);
    }

    let smithay_output = f.niri_output(1);
    assert_eq!(smithay_output.current_scale().fractional_scale(), 1.5);
    assert_eq!(
        smithay_output.current_transform(),
        smithay::utils::Transform::_90
    );
}

#[test]
fn reconnecting_an_output_restores_its_configured_layout() {
    let config = Config::parse_mem(
        r#"
        output "headless-1" {
            layout {
                smart-gaps "inverse-outer"
                outer-gaps { left 950; right 950; top 20; bottom 20; }
            }
        }
        "#,
    )
    .unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1920, 1080));
    f.niri_state().refresh_ipc_outputs();
    let client = f.add_client();
    f.roundtrip(client);

    // Disconnect headless-1, as a monitor hot-unplug would.
    let output = f
        .swayward()
        .global_space
        .outputs()
        .find(|output| output.name() == "headless-1")
        .unwrap()
        .clone();
    f.swayward().remove_output(&output);
    f.niri_state()
        .backend
        .headless()
        .retain_ipc_outputs(&["headless-2".to_owned()]);
    f.swayward().ipc_outputs_changed = true;
    f.niri_state().refresh_ipc_outputs();
    f.roundtrip(client);

    // Apply a configuration for the remaining head only.
    let qh = f.client(client).qh.clone();
    let head2 = output_head(&mut f, client, "headless-2");
    let serial = *f
        .client(client)
        .state
        .output_manager_serials
        .last()
        .unwrap();
    let manager = f.client(client).state.output_manager.clone().unwrap();
    let config = manager.create_configuration(serial, &qh, ());
    config.enable_head(&head2, &qh, ());
    config.apply();
    f.roundtrip(client);
    assert_eq!(
        f.client(client).state.output_configuration_results,
        [OutputConfigurationResult::Succeeded]
    );

    // Reconnect headless-1. Its monitor must use the preserved layout config.
    f.add_output(1, (1920, 1080));
    f.niri_state().refresh_ipc_outputs();
    let output = f
        .swayward()
        .global_space
        .outputs()
        .find(|output| output.name() == "headless-1")
        .unwrap()
        .clone();
    let monitor = f.swayward().layout.monitor_for_output(&output).unwrap();
    assert!(monitor.layout_config().is_some());
}
