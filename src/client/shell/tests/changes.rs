//! hall: the Changes panel: what a scan looks at, its keys and focus, its layout, and how it
//! and its preview draw.

use super::reeve_tree::rows;
use super::*;
use crate::client::changes::{
    ChangeSet, ChangeSource, ChangedFile, ChangesScanRequest, DiffLine, DiffLineKind, FileDiff,
};
use crate::client::reeve_listing::ReeveListing;
use crate::client::shell::changes::{
    changes_scan_request, ChangesFocus, ChangesScope, ChangesView, ClientChangesPanel,
};
use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
use std::path::PathBuf;

/// ctrl+shift+g as a terminal with the kitty keyboard protocol sends it.
const CTRL_SHIFT_G: &[u8] = b"\x1b[103;6u";
const WIDE: (u16, u16) = (160, 40);

fn errand_with_work(
    id: &str,
    owner: Option<&str>,
    session: &str,
    state: &str,
    work: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "id": id, "office": "mason", "owner_reeve": owner,
        "hand_state": state, "question": null,
        "waiting": false, "idle": false, "wedged": false,
        "session": { "backend": "hall", "name": session, "pane_id": null },
        "work": work
    })
}

fn work(repo: &str, copy: Option<&str>, branch: Option<&str>, landed: bool) -> serde_json::Value {
    serde_json::json!({
        "repo": repo, "copy": copy, "branch": branch,
        "base": branch.map(|_| "main"), "landed": landed
    })
}

fn listing() -> ReeveListing {
    serde_json::from_value(serde_json::json!({
        "version": 1,
        "reeves": [
            { "name": "bertil", "session": { "backend": "hall", "name": "hall-dev", "pane_id": "p_b0" } },
            { "name": "ansel", "session": { "backend": "hall", "name": "hall-dev", "pane_id": "p_a0" } }
        ],
        "errands": [
            errand_with_work("ansel-fix", Some("ansel"), "hall-dev", "working",
                work("/r/hall", Some("/r/hall.worktrees/ansel-fix"), Some("feat/fix"), false)),
            errand_with_work("loose", None, "hall-dev", "done",
                work("/r/site", Some("/r/site.worktrees/loose"), Some("fix/loose"), false)),
            errand_with_work("bertil-probe", Some("bertil"), "hall-dev", "done",
                work("/r/reeve", Some("/r/reeve.worktrees/probe"), Some("feat/probe"), false)),
            errand_with_work("ansel-landed", Some("ansel"), "hall-dev", "done",
                work("/r/hall", None, Some("feat/old"), true)),
            errand_with_work("ansel-steward", Some("ansel"), "hall-dev", "working",
                work("/r/hall", None, None, false)),
            errand_with_work("elsewhere", Some("ansel"), "other-session", "working",
                work("/r/x", Some("/r/x.worktrees/e"), Some("feat/e"), false))
        ]
    }))
    .expect("listing")
}

fn cwds(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

#[test]
fn a_scan_takes_this_session_s_unlanded_errands_by_reeve_and_every_pane_folder() {
    let panes = cwds(&[
        "/r/hall/src",
        "/r/hall",
        "/r/hall.worktrees/ansel-fix",
        "/r/hall",
        "relative",
    ]);
    let (request, note) = changes_scan_request(Some(&listing()), Some("hall-dev"), &panes, 7);
    assert_eq!(note, None);
    assert_eq!(request.generation, 7);
    let errands: Vec<_> = request
        .errands
        .iter()
        .map(|errand| {
            (
                errand.id.as_str(),
                errand.group.as_deref(),
                errand.state.as_str(),
                errand.branch.as_str(),
                errand.base.as_str(),
            )
        })
        .collect();
    // bertil first, as the listing orders reeves; the errand no reeve owns last; landed, the
    // steward's (no branch) and another session's left out.
    assert_eq!(
        errands,
        vec![
            ("bertil-probe", Some("bertil"), "done", "feat/probe", "main"),
            ("ansel-fix", Some("ansel"), "working", "feat/fix", "main"),
            ("loose", None, "done", "fix/loose", "main"),
        ]
    );
    assert_eq!(request.errands[1].repo, PathBuf::from("/r/hall"));
    assert_eq!(
        request.folders,
        vec![
            PathBuf::from("/r/hall/src"),
            PathBuf::from("/r/hall"),
            PathBuf::from("/r/hall.worktrees/ansel-fix"),
        ]
    );
    assert!(request
        .exclude
        .contains(&PathBuf::from("/r/hall.worktrees/ansel-fix")));
}

#[test]
fn a_listing_with_no_work_shows_folders_only_and_says_so() {
    let mut listing = listing();
    for errand in &mut listing.errands {
        errand.work = None;
    }
    let panes = cwds(&["/r/hall"]);
    let (request, note) = changes_scan_request(Some(&listing), Some("hall-dev"), &panes, 1);
    assert!(request.errands.is_empty());
    assert_eq!(request.folders, vec![PathBuf::from("/r/hall")]);
    assert!(note.is_some_and(|note| note.contains("folders only")));
    let (request, note) = changes_scan_request(None, None, &panes, 2);
    assert!(request.errands.is_empty());
    assert_eq!(note, None);
}

fn set(key: &str, group: Option<&str>, label: &str, state: Option<&str>) -> ChangeSet {
    ChangeSet {
        key: key.into(),
        group: group.map(Into::into),
        label: label.into(),
        state: state.map(Into::into),
        source: ChangeSource::Worktree {
            root: PathBuf::from("/r/hall"),
            head: "HEAD".into(),
        },
        copy: None,
        files: vec![
            ChangedFile {
                path: "src/lib.rs".into(),
                old_path: None,
                status: 'M',
                added: Some(2),
                removed: Some(1),
                untracked: false,
                uncommitted: false,
                special: None,
            },
            ChangedFile {
                path: "assets/logo.png".into(),
                old_path: None,
                status: 'A',
                added: None,
                removed: None,
                untracked: false,
                uncommitted: false,
                special: None,
            },
        ],
        more_files: 0,
        stamp: 0,
        failed: None,
    }
}

fn sets() -> Vec<ChangeSet> {
    vec![
        set(
            "errand:ansel-fix",
            Some("ansel"),
            "hall: ansel-fix, 2 commits",
            Some("working"),
        ),
        set("folder:/r/site", None, "site: uncommitted", None),
    ]
}

fn lib_diff() -> FileDiff {
    let line = |kind, old, new, text: &str| DiffLine {
        kind,
        old,
        new,
        text: text.into(),
    };
    FileDiff {
        lines: vec![
            line(DiffLineKind::Hunk, None, None, "@@ -9,3 +9,4 @@ fn main()"),
            line(DiffLineKind::Context, Some(9), Some(9), "let a = 1;"),
            line(DiffLineKind::Removed, Some(10), None, "let b = 2;"),
            line(DiffLineKind::Added, None, Some(10), "let b = 3;"),
            line(DiffLineKind::Added, None, Some(11), "let c = 4;"),
            line(DiffLineKind::Context, Some(11), Some(12), "}"),
        ],
        ..FileDiff::default()
    }
}

#[test]
fn a_scan_passes_each_errand_s_copy_and_keeps_a_landed_one_that_has_a_copy() {
    let mut listing = listing();
    // A branch with no commit of its own is landed too; its copy may still hold edits.
    for errand in &mut listing.errands {
        if errand.id == "ansel-landed" {
            if let Some(work) = errand.work.as_mut() {
                work.copy = Some("/r/hall.worktrees/ansel-landed".into());
            }
        }
    }
    let (request, _) = changes_scan_request(Some(&listing), Some("hall-dev"), &[], 1);
    let copies: Vec<_> = request
        .errands
        .iter()
        .map(|errand| (errand.id.as_str(), errand.copy.clone()))
        .collect();
    assert_eq!(
        copies,
        vec![
            (
                "bertil-probe",
                Some(PathBuf::from("/r/reeve.worktrees/probe"))
            ),
            (
                "ansel-fix",
                Some(PathBuf::from("/r/hall.worktrees/ansel-fix"))
            ),
            (
                "ansel-landed",
                Some(PathBuf::from("/r/hall.worktrees/ansel-landed"))
            ),
            ("loose", Some(PathBuf::from("/r/site.worktrees/loose"))),
        ]
    );
    let landed: Vec<_> = request
        .errands
        .iter()
        .map(|errand| (errand.id.as_str(), errand.landed))
        .collect();
    assert_eq!(
        landed,
        vec![
            ("bertil-probe", false),
            ("ansel-fix", false),
            ("ansel-landed", true),
            ("loose", false),
        ],
        "the scan is told which errands landed"
    );
}

fn changes_of(state: &ClientShellState) -> &ClientChangesPanel {
    &state.changes
}

fn scans(actions: &[ClientShellAction]) -> Vec<&ChangesScanRequest> {
    actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::ChangesScan(request) => Some(request),
            _ => None,
        })
        .collect()
}

fn diff_paths(outcome: &ClientShellInput) -> Vec<String> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::ChangesDiff(request) => Some(request.file.path.clone()),
            _ => None,
        })
        .collect()
}

/// The panes a key reached: the pane of each input message it sent.
fn pane_inputs(outcome: &ClientShellInput) -> Vec<String> {
    outcome
        .requests
        .iter()
        .filter_map(|message| match message {
            ClientMessage::ClientShellPaneInput { pane_id, .. } => Some(pane_id.clone()),
            _ => None,
        })
        .collect()
}

/// The panes a key asked the server to focus.
fn pane_focuses(outcome: &ClientShellInput) -> Vec<String> {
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

/// Sends `bytes`; when they show or hide the panel, the server's surface at the new size
/// arrives, as it would after the resize.
fn press(state: &mut ClientShellState, bytes: &[u8]) -> ClientShellInput {
    let outcome = state.handle_input_bytes(bytes);
    if outcome.resize {
        state.set_pane_surface(surface());
    }
    outcome
}

fn frame_at(state: &mut ClientShellState, (cols, rows): (u16, u16)) -> FrameData {
    state.compose(cols, rows).expect("composed frame")
}

fn screen_at(state: &mut ClientShellState, size: (u16, u16)) -> String {
    rows(&frame_at(state, size)).join("\n")
}

/// Answers the server's pane list the panel asked for, with panes standing in `cwds`; returns
/// the scan the answer starts.
fn answer_pane_list(
    state: &mut ClientShellState,
    outcome: &ClientShellInput,
    cwds: &[&str],
) -> ChangesScanRequest {
    let (boot_id, request_id) = outcome
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::Endpoint {
                boot_id, request, ..
            } if matches!(request.method, crate::api::schema::Method::PaneList(_)) => {
                Some((boot_id.clone(), request.id.clone()))
            }
            _ => None,
        })
        .expect("the panel asks the server for its panes");
    assert!(
        scans(&outcome.actions).is_empty(),
        "no scan before the panes"
    );
    let panes = cwds
        .iter()
        .enumerate()
        .map(|(index, cwd)| {
            serde_json::from_value::<crate::api::schema::PaneInfo>(serde_json::json!({
                "pane_id": format!("w1:p{index}"), "terminal_id": format!("term_{index}"),
                "workspace_id": "w1", "tab_id": "w1:t1", "focused": false,
                "cwd": "/launched/here", "foreground_cwd": cwd,
                "agent_status": "unknown", "revision": 0
            }))
            .expect("pane info")
        })
        .collect();
    let (repaint, actions) = state.handle_endpoint_result(
        &boot_id,
        &request_id,
        Ok(crate::api::schema::ResponseResult::PaneList { panes }),
    );
    assert!(repaint);
    let scan = scans(&actions);
    assert_eq!(scan.len(), 1, "the panes start one scan");
    scan[0].clone()
}

/// The hall the panel tests draw, listing every set (`a`'s all), so what they look at is the
/// panel's own, whichever pane is focused; the scope's own tests start from `reeve_state`.
fn all_state() -> ClientShellState {
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    state.changes.scope = Some(ChangesScope::All);
    state
}

/// A hall drawn wide, with the Changes panel opened on ctrl+shift+g and its first scan in.
fn opened() -> ClientShellState {
    let mut state = all_state();
    frame_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    assert!(open.repaint && open.resize);
    assert!(
        pane_inputs(&open).is_empty(),
        "the key never reaches the pane"
    );
    let scan = answer_pane_list(&mut state, &open, &["/r/site", "/r/hall"]);
    // The server's live working directories, not the snapshot's, are the folders.
    assert_eq!(
        scan.folders,
        vec![
            PathBuf::from("/r/site"),
            PathBuf::from("/launched/here"),
            PathBuf::from("/r/hall"),
        ]
    );
    let generation = scan.generation;
    assert!(changes_of(&state).loading);
    // A late result of another scan is dropped.
    assert_eq!(
        state.receive_changes_scan(generation + 1000, sets()),
        (false, None)
    );
    assert!(changes_of(&state).sets.is_empty());
    let (repaint, diff) = state.receive_changes_scan(generation, sets());
    assert!(repaint);
    assert_eq!(diff.expect("the first file's diff").file.path, "src/lib.rs");
    assert!(state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        lib_diff()
    ));
    state
}

/// The panel opened on `sets`, its first file's diff not read yet; returns it with its scan's
/// generation.
fn opened_with(sets: Vec<ChangeSet>) -> (ClientShellState, u64) {
    let mut state = all_state();
    frame_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, sets);
    (state, generation)
}

#[test]
fn ctrl_shift_g_and_prefix_d_show_the_panel_and_give_it_the_keys() {
    // The kitty keyboard protocol's ctrl+shift+g, with the shifted key as the alternate too.
    for bytes in [CTRL_SHIFT_G, b"\x1b[103:71;6u".as_slice()] {
        let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
        frame_at(&mut state, WIDE);
        press(&mut state, bytes);
        assert!(changes_of(&state).visible, "{bytes:?}");
        assert_eq!(changes_of(&state).focus, ChangesFocus::List, "{bytes:?}");
    }
    // The fallback for a terminal that cannot send ctrl+shift+g: the prefix, then d.
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    frame_at(&mut state, WIDE);
    press(&mut state, b"\x02");
    let open = press(&mut state, b"d");
    assert!(changes_of(&state).visible);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    assert!(pane_inputs(&open).is_empty());
    // prefix+d again hides it, from the panel.
    press(&mut state, b"\x02");
    press(&mut state, b"d");
    assert!(!changes_of(&state).visible);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);

    // From the reeve tree's navigate mode too.
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    frame_at(&mut state, WIDE);
    state.mode = ClientShellMode::Navigate;
    press(&mut state, CTRL_SHIFT_G);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    assert_eq!(state.mode, ClientShellMode::Terminal);
}

#[test]
fn enter_esc_esc_and_the_key_again_walk_the_panel_s_focus() {
    let mut state = opened();
    assert!(!changes_of(&state).loading);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    // While the panel has the keys, none reaches the pane.
    assert!(pane_inputs(&press(&mut state, b"x")).is_empty());

    // Enter gives the preview the keys, Esc gives them back to the list.
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    press(&mut state, b"\x1b");
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);

    // Esc in the list gives the pane the keys; the panel stays, the preview closes.
    let esc = press(&mut state, b"\x1b");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert!(changes_of(&state).visible);
    assert!(!esc.resize, "the panes keep their size");
    assert!(pane_focuses(&esc).is_empty(), "the focus never moved");
    assert_eq!(
        pane_inputs(&press(&mut state, b"x")),
        vec!["p_a0".to_owned()]
    );
    let screen = screen_at(&mut state, WIDE);
    assert!(!screen.contains("let a = 1;"), "no preview:\n{screen}");
    assert!(screen.contains("LIVE"), "the pane shows:\n{screen}");

    // The key again, with the panel showing, gives it the keys and reads git again.
    let focus = press(&mut state, CTRL_SHIFT_G);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    assert!(!focus.resize);
    let generation = answer_pane_list(&mut state, &focus, &[]).generation;
    assert!(changes_of(&state).loading);
    // A diff of the scan before does not land.
    assert!(!state.receive_changes_diff(
        generation - 1,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        lib_diff()
    ));
    // And once more, from the panel, hides it.
    let hide = press(&mut state, CTRL_SHIFT_G);
    assert!(hide.resize);
    assert!(!changes_of(&state).visible);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
}

/// Whether the composed panel shows that it has the keys: its title a pill in the accent, its
/// left edge in the accent all the way down.
fn panel_marked(state: &mut ClientShellState) -> (bool, bool) {
    let panel = state.layout(WIDE.0, WIDE.1).changes;
    let frame = frame_at(state, WIDE)
        .to_ratatui_buffer()
        .expect("panel frame");
    let accent = state.config.palette.accent;
    let title = (panel.x + 1..panel.x + 10).all(|x| frame[(x, panel.y)].bg == accent);
    let plain = (panel.x + 1..panel.x + 10).all(|x| frame[(x, panel.y)].bg != accent);
    assert!(title || plain, "half a pill");
    let edge = (panel.y..panel.bottom()).map(|y| frame[(panel.x, y)].fg == accent);
    let edge: Vec<bool> = edge.collect();
    assert!(edge.iter().all(|&e| e == edge[0]), "half an edge: {edge:?}");
    (title, edge[0])
}

#[test]
fn the_panel_shows_it_has_the_keys_and_shows_it_no_longer_has_them() {
    let mut state = opened();
    assert_eq!(panel_marked(&mut state), (true, true), "list");
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    assert_eq!(panel_marked(&mut state), (true, true), "preview");
    press(&mut state, b"\x1b");
    press(&mut state, b"/");
    assert!(changes_of(&state).search.editing);
    assert_eq!(panel_marked(&mut state), (true, true), "search");
    // Esc clears the query, Esc again gives the pane the keys: the panel says so at once.
    press(&mut state, b"\x1b");
    press(&mut state, b"\x1b");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert!(changes_of(&state).visible);
    assert_eq!(panel_marked(&mut state), (false, false), "off");
    press(&mut state, CTRL_SHIFT_G);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    assert_eq!(panel_marked(&mut state), (true, true), "again");
}

