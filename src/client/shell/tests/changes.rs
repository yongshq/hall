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
    assert!(state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        lib_diff()
    ));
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
        false,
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
        false,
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

/// The Changes view opened on `sets`; returns it with its scan's generation.
fn opened_with(sets: Vec<ChangeSet>) -> (ClientShellState, u64) {
    let mut state = super::reeve_tree::reeve_state(super::reeve_tree::listing());
    state.handle_input_bytes(b"\x02");
    let open = state.handle_input_bytes(b"d");
    let generation = answer_pane_list(&mut state, &open, &[]).generation;
    state.receive_changes_scan(generation, sets);
    (state, generation)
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

    let screen = rows(&state.compose(140, 30).expect("frame")).join("\n");
    let lines: Vec<&str> = screen.lines().collect();
    let row_of = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not in:\n{screen}"))
    };
    let heading = row_of("│ uncommitted");
    assert!(row_of(" M src/lib.rs") < heading, "{screen}");
    assert_eq!(row_of(" M nested/"), heading + 1, "{screen}");
    assert!(lines[heading + 1].contains("repo"), "{screen}");

    // The committed file diffs base...branch; the same path below the heading diffs the copy,
    // and each keeps a diff of its own.
    state.handle_input_bytes(b"\t");
    let to_nested = state.handle_input_bytes(b"j");
    assert_eq!(diff_paths(&to_nested), vec!["nested/".to_owned()]);
    let to_copy = state.handle_input_bytes(b"j");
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
    let screen = rows(&state.compose(140, 30).expect("frame")).join("\n");
    assert!(screen.contains("src/lib.rs · uncommitted"), "{screen}");
    assert!(screen.contains("+let b = 3;"), "{screen}");

    // An untracked repository reads as a plain note, not an error.
    state.handle_input_bytes(b"k");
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
    let frame = state.compose(140, 30).expect("frame");
    let screen = rows(&frame).join("\n");
    assert!(
        screen.contains(" untracked repository, not shown"),
        "{screen}"
    );
    assert!(!screen.contains("cannot read"), "{screen}");
}

/// A diff whose added lines are each far wider than the diff column.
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
    let frame = state.compose(140, 30).expect("frame");
    let screen = rows(&frame);
    let first = screen
        .iter()
        .position(|row| row.contains("+line1 starts"))
        .unwrap_or_else(|| panic!("{}", screen.join("\n")));
    let end = screen
        .iter()
        .position(|row| row.contains("ends-1-END"))
        .unwrap_or_else(|| panic!("the line's end is drawn:\n{}", screen.join("\n")));
    assert!(end > first, "{}", screen.join("\n"));
    // Each row's diff column: a gutter of two numbers and a marker, seven columns, then the
    // text. The rows' texts joined give the whole line back, nothing cut.
    let column = |row: &String| -> Vec<char> {
        row.rsplit('│')
            .nth(1)
            .expect("the diff column")
            .chars()
            .collect()
    };
    let first_row = column(&screen[first]);
    assert_eq!(first_row[..7].iter().collect::<String>(), "    1 +");
    let mut parts = vec![first_row[7..].iter().collect::<String>()];
    for row in &screen[first + 1..=end] {
        let row = column(row);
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
    // Rows break at spaces, words whole: joined by the spaces dropped, they give the line back.
    let parts: Vec<_> = parts.iter().map(|part| part.trim_end()).collect();
    assert_eq!(parts.join(" "), long_diff(1, false).lines[1].text);
    let palette = &state.config.palette;
    let width = frame.width as usize;
    let end_row = &frame.cells[end * width..(end + 1) * width];
    let e = end_row
        .windows(3)
        .position(|cells| cells.iter().map(|c| c.symbol.as_str()).collect::<String>() == "END")
        .expect("END drawn");
    assert_eq!(
        end_row[e].fg,
        crate::protocol::color_to_u32(palette.green),
        "a continuation keeps the line's colour"
    );

    // G in the diff goes to its last row, counted in rows, not lines, and the cap's note
    // still shows below it.
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(
        generation,
        "errand:ansel-fix",
        "src/lib.rs",
        false,
        long_diff(30, true),
    );
    state.handle_input_bytes(b"\t");
    state.handle_input_bytes(b"\t");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Diff);
    state.compose(140, 30).expect("frame");
    state.handle_input_bytes(b"G");
    let screen = rows(&state.compose(140, 30).expect("frame")).join("\n");
    assert!(screen.contains("ends-30-END"), "{screen}");
    assert!(screen.contains("diff cut at 31 lines"), "{screen}");
    assert!(!screen.contains("line1 starts"), "{screen}");
    let scroll = changes_of(&state).diff_scroll;
    assert!(
        scroll > 31,
        "scrolled {scroll} rows: more than the diff's 31 lines, since each wraps"
    );
}

