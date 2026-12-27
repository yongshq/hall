//! hall: the Changes panel, a read-only pull request view of the work in this hall.
//!
//! A panel on the right edge, full height beside the panes, as a code editor's source control
//! bar: the change sets (each errand's branch not yet landed, grouped by its reeve, and the
//! uncommitted edits of every repository a pane stands in, in the unowned group), each with its
//! files. While the panel has the keys, the selected file's unified diff is previewed over the
//! panes to its left. The sets and each diff are read off the UI thread
//! (`crate::client::changes`); the panel shows what it has and asks for the rest.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::client::changes::{
    ChangeSet, ChangedFile, ChangesDiffRequest, ChangesIndexRequest, ChangesScanRequest,
    ChangesSearchRequest, ErrandSource, FileDiff, IndexedFile, SearchHits,
};
use crate::client::reeve_listing::{HandState, ReeveListing};
use crate::client::shell::changes_search::{push_query_text, ChangesSearch};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

/// Where the panel has the keys, if it has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ChangesFocus {
    /// The panes have the keys; the panel shows, no preview.
    #[default]
    Off,
    /// The panel's file list: j and k move between files, the preview follows.
    List,
    /// The preview: j and k scroll the diff.
    Preview,
}

#[derive(Debug, Default)]
pub(crate) struct ClientChangesPanel {
    /// The panel shows on the right edge (when the terminal is wide enough).
    pub(crate) visible: bool,
    /// `visible` was set by the liege, so it is kept for the next start.
    pub(crate) visible_manual: bool,
    pub(crate) focus: ChangesFocus,
    /// The pane that had the focus when the panel took the keys, given it back on Esc.
    pub(crate) return_pane: Option<String>,
    /// Shown at start with no scan yet: the first chance scans.
    pub(crate) scan_due: bool,
    /// The scan the panel waits on or shows; a result of another is dropped.
    pub(crate) generation: u64,
    /// A scan is running; the sets shown are the last scan's.
    pub(crate) loading: bool,
    pub(crate) sets: Vec<ChangeSet>,
    pub(crate) selected_set: usize,
    pub(crate) selected_file: usize,
    /// The first row of the file list in view.
    pub(crate) list_scroll: usize,
    pub(crate) diff_scroll: usize,
    /// Diffs read so far, by set key, path and whether the file is a copy's uncommitted edit.
    pub(crate) diffs: HashMap<(String, String, bool), FileDiff>,
    /// A word on what the panel could not look at.
    pub(crate) note: Option<String>,
    /// The selected diff's rows at the width last drawn, built again when either changes.
    pub(crate) diff_layout: std::cell::RefCell<Option<super::render::DiffLayout>>,
    /// The last mouse press landed on the panel or its preview, so its drags and release are
    /// the panel's too; those of a press elsewhere (a selection, a pane's own mouse) are not.
    pub(crate) mouse_press: bool,
    /// The search over the files' paths and changed lines (`/`).
    pub(crate) search: ChangesSearch,
    /// A diff line the preview scrolls to once the selected file's diff is laid out: the first
    /// match of a file selected under a filter, or the match `n` and `N` went to.
    pub(crate) diff_target: Option<usize>,
}

impl ClientChangesPanel {
    /// The panel as the saved preference leaves it: shown at start when it was shown last.
    pub(crate) fn new(visible: Option<bool>) -> Self {
        let shown = visible.unwrap_or(false);
        Self {
            visible: shown,
            visible_manual: visible.is_some(),
            scan_due: shown,
            ..Self::default()
        }
    }

    pub(crate) fn focused(&self) -> bool {
        self.focus != ChangesFocus::Off
    }

    pub(crate) fn selected(&self) -> Option<(&ChangeSet, Option<&ChangedFile>)> {
        let set = self.sets.get(self.selected_set)?;
        Some((set, set.files.get(self.selected_file)))
    }

    /// The selected file's diff, once read.
    pub(crate) fn selected_diff(&self) -> Option<&FileDiff> {
        let (set, file) = self.selected()?;
        self.diffs.get(&diff_key(set, file?))
    }

