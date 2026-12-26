//! hall: quick_switch, the navigator opened searching with the last pane highlighted.

use super::*;
use crate::protocol::{ClientShellPane, ClientShellTab};

fn two_workspace_snapshot(focused_pane_id: &str, revision: u64) -> ClientShellSnapshot {
    let mut snapshot = snapshot();
    snapshot.revision = revision;
    let mut bran = snapshot.workspaces[0].clone();
    bran.workspace_id = "ws_2".into();
    bran.active_tab_id = "tab_2".into();
    bran.number = 2;
    bran.label = "bran".into();
    snapshot.workspaces.push(bran);
    snapshot.tabs.push(ClientShellTab {
        tab_id: "tab_2".into(),
        workspace_id: "ws_2".into(),
        number: 1,
        label: "1".into(),
        custom_label: false,
        zoomed: false,
        focused: false,
        agent_status: crate::api::schema::AgentStatus::Idle,
    });
    snapshot.panes.push(ClientShellPane {
        pane_id: "pane_2".into(),
        workspace_id: "ws_2".into(),
        tab_id: "tab_2".into(),
        label: Some("bran-pane".into()),
        cwd: Some("/bran".into()),
        foreground_cwd: Some("/bran".into()),
        focused: false,
        right_click_passthrough: false,
    });
    let (workspace_id, tab_id) = if focused_pane_id == "pane_2" {
        ("ws_2", "tab_2")
    } else {
        ("ws_1", "tab_1")
    };
    snapshot.focused_workspace_id = Some(workspace_id.into());
    snapshot.focused_tab_id = Some(tab_id.into());
    snapshot.focused_pane_id = Some(focused_pane_id.into());
    for pane in &mut snapshot.panes {
        pane.focused = pane.pane_id == focused_pane_id;
    }
    snapshot
}

/// pane_1 is focused, having been focused from pane_2.
fn state_back_from_pane_2() -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_workspace_snapshot("pane_2", 1)));
    state.set_snapshot(Box::new(two_workspace_snapshot("pane_1", 2)));
    assert_eq!(state.previous_pane_id.as_deref(), Some("pane_2"));
    state
}

fn press_quick_switch(state: &mut ClientShellState) -> ClientShellInput {
    let prefix = state.handle_input_bytes(b"\x02");
    assert!(prefix.actions.is_empty());
    state.handle_input_bytes(b"a")
}

fn navigator_of(state: &ClientShellState) -> &ClientNavigatorOverlay {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::Navigator(navigator)) => navigator,
        other => panic!("expected the navigator, got {other:?}"),
    }
}

fn highlighted(state: &ClientShellState) -> ClientNavigatorTarget {
    let navigator = navigator_of(state);
    let rows =
        render::client_navigator_rows(&state.endpoints, &state.active_endpoint_id, navigator);
    super::super::aggregate_navigation::selected_navigator_target(&rows, navigator)
        .expect("a highlighted row")
}

fn pane(state: &ClientShellState, pane_id: &str) -> ClientNavigatorTarget {
    ClientNavigatorTarget::Pane {
        endpoint_id: state.active_endpoint_id.clone(),
        pane_id: pane_id.into(),
    }
}

fn focused_pane_requests(outcome: &ClientShellInput) -> Vec<String> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => match &request.method {
                crate::api::schema::Method::PaneFocus(target) => Some(target.pane_id.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn quick_switch_opens_the_navigator_searching() {
    let mut state = state_back_from_pane_2();
    let open = press_quick_switch(&mut state);
    assert!(open.repaint);
    assert!(open.actions.is_empty());
    let navigator = navigator_of(&state);
    assert!(navigator.search_focused);
    assert!(navigator.quick_switch);
    assert!(navigator.query.is_empty());

    // Typing filters at once, with no `/` first, and the highlight moves to the first match.
    state.handle_input_bytes(b"bran");
    let navigator = navigator_of(&state);
    assert_eq!(navigator.query, "bran");
    assert_eq!(navigator.selected, None);
    let rows =
        render::client_navigator_rows(&state.endpoints, &state.active_endpoint_id, navigator);
    assert!(rows.iter().all(|row| row.target != pane(&state, "pane_1")));
    assert_eq!(
        highlighted(&state),
        ClientNavigatorTarget::Workspace {
            endpoint_id: state.active_endpoint_id.clone(),
            workspace_id: "ws_2".into(),
        }
    );
}

#[test]
fn quick_switch_highlights_the_previously_focused_pane() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    assert_eq!(highlighted(&state), pane(&state, "pane_2"));
}

#[test]
fn quick_switch_without_a_previous_pane_highlights_the_focused_pane() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_workspace_snapshot("pane_1", 1)));
    assert_eq!(state.previous_pane_id, None);
    press_quick_switch(&mut state);
    assert_eq!(highlighted(&state), pane(&state, "pane_1"));
}

