//! hall: the Changes panel, a read-only pull request view of the work in this hall.
//!
//! A panel on the right edge, full height beside the panes, as a code editor's source control
//! bar: the change sets (each errand's branch not yet landed, grouped by its reeve, and the
//! uncommitted edits of every repository a pane stands in, in the unowned group), each with its
//! files. While the panel has the keys, the selected file's unified diff is previewed over the
//! panes to its left. The sets and each diff are read off the UI thread
//! (`crate::client::changes`); the panel shows what it has and asks for the rest.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::*;
use crate::client::changes::{
    short_reason, ChangeSet, ChangedFile, ChangesDiffRequest, ChangesIndexRequest,
    ChangesScanRequest, ChangesSearchRequest, ErrandSource, FileDiff, GitWatch, IndexedFile,
    SearchHits,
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

/// Which sets the list shows (`[changes] scope`, `a`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ChangesScope {
    /// Those of what the pane followed works on: the main pane focused last, the one the
    /// focus goes back to when the panel gives the keys back.
    #[default]
    Follow,
    /// Every set read.
    All,
}

impl ChangesScope {
    fn other(self) -> Self {
        match self {
            Self::Follow => Self::All,
            Self::All => Self::Follow,
        }
    }
}

/// The sets the list shows, as the scope and the pane followed resolve: a filter over the sets
/// read, which are always every set, so a switch shows at once with no read of git.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum ChangesView {
    #[default]
    All,
    /// A hand's pane: its errand's set, its branch and its copy's uncommitted edits.
    Errand(String),
    /// A reeve's pane: the sets of the errands it owns.
    Reeve(String),
    /// Any other pane: the sets of the repositories its working directory is in, by that
    /// directory as the pane gives it and as the scan names repositories (its real path).
    Folder { cwd: PathBuf, real: PathBuf },
    /// No pane to follow, or one with no working directory: no set.
    Nothing,
}

impl ChangesView {
    /// Whether the list shows `set`.
    pub(crate) fn shows(&self, set: &ChangeSet) -> bool {
        match self {
            Self::All => true,
            Self::Errand(id) => set.key.strip_prefix("errand:") == Some(id.as_str()),
            Self::Reeve(name) => set.group.as_deref() == Some(name.as_str()),
            Self::Folder { cwd, real } => {
                folder_root(set).is_some_and(|root| cwd.starts_with(root) || real.starts_with(root))
            }
            Self::Nothing => false,
        }
    }
}