    /// Every file the list shows (under a filter, those it keeps), in the panel's order, as
    /// (set, file).
    fn files(&self) -> Vec<(usize, usize)> {
        self.sets
            .iter()
            .enumerate()
            .flat_map(|(set, s)| (0..s.files.len()).map(move |file| (set, file)))
            .filter(|&(set, file)| self.shown(set, file))
            .collect()
    }

    /// The diff to read for the selected file, while the preview shows and it is not read yet.
    /// None while a scan runs: its sets replace the diffs read, and then it is asked for.
    fn diff_request(&self) -> Option<ChangesDiffRequest> {
        if !self.focused() || self.loading {
            return None;
        }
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
/// landed errand shows only for what its worktree has not committed. The note says when the
/// listing gives no work at all (an older reeve), so only folders show.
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
    pub(super) fn changes_focused(&self) -> bool {
        self.changes.focused()
    }

    /// Whether the panel is drawn at the size last composed (any size before the first frame).
    fn changes_panel_fits(&self) -> bool {
        self.last_composed_size.is_none_or(|(cols, rows)| {
            !self
                .config
                .layout(
                    cols,
                    rows,
                    self.sidebar_collapsed,
                    self.focused_tab_count(),
                    self.sidebar_width,
                    self.config.reeve_tree_session.is_some() && self.endpoints.len() <= 1,
                    true,
                )
                .changes
                .is_empty()
        })
    }

    /// The changes key (ctrl+shift+g, prefix+d): hidden or without the keys, the panel shows
    /// and takes them; with the keys, it hides and gives them back. Where the terminal is too
    /// narrow to draw it, the key only shows or hides it, so it never takes keys unseen.
    pub(super) fn toggle_changes_panel(&mut self, outcome: &mut ClientShellInput) {
        if self.changes.focused() || (!self.changes_panel_fits() && self.changes.visible) {
            self.hide_changes_panel(outcome);
            return;
        }
        if !self.changes.visible {
            self.set_changes_visible(true, outcome);
        }
        if self.changes_panel_fits() {
            self.focus_changes_list(outcome);
        }
        // Shown or focused, the panel reads git again.
        self.start_changes_scan(outcome);
    }

    fn set_changes_visible(&mut self, visible: bool, outcome: &mut ClientShellInput) {
        self.changes.visible = visible;
        self.changes.visible_manual = true;
        // The panes are narrower or wider now.
        self.invalidate_pane_surface();
        outcome.repaint = true;
        outcome.resize = true;
        self.persist_chrome_preferences(outcome);
    }

    fn hide_changes_panel(&mut self, outcome: &mut ClientShellInput) {
        self.unfocus_changes(true, outcome);
        self.set_changes_visible(false, outcome);
        // Hidden, the panel keeps no diff and no index: the next show reads git again.
        self.changes.forget_search();
    }

    /// Gives the panel's list the keys, keeping the pane that had them to give them back to.
    fn focus_changes_list(&mut self, outcome: &mut ClientShellInput) {
        if !self.changes.focused() {
            self.changes.return_pane = self.focused_pane_id();
        }
        self.changes.focus = ChangesFocus::List;
        outcome.repaint = true;
        self.request_changes_diff(outcome);
    }

    /// The panes have the keys again; the preview closes and the panel stays. With `restore`,
    /// the pane that had the focus when the panel took it has it again, if it moved since.
    pub(super) fn unfocus_changes(&mut self, restore: bool, outcome: &mut ClientShellInput) {
        if !self.changes.focused() {
            return;
        }
        self.changes.focus = ChangesFocus::Off;
        // The query line closes; a filter on stays.
        self.changes.search.editing = false;
        outcome.repaint = true;
        let Some(pane_id) = self.changes.return_pane.take() else {
            return;
        };
        let moved = self.focused_pane_id().as_deref() != Some(pane_id.as_str());
        let exists = self
            .snapshot
            .as_deref()
            .is_some_and(|snapshot| snapshot.panes.iter().any(|pane| pane.pane_id == pane_id));
        if restore && moved && exists {
            self.push_endpoint_method(
                crate::api::schema::Method::PaneFocus(crate::api::schema::PaneTarget { pane_id }),
                outcome,
            );
        }
    }

    /// Starts a scan of this hall. On the local machine it first asks the server for its panes,
    /// since a snapshot can hold a pane's working directory from before a `cd`; the scan follows
    /// the answer (`receive_changes_panes`). A remote machine's paths are not this machine's, so
    /// there, or when the server cannot be asked, the scan takes the errands and what the
    /// snapshot has.
    pub(super) fn start_changes_scan(&mut self, outcome: &mut ClientShellInput) {
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        self.changes.scan_due = false;
        self.changes.generation = generation;
        self.changes.loading = true;
        // A read for the search, of the sets before, is of no more use.
        self.changes.search.stop_index();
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
        let request = self.snapshot_changes_scan(generation, local);
        outcome
            .actions
            .push(ClientShellAction::ChangesScan(request));
    }

    /// A scan of the errands and the folders the snapshot's panes stand in (none on a remote
    /// machine), with its note set.
    fn snapshot_changes_scan(&mut self, generation: u64, local: bool) -> ChangesScanRequest {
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
        self.changes_scan(generation, &cwds)
    }

    fn changes_scan(&mut self, generation: u64, cwds: &[String]) -> ChangesScanRequest {
        let (request, note) = changes_scan_request(
            self.reeve_listing.as_ref(),
            self.config.reeve_tree_session.as_deref(),
            cwds,
            generation,
        );
        self.changes.note = note;
        request
    }

    /// The first scan of a panel shown at start, once there is a snapshot to take folders from:
    /// the reeve listing's arrival calls it, so the errands are in it too. It takes the
    /// snapshot's folders, with no wait on the server; `r` reads the live ones.
    pub(in crate::client) fn take_due_changes_scan(&mut self) -> Option<ChangesScanRequest> {
        if !self.changes.scan_due || !self.changes.visible || self.snapshot.is_none() {
            return None;
        }
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        self.changes.scan_due = false;
        self.changes.generation = generation;
        self.changes.loading = true;
        let local = self.active_endpoint_id == ClientEndpointId::Local;
        Some(self.snapshot_changes_scan(generation, local))
    }

    /// The server's panes, asked for by `start_changes_scan`: scans with their working
    /// directories. A failed ask scans nothing (a cancelled request may start no action) and
    /// says so; `r` asks again.
    pub(super) fn receive_changes_panes(
        &mut self,
        generation: u64,
        result: Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
    ) -> (bool, Vec<ClientShellAction>) {
        if self.changes.generation != generation {
            return (false, Vec::new());
        }
        match result {
            Ok(crate::api::schema::ResponseResult::PaneList { panes }) => {
                let cwds = pane_cwds(
                    panes
                        .iter()
                        .map(|pane| (pane.foreground_cwd.as_ref(), pane.cwd.as_ref())),
                );
                let request = self.changes_scan(generation, &cwds);
                (true, vec![ClientShellAction::ChangesScan(request)])
            }
            Ok(_) => {
                self.changes.loading = false;
                self.changes.note =
                    Some("the server's pane list did not read; r tries again".into());
                (true, Vec::new())
            }
            Err(error) => {
                self.changes.loading = false;
                self.changes.note = Some(format!(
                    "cannot read the panes: {}; r tries again",
                    error.message
                ));
                (true, Vec::new())
            }
        }
    }

    /// Takes a scan's sets, keeping the selected file where it still is. The diffs read before
    /// it are dropped, since the files may have changed. Returns whether to repaint, and the
    /// diff to read for the file now selected while the preview shows.
    pub(in crate::client) fn receive_changes_scan(
        &mut self,
        generation: u64,
        sets: Vec<ChangeSet>,
    ) -> (bool, Option<ChangesDiffRequest>) {
        let changes = &mut self.changes;
        if changes.generation != generation {
            return (false, None);
        }
        let previous = changes.selected().map(|(set, file)| {
            (
                set.key.clone(),
                file.map(|file| (file.path.clone(), file.uncommitted)),
            )
        });
        let before = std::mem::replace(&mut changes.sets, sets);
        changes.loading = false;
        changes.diffs.clear();
        changes.diff_layout.take();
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
        // The index was of the sets before: each file still listed keeps its lines and its hit
        // until its set is read again (`take_changes_index`), so a filter keeps it, and keeps
        // it selected, meanwhile.
        changes.carry_search_over(&before);
        if changes.refresh_hits() {
            changes.settle_selection();
        }
        (changes.visible, changes.diff_request())
    }

    /// A search too big for a key, queued to run off the UI thread.
    pub(in crate::client) fn take_changes_search(&mut self) -> Option<ChangesSearchRequest> {
        self.changes.search.take_request()
    }

    /// A search run off the UI thread is done: its hits show, if it is the latest, and the
    /// selection settles on them. Returns whether to repaint, and the diff to read for a file
    /// it newly selected.
    pub(in crate::client) fn receive_changes_search(
        &mut self,
        generation: u64,
        hits: SearchHits,
        matched: usize,
    ) -> (bool, Option<ChangesDiffRequest>) {
        let changes = &mut self.changes;
        if !changes.receive_search(generation, hits, matched) {
            return (false, None);
        }
        let moved = changes.settle_selection();
        (
            changes.visible,
            moved.then(|| changes.diff_request()).flatten(),
        )
    }

    /// The files to read for an open search, once a scan has given the sets.
    pub(in crate::client) fn take_changes_index(&mut self) -> Option<ChangesIndexRequest> {
        self.changes.index_request()
    }

    fn request_changes_index(&mut self, outcome: &mut ClientShellInput) {
        if let Some(request) = self.changes.index_request() {
            outcome
                .actions
                .push(ClientShellAction::ChangesIndex(request));
        }
    }

    /// Takes one set's files read for the search and searches again (off the UI thread when
    /// it is big: `take_changes_search`). Under a filter that kept nothing selected, the first
    /// file it keeps now is selected, and the selected file's first match is gone to once its
    /// lines are in. Returns whether to repaint, and the diff to read for a file newly selected
    /// whose lines could not be read with the rest.
    pub(in crate::client) fn receive_changes_index(
        &mut self,
        generation: u64,
        set_key: &str,
        files: Vec<IndexedFile>,
    ) -> (bool, Option<ChangesDiffRequest>) {
        let changes = &mut self.changes;
        if !changes.receive_index(generation, set_key, files) {
            return (false, None);
        }
        let moved = changes.refresh_hits() && changes.settle_selection();
        (
            changes.visible,
            moved.then(|| changes.diff_request()).flatten(),
        )
    }

    /// Takes a file's diff. True when it is the one previewed, so the panel repaints.
    pub(in crate::client) fn receive_changes_diff(
        &mut self,
        generation: u64,
        set_key: &str,
        path: &str,
        uncommitted: bool,
        diff: FileDiff,
    ) -> bool {
        let changes = &mut self.changes;
        if changes.generation != generation {
            return false;
        }
        changes
            .diffs
            .insert((set_key.to_owned(), path.to_owned(), uncommitted), diff);
        // A diff read again may differ from the one laid out, and from the one indexed.
        changes.diff_layout.take();
        // Its lines are searched again; the selection stays, whatever they hold now.
        if changes.reindex_file(set_key, path, uncommitted) {
            changes.refresh_hits();
        }
        changes.focused()
            && changes.selected().is_some_and(|(set, file)| {
                set.key == set_key
                    && file.is_some_and(|f| f.path == path && f.uncommitted == uncommitted)
            })
    }

    fn request_changes_diff(&mut self, outcome: &mut ClientShellInput) {
        if let Some(request) = self.changes.diff_request() {
            outcome
                .actions
                .push(ClientShellAction::ChangesDiff(request));
        }
    }

    /// Selects a file by its set and place in it; the preview starts at its top.
    /// Under a filter, the preview goes to the file's first match.
    fn select_changes_file(&mut self, target: (usize, usize), outcome: &mut ClientShellInput) {
        let changes = &mut self.changes;
        if target != (changes.selected_set, changes.selected_file) {
            changes.selected_set = target.0;
            changes.selected_file = target.1;
            changes.diff_scroll = 0;
            changes.diff_target = None;
            self.request_changes_diff(outcome);
        }
        if self.changes.filtering() {
            self.changes.aim_at_first_match();
        }
        outcome.repaint = true;
    }

    /// `/`: the query line takes the keys, and the files are read for it if they are not yet.
    fn open_changes_search(&mut self, outcome: &mut ClientShellInput) {
        self.changes.search.editing = true;
        outcome.repaint = true;
        self.request_changes_index(outcome);
    }

    /// The query changed: the hits again, and under a filter that leaves the selected file out,
    /// the first file it keeps is selected; the preview goes to the first match. A search too
    /// big for a key runs off the UI thread, and that happens when its hits come.
    fn changes_query_changed(&mut self, outcome: &mut ClientShellInput) {
        outcome.repaint = true;
        self.changes.aim_when_found();
        if self.changes.refresh_hits() {
            if self.changes.settle_selection() {
                self.request_changes_diff(outcome);
            }
        } else if let Some(request) = self.changes.search.take_request() {
            outcome
                .actions
                .push(ClientShellAction::ChangesSearch(request));
        }
    }

    /// Pasted or committed text while the query line has the keys. True when it took it.
    pub(super) fn insert_changes_search_text(
        &mut self,
        text: &str,
        outcome: &mut ClientShellInput,
    ) -> bool {
        if !self.changes.focused() || !self.changes.search.editing {
            return false;
        }
        push_query_text(&mut self.changes.search.query, text);
        self.changes_query_changed(outcome);
        true
    }

    /// A key while the query line has the keys: text goes into the query, backspace and
    /// ctrl+u take it out, enter keeps the filter and gives the keys back to the list or the
    /// preview, esc clears it; up and down still move between the files it keeps.
    fn route_changes_search_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) {
        use crossterm::event::KeyModifiers;

        let (code, modifiers) = crate::config::normalize_key_combo((key.code, key.modifiers));
        let control = modifiers.contains(KeyModifiers::CONTROL);
        match code {
            KeyCode::Esc => {
                self.changes.search.editing = false;
                self.changes.search.query.clear();
                self.changes.diff_target = None;
                self.changes_query_changed(outcome);
            }
            KeyCode::Enter => {
                self.changes.search.editing = false;
                outcome.repaint = true;
            }
            KeyCode::Backspace => {
                self.changes.search.query.pop();
                self.changes_query_changed(outcome);
            }
            KeyCode::Char('u') if control => {
                self.changes.search.query.clear();
                self.changes_query_changed(outcome);
            }
            KeyCode::Down => self.move_changes_file(1, outcome),
            KeyCode::Up => self.move_changes_file(-1, outcome),
            _ => {
                if let Some(character) = crate::input::keybind_help_text_char(key) {
                    if !character.is_control() {
                        self.changes.search.query.push(character);
                        self.changes_query_changed(outcome);
                    }
                } else if let Some(binding) =
                    crate::input::resolve_direct_binding(&self.config.keybinds.keybinds, key)
                {
                    self.unfocus_changes(false, outcome);
                    self.record_binding(binding, outcome);
                }
            }
        }
    }

