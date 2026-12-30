use super::{collect_candidates, Candidate, CommandTarget};
use crate::layout::tiling_tree::{IpcNode, Layout, NodeId};
use crate::tests::fixture::Fixture;

fn map(f: &mut Fixture, app_id: &str) {
    let client = f.state.clients[0].id;
    let window = f.client(client).create_window();
    window.xdg_toplevel.set_app_id(app_id.into());
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(32, 32);
    window.ack_last_and_commit();
    f.double_roundtrip(client);
}

fn command(f: &mut Fixture, command: &str) {
    let outcome = crate::command::execute(f.niri_state(), command);
    assert!(outcome.iter().all(|o| o.success), "{command}: {outcome:?}");
}

/// Check the exact sequence before criteria filtering/deduplication can hide
/// a misplaced split or an incorrectly classified view.
#[test]
fn criteria_candidates_keep_preorder_and_floating_flags() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    f.add_client();

    map(&mut f, "hidden-single-a");
    command(&mut f, "move scratchpad");
    map(&mut f, "hidden-group-one-a");
    map(&mut f, "hidden-group-one-b");
    command(&mut f, "focus parent; move scratchpad");
    map(&mut f, "hidden-single-b");
    command(&mut f, "move scratchpad");
    map(&mut f, "hidden-group-two-a");
    map(&mut f, "hidden-group-two-b");
    command(&mut f, "focus parent; layout stacking; move scratchpad");

    map(&mut f, "floating-group-a");
    map(&mut f, "floating-group-b");
    command(&mut f, "focus parent; layout tabbed; floating enable");
    map(&mut f, "floating-single");
    command(&mut f, "floating enable");
    map(&mut f, "tiled-a");
    map(&mut f, "tiled-b");
    command(&mut f, "splitv");
    map(&mut f, "tiled-c");

    let state = f.niri_state();
    let layout = &state.swayward.layout;
    let workspace = layout.active_workspace().unwrap();
    fn split<I>(node: &IpcNode<I>, expected: Layout) -> (NodeId, &[IpcNode<I>]) {
        let IpcNode::Split {
            id,
            layout,
            children,
            ..
        } = node
        else {
            panic!("expected a {expected:?} split");
        };
        assert_eq!(*layout, expected);
        (*id, children)
    }
    let tiling = workspace.ipc_tiling_tree();
    let (horizontal, children) = split(&tiling, Layout::SplitH);
    let (vertical, _) = split(&children[1], Layout::SplitV);
    let [(_, floating, _)]: [_; 1] = workspace
        .ipc_floating_trees()
        .collect::<Vec<_>>()
        .try_into()
        .ok()
        .unwrap();
    let (tabbed, _) = split(&floating, Layout::Tabbed);
    let [hidden_one, hidden_two]: [_; 2] = layout
        .scratchpad_trees()
        .collect::<Vec<_>>()
        .try_into()
        .ok()
        .unwrap();
    let (hidden_horizontal, _) = split(&hidden_one.0, Layout::SplitH);
    let (hidden_stacked, _) = split(&hidden_two.0, Layout::Stacked);

    #[derive(Debug, PartialEq, Eq)]
    enum Entry<'a> {
        Split(NodeId),
        HiddenSplit(NodeId),
        View(&'a str, bool),
    }
    use Entry::*;
    let candidates = collect_candidates(state);
    let actual = candidates
        .iter()
        .filter_map(|candidate| match candidate {
            Candidate::Container(CommandTarget::Container(ws, _), node) => {
                // Empty placeholder workspaces also have an IPC tree root.
                (*ws == workspace.id()).then_some(Split(*node))
            }
            Candidate::Container(CommandTarget::Window(_), node) => Some(HiddenSplit(*node)),
            Candidate::Window(view) => Some(View(view.app_id.as_deref().unwrap(), view.floating)),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            Split(horizontal),
            View("tiled-a", false),
            Split(vertical),
            View("tiled-b", false),
            View("tiled-c", false),
            Split(tabbed),
            View("floating-group-a", false),
            View("floating-group-b", false),
            View("floating-single", true),
            HiddenSplit(hidden_horizontal),
            View("hidden-group-one-a", false),
            View("hidden-group-one-b", false),
            HiddenSplit(hidden_stacked),
            View("hidden-group-two-a", false),
            View("hidden-group-two-b", false),
            View("hidden-single-a", true),
            View("hidden-single-b", true),
        ]
    );
}