/// A frame of the Changes view at the bottom of a diff at the cap: 20000 lines of 200
/// characters in a diff column 60 wide. Run it in release:
/// `cargo test --release --lib changes_frame_at_the_bottom_of_a_capped_diff -- --ignored --nocapture`.
#[test]
#[ignore = "manual Changes view frame profile"]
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
    state.handle_input_bytes(b"\t");
    state.handle_input_bytes(b"\t");
    // 135 columns: the three columns, the diff's 60 wide.
    state.compose(135, 40).expect("frame");
    assert_eq!(state.hits.changes_diff.width, 60);
    state.handle_input_bytes(b"G");
    state.compose(135, 40).expect("frame");
    let frames = 50;
    let start = std::time::Instant::now();
    for _ in 0..frames {
        state.compose(135, 40).expect("frame");
    }
    let per_frame = start.elapsed() / frames;
    let screen = rows(&state.compose(135, 40).expect("frame")).join("\n");
    assert!(screen.contains("19999 +"), "at the bottom:\n{screen}");
    println!("changes frame at the bottom of a capped diff: {per_frame:?}");
}

/// Frames of the Changes view at the top and the bottom of one minified line of 3.9 MB in a
/// diff column 60 wide. Run it in release:
/// `cargo test --release --bin hall changes_frame_inside_one_very_long_line -- --ignored --nocapture`.
#[test]
#[ignore = "manual Changes view frame profile"]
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
    state.handle_input_bytes(b"\t");
    state.handle_input_bytes(b"\t");
    let start = std::time::Instant::now();
    state.compose(135, 40).expect("frame");
    println!("layout and first frame: {:?}", start.elapsed());
    assert_eq!(state.hits.changes_diff.width, 60);
    let frames = 50;
    let time = |state: &mut ClientShellState| {
        let start = std::time::Instant::now();
        for _ in 0..frames {
            state.compose(135, 40).expect("frame");
        }
        start.elapsed() / frames
    };
    let top = time(&mut state);
    state.handle_input_bytes(b"G");
    state.compose(135, 40).expect("frame");
    let bottom = time(&mut state);
    let screen = rows(&state.compose(135, 40).expect("frame")).join("\n");
    assert!(!screen.contains("+var a"), "at the bottom:\n{screen}");
    assert!(screen.contains("b*2};"), "at the bottom:\n{screen}");
    println!("changes frame inside one very long line: top {top:?}, bottom {bottom:?}");
}

/// A diff of one added line per text, in the first set's first file, opened with the diff
/// focused.
fn diff_focused(texts: Vec<String>) -> ClientShellState {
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
    let (mut state, generation) = opened_with(sets());
    state.receive_changes_diff(generation, "errand:ansel-fix", "src/lib.rs", false, diff);
    state.handle_input_bytes(b"\t");
    state.handle_input_bytes(b"\t");
    assert_eq!(changes_of(&state).focus, ChangesFocus::Diff);
    state
}

/// The words of the diff column's rows, at `width` by `height`.
fn diff_rows(state: &mut ClientShellState, width: u16, height: u16) -> Vec<String> {
    let frame = state.compose(width, height).expect("frame");
    let diff = state.hits.changes_diff;
    (diff.y + 1..diff.bottom())
        .map(|y| {
            (diff.x..diff.right())
                .map(|x| frame.cells[y as usize * frame.width as usize + x as usize].symbol.as_str())
                .collect()
        })
        .collect()
}