    /// `n` and `N` under a filter: the preview goes to the next or the previous match, through
    /// the kept files, round from the last to the first.
    fn jump_changes_match(&mut self, forward: bool, outcome: &mut ClientShellInput) {
        let Some((set, file, line)) = self.changes.next_match(forward) else {
            return;
        };
        if (set, file) != (self.changes.selected_set, self.changes.selected_file) {
            self.changes.selected_set = set;
            self.changes.selected_file = file;
            self.changes.diff_scroll = 0;
            self.request_changes_diff(outcome);
        }
        self.changes.search.current = Some((set, file, line));
        self.changes.diff_target = Some(line);
        outcome.repaint = true;
    }

    /// Moves the selection `delta` files through every set, past the headings.
    fn move_changes_file(&mut self, delta: isize, outcome: &mut ClientShellInput) {
        let files = self.changes.files();
        let Some(last) = files.len().checked_sub(1) else {
            return;
        };
        let current = files
            .iter()
            .position(|&at| at == (self.changes.selected_set, self.changes.selected_file))
            .unwrap_or(0);
        let next = current.saturating_add_signed(delta).min(last);
        self.select_changes_file(files[next], outcome);
    }

    fn scroll_changes_diff(&mut self, delta: isize, outcome: &mut ClientShellInput) {
        let max = self.hits.changes_diff_max_scroll;
        self.changes.diff_scroll = self
            .changes
            .diff_scroll
            .saturating_add_signed(delta)
            .min(max);
        outcome.repaint = true;
    }