#[test]
fn esc_gives_the_keys_back_to_the_pane_that_had_them() {
    let mut state = opened();
    // The server moved the focus while the panel had the keys.
    let mut snapshot = super::reeve_tree::hall_dev_snapshot();
    snapshot.focused_pane_id = Some("p_b0".into());
    state.set_snapshot(Box::new(snapshot));
    let esc = press(&mut state, b"\x1b");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert_eq!(pane_focuses(&esc), vec!["p_a0".to_owned()]);

    // Hiding the panel with its key gives the keys back the same way.
    let mut state = opened();
    let mut snapshot = super::reeve_tree::hall_dev_snapshot();
    snapshot.focused_pane_id = Some("p_b0".into());
    state.set_snapshot(Box::new(snapshot));
    let hide = press(&mut state, CTRL_SHIFT_G);
    assert_eq!(pane_focuses(&hide), vec!["p_a0".to_owned()]);

    // Another hall command leaves the panel and does its job, from where the focus is.
    let mut state = opened();
    press(&mut state, b"\x02");
    let quick = press(&mut state, b"a");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert!(pane_focuses(&quick).is_empty());
    assert!(matches!(
        state.overlay,
        Some(ClientShellOverlay::Navigator(_))
    ));
}

#[test]
fn j_and_k_move_through_every_set_s_files_and_the_preview_follows() {
    let mut state = opened();
    // j: the next file, whose diff is asked for; k comes back to one already read.
    let next = press(&mut state, b"j");
    assert_eq!(diff_paths(&next), vec!["assets/logo.png".to_owned()]);
    assert_eq!(
        (
            changes_of(&state).selected_set,
            changes_of(&state).selected_file
        ),
        (0, 1)
    );
    let back = press(&mut state, b"k");
    assert!(diff_paths(&back).is_empty());
    let screen = screen_at(&mut state, WIDE);
    assert!(
        screen.contains("M src/lib.rs · hall: ansel-fix"),
        "{screen}"
    );
    assert!(screen.contains("+let b = 3;"), "{screen}");

    // Past a set's last file, j goes on to the next set's first, over its headings.
    press(&mut state, b"j");
    let over = press(&mut state, b"j");
    assert_eq!(
        (
            changes_of(&state).selected_set,
            changes_of(&state).selected_file
        ),
        (1, 0)
    );
    let request = over
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::ChangesDiff(request) => Some(request.clone()),
            _ => None,
        })
        .expect("the next set's file's diff is asked for");
    assert_eq!(request.set_key, "folder:/r/site");
    let screen = screen_at(&mut state, WIDE);
    assert!(
        screen.contains("M src/lib.rs · site: uncommitted"),
        "the preview follows:\n{screen}"
    );
    assert!(screen.contains("reading diff…"), "{screen}");
    // G and g go to the last and the first file; n and p step like j and k.
    press(&mut state, b"g");
    assert_eq!(changes_of(&state).selected_set, 0);
    press(&mut state, b"G");
    assert_eq!(
        (
            changes_of(&state).selected_set,
            changes_of(&state).selected_file
        ),
        (1, 1)
    );
    press(&mut state, b"p");
    assert_eq!(changes_of(&state).selected_file, 0);
}

#[test]
fn the_panel_draws_sets_by_reeve_files_with_counts_and_the_preview_a_numbered_diff() {
    let mut state = opened();
    let frame = frame_at(&mut state, WIDE);
    let screen = rows(&frame);
    let panel = state.hits.changes_panel;
    assert_eq!((panel.x, panel.width), (120, 40), "{panel:?}");
    let column = |row: &String| row.chars().skip(panel.x as usize).collect::<String>();
    let panel_screen = screen.iter().map(column).collect::<Vec<_>>().join("\n");
    for expected in [
        "│ Changes  4 files +4 -2",
        "│ ansel",
        "│  hall: ansel-fix, 2 commits",
        "│    working · 2 files +2 -1",
        "│   M src/lib.rs",
        "│   A assets/logo.png",
        "│ unowned",
        "│  site: uncommitted",
        "esc back",
    ] {
        assert!(
            panel_screen.contains(expected),
            "{expected:?} not in:\n{panel_screen}"
        );
    }
    let lib = screen
        .iter()
        .map(column)
        .find(|row| row.contains("M src/lib.rs"))
        .expect("lib row");
    assert!(lib.trim_end().ends_with("+2 -1"), "{lib:?}");
    // The preview, over the panes between the two sidebars.
    let preview = state.hits.changes_preview;
    assert_eq!(preview, state.layout(WIDE.0, WIDE.1).pane_surface);
    let whole = screen.join("\n");
    for expected in [
        " M src/lib.rs · hall: ansel-fix, 2 commits",
        " @@ -9,3 +9,4 @@ fn main()",
        " 9  9  let a = 1;",
        "10    -let b = 2;",
        "   10 +let b = 3;",
        "   11 +let c = 4;",
    ] {
        assert!(whole.contains(expected), "{expected:?} not in:\n{whole}");
    }
    assert!(
        !whole.contains("LIVE"),
        "the preview covers the panes:\n{whole}"
    );
    assert!(frame.cursor.is_none(), "no pane cursor under the preview");
    // The diff's colours: added green, removed red.
    let palette = &state.config.palette;
    let fg_of = |needle: &str| {
        let width = frame.width as usize;
        let needle: Vec<&str> = needle.split("").filter(|s| !s.is_empty()).collect();
        frame
            .cells
            .chunks(width)
            .find_map(|row| {
                (0..row.len().saturating_sub(needle.len())).find_map(|x| {
                    row[x..x + needle.len()]
                        .iter()
                        .zip(&needle)
                        .all(|(cell, symbol)| cell.symbol == *symbol)
                        .then(|| row[x].fg)
                })
            })
            .expect("drawn")
    };
    assert_eq!(
        fg_of("+let b = 3;"),
        crate::protocol::color_to_u32(palette.green)
    );
    assert_eq!(
        fg_of("-let b = 2;"),
        crate::protocol::color_to_u32(palette.red)
    );

    // Unfocused, the panel shows how to look, and the panes show.
    press(&mut state, b"\x1b");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains("ctrl+shift+g to look"), "{screen}");
    assert!(screen.contains("LIVE"), "{screen}");

    // A binary file says so.
    press(&mut state, CTRL_SHIFT_G);
    let generation = changes_of(&state).generation;
    state.receive_changes_scan(generation, sets());
    press(&mut state, b"j");
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "assets/logo.png",
        false,
        FileDiff {
            binary: true,
            ..FileDiff::default()
        },
    );
    assert!(screen_at(&mut state, WIDE).contains("binary, not shown"));
}

#[test]
fn the_panel_takes_the_right_edge_and_narrows_or_leaves_where_the_panes_need_room() {
    use crate::client::shell::config::changes_panel_width;
    // Configured 40: kept beside 174 columns of panes, narrowed to leave them 40, gone below 24.
    assert_eq!(changes_panel_width(40, 174), 40);
    assert_eq!(changes_panel_width(40, 74), 34);
    assert_eq!(changes_panel_width(40, 64), 24);
    assert_eq!(changes_panel_width(40, 63), 0);
    assert_eq!(changes_panel_width(10, 200), 24, "never narrower than 24");

    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    let hidden = state.layout(200, 50);
    assert!(hidden.changes.is_empty());
    assert_eq!(hidden.pane_surface.right(), 200);
    state.changes.visible = true;
    // 200 wide: the left sidebar 26, the panes, the panel 40, full height above the key help.
    let shown = state.layout(200, 50);
    assert_eq!(shown.changes, Rect::new(160, 0, 40, 49));
    assert_eq!(shown.pane_surface.x, hidden.pane_surface.x);
    assert_eq!(shown.pane_surface.right(), 160);
    assert_eq!(shown.tab_bar.right(), 160);
    assert_eq!(
        state.surface_size(200, 50).cols,
        hidden.pane_surface.width - 40
    );
    // 100 wide: narrowed to 34, the panes keep 40.
    let narrow = state.layout(100, 40);
    assert_eq!(narrow.changes.width, 34);
    assert_eq!(narrow.pane_surface.width, 40);
    // 89 wide: no room, so no panel.
    assert!(state.layout(89, 40).changes.is_empty());
    assert_eq!(state.layout(89, 40).pane_surface.right(), 89);

    // Where it does not fit, the key shows and hides it but never gives it the keys unseen.
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    frame_at(&mut state, (80, 30));
    press(&mut state, CTRL_SHIFT_G);
    assert!(changes_of(&state).visible);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert_eq!(
        pane_inputs(&press(&mut state, b"x")),
        vec!["p_a0".to_owned()]
    );
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);

    // A resize that leaves it no room gives the panes the keys back.
    let mut state = opened();
    frame_at(&mut state, (80, 30));
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert!(state.hits.changes_panel.is_empty());
}

#[test]
fn the_mouse_picks_a_file_the_preview_takes_a_click_and_the_sidebar_gives_the_keys_back() {
    let mut state = opened();
    press(&mut state, b"\x1b");
    frame_at(&mut state, WIDE);
    let mouse = |kind, (column, row): (u16, u16)| {
        RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::empty(),
        })
    };
    // A click on the second file selects it and gives the panel the keys.
    let (rect, at) = state.hits.changes_file_rows[1];
    assert_eq!(at, (0, 1));
    let click = state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        (rect.x + 5, rect.y),
    )]);
    assert!(click.repaint);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    assert_eq!(changes_of(&state).selected_file, 1);
    assert!(
        !scans(&click.actions).is_empty()
            || click.actions.iter().any(|action| matches!(
                action,
                ClientShellAction::Endpoint { request, .. }
                    if matches!(request.method, crate::api::schema::Method::PaneList(_))
            )),
        "a click that focuses reads git again"
    );
    frame_at(&mut state, WIDE);
    // While the panel has the keys, the preview covers every pane, so a click there is on the
    // preview: it gives the preview the keys, and no pane hears of it.
    let preview = state.hits.changes_preview;
    for pane in &state.hits.panes {
        let rect = pane.rect;
        assert!(
            rect.x >= preview.x
                && rect.y >= preview.y
                && rect.right() <= preview.right()
                && rect.bottom() <= preview.bottom(),
            "{rect:?} under {preview:?}"
        );
    }
    let on_preview = state.handle_raw_events(vec![
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            (preview.x + 3, preview.y + 3),
        ),
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            (preview.x + 3, preview.y + 3),
        ),
    ]);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    assert!(on_preview.requests.is_empty());
    assert!(pane_focuses(&on_preview).is_empty());
    assert!(pane_inputs(&press(&mut state, b"x")).is_empty());
    // A click on the left sidebar gives the panes the keys and goes on to the sidebar; the
    // preview closes and the panel stays.
    state.handle_raw_events(vec![mouse(MouseEventKind::Down(MouseButton::Left), (2, 3))]);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert!(changes_of(&state).visible);
    assert!(!pane_inputs(&press(&mut state, b"x")).is_empty());
    frame_at(&mut state, WIDE);
    assert!(state.hits.changes_preview.is_empty());

    // Without the keys, the panel shows no preview, so a click on a pane is the pane's.
    let pane = state.hits.panes[0].clone();
    let on_pane = state.handle_raw_events(vec![mouse(
        MouseEventKind::Down(MouseButton::Left),
        (pane.inner_rect.x, pane.inner_rect.y),
    )]);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert!(state.selection.is_some(), "{:?}", on_pane.actions);
}

#[test]
fn the_panel_s_visibility_is_kept_for_the_next_start_and_scans_then() {
    let path = std::env::temp_dir().join(format!(
        "hall-client-shell-changes-prefs-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config);
    assert!(!state.changes.visible);
    state.set_snapshot(Box::new(super::reeve_tree::hall_dev_snapshot()));
    state.set_pane_surface(surface());
    frame_at(&mut state, WIDE);
    press(&mut state, CTRL_SHIFT_G);
    assert!(state.changes.visible);

    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut reloaded = ClientShellState::new(config);
    assert!(reloaded.changes.visible);
    assert_eq!(reloaded.changes.focus, ChangesFocus::Off);
    assert!(reloaded.layout(200, 50).changes.width > 0);
    assert_eq!(reloaded.surface_size(200, 50).cols, 200 - 26 - 40);
    // Its first scan waits for a snapshot, then runs once.
    assert!(reloaded.take_due_changes_scan().is_none());
    reloaded.set_snapshot(Box::new(super::reeve_tree::hall_dev_snapshot()));
    let scan = reloaded.take_due_changes_scan().expect("the first scan");
    assert!(reloaded.changes.loading);
    assert_eq!(reloaded.changes.generation, scan.generation);
    assert!(reloaded.take_due_changes_scan().is_none());

    // Hidden, it stays hidden.
    reloaded.set_pane_surface(surface());
    frame_at(&mut reloaded, WIDE);
    press(&mut reloaded, CTRL_SHIFT_G);
    press(&mut reloaded, CTRL_SHIFT_G);
    assert!(!reloaded.changes.visible);
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    assert!(!ClientShellState::new(config).changes.visible);
    std::fs::remove_file(path).expect("remove client chrome preferences");
}

#[test]
fn the_global_menu_and_the_help_list_the_panel() {
    let state = opened();
    let snapshot = state.snapshot.as_deref().expect("snapshot");
    assert!(super::super::global_menu::global_menu_items(snapshot)
        .iter()
        .any(|(label, action)| *label == "changes"
            && *action
                == super::super::global_menu::ClientGlobalMenuAction::Binding(
                    crate::input::KeybindAction::Changes
                )));
    let help = crate::input::keybind_help_groups(
        &state.config.keybinds.keybinds,
        state.config.keybinds.prefix,
    );
    assert!(
        help.iter()
            .any(
                |(_, entries)| entries.iter().any(|entry| entry.0.contains("ctrl+shift+g")
                    && entry.0.contains("prefix+d")
                    && entry.1.starts_with("changes"))
            ),
        "{help:?}"
    );
}

fn file_of(path: &str, uncommitted: bool) -> ChangedFile {
    ChangedFile {
        path: path.into(),
        old_path: None,
        status: 'M',
        added: Some(1),
        removed: Some(0),
        untracked: false,
        uncommitted,
        special: None,
    }
}

#[test]
fn an_errand_s_uncommitted_edits_show_under_a_heading_and_diff_in_its_copy() {
    let copy = ChangeSource::Worktree {
        root: PathBuf::from("/r/hall.worktrees/ansel-fix"),
        head: "HEAD".into(),
    };
    let mut errand = set(
        "errand:ansel-fix",
        Some("ansel"),
        "hall: ansel-fix, 2 commits",
        Some("working"),
    );
    errand.source = ChangeSource::Branch {
        repo: PathBuf::from("/r/hall"),
        base: "main".into(),
        branch: "feat/fix".into(),
    };
    errand.copy = Some(copy.clone());
    errand.files = vec![
        file_of("src/lib.rs", false),
        file_of("nested/", true),
        file_of("src/lib.rs", true),
    ];
    errand.files[1].special = Some(crate::client::changes::Special::Repository);
    errand.files[1].untracked = true;
    let (mut state, generation) = opened_with(vec![errand]);

    let screen = screen_at(&mut state, WIDE);
    let lines: Vec<&str> = screen.lines().collect();
    let row_of = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not in:\n{screen}"))
    };
    let heading = row_of("│    uncommitted");
    assert!(row_of("   M src/lib.rs") < heading, "{screen}");
    assert_eq!(row_of("   M nested/"), heading + 1, "{screen}");
    assert!(lines[heading + 1].contains("repo"), "{screen}");

    // The committed file diffs base...branch; the same path below the heading diffs the copy,
    // and each keeps a diff of its own.
    let to_nested = press(&mut state, b"j");
    assert_eq!(diff_paths(&to_nested), vec!["nested/".to_owned()]);
    let to_copy = press(&mut state, b"j");
    let request = to_copy
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::ChangesDiff(request) => Some(request.clone()),
            _ => None,
        })
        .expect("the uncommitted file's diff is asked for");
    assert_eq!(request.source, copy);
    assert!(request.file.uncommitted);
    assert!(state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        true,
        lib_diff()
    ));
    assert!(!state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        FileDiff::default()
    ));
    assert_eq!(changes_of(&state).diffs.len(), 2);
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains("src/lib.rs · uncommitted"), "{screen}");
    assert!(screen.contains("+let b = 3;"), "{screen}");

    // An untracked repository reads as a plain note, not an error.
    press(&mut state, b"k");
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "nested/",
        true,
        FileDiff {
            note: Some("untracked repository, not shown".into()),
            ..FileDiff::default()
        },
    );
    let screen = screen_at(&mut state, WIDE);
    assert!(
        screen.contains(" untracked repository, not shown"),
        "{screen}"
    );
    assert!(!screen.contains("cannot read"), "{screen}");
}

/// A diff whose added lines are each far wider than the preview.
fn long_diff(lines: usize, truncated: bool) -> FileDiff {
    let mut diff = FileDiff {
        lines: vec![DiffLine {
            kind: DiffLineKind::Hunk,
            old: None,
            new: None,
            text: format!("@@ -0,0 +1,{lines} @@"),
        }],
        truncated,
        ..FileDiff::default()
    };
    for index in 1..=lines {
        diff.lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old: None,
            new: Some(index),
            text: format!(
                "line{index} starts {} and ends-{index}-END",
                "and goes on ".repeat(14)
            ),
        });
    }
    diff
}