#[test]
fn quick_switch_with_the_previous_pane_gone_highlights_the_focused_pane() {
    let mut state = state_back_from_pane_2();
    let mut gone = two_workspace_snapshot("pane_1", 3);
    gone.panes.retain(|pane| pane.pane_id != "pane_2");
    state.set_snapshot(Box::new(gone));
    assert_eq!(state.previous_pane_id.as_deref(), Some("pane_2"));
    press_quick_switch(&mut state);
    assert_eq!(highlighted(&state), pane(&state, "pane_1"));
}

#[test]
fn quick_switch_again_opens_the_highlighted_pane() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    let again = press_quick_switch(&mut state);
    assert_eq!(focused_pane_requests(&again), vec!["pane_2".to_owned()]);
    assert!(state.overlay.is_none());

    // The focus moved to pane_2, so the next quick switch, twice, goes back to pane_1.
    state.set_snapshot(Box::new(two_workspace_snapshot("pane_2", 3)));
    press_quick_switch(&mut state);
    assert_eq!(highlighted(&state), pane(&state, "pane_1"));
    let back = press_quick_switch(&mut state);
    assert_eq!(focused_pane_requests(&back), vec!["pane_1".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn quick_switch_again_opens_the_row_a_search_highlighted() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"bran-pane");
    assert_eq!(navigator_of(&state).query, "bran-pane");
    // The match is the pane, not the workspace header kept above it.
    assert_eq!(highlighted(&state), pane(&state, "pane_2"));
    let again = press_quick_switch(&mut state);
    assert_eq!(focused_pane_requests(&again), vec!["pane_2".to_owned()]);
    assert!(state.overlay.is_none());
}

/// Workspace aldric holds tabs aldric (focused) and warden-of-aldric; workspace bran.
fn aldric_state() -> ClientShellState {
    let mut snapshot = two_workspace_snapshot("pane_1", 1);
    snapshot.workspaces[0].label = "aldric".into();
    snapshot.tabs[0].label = "aldric".into();
    snapshot.tabs.push(ClientShellTab {
        tab_id: "tab_3".into(),
        workspace_id: "ws_1".into(),
        number: 2,
        label: "warden-of-aldric".into(),
        custom_label: true,
        zoomed: false,
        focused: false,
        agent_status: crate::api::schema::AgentStatus::Idle,
    });
    snapshot.panes.push(ClientShellPane {
        pane_id: "pane_3".into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_3".into(),
        label: None,
        cwd: Some("/repo".into()),
        foreground_cwd: Some("/repo".into()),
        focused: false,
        right_click_passthrough: false,
    });
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot));
    state
}

fn tab(state: &ClientShellState, tab_id: &str) -> ClientNavigatorTarget {
    ClientNavigatorTarget::Tab {
        endpoint_id: state.active_endpoint_id.clone(),
        tab_id: tab_id.into(),
    }
}

