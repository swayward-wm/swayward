use swayward_ipc::{NodeBorder, NodeLayout, NodeType, Rect};

use super::*;

fn make_ipc_window(
    mapped: &Mapped,
    workspace_id: Option<WorkspaceId>,
    layout: WindowLayout,
) -> swayward_ipc::Window {
    let title = mapped.formatted_title();
    with_toplevel_role(mapped.toplevel(), |role| swayward_ipc::Window {
        id: mapped.id().get(),
        title: Some(title),
        app_id: role.app_id.clone(),
        pid: mapped.credentials().map(|c| c.pid),
        workspace_id: workspace_id.map(|id| id.get()),
        is_focused: mapped.is_focused(),
        is_floating: mapped.is_floating(),
        is_urgent: mapped.is_urgent(),
        layout,
        focus_timestamp: mapped.get_focus_timestamp().map(Timestamp::from),
    })
}

/// A node's `scratchpad_state`: `fresh` in the scratchpad, `none` outside it.
fn scratchpad_state(node: &swayward_ipc::Node) -> Option<&str> {
    node.scratchpad_state.as_deref()
}

/// The map-time snapshot sway emits as `new`, before it arranges the view,
/// applies borders or learns its title (`sway/sway/tree/view.c:903,1146`).
/// Our diff first sees the already-settled window, so those fields are put
/// back the way the map left them.
fn mapped_container(node: &swayward_ipc::Node, hidden_before_focus: bool) -> swayward_ipc::Node {
    let mut container = node.clone();
    container.border = NodeBorder::None;
    container.current_border_width = 0;
    container.focused = false;
    if hidden_before_focus {
        set_visible(&mut container, false);
    }
    container.name = None;
    container.percent = Some(0.);
    container.deco_rect = Rect::default();
    container.rect = Rect::default();
    container.window_rect = Rect::default();
    container
}

/// The snapshot sway's `close` carries. Its user idle inhibitor listens on
/// the view's unmap signal, which fires before close is emitted
/// (`sway/sway/desktop/idle_inhibit_v1.c:71`; `sway/sway/tree/view.c:973`),
/// so close reports none.
fn closed_container(node: &swayward_ipc::Node) -> swayward_ipc::Node {
    let mut container = node.clone();
    if let swayward_ipc::NodeProperties::View(view) = &mut container.properties {
        view.foreign_toplevel_identifier = None;
        view.idle_inhibitors.user = "none".into();
        if view.idle_inhibitors.application == "none" {
            view.inhibit_idle = false;
        }
    }
    container
}

