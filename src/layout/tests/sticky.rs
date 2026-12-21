//! Sticky windows.

use super::*;

#[test]
fn sticky_window_does_not_keep_focus_on_an_empty_workspace_switch() {
    let mut layout = Layout::default();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddWindow {
        params: TestWindowParams {
            is_floating: true,
            ..TestWindowParams::new(0)
        },
    }
    .apply(&mut layout);
    assert!(layout.set_window_sticky(&0, "enable"));

    layout
        .activate_sway_workspace(crate::command::WorkspaceTarget::Name("2".into()))
        .unwrap();

    assert!(layout.active_workspace().unwrap().active_window().is_none());
    assert_eq!(
        layout.window_workspace_id(&0),
        Some(layout.active_workspace().unwrap().id())
    );
}

#[test]
fn making_window_sticky_moves_before_cleaning_source_workspace() {
    let mut layout = Layout::default();
    Op::AddOutput(1).apply(&mut layout);
    layout
        .activate_sway_workspace(crate::command::WorkspaceTarget::Name("source".into()))
        .unwrap();
    Op::AddWindow {
        params: TestWindowParams {
            is_floating: true,
            ..TestWindowParams::new(0)
        },
    }
    .apply(&mut layout);
    let source = layout.window_workspace_id(&0).unwrap();
    layout
        .activate_sway_workspace(crate::command::WorkspaceTarget::Name("target".into()))
        .unwrap();
    layout.active_monitor().unwrap().workspace_switch = None;

    assert!(layout.set_window_sticky(&0, "enable"));

    assert!(layout.window_workspace_id(&0).is_some());
    assert!(layout.find_workspace_by_id(source).is_none());
}

/// A fullscreen view made floating stays fullscreen in sway and is still a sticky floater,
/// so `workspace 2` carries it (`sway/sway/input/seat.c:1209-1221`) and reaps the emptied
/// workspace. Oracle row: differential seed 30298.
#[test]
fn sticky_fullscreen_floating_window_follows_workspace_switch() {
    let mut layout = Layout::default();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddWindow {
        params: TestWindowParams::new(0),
    }
    .apply(&mut layout);
    let source = layout.window_workspace_id(&0).unwrap();
    layout.set_fullscreen(&0, true);
    assert!(layout.set_fullscreen_window_floating(&0, Some(true)));
    assert!(layout.set_window_sticky(&0, "enable"));

    layout
        .activate_sway_workspace(crate::command::WorkspaceTarget::Name("2".into()))
        .unwrap();
    layout.active_monitor().unwrap().workspace_switch = None;
    layout.active_monitor().unwrap().clean_up_workspaces();

    let target = layout.active_workspace().unwrap().id();
    assert_eq!(layout.window_workspace_id(&0), Some(target));
    assert!(layout.find_workspace_by_id(source).is_none());
    let workspace = layout.active_workspace().unwrap();
    assert!(workspace.is_floating_for_ipc(&0));
    assert!(workspace.is_window_sticky(&0));
    assert_eq!(workspace.fullscreen_window(), Some(&0));
    assert!(workspace.is_workspace_focused());
}

/// `output_evacuate` hands a workspace holding only sticky floaters to the surviving
/// output's active workspace (sway/sway/tree/output.c:188-203). Both kinds of floater go in
/// one carry, so this pins the result for a workspace holding a sticky group *and* a
/// standalone sticky tile: `StickyCarry` takes both off the source before handing either
/// over, where the open-coded version added the groups between the two takes.
#[test]
fn remove_output_carries_a_sticky_group_and_a_sticky_tile_together() {
    let mut layout = Layout::default();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(1).apply(&mut layout);
    for id in 1..=2 {
        Op::AddWindow {
            params: TestWindowParams::new(id),
        }
        .apply(&mut layout);
    }
    let source = layout.active_workspace().unwrap().id();
    let workspace = layout.active_workspace_mut().unwrap();
    workspace.tiling_mut().focus_root();
    let tiling_root = workspace.tiling().focus().unwrap();
    let (subtree, old_parent) = workspace.detach_tiling_subtree(tiling_root).unwrap();
    workspace.tiling_mut().finish_subtree_detach(old_parent);
    let (group, _) = workspace.floating_mut().add_tree(
        subtree,
        Rectangle::new((100., 120.).into(), (600., 450.).into()),
    );
    workspace.floating_mut().set_tree_sticky(group, true);
    // `workspace_is_empty` looks at each floater, so the group's own views carry the flag
    // too; without it the workspace counts as non-empty and is evacuated whole instead.
    for id in 1..=2 {
        assert!(workspace.floating_mut().set_window_sticky(&id, true));
    }
    Op::AddWindow {
        params: TestWindowParams {
            is_floating: true,
            ..TestWindowParams::new(3)
        },
    }
    .apply(&mut layout);
    assert!(layout.set_window_sticky(&3, "enable"));
    assert!(!layout.active_workspace().unwrap().has_non_sticky_windows());
    assert_eq!(
        floating_order(layout.active_workspace().unwrap()),
        [3, 1, 2]
    );

    Op::RemoveOutput(1).apply(&mut layout);

    assert!(layout.find_workspace_by_id(source).is_none());
    let target = layout.active_workspace().unwrap();
    let group = target.floating_tree_root_for_window(&1).unwrap();
    assert_eq!(target.floating_tree_root_for_window(&2), Some(group));
    assert!(target.floating_tree_root_for_window(&3).is_none());
    // The group is handed over first and each arrival goes on top, so the two kinds come
    // out stacked as they went in.
    assert_eq!(floating_order(target), [3, 1, 2]);
    for id in 1..=3 {
        assert!(target.is_window_sticky(&id));
        assert!(target.is_floating_for_ipc(&id));
        assert!(layout.has_window(&id));
    }
    // The focused sticky floater keeps the seat focus, which drags the active monitor with
    // it (sway/sway/input/seat.c:242-256).
    assert_eq!(target.active_window().map(|w| w.id()), Some(&3));
    assert_eq!(layout.active_output().unwrap().name(), "output2");
    layout.verify_invariants();
}

/// The workspace's floating roots top-first, with each group's views in tree order.
fn floating_order(workspace: &Workspace<TestWindow>) -> Vec<usize> {
    workspace
        .floating()
        .tiles()
        .map(|tile| *tile.window().id())
        .collect()
}