/// The preview's rows below its title, at `width` by `height`.
fn diff_rows(state: &mut ClientShellState, width: u16, height: u16) -> Vec<String> {
    let frame = state.compose(width, height).expect("frame");
    let diff = state.hits.changes_preview;
    assert!(!diff.is_empty(), "the preview is drawn at {width}x{height}");
    (diff.y + 1..diff.bottom())
        .map(|y| {
            (diff.x..diff.right())
                .map(|x| {
                    frame.cells[y as usize * frame.width as usize + x as usize]
                        .symbol
                        .as_str()
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_long_diff_line_wraps_onto_rows_with_a_blank_gutter_and_scrolls_by_rows() {
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        long_diff(1, false),
    );
    let screen = diff_rows(&mut state, WIDE.0, WIDE.1);
    let first = screen
        .iter()
        .position(|row| row.contains("+line1 starts"))
        .unwrap_or_else(|| panic!("{}", screen.join("\n")));
    let end = screen
        .iter()
        .position(|row| row.contains("ends-1-END"))
        .unwrap_or_else(|| panic!("the line's end is drawn:\n{}", screen.join("\n")));
    assert!(end > first, "{}", screen.join("\n"));
    // Each row: a gutter of two numbers and a marker, seven columns, then the text. The rows'
    // texts joined give the whole line back, nothing cut.
    let first_row: Vec<char> = screen[first].chars().collect();
    assert_eq!(first_row[..7].iter().collect::<String>(), "    1 +");
    let mut parts = vec![first_row[7..].iter().collect::<String>()];
    for row in &screen[first + 1..=end] {
        let row: Vec<char> = row.chars().collect();
        assert_eq!(
            row[..7].iter().collect::<String>(),
            "       ",
            "a continuation's gutter is blank"
        );
        let text: String = row[7..].iter().collect();
        assert!(
            !text.starts_with(' '),
            "a continuation never starts with the space it broke at: {text:?}"
        );
        parts.push(text);
    }
    let parts: Vec<_> = parts.iter().map(|part| part.trim_end()).collect();
    assert_eq!(parts.join(" "), long_diff(1, false).lines[1].text);

    // G in the preview goes to its last row, counted in rows, not lines, and the cap's note
    // still shows below it.
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        long_diff(30, true),
    );
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    frame_at(&mut state, WIDE);
    press(&mut state, b"G");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains("ends-30-END"), "{screen}");
    assert!(screen.contains("diff cut at 31 lines"), "{screen}");
    assert!(!screen.contains("line1 starts"), "{screen}");
    let scroll = changes_of(&state).diff_scroll;
    assert!(
        scroll > 31,
        "scrolled {scroll} rows: more than the diff's 31 lines, since each wraps"
    );
    // ctrl+u and ctrl+d scroll half a page, from the list too.
    press(&mut state, b"\x1b");
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    let page = state.hits.changes_diff_height;
    press(&mut state, b"\x15");
    assert_eq!(changes_of(&state).diff_scroll, scroll - (page - 1) / 2 - 1);
    press(&mut state, b"\x04");
    frame_at(&mut state, WIDE);
    assert_eq!(changes_of(&state).diff_scroll, scroll);
    // Moving to another file starts its preview at the top.
    press(&mut state, b"j");
    assert_eq!(changes_of(&state).diff_scroll, 0);
}

/// The panel opened on `sets()` with a long diff for its first file, drawn once so the
/// preview's height is known; returns it with half that page, as `d` and `u` scroll it.
fn half_page_ready() -> (ClientShellState, usize) {
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        long_diff(80, false),
    );
    frame_at(&mut state, WIDE);
    let page = state.hits.changes_diff_height.saturating_sub(1).max(1);
    let half = page / 2 + 1;
    assert!(
        state.hits.changes_diff_max_scroll >= 3 * half,
        "the diff is long enough to scroll"
    );
    (state, half)
}

#[test]
fn d_and_u_scroll_the_preview_half_a_page_from_the_list_and_the_preview() {
    let (mut state, half) = half_page_ready();
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    let file = selected(&state);
    // From the list: the preview scrolls, the selection and the focus stay.
    press(&mut state, b"d");
    assert_eq!(changes_of(&state).diff_scroll, half);
    press(&mut state, b"d");
    assert_eq!(changes_of(&state).diff_scroll, 2 * half);
    press(&mut state, b"u");
    assert_eq!(changes_of(&state).diff_scroll, half);
    press(&mut state, b"u");
    press(&mut state, b"u");
    assert_eq!(changes_of(&state).diff_scroll, 0, "u stops at the top");
    assert_eq!(selected(&state), file);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    // ctrl+d and ctrl+u still do the same.
    press(&mut state, b"\x04");
    assert_eq!(changes_of(&state).diff_scroll, half);
    press(&mut state, b"\x15");
    assert_eq!(changes_of(&state).diff_scroll, 0);

    // Inside the file: the same, the preview keeping the keys.
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    press(&mut state, b"d");
    press(&mut state, b"d");
    assert_eq!(changes_of(&state).diff_scroll, 2 * half);
    press(&mut state, b"u");
    assert_eq!(changes_of(&state).diff_scroll, half);
    press(&mut state, b"\x04");
    assert_eq!(changes_of(&state).diff_scroll, 2 * half);
    press(&mut state, b"\x15");
    press(&mut state, b"\x15");
    assert_eq!(changes_of(&state).diff_scroll, 0);
    // d stops at the bottom, as ctrl+d does.
    for _ in 0..200 {
        press(&mut state, b"d");
    }
    assert_eq!(
        changes_of(&state).diff_scroll,
        state.hits.changes_diff_max_scroll
    );
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    assert_eq!(selected(&state), file);

    // The list's footer names d/u where it has the room, as it named ctrl+d/ctrl+u.
    press(&mut state, b"\x1b");
    state.config.changes_width = 80;
    let screen = screen_at(&mut state, (240, 40));
    assert!(
        screen.contains(" j/k file · enter diff · / search · d/u scroll · r refresh · esc back"),
        "{screen}"
    );
}

#[test]
fn alt_d_and_alt_u_reach_a_direct_binding_not_the_preview_scroll() {
    for key in [b"\x1bd", b"\x1bu"] {
        let (mut state, _) = half_page_ready();
        state.config.keybinds.keybinds.new_workspace =
            crate::config::ActionKeybinds::direct("alt+d");
        state.config.keybinds.keybinds.new_tab = crate::config::ActionKeybinds::direct("alt+u");
        press(&mut state, b"\r");
        assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
        press(&mut state, key);
        assert_eq!(changes_of(&state).diff_scroll, 0, "alt+d/u never scroll");
        assert_eq!(
            changes_of(&state).focus,
            ChangesFocus::Off,
            "the direct binding took the keys"
        );
    }
}

#[test]
fn d_and_u_are_typed_into_the_query_and_scroll_under_a_filter() {
    let (mut state, half) = half_page_ready();
    // While the query line has the keys, d and u are text.
    press(&mut state, b"/");
    assert!(changes_of(&state).search.editing);
    typed(&mut state, "du");
    assert_eq!(changes_of(&state).search.query, "du");
    assert!(changes_of(&state).search.editing);
    assert_eq!(changes_of(&state).diff_scroll, 0);
    // ctrl+u there still clears the query.
    press(&mut state, b"\x15");
    assert!(changes_of(&state).search.query.is_empty());

    // Under a kept filter, d and u scroll as they do without one.
    typed(&mut state, "ends");
    press(&mut state, b"\r");
    assert!(changes_of(&state).filtering());
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    frame_at(&mut state, WIDE);
    let scroll = changes_of(&state).diff_scroll;
    press(&mut state, b"d");
    assert_eq!(changes_of(&state).diff_scroll, scroll + half);
    press(&mut state, b"u");
    assert_eq!(changes_of(&state).diff_scroll, scroll);
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    press(&mut state, b"d");
    assert_eq!(changes_of(&state).diff_scroll, scroll + half);
    press(&mut state, b"u");
    assert_eq!(changes_of(&state).diff_scroll, scroll);
    assert_eq!(changes_of(&state).search.query, "ends");
}

/// A frame at the bottom of a diff at the cap: 20000 lines of 200 characters in a preview 60
/// wide. Run it in release:
/// `cargo test --release --bin hall changes_frame_at_the_bottom_of_a_capped_diff -- --ignored --nocapture`.
#[test]
#[ignore = "manual Changes panel frame profile"]
fn changes_frame_at_the_bottom_of_a_capped_diff() {
    let mut diff = FileDiff {
        lines: vec![DiffLine {
            kind: DiffLineKind::Hunk,
            old: None,
            new: None,
            text: "@@ -0,0 +1,20000 @@".into(),
        }],
        ..FileDiff::default()
    };
    for index in 1..20_000 {
        let mut text = format!("{index} ");
        while text.len() < 200 {
            text.push_str("word ");
        }
        text.truncate(200);
        diff.lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old: None,
            new: Some(index),
            text,
        });
    }
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(generation, "errand:ansel-fix", "src/lib.rs", false, diff);
    press(&mut state, b"\r");
    // 126 columns: the left sidebar 26, the preview 60, the panel 40.
    state.compose(126, 40).expect("frame");
    assert_eq!(state.hits.changes_preview.width, 60);
    press(&mut state, b"G");
    state.compose(126, 40).expect("frame");
    let frames = 50;
    let start = std::time::Instant::now();
    for _ in 0..frames {
        state.compose(126, 40).expect("frame");
    }
    let per_frame = start.elapsed() / frames;
    let screen = rows(&state.compose(126, 40).expect("frame")).join("\n");
    assert!(screen.contains("19999 +"), "at the bottom:\n{screen}");
    println!("changes frame at the bottom of a capped diff: {per_frame:?}");
}

/// Frames at the top and the bottom of one minified line of 3.9 MB in a preview 60 wide. Run
/// it in release:
/// `cargo test --release --bin hall changes_frame_inside_one_very_long_line -- --ignored --nocapture`.
#[test]
#[ignore = "manual Changes panel frame profile"]
fn changes_frame_inside_one_very_long_line() {
    let diff = FileDiff {
        lines: vec![
            DiffLine {
                kind: DiffLineKind::Hunk,
                old: None,
                new: None,
                text: "@@ -0,0 +1 @@".into(),
            },
            DiffLine {
                kind: DiffLineKind::Added,
                old: None,
                new: Some(1),
                text: "var a=function(b){return b*2};".repeat(130_000),
            },
        ],
        ..FileDiff::default()
    };
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(generation, "errand:ansel-fix", "src/lib.rs", false, diff);
    press(&mut state, b"\r");
    let start = std::time::Instant::now();
    state.compose(126, 40).expect("frame");
    println!("layout and first frame: {:?}", start.elapsed());
    assert_eq!(state.hits.changes_preview.width, 60);
    let frames = 50;
    let time = |state: &mut ClientShellState| {
        let start = std::time::Instant::now();
        for _ in 0..frames {
            state.compose(126, 40).expect("frame");
        }
        start.elapsed() / frames
    };
    let top = time(&mut state);
    press(&mut state, b"G");
    state.compose(126, 40).expect("frame");
    let bottom = time(&mut state);
    let screen = rows(&state.compose(126, 40).expect("frame")).join("\n");
    assert!(!screen.contains("+var a"), "at the bottom:\n{screen}");
    assert!(screen.contains("b*2};"), "at the bottom:\n{screen}");
    println!("changes frame inside one very long line: top {top:?}, bottom {bottom:?}");
}

/// A diff of one added line per text, in the first set's first file, opened with the preview
/// focused.
fn diff_focused(texts: Vec<String>) -> ClientShellState {
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        added_diff(texts),
    );
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    state
}

/// A diff of one added line per text.
fn added_diff(texts: Vec<String>) -> FileDiff {
    let mut diff = FileDiff {
        lines: vec![DiffLine {
            kind: DiffLineKind::Hunk,
            old: None,
            new: None,
            text: format!("@@ -0,0 +1,{} @@", texts.len()),
        }],
        ..FileDiff::default()
    };
    for (index, text) in texts.into_iter().enumerate() {
        diff.lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old: None,
            new: Some(index + 1),
            text,
        });
    }
    diff
}

/// The first word of a `many.txt` line on the preview's top row.
fn top_word(rows: &[String]) -> String {
    rows[0]
        .split_whitespace()
        .map(|word| word.trim_start_matches('+'))
        .find(|word| word.starts_with('m'))
        .unwrap_or_else(|| panic!("a word at the top: {rows:?}"))
        .to_owned()
}