    fn changes_page(&self) -> isize {
        self.hits.changes_diff_height.saturating_sub(1).max(1) as isize
    }

    fn set_changes_focus(&mut self, focus: ChangesFocus, outcome: &mut ClientShellInput) {
        self.changes.focus = focus;
        outcome.repaint = true;
    }

    /// A key while the panel has the keys. The changes key hides the panel; another of hall's
    /// direct keys gives the panes the keys back and does its own job; every other key stays
    /// with the panel.
    pub(super) fn route_changes_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) {
        use crossterm::event::{KeyEventKind, KeyModifiers};

        if key.kind == KeyEventKind::Release || matches!(key.code, KeyCode::Modifier(_)) {
            return;
        }
        if self
            .config
            .keybinds
            .keybinds
            .changes
            .matches_direct_key(key)
        {
            self.hide_changes_panel(outcome);
            return;
        }
        if self.changes.search.editing {
            self.route_changes_search_key(key, outcome);
            return;
        }
        let preview = self.changes.focus == ChangesFocus::Preview;
        let filtering = self.changes.filtering();
        let (code, modifiers) = panel_key(key);
        let control = modifiers.contains(KeyModifiers::CONTROL);
        let far = isize::MAX / 2;
        match code {
            KeyCode::Esc if preview => self.set_changes_focus(ChangesFocus::List, outcome),
            KeyCode::Esc => self.unfocus_changes(true, outcome),
            KeyCode::Char('r') if !control => self.start_changes_scan(outcome),
            KeyCode::Char('d') if control => {
                let page = self.changes_page();
                self.scroll_changes_diff(page / 2 + 1, outcome);
            }
            KeyCode::Char('u') if control => {
                let page = self.changes_page();
                self.scroll_changes_diff(-(page / 2 + 1), outcome);
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') if !control && !preview => {
                self.set_changes_focus(ChangesFocus::Preview, outcome)
            }
            KeyCode::Left | KeyCode::Char('h') if !control && preview => {
                self.set_changes_focus(ChangesFocus::List, outcome)
            }
            KeyCode::Down | KeyCode::Char('j') if !control => {
                if preview {
                    self.scroll_changes_diff(1, outcome);
                } else {
                    self.move_changes_file(1, outcome);
                }
            }
            KeyCode::Up | KeyCode::Char('k') if !control => {
                if preview {
                    self.scroll_changes_diff(-1, outcome);
                } else {
                    self.move_changes_file(-1, outcome);
                }
            }
            KeyCode::PageDown | KeyCode::Char(' ') if !control => {
                let page = self.changes_page();
                self.scroll_changes_diff(page, outcome);
            }
            KeyCode::PageUp => {
                let page = self.changes_page();
                self.scroll_changes_diff(-page, outcome);
            }
            KeyCode::Home | KeyCode::Char('g') if !control => {
                if preview {
                    self.scroll_changes_diff(-far, outcome);
                } else {
                    self.move_changes_file(-far, outcome);
                }
            }
            KeyCode::End | KeyCode::Char('G') if !control => {
                if preview {
                    self.scroll_changes_diff(far, outcome);
                } else {
                    self.move_changes_file(far, outcome);
                }
            }
            KeyCode::Char('/') if !control => self.open_changes_search(outcome),
            KeyCode::Char('n') if !control && preview && filtering => {
                self.jump_changes_match(true, outcome)
            }
            KeyCode::Char('N') if !control && preview && filtering => {
                self.jump_changes_match(false, outcome)
            }
            KeyCode::Char('n') if !control => self.move_changes_file(1, outcome),
            KeyCode::Char('p') if !control => self.move_changes_file(-1, outcome),
            _ => {
                if let Some(binding) =
                    crate::input::resolve_direct_binding(&self.config.keybinds.keybinds, key)
                {
                    self.unfocus_changes(false, outcome);
                    self.record_binding(binding, outcome);
                }
            }
        }
    }

    /// The mouse over the panel, or over the preview while it shows. A click on a file selects
    /// it and gives the panel the keys; a click on the preview gives it the keys; the wheel moves
    /// through the files or scrolls the diff. A click elsewhere while the panel has the keys
    /// gives them back and goes on to what it clicked. A drag or a release is the panel's only
    /// when its press was, so a selection or a pane's own drag ends over the panel as it would
    /// anywhere. True when the panel took the event.
    pub(super) fn route_changes_mouse(
        &mut self,
        mouse: MouseEvent,
        point: (u16, u16),
        outcome: &mut ClientShellInput,
    ) -> bool {
        let in_panel = super::contains(self.hits.changes_panel, point);
        let in_preview =
            self.changes.focused() && super::contains(self.hits.changes_preview, point);
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta = if mouse.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                if in_panel {
                    self.move_changes_file(delta, outcome);
                } else if in_preview {
                    self.scroll_changes_diff(delta * 3, outcome);
                } else {
                    return false;
                }
                true
            }
            MouseEventKind::Down(button) => {
                self.changes.mouse_press = in_panel || in_preview;
                if button != MouseButton::Left {
                    return self.changes.mouse_press;
                }
                if in_panel {
                    let row = self
                        .hits
                        .changes_file_rows
                        .iter()
                        .find(|(rect, _)| super::contains(*rect, point))
                        .map(|(_, at)| *at);
                    if let Some(at) = row {
                        self.select_changes_file(at, outcome);
                    }
                    if self.changes.focused() {
                        self.set_changes_focus(ChangesFocus::List, outcome);
                    } else {
                        self.focus_changes_list(outcome);
                        self.start_changes_scan(outcome);
                    }
                    true
                } else if in_preview {
                    self.set_changes_focus(ChangesFocus::Preview, outcome);
                    true
                } else {
                    self.unfocus_changes(false, outcome);
                    false
                }
            }
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) => {
                let owned = self.changes.mouse_press;
                if matches!(mouse.kind, MouseEventKind::Up(_)) {
                    self.changes.mouse_press = false;
                }
                owned
            }
            _ => in_panel || in_preview,
        }
    }
}

/// A key as the panel matches it: shift on a letter is folded into the letter, so shift+g is
/// `G` whether the terminal sends `G` or, with the kitty protocol's report-all-keys, `g` with
/// shift.
fn panel_key(key: &crate::input::TerminalKey) -> (KeyCode, crossterm::event::KeyModifiers) {
    use crossterm::event::KeyModifiers;

    let (code, mut modifiers) = crate::config::normalize_key_combo((key.code, key.modifiers));
    match code {
        KeyCode::Char(letter) if letter.is_ascii_alphabetic() => {
            let shifted = modifiers.contains(KeyModifiers::SHIFT) || letter.is_ascii_uppercase();
            modifiers.remove(KeyModifiers::SHIFT);
            let letter = if shifted {
                letter.to_ascii_uppercase()
            } else {
                letter
            };
            (KeyCode::Char(letter), modifiers)
        }
        _ => (code, modifiers),
    }
}
