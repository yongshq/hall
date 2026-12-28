//! hall: `prefix+)` and `prefix+(`, the next and previous tab across workspaces in the
//! sidebar's order.

use super::reeve_tree::{hall_dev_snapshot, listing, reeve_state};
use super::*;

const PREFIX: &[u8] = b"\x02";
// After the prefix, as a terminal sends them: the legacy character, and the kitty keyboard
// protocol hall pushes (the number key with shift, and its shifted codepoint).
const NEXT: &[&[u8]] = &[
    b")",
    b"\x1b[48:41;2u", // shift+0, shifted `)`
];
const PREVIOUS: &[&[u8]] = &[
    b"(",
    b"\x1b[57:40;2u", // shift+9, shifted `(`
];
const CTRL_TAB: &[u8] = b"\x1b[9;5u";
const CTRL_SHIFT_TAB: &[u8] = b"\x1b[9;6u";

/// The prefix, then `key`: the outcome of `key`.
fn press(state: &mut ClientShellState, key: &[u8]) -> ClientShellInput {
    let prefix = state.handle_input_bytes(PREFIX);
    assert_eq!(pane_keys(&prefix), 0);
    assert_eq!(state.mode, ClientShellMode::Prefix);
    state.handle_input_bytes(key)
}

fn tab_focuses(outcome: &ClientShellInput) -> Vec<String> {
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

fn pane_keys(outcome: &ClientShellInput) -> usize {
    outcome
        .requests
        .iter()
        .filter(|request| matches!(request, ClientMessage::ClientShellPaneInput { .. }))
        .count()
}

/// Puts the focus on `tab_id` of `snapshot`, on the tab's first pane.
fn focus(mut snapshot: ClientShellSnapshot, tab_id: &str, revision: u64) -> ClientShellSnapshot {
    let tab = snapshot
        .tabs
        .iter()
        .find(|tab| tab.tab_id == tab_id)
        .expect("tab")
        .clone();
    let pane_id = snapshot
        .panes
        .iter()
        .find(|pane| pane.tab_id == tab_id)
        .map(|pane| pane.pane_id.clone());
    snapshot.revision = revision;
    snapshot.focused_workspace_id = Some(tab.workspace_id.clone());
    snapshot.focused_tab_id = Some(tab_id.into());
    snapshot.focused_pane_id = pane_id.clone();
    for workspace in &mut snapshot.workspaces {
        workspace.focused = workspace.workspace_id == tab.workspace_id;
        if workspace.focused {
            workspace.active_tab_id = tab_id.into();
        }
    }
    for tab in &mut snapshot.tabs {
        tab.focused = tab.tab_id == tab_id;
    }
    for pane in &mut snapshot.panes {
        pane.focused = Some(&pane.pane_id) == pane_id.as_ref();
    }
    snapshot
}

/// From each tab in `order`, the prefix and `bytes` ask for the one after it, round from the
/// last to the first; `snapshot` is the layout, refocused on each tab in turn.
fn assert_walk(
    state: &mut ClientShellState,
    snapshot: &ClientShellSnapshot,
    order: &[&str],
    bytes: &[u8],
) {
    for (index, from) in order.iter().enumerate() {
        let revision = state
            .snapshot
            .as_deref()
            .map_or(0, |snapshot| snapshot.revision)
            + 1;
        state.set_snapshot(Box::new(focus(snapshot.clone(), from, revision)));
        let outcome = press(state, bytes);
        let to = order[(index + 1) % order.len()];
        assert_eq!(
            tab_focuses(&outcome),
            vec![to.to_owned()],
            "{bytes:?} from {from}"
        );
        assert_eq!(
            pane_keys(&outcome),
            0,
            "{bytes:?} from {from} reached the pane"
        );
        assert_eq!(state.mode, ClientShellMode::Terminal);
    }
}

/// The test setup's tree: reeves ansel (its own tab, then hands ansel-fix, ansel-review) and
/// bertil (its own tab, then hand bertil-probe), then scratch under `other`.
const HALL_DEV_ORDER: &[&str] = &[
    "ws_a_t0", "ws_a_t1", "ws_a_t2", "ws_b_t0", "ws_b_t1", "ws_p_t0",
];

fn reversed(order: &[&'static str]) -> Vec<&'static str> {
    order.iter().rev().copied().collect()
}

#[test]
fn prefix_close_paren_walks_reeves_then_their_hands_then_other_and_wraps() {
    let mut state = reeve_state(listing());
    for bytes in NEXT {
        assert_walk(&mut state, &hall_dev_snapshot(), HALL_DEV_ORDER, bytes);
    }
}

#[test]
fn prefix_open_paren_walks_the_same_order_backwards() {
    let mut state = reeve_state(listing());
    for bytes in PREVIOUS {
        assert_walk(
            &mut state,
            &hall_dev_snapshot(),
            &reversed(HALL_DEV_ORDER),
            bytes,
        );
    }
}

#[test]
fn the_walk_follows_the_tree_not_hall_s_workspace_order() {
    // scratch comes first in hall's own list, but its workspace holds no reeve, so the tree
    // puts it under `other`, after the reeves, and so does the walk.
    let mut snapshot = hall_dev_snapshot();
    snapshot.workspaces.rotate_right(1);
    assert_eq!(snapshot.workspaces[0].workspace_id, "ws_p");
    let mut state = reeve_state(listing());
    state.set_snapshot(Box::new(focus(snapshot.clone(), "ws_a_t0", 50)));
    assert_walk(&mut state, &snapshot, HALL_DEV_ORDER, NEXT[0]);
}

#[test]
fn a_reeve_s_own_tab_comes_first_in_its_workspace() {
    // ansel sits in its workspace's last tab, its hands in the two before it: the walk takes
    // ansel's tab first, then the others in tab-bar order.
    let mut listing = listing();
    listing.reeves[0].session.pane_id = Some("p_a2".into());
    super::reeve_tree::errand_mut(&mut listing, "ansel-fix")
        .session
        .pane_id = Some("p_a0".into());
    super::reeve_tree::errand_mut(&mut listing, "ansel-review")
        .session
        .pane_id = Some("p_a1".into());
    let mut state = reeve_state(listing);
    let order = [
        "ws_a_t2", "ws_a_t0", "ws_a_t1", "ws_b_t0", "ws_b_t1", "ws_p_t0",
    ];
    assert_walk(&mut state, &hall_dev_snapshot(), &order, NEXT[0]);
    assert_walk(
        &mut state,
        &hall_dev_snapshot(),
        &reversed(&order),
        PREVIOUS[0],
    );
}

#[test]
fn a_tab_with_no_hand_row_is_still_walked() {
    // A done hand gets no row in the tree, but its tab is still a tab of the workspace: it
    // comes after the tabs of the workspace's rows, in tab-bar order.
    let mut listing = listing();
    super::reeve_tree::errand_mut(&mut listing, "ansel-fix").hand_state =
        crate::client::reeve_listing::HandState::Done;
    let mut state = reeve_state(listing);
    let order = [
        "ws_a_t0", "ws_a_t2", "ws_a_t1", "ws_b_t0", "ws_b_t1", "ws_p_t0",
    ];
    assert_walk(&mut state, &hall_dev_snapshot(), &order, NEXT[0]);
    assert_walk(
        &mut state,
        &hall_dev_snapshot(),
        &reversed(&order),
        PREVIOUS[0],
    );
}

#[test]
fn inside_a_reeve_s_workspace_the_walk_follows_its_rows_not_the_tab_bar() {
    // ansel's tab bar: ansel, a plain tab, a done hand's, then ansel-review's, then ansel-fix's.
    // The listing names ansel-fix first, so the rows read ansel, ansel-fix, ansel-review, then
    // the plain tab's `tab` row; the walk reads the rows, then the done hand's tab, which has
    // no row.
    let mut snapshot = hall_dev_snapshot();
    let tab = |id: &str, label: &str| {
        let mut tab = snapshot.tabs[1].clone();
        tab.tab_id = id.into();
        tab.label = label.into();
        tab
    };
    let pane = |id: &str, tab_id: &str| {
        let mut pane = snapshot.panes[1].clone();
        pane.pane_id = id.into();
        pane.tab_id = tab_id.into();
        pane
    };
    let (notes, done) = (tab("ws_a_t3", "notes"), tab("ws_a_t4", "ansel-done"));
    let (notes_pane, done_pane) = (pane("p_a3", "ws_a_t3"), pane("p_a4", "ws_a_t4"));
    snapshot.tabs.insert(1, notes);
    snapshot.panes.insert(1, notes_pane);
    snapshot.tabs.insert(2, done);
    snapshot.panes.insert(2, done_pane);
    assert_eq!(
        snapshot
            .tabs
            .iter()
            .filter(|tab| tab.workspace_id == "ws_a")
            .map(|tab| tab.tab_id.as_str())
            .collect::<Vec<_>>(),
        ["ws_a_t0", "ws_a_t3", "ws_a_t4", "ws_a_t1", "ws_a_t2"]
    );
    let mut listing = listing();
    super::reeve_tree::errand_mut(&mut listing, "ansel-fix")
        .session
        .pane_id = Some("p_a2".into());
    super::reeve_tree::errand_mut(&mut listing, "ansel-review")
        .session
        .pane_id = Some("p_a1".into());
    let mut done_errand = super::reeve_tree::errand_mut(&mut listing, "ansel-review").clone();
    done_errand.id = "ansel-done".into();
    done_errand.session.pane_id = Some("p_a4".into());
    done_errand.hand_state = crate::client::reeve_listing::HandState::Done;
    listing.errands.push(done_errand);
    let mut state = reeve_state(listing);
    state.set_snapshot(Box::new(focus(snapshot.clone(), "ws_a_t0", 50)));
    let tree = state.current_reeve_tree().expect("tree");
    assert_eq!(
        tree.items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        [
            "ansel",
            "ansel-fix",
            "ansel-review",
            "tab notes",
            "bertil",
            "bertil-probe",
            "scratch"
        ]
    );
    let order = [
        "ws_a_t0", "ws_a_t2", "ws_a_t1", "ws_a_t3", "ws_a_t4", "ws_b_t0", "ws_b_t1", "ws_p_t0",
    ];
    assert_walk(&mut state, &snapshot, &order, NEXT[0]);
    assert_walk(&mut state, &snapshot, &reversed(&order), PREVIOUS[0]);
}

#[test]
fn the_walk_runs_with_the_sidebar_hidden() {
    let mut state = reeve_state(listing());
    state.sidebar_collapsed = true;
    assert_walk(&mut state, &hall_dev_snapshot(), HALL_DEV_ORDER, NEXT[0]);
    assert_walk(
        &mut state,
        &hall_dev_snapshot(),
        &reversed(HALL_DEV_ORDER),
        PREVIOUS[0],
    );
}

#[test]
fn without_the_tree_the_walk_follows_hall_s_workspace_list() {
    let mut snapshot = hall_dev_snapshot();
    snapshot.workspaces.rotate_right(1);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot.clone()));
    assert!(state.current_reeve_tree().is_none());
    let order = [
        "ws_p_t0", "ws_a_t0", "ws_a_t1", "ws_a_t2", "ws_b_t0", "ws_b_t1",
    ];
    assert_walk(&mut state, &snapshot, &order, NEXT[0]);
    assert_walk(&mut state, &snapshot, &reversed(&order), PREVIOUS[0]);
    state.sidebar_collapsed = true;
    assert_walk(&mut state, &snapshot, &order, NEXT[0]);
}

#[test]
fn a_single_tab_stays_where_it_is() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    for bytes in NEXT.iter().chain(PREVIOUS) {
        let outcome = press(&mut state, bytes);
        assert_eq!(tab_focuses(&outcome), vec!["tab_1".to_owned()], "{bytes:?}");
        assert_eq!(pane_keys(&outcome), 0, "{bytes:?}");
    }
}