/// The first word of a `many.txt` line on the diff's top row.
fn top_word(rows: &[String]) -> String {
    rows[0]
        .split_whitespace()
        .map(|word| word.trim_start_matches('+'))
        .find(|word| word.starts_with('m'))
        .unwrap_or_else(|| panic!("a word at the top: {rows:?}"))
        .to_owned()
}

#[test]
fn a_resize_keeps_the_line_at_the_top_of_the_diff_there() {
    // The review's repro: 200 lines of about 150 characters, five pages down at 130 columns.
    let lines = (1..=200)
        .map(|n| (0..21).map(|k| format!("m{n}w{k}")).collect::<Vec<_>>().join(" "))
        .collect();
    let mut state = diff_focused(lines);
    diff_rows(&mut state, 130, 40);
    for _ in 0..5 {
        state.handle_input_bytes(b" ");
        diff_rows(&mut state, 130, 40);
    }
    let rows = diff_rows(&mut state, 130, 40);
    let mut word = top_word(&rows);
    assert!(changes_of(&state).diff_scroll > 100, "{rows:?}");
    // The word at the top before each resize is on the top row after it.
    for (width, height) in [(220, 40), (130, 40), (90, 30), (50, 30), (130, 40)] {
        let rows = diff_rows(&mut state, width, height);
        assert!(
            rows[0].split_whitespace().any(|w| w.trim_start_matches('+') == word),
            "{word} stays at the top at {width} columns: {:?}",
            rows[0]
        );
        word = top_word(&rows);
    }
}

#[test]
fn a_one_column_view_keeps_the_diff_s_place_while_another_column_shows() {
    let lines = (1..=200)
        .map(|n| (0..21).map(|k| format!("m{n}w{k}")).collect::<Vec<_>>().join(" "))
        .collect();
    let mut state = diff_focused(lines);
    diff_rows(&mut state, 52, 30);
    for _ in 0..3 {
        state.handle_input_bytes(b" ");
        diff_rows(&mut state, 52, 30);
    }
    let scroll = changes_of(&state).diff_scroll;
    let word = top_word(&diff_rows(&mut state, 52, 30));
    assert!(scroll > 0);
    for _ in 0..3 {
        state.handle_input_bytes(b"\t");
        state.compose(52, 30).expect("frame");
        assert_eq!(changes_of(&state).diff_scroll, scroll);
    }
    assert_eq!(changes_of(&state).focus, ChangesFocus::Diff);
    assert_eq!(top_word(&diff_rows(&mut state, 52, 30)), word);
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
    let rows = diff_rows(&mut state, 200, 50);
    let screen = rows.join("\n");
    for word in ["LAST-HEART-WORD", "LAST-THUMB-WORD", "LAST-FAMILY-WORD"] {
        assert!(screen.contains(word), "{word}:\n{screen}");
    }
    // Each emoji drawn whole, none cut at a row's end: as many as the line has.
    for (emoji, count) in [(heart, 60), (thumb, 40), (family, 40)] {
        assert_eq!(screen.matches(emoji).count(), count, "{emoji}:\n{screen}");
    }
    // The thumbs fill their rows, two columns each, not half the column.
    let diff = state.hits.changes_diff;
    let text_width = diff.width as usize - 7;
    let full = rows.iter().find(|row| row.contains(thumb)).expect("thumbs");
    assert!(full.matches(thumb).count() >= (text_width - "thumbs ".len()) / 2, "{full}");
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
    state.handle_input_bytes(b"G");
    let rows = diff_rows(&mut state, 135, 40);
    let tokens: Vec<&str> = rows.iter().flat_map(|row| row.split_whitespace()).collect();
    // The rows in view, in order, are the line's last words, every one of them.
    let last = &words[words.len() - tokens.len() + 1..];
    assert_eq!(tokens.last().copied(), Some("t19999"), "{rows:?}");
    assert_eq!(&tokens[1..], last.iter().map(String::as_str).collect::<Vec<_>>());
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
    state.handle_input_bytes(b"\x02");
    let open = state.handle_input_bytes(b"d");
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
