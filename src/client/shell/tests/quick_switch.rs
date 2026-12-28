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

fn focused_workspace_requests(outcome: &ClientShellInput) -> Vec<String> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => match &request.method {
                crate::api::schema::Method::WorkspaceFocus(target) => {
                    Some(target.workspace_id.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The reeve tree's test layout (reeves ansel and bertil, plain workspace scratch) with the
/// focus on `pane_id`, in workspace `workspace_id`, tab `tab_id`.
fn focus_hall_dev(
    state: &mut ClientShellState,
    workspace_id: &str,
    tab_id: &str,
    pane_id: &str,
    revision: u64,
) {
    let mut snapshot = super::reeve_tree::hall_dev_snapshot();
    snapshot.revision = revision;
    snapshot.focused_workspace_id = Some(workspace_id.into());
    snapshot.focused_tab_id = Some(tab_id.into());
    snapshot.focused_pane_id = Some(pane_id.into());
    for workspace in &mut snapshot.workspaces {
        workspace.focused = workspace.workspace_id == workspace_id;
        if workspace.focused {
            workspace.active_tab_id = tab_id.into();
        }
    }
    for tab in &mut snapshot.tabs {
        tab.focused = tab.tab_id == tab_id;
    }
    for pane in &mut snapshot.panes {
        pane.focused = pane.pane_id == pane_id;
    }
    state.set_snapshot(Box::new(snapshot));
}

/// The reeve ansel's hand ansel-fix had the focus, then the reeve bertil's pane took it, so
/// ansel's workspace was last showing the hand's tab.
fn state_from_ansel_s_hand_to_bertil() -> ClientShellState {
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    focus_hall_dev(&mut state, "ws_a", "ws_a_t1", "p_a1", 2);
    focus_hall_dev(&mut state, "ws_b", "ws_b_t0", "p_b0", 3);
    state
}

#[test]
fn quick_switch_search_enter_on_a_reeve_shows_the_reeve_s_own_pane() {
    let mut state = state_from_ansel_s_hand_to_bertil();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"ansel");
    assert_eq!(
        highlighted(&state),
        ClientNavigatorTarget::Workspace {
            endpoint_id: state.active_endpoint_id.clone(),
            workspace_id: "ws_a".into(),
        }
    );
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_pane_requests(&enter), vec!["p_a0".to_owned()]);
    assert!(focused_workspace_requests(&enter).is_empty());
    assert!(state.overlay.is_none());
}

#[test]
fn quick_switch_again_on_a_reeve_shows_the_reeve_s_own_pane() {
    let mut state = state_from_ansel_s_hand_to_bertil();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"ansel");
    let again = press_quick_switch(&mut state);
    assert_eq!(focused_pane_requests(&again), vec!["p_a0".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn goto_search_enter_on_a_reeve_shows_the_reeve_s_own_pane() {
    let mut state = state_from_ansel_s_hand_to_bertil();
    state.handle_input_bytes(b"\x02");
    state.handle_input_bytes(b"g");
    state.handle_input_bytes(b"/");
    state.handle_input_bytes(b"ansel");
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_pane_requests(&enter), vec!["p_a0".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn search_enter_on_a_workspace_with_no_reeve_focuses_the_workspace() {
    let mut state = state_from_ansel_s_hand_to_bertil();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"scratch");
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_workspace_requests(&enter), vec!["ws_p".to_owned()]);
    assert!(focused_pane_requests(&enter).is_empty());
}

#[test]
fn quick_switch_search_emptied_by_backspace_highlights_the_previous_pane_again() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"x");
    assert_eq!(navigator_of(&state).selected, None);
    state.handle_input_bytes(b"\x7f");
    assert!(navigator_of(&state).query.is_empty());
    assert_eq!(highlighted(&state), pane(&state, "pane_2"));
    let again = press_quick_switch(&mut state);
    assert_eq!(focused_pane_requests(&again), vec!["pane_2".to_owned()]);
}

#[test]
fn quick_switch_search_emptied_by_ctrl_u_highlights_the_previous_pane_again() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"bra");
    state.handle_input_bytes(&[0x15]);
    assert!(navigator_of(&state).query.is_empty());
    assert_eq!(highlighted(&state), pane(&state, "pane_2"));
    let enter = state.handle_input_bytes(b"\r");
    assert_eq!(focused_pane_requests(&enter), vec!["pane_2".to_owned()]);
}

#[test]
fn quick_switch_search_left_non_empty_keeps_the_first_match() {
    let mut state = state_back_from_pane_2();
    press_quick_switch(&mut state);
    state.handle_input_bytes(b"branx");
    state.handle_input_bytes(b"\x7f");
    assert_eq!(navigator_of(&state).query, "bran");
    assert_eq!(navigator_of(&state).selected, None);
    assert_eq!(
        highlighted(&state),
        ClientNavigatorTarget::Workspace {
            endpoint_id: state.active_endpoint_id.clone(),
            workspace_id: "ws_2".into(),
        }
    );
}