#[test]
fn a_resize_keeps_the_line_at_the_top_of_the_preview_there() {
    // The review's repro: 200 lines of about 150 characters, five pages down.
    let lines = (1..=200)
        .map(|n| {
            (0..21)
                .map(|k| format!("m{n}w{k}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let mut state = diff_focused(lines);
    diff_rows(&mut state, 160, 40);
    for _ in 0..5 {
        press(&mut state, b" ");
        diff_rows(&mut state, 160, 40);
    }
    let rows = diff_rows(&mut state, 160, 40);
    let mut word = top_word(&rows);
    assert!(changes_of(&state).diff_scroll > 100, "{rows:?}");
    // The word at the top before each resize is on the top row after it.
    for (width, height) in [(250, 40), (160, 40), (100, 30), (130, 40)] {
        let rows = diff_rows(&mut state, width, height);
        assert!(
            rows[0]
                .split_whitespace()
                .any(|w| w.trim_start_matches('+') == word),
            "{word} stays at the top at {width} columns: {:?}",
            rows[0]
        );
        word = top_word(&rows);
    }
}

#[test]
fn the_preview_keeps_its_place_between_the_list_and_the_preview() {
    let lines = (1..=200)
        .map(|n| {
            (0..21)
                .map(|k| format!("m{n}w{k}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let mut state = diff_focused(lines);
    diff_rows(&mut state, 160, 40);
    for _ in 0..3 {
        press(&mut state, b" ");
        diff_rows(&mut state, 160, 40);
    }
    let scroll = changes_of(&state).diff_scroll;
    let word = top_word(&diff_rows(&mut state, 160, 40));
    assert!(scroll > 0);
    press(&mut state, b"\x1b");
    diff_rows(&mut state, 160, 40);
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).diff_scroll, scroll);
    assert_eq!(top_word(&diff_rows(&mut state, 160, 40)), word);
}

#[test]
fn emoji_wrap_as_drawn_so_nothing_after_them_is_cut() {
    // The review's repro: sixty hearts with the emoji selector, then a word.
    let heart = "\u{2764}\u{fe0f}";
    let thumb = "\u{1f44d}\u{1f3fd}";
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let mut state = diff_focused(vec![
        format!("hearts {} LAST-HEART-WORD", heart.repeat(60)),
        format!("thumbs {} LAST-THUMB-WORD", thumb.repeat(40)),
        format!("family {} LAST-FAMILY-WORD", family.repeat(40)),
    ]);
    // A preview 64 wide: every line wraps.
    let rows = diff_rows(&mut state, 130, 50);
    let screen = rows.join("\n");
    for word in ["LAST-HEART-WORD", "LAST-THUMB-WORD", "LAST-FAMILY-WORD"] {
        assert!(screen.contains(word), "{word}:\n{screen}");
    }
    // Each emoji drawn whole, none cut at a row's end: as many as the line has.
    for (emoji, count) in [(heart, 60), (thumb, 40), (family, 40)] {
        assert_eq!(screen.matches(emoji).count(), count, "{emoji}:\n{screen}");
    }
    // The thumbs fill their rows, two columns each, not half the width.
    let text_width = state.hits.changes_preview.width as usize - 7;
    let full = rows.iter().find(|row| row.contains(thumb)).expect("thumbs");
    assert!(
        full.matches(thumb).count() >= (text_width - "thumbs ".len()) / 2,
        "{full}"
    );
}

#[test]
fn a_row_with_lam_alef_pairs_is_drawn_to_its_end() {
    // The review's repro: each lam-alef pair is one column as a string and two as drawn.
    let pairs = ["\u{644}\u{627}"; 6].join(" ");
    let mut state = diff_focused(vec![
        format!("{pairs} END"),
        format!("arabic {pairs} LAST-ARABIC-WORD"),
    ]);
    let rows = diff_rows(&mut state, 135, 40);
    let screen = rows.join("\n");
    assert!(screen.contains(" END"), "{screen}");
    assert!(screen.contains("LAST-ARABIC-WORD"), "{screen}");
    assert_eq!(screen.matches("\u{644}\u{627}").count(), 12, "{screen}");
}

#[test]
fn the_bottom_of_one_very_long_line_shows_its_last_words() {
    let words: Vec<String> = (0..20_000).map(|k| format!("t{k}")).collect();
    let mut state = diff_focused(vec![words.join(" ")]);
    diff_rows(&mut state, 135, 40);
    press(&mut state, b"G");
    let rows = diff_rows(&mut state, 135, 40);
    let tokens: Vec<&str> = rows.iter().flat_map(|row| row.split_whitespace()).collect();
    // The rows in view, in order, are the line's last words, every one of them.
    let last = &words[words.len() - tokens.len() + 1..];
    assert_eq!(tokens.last().copied(), Some("t19999"), "{rows:?}");
    assert_eq!(
        &tokens[1..],
        last.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn an_older_server_without_the_pane_list_scans_the_snapshot_s_folders() {
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    let mut snapshot = super::reeve_tree::hall_dev_snapshot();
    snapshot.panes[0].cwd = Some("/r/site".into());
    snapshot.panes[1].foreground_cwd = Some("/r/hall".into());
    snapshot.panes[1].cwd = Some("/r/hall.worktrees/x".into());
    state.set_snapshot(Box::new(snapshot));
    // The welcome's method list, as a server from before the Changes view sends it.
    state.set_endpoint_methods(Some(vec!["pane.focus".into(), "worktree.list".into()]));
    frame_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    assert!(
        !open.actions.iter().any(|action| matches!(
            action,
            ClientShellAction::Endpoint { request, .. }
                if matches!(request.method, crate::api::schema::Method::PaneList(_))
        )),
        "no pane.list to a server that does not take it"
    );
    let scan = scans(&open.actions);
    assert_eq!(scan.len(), 1, "the snapshot serves at once");
    assert_eq!(
        scan[0].folders,
        vec![
            PathBuf::from("/r/site"),
            PathBuf::from("/r/hall"),
            PathBuf::from("/r/hall.worktrees/x"),
        ]
    );
    assert!(changes_of(&state).loading);
    // No word of a failed pane read: the listing's own note only (it names no work).
    assert!(
        changes_of(&state)
            .note
            .as_deref()
            .is_none_or(|note| !note.contains("panes")),
        "{:?}",
        changes_of(&state).note
    );
}

#[test]
fn shift_g_is_g_however_the_terminal_sends_it() {
    // Legacy `G`, the kitty protocol's report-all-keys `g` with shift and the shifted key as
    // the alternate, and with shift alone: each goes to the last file, never the first.
    for bytes in [
        b"G".as_slice(),
        b"\x1b[103:71;2u".as_slice(),
        b"\x1b[103;2u".as_slice(),
    ] {
        let mut state = opened();
        press(&mut state, b"j");
        let last = press(&mut state, bytes);
        assert!(pane_inputs(&last).is_empty(), "{bytes:?}");
        assert_eq!(
            (
                changes_of(&state).selected_set,
                changes_of(&state).selected_file
            ),
            (1, 1),
            "{bytes:?}"
        );
        // And in the preview, to the bottom of the diff.
        let mut state = diff_focused((0..80).map(|n| format!("line {n}")).collect());
        frame_at(&mut state, WIDE);
        let max = state.hits.changes_diff_max_scroll;
        assert!(max > 0);
        press(&mut state, bytes);
        assert_eq!(changes_of(&state).diff_scroll, max, "{bytes:?}");
    }
    // The other letters fold shift the same way: shift+j, shift+n and shift+r are not j, n
    // or r, as legacy `J`, `N` and `R` are not.
    for (shifted, legacy) in [
        (b"\x1b[106:74;2u".as_slice(), b"J".as_slice()),
        (b"\x1b[110:78;2u".as_slice(), b"N".as_slice()),
        (b"\x1b[114;2u".as_slice(), b"R".as_slice()),
    ] {
        for bytes in [shifted, legacy] {
            let mut state = opened();
            let outcome = press(&mut state, bytes);
            assert_eq!(changes_of(&state).selected_file, 0, "{bytes:?}");
            assert!(scans(&outcome.actions).is_empty(), "{bytes:?}");
            assert_eq!(changes_of(&state).focus, ChangesFocus::List, "{bytes:?}");
        }
    }
}

fn mouse_at(kind: MouseEventKind, (column, row): (u16, u16)) -> RawInputEvent {
    RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })
}

/// A point inside the panel, below its file rows.
fn in_panel(state: &ClientShellState) -> (u16, u16) {
    let panel = state.hits.changes_panel;
    assert!(!panel.is_empty());
    (panel.x + panel.width / 2, panel.bottom() - 2)
}

#[test]
fn a_selection_released_over_the_panel_finishes_and_copies() {
    let mut state = opened();
    press(&mut state, b"\x1b");
    frame_at(&mut state, WIDE);
    let pane = state.hits.panes[0].clone();
    let start = (pane.inner_rect.x, pane.inner_rect.y);
    state.handle_raw_events(vec![mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        start,
    )]);
    assert!(state.selection.is_some());
    let drag = state.handle_raw_events(vec![
        mouse_at(
            MouseEventKind::Drag(MouseButton::Left),
            (start.0 + 2, start.1),
        ),
        mouse_at(MouseEventKind::Drag(MouseButton::Left), in_panel(&state)),
    ]);
    assert!(drag.repaint);
    assert!(state
        .selection
        .as_ref()
        .is_some_and(crate::selection::Selection::is_visible));
    let release = state.handle_raw_events(vec![mouse_at(
        MouseEventKind::Up(MouseButton::Left),
        in_panel(&state),
    )]);
    assert!(
        state.selection.is_none(),
        "the release finishes the selection"
    );
    assert!(
        release.actions.iter().any(|action| matches!(
            action,
            ClientShellAction::Endpoint { request, .. }
                if matches!(&request.method, crate::api::schema::Method::PaneSelectionRead(params)
                    if params.pane_id == pane.pane_id)
        )),
        "the selection is read to copy it: {:?}",
        release.actions
    );
    // The panel kept out of it.
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    assert_eq!(changes_of(&state).selected_file, 0);
}

#[test]
fn a_pane_s_own_mouse_gets_its_release_over_the_panel() {
    let mut state = opened();
    press(&mut state, b"\x1b");
    let mut pane_surface = surface();
    pane_surface.panes[0].mouse_reporting = true;
    state.set_pane_surface(pane_surface);
    frame_at(&mut state, WIDE);
    let pane = state.hits.panes[0].clone();
    let start = (pane.inner_rect.x + 1, pane.inner_rect.y);
    state.handle_raw_events(vec![mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        start,
    )]);
    assert!(state.pane_mouse_gesture.is_some());
    let release = state.handle_raw_events(vec![
        mouse_at(MouseEventKind::Drag(MouseButton::Left), in_panel(&state)),
        mouse_at(MouseEventKind::Up(MouseButton::Left), in_panel(&state)),
    ]);
    let kinds: Vec<_> = release
        .requests
        .iter()
        .flat_map(|request| match request {
            ClientMessage::ClientShellPaneInput { events, .. } => events
                .iter()
                .filter_map(|event| match event {
                    ClientPaneInputEvent::Mouse { kind, .. } => Some(*kind),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert!(
        kinds.contains(&crate::protocol::ClientMouseKind::Up(
            crate::protocol::ClientMouseButton::Left
        )),
        "the pane gets its release: {kinds:?}"
    );
    assert!(state.pane_mouse_gesture.is_none());
    // So the next click in the pane reaches it.
    let click = state.handle_raw_events(vec![mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        start,
    )]);
    assert!(!click.requests.is_empty());
}

#[test]
fn a_drag_that_starts_on_the_panel_stays_the_panel_s() {
    let mut state = opened();
    press(&mut state, b"\x1b");
    frame_at(&mut state, WIDE);
    let pane = state.hits.panes[0].clone();
    let (rect, _) = state.hits.changes_file_rows[1];
    state.handle_raw_events(vec![mouse_at(
        MouseEventKind::Down(MouseButton::Left),
        (rect.x + 5, rect.y),
    )]);
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    // Dragged out over the preview and the pane and released there: no selection starts, no
    // pane hears of it.
    let out = (pane.inner_rect.x + 1, pane.inner_rect.y);
    let drag = state.handle_raw_events(vec![
        mouse_at(MouseEventKind::Drag(MouseButton::Left), out),
        mouse_at(MouseEventKind::Up(MouseButton::Left), out),
    ]);
    assert!(state.selection.is_none());
    assert!(drag.requests.is_empty());
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    // The release ended it: the next drag, of a press elsewhere, is not the panel's.
    assert!(!changes_of(&state).mouse_press);
}

// The search (`/`).

fn diff_lines(lines: &[(DiffLineKind, &str)]) -> FileDiff {
    let mut new = 0;
    FileDiff {
        lines: lines
            .iter()
            .map(|(kind, text)| {
                new += usize::from(*kind != DiffLineKind::Hunk);
                DiffLine {
                    kind: *kind,
                    old: None,
                    new: (*kind != DiffLineKind::Hunk).then_some(new),
                    text: (*text).into(),
                }
            })
            .collect(),
        ..FileDiff::default()
    }
}

/// An errand's set with two committed files and one uncommitted, and a folder's set of two.
fn search_sets() -> Vec<ChangeSet> {
    let mut errand = set(
        "errand:ansel-fix",
        Some("ansel"),
        "hall: ansel-fix, 2 commits",
        Some("working"),
    );
    errand.copy = Some(ChangeSource::Worktree {
        root: PathBuf::from("/r/hall.worktrees/ansel-fix"),
        head: "HEAD".into(),
    });
    errand.files = vec![
        file_of("src/lib.rs", false),
        file_of("src/main.rs", false),
        file_of("src/lib.rs", true),
    ];
    let mut site = set("folder:/r/site", None, "site: uncommitted", None);
    site.files = vec![
        file_of("index.html", false),
        file_of("search/page.css", false),
    ];
    vec![errand, site]
}

/// The diff of each file of `search_sets`. The committed `src/lib.rs` holds "needle" three
/// times in its changed lines, and once more in a context line and its hunk header, which do
/// not count.
fn search_diff(path: &str, uncommitted: bool) -> FileDiff {
    use DiffLineKind::{Added, Context, Hunk, Removed};
    match (path, uncommitted) {
        ("src/lib.rs", false) => diff_lines(&[
            (Hunk, "@@ -1,2 +1,2 @@ fn needle()"),
            (Context, "let needle = 0;"),
            (Removed, "old Needle"),
            (Added, "new needle here needle"),
        ]),
        ("src/main.rs", _) => diff_lines(&[(Hunk, "@@ -0,0 +1 @@"), (Added, "fn main() {}")]),
        ("src/lib.rs", true) => diff_lines(&[(Hunk, "@@ -0,0 +1 @@"), (Added, "needle in copy")]),
        ("index.html", _) => diff_lines(&[(Hunk, "@@ -0,0 +1 @@"), (Added, "<p>nothing</p>")]),
        _ => diff_lines(&[(Hunk, "@@ -0,0 +1 @@"), (Added, "body {}")]),
    }
}

fn index_requests(outcome: &ClientShellInput) -> Vec<crate::client::changes::ChangesIndexRequest> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::ChangesIndex(request) => Some(request.clone()),
            _ => None,
        })
        .collect()
}

/// Answers an index request as the reader would: each asked file's diff and lines, set by set.
fn answer_index(
    state: &mut ClientShellState,
    request: &crate::client::changes::ChangesIndexRequest,
) {
    for set in &request.sets {
        let files = set
            .parts
            .iter()
            .flat_map(|(_, files)| files)
            .map(|file| {
                let diff = search_diff(&file.path, file.uncommitted);
                crate::client::changes::IndexedFile {
                    path: file.path.clone(),
                    uncommitted: file.uncommitted,
                    index: crate::client::changes::FileIndex::new(&diff),
                    diff,
                }
            })
            .collect();
        state.receive_changes_index(request.generation, &set.set_key, files);
    }
}

fn typed(state: &mut ClientShellState, text: &str) {
    for character in text.chars() {
        press(state, character.to_string().as_bytes());
    }
}

fn panel_text(state: &mut ClientShellState) -> String {
    let screen = rows(&frame_at(state, WIDE));
    let x = state.hits.changes_panel.x as usize;
    screen
        .iter()
        .map(|row| row.chars().skip(x).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn selected(state: &ClientShellState) -> (usize, usize) {
    (
        changes_of(state).selected_set,
        changes_of(state).selected_file,
    )
}

/// The panel opened on `search_sets`, the first file's diff read, and `/` pressed: returns it
/// with the index request `/` made.
fn searching() -> (
    ClientShellState,
    crate::client::changes::ChangesIndexRequest,
) {
    let (mut state, generation) = opened_with(search_sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        search_diff("src/lib.rs", false),
    );
    let slash = press(&mut state, b"/");
    assert!(changes_of(&state).search.editing);
    let requests = index_requests(&slash);
    assert_eq!(requests.len(), 1, "the first / reads the files once");
    (state, requests.into_iter().next().unwrap())
}

#[test]
fn slash_reads_each_set_once_leaving_out_the_diffs_already_read() {
    let (mut state, request) = searching();
    let asked: Vec<_> = request
        .sets
        .iter()
        .map(|set| {
            let parts: Vec<_> = set
                .parts
                .iter()
                .map(|(source, files)| {
                    let paths: Vec<_> = files
                        .iter()
                        .map(|f| (f.path.clone(), f.uncommitted))
                        .collect();
                    (source.clone(), paths)
                })
                .collect();
            (set.set_key.clone(), parts)
        })
        .collect();
    let hall = ChangeSource::Worktree {
        root: PathBuf::from("/r/hall"),
        head: "HEAD".into(),
    };
    let copy = ChangeSource::Worktree {
        root: PathBuf::from("/r/hall.worktrees/ansel-fix"),
        head: "HEAD".into(),
    };
    assert_eq!(
        asked,
        vec![
            (
                "errand:ansel-fix".to_owned(),
                vec![
                    (hall.clone(), vec![("src/main.rs".to_owned(), false)]),
                    (copy, vec![("src/lib.rs".to_owned(), true)]),
                ]
            ),
            (
                "folder:/r/site".to_owned(),
                vec![(
                    hall,
                    vec![
                        ("index.html".to_owned(), false),
                        ("search/page.css".to_owned(), false)
                    ]
                )]
            ),
        ],
        "one git diff per part, the file read already left out"
    );
    // The lines of the file read already count against what the search keeps in all.
    assert_eq!(
        request.budget,
        crate::client::changes::MAX_INDEX_BYTES
            - crate::client::changes::resident_bytes(&search_diff("src/lib.rs", false))
    );
    // Typing, a second /, Enter and Esc never read git again.
    for keys in [b"n".as_slice(), b"e", b"\r", b"/", b"\x7f", b"\x1b", b"/"] {
        let outcome = press(&mut state, keys);
        assert!(index_requests(&outcome).is_empty(), "{keys:?}");
        assert!(scans(&outcome.actions).is_empty(), "{keys:?}");
    }
}

#[test]
fn typing_filters_names_at_once_and_lines_as_they_are_read() {
    let (mut state, request) = searching();
    typed(&mut state, "needle");
    // The file read before `/` is indexed already; the rest are still being read.
    let panel = panel_text(&mut state);
    assert!(panel.contains("│ Changes  1 file matches"), "{panel}");
    assert!(panel.contains("/ needle"), "{panel}");
    assert!(panel.contains("indexing…"), "{panel}");
    assert!(panel.contains("3 hits"), "{panel}");
    assert!(!panel.contains("src/main.rs"), "{panel}");
    assert!(!panel.contains("site: uncommitted"), "{panel}");
    // The cursor stands at the query's end.
    let frame = frame_at(&mut state, WIDE);
    let cursor = frame.cursor.expect("the query line's cursor");
    assert_eq!(cursor.x, state.hits.changes_panel.x + 1 + 3 + 6);

    answer_index(&mut state, &request);
    let panel = panel_text(&mut state);
    assert!(panel.contains("│ Changes  2 files match"), "{panel}");
    assert!(!panel.contains("indexing…"), "{panel}");
    let lines: Vec<&str> = panel.lines().collect();
    let row = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not in:\n{panel}"))
    };
    assert!(
        lines[row("M src/lib.rs")].trim_end().ends_with("3 hits"),
        "{panel}"
    );
    // The copy's uncommitted sub-group is searched too, under its heading.
    let heading = row("│    uncommitted");
    assert!(lines[heading + 1].contains("src/lib.rs"), "{panel}");
    assert!(lines[heading + 1].trim_end().ends_with("1 hit"), "{panel}");
    assert!(!panel.contains("src/main.rs"), "{panel}");
    assert!(
        !panel.contains("unowned"),
        "a set with no match is left out:\n{panel}"
    );

    // Smartcase: an uppercase letter matches its case only.
    press(&mut state, b"\x15");
    typed(&mut state, "Needle");
    let panel = panel_text(&mut state);
    assert!(panel.contains("1 file matches"), "{panel}");
    assert!(panel.contains("1 hit"), "{panel}");

    // A path's match shows `name`, with no count; the folder's set comes back for it.
    press(&mut state, b"\x15");
    typed(&mut state, "search");
    let panel = panel_text(&mut state);
    assert!(panel.contains("1 file matches"), "{panel}");
    assert!(panel.contains("site: uncommitted"), "{panel}");
    let page = panel
        .lines()
        .find(|line| line.contains("search/page.css"))
        .expect("page row");
    assert!(page.trim_end().ends_with("name"), "{page:?}");
    assert_eq!(
        selected(&state),
        (1, 1),
        "the selection moves to a kept file"
    );

    // Nothing kept: the list says so and the preview has nothing to show.
    typed(&mut state, "zzz");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains("0 files match"), "{screen}");
    assert!(screen.contains("no file matches"), "{screen}");
    assert!(screen.contains("no file matches the search"), "{screen}");
}

#[test]
fn esc_clears_the_query_enter_keeps_it_and_slash_edits_it_again() {
    let (mut state, request) = searching();
    answer_index(&mut state, &request);
    typed(&mut state, "needle");
    assert!(changes_of(&state).filtering());
    // Esc in the query line clears it: every file shows again, the list has the keys.
    press(&mut state, b"\x1b");
    assert!(!changes_of(&state).search.editing);
    assert!(!changes_of(&state).filtering());
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    let panel = panel_text(&mut state);
    assert!(
        panel.contains("src/main.rs") && panel.contains("index.html"),
        "{panel}"
    );
    assert!(
        !panel.lines().any(|line| line.starts_with("│ / ")),
        "the query line is gone:\n{panel}"
    );

    // Enter keeps the filter; j and k then move over the kept files only.
    press(&mut state, b"/");
    typed(&mut state, "needle");
    press(&mut state, b"\r");
    assert!(!changes_of(&state).search.editing);
    assert!(changes_of(&state).filtering());
    assert_eq!(changes_of(&state).focus, ChangesFocus::List);
    let panel = panel_text(&mut state);
    assert!(panel.contains("/ needle"), "{panel}");
    assert!(panel.contains("j/k match · / edit"), "{panel}");
    assert!(frame_at(&mut state, WIDE).cursor.is_none());
    assert_eq!(selected(&state), (0, 0));
    press(&mut state, b"j");
    assert_eq!(selected(&state), (0, 2), "src/main.rs is passed over");
    press(&mut state, b"j");
    assert_eq!(selected(&state), (0, 2), "the last kept file");
    press(&mut state, b"k");
    assert_eq!(selected(&state), (0, 0));

    // `/` again edits the same query.
    press(&mut state, b"/");
    assert!(changes_of(&state).search.editing);
    press(&mut state, b"\x7f");
    assert_eq!(changes_of(&state).search.query, "needl");
    // Up and down still move over the kept files while it has the keys; j types.
    press(&mut state, b"\x1b[B");
    assert_eq!(selected(&state), (0, 2));
    press(&mut state, b"j");
    assert_eq!(changes_of(&state).search.query, "needlj");
    // Pasted text goes into the query.
    press(&mut state, b"\x15");
    press(&mut state, b"\x1b[200~nee\x1b[201~");
    assert_eq!(changes_of(&state).search.query, "nee");

    // Hiding the panel drops the query, the index and the diffs read.
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);
    assert!(changes_of(&state).search.query.is_empty());
    assert!(changes_of(&state).search.index_is_empty());
    assert!(changes_of(&state).diffs.is_empty());
}

#[test]
fn n_and_shift_n_go_through_the_matches_of_every_kept_file_and_round() {
    let (mut state, request) = searching();
    answer_index(&mut state, &request);
    typed(&mut state, "needle");
    press(&mut state, b"\r");
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    let current = |state: &ClientShellState| changes_of(state).search.current;
    // Selected under the filter, the file's first match is where the preview starts.
    assert_eq!(current(&state), Some((0, 0, 2)));
    press(&mut state, b"n");
    assert_eq!(current(&state), Some((0, 0, 3)));
    let to_copy = press(&mut state, b"n");
    assert_eq!(current(&state), Some((0, 2, 1)));
    assert_eq!(selected(&state), (0, 2));
    assert!(diff_paths(&to_copy).is_empty(), "the index read its diff");
    press(&mut state, b"n");
    assert_eq!(current(&state), Some((0, 0, 2)), "round to the first");
    press(&mut state, b"N");
    assert_eq!(
        current(&state),
        Some((0, 2, 1)),
        "and back round to the last"
    );
    // Kitty's report-all-keys shift+n is N too.
    press(&mut state, b"\x1b[110;2u");
    assert_eq!(current(&state), Some((0, 0, 3)));
    // Without a filter, n and p step through the files as before.
    press(&mut state, b"/");
    press(&mut state, b"\x1b");
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    let at = selected(&state);
    press(&mut state, b"n");
    assert_ne!(selected(&state), at);
    assert_eq!(current(&state), None);
}

#[test]
fn a_selected_file_s_preview_starts_at_its_first_match_marked() {
    let mut texts: Vec<String> = (0..200).map(|n| format!("plain line {n}")).collect();
    texts[120] = "here is the 漢字 needle 漢字".into();
    let mut state = diff_focused(texts);
    press(&mut state, b"\x1b");
    // The diff read already is indexed at once; the other files are left being read.
    assert_eq!(index_requests(&press(&mut state, b"/")).len(), 1);
    press(&mut state, "\x1b[200~漢字 needle\x1b[201~".as_bytes());
    assert_eq!(changes_of(&state).search.query, "漢字 needle");
    let frame = frame_at(&mut state, WIDE);
    let screen = rows(&frame);
    let preview = state.hits.changes_preview;
    // The match's line, the diff's 122nd row, two rows below the top.
    assert_eq!(changes_of(&state).diff_scroll, 119, "scrolled to the match");
    assert_eq!(changes_of(&state).diff_target, None, "and that is done");
    let top = (preview.y + 1) as usize;
    assert!(screen[top + 2].contains("needle"), "{}", screen.join("\n"));
    let at = (top..top + 4)
        .find(|&y| screen[y].contains("needle"))
        .unwrap_or_else(|| panic!("the match near the top:\n{}", screen.join("\n")));
    // Each cell of the match is marked, both cells of a wide character too; nothing else.
    let width = frame.width as usize;
    let row = &frame.cells[at * width..(at + 1) * width];
    let palette = &state.config.palette;
    let mark = crate::protocol::color_to_u32(palette.yellow);
    let marked: String = row
        .iter()
        .filter(|cell| cell.bg == mark)
        .map(|cell| cell.symbol.as_str())
        .collect();
    // A wide character's second cell is its blank continuation, marked with it.
    assert_eq!(marked, "漢 字  needle", "{:?}", screen[at]);
    let wide = row.iter().position(|cell| cell.symbol == "漢").unwrap();
    assert_eq!(row[wide + 1].bg, mark, "the wide character's second cell");
    assert_ne!(row[wide - 1].bg, mark);
}

/// A full search over the index at its caps: four sets of 1000 files, each part read to the
/// 4 MB a diff may have, 4 KB of changed lines a file, 16 MB in all. Run it in release:
/// `cargo test --release --bin hall changes_search_over_a_capped_index -- --ignored --nocapture`.
#[test]
#[ignore = "manual Changes panel search profile"]
fn changes_search_over_a_capped_index() {
    let words = [
        "alpha", "beta", "gamma", "delta", "render", "layout", "Needle", "frame", "buffer",
    ];
    let mut sets = Vec::new();
    for set_index in 0..4 {
        let mut set = set(
            &format!("folder:/r/s{set_index}"),
            None,
            &format!("s{set_index}: uncommitted"),
            None,
        );
        set.files = (0..1000)
            .map(|file| file_of(&format!("src/m{set_index}/file_{file}.rs"), false))
            .collect();
        sets.push(set);
    }
    let (mut state, generation) = opened_with(sets.clone());
    let slash = press(&mut state, b"/");
    let request = index_requests(&slash).pop().expect("index request");
    let mut corpus = 0;
    let start = std::time::Instant::now();
    let mut memory = 0;
    for set in &request.sets {
        let files: Vec<_> = set
            .parts
            .iter()
            .flat_map(|(_, files)| files)
            .enumerate()
            .map(|(n, file)| {
                let mut lines = vec![(DiffLineKind::Hunk, "@@ -1,50 +1,50 @@".to_owned())];
                let mut size = 0;
                let mut k = n;
                while size < 4096 {
                    let text: String = (0..10)
                        .map(|w| words[(k + w * 7) % words.len()])
                        .collect::<Vec<_>>()
                        .join(" ");
                    k += 1;
                    size += text.len() + 1;
                    let kind = if k % 2 == 0 {
                        DiffLineKind::Added
                    } else {
                        DiffLineKind::Removed
                    };
                    lines.push((kind, text));
                }
                corpus += size;
                let refs: Vec<_> = lines.iter().map(|(k, t)| (*k, t.as_str())).collect();
                let diff = diff_lines(&refs);
                let index = crate::client::changes::FileIndex::new(&diff);
                memory += index.size();
                crate::client::changes::IndexedFile {
                    path: file.path.clone(),
                    uncommitted: false,
                    index,
                    diff,
                }
            })
            .collect();
        state.receive_changes_index(generation, &set.set_key, files);
    }
    println!(
        "indexed {} MB of changed lines in {:?}, the index {} MB",
        corpus >> 20,
        start.elapsed(),
        memory >> 20
    );
    let corpus = state.changes.search_corpus();
    let time = |query: &str, narrow: Option<&crate::client::changes::SearchHits>| {
        let needle = crate::client::changes::Needle::new(query).unwrap();
        let runs = 10;
        let start = std::time::Instant::now();
        let mut found = None;
        for _ in 0..runs {
            found = crate::client::changes::search(&corpus, &needle, narrow, &|| false);
        }
        (start.elapsed() / runs, found.unwrap())
    };
    for query in ["needle", "Needle", "e", "zzzz", "file_99", "render"] {
        let (full, (_, matched)) = time(query, None);
        println!("full search {query:?}: {full:?}, {matched} files match");
    }
    // A query that extends the last looks only through the files whose lines held that one.
    let (_, (render, _)) = time("render", None);
    let (narrowed, (_, matched)) = time("render l", Some(&render));
    println!("\"render l\" narrowed from \"render\": {narrowed:?}, {matched} files match");
    let (_, (zz, _)) = time("zz", None);
    let (narrowed, _) = time("zzz", Some(&zz));
    println!("\"zzz\" narrowed from \"zz\" (no file): {narrowed:?}");
    // What a key costs the UI thread when the search is too big for it: the bytes counted, the
    // search queued for a thread of its own.
    let keys = "render layout";
    let start = std::time::Instant::now();
    let mut queued = 0;
    for character in keys.chars() {
        let outcome = press(&mut state, character.to_string().as_bytes());
        queued += outcome
            .actions
            .iter()
            .filter(|action| matches!(action, ClientShellAction::ChangesSearch(_)))
            .count();
    }
    println!(
        "a key on the UI thread, typing {keys:?}: {:?}, {queued} of {} searches off it",
        start.elapsed() / keys.len() as u32,
        keys.len()
    );
}

#[test]
fn a_search_too_big_for_a_key_runs_off_the_ui_thread_and_only_the_latest_lands() {
    // One file whose changed lines are past what a key searches itself.
    let texts: Vec<String> = (0..40_000)
        .map(|n| format!("line {n} of a long file with a word"))
        .collect();
    let mut state = diff_focused(texts);
    // The other files are read, and hold nothing.
    for request in index_requests(&press(&mut state, b"/")) {
        for set in &request.sets {
            state.receive_changes_index(request.generation, &set.set_key, Vec::new());
        }
    }
    let first = press(&mut state, b"w");
    let request = first
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::ChangesSearch(request) => Some(request.clone()),
            _ => None,
        })
        .expect("the search runs off the UI thread");
    assert!(changes_of(&state).search.searching);
    let panel = panel_text(&mut state);
    assert!(panel.contains("searching…"), "{panel}");
    // A newer key overtakes it: the older search's hits never land, and it stops.
    let second = press(&mut state, b"o");
    let newer = second
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::ChangesSearch(request) => Some(request.clone()),
            _ => None,
        })
        .expect("the newer search");
    let stale = || request.latest.load(std::sync::atomic::Ordering::Relaxed) != request.generation;
    assert!(stale(), "the older search sees it is overtaken");
    assert!(
        crate::client::changes::search(&request.corpus, &request.needle, None, &stale).is_none()
    );
    let (hits, matched) =
        crate::client::changes::search(&request.corpus, &request.needle, None, &|| false).unwrap();
    assert_eq!(
        state.receive_changes_search(request.generation, hits, matched),
        (false, None)
    );
    let (hits, matched) = crate::client::changes::search(
        &newer.corpus,
        &newer.needle,
        newer.narrow.as_deref(),
        &|| false,
    )
    .unwrap();
    assert_eq!(matched, 1);
    let (repaint, _) = state.receive_changes_search(newer.generation, hits, matched);
    assert!(repaint);
    assert!(!changes_of(&state).search.searching);
    let panel = panel_text(&mut state);
    assert!(panel.contains("40000 hits"), "{panel}");
    assert!(!panel.contains("searching…"), "{panel}");
    // The preview went to the first match once the hits came.
    assert_eq!(changes_of(&state).search.current, Some((0, 0, 1)));
}