/// A folder's set's repository, from its key; none for an errand's set.
fn folder_root(set: &ChangeSet) -> Option<&Path> {
    set.key.strip_prefix("folder:").map(Path::new)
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
    /// A word on what the panel could not look at, from the listing: set again from every
    /// read of the listing, not only at a scan.
    pub(crate) note: Option<String>,
    /// Why the last read failed, or which sets it could not read (`stale: <set>: <why>` for one
    /// that shows its last good entry, `cannot read: <set>: <why>` for one never read); the
    /// sets shown, or those sets, are the last good read's.
    pub(crate) error: Option<String>,
    /// When the read whose sets show started; none before the first. A set git failed to read
    /// since keeps its own (`stale_read`).
    pub(crate) read_at: Option<Instant>,
    /// The sets the last read could not read that show their last good entry, each with when
    /// that entry was read: the age counts from the oldest, and those sets stay dimmed until a
    /// read of them is good.
    pub(crate) stale_read: HashMap<String, Instant>,
    /// The read whose sets show is old: the whole list dims (`age`).
    pub(crate) old: bool,
    /// When the read the liege asked for (shown, focused, `r`) that runs started.
    pub(crate) scan_started: Option<Instant>,
    /// When the last read of either kind started, which the timer counts from.
    pub(crate) last_try: Option<Instant>,
    /// The panel's own read under way, its generation and start. Until it is in, the sets, the
    /// diffs and the search stay as they are; once in, only what it read differently changes.
    pub(crate) auto: Option<(u64, Instant)>,
    /// A reason to read again came while a read ran: one more read once it is in, however
    /// many came.
    pub(crate) rerun: bool,
    /// The listing changed what a read looks at since the last read.
    pub(crate) listing_changed: bool,
    /// The errands, and the copies left out of the folders, the last read looked at.
    pub(crate) read_errands: Option<(Vec<ErrandSource>, Vec<PathBuf>)>,
    /// The git files of the repositories the last read looked at, as they were stamped then.
    pub(crate) watch: GitWatch,
    /// Counts each `watch` taken, so a look at one replaced since is not acted on.
    pub(crate) watch_id: u64,
    /// A look at the git files runs off the UI thread: no other starts until it is in, hidden
    /// or not, so a look stuck on a hung mount never piles up more.
    pub(crate) looking: bool,
    /// When the panel looks at the git files and its timer next.
    pub(crate) next_look: Option<Instant>,
    /// How long ago the sets shown were read, once that is older than the panel reads on its
    /// own (`1h 20m`): the list dims and the panel says so.
    pub(crate) age: Option<String>,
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
    /// The scope `a` switched to, kept across focus changes until switched back or the panel
    /// hides; none while the list shows as `[changes] scope` says.
    pub(crate) scope: Option<ChangesScope>,
    /// The sets the list shows, resolved from the scope and the pane followed at each frame,
    /// key and tick (`sync_changes_view`).
    pub(crate) view: ChangesView,
    /// A frame resolved a new view: the next tick asks for the diff of the file it selects, if
    /// that is not read yet, while the preview shows.
    pub(crate) view_moved: bool,
    /// The working directory followed last and its real path, read once for each directory
    /// followed (`changes_view`), whatever view it resolved to.
    pub(crate) followed_real: std::cell::RefCell<Option<(PathBuf, PathBuf)>>,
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

    /// The selected set and file, while the view shows that set.
    pub(crate) fn selected(&self) -> Option<(&ChangeSet, Option<&ChangedFile>)> {
        let set = self
            .sets
            .get(self.selected_set)
            .filter(|set| self.view.shows(set))?;
        Some((set, set.files.get(self.selected_file)))
    }

    /// Whether the view shows the set at `set`.
    pub(crate) fn in_view(&self, set: usize) -> bool {
        self.sets.get(set).is_some_and(|set| self.view.shows(set))
    }

    /// The sets the view shows, with their places.
    pub(crate) fn sets_in_view(&self) -> impl Iterator<Item = (usize, &ChangeSet)> {
        self.sets
            .iter()
            .enumerate()
            .filter(|(_, set)| self.view.shows(set))
    }

    /// The view changed, or the sets under it: a selected file it no longer shows gives way to
    /// the first file it shows (under a filter, the first the filter keeps).
    pub(crate) fn settle_view(&mut self) {
        if self.shown(self.selected_set, self.selected_file)
            && self
                .sets
                .get(self.selected_set)
                .is_some_and(|set| self.selected_file < set.files.len())
        {
            return;
        }
        let Some((set, file)) = self.first_shown() else {
            return;
        };
        self.selected_set = set;
        self.selected_file = file;
        self.diff_scroll = 0;
        self.diff_target = None;
        if self.filtering() {
            self.aim_at_first_match();
        }
    }

    /// What the list shows, as its scope row words it: `All`, `This session: <errand>`,
    /// `This reeve: <reeve>`, `This folder: <repository>` (the deepest the pane stands in, or
    /// its folder when no set is of one), or `This pane` with no pane to follow.
    pub(crate) fn view_words(&self) -> (&'static str, Option<String>) {
        match &self.view {
            ChangesView::All => ("All", None),
            ChangesView::Errand(id) => ("This session: ", Some(id.clone())),
            ChangesView::Reeve(name) => ("This reeve: ", Some(name.clone())),
            ChangesView::Folder { cwd, .. } => {
                let root = self
                    .sets_in_view()
                    .filter_map(|(_, set)| folder_root(set))
                    .max_by_key(|root| root.components().count());
                let root = root.unwrap_or(cwd);
                ("This folder: ", Some(root.display().to_string()))
            }
            ChangesView::Nothing => ("This pane", None),
        }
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

    /// A read's sets as the panel shows them, the read started at `started`, its own or one
    /// asked for alike: a set git failed to read keeps its last good entry, marked stale with
    /// when that was read, or, with none, shows with why; never as though it had no changes.
    /// The panel's error names each such set, and its age and dim start again only when none
    /// is left.
    fn take_read(&mut self, sets: Vec<ChangeSet>, started: Option<Instant>) -> Vec<ChangeSet> {
        let mut stale = HashMap::new();
        let (mut kept, mut unread) = (Vec::new(), Vec::new());
        let sets = sets
            .into_iter()
            .map(|set| {
                let Some(reason) = set.failed.clone() else {
                    return set;
                };
                let word = format!("{}: {}", set.name(), short_reason(&reason));
                let Some(before) = self
                    .sets
                    .iter()
                    .find(|before| before.key == set.key && !before.files.is_empty())
                else {
                    unread.push(word);
                    return set;
                };
                kept.push(word);
                let read = self.stale_read.get(&set.key).copied().or(self.read_at);
                if let Some(read) = read {
                    stale.insert(set.key.clone(), read);
                }
                ChangeSet {
                    failed: Some(reason),
                    ..before.clone()
                }
            })
            .collect();
        // A set kept from before is stale; one never read shows nothing stale, only that it
        // cannot be read, as its row says.
        let words: Vec<String> = [("stale", kept), ("cannot read", unread)]
            .into_iter()
            .filter(|(_, sets)| !sets.is_empty())
            .map(|(word, sets)| format!("{word}: {}", sets.join("; ")))
            .collect();
        self.error = (!words.is_empty()).then(|| words.join("; "));
        self.read_at = started;
        self.old = false;
        if stale.is_empty() {
            self.age = None;
        }
        self.stale_read = stale;
        sets
    }
}

/// A file's diff is kept by its set, its path and whether it is an uncommitted edit, since an
/// errand's set can list one path twice: in its commits and in its copy.
pub(crate) fn diff_key(set: &ChangeSet, file: &ChangedFile) -> (String, String, bool) {
    (set.key.clone(), file.path.clone(), file.uncommitted)
}

/// Every scan gets a generation of its own, so a late result of an earlier one is not shown.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// How often a shown panel looks at its repositories' git files and its timer.
pub(crate) const CHANGES_LOOK: Duration = Duration::from_secs(1);

/// How old a read may get before the panel says how old it is and dims its list: twice its
/// timer, at least `CHANGES_STALE_MIN`; with the timer off, `CHANGES_STALE_UNTIMED`.
pub(crate) const CHANGES_STALE_MIN: Duration = Duration::from_secs(30);
pub(crate) const CHANGES_STALE_UNTIMED: Duration = Duration::from_secs(60);

/// When a read of the panel is old enough to say so.
pub(crate) fn changes_stale_after(refresh: Option<Duration>) -> Duration {
    refresh.map_or(CHANGES_STALE_UNTIMED, |every| {
        every.saturating_mul(2).max(CHANGES_STALE_MIN)
    })
}

/// An age as the panel words it: `45s`, `12m`, `1h 20m`, `2d 3h`.
pub(crate) fn age_words(age: Duration) -> String {
    let secs = age.as_secs();
    let (days, hours, minutes) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{minutes}m")
    } else if secs < 86_400 {
        if minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {minutes}m")
        }
    } else if hours == 0 {
        format!("{days}d")
    } else {
        format!("{days}d {hours}h")
    }
}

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

    /// The scope the list shows: the one `a` switched to, else `[changes] scope`'s.
    pub(super) fn changes_scope(&self) -> ChangesScope {
        self.changes.scope.unwrap_or(self.config.changes_scope)
    }

    /// The sets the list shows. Under follow, the main pane focused last decides (the one the
    /// focus goes back to while the panel has the keys): a hand's pane shows its errand's set,
    /// a reeve's the sets of its errands, as the listing names their panes in this session, as
    /// the reeve tree does; any other pane standing in an errand's copy of this session that
    /// errand's set (the deepest copy, for one inside another); any other its folder's
    /// repositories.
    pub(super) fn changes_view(&self) -> ChangesView {
        if self.changes_scope() == ChangesScope::All {
            return ChangesView::All;
        }
        let Some(pane_id) = self
            .changes
            .return_pane
            .clone()
            .or_else(|| self.focused_pane_id())
        else {
            return ChangesView::Nothing;
        };
        let ours = |session: &crate::client::reeve_listing::ListedSession| {
            self.config
                .reeve_tree_session
                .as_deref()
                .is_some_and(|name| session.in_session(name))
                && session.pane_id.as_deref() == Some(pane_id.as_str())
        };
        if let Some(listing) = self.reeve_listing.as_ref() {
            if let Some(errand) = listing.errands.iter().find(|errand| ours(&errand.session)) {
                return ChangesView::Errand(errand.id.clone());
            }
            if let Some(reeve) = listing.reeves.iter().find(|reeve| ours(&reeve.session)) {
                return ChangesView::Reeve(reeve.name.clone());
            }
        }
        let cwd = self
            .snapshot
            .as_deref()
            .and_then(|snapshot| snapshot.panes.iter().find(|pane| pane.pane_id == pane_id))
            .and_then(|pane| pane.foreground_cwd.as_ref().or(pane.cwd.as_ref()))
            .map(PathBuf::from)
            .filter(|cwd| cwd.is_absolute());
        let Some(cwd) = cwd else {
            return ChangesView::Nothing;
        };
        // The scan names a repository by its real path; the pane's may go through a link
        // (`/tmp`). Read once for each folder followed, and only on this machine.
        let real = {
            let mut followed = self.changes.followed_real.borrow_mut();
            match followed.as_ref() {
                Some((before, real)) if *before == cwd => real.clone(),
                _ => {
                    let real = if self.active_endpoint_id == ClientEndpointId::Local {
                        crate::worktree::canonical_or_original(&cwd)
                    } else {
                        cwd.clone()
                    };
                    *followed = Some((cwd.clone(), real.clone()));
                    real
                }
            }
        };
        // A pane in an errand's copy (a dev server, a shell to look around) works on that
        // errand, as its hand does: the listing in memory names the copies, no read of git.
        if let (Some(listing), Some(session)) = (
            self.reeve_listing.as_ref(),
            self.config.reeve_tree_session.as_deref(),
        ) {
            let errand = listing
                .errands
                .iter()
                .filter(|errand| errand.session.in_session(session))
                .filter_map(|errand| {
                    let copy = Path::new(errand.work.as_ref()?.copy.as_deref()?);
                    (copy.is_absolute() && (cwd.starts_with(copy) || real.starts_with(copy)))
                        .then(|| (copy.components().count(), errand))
                })
                .max_by_key(|(depth, _)| *depth);
            if let Some((_, errand)) = errand {
                return ChangesView::Errand(errand.id.clone());
            }
        }
        ChangesView::Folder { cwd, real }
    }

    /// Resolves the view again; a new one keeps the selected file when it still shows, else
    /// selects the first it shows. True when the view changed, so the file it selects may need
    /// its diff read: a view that shows the selection where the one before did not asks for
    /// it although the selection did not move.
    pub(super) fn sync_changes_view(&mut self) -> bool {
        let view = self.changes_view();
        if view == self.changes.view {
            return false;
        }
        self.changes.view = view;
        self.changes.settle_view();
        true
    }

    /// `a`: follow or all, the other one, kept until `a` again or the panel hides.
    fn toggle_changes_scope(&mut self, outcome: &mut ClientShellInput) {
        self.changes.scope = Some(self.changes_scope().other());
        outcome.repaint = true;
        if self.sync_changes_view() {
            self.request_changes_diff(outcome);
        }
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
        // The scope `a` switched to lasts while the panel shows: the next show starts at
        // `[changes] scope`'s (decision 80, D1).
        self.changes.scope = None;
        // Nor does it read on its own: no look, no timer, no read waiting, and its own read
        // under way, if one is, scans nothing when the server's panes come.
        self.changes.auto = None;
        self.changes.rerun = false;
        self.changes.listing_changed = false;
        self.changes.next_look = None;
    }

    /// Gives the panel's list the keys, keeping the pane that had them to give them back to.
    fn focus_changes_list(&mut self, outcome: &mut ClientShellInput) {
        if !self.changes.focused() {
            self.changes.return_pane = self.focused_pane_id();
        }
        self.changes.focus = ChangesFocus::List;
        outcome.repaint = true;
        self.sync_changes_view();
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
        let now = Instant::now();
        self.changes.scan_due = false;
        self.changes.generation = generation;
        self.changes.loading = true;
        self.changes.scan_started = Some(now);
        self.changes.last_try = Some(now);
        // This read covers whatever the panel would have read on its own.
        self.changes.auto = None;
        self.changes.rerun = false;
        self.changes.listing_changed = false;
        // A read for the search, of the sets before, is of no more use.
        self.changes.search.stop_index();
        outcome.repaint = true;
        self.ask_changes_scan(generation, outcome);
    }

    /// Asks for a scan of `generation`: the server's panes first on the local machine, the
    /// snapshot's otherwise (`start_changes_scan`).
    fn ask_changes_scan(&mut self, generation: u64, outcome: &mut ClientShellInput) {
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
        self.changes.read_errands = Some((request.errands.clone(), request.exclude.clone()));
        request
    }

    /// A read of the listing: the note on what it names is set again, and a listing that
    /// changes what a read looks at (an errand's repository, copy, branch, base, state or
    /// landing, an errand come or gone) has a shown panel read again at its next tick.
    pub(in crate::client) fn changes_listing_read(&mut self) {
        let (request, note) = changes_scan_request(
            self.reeve_listing.as_ref(),
            self.config.reeve_tree_session.as_deref(),
            &[],
            0,
        );
        self.changes.note = note;
        let changed = self
            .changes
            .read_errands
            .as_ref()
            .is_some_and(|(errands, exclude)| {
                *errands != request.errands || *exclude != request.exclude
            });
        if changed && self.changes.visible {
            self.changes.listing_changed = true;
        }
    }

    /// Whether the panel is shown and drawn, so it reads on its own: a hidden panel, or one
    /// the terminal is too narrow for, looks at nothing.
    fn changes_live(&self) -> bool {
        self.changes.visible && !self.changes.scan_due && self.changes_panel_fits()
    }

    /// The panel's own reads, at each tick of the client loop while it is shown, focused or
    /// not: once a second it looks at its timer (`[changes] refresh_interval_ms`) and has its
    /// repositories' git files looked at off the UI thread (no git process, one look at a
    /// time: `receive_changes_look`), and reads again when a file changed, the timer is due or
    /// the listing changed what it looks at. One read at a time: a reason that comes while one
    /// runs reads once more after it. The age it shows is kept up to date too.
    pub(in crate::client) fn tick_changes(&mut self, now: Instant, outcome: &mut ClientShellInput) {
        if !self.changes.visible {
            return;
        }
        // The pane followed may have changed since the last frame, or the listing under it: a
        // new view may show a file whose diff is not read, moved to or not.
        if self.sync_changes_view() {
            outcome.repaint = true;
            self.changes.view_moved = true;
        }
        if std::mem::take(&mut self.changes.view_moved) {
            self.request_changes_diff(outcome);
        }
        if !self.changes_live() {
            return;
        }
        let refresh = self.config.changes_refresh;
        let stale_after = changes_stale_after(refresh);
        let old = |read: Instant| now.saturating_duration_since(read) >= stale_after;
        // The age of the oldest read shown: a set git could not read since keeps its own.
        let oldest = self
            .changes
            .read_at
            .into_iter()
            .chain(self.changes.stale_read.values().copied())
            .min();
        let age = oldest
            .filter(|&read| old(read))
            .map(|read| age_words(now.saturating_duration_since(read)));
        let list_old = self.changes.read_at.is_some_and(old);
        if age != self.changes.age || list_old != self.changes.old {
            self.changes.age = age;
            self.changes.old = list_old;
            outcome.repaint = true;
        }
        let running = self.changes.loading || self.changes.auto.is_some();
        if std::mem::take(&mut self.changes.listing_changed) {
            self.changes.rerun = true;
        }
        if !running && self.changes.next_look.is_none_or(|at| now >= at) {
            self.changes.next_look = Some(now + CHANGES_LOOK);
            let timer = refresh.is_some_and(|every| {
                self.changes
                    .last_try
                    .is_none_or(|at| now.saturating_duration_since(at) >= every)
            });
            if timer {
                self.changes.rerun = true;
            } else if !self.changes.looking && !self.changes.watch.is_empty() {
                // The git files are looked at off the UI thread: a stat can hang on a mount
                // that does not answer.
                self.changes.looking = true;
                outcome.actions.push(ClientShellAction::ChangesLook {
                    id: self.changes.watch_id,
                    watch: self.changes.watch.clone(),
                });
            }
        }
        if self.changes.rerun && !running {
            self.changes.rerun = false;
            self.start_auto_changes_scan(now, outcome);
        }
    }

    /// Starts the panel's own read: as `r` reads, but the sets, the diffs, the search and the
    /// selection stay as they are, with no `reading git…`, until it is in.
    fn start_auto_changes_scan(&mut self, now: Instant, outcome: &mut ClientShellInput) {
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        self.changes.auto = Some((generation, now));
        self.changes.last_try = Some(now);
        self.ask_changes_scan(generation, outcome);
    }

    /// The git files the scan of `generation` stamped before it ran, kept when the scan is the
    /// one the panel waits on.
    pub(in crate::client) fn receive_changes_watch(&mut self, generation: u64, watch: GitWatch) {
        let changes = &mut self.changes;
        let auto = changes.auto.is_some_and(|(auto, _)| auto == generation);
        if auto || (changes.loading && changes.generation == generation) {
            changes.watch = watch;
            changes.watch_id += 1;
        }
    }

    /// A look at the git files of `watch_id` is in: another may start. When one changed, the
    /// panel reads again at its next tick, unless a read runs (it stamped them afresh) or the
    /// files looked at are no longer the ones it holds.
    pub(in crate::client) fn receive_changes_look(&mut self, watch_id: u64, changed: bool) {
        let changes = &mut self.changes;
        changes.looking = false;
        let running = changes.loading || changes.auto.is_some();
        if changed && watch_id == changes.watch_id && !running && self.changes_live() {
            self.changes.rerun = true;
        }
    }

    /// A scan of `generation` failed. The sets shown stay, the last good read's, and the panel
    /// says so. True when it was the one waited on, so the panel repaints.
    pub(in crate::client) fn receive_changes_scan_failure(
        &mut self,
        generation: u64,
        reason: String,
    ) -> bool {
        let changes = &mut self.changes;
        if changes.auto.is_some_and(|(auto, _)| auto == generation) {
            changes.auto = None;
            changes.error = Some(format!("stale: {reason}"));
        } else if changes.generation == generation {
            changes.loading = false;
            changes.error = Some(format!("{reason}; r tries again"));
        } else {
            return false;
        }
        changes.visible
    }

    /// The first scan of a panel shown at start, once there is a snapshot to take folders from:
    /// the reeve listing's arrival calls it, so the errands are in it too. It takes the
    /// snapshot's folders, with no wait on the server; `r` reads the live ones.
    pub(in crate::client) fn take_due_changes_scan(&mut self) -> Option<ChangesScanRequest> {
        if !self.changes.scan_due || !self.changes.visible || self.snapshot.is_none() {
            return None;
        }
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        self.changes.scan_due = false;
        self.changes.generation = generation;
        self.changes.loading = true;
        self.changes.scan_started = Some(now);
        self.changes.last_try = Some(now);
        let local = self.active_endpoint_id == ClientEndpointId::Local;
        Some(self.snapshot_changes_scan(generation, local))
    }

    /// The server's panes, asked for by `start_changes_scan`: scans with their working
    /// directories. A failed ask scans nothing (a cancelled request may start no action) and
    /// says so; `r` asks again. A failed ask of the panel's own read keeps the sets shown and
    /// says they are stale.
    pub(super) fn receive_changes_panes(
        &mut self,
        generation: u64,
        result: Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
    ) -> (bool, Vec<ClientShellAction>) {
        let auto = self
            .changes
            .auto
            .is_some_and(|(auto, _)| auto == generation);
        if !auto && self.changes.generation != generation {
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
            Ok(_) => (
                self.receive_changes_scan_failure(
                    generation,
                    "the server's pane list did not read".into(),
                ),
                Vec::new(),
            ),
            Err(error) => (
                self.receive_changes_scan_failure(
                    generation,
                    format!("cannot read the panes: {}", error.message),
                ),
                Vec::new(),
            ),
        }
    }

    /// Takes a scan's sets, keeping the selected file where it still is, and the preview's
    /// place in it. The diffs read before it are dropped, since the files may have changed. Of
    /// the panel's own read, a result that reads every set as before changes nothing (the
    /// diffs, the search and its index stay, with no `indexing…`), and one that reads some set
    /// differently drops and reads again only the sets it read differently. Returns whether to
    /// repaint, and the diff to read for the file now selected while the preview shows.
    pub(in crate::client) fn receive_changes_scan(
        &mut self,
        generation: u64,
        sets: Vec<ChangeSet>,
    ) -> (bool, Option<ChangesDiffRequest>) {
        let changes = &mut self.changes;
        let auto = changes.auto.filter(|(auto, _)| *auto == generation);
        let started = match auto {
            Some((_, started)) => Some(started),
            None if changes.generation == generation => changes.scan_started,
            None => return (false, None),
        };
        let sets = changes.take_read(sets, started);
        if auto.is_some() {
            changes.auto = None;
            if sets == changes.sets {
                return (changes.visible, None);
            }
            // Its sets show from here on: a diff or a read for the search of the sets before
            // is of no more use.
            changes.generation = generation;
            changes.search.stop_index();
        }
        // The sets read as before, by the panel's own read, and those kept from before since
        // git could not read them: their diffs and lines stay.
        let unchanged: HashSet<String> = if auto.is_some() {
            sets.iter()
                .filter(|set| {
                    changes.sets.iter().any(|before| {
                        before == *set || (set.failed.is_some() && before.same_read(set))
                    })
                })
                .map(|set| set.key.clone())
                .collect()
        } else {
            HashSet::new()
        };
        let previous = changes.selected().map(|(set, file)| {
            (
                set.key.clone(),
                file.map(|file| (file.path.clone(), file.uncommitted)),
            )
        });
        let before = std::mem::replace(&mut changes.sets, sets);
        changes.loading = false;
        changes
            .diffs
            .retain(|(set_key, _, _), _| unchanged.contains(set_key));
        changes.diff_layout.take();
        let (set_index, file_index, same) = previous
            .and_then(|(key, path)| {
                let set_index = changes.sets.iter().position(|set| set.key == key)?;
                let file_index = path.and_then(|(path, uncommitted)| {
                    changes.sets[set_index]
                        .files
                        .iter()
                        .position(|file| file.path == path && file.uncommitted == uncommitted)
                });
                Some((set_index, file_index.unwrap_or(0), file_index.is_some()))
            })
            .unwrap_or((0, 0, false));
        if !same {
            changes.diff_scroll = 0;
        }
        // A set git could not read, never read before, has no file, and a set the view leaves
        // out is not shown: the selection settles on the first file shown rather than on one
        // that is not there.
        let (set_index, file_index) = if changes.in_view(set_index)
            && changes
                .sets
                .get(set_index)
                .is_some_and(|set| file_index < set.files.len())
        {
            (set_index, file_index)
        } else {
            changes
                .sets_in_view()
                .find(|(_, set)| !set.files.is_empty())
                .map_or((0, 0), |(set, _)| (set, 0))
        };
        changes.selected_set = set_index;
        changes.selected_file = file_index;
        // The index was of the sets before: each file still listed keeps its lines and its hit
        // until its set is read again (`take_changes_index`), so a filter keeps it, and keeps
        // it selected, meanwhile. A set read as before is not read again.
        changes.carry_search_over(&before, &unchanged);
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
            .position(|&at| at == (self.changes.selected_set, self.changes.selected_file));
        // With no file shown selected, a move down starts at the first, not past it.
        let next = match current {
            Some(current) => current.saturating_add_signed(delta),
            None => usize::try_from(delta.saturating_sub(1)).unwrap_or(0),
        }
        .min(last);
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
        if self.sync_changes_view() {
            outcome.repaint = true;
            self.request_changes_diff(outcome);
        }
        if self.changes.search.editing {
            self.route_changes_search_key(key, outcome);
            return;
        }
        let preview = self.changes.focus == ChangesFocus::Preview;
        let filtering = self.changes.filtering();
        let (code, modifiers) = panel_key(key);
        let control = modifiers.contains(KeyModifiers::CONTROL);
        let plain_or_ctrl = modifiers.is_empty() || modifiers == KeyModifiers::CONTROL;
        let far = isize::MAX / 2;
        match code {
            KeyCode::Esc if preview => self.set_changes_focus(ChangesFocus::List, outcome),
            KeyCode::Esc => self.unfocus_changes(true, outcome),
            KeyCode::Char('r') if !control => self.start_changes_scan(outcome),
            // With no modifier: alt+a and ctrl+a stay a direct binding's.
            KeyCode::Char('a') if modifiers.is_empty() => self.toggle_changes_scope(outcome),
            // `d` and `u`, with ctrl or without, as in vim: half a page, from the list or the
            // preview. With no other modifier: alt+d and alt+u stay a direct binding's.
            KeyCode::Char('d') if plain_or_ctrl => {
                let page = self.changes_page();
                self.scroll_changes_diff(page / 2 + 1, outcome);
            }
            KeyCode::Char('u') if plain_or_ctrl => {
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