#[test]
fn quick_switch_with_an_unmodified_prefix_the_navigator_ignores_takes_its_key_again() {
    let mut state = state_with_keys(
        r#"
[keys]
prefix = "f12"
"#,
    );
    state.handle_input_bytes(b"\x1b[24~");
    state.handle_input_bytes(b"a");
    assert!(navigator_of(&state).quick_switch);
    state.handle_input_bytes(b"\x1b[24~");
    assert!(navigator_of(&state).prefix_pending);
    let again = state.handle_input_bytes(b"a");
    assert_eq!(focused_pane_requests(&again), vec!["pane_2".to_owned()]);
    assert!(state.overlay.is_none());
}

// hall: the direct keys, cmd+shift+a and ctrl+shift+a, as the terminal sends them in the
// kitty keyboard mode hall pushes (disambiguate, event types, alternate keys), decoded by
// the same raw input parser the client reads stdin with.
const CTRL_SHIFT_A: &[&[u8]] = &[
    b"\x1b[97;6u",    // ctrl+shift+a, no alternate key
    b"\x1b[97:65;6u", // with the shifted alternate, as Ghostty and kitty send it
    b"\x1b[65;6u",    // the shifted letter as the key itself
    b"\x1b[97;6:1u",  // with an explicit press event type
    b"\x1b[27;6;97~", // xterm modifyOtherKeys
];
const CMD_SHIFT_A: &[&[u8]] = &[
    b"\x1b[97;10u",
    b"\x1b[97:65;10u",
    b"\x1b[65;10u",
    b"\x1b[97;10:1u",
];

fn pane_key_requests(outcome: &ClientShellInput) -> usize {
    outcome
        .requests
        .iter()
        .filter(|request| matches!(request, ClientMessage::ClientShellPaneInput { .. }))
        .count()
}

#[test]
fn ctrl_shift_a_and_cmd_shift_a_open_the_quick_switch_before_the_pane() {
    for bytes in CTRL_SHIFT_A.iter().chain(CMD_SHIFT_A) {
        let mut state = state_back_from_pane_2();
        let open = state.handle_input_bytes(bytes);
        assert_eq!(pane_key_requests(&open), 0, "{bytes:?} reached the pane");
        assert!(open.actions.is_empty(), "{bytes:?}");
        let navigator = navigator_of(&state);
        assert!(navigator.quick_switch, "{bytes:?}");
        assert!(navigator.search_focused, "{bytes:?}");
        assert_eq!(highlighted(&state), pane(&state, "pane_2"), "{bytes:?}");
    }
}

#[test]
fn ctrl_shift_a_and_cmd_shift_a_again_open_the_highlighted_pane() {
    for bytes in CTRL_SHIFT_A.iter().chain(CMD_SHIFT_A) {
        let mut state = state_back_from_pane_2();
        state.handle_input_bytes(bytes);
        assert!(navigator_of(&state).quick_switch, "{bytes:?}");
        let again = state.handle_input_bytes(bytes);
        assert_eq!(
            focused_pane_requests(&again),
            vec!["pane_2".to_owned()],
            "{bytes:?}"
        );
        assert_eq!(pane_key_requests(&again), 0, "{bytes:?}");
        assert!(state.overlay.is_none(), "{bytes:?}");

        // Focus moved to pane_2; the key twice more goes back to pane_1.
        state.set_snapshot(Box::new(two_workspace_snapshot("pane_2", 3)));
        state.handle_input_bytes(bytes);
        assert_eq!(highlighted(&state), pane(&state, "pane_1"), "{bytes:?}");
        let back = state.handle_input_bytes(bytes);
        assert_eq!(
            focused_pane_requests(&back),
            vec!["pane_1".to_owned()],
            "{bytes:?}"
        );
    }
}

#[test]
fn ctrl_shift_a_after_a_search_opens_the_row_it_highlighted() {
    let mut state = state_back_from_pane_2();
    state.handle_input_bytes(b"\x1b[97:65;6u");
    state.handle_input_bytes(b"bran-pane");
    assert_eq!(navigator_of(&state).query, "bran-pane");
    let again = state.handle_input_bytes(b"\x1b[97:65;6u");
    assert_eq!(focused_pane_requests(&again), vec!["pane_2".to_owned()]);
    assert!(state.overlay.is_none());
}