/// The search's request to run off the UI thread, among a key's actions.
fn search_request(
    outcome: &ClientShellInput,
) -> Option<crate::client::changes::ChangesSearchRequest> {
    outcome.actions.iter().find_map(|action| match action {
        ClientShellAction::ChangesSearch(request) => Some(request.clone()),
        _ => None,
    })
}

#[test]
fn a_scan_keeps_a_file_kept_by_its_lines_selected_while_its_set_is_read_again() {
    let (mut state, request) = searching();
    answer_index(&mut state, &request);
    typed(&mut state, "needle");
    press(&mut state, b"\r");
    // The copy's src/lib.rs: kept by its lines only, its path does not hold the query.
    press(&mut state, b"j");
    assert_eq!(selected(&state), (0, 2));
    assert_eq!(changes_of(&state).search.current, Some((0, 2, 1)));
    // `r`: the scan finds a new file before it, and one whose path holds the query.
    let refresh = press(&mut state, b"r");
    let scan = answer_pane_list(&mut state, &refresh, &[]);
    let mut sets = search_sets();
    sets[0].files.insert(0, file_of("src/a_new.rs", false));
    sets[1].files.push(file_of("needle_path.txt", false));
    state.receive_changes_scan(scan.generation, sets);
    // While the sets are read again, the file stays, selected at its new place, and so does
    // the match last gone to.
    let index = state.take_changes_index().expect("the sets are read again");
    assert!(changes_of(&state).search.indexing());
    assert_eq!(selected(&state), (0, 3));
    assert_eq!(changes_of(&state).search.current, Some((0, 3, 1)));
    assert!(changes_of(&state).shown(0, 3));
    assert!(
        changes_of(&state).shown(0, 1),
        "the committed src/lib.rs too"
    );
    let panel = panel_text(&mut state);
    assert!(panel.contains("3 files match"), "{panel}");
    assert!(panel.contains("needle_path.txt"), "{panel}");
    // The sets' lines come: the selection and the match stay.
    answer_index(&mut state, &index);
    assert!(!changes_of(&state).search.indexing());
    assert_eq!(selected(&state), (0, 3));
    assert_eq!(changes_of(&state).search.current, Some((0, 3, 1)));
    assert_eq!(changes_of(&state).search.matched, 3);
    // A file no longer listed drops out with the next scan.
    let refresh = press(&mut state, b"r");
    let scan = answer_pane_list(&mut state, &refresh, &[]);
    let mut sets = search_sets();
    sets[0].files.remove(0);
    state.receive_changes_scan(scan.generation, sets);
    assert_eq!(changes_of(&state).search.matched, 1);
    assert_eq!(selected(&state), (0, 1), "the copy's src/lib.rs, moved up");
}

#[test]
fn a_first_key_shows_the_names_that_hold_it_until_the_lines_are_searched() {
    let texts: Vec<String> = (0..40_000)
        .map(|n| format!("line {n} with a logo in it"))
        .collect();
    let mut state = diff_focused(texts);
    for request in index_requests(&press(&mut state, b"/")) {
        for set in &request.sets {
            state.receive_changes_index(request.generation, &set.set_key, Vec::new());
        }
    }
    let pasted = press(&mut state, b"\x1b[200~logo\x1b[201~");
    let request = search_request(&pasted).expect("the lines are searched off the UI thread");
    // Both assets/logo.png show at once, by name; nothing says no file matches.
    assert_eq!(changes_of(&state).search.matched, 2);
    let panel = panel_text(&mut state);
    assert!(panel.contains("2 files match"), "{panel}");
    assert!(!panel.contains("no file matches"), "{panel}");
    assert_eq!(panel.matches("assets/logo.png").count(), 2, "{panel}");
    // The lines' hits come and join them.
    let (hits, matched) = crate::client::changes::search(
        &request.corpus,
        &request.needle,
        request.narrow.as_deref(),
        &|| false,
    )
    .unwrap();
    state.receive_changes_search(request.generation, hits, matched);
    let panel = panel_text(&mut state);
    assert!(panel.contains("3 files match"), "{panel}");
    assert!(panel.contains("40000 hits"), "{panel}");
    // A key that extends the query keeps the files whose lines held the last one meanwhile.
    let key = press(&mut state, b" ");
    assert!(search_request(&key).is_some());
    assert!(changes_of(&state).shown(0, 0));
}

#[test]
fn under_a_filter_a_set_says_how_many_of_its_files_it_keeps() {
    let (mut state, request) = searching();
    answer_index(&mut state, &request);
    let panel = panel_text(&mut state);
    assert!(panel.contains("working · 3 files +3 -0"), "{panel}");
    typed(&mut state, "needle");
    let panel = panel_text(&mut state);
    assert!(panel.contains("working · 2 of 3 files +2 -0"), "{panel}");
    assert!(!panel.contains("3 files +3"), "{panel}");
}

#[test]
fn files_whose_lines_could_not_be_read_are_counted_under_the_filter() {
    let (mut state, mut request) = searching();
    // The reader leaves index.html out (past what its part reads, or a failed read).
    for set in &mut request.sets {
        for (_, files) in &mut set.parts {
            files.retain(|file| file.path != "index.html");
        }
    }
    answer_index(&mut state, &request);
    typed(&mut state, "needle");
    let panel = panel_text(&mut state);
    let lines: Vec<&str> = panel.lines().collect();
    assert!(
        lines[2].contains("content of 1 file not searched"),
        "under the query line:\n{panel}"
    );
    // Without a filter, it is not said.
    press(&mut state, b"\x1b");
    let panel = panel_text(&mut state);
    assert!(!panel.contains("not searched"), "{panel}");
    // The file read alone for the preview is searched from then on.
    let generation = changes_of(&state).generation;
    state.receive_changes_diff(
        generation,
        "folder:/r/site",
        "index.html",
        false,
        search_diff("index.html", false),
    );
    press(&mut state, b"/");
    typed(&mut state, "needle");
    let panel = panel_text(&mut state);
    assert!(!panel.contains("not searched"), "{panel}");
}

#[test]
fn files_whose_diff_was_cut_are_counted_as_searched_only_in_part() {
    let (mut state, request) = searching();
    // The reader cuts index.html's diff and leaves search/page.css out.
    let answer = |state: &mut ClientShellState, leave_out: Option<&str>| {
        for set in &request.sets {
            let files = set
                .parts
                .iter()
                .flat_map(|(_, files)| files)
                .filter(|file| Some(file.path.as_str()) != leave_out)
                .map(|file| {
                    let mut diff = search_diff(&file.path, file.uncommitted);
                    diff.truncated = file.path == "index.html";
                    crate::client::changes::IndexedFile {
                        path: file.path.clone(),
                        uncommitted: file.uncommitted,
                        index: crate::client::changes::FileIndex::new(&diff),
                        diff,
                    }
                })
                .collect();
            state.receive_changes_index(request.generation, &set.set_key, files);
        }
    };
    answer(&mut state, Some("search/page.css"));
    typed(&mut state, "needle");
    let panel = panel_text(&mut state);
    let lines: Vec<&str> = panel.lines().collect();
    assert!(
        lines[2].contains("content of 1 file not searched"),
        "under the query line:\n{panel}"
    );
    assert!(
        lines[3].contains("content of 1 file searched in part"),
        "under the query line:\n{panel}"
    );
    // Every file read, the cut one alone is named.
    answer(&mut state, None);
    let panel = panel_text(&mut state);
    let lines: Vec<&str> = panel.lines().collect();
    assert!(
        lines[2].contains("content of 1 file searched in part"),
        "under the query line:\n{panel}"
    );
    assert!(!panel.contains("not searched"), "{panel}");
}

