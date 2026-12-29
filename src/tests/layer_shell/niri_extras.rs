/// Sway has no overview. This test protects swayward's retained niri-extra
/// overview from a layer surface holding on-demand keyboard focus.
#[test]
fn opening_the_overview_takes_focus_from_an_on_demand_layer() {
    // compute_focus checks Layer::Top before the overview, so a bar holding
    // on-demand keyboard focus swallowed every key once the overview opened:
    // no bind fired at all, while the mouse still worked. Clicking a waybar
    // module is enough to grant that focus.
    let mut config = swayward_config::Config::default();
    config.animations.off = true;
    let mut f = Fixture::with_config(config);
    f.add_output(1, (800, 600));
    let client = f.add_client();
    map_layer(
        &mut f,
        client,
        Layer::Top,
        "bar",
        LayerConfigureProps {
            anchor: Some(Anchor::Left | Anchor::Right | Anchor::Top),
            size: Some((0, 30)),
            exclusive_zone: Some(30),
            kb_interactivity: Some(KeyboardInteractivity::OnDemand),
            ..Default::default()
        },
    );

    // Grant the bar on-demand focus, as clicking one of its modules does.
    let mapped = f
        .swayward()
        .mapped_layer_surfaces
        .keys()
        .next()
        .cloned()
        .expect("the bar is mapped");
    f.swayward().layer_shell_on_demand_focus = Some(mapped);
    f.niri_state().update_keyboard_focus();
    assert!(
        matches!(
            f.swayward().keyboard_focus,
            crate::swayward::KeyboardFocus::LayerShell { .. }
        ),
        "the bar should hold focus before the overview opens, got {:?}",
        f.swayward().keyboard_focus
    );

    f.niri_state().handle_bind(swayward_config::Bind {
        key: swayward_config::Key {
            trigger: swayward_config::Trigger::Keysym(smithay::input::keyboard::Keysym::o),
            modifiers: swayward_config::Modifiers::COMPOSITOR,
        },
        action: swayward_config::Action::ToggleOverview,
        mouse_regions: swayward_config::MouseRegions::empty(),
        input_device: "*".into(),
        group: None,
        release: false,
        repeat: false,
        cooldown: None,
        allow_when_locked: false,
        allow_inhibiting: true,
        hotkey_overlay_title: None,
    });
    f.niri_state().update_keyboard_focus();

    assert!(
        f.swayward().keyboard_focus.is_overview(),
        "the overview must take focus from the bar, got {:?}",
        f.swayward().keyboard_focus
    );
}

fn set_interactivity(
    f: &mut Fixture,
    client: ClientId,
    surface: &wayland_client::protocol::wl_surface::WlSurface,
    interactivity: KeyboardInteractivity,
) {
    let layer = f.client(client).layer(surface);
    layer.set_configure_props(LayerConfigureProps {
        kb_interactivity: Some(interactivity),
        ..Default::default()
    });
    layer.commit();
}

/// Typing in the overview focuses the launcher and sends it the key, while navigation keys,
/// other non-typing keys and bare modifiers leave the overview focused.
#[test]
fn focus_on_type_in_overview() {
    use crate::tests::ipc::key_event;

    const BACKSPACE: u32 = 22;
    const Q: u32 = 24;
    const SHIFT: u32 = 50;
    const LEFT: u32 = 113;

    for (rule, expected) in [("true", true), ("false", false)] {
        let mut config = swayward_config::Config::parse_mem(&format!(
            "layer-rule {{ focus-on-type-in-overview {rule}; }}"
        ))
        .unwrap();
        config.animations.off = true;
        let mut f = Fixture::with_config(config);
        f.add_output(1, (1920, 1080));
        let client = f.add_client();
        f.swayward().layout.toggle_overview();

        // Going from none to on-demand gives no automatic focus.
        let surface = map_layer(
            &mut f,
            client,
            Layer::Overlay,
            "launcher",
            LayerConfigureProps {
                size: Some((100, 100)),
                kb_interactivity: Some(KeyboardInteractivity::None),
                ..Default::default()
            },
        );
        set_interactivity(&mut f, client, &surface, KeyboardInteractivity::OnDemand);
        f.double_roundtrip(client);
        assert!(f.swayward().keyboard_focus.is_overview());

        for key in [LEFT, BACKSPACE, SHIFT] {
            key_event(&mut f, key, true);
            key_event(&mut f, key, false);
            f.roundtrip(client);
            assert!(f.swayward().keyboard_focus.is_overview(), "key {key}");
        }
        assert!(f.client(client).state.keyboard_key_events.is_empty());

        key_event(&mut f, Q, true);
        key_event(&mut f, Q, false);
        f.roundtrip(client);
        let keys = std::mem::take(&mut f.client(client).state.keyboard_key_events);
        if !expected {
            assert!(f.swayward().keyboard_focus.is_overview());
            assert!(keys.is_empty());
            continue;
        }
        assert_eq!(focused_surface_id(&mut f), surface.id().protocol_id());
        assert_eq!(keys, [Q - 8, Q - 8]);

        // The launcher can hand the focus back to the overview.
        set_interactivity(&mut f, client, &surface, KeyboardInteractivity::None);
        set_interactivity(&mut f, client, &surface, KeyboardInteractivity::OnDemand);
        f.double_roundtrip(client);
        assert!(f.swayward().keyboard_focus.is_overview());
    }
}