#[test]
fn prefix_n_and_p_still_stay_in_the_workspace() {
    // From ansel's last tab, prefix+n wraps to its first; prefix+) goes on to bertil's.
    let mut state = reeve_state(listing());
    state.set_snapshot(Box::new(focus(hall_dev_snapshot(), "ws_a_t2", 50)));
    assert_eq!(
        tab_focuses(&press(&mut state, b"n")),
        vec!["ws_a_t0".to_owned()]
    );
    assert_eq!(
        tab_focuses(&press(&mut state, NEXT[0])),
        vec!["ws_b_t0".to_owned()]
    );
    state.set_snapshot(Box::new(focus(hall_dev_snapshot(), "ws_b_t0", 51)));
    assert_eq!(
        tab_focuses(&press(&mut state, b"p")),
        vec!["ws_b_t1".to_owned()]
    );
    assert_eq!(
        tab_focuses(&press(&mut state, PREVIOUS[0])),
        vec!["ws_a_t2".to_owned()]
    );
}

#[test]
fn without_the_prefix_parens_and_ctrl_tab_go_to_the_pane() {
    // No direct key: `(`, `)`, ctrl+tab and ctrl+shift+tab are the pane's.
    for bytes in
        NEXT.iter()
            .chain(PREVIOUS)
            .copied()
            .chain([CTRL_TAB, CTRL_SHIFT_TAB, b"\t", b"\x1b[Z"])
    {
        let mut state = reeve_state(listing());
        let typed = state.handle_input_bytes(bytes);
        assert_eq!(pane_keys(&typed), 1, "{bytes:?}");
        assert!(tab_focuses(&typed).is_empty(), "{bytes:?}");
        assert_eq!(state.mode, ClientShellMode::Terminal, "{bytes:?}");
    }
}