fn focused_tab_requests(outcome: &ClientShellInput) -> Vec<String> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => match &request.method {
                crate::api::schema::Method::TabFocus(target) => Some(target.tab_id.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn quick_switch_search_enter_opens_the_hand_typed() {
    let mut state = aldric_state();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"of-ald");
    assert_eq!(highlighted(&state), tab(&state, "tab_3"));
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_tab_requests(&enter), vec!["tab_3".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn goto_search_enter_opens_the_hand_typed() {
    let mut state = aldric_state();
    state.handle_input_bytes(b"\x02");
    state.handle_input_bytes(b"g");
    assert!(!navigator_of(&state).quick_switch);
    state.handle_input_bytes(b"/");
    state.handle_input_bytes(b"of-ald");
    assert_eq!(highlighted(&state), tab(&state, "tab_3"));
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_tab_requests(&enter), vec!["tab_3".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn quick_switch_search_for_a_reeve_opens_its_workspace() {
    let mut state = aldric_state();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"aldric");
    assert_eq!(
        highlighted(&state),
        ClientNavigatorTarget::Workspace {
            endpoint_id: state.active_endpoint_id.clone(),
            workspace_id: "ws_1".into(),
        }
    );
}

#[test]
fn quick_switch_enter_opens_the_highlighted_pane() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_pane_requests(&enter), vec!["pane_2".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn quick_switch_esc_closes_and_changes_nothing() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"bra");
    let esc = state.handle_input_bytes(b"\x1b");
    assert!(esc.actions.is_empty());
    assert!(state.overlay.is_none());
    assert_eq!(state.mode, ClientShellMode::Terminal);
    assert_eq!(state.previous_pane_id.as_deref(), Some("pane_2"));
}

#[test]
fn quick_switch_prefix_then_another_key_is_a_navigator_key() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"\x02");
    assert!(navigator_of(&state).prefix_pending);
    let other = state.handle_input_bytes(b"x");
    assert!(other.actions.is_empty());
    let navigator = navigator_of(&state);
    assert_eq!(navigator.query, "x");
    assert!(!navigator.prefix_pending);
}

#[test]
fn goto_prefix_then_a_filter_key_applies_the_filter() {
    let mut state = state_back_from_pane_2();
    state.handle_input_bytes(b"\x02");
    state.handle_input_bytes(b"g");
    state.handle_input_bytes(b"\x02");
    state.handle_input_bytes(b"w");
    let navigator = navigator_of(&state);
    assert_eq!(navigator.filter, Some(ClientNavigatorFilter::Working));
    assert!(!navigator.prefix_pending);
}

fn state_with_keys(keys: &str) -> ClientShellState {
    let config = toml::from_str::<Config>(keys).expect("configured keybinds");
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(two_workspace_snapshot("pane_2", 1)));
    state.set_snapshot(Box::new(two_workspace_snapshot("pane_1", 2)));
    state
}

#[test]
fn quick_switch_without_a_prefix_binding_leaves_the_prefix_alone() {
    let mut state = state_with_keys(
        r#"
[keys]
quick_switch = "ctrl+g"
"#,
    );
    state.handle_input_bytes(&[0x07]);
    assert!(navigator_of(&state).quick_switch);
    state.handle_input_bytes(b"\x02");
    assert!(!navigator_of(&state).prefix_pending);
    state.handle_input_bytes(b"a");
    assert_eq!(navigator_of(&state).query, "a");
}

#[test]
fn quick_switch_with_a_custom_prefix_takes_its_key_again() {
    let mut state = state_with_keys(
        r#"
[keys]
prefix = "ctrl+a"
"#,
    );
    state.handle_input_bytes(&[0x01]);
    state.handle_input_bytes(b"a");
    assert!(navigator_of(&state).quick_switch);
    state.handle_input_bytes(&[0x01]);
    let again = state.handle_input_bytes(b"a");
    assert_eq!(focused_pane_requests(&again), vec!["pane_2".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn quick_switch_with_a_navigator_key_prefix_keeps_that_key() {
    let mut state = state_with_keys(
        r#"
[keys]
prefix = "ctrl+p"
"#,
    );
    state.handle_input_bytes(&[0x10]);
    state.handle_input_bytes(b"a");
    assert!(navigator_of(&state).quick_switch);
    let start = highlighted(&state);
    assert_eq!(start, pane(&state, "pane_2"));
    // ctrl+p moves the highlight up, as in any navigator search, and waits for nothing.
    state.handle_input_bytes(&[0x10]);
    let navigator = navigator_of(&state);
    assert!(!navigator.prefix_pending);
    assert!(navigator.query.is_empty());
    assert_ne!(highlighted(&state), start);
    state.handle_input_bytes(b"a");
    assert_eq!(navigator_of(&state).query, "a");
}

#[test]
fn goto_navigator_esc_still_leaves_the_search_first() {
    let mut state = state_back_from_pane_2();
    let mut open = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::OpenNavigator),
        &mut open,
    );
    state.handle_input_bytes(b"/");
    assert!(navigator_of(&state).search_focused);
    assert!(!navigator_of(&state).quick_switch);
    state.handle_input_bytes(b"\x1b");
    assert!(!navigator_of(&state).search_focused);
    state.handle_input_bytes(b"\x1b");
    assert!(state.overlay.is_none());
}