#[test]
fn ctrl_shift_a_release_and_repeat_do_not_switch_again() {
    let mut state = state_back_from_pane_2();
    state.handle_input_bytes(b"\x1b[97:65;6u");
    // Holding the key: the terminal sends repeat events (`:2`) until the release (`:3`).
    for _ in 0..3 {
        let repeat = state.handle_input_bytes(b"\x1b[97:65;6:2u");
        assert!(repeat.actions.is_empty());
        assert_eq!(pane_key_requests(&repeat), 0);
        assert!(focused_pane_requests(&repeat).is_empty());
        assert!(navigator_of(&state).quick_switch);
        assert_eq!(highlighted(&state), pane(&state, "pane_2"));
    }
    let release = state.handle_input_bytes(b"\x1b[97:65;6:3u");
    assert!(release.actions.is_empty());
    assert_eq!(pane_key_requests(&release), 0);
    assert!(navigator_of(&state).quick_switch);
    assert_eq!(highlighted(&state), pane(&state, "pane_2"));
}

#[test]
fn plain_ctrl_a_still_goes_to_the_pane() {
    // Legacy ctrl+a, the only form a terminal without the enhanced key mode sends for
    // ctrl+a or ctrl+shift+a, and its kitty form.
    for bytes in [&b"\x01"[..], b"\x1b[97;5u"] {
        let mut state = state_back_from_pane_2();
        let typed = state.handle_input_bytes(bytes);
        assert_eq!(pane_key_requests(&typed), 1, "{bytes:?}");
        assert!(state.overlay.is_none(), "{bytes:?}");
        assert_eq!(state.mode, ClientShellMode::Terminal, "{bytes:?}");
    }
}

#[test]
fn ctrl_shift_a_opens_the_quick_switch_from_the_reeve_tree() {
    let mut state = state_back_from_pane_2();
    state.handle_input_bytes(b"\x02");
    state.handle_input_bytes(b"w");
    assert_eq!(state.mode, ClientShellMode::Navigate);
    let open = state.handle_input_bytes(b"\x1b[97:65;10u");
    assert_eq!(pane_key_requests(&open), 0);
    assert_eq!(state.mode, ClientShellMode::Terminal);
    assert!(navigator_of(&state).quick_switch);
    assert_eq!(highlighted(&state), pane(&state, "pane_2"));
}

#[test]
fn a_user_binding_on_ctrl_shift_a_keeps_it_and_quick_switch_keeps_its_other_keys() {
    let state = state_with_keys(
        r#"
[keys]
new_tab = "ctrl+shift+a"
"#,
    );
    let keybinds = &state.config.keybinds.keybinds;
    let ctrl_shift_a = (
        KeyCode::Char('a'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    let quick_switch: Vec<_> = keybinds
        .quick_switch
        .bindings
        .iter()
        .map(|binding| binding.trigger.combo())
        .collect();
    assert_eq!(quick_switch.len(), 2);
    assert!(!quick_switch.contains(&ctrl_shift_a));
    let new_tab = &keybinds.new_tab.bindings[0].trigger;
    assert!(new_tab.is_direct());
    assert_eq!(new_tab.combo(), ctrl_shift_a);
}

/// The help's labels that do not sit whole on one row beside their key, at `cols` wide.
fn help_labels_wrapped(config_toml: &str, cols: u16) -> Vec<String> {
    let config = toml::from_str::<Config>(config_toml).expect("config");
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut rows = Vec::new();
    for scroll in 0..200 {
        state.overlay = Some(ClientShellOverlay::Help(ClientHelpOverlay {
            query: String::new(),
            search_focused: false,
            scroll,
        }));
        let frame = state.compose(cols, 45).expect("help overlay");
        rows.extend(frame.cells.chunks(frame.width as usize).map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        }));
    }
    let keybinds = &state.config.keybinds;
    crate::input::keybind_help_groups(&keybinds.keybinds, keybinds.prefix)
        .into_iter()
        .flat_map(|(_, entries)| entries)
        .filter(|(key, label)| {
            !rows
                .iter()
                .any(|row| row.contains(&format!(" {key} ")) && row.contains(&**label))
        })
        .map(|(_, label)| label.into_owned())
        .collect()
}

#[test]
fn the_direct_keys_keep_quick_switch_whole_and_wrap_two_more_help_rows_at_60_columns() {
    // The key column is as wide as the widest key (to its cap), so the joined default keys
    // (`prefix+a / cmd|ctrl+shift+a`, 27 columns) make it wider than the single `prefix+a` does.
    // At 60 columns the quick switch row stays whole either way; the wider column also wraps
    // the changes row and the previous tab, any workspace row. The exact sets are pinned so any
    // further widening shows up.
    assert_eq!(
        help_labels_wrapped("", 60),
        [
            "changes panel (git diffs)",
            "search paths and changed lines",
            "previous tab, any workspace"
        ]
    );
    assert_eq!(
        help_labels_wrapped("[keys]\nquick_switch = \"prefix+a\"\n", 60),
        ["search paths and changed lines"]
    );
    assert!(help_labels_wrapped("", 160).is_empty());
}
