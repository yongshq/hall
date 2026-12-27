//! hall: the Changes view, a read-only pull request view of the work in this hall.
//!
//! Three columns: the change sets (each errand's branch not yet landed, grouped by its reeve, and
//! the uncommitted edits of every repository a pane stands in, in the unowned group), the
//! selected set's files, and the selected file's unified diff. The sets and each diff are read
//! off the UI thread (`crate::client::changes`); the view shows what it has and asks for the rest.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::client::changes::{
    ChangeSet, ChangedFile, ChangesDiffRequest, ChangesScanRequest, ErrandSource, FileDiff,
};
use crate::client::reeve_listing::{HandState, ReeveListing};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

/// Which column has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangesFocus {
    Sets,
    Files,
    Diff,
}

impl ChangesFocus {
    fn next(self) -> Self {
        match self {
            Self::Sets => Self::Files,
            Self::Files => Self::Diff,
            Self::Diff => Self::Sets,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Sets => Self::Diff,
            Self::Files => Self::Sets,
            Self::Diff => Self::Files,
        }
    }
}

#[derive(Debug)]
pub(crate) struct ClientChangesOverlay {
    /// The scan this view waits on or shows; a result of another is dropped.
    pub(crate) generation: u64,
    /// A scan is running; the sets shown are the last scan's.
    pub(crate) loading: bool,
    pub(crate) sets: Vec<ChangeSet>,
    pub(crate) selected_set: usize,
    pub(crate) selected_file: usize,
    pub(crate) focus: ChangesFocus,
    pub(crate) diff_scroll: usize,
    /// Diffs read so far, by set key, path and whether the file is a copy's uncommitted edit.
    pub(crate) diffs: HashMap<(String, String, bool), FileDiff>,
    /// A word on what the view could not look at.
    pub(crate) note: Option<String>,
    /// The selected diff's rows at the width last drawn, built again when either changes.
    pub(crate) diff_layout: std::cell::RefCell<Option<super::render::DiffLayout>>,
}

impl ClientChangesOverlay {
    pub(crate) fn selected(
        &self,
    ) -> Option<(&ChangeSet, Option<&crate::client::changes::ChangedFile>)> {
        let set = self.sets.get(self.selected_set)?;
        Some((set, set.files.get(self.selected_file)))
    }

    /// The selected file's diff, once read.
    pub(crate) fn selected_diff(&self) -> Option<&FileDiff> {
        let (set, file) = self.selected()?;
        self.diffs.get(&diff_key(set, file?))
    }

    fn diff_request(&self) -> Option<ChangesDiffRequest> {
        let (set, file) = self.selected()?;
        let file = file?;
        if self.diffs.contains_key(&diff_key(set, file)) {
            return None;
        }
        Some(ChangesDiffRequest {
            generation: self.generation,
            set_key: set.key.clone(),
            source: set.source_of(file)?.clone(),
            file: file.clone(),
        })
    }
}

/// A file's diff is kept by its set, its path and whether it is an uncommitted edit, since an
/// errand's set can list one path twice: in its commits and in its copy.
pub(crate) fn diff_key(set: &ChangeSet, file: &ChangedFile) -> (String, String, bool) {
    (set.key.clone(), file.path.clone(), file.uncommitted)
}

/// Every scan gets a generation of its own, so a late result of an earlier one is not shown.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The hand state as the listing words it.
fn hand_state_word(state: HandState) -> &'static str {
    match state {
        HandState::Working => "working",
        HandState::NeedsDecision => "needs-decision",
        HandState::Blocked => "blocked",
        HandState::Done => "done",
        HandState::Failed => "failed",
        HandState::Unknown => "unknown",
    }
}

