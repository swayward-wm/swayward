use super::*;

fn split(layout: NodeLayout, nodes: Vec<Node>) -> Node {
    common_node(CommonNodeContext {
        id: 0,
        node_type: NodeType::Con,
        layout,
        orientation: "none",
        name: None,
        rect: Rect::default(),
        nodes,
        floating_nodes: vec![],
        focus: vec![],
        focused: false,
        properties: NodeProperties::None {},
    })
}

fn view(app_id: Option<&str>) -> Node {
    let mut node = split(NodeLayout::None, vec![]);
    node.properties = NodeProperties::View(ViewProperties {
        allow_tearing: false,
        app_id: app_id.map(Into::into),
        foreign_toplevel_identifier: None,
        idle_inhibitors: IdleInhibitors {
            application: "none".into(),
            user: "none".into(),
        },
        inhibit_idle: false,
        max_render_time: 0,
        pid: None,
        sandbox_app_id: None,
        sandbox_engine: None,
        sandbox_instance_id: None,
        shell: None,
        tag: None,
        visible: true,
    });
    node
}

/// Sway's `container_build_representation` (`sway/sway/tree/container.c:
/// 702-745`): one letter per layout, a view by its identifier or "(null)",
/// and a split child by its title, which defaults to its own representation
/// (`parse_title_format`, :632-638). The empty-split row pins swayward's
/// choice; sway rarely keeps an empty split long enough to report one.
#[test]
fn representation_follows_sways_container_build_representation() {
    let cases = [
        (NodeLayout::SplitH, vec![], "H[]"),
        (NodeLayout::SplitV, vec![], "V[]"),
        (
            NodeLayout::SplitH,
            vec![
                view(Some("a")),
                split(NodeLayout::SplitV, vec![view(Some("b")), view(Some("c"))]),
            ],
            "H[a V[b c]]",
        ),
        (
            NodeLayout::Tabbed,
            vec![
                view(Some("a")),
                split(NodeLayout::Stacked, vec![view(Some("b"))]),
            ],
            "T[a S[b]]",
        ),
        (NodeLayout::SplitH, vec![view(None)], "H[(null)]"),
        (
            NodeLayout::SplitV,
            vec![split(NodeLayout::SplitH, vec![])],
            "V[(null)]",
        ),
        (NodeLayout::None, vec![view(Some("a"))], "D[a]"),
    ];
    for (layout, children, expected) in cases {
        assert_eq!(tree_representation(layout, &children), expected);
    }
}

/// Every id namespace stays inside its own block, so an output, workspace,
/// container and window can never share a wire id, and none can reach the
/// root or scratch ids.
#[test]
fn id_namespaces_are_disjoint() {
    let block = |id: i64| id.div_euclid(ID_NAMESPACE_SIZE);
    for name in ["HEADLESS-1", "headless-1", "DP-1", "HDMI-A-2", "eDP-1"] {
        assert_eq!(block(output_id(name)), 1, "{name}");
    }
    for raw in [0, 1, 99_999_999] {
        assert_eq!(block(workspace_id(raw)), 2);
        assert_eq!(block(container_id(NodeId(raw))), 3);
        assert_eq!(block(window_id_from_raw(raw)), 4);
    }
    for reserved in [ROOT_ID, SCRATCH_OUTPUT_ID, SCRATCH_WORKSPACE_ID] {
        assert!(!(1..=4).contains(&block(reserved)), "{reserved}");
    }
}

fn map_titled(f: &mut crate::tests::fixture::Fixture, title: &str) {
    // These tests reuse the fixture's first client.
    let client = f.state.clients[0].id;
    let window = f.client(client).create_window();
    window.set_title(title);
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(32, 32);
    window.ack_last_and_commit();
    f.double_roundtrip(client);
}

fn command(f: &mut crate::tests::fixture::Fixture, command: &str) {
    let reply = crate::command::execute(f.niri_state(), command);
    assert!(
        reply.iter().all(|result| result.success),
        "{command}: {reply:?}"
    );
}

fn fixture_tree(f: &mut crate::tests::fixture::Fixture) -> Node {
    let s = f.swayward();
    describe_tree(
        &s.layout,
        &s.global_space,
        &s.marks_by_window,
        &s.marks_by_container,
    )
}

