//! hall: the Changes view: what a scan looks at, its keys, and how it draws.

use super::reeve_tree::{compose, rows};
use super::*;
use crate::client::changes::{
    ChangeSet, ChangeSource, ChangedFile, ChangesScanRequest, DiffLine, DiffLineKind, FileDiff,
};
use crate::client::reeve_listing::ReeveListing;
use crate::client::shell::changes::{changes_scan_request, ChangesFocus, ClientChangesOverlay};
use std::path::PathBuf;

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
        files: vec![
            ChangedFile {
                path: "src/lib.rs".into(),
                old_path: None,
                status: 'M',
                added: Some(2),
                removed: Some(1),
                untracked: false,
            },
            ChangedFile {
                path: "assets/logo.png".into(),
                old_path: None,
                status: 'A',
                added: None,
                removed: None,
                untracked: false,
            },
        ],
        more_files: 0,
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

fn changes_of(state: &ClientShellState) -> &ClientChangesOverlay {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::Changes(changes)) => changes,
        other => panic!("expected the Changes view, got {other:?}"),
    }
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

/// Answers the server's pane list the view asked for, with panes standing in `cwds`; returns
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
        .expect("the view asks the server for its panes");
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

/// A hall with the Changes view open on prefix+d and its first scan in.
fn opened() -> ClientShellState {
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    assert!(state.handle_input_bytes(b"\x02").actions.is_empty());
    let open = state.handle_input_bytes(b"d");
    assert!(open.repaint);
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
    assert!(state.receive_changes_diff(generation, "errand:ansel-fix", "src/lib.rs", lib_diff()));
    state
}

#[test]
fn prefix_d_opens_the_view_and_the_keys_walk_sets_files_and_the_diff() {
    let mut state = opened();
    assert!(!changes_of(&state).loading);
    assert_eq!(changes_of(&state).focus, ChangesFocus::Sets);

    // n moves to the next file, whose diff is asked for; p comes back to one already read.
    let next = state.handle_input_bytes(b"n");
    assert_eq!(diff_paths(&next), vec!["assets/logo.png".to_owned()]);
    assert_eq!(changes_of(&state).selected_file, 1);
    let back = state.handle_input_bytes(b"p");
    assert!(diff_paths(&back).is_empty());
    assert_eq!(changes_of(&state).selected_file, 0);

    // j in the sets column moves to the next set, at its first file.
    let down = state.handle_input_bytes(b"j");
    assert_eq!(changes_of(&state).selected_set, 1);
    assert_eq!(diff_paths(&down), vec!["src/lib.rs".to_owned()]);
    state.handle_input_bytes(b"k");
    assert_eq!(changes_of(&state).selected_set, 0);

    // tab cycles the columns; in the diff, j scrolls only as far as the diff goes.
    state.handle_input_bytes(b"\t");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Files);
    state.handle_input_bytes(b"\t");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Diff);
    compose(&mut state);
    state.handle_input_bytes(b"G");
    compose(&mut state);
    assert_eq!(
        changes_of(&state).diff_scroll,
        0,
        "six lines fit, so none scroll"
    );
    state.handle_input_bytes(b"\t");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Sets);

    // r scans again; a stale diff does not land after it.
    let refresh = state.handle_input_bytes(b"r");
    let generation = answer_pane_list(&mut state, &refresh, &[]).generation;
    assert!(changes_of(&state).loading);
    assert!(changes_of(&state).diffs.is_empty());
    assert!(!state.receive_changes_diff(
        generation - 1,
        "errand:ansel-fix",
        "src/lib.rs",
        lib_diff()
    ));
    assert!(changes_of(&state).diffs.is_empty());

    // esc and q close.
    state.handle_input_bytes(b"\x1b");
    assert!(state.overlay.is_none());
    state.handle_input_bytes(b"\x02");
    state.handle_input_bytes(b"d");
    state.handle_input_bytes(b"q");
    assert!(state.overlay.is_none());
}

#[test]
fn the_global_menu_and_the_help_list_the_view() {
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
    assert!(help.iter().any(|(_, entries)| entries
        .iter()
        .any(|entry| entry.0 == "prefix+d" && entry.1.starts_with("changes"))));
}

#[test]
fn the_view_draws_sets_by_reeve_files_with_counts_and_a_numbered_diff() {
    let mut state = opened();
    let frame = state.compose(140, 30).expect("composed frame");
    let screen = rows(&frame).join("\n");
    for expected in [
        " changes  2 sets · 4 files",
        " ansel",
        "  hall: ansel-fix, 2 commits",
        "working · 2 files +2 -1",
        " unowned",
        "  site: uncommitted",
        " M src/lib.rs",
        "+2 -1",
        " A assets/logo.png",
        "bin",
        " @@ -9,3 +9,4 @@ fn main()",
        " 9  9  let a = 1;",
        "10    -let b = 2;",
        "   10 +let b = 3;",
        "   11 +let c = 4;",
        "esc close",
    ] {
        assert!(screen.contains(expected), "{expected:?} not in:\n{screen}");
    }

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

    // A binary file says so.
    state.handle_input_bytes(b"n");
    let generation = changes_of(&state).generation;
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "assets/logo.png",
        FileDiff {
            binary: true,
            ..FileDiff::default()
        },
    );
    let screen = rows(&state.compose(140, 30).expect("frame")).join("\n");
    assert!(screen.contains("binary, not shown"), "{screen}");
}

#[test]
fn a_narrow_view_drops_to_a_list_and_the_diff_then_one_column() {
    let mut state = opened();
    let screen = rows(&state.compose(80, 24).expect("frame")).join("\n");
    assert!(screen.contains("hall: ansel-fix"), "{screen}");
    assert!(screen.contains("let b = 3;"), "{screen}");
    assert!(!screen.contains(" M src/lib.rs"), "{screen}");
    assert!(
        screen.contains("esc close"),
        "the narrow footer keeps esc close:\n{screen}"
    );

    state.handle_input_bytes(b"\t");
    let screen = rows(&state.compose(80, 24).expect("frame")).join("\n");
    assert!(screen.contains(" M src/lib.rs"), "{screen}");
    assert!(screen.contains("let b = 3;"), "{screen}");

    let screen = rows(&state.compose(50, 20).expect("frame")).join("\n");
    assert!(screen.contains(" M src/lib.rs"), "{screen}");
    assert!(!screen.contains("let b = 3;"), "{screen}");
}