/// What a scan looks at: each errand of this hall session the listing gives unlanded work for,
/// ordered by its reeve as the listing orders reeves (errands no reeve owns last), and every
/// working directory a pane has (`cwds`, each pane's foreground process's and its own), leaving
/// out the errands' own worktrees, whose uncommitted edits show in their errand's set instead; a
/// landed errand shows only for what its worktree has not committed. The note says when the listing gives no work at all (an older
/// reeve), so only folders show.
pub(crate) fn changes_scan_request(
    listing: Option<&ReeveListing>,
    session: Option<&str>,
    cwds: &[String],
    generation: u64,
) -> (ChangesScanRequest, Option<String>) {
    let mut request = ChangesScanRequest {
        generation,
        ..ChangesScanRequest::default()
    };
    let mut note = None;
    if let (Some(listing), Some(session)) = (listing, session) {
        let errands: Vec<_> = listing
            .errands
            .iter()
            .filter(|errand| errand.session.in_session(session))
            .collect();
        if !errands.is_empty() && errands.iter().all(|errand| errand.work.is_none()) {
            note = Some("the listing names no errand's work: folders only".to_owned());
        }
        let rank = |owner: &str| {
            if owner.is_empty() {
                return usize::MAX;
            }
            listing
                .reeves
                .iter()
                .position(|reeve| reeve.name == owner)
                .unwrap_or(usize::MAX - 1)
        };
        let mut sources: Vec<(usize, ErrandSource)> = Vec::new();
        for errand in errands {
            let Some(work) = errand.work.as_ref() else {
                continue;
            };
            if let Some(copy) = work.copy.as_deref() {
                request.exclude.push(PathBuf::from(copy));
            }
            let (Some(branch), Some(base)) = (work.branch.as_ref(), work.base.as_ref()) else {
                continue;
            };
            let copy = work.copy.as_deref().map(PathBuf::from);
            // A landed branch has no commits to show, but its copy may hold edits not committed
            // yet (a branch with no commit of its own is landed too).
            if work.landed && copy.is_none() {
                continue;
            }
            sources.push((
                rank(&errand.owner_reeve),
                ErrandSource {
                    id: errand.id.clone(),
                    group: (!errand.owner_reeve.is_empty()).then(|| errand.owner_reeve.clone()),
                    state: hand_state_word(errand.hand_state).to_owned(),
                    repo: PathBuf::from(&work.repo),
                    branch: branch.clone(),
                    base: base.clone(),
                    copy,
                    landed: work.landed,
                },
            ));
        }
        // Stable: within a reeve, the listing's order.
        sources.sort_by_key(|(rank, source)| (*rank, source.group.clone()));
        request.errands = sources.into_iter().map(|(_, source)| source).collect();
    }
    for cwd in cwds {
        let path = PathBuf::from(cwd);
        if path.is_absolute() && !request.folders.contains(&path) {
            request.folders.push(path);
        }
    }
    (request, note)
}

/// Each pane's working directories, its foreground process's first.
fn pane_cwds<'a>(
    panes: impl IntoIterator<Item = (Option<&'a String>, Option<&'a String>)>,
) -> Vec<String> {
    panes
        .into_iter()
        .flat_map(|(foreground, own)| [foreground, own])
        .flatten()
        .cloned()
        .collect()
}

impl ClientShellState {
    fn changes_overlay_mut(&mut self) -> Option<&mut ClientChangesOverlay> {
        match self.overlay.as_mut() {
            Some(ClientShellOverlay::Changes(changes)) => Some(changes),
            _ => None,
        }
    }

    /// Starts a scan of this hall. On the local machine it first asks the server for its panes,
    /// since a snapshot can hold a pane's working directory from before a `cd`; the scan follows
    /// the answer (`receive_changes_panes`). A remote machine's paths are not this machine's, so
    /// there, or when the server cannot be asked, the scan takes the errands and what the
    /// snapshot has.
    fn start_changes_scan(&mut self, outcome: &mut ClientShellInput) {
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        let Some(changes) = self.changes_overlay_mut() else {
            return;
        };
        changes.generation = generation;
        changes.loading = true;
        changes.diffs.clear();
        changes.diff_layout.take();
        outcome.repaint = true;
        let local = self.active_endpoint_id == ClientEndpointId::Local;
        let pane_list =
            crate::api::schema::Method::PaneList(crate::api::schema::PaneListParams::default());
        // An older server does not take the pane list on the client's lane: no notice, the
        // snapshot serves.
        if local
            && self.endpoint_is_online(&self.active_endpoint_id)
            && self.supports_endpoint_method(&pane_list)
            && self.push_endpoint_method_with_kind(
                pane_list,
                PendingEndpointKind::ChangesPanes { generation },
                outcome,
            )
        {
            return;
        }
        let cwds = self
            .snapshot
            .as_deref()
            .filter(|_| local)
            .map(|snapshot| {
                pane_cwds(
                    snapshot
                        .panes
                        .iter()
                        .map(|pane| (pane.foreground_cwd.as_ref(), pane.cwd.as_ref())),
                )
            })
            .unwrap_or_default();
        self.push_changes_scan(generation, &cwds, &mut outcome.actions);
    }