impl State {
    pub(super) fn ipc_refresh_windows(&self, previous: Option<&TreeIndex>, current: &TreeIndex) {
        let Some(server) = &self.swayward.ipc_server else {
            return;
        };

        let _span = tracy_client::span!("State::ipc_refresh_windows");

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.windows;

        let mut events = Vec::new();
        let mut restored_focus_events = Vec::new();
        let layout = &self.swayward.layout;
        let focused_window_closed = state.windows.values().any(|window| {
            window.is_focused
                && current
                    .node(crate::ipc::tree::window_id_from_raw(window.id))
                    .is_none()
        });

        let mut batch_change_layouts: Vec<(u64, WindowLayout)> = Vec::new();

        // Check for window changes.
        let mut seen = HashSet::new();
        let mut focused_id = None;
        layout.with_windows(|mapped, _, ws_id, window_layout| {
            let id = mapped.id().get();
            seen.insert(id);

            let node_id = crate::ipc::tree::window_id(mapped.id());
            let current_node = current.node(node_id);
            let is_focused = mapped.is_focused();
            if is_focused {
                focused_id = Some(id);
            }

            let previous_node = previous.and_then(|tree| tree.node(node_id));
            let Some(ipc_win) = state.windows.get(&id) else {
                if let Some(node) = current_node {
                    let hidden_before_focus = current.parent(node_id).is_some_and(|parent| {
                        matches!(parent.layout, NodeLayout::Tabbed | NodeLayout::Stacked)
                            && parent.nodes.len() > 1
                    });
                    let mut container = mapped_container(node, hidden_before_focus);
                    events.push(Event::SwayWindowChanged {
                        change: "new".into(),
                        container: container_value(&container),
                    });
                    let title = with_toplevel_role(mapped.toplevel(), |role| role.title.clone());
                    if let Some(title) = title {
                        container.name = Some(title);
                        events.push(Event::SwayWindowChanged {
                            change: "title".into(),
                            container: container_value(&container),
                        });
                    }
                }
                let window = make_ipc_window(mapped, ws_id, window_layout);
                events.push(Event::WindowOpenedOrChanged {
                    window: window.clone(),
                });
                if window.is_focused {
                    if let Some(node) = current_node {
                        // Focus is delivered before sway commits the configured
                        // default border (`sway/sway/input/seat.c:1197`, after
                        // `view_map` emitted the map-time events).
                        let mut container = node.clone();
                        container.border = NodeBorder::None;
                        container.current_border_width = 0;
                        events.push(Event::SwayWindowChanged {
                            change: "focus".into(),
                            container: container_value(&container),
                        });
                    }
                    events.push(Event::WindowFocusChanged { id: Some(id) });
                }
                return;
            };

            let workspace_id = ws_id.map(|id| id.get());
            let moved = ipc_win.workspace_id != workspace_id;
            let shown_from_scratchpad =
                moved && previous_node.is_some_and(|node| scratchpad_state(node) == Some("fresh"));
            // root_scratchpad_remove_container emits `move` (sway/sway/tree/root.c:150-154).
            let left_scratchpad = previous_node
                .zip(current_node)
                .is_some_and(|(old, current)| {
                    scratchpad_state(old) == Some("fresh")
                        && scratchpad_state(current) == Some("none")
                });
            let floating_changed = ipc_win.is_floating != mapped.is_floating();
            let sway_floating_changed = previous_node
                .zip(current_node)
                .is_some_and(|(old, current)| old.node_type != current.node_type);
            let title_changed = ipc_win.title.as_deref() != Some(&mapped.formatted_title());
            let fullscreen_changed = previous_node
                .zip(current_node)
                .is_some_and(|(old, current)| old.fullscreen_mode != current.fullscreen_mode);
            let marks_changed = previous_node
                .zip(current_node)
                .is_some_and(|(old, current)| old.marks != current.marks);

            if let Some(node) = current_node {
                for change in [
                    (moved || left_scratchpad).then_some("move"),
                    sway_floating_changed.then_some("floating"),
                    title_changed.then_some("title"),
                    fullscreen_changed.then_some("fullscreen_mode"),
                    marks_changed.then_some("mark"),
                ]
                .into_iter()
                .flatten()
                {
                    let mut container = node.clone();
                    if change == "floating" {
                        container.floating = Some(
                            if container.node_type == NodeType::FloatingCon {
                                "user_on"
                            } else {
                                "user_off"
                            }
                            .into(),
                        );
                    }
                    events.push(Event::SwayWindowChanged {
                        change: change.into(),
                        container: container_value(&container),
                    });
                }
            }
            if moved || floating_changed || title_changed {
                events.push(Event::WindowOpenedOrChanged {
                    window: make_ipc_window(mapped, ws_id, window_layout.clone()),
                });
            }
            if shown_from_scratchpad {
                if let Some(node) = current_node {
                    events.push(Event::SwayWindowChanged {
                        change: "focus".into(),
                        container: container_value(node),
                    });
                }
            }

            if ipc_win.layout != window_layout {
                batch_change_layouts.push((id, window_layout));
            }

            if mapped.is_focused() && !ipc_win.is_focused {
                let node = if focused_window_closed {
                    previous.and_then(|tree| tree.node(node_id))
                } else {
                    current_node
                };
                // Showing the scratchpad already reported this focus above.
                if let Some(node) = node.filter(|_| !shown_from_scratchpad) {
                    let mut container = node.clone();
                    container.focused = true;
                    let focus = Event::SwayWindowChanged {
                        change: "focus".into(),
                        container: container_value(&container),
                    };
                    if focused_window_closed {
                        restored_focus_events.push(focus);
                    } else {
                        events.push(focus);
                    }
                }
                let focus = Event::WindowFocusChanged { id: Some(id) };
                if focused_window_closed {
                    restored_focus_events.push(focus);
                } else {
                    events.push(focus);
                }
            }

            let focus_timestamp = mapped.get_focus_timestamp().map(Timestamp::from);
            if focus_timestamp != ipc_win.focus_timestamp {
                events.push(Event::WindowFocusTimestampChanged {
                    id,
                    focus_timestamp,
                });
            }

            let urgent = mapped.is_urgent();
            if urgent != ipc_win.is_urgent {
                if let Some(node) = current_node {
                    events.push(Event::SwayWindowChanged {
                        change: "urgent".into(),
                        container: container_value(node),
                    });
                }
                events.push(Event::WindowUrgencyChanged { id, urgent })
            }
        });

        // Legacy-protocol bookkeeping only: no sway client receives
        // WindowLayoutsChanged (see transport::reaches_sway_clients).
        if !batch_change_layouts.is_empty() {
            events.push(Event::WindowLayoutsChanged {
                changes: batch_change_layouts,
            });
        }

        // Check for closed windows.
        let mut ipc_focused_id = None;
        for (id, ipc_win) in &state.windows {
            let node_id = crate::ipc::tree::window_id_from_raw(*id);
            if !seen.contains(id) && current.node(node_id).is_none() {
                if let Some(node) = previous.and_then(|tree| tree.node(node_id)) {
                    events.push(Event::SwayWindowChanged {
                        change: "close".into(),
                        container: container_value(&closed_container(node)),
                    });
                }
                events.push(Event::WindowClosed { id: *id });
            }

            if ipc_win.is_focused {
                ipc_focused_id = Some(id);
            }
        }

        // Sway emits close from container_begin_destroy before seat focus is
        // restored (`sway/sway/tree/container.c:477`; `sway/sway/input/seat.c:234-325`).
        events.append(&mut restored_focus_events);

        // Extra check for focus becoming None, since the checks above only work for focus becoming
        // a different window.
        // Session lock temporarily moves keyboard focus away from the layout,
        // but sway's container focus does not change. Keep the IPC baseline
        // intact so restoring keyboard focus on unlock does not look like a
        // new window focus transition.
        if focused_id.is_none() && ipc_focused_id.is_some() && !self.swayward.is_locked() {
            events.push(Event::WindowFocusChanged { id: None });
        }

        for event in events {
            state.apply(event.clone());
            server.send_event(event);
        }
    }
}