#[test]
fn a_narrow_panel_says_its_notes_in_short() {
    let (mut state, request) = searching();
    // The reader cuts index.html's diff and leaves search/page.css out.
    for set in &request.sets {
        let files = set
            .parts
            .iter()
            .flat_map(|(_, files)| files)
            .filter(|file| file.path != "search/page.css")
            .map(|file| {
                let mut diff = search_diff(&file.path, file.uncommitted);
                diff.truncated = file.path == "index.html";
                crate::client::changes::IndexedFile {
                    path: file.path.clone(),
                    uncommitted: file.uncommitted,
                    index: crate::client::changes::FileIndex::new(&diff),
                    diff,
                }
            })
            .collect();
        state.receive_changes_index(request.generation, &set.set_key, files);
    }
    typed(&mut state, "needle");
    // 96 columns leave the panel 30, too few for either note in full.
    let screen = rows(&frame_at(&mut state, (96, 40)));
    let panel = &state.hits.changes_panel;
    assert!(panel.width < 36, "{panel:?}");
    let x = panel.x as usize;
    let lines: Vec<String> = screen
        .iter()
        .map(|row| row.chars().skip(x).collect())
        .collect();
    let text = lines.join("\n");
    assert!(lines[2].contains(" 1 not searched"), "{text}");
    assert!(lines[3].contains(" 1 searched in part"), "{text}");
    assert!(!text.contains("content of"), "{text}");
    assert!(!text.contains('…'), "no note is cut: {text}");
}

#[test]
fn hiding_the_panel_or_a_new_scan_stops_the_read_for_the_search() {
    let (mut state, request) = searching();
    let running = |request: &crate::client::changes::ChangesIndexRequest| {
        request.latest.load(std::sync::atomic::Ordering::Relaxed) == request.ticket
    };
    assert!(running(&request));
    typed(&mut state, "needle");
    press(&mut state, b"\r");
    // `r`: the sets are scanned again, and the read of the sets before stops at once.
    let refresh = press(&mut state, b"r");
    assert!(!running(&request), "a scan stops the read before it");
    let scan = answer_pane_list(&mut state, &refresh, &[]);
    state.receive_changes_scan(scan.generation, search_sets());
    let again = state.take_changes_index().expect("the sets are read again");
    assert!(running(&again));
    // Hiding the panel stops the read too.
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);
    assert!(!running(&again), "hiding stops the read");
}

#[test]
fn a_search_sent_before_the_panel_hid_never_lands_after_it_shows_again() {
    let texts: Vec<String> = (0..40_000)
        .map(|n| format!("line {n} of a long file with a word"))
        .collect();
    // Opens the preview on the long file, reads the rest as holding nothing, and types `w`:
    // the search runs off the UI thread.
    let search = |state: &mut ClientShellState| {
        for request in index_requests(&press(state, b"/")) {
            for set in &request.sets {
                state.receive_changes_index(request.generation, &set.set_key, Vec::new());
            }
        }
        search_request(&press(state, b"w")).expect("the search runs off the UI thread")
    };
    let mut state = diff_focused(texts.clone());
    let before = search(&mut state);
    // Hidden, then shown again, the panel reads git again and the same key searches again.
    press(&mut state, b"\x1b");
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);
    let show = press(&mut state, CTRL_SHIFT_G);
    assert!(changes_of(&state).visible);
    let generation = answer_pane_list(&mut state, &show, &[]).generation;
    state.receive_changes_scan(generation, sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        added_diff(texts),
    );
    let after = search(&mut state);
    assert!(
        after.generation > before.generation,
        "the generations go on from before the hide: {} then {}",
        before.generation,
        after.generation
    );
    // The search from before the hide answers late: it is not taken for the new one.
    let (hits, matched) =
        crate::client::changes::search(&before.corpus, &before.needle, None, &|| false).unwrap();
    assert_eq!(
        state.receive_changes_search(before.generation, hits, matched),
        (false, None)
    );
    assert!(changes_of(&state).search.searching);
}

// The panel's own reads (keyboard.mdx, decision 79): a shown panel reads git again when its
// repositories' git files change, on its timer and when the listing changes what it reads,
// never two reads at once, and says how old a read is once it is old.

/// A repository in a temp directory of its own, removed when dropped.
struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git_in(repo: &std::path::Path, args: &[&str]) {
    let output = crate::noninteractive_process::git_command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A repository with one committed file, `notes.txt`, edited and not committed.
fn repo_with_an_edit(name: &str) -> TempRepo {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "hall-changes-fresh-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).unwrap();
    let repo = TempRepo(crate::worktree::canonical_or_original(&path));
    git_in(&repo.0, &["init", "--quiet", "-b", "main"]);
    git_in(&repo.0, &["config", "user.email", "hall@example.invalid"]);
    git_in(&repo.0, &["config", "user.name", "Hall Test"]);
    git_in(&repo.0, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.0.join("notes.txt"), "one\n").unwrap();
    git_in(&repo.0, &["add", "."]);
    git_in(&repo.0, &["commit", "--quiet", "-m", "initial"]);
    std::fs::write(repo.0.join("notes.txt"), "two\n").unwrap();
    repo
}

/// Runs a scan as the scan thread does and hands its result to the panel.
fn run_scan(state: &mut ClientShellState, request: &ChangesScanRequest) -> bool {
    let watch = crate::client::changes::watch_stamps(request);
    let sets = crate::client::changes::scan(request);
    state.receive_changes_watch(request.generation, watch);
    state.receive_changes_scan(request.generation, sets).0
}

/// The panel shown and given the keys on ctrl+shift+g, its first scan in, of the panes standing
/// in `folders`.
fn opened_on(folders: &[&str]) -> ClientShellState {
    let mut state = super::reeve_tree::reeve_state(listing());
    state.changes.scope = Some(ChangesScope::All);
    frame_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    let scan = answer_pane_list(&mut state, &open, folders);
    run_scan(&mut state, &scan);
    state
}

fn tick(state: &mut ClientShellState, at: std::time::Instant) -> ClientShellInput {
    let mut outcome = ClientShellInput::default();
    state.tick_changes(at, &mut outcome);
    outcome
}

/// The looks at the git files `outcome` starts, as (watch id, watch).
fn looks(outcome: &ClientShellInput) -> Vec<(u64, crate::client::changes::GitWatch)> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::ChangesLook { id, watch } => Some((*id, watch.clone())),
            _ => None,
        })
        .collect()
}

/// A tick as the client loop has it: a look it starts runs as its thread runs it, its answer
/// comes back, and the next tick, at the same time, acts on it.
fn tick_and_look(state: &mut ClientShellState, at: std::time::Instant) -> ClientShellInput {
    let first = tick(state, at);
    let looked = looks(&first);
    if looked.is_empty() {
        return first;
    }
    for (id, watch) in looked {
        state.receive_changes_look(id, crate::client::changes::watch_changed(&watch));
    }
    let mut next = tick(state, at);
    next.repaint |= first.repaint;
    next
}

/// Whether `outcome` starts a read of the panel: the server's panes asked for, or a scan.
fn reads(outcome: &ClientShellInput) -> bool {
    !scans(&outcome.actions).is_empty()
        || outcome.actions.iter().any(|action| {
            matches!(action, ClientShellAction::Endpoint { request, .. }
                if matches!(request.method, crate::api::schema::Method::PaneList(_)))
        })
}

fn paths_shown(state: &ClientShellState) -> Vec<String> {
    changes_of(state)
        .sets
        .iter()
        .flat_map(|set| set.files.iter().map(|file| file.path.clone()))
        .collect()
}

#[test]
fn an_unfocused_panel_drops_an_edit_discarded_from_a_shell_within_its_interval() {
    // The liege's repro: the panel open on a repository with one uncommitted edit, left open
    // but unfocused, the edit discarded from a shell; the panel lists it no more within its
    // interval, with no key and no focus.
    let repo = repo_with_an_edit("repro");
    let folder = repo.0.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&folder]);
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    press(&mut state, b"\x1b");
    assert!(!changes_of(&state).focused() && changes_of(&state).visible);
    git_in(&repo.0, &["checkout", "--", "notes.txt"]);
    let interval = state.config.changes_refresh.expect("on by default");
    assert_eq!(interval, std::time::Duration::from_secs(10));
    let start = std::time::Instant::now();
    let mut read = None;
    for second in 0..=interval.as_secs() {
        let outcome = tick(&mut state, start + std::time::Duration::from_secs(second));
        if reads(&outcome) {
            read = Some(outcome);
            break;
        }
    }
    let read = read.expect("a read within the interval");
    assert!(!changes_of(&state).loading, "no `reading git…`");
    let scan = answer_pane_list(&mut state, &read, &[&folder]);
    assert!(run_scan(&mut state, &scan));
    assert!(paths_shown(&state).is_empty(), "{:?}", paths_shown(&state));
    assert!(
        !changes_of(&state).focused(),
        "the focus stays with the panes"
    );
    assert!(screen_at(&mut state, WIDE).contains("no changes in this hall"));
}

#[test]
fn a_git_add_reads_again_at_the_next_look_with_the_timer_off() {
    let repo = repo_with_an_edit("add");
    let folder = repo.0.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&folder]);
    state.config.changes_refresh = None;
    let start = std::time::Instant::now();
    // Nothing changed: no read, whatever the time.
    assert!(!reads(&tick_and_look(&mut state, start)));
    assert!(!reads(&tick_and_look(
        &mut state,
        start + std::time::Duration::from_secs(2)
    )));
    std::fs::write(repo.0.join("new.txt"), "new\n").unwrap();
    git_in(&repo.0, &["add", "new.txt"]);
    let read = tick_and_look(&mut state, start + std::time::Duration::from_secs(4));
    assert!(reads(&read), "the index changed");
    let scan = answer_pane_list(&mut state, &read, &[&folder]);
    run_scan(&mut state, &scan);
    assert_eq!(paths_shown(&state), vec!["new.txt", "notes.txt"]);
    // The new stamps are kept: no read again until git changes again.
    assert!(!reads(&tick_and_look(
        &mut state,
        start + std::time::Duration::from_secs(6)
    )));
}

#[test]
fn a_listing_that_changes_what_the_panel_reads_reads_again_and_one_that_does_not_never() {
    let (mut state, _) = opened_with(sets());
    // `opened_with` read the reeve tree's listing; the panel's own listing has work.
    state.set_reeve_listing(Ok(listing()));
    state.changes_listing_read();
    let start = std::time::Instant::now();
    let read = tick(&mut state, start);
    assert!(reads(&read), "the errands it reads changed");
    assert!(!reads(&tick(&mut state, start)), "one read at a time");
    let scan = answer_pane_list(&mut state, &read, &[]);
    assert_eq!(scan.errands.len(), 3, "the listing's errands");
    state.receive_changes_watch(scan.generation, Vec::new());
    state.receive_changes_scan(scan.generation, sets());
    // Read again, the same listing changes nothing.
    state.set_reeve_listing(Ok(listing()));
    state.changes_listing_read();
    assert!(!reads(&tick(
        &mut state,
        start + std::time::Duration::from_millis(1500)
    )));
    // A branch moved to another errand's work does.
    let mut moved = listing();
    let work = moved.errands[0].work.as_mut().expect("work");
    work.branch = Some("feat/other".into());
    state.set_reeve_listing(Ok(moved));
    state.changes_listing_read();
    assert!(reads(&tick(
        &mut state,
        start + std::time::Duration::from_millis(1600)
    )));
}

#[test]
fn the_folders_only_note_follows_every_listing_read_without_a_scan() {
    let no_work = || -> ReeveListing {
        let mut listing = listing();
        for errand in &mut listing.errands {
            errand.work = None;
        }
        listing
    };
    let (mut state, _) = opened_with(sets());
    state.set_reeve_listing(Ok(no_work()));
    state.changes_listing_read();
    assert!(changes_of(&state)
        .note
        .as_deref()
        .is_some_and(|note| note.contains("folders only")));
    // The reeve updated to one whose listing names the work: the note goes at once.
    state.set_reeve_listing(Ok(listing()));
    state.changes_listing_read();
    assert_eq!(changes_of(&state).note, None);
    assert!(!screen_at(&mut state, WIDE).contains("folders only"));
}

#[test]
fn a_hidden_panel_looks_at_nothing_and_reads_nothing() {
    let repo = repo_with_an_edit("hidden");
    let folder = repo.0.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&folder]);
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);
    git_in(&repo.0, &["add", "notes.txt"]);
    state.set_reeve_listing(Ok(super::reeve_tree::listing()));
    state.changes_listing_read();
    let start = std::time::Instant::now();
    for hours in [0, 1, 24] {
        let outcome = tick(
            &mut state,
            start + std::time::Duration::from_secs(hours * 3600),
        );
        assert!(!reads(&outcome), "{hours}h");
        assert!(!outcome.repaint);
    }
    assert_eq!(changes_of(&state).age, None);
    // Never shown at all, the same.
    let mut never = super::reeve_tree::reeve_state(listing());
    frame_at(&mut never, WIDE);
    assert!(!reads(&tick(
        &mut never,
        start + std::time::Duration::from_secs(3600)
    )));
}

#[test]
fn a_read_with_nothing_new_keeps_the_search_its_lines_and_the_selection() {
    let (mut state, request) = searching();
    answer_index(&mut state, &request);
    typed(&mut state, "needle");
    press(&mut state, b"\r");
    press(&mut state, b"\r");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    let before_selected = selected(&state);
    let generation = changes_of(&state).generation;
    let start = std::time::Instant::now();
    let read = tick(&mut state, start + std::time::Duration::from_secs(11));
    assert!(reads(&read));
    let scan = answer_pane_list(&mut state, &read, &[]);
    state.receive_changes_watch(scan.generation, Vec::new());
    state.receive_changes_scan(scan.generation, search_sets());
    assert!(state.take_changes_index().is_none(), "nothing read again");
    let changes = changes_of(&state);
    assert!(!changes.search.indexing(), "no `indexing…`");
    assert_eq!(
        changes.generation, generation,
        "the diffs read stay this read's"
    );
    assert_eq!(selected(&state), before_selected);
    assert_eq!(changes_of(&state).search.query, "needle");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Preview);
    assert!(!changes_of(&state).search.index_is_empty());
    assert!(!panel_text(&mut state).contains("indexing"));
    // One set read differently: only it is read again, and the other keeps its diffs.
    let mut changed = search_sets();
    changed[1].stamp = 1;
    let read = tick(&mut state, start + std::time::Duration::from_secs(22));
    let scan = answer_pane_list(&mut state, &read, &[]);
    state.receive_changes_watch(scan.generation, Vec::new());
    state.receive_changes_scan(scan.generation, changed);
    let again = state
        .take_changes_index()
        .expect("the changed set is read again");
    let keys: Vec<_> = again.sets.iter().map(|set| set.set_key.as_str()).collect();
    assert_eq!(keys, vec!["folder:/r/site"]);
    assert_eq!(selected(&state), before_selected);
    assert!(changes_of(&state)
        .diffs
        .keys()
        .any(|(key, _, _)| key == "errand:ansel-fix"));
    assert!(!changes_of(&state)
        .diffs
        .keys()
        .any(|(key, _, _)| key == "folder:/r/site"));
}

#[test]
fn a_read_keeps_the_preview_s_place_in_a_file_still_listed() {
    let mut state = diff_focused((0..200).map(|n| format!("line {n}")).collect());
    diff_rows(&mut state, 135, 40);
    press(&mut state, b"\x04");
    press(&mut state, b"\x04");
    let scroll = changes_of(&state).diff_scroll;
    assert!(scroll > 0);
    // A file comes before it: the selected file moves down a place, and stays selected.
    let mut more = sets();
    more[0].files.insert(0, file_of("a/first.rs", false));
    let read = tick(
        &mut state,
        std::time::Instant::now() + std::time::Duration::from_secs(11),
    );
    let scan = answer_pane_list(&mut state, &read, &[]);
    state.receive_changes_scan(scan.generation, more);
    let (set, file) = changes_of(&state).selected().expect("selected");
    assert_eq!(
        (set.key.as_str(), file.unwrap().path.as_str()),
        ("errand:ansel-fix", "src/lib.rs")
    );
    assert_eq!(changes_of(&state).diff_scroll, scroll);
}

#[test]
fn reasons_to_read_while_a_read_runs_read_once_more_after_it() {
    let (mut state, _) = opened_with(sets());
    let start = std::time::Instant::now();
    let read = tick(&mut state, start + std::time::Duration::from_secs(11));
    assert!(reads(&read));
    // Three reasons while it runs: the timer, the listing, and the timer again.
    let mut moved = listing();
    moved.errands[0].work.as_mut().unwrap().branch = Some("feat/other".into());
    state.set_reeve_listing(Ok(moved));
    state.changes_listing_read();
    for seconds in [12, 13, 30] {
        let outcome = tick(&mut state, start + std::time::Duration::from_secs(seconds));
        assert!(!reads(&outcome), "never two reads at once ({seconds}s)");
    }
    assert!(changes_of(&state).rerun);
    let scan = answer_pane_list(&mut state, &read, &[]);
    state.receive_changes_scan(scan.generation, sets());
    // Once in, one more read, and only one.
    let again = tick(&mut state, start + std::time::Duration::from_secs(31));
    assert!(reads(&again));
    assert!(!changes_of(&state).rerun);
    assert!(!reads(&tick(
        &mut state,
        start + std::time::Duration::from_secs(32)
    )));
    // `r` meanwhile reads at once and takes the place of the panel's own read.
    press(&mut state, b"r");
    assert!(changes_of(&state).loading);
    assert_eq!(changes_of(&state).auto, None);
}