    fn push_changes_scan(
        &mut self,
        generation: u64,
        cwds: &[String],
        actions: &mut Vec<ClientShellAction>,
    ) {
        let (request, note) = changes_scan_request(
            self.reeve_listing.as_ref(),
            self.config.reeve_tree_session.as_deref(),
            cwds,
            generation,
        );
        if let Some(changes) = self.changes_overlay_mut() {
            changes.note = note;
        }
        actions.push(ClientShellAction::ChangesScan(request));
    }

    /// The server's panes, asked for by `start_changes_scan`: scans with their working
    /// directories. A failed ask scans nothing (a cancelled request may start no action) and
    /// says so; `r` asks again.
    pub(super) fn receive_changes_panes(
        &mut self,
        generation: u64,
        result: Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
    ) -> (bool, Vec<ClientShellAction>) {
        let Some(changes) = self
            .changes_overlay_mut()
            .filter(|changes| changes.generation == generation)
        else {
            return (false, Vec::new());
        };
        match result {
            Ok(crate::api::schema::ResponseResult::PaneList { panes }) => {
                let cwds = pane_cwds(
                    panes
                        .iter()
                        .map(|pane| (pane.foreground_cwd.as_ref(), pane.cwd.as_ref())),
                );
                let mut actions = Vec::new();
                self.push_changes_scan(generation, &cwds, &mut actions);
                (true, actions)
            }
            Ok(_) => {
                changes.loading = false;
                changes.note = Some("the server's pane list did not read; r tries again".into());
                (true, Vec::new())
            }
            Err(error) => {
                changes.loading = false;
                changes.note = Some(format!(
                    "cannot read the panes: {}; r tries again",
                    error.message
                ));
                (true, Vec::new())
            }
        }
    }

    pub(super) fn open_changes_overlay(&mut self, outcome: &mut ClientShellInput) {
        self.overlay = Some(ClientShellOverlay::Changes(Box::new(
            ClientChangesOverlay {
                generation: 0,
                loading: true,
                sets: Vec::new(),
                selected_set: 0,
                selected_file: 0,
                focus: ChangesFocus::Sets,
                diff_scroll: 0,
                diffs: HashMap::new(),
                note: None,
                diff_layout: std::cell::RefCell::new(None),
            },
        )));
        self.start_changes_scan(outcome);
    }

    /// Scans again, keeping what shows until the new sets arrive.
    fn refresh_changes(&mut self, outcome: &mut ClientShellInput) {
        self.start_changes_scan(outcome);
    }

    /// Takes a scan's sets, keeping the selected set and file where they still are. Returns
    /// whether to repaint, and the diff to read for the file now selected.
    pub(in crate::client) fn receive_changes_scan(
        &mut self,
        generation: u64,
        sets: Vec<ChangeSet>,
    ) -> (bool, Option<ChangesDiffRequest>) {
        let Some(changes) = self.changes_overlay_mut() else {
            return (false, None);
        };
        if changes.generation != generation {
            return (false, None);
        }
        let previous = changes.selected().map(|(set, file)| {
            (
                set.key.clone(),
                file.map(|file| (file.path.clone(), file.uncommitted)),
            )
        });
        changes.sets = sets;
        changes.loading = false;
        let (set_index, file_index) = previous
            .and_then(|(key, path)| {
                let set_index = changes.sets.iter().position(|set| set.key == key)?;
                let file_index = path
                    .and_then(|(path, uncommitted)| {
                        changes.sets[set_index]
                            .files
                            .iter()
                            .position(|file| file.path == path && file.uncommitted == uncommitted)
                    })
                    .unwrap_or(0);
                Some((set_index, file_index))
            })
            .unwrap_or((0, 0));
        if (set_index, file_index) != (changes.selected_set, changes.selected_file) {
            changes.diff_scroll = 0;
        }
        changes.selected_set = set_index;
        changes.selected_file = file_index;
        (true, changes.diff_request())
    }