#[test]
fn from_the_changes_panel_the_prefix_keys_give_the_panes_the_keys_and_step() {
    // As every prefix command but the changes key does there: from the list, and from its
    // search.
    for search in [false, true] {
        for bytes in NEXT {
            let mut state = reeve_state(listing());
            state.compose(160, 40).expect("frame");
            state.handle_input_bytes(b"\x1b[103;6u");
            assert!(state.changes_focused());
            if search {
                state.handle_input_bytes(b"/");
                assert!(state.changes.search.editing);
            }
            let outcome = press(&mut state, bytes);
            assert_eq!(
                tab_focuses(&outcome),
                vec!["ws_a_t1".to_owned()],
                "{bytes:?} search {search}"
            );
            assert_eq!(pane_keys(&outcome), 0, "{bytes:?}");
            assert!(!state.changes_focused(), "{bytes:?}");
            assert!(state.changes.visible, "{bytes:?}");
        }
    }
}

#[test]
fn a_user_binding_moves_the_walk_to_other_keys() {
    // ctrl+tab stays an opt-in a user may configure, as any direct key.
    let config = toml::from_str::<Config>(
        r#"
[keys]
next_tab_across_workspaces = "ctrl+tab"
previous_tab_across_workspaces = ""
"#,
    )
    .expect("config");
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    // prefix+) and prefix+( are no bindings now: the prefix is spent, nothing steps.
    for bytes in NEXT.iter().chain(PREVIOUS) {
        let outcome = press(&mut state, bytes);
        assert!(tab_focuses(&outcome).is_empty(), "{bytes:?}");
        assert_eq!(pane_keys(&outcome), 0, "{bytes:?}");
        assert_eq!(state.mode, ClientShellMode::Terminal);
    }
    let outcome = state.handle_input_bytes(CTRL_TAB);
    assert_eq!(tab_focuses(&outcome), vec!["tab_1".to_owned()]);
    assert_eq!(pane_keys(&outcome), 0);
    let outcome = state.handle_input_bytes(CTRL_SHIFT_TAB);
    assert!(tab_focuses(&outcome).is_empty());
    assert_eq!(pane_keys(&outcome), 1);
}