#[test]
fn an_old_read_says_its_age_and_dims_and_a_failed_read_keeps_the_last_good_one() {
    let (mut state, _) = opened_with(sets());
    let start = changes_of(&state).read_at.expect("read");
    assert!(!panel_text(&mut state).contains(" ago"));
    // The timer off: past a minute, the age shows.
    state.config.changes_refresh = None;
    tick(&mut state, start + std::time::Duration::from_secs(59));
    assert_eq!(changes_of(&state).age, None);
    let outcome = tick(&mut state, start + std::time::Duration::from_secs(80 * 60));
    assert!(outcome.repaint);
    assert_eq!(changes_of(&state).age.as_deref(), Some("1h 20m"));
    assert!(
        panel_text(&mut state).contains("read 1h 20m ago, r to refresh"),
        "{}",
        panel_text(&mut state)
    );
    // The timer on, the panel's own read fails: the sets stay, and it says they are stale.
    state.config.changes_refresh = Some(std::time::Duration::from_secs(10));
    let read = tick(
        &mut state,
        start + std::time::Duration::from_secs(80 * 60 + 1),
    );
    assert!(reads(&read));
    let generation = changes_of(&state).auto.expect("its own read").0;
    assert!(state.receive_changes_scan_failure(generation, "cannot read the panes: gone".into()));
    assert_eq!(changes_of(&state).sets, sets());
    let panel = panel_text(&mut state);
    assert!(
        panel.contains("stale: cannot read the panes: gone"),
        "{panel}"
    );
    assert!(panel.contains("read 1h 20m ago"), "{panel}");
    // With the query line open on the header's second row, the stale word shows under it.
    press(&mut state, b"/");
    let panel = panel_text(&mut state);
    assert!(
        panel.contains("stale: cannot read the panes: gone"),
        "{panel}"
    );
    press(&mut state, b"\x1b");
    // A good read clears both.
    let read = tick(
        &mut state,
        start + std::time::Duration::from_secs(80 * 60 + 12),
    );
    let generation = changes_of(&state).auto.expect("its own read").0;
    assert!(reads(&read));
    state.receive_changes_scan(generation, sets());
    assert_eq!(changes_of(&state).error, None);
    assert_eq!(changes_of(&state).age, None);
    assert!(!panel_text(&mut state).contains("stale"));
}

#[test]
fn ages_are_worded_short() {
    use crate::client::shell::changes::{age_words, changes_stale_after};
    use std::time::Duration;
    let cases = [
        (45, "45s"),
        (60, "1m"),
        (59 * 60 + 59, "59m"),
        (3600, "1h"),
        (80 * 60, "1h 20m"),
        (86_400, "1d"),
        (86_400 + 3 * 3600 + 120, "1d 3h"),
    ];
    for (secs, words) in cases {
        assert_eq!(age_words(Duration::from_secs(secs)), words);
    }
    assert_eq!(changes_stale_after(None), Duration::from_secs(60));
    assert_eq!(
        changes_stale_after(Some(Duration::from_secs(10))),
        Duration::from_secs(30)
    );
    assert_eq!(
        changes_stale_after(Some(Duration::from_secs(60))),
        Duration::from_secs(120)
    );
}

// A set git fails to read (review of decision 79): it keeps its last good entry, marked stale
// with why, or shows with why; never as though it had no changes. Its age and dim stay until a
// read of it is good, and the other sets update as ever.

/// `set`, as a scan gives it when git failed to read it: no files, and why.
fn failed(mut set: ChangeSet, reason: &str) -> ChangeSet {
    set.files.clear();
    set.failed = Some(reason.into());
    set
}

/// Puts a file's mode back when dropped, whatever the test did.
#[cfg(unix)]
struct ModeBack(PathBuf, u32);

#[cfg(unix)]
impl Drop for ModeBack {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

#[test]
#[cfg(unix)]
fn a_worktree_git_cannot_read_keeps_its_last_good_entry_stale_until_a_good_read() {
    use std::os::unix::fs::PermissionsExt;
    // The reviewer's live case: a pane in a linked worktree with a staged edit, the panel shown
    // and unfocused, the worktree's index made unreadable (`git status` exits 128).
    let repo = repo_with_an_edit("unread");
    let wt = PathBuf::from(format!("{}-wt", repo.0.display()));
    let _wt = TempRepo(wt.clone());
    git_in(
        &repo.0,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "wt",
            wt.to_str().unwrap(),
        ],
    );
    std::fs::write(wt.join("notes.txt"), "three\n").unwrap();
    git_in(&wt, &["add", "notes.txt"]);
    let folder = wt.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&folder]);
    press(&mut state, b"\x1b");
    assert!(!changes_of(&state).focused() && changes_of(&state).visible);
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    let start = changes_of(&state).read_at.expect("read");
    let name = wt.file_name().unwrap().to_str().unwrap().to_owned();
    let index = repo.0.join(".git/worktrees").join(&name).join("index");
    let mode = std::fs::metadata(&index).unwrap().permissions().mode();
    let back = ModeBack(index.clone(), mode);
    std::fs::set_permissions(&index, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&index).is_ok() {
        // Run as root: nothing is unreadable.
        return;
    }
    // Its own read, on the timer, cannot read the worktree: the set stays, marked stale.
    let own_read = |state: &mut ClientShellState, at: u64| {
        let read = tick(state, start + std::time::Duration::from_secs(at));
        assert!(reads(&read), "a read at {at}s");
        let scan = answer_pane_list(state, &read, &[&folder]);
        run_scan(state, &scan);
    };
    own_read(&mut state, 11);
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    let changes = changes_of(&state);
    let set = &changes.sets[0];
    assert!(set.label.ends_with("uncommitted"), "{}", set.label);
    assert!(set.failed.is_some());
    let error = changes.error.clone().expect("said");
    assert!(error.starts_with(&format!("stale: {name}: ")), "{error}");
    // Git's words cut to their cause, the index's path left out: the set's name says where.
    assert!(error.ends_with(": Permission denied"), "{error}");
    assert_eq!(changes.stale_read.get(&set.key), Some(&start));
    let panel = panel_text(&mut state);
    // The long folder name cuts the label's own stale word: the header says it.
    assert!(
        panel.contains("stale: hall-changes-fresh-unread"),
        "{panel}"
    );
    assert!(panel.contains("M notes.txt"), "{panel}");
    assert!(!panel.contains("no changes in this hall"), "{panel}");
    // Read again and failing again, its age counts from its last good read, never from the
    // reads that failed: past the threshold it shows, while the rest of the list is fresh.
    own_read(&mut state, 50);
    tick(&mut state, start + std::time::Duration::from_secs(55));
    let changes = changes_of(&state);
    assert_eq!(changes.age.as_deref(), Some("55s"));
    assert!(!changes.old, "the read itself is fresh");
    assert!(panel_text(&mut state).contains("read 55s ago"));
    // The index readable again: the next good read clears every stale word.
    drop(back);
    own_read(&mut state, 61);
    let changes = changes_of(&state);
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    assert_eq!(changes.sets[0].failed, None);
    assert_eq!(changes.error, None);
    assert!(changes.stale_read.is_empty());
    assert_eq!(changes.age, None);
    assert!(!panel_text(&mut state).contains("stale"));
}

#[test]
fn a_set_git_cannot_read_on_r_keeps_its_entry_and_one_never_read_shows_why() {
    let (mut state, _) = opened_with(sets());
    let read = press(&mut state, b"r");
    let scan = answer_pane_list(&mut state, &read, &[]);
    let mut site = sets()[1].clone();
    site.files.truncate(1);
    let new = set("folder:/r/new", None, "new: uncommitted", None);
    let read = vec![
        failed(sets()[0].clone(), "fatal: bad object refs/heads/feat"),
        site.clone(),
        failed(new, "fatal: index file open failed: Permission denied"),
    ];
    state.receive_changes_scan(scan.generation, read);
    let changes = changes_of(&state);
    // The errand keeps its last good files, marked stale; the folder read updates as ever.
    assert_eq!(changes.sets[0].files, sets()[0].files);
    assert!(changes.sets[0].failed.is_some());
    assert_eq!(changes.sets[1], site);
    // One never read before shows, with why, not as nothing.
    assert!(changes.sets[2].files.is_empty() && changes.sets[2].failed.is_some());
    // The set kept is stale; the one never read shows nothing stale, so it is worded as its
    // row words it.
    let error = changes.error.clone().expect("said");
    assert_eq!(
        error,
        "stale: ansel-fix: bad object refs/heads/feat; \
         cannot read: hall: index file open failed: Permission denied"
    );
    let panel = panel_text(&mut state);
    assert!(
        panel.contains("hall: ansel-fix, 2 commits · stale"),
        "{panel}"
    );
    assert!(panel.contains("cannot read: index file open"), "{panel}");
    // A good read of them all clears it.
    let read = press(&mut state, b"r");
    let scan = answer_pane_list(&mut state, &read, &[]);
    state.receive_changes_scan(scan.generation, sets());
    assert_eq!(changes_of(&state).sets, sets());
    assert_eq!(changes_of(&state).error, None);
    assert!(!panel_text(&mut state).contains("stale"));
}

#[test]
fn the_selection_settles_on_the_first_file_past_a_set_git_cannot_read() {
    // A set never read has no file; errand sets come first, so it may be the first set. The
    // selection is never left on a file that is not there, and j never skips the first.
    let new = failed(
        set("errand:new", Some("ansel"), "hall: new, uncommitted", None),
        "fatal: .git/index: index file open failed: Permission denied",
    );
    let read = vec![new.clone(), sets()[1].clone()];
    let (mut state, _) = opened_with(read.clone());
    let at = |state: &ClientShellState| {
        let changes = changes_of(state);
        (changes.selected_set, changes.selected_file)
    };
    assert_eq!(at(&state), (1, 0));
    press(&mut state, b"j");
    assert_eq!(at(&state), (1, 1));
    press(&mut state, b"k");
    assert_eq!(at(&state), (1, 0));
    // The file selected gone with its set, the next read settles the same way.
    let (mut state, _) = opened_with(sets());
    press(&mut state, b"j");
    assert_eq!(at(&state), (0, 1));
    let r = press(&mut state, b"r");
    let scan = answer_pane_list(&mut state, &r, &[]);
    state.receive_changes_scan(scan.generation, read);
    assert_eq!(at(&state), (1, 0));
    press(&mut state, b"j");
    assert_eq!(at(&state), (1, 1));
    // Left on no file shown however it got there, j goes to the first, k too.
    for key in [b"j", b"k"] {
        state.changes.selected_set = 0;
        state.changes.selected_file = 0;
        press(&mut state, key);
        assert_eq!(at(&state), (1, 0), "{}", key[0] as char);
    }
}

#[test]
#[cfg(unix)]
fn a_repository_whose_git_cannot_be_read_keeps_its_last_good_entry_stale() {
    use std::os::unix::fs::PermissionsExt;
    // The second review's live case: `chmod 000 .git` on a shown repository, the panel
    // unfocused. Git says "not a git repository"; the panel never says "no changes".
    let repo = repo_with_an_edit("git000");
    let folder = repo.0.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&folder]);
    press(&mut state, b"\x1b");
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    let start = changes_of(&state).read_at.expect("read");
    let git = repo.0.join(".git");
    let mode = std::fs::metadata(&git).unwrap().permissions().mode();
    let back = ModeBack(git.clone(), mode);
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&git).is_ok() {
        // Run as root: nothing is unreadable.
        return;
    }
    let own_read = |state: &mut ClientShellState, at: u64| {
        let read = tick(state, start + std::time::Duration::from_secs(at));
        assert!(reads(&read), "a read at {at}s");
        let scan = answer_pane_list(state, &read, &[&folder]);
        run_scan(state, &scan);
    };
    own_read(&mut state, 11);
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    let changes = changes_of(&state);
    assert!(changes.sets[0].failed.is_some());
    let name = repo.0.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        changes.error.as_deref(),
        Some(format!("stale: {name}: Permission denied").as_str())
    );
    let panel = panel_text(&mut state);
    assert!(!panel.contains("no changes in this hall"), "{panel}");
    assert!(panel.contains("M notes.txt"), "{panel}");
    // Failing again, past the threshold its age shows, still with `r to refresh`: the cause
    // may be gone by the time `r` is pressed (a mode put back, a git that failed to start).
    own_read(&mut state, 35);
    tick(&mut state, start + std::time::Duration::from_secs(40));
    let panel = panel_text(&mut state);
    assert!(panel.contains("read 40s ago, r to refresh"), "{panel}");
    drop(back);
    own_read(&mut state, 46);
    let changes = changes_of(&state);
    assert_eq!(changes.sets[0].failed, None);
    assert_eq!(changes.error, None);
    assert!(!panel_text(&mut state).contains("stale"));
}

#[test]
fn a_pane_in_a_bare_repository_gives_no_set_and_no_failure() {
    // The third review's live case: a pane standing in a bare repository, beside one with an
    // edit. The bare one has no working tree: no set, no `cannot read`, and the age keeps its
    // `r to refresh`.
    let repo = repo_with_an_edit("bare-beside");
    let bare = PathBuf::from(format!("{}-bare.git", repo.0.display()));
    let _bare = TempRepo(bare.clone());
    git_in(
        &repo.0,
        &["clone", "--quiet", "--bare", ".", bare.to_str().unwrap()],
    );
    let folder = repo.0.to_str().unwrap().to_owned();
    let bare_folder = bare.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&bare_folder, &folder]);
    press(&mut state, b"\x1b");
    let start = changes_of(&state).read_at.expect("read");
    let changes = changes_of(&state);
    assert_eq!(changes.sets.len(), 1, "{:?}", changes.sets);
    assert_eq!(changes.sets[0].failed, None);
    assert_eq!(changes.error, None);
    assert_eq!(paths_shown(&state), vec!["notes.txt"]);
    // Past the threshold with no read in: the age shows with its hint, and no failure.
    tick(&mut state, start + std::time::Duration::from_secs(40));
    let panel = panel_text(&mut state);
    assert!(panel.contains("read 40s ago, r to refresh"), "{panel}");
    assert!(!panel.contains("cannot read"), "{panel}");
}

#[test]
fn hiding_the_panel_while_its_own_read_waits_on_the_panes_scans_nothing() {
    let (mut state, _) = opened_with(sets());
    let read = tick(
        &mut state,
        std::time::Instant::now() + std::time::Duration::from_secs(11),
    );
    assert!(reads(&read));
    assert!(changes_of(&state).auto.is_some());
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);
    assert_eq!(changes_of(&state).auto, None);
    let (boot_id, request_id) = read
        .actions
        .iter()
        .find_map(|action| match action {
            ClientShellAction::Endpoint {
                boot_id, request, ..
            } if matches!(request.method, crate::api::schema::Method::PaneList(_)) => {
                Some((boot_id.clone(), request.id.clone()))
            }
            _ => None,
        })
        .expect("the panes asked for");
    let (_, actions) = state.handle_endpoint_result(
        &boot_id,
        &request_id,
        Ok(crate::api::schema::ResponseResult::PaneList { panes: Vec::new() }),
    );
    assert!(scans(&actions).is_empty(), "a hidden panel reads nothing");
}

#[test]
fn the_git_files_are_looked_at_off_the_ui_thread_one_look_at_a_time() {
    let repo = repo_with_an_edit("look");
    let folder = repo.0.to_str().unwrap().to_owned();
    let mut state = opened_on(&[&folder]);
    state.config.changes_refresh = None;
    let start = std::time::Instant::now();
    let first = tick(&mut state, start);
    let looked = looks(&first);
    assert_eq!(looked.len(), 1, "a look starts");
    assert!(!looked[0].1.is_empty(), "with the files the read stamped");
    assert!(changes_of(&state).looking);
    git_in(&repo.0, &["add", "notes.txt"]);
    // Its answer not in, the UI thread looks at nothing itself and starts no other look.
    for second in [2, 3, 5] {
        let outcome = tick(&mut state, start + std::time::Duration::from_secs(second));
        assert!(looks(&outcome).is_empty(), "one look at a time ({second}s)");
        assert!(!reads(&outcome), "no read with no answer ({second}s)");
    }
    // The answer comes: the index changed, so the next tick reads.
    let (id, watch) = looked[0].clone();
    state.receive_changes_look(id, crate::client::changes::watch_changed(&watch));
    assert!(!changes_of(&state).looking);
    let read = tick(&mut state, start + std::time::Duration::from_secs(6));
    assert!(reads(&read), "the index changed");
    let scan = answer_pane_list(&mut state, &read, &[&folder]);
    run_scan(&mut state, &scan);
    // A late answer about the files of the read before is not acted on.
    state.receive_changes_look(id, true);
    assert!(!changes_of(&state).rerun);
    // Hidden with a look in flight, no other starts when shown again until it is in.
    let shown = tick(&mut state, start + std::time::Duration::from_secs(8));
    let (id, _) = looks(&shown)[0].clone();
    press(&mut state, CTRL_SHIFT_G);
    press(&mut state, CTRL_SHIFT_G);
    assert!(changes_of(&state).looking);
    state.receive_changes_look(id, false);
    assert!(!changes_of(&state).looking);
}