    /// Takes a file's diff. True when it is the one shown, so the view repaints.
    pub(in crate::client) fn receive_changes_diff(
        &mut self,
        generation: u64,
        set_key: &str,
        path: &str,
        uncommitted: bool,
        diff: FileDiff,
    ) -> bool {
        let Some(changes) = self.changes_overlay_mut() else {
            return false;
        };
        if changes.generation != generation {
            return false;
        }
        changes
            .diffs
            .insert((set_key.to_owned(), path.to_owned(), uncommitted), diff);
        // A diff read again may differ from the one laid out.
        changes.diff_layout.take();
        changes.selected().is_some_and(|(set, file)| {
            set.key == set_key
                && file.is_some_and(|f| f.path == path && f.uncommitted == uncommitted)
        })
    }

    fn request_changes_diff(&mut self, outcome: &mut ClientShellInput) {
        if let Some(request) = self
            .changes_overlay_mut()
            .and_then(|changes| changes.diff_request())
        {
            outcome
                .actions
                .push(ClientShellAction::ChangesDiff(request));
        }
    }

    fn move_changes_set(&mut self, delta: isize, outcome: &mut ClientShellInput) {
        let Some(changes) = self.changes_overlay_mut() else {
            return;
        };
        let last = changes.sets.len().saturating_sub(1);
        let next = changes.selected_set.saturating_add_signed(delta).min(last);
        if next != changes.selected_set {
            changes.selected_set = next;
            changes.selected_file = 0;
            changes.diff_scroll = 0;
            self.request_changes_diff(outcome);
        }
        outcome.repaint = true;
    }

    fn move_changes_file(&mut self, delta: isize, outcome: &mut ClientShellInput) {
        let Some(changes) = self.changes_overlay_mut() else {
            return;
        };
        let count = changes
            .sets
            .get(changes.selected_set)
            .map_or(0, |set| set.files.len());
        let next = changes
            .selected_file
            .saturating_add_signed(delta)
            .min(count.saturating_sub(1));
        if next != changes.selected_file {
            changes.selected_file = next;
            changes.diff_scroll = 0;
            self.request_changes_diff(outcome);
        }
        outcome.repaint = true;
    }

    fn scroll_changes_diff(&mut self, delta: isize, outcome: &mut ClientShellInput) {
        let max = self.hits.changes_diff_max_scroll;
        if let Some(changes) = self.changes_overlay_mut() {
            changes.diff_scroll = changes.diff_scroll.saturating_add_signed(delta).min(max);
        }
        outcome.repaint = true;
    }

    /// Moves the focused column by `delta` rows: a set, a file or a line of the diff.
    fn move_changes_focus(&mut self, delta: isize, outcome: &mut ClientShellInput) {
        match self.changes_overlay_mut().map(|changes| changes.focus) {
            Some(ChangesFocus::Sets) => self.move_changes_set(delta, outcome),
            Some(ChangesFocus::Files) => self.move_changes_file(delta, outcome),
            Some(ChangesFocus::Diff) => self.scroll_changes_diff(delta, outcome),
            None => {}
        }
    }

    fn changes_page(&self) -> isize {
        let height = match self.overlay.as_ref() {
            Some(ClientShellOverlay::Changes(changes)) if changes.focus != ChangesFocus::Diff => {
                self.hits.changes_list_height
            }
            _ => self.hits.changes_diff_height,
        };
        height.saturating_sub(1).max(1) as isize
    }

    fn set_changes_focus(&mut self, focus: ChangesFocus, outcome: &mut ClientShellInput) {
        if let Some(changes) = self.changes_overlay_mut() {
            changes.focus = focus;
        }
        outcome.repaint = true;
    }