#[test]
fn large_tabbed_workspace_orders_floating_and_tiled_focus_by_recency() {
    let mut f = crate::tests::fixture::Fixture::new();
    f.add_output(1, (1920, 1080));
    f.add_client();
    command(&mut f, "layout tabbed");
    for i in 0..64 {
        map_titled(&mut f, &format!("pane-{i:02}"));
    }
    command(&mut f, "[title=^pane-07$] focus");
    command(&mut f, "[title=^pane-23$] focus");
    map_titled(&mut f, "floating");
    command(&mut f, "floating enable");
    command(&mut f, "[title=^pane-23$] focus");
    command(&mut f, "[title=^floating$] focus");

    let tree = fixture_tree(&mut f);
    let workspace = &tree.nodes[1].nodes[0];
    assert_eq!(workspace.layout, NodeLayout::Tabbed);
    assert_eq!(workspace.nodes.len(), 64);
    assert_eq!(workspace.floating_nodes.len(), 1);
    let tiled_ids = workspace
        .nodes
        .iter()
        .map(|node| node.id)
        .collect::<Vec<_>>();
    let floating = &workspace.floating_nodes[0];
    let expected = [floating.id, tiled_ids[23], tiled_ids[7]]
        .into_iter()
        .chain(
            (0..64)
                .rev()
                .filter(|i| ![7, 23].contains(i))
                .map(|i| tiled_ids[i]),
        )
        .collect::<Vec<_>>();
    assert_eq!(workspace.focus, expected);
    assert!(floating.focused);
    let visible_tabs = workspace
        .nodes
        .iter()
        .filter(|node| matches!(&node.properties, NodeProperties::View(props) if props.visible))
        .map(|node| node.name.as_deref().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(visible_tabs, ["pane-23"]);
}

#[test]
fn floating_group_keeps_its_children_and_place_in_scratchpad_order() {
    let mut f = crate::tests::fixture::Fixture::new();
    f.add_output(1, (1920, 1080));
    f.add_client();
    map_titled(&mut f, "hidden-old");
    command(&mut f, "move scratchpad");
    map_titled(&mut f, "group-a");
    map_titled(&mut f, "group-b");
    command(&mut f, "focus parent; layout tabbed; floating enable");
    map_titled(&mut f, "single");
    command(&mut f, "floating enable");
    let shown = fixture_tree(&mut f);
    let workspace = &shown.nodes[1].nodes[0];
    let [group, single] = workspace.floating_nodes.as_slice() else {
        panic!("expected a group below a single floating window");
    };
    assert_eq!(single.name.as_deref(), Some("single"));
    let child_names = |group: &Node| {
        group
            .nodes
            .iter()
            .map(|node| node.name.clone().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(child_names(group), ["group-a", "group-b"]);
    assert_eq!(workspace.focus, [single.id, group.id]);

    command(&mut f, &format!("[con_id={}] move scratchpad", group.id));
    map_titled(&mut f, "hidden-last");
    command(&mut f, "move scratchpad");
    let hidden = fixture_tree(&mut f);
    let scratch = &hidden.nodes[0].nodes[0];
    let [first, hidden_group, last] = scratch.floating_nodes.as_slice() else {
        panic!("expected two singles around the hidden group");
    };
    assert_eq!(first.name.as_deref(), Some("hidden-old"));
    assert_eq!(last.name.as_deref(), Some("hidden-last"));
    assert_eq!(hidden_group.id, group.id);
    assert_eq!(child_names(hidden_group), ["group-a", "group-b"]);
    assert_eq!(hidden_group.focus, group.focus);
    assert_eq!(scratch.focus, [last.id, group.id, first.id]);
}

#[test]
fn fullscreen_descendants_keep_percentages() {
    let leaf = |id, percent, fullscreen_mode| {
        let mut node = common_node(CommonNodeContext {
            id,
            node_type: NodeType::Con,
            layout: NodeLayout::None,
            orientation: "none",
            name: None,
            rect: Rect::default(),
            nodes: vec![],
            floating_nodes: vec![],
            focus: vec![],
            focused: false,
            properties: NodeProperties::None {},
        });
        node.percent = percent;
        node.fullscreen_mode = fullscreen_mode;
        node
    };
    let mut branch = common_node(CommonNodeContext {
        id: 1,
        node_type: NodeType::Con,
        layout: NodeLayout::SplitH,
        orientation: "horizontal",
        name: None,
        rect: Rect::default(),
        nodes: vec![leaf(2, Some(0.4), 0), leaf(3, Some(0.6), 1)],
        floating_nodes: vec![],
        focus: vec![],
        focused: false,
        properties: NodeProperties::None {},
    });
    branch.percent = Some(0.5);
    let mut nodes = vec![branch, leaf(4, Some(0.5), 0)];

    assert!(apply_fullscreen_state(&mut nodes, true));
    assert_eq!(nodes[0].percent, Some(0.5));
    assert_eq!(nodes[0].nodes[0].percent, Some(0.4));
    assert_eq!(nodes[0].nodes[1].percent, Some(0.6));
}

/// Clients choose floating positions freely (`move position`), so the
/// coordinates of a described node can sit at either end of `i32`. Release
/// builds check overflow too, so plain arithmetic would end the session.
#[test]
fn extreme_coordinates_saturate() {
    let at = |x, y| Rect {
        x,
        y,
        width: 100,
        height: 100,
    };
    let mut child = split(NodeLayout::SplitH, vec![view(None)]);
    child.rect = at(i32::MAX, i32::MIN);
    child.nodes[0].rect = at(i32::MAX - 1, 5);
    let mut root = split(NodeLayout::SplitH, vec![child]);
    super::workspaces::shift_descendants(&mut root, 10, -10);
    let child = &root.nodes[0];
    assert_eq!((child.rect.x, child.rect.y), (i32::MAX, i32::MIN));
    assert_eq!(
        (child.nodes[0].rect.x, child.nodes[0].rect.y),
        (i32::MAX, -5)
    );

    let frame = |x, y| ViewFrame {
        rect: at(x, y),
        border: NodeBorder::Pixel,
        border_width: 2,
        has_titlebar: false,
        edges: ResizeEdge::all(),
    };
    let content = leaf_window_rect(&frame(i32::MIN, i32::MAX), 1, None, at(1920, -1080));
    assert_eq!((content.x, content.y), (i32::MAX, i32::MIN));

    let mut hidden = split(NodeLayout::SplitH, vec![view(None)]);
    hidden.nodes[0].rect = at(0, i32::MIN);
    hidden.nodes[0].deco_rect = at(0, 0);
    drop_hidden_titlebars(&mut hidden);
    assert_eq!(hidden.nodes[0].rect.y, i32::MIN);
}