/// The panel shown on `sets`, its keys given back to the panes, so the list follows the pane
/// focused; its scope is `[changes] scope`'s, follow by default.
fn following(sets: Vec<ChangeSet>) -> ClientShellState {
    following_listing(super::reeve_tree::listing(), sets)
}

/// As `following`, under `listing`.
fn following_listing(listing: ReeveListing, sets: Vec<ChangeSet>) -> ClientShellState {
    let mut state = super::reeve_tree::reeve_state(listing);
    frame_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, sets);
    press(&mut state, b"\x1b");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Off);
    state
}

/// Every set of the scope tests: ansel's errand, bertil's, and a repository's edits.
fn scope_sets() -> Vec<ChangeSet> {
    let mut site = set("folder:/r/site", None, "site: uncommitted", None);
    site.source = ChangeSource::Worktree {
        root: PathBuf::from("/r/site"),
        head: "HEAD".into(),
    };
    vec![
        set(
            "errand:ansel-fix",
            Some("ansel"),
            "hall: ansel-fix, 2 commits",
            Some("working"),
        ),
        set(
            "errand:ansel-review",
            Some("ansel"),
            "hall: ansel-review, 1 commit",
            Some("working"),
        ),
        set(
            "errand:bertil-probe",
            Some("bertil"),
            "reeve: bertil-probe, 1 commit",
            Some("working"),
        ),
        site,
    ]
}

/// The server moves the focus to `pane`, as its next snapshot says.
fn focus_pane(state: &mut ClientShellState, pane: &str) {
    let mut snapshot = state.snapshot.as_deref().cloned().expect("a snapshot");
    snapshot.focused_pane_id = Some(pane.into());
    for each in &mut snapshot.panes {
        each.focused = each.pane_id == pane;
    }
    state.set_snapshot(Box::new(snapshot));
}

/// Whether the panel's row with `words` ends with `key`.
fn scope_row_ends(screen: &str, words: &str, key: &str) -> bool {
    screen.lines().any(|line| {
        let panel = line.rsplit('│').next().unwrap_or_default();
        panel.contains(words) && panel.trim_end().ends_with(key)
    })
}

/// The set labels the panel draws, in order.
fn listed_sets(screen: &str) -> Vec<&'static str> {
    [
        "ansel-fix, 2 commits",
        "ansel-review, 1 commit",
        "bertil-probe, 1 commit",
        "site: uncommitted",
    ]
    .into_iter()
    .filter(|label| screen.contains(label))
    .collect()
}

#[test]
fn a_reeve_s_pane_shows_only_its_errands_sets_and_says_so() {
    let mut state = following(scope_sets());
    // p_a0 is ansel's pane.
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(changes_of(&state).view, ChangesView::Reeve("ansel".into()));
    assert!(screen.contains(" This reeve: ansel"), "{screen}");
    assert_eq!(
        listed_sets(&screen),
        vec!["ansel-fix, 2 commits", "ansel-review, 1 commit"]
    );
    // The header counts the sets shown: two files in each.
    assert!(screen.contains("Changes  4 files"), "{screen}");
}

#[test]
fn a_hand_s_pane_shows_only_its_errand_s_set() {
    let mut state = following(scope_sets());
    // p_a2 is ansel-review's hand.
    focus_pane(&mut state, "p_a2");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(
        changes_of(&state).view,
        ChangesView::Errand("ansel-review".into())
    );
    assert!(screen.contains(" This session: ansel-review"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["ansel-review, 1 commit"]);
    assert!(screen.contains("Changes  2 files"), "{screen}");
    // The selection was on a set the view leaves out: it moves to the first file shown.
    let changes = changes_of(&state);
    assert_eq!((changes.selected_set, changes.selected_file), (1, 0));
}

#[test]
fn any_other_pane_shows_the_repositories_its_folder_is_in() {
    let mut state = following(scope_sets());
    // p_p0 is a pane no reeve or hand of this session has, standing inside /r/site.
    let mut snapshot = state.snapshot.as_deref().cloned().expect("a snapshot");
    for pane in &mut snapshot.panes {
        if pane.pane_id == "p_p0" {
            pane.cwd = Some("/r/launched".into());
            pane.foreground_cwd = Some("/r/site/src".into());
        }
    }
    state.set_snapshot(Box::new(snapshot));
    focus_pane(&mut state, "p_p0");
    let screen = screen_at(&mut state, WIDE);
    assert!(matches!(
        &changes_of(&state).view,
        ChangesView::Folder { cwd, .. } if cwd.as_path() == std::path::Path::new("/r/site/src")
    ));
    assert!(screen.contains(" This folder: /r/site"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["site: uncommitted"]);
}

#[test]
fn a_pane_that_works_on_nothing_read_shows_an_empty_list_and_the_key_for_all() {
    // bertil-probe's set is not among those read.
    let sets: Vec<_> = scope_sets()
        .into_iter()
        .filter(|set| set.key != "errand:bertil-probe")
        .collect();
    let mut state = following(sets);
    focus_pane(&mut state, "p_b1");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains(" This session: bertil-probe"), "{screen}");
    assert!(listed_sets(&screen).is_empty(), "{screen}");
    assert!(screen.contains(" nothing here · a all"), "{screen}");
    assert!(changes_of(&state).selected().is_none());
    // A pane with no working directory, in no listing, follows nothing either.
    focus_pane(&mut state, "p_p0");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(changes_of(&state).view, ChangesView::Nothing);
    assert!(screen.contains(" nothing here · a all"), "{screen}");
}

#[test]
fn the_list_follows_the_focus_live_with_no_read_of_git() {
    let mut state = following(scope_sets());
    screen_at(&mut state, WIDE);
    focus_pane(&mut state, "p_b0");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains(" This reeve: bertil"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["bertil-probe, 1 commit"]);
    focus_pane(&mut state, "p_a1");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains(" This session: ansel-fix"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["ansel-fix, 2 commits"]);
    // A tick before any frame follows too, with no scan.
    focus_pane(&mut state, "p_b1");
    let mut outcome = ClientShellInput::default();
    state.tick_changes(std::time::Instant::now(), &mut outcome);
    assert!(outcome.repaint);
    assert_eq!(
        changes_of(&state).view,
        ChangesView::Errand("bertil-probe".into())
    );
    assert!(scans(&outcome.actions).is_empty(), "a view is no read");
}

#[test]
fn while_the_panel_has_the_keys_it_follows_the_pane_it_gives_them_back_to() {
    let mut state = following(scope_sets());
    focus_pane(&mut state, "p_a1");
    screen_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, scope_sets());
    assert_eq!(
        changes_of(&state).return_pane.as_deref(),
        Some("p_a1"),
        "the panel keeps the pane it gives the keys back to"
    );
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains(" This session: ansel-fix"), "{screen}");
    // j/k step through the files the view shows only.
    let changes = changes_of(&state);
    assert_eq!((changes.selected_set, changes.selected_file), (0, 0));
    press(&mut state, b"j");
    press(&mut state, b"j");
    press(&mut state, b"j");
    let changes = changes_of(&state);
    assert_eq!((changes.selected_set, changes.selected_file), (0, 1));
}

#[test]
fn a_switches_to_all_and_all_stays_across_focus_changes_until_a_again() {
    let mut state = following(scope_sets());
    screen_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, scope_sets());
    let screen = screen_at(&mut state, WIDE);
    assert!(
        scope_row_ends(&screen, " This reeve: ansel", "a all"),
        "the scope row names the key:\n{screen}"
    );

    let all = press(&mut state, b"a");
    assert!(all.repaint);
    assert!(scans(&all.actions).is_empty(), "all is shown with no read");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(changes_of(&state).view, ChangesView::All);
    assert!(screen.contains(" All"), "{screen}");
    assert_eq!(listed_sets(&screen).len(), 4, "{screen}");
    assert!(scope_row_ends(&screen, " All ", "a follow"), "{screen}");

    // The keys back to the panes, the focus moved: still all.
    press(&mut state, b"\x1b");
    focus_pane(&mut state, "p_b1");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(changes_of(&state).view, ChangesView::All);
    assert_eq!(listed_sets(&screen).len(), 4, "{screen}");

    // `a` again follows the pane focused now.
    press(&mut state, CTRL_SHIFT_G);
    press(&mut state, b"a");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(
        changes_of(&state).view,
        ChangesView::Errand("bertil-probe".into())
    );
    assert_eq!(listed_sets(&screen), vec!["bertil-probe, 1 commit"]);
}

#[test]
fn the_scope_a_switched_to_lasts_until_the_panel_hides() {
    let mut state = following(scope_sets());
    press(&mut state, CTRL_SHIFT_G);
    press(&mut state, b"a");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(changes_of(&state).view, ChangesView::All);
    assert_eq!(listed_sets(&screen).len(), 4, "{screen}");

    // Hidden and shown again: back to `[changes] scope`'s, follow.
    press(&mut state, CTRL_SHIFT_G);
    assert!(!changes_of(&state).visible);
    assert_eq!(changes_of(&state).scope, None);
    press(&mut state, CTRL_SHIFT_G);
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(state.changes_scope(), ChangesScope::Follow);
    assert_eq!(changes_of(&state).view, ChangesView::Reeve("ansel".into()));
    assert!(screen.contains(" This reeve: ansel"), "{screen}");
}

#[test]
fn under_scope_all_a_hide_and_show_is_all_again() {
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    state.config.changes_scope = ChangesScope::All;
    frame_at(&mut state, WIDE);
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, scope_sets());
    assert_eq!(changes_of(&state).view, ChangesView::All);
    // `a` follows while the panel shows.
    press(&mut state, b"a");
    assert_eq!(changes_of(&state).view, ChangesView::Reeve("ansel".into()));

    // Hidden and shown again: all, as configured.
    press(&mut state, CTRL_SHIFT_G);
    press(&mut state, CTRL_SHIFT_G);
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(state.changes_scope(), ChangesScope::All);
    assert_eq!(changes_of(&state).view, ChangesView::All);
    assert_eq!(listed_sets(&screen).len(), 4, "{screen}");
}

#[test]
fn the_selected_file_stays_when_the_view_still_shows_it() {
    let mut state = following(scope_sets());
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, scope_sets());
    press(&mut state, b"a");
    // Under all, select ansel-review's second file.
    for _ in 0..3 {
        press(&mut state, b"j");
    }
    let changes = changes_of(&state);
    assert_eq!((changes.selected_set, changes.selected_file), (1, 1));
    // Back to follow (ansel's pane): ansel-review is still shown, so it stays selected.
    press(&mut state, b"a");
    let changes = changes_of(&state);
    assert_eq!(changes.view, ChangesView::Reeve("ansel".into()));
    assert_eq!((changes.selected_set, changes.selected_file), (1, 1));
}

#[test]
fn search_and_its_count_look_only_in_the_sets_the_view_shows() {
    let mut state = following(scope_sets());
    focus_pane(&mut state, "p_a1");
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, scope_sets());
    // Every set lists src/lib.rs: only ansel-fix's shows and counts.
    press(&mut state, b"/");
    press(&mut state, b"lib");
    press(&mut state, b"\r");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains("1 file matches"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["ansel-fix, 2 commits"]);
    assert_eq!(changes_of(&state).matched_in_view(), 1);
    // Under all, every set's.
    press(&mut state, b"a");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains("4 files match"), "{screen}");
}

#[test]
fn changes_scope_is_follow_by_default_and_all_by_config() {
    let state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    assert_eq!(state.changes_scope(), ChangesScope::Follow);

    let loaded: Config = toml::from_str("[changes]\nscope = \"all\"\n").expect("config");
    let config = ClientShellConfig::from_config(&loaded);
    assert_eq!(config.changes_scope, ChangesScope::All);
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(super::reeve_tree::hall_dev_snapshot()));
    assert_eq!(state.changes_view(), ChangesView::All);
    // `a` follows from all too.
    state.changes.scope = Some(ChangesScope::Follow);
    assert_eq!(state.changes_view(), ChangesView::Nothing, "no listing yet");
}

/// The sets of the scope tests but bertil-probe's: its hand's pane shows an empty list.
fn sets_but_bertil_s() -> Vec<ChangeSet> {
    scope_sets()
        .into_iter()
        .filter(|set| set.key != "errand:bertil-probe")
        .collect()
}

/// The pane `pane` stands in `cwd`, as the server's next snapshot says.
fn stand_in(state: &mut ClientShellState, pane: &str, cwd: &str) {
    let mut snapshot = state.snapshot.as_deref().cloned().expect("a snapshot");
    for each in &mut snapshot.panes {
        if each.pane_id == pane {
            each.foreground_cwd = Some(cwd.into());
        }
    }
    state.set_snapshot(Box::new(snapshot));
}

/// The reeve tree's listing with ansel-fix's copy at /r/hall.worktrees/ansel-fix and
/// ansel-review's inside it, at its `inner` folder.
fn listing_with_copies() -> ReeveListing {
    let mut listing = super::reeve_tree::listing();
    for (id, copy) in [
        ("ansel-fix", "/r/hall.worktrees/ansel-fix"),
        ("ansel-review", "/r/hall.worktrees/ansel-fix/inner"),
    ] {
        super::reeve_tree::errand_mut(&mut listing, id).work =
            Some(crate::client::reeve_listing::ErrandWork {
                repo: "/r/hall".into(),
                copy: Some(copy.into()),
                branch: Some(format!("feat/{id}")),
                base: Some("main".into()),
                landed: false,
            });
    }
    listing
}

#[test]
fn a_from_an_empty_view_asks_for_the_diff_of_the_file_it_now_shows() {
    let mut state = following(sets_but_bertil_s());
    focus_pane(&mut state, "p_b1");
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, sets_but_bertil_s());
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains(" nothing here · a all"), "{screen}");
    assert!(changes_of(&state).selected().is_none());
    // The selection stays at the first file, out of view; all shows it, unread.
    let all = press(&mut state, b"a");
    assert_eq!(changes_of(&state).view, ChangesView::All);
    assert_eq!(
        (
            changes_of(&state).selected_set,
            changes_of(&state).selected_file
        ),
        (0, 0)
    );
    assert_eq!(diff_paths(&all), vec!["src/lib.rs"], "no j or k needed");
    press(&mut state, b"\r");
    assert!(state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        lib_diff()
    ));
    let screen = screen_at(&mut state, WIDE);
    assert!(!screen.contains("reading diff"), "{screen}");
    assert!(screen.contains("let c = 4;"), "{screen}");
    // A read diff is not asked for again: back to follow and to all once more.
    press(&mut state, b"a");
    let again = press(&mut state, b"a");
    assert!(diff_paths(&again).is_empty());
}

#[test]
fn a_view_that_comes_to_show_an_unread_file_asks_for_its_diff_with_no_key() {
    let mut state = following_listing(listing_with_copies(), scope_sets());
    // p_p0 stands nowhere yet: nothing to follow.
    focus_pane(&mut state, "p_p0");
    let open = press(&mut state, CTRL_SHIFT_G);
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, scope_sets());
    assert_eq!(changes_of(&state).view, ChangesView::Nothing);
    assert!(changes_of(&state).selected().is_none());
    // Its shell goes into ansel-fix's copy: the next tick shows ansel-fix's set, whose first
    // file is the one selected all along, and asks for its diff.
    stand_in(&mut state, "p_p0", "/r/hall.worktrees/ansel-fix/src");
    let ticked = tick(&mut state, std::time::Instant::now());
    assert_eq!(
        changes_of(&state).view,
        ChangesView::Errand("ansel-fix".into())
    );
    assert_eq!(diff_paths(&ticked), vec!["src/lib.rs"]);
    // The same through a frame: it leaves the ask to the next tick.
    stand_in(&mut state, "p_p0", "/elsewhere");
    tick(&mut state, std::time::Instant::now());
    stand_in(&mut state, "p_p0", "/r/hall.worktrees/ansel-fix");
    screen_at(&mut state, WIDE);
    assert!(changes_of(&state).view_moved);
    let ticked = tick(&mut state, std::time::Instant::now());
    assert_eq!(diff_paths(&ticked), vec!["src/lib.rs"]);
}

#[test]
fn a_pane_in_an_errand_s_copy_shows_that_errand_s_set() {
    let mut state = following_listing(listing_with_copies(), scope_sets());
    // p_p0 is no reeve's or hand's pane: a shell the liege opened in ansel-fix's copy.
    stand_in(&mut state, "p_p0", "/r/hall.worktrees/ansel-fix/src");
    focus_pane(&mut state, "p_p0");
    let screen = screen_at(&mut state, WIDE);
    assert_eq!(
        changes_of(&state).view,
        ChangesView::Errand("ansel-fix".into())
    );
    assert!(screen.contains(" This session: ansel-fix"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["ansel-fix, 2 commits"]);
    // A copy inside another: the deepest the pane stands in.
    stand_in(&mut state, "p_p0", "/r/hall.worktrees/ansel-fix/inner/src");
    let screen = screen_at(&mut state, WIDE);
    assert!(screen.contains(" This session: ansel-review"), "{screen}");
    assert_eq!(listed_sets(&screen), vec!["ansel-review, 1 commit"]);
    // A folder that only begins with a copy's name is not in it.
    stand_in(&mut state, "p_p0", "/r/hall.worktrees/ansel-fixed");
    screen_at(&mut state, WIDE);
    assert!(matches!(
        changes_of(&state).view,
        ChangesView::Folder { .. }
    ));
    // An errand of another hall session is not followed into its copy.
    let mut listing = listing_with_copies();
    let fix = super::reeve_tree::errand_mut(&mut listing, "ansel-fix");
    fix.session.name = Some("hall-dev-other".into());
    state.set_reeve_listing(Ok(listing));
    stand_in(&mut state, "p_p0", "/r/hall.worktrees/ansel-fix/src");
    screen_at(&mut state, WIDE);
    assert!(matches!(
        changes_of(&state).view,
        ChangesView::Folder { .. }
    ));
}