    pub(super) fn route_changes_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) {
        use crossterm::event::{KeyEventKind, KeyModifiers};

        if key.kind == KeyEventKind::Release {
            return;
        }
        let Some(focus) = self.changes_overlay_mut().map(|changes| changes.focus) else {
            return;
        };
        let (code, modifiers) = crate::config::normalize_key_combo((key.code, key.modifiers));
        let control = modifiers.contains(KeyModifiers::CONTROL);
        let far = isize::MAX / 2;
        match code {
            KeyCode::Esc | KeyCode::Char('q') if !control => {
                self.overlay = None;
                outcome.repaint = true;
            }
            KeyCode::Char('c') if control => {
                self.overlay = None;
                outcome.repaint = true;
            }
            KeyCode::Tab if modifiers.contains(KeyModifiers::SHIFT) => {
                self.set_changes_focus(focus.previous(), outcome)
            }
            KeyCode::Tab => self.set_changes_focus(focus.next(), outcome),
            KeyCode::BackTab => self.set_changes_focus(focus.previous(), outcome),
            KeyCode::Char('r') if !control => self.refresh_changes(outcome),
            KeyCode::Down | KeyCode::Char('j') if !control => self.move_changes_focus(1, outcome),
            KeyCode::Up | KeyCode::Char('k') if !control => self.move_changes_focus(-1, outcome),
            KeyCode::PageDown | KeyCode::Char(' ') => {
                let page = self.changes_page();
                self.move_changes_focus(page, outcome);
            }
            KeyCode::Char('d') if control => {
                let page = self.changes_page();
                self.move_changes_focus(page / 2 + 1, outcome);
            }
            KeyCode::PageUp => {
                let page = self.changes_page();
                self.move_changes_focus(-page, outcome);
            }
            KeyCode::Char('u') if control => {
                let page = self.changes_page();
                self.move_changes_focus(-(page / 2 + 1), outcome);
            }
            KeyCode::Home | KeyCode::Char('g') if !control => {
                self.move_changes_focus(-far, outcome)
            }
            KeyCode::End | KeyCode::Char('G') if !control => self.move_changes_focus(far, outcome),
            KeyCode::Char('n') if !control => self.move_changes_file(1, outcome),
            KeyCode::Char('p') if !control => self.move_changes_file(-1, outcome),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l')
                if !control && focus != ChangesFocus::Diff =>
            {
                self.set_changes_focus(focus.next(), outcome);
            }
            KeyCode::Left | KeyCode::Char('h') if !control && focus != ChangesFocus::Sets => {
                self.set_changes_focus(focus.previous(), outcome);
            }
            _ => {}
        }
    }

    pub(super) fn route_changes_mouse(
        &mut self,
        mouse: MouseEvent,
        point: (u16, u16),
        outcome: &mut ClientShellInput,
    ) {
        let in_sets = super::contains(self.hits.changes_sets, point);
        let in_files = super::contains(self.hits.changes_files, point);
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta = if mouse.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                if in_sets {
                    self.move_changes_set(delta, outcome);
                } else if in_files {
                    self.move_changes_file(delta, outcome);
                } else {
                    self.scroll_changes_diff(delta * 3, outcome);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(index) = hit_index(&self.hits.changes_set_rows, point) {
                    let current = self
                        .changes_overlay_mut()
                        .map_or(0, |changes| changes.selected_set);
                    self.move_changes_set(index as isize - current as isize, outcome);
                    self.set_changes_focus(ChangesFocus::Sets, outcome);
                } else if let Some(index) = hit_index(&self.hits.changes_file_rows, point) {
                    let current = self
                        .changes_overlay_mut()
                        .map_or(0, |changes| changes.selected_file);
                    self.move_changes_file(index as isize - current as isize, outcome);
                    self.set_changes_focus(ChangesFocus::Files, outcome);
                } else if super::contains(self.hits.changes_diff, point) {
                    self.set_changes_focus(ChangesFocus::Diff, outcome);
                }
            }
            _ => {}
        }
    }
}

fn hit_index(rows: &[(Rect, usize)], point: (u16, u16)) -> Option<usize> {
    rows.iter()
        .find(|(rect, _)| super::contains(*rect, point))
        .map(|(_, index)| *index)
}
