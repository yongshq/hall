//! hall: the Changes view's git side, a read-only pull request view of the work in this hall.
//!
//! Two kinds of change set: an errand's branch not yet landed, diffed from where it forked off its
//! base (`git diff <base>...<branch>`, as a pull request shows it), with its copy's uncommitted
//! edits under them, and the uncommitted edits in a repository a pane of this hall stands in
//! (`git status`, `git diff HEAD`, untracked files shown as added; an untracked symlink as the
//! path it holds, never followed). Every git command here only reads: diff, status, rev-parse
//! and rev-list, with
//! optional locks off so not even the index's stat cache is written back, and nothing is fetched.
//! The scan and each file's diff run on a thread of their own and come back to the client loop as
//! events, so the view never waits on git to draw.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::ClientLoopEvent;

/// Git's empty tree: what a repository with no commit yet diffs its files against.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// The most files one set lists; the rest are counted, not listed.
pub(crate) const MAX_FILES: usize = 2000;
/// The most bytes of one file's diff that are read and shown.
const MAX_DIFF_BYTES: usize = 4 << 20;
/// The most lines of one file's diff that are kept.
pub(crate) const MAX_DIFF_LINES: usize = 20_000;
/// The most bytes of a file list (numstat, name-status, porcelain) that are read.
const MAX_LIST_BYTES: usize = 16 << 20;
/// The largest untracked file shown line by line; a larger one is listed, its body not read.
const MAX_UNTRACKED_BYTES: u64 = 1 << 20;
/// One part of a set (its commits, or its copy) keeps at most 32 MB in memory for the search,
/// its files' diffs and the index of their changed lines together (`resident_bytes`), its
/// tracked and its untracked files' together: past it, no more is read. This bounds what is
/// kept, not what git prints, which is cut at each diff's cap.
const MAX_PART_BYTES: usize = 8 * MAX_DIFF_BYTES;
/// Every set together keeps at most 128 MB in memory for the search, diffs and index together:
/// past it, no more is read, and a set not read has only its files' names searched.
pub(crate) const MAX_INDEX_BYTES: usize = 4 * MAX_PART_BYTES;
/// The most bytes of paths one `git diff` of a part's files is given, far under what a
/// command line may hold.
const MAX_PATHSPEC_BYTES: usize = 64 << 10;
/// The most changed lines, by the listing's counts, one `git diff` of a part's files after its
/// first was cut is given, so it seldom reaches one diff's cap: a file with more is read alone.
const MAX_BATCH_LINES: usize = MAX_DIFF_LINES;

/// What one scan looks at, built on the UI thread from the listing and the panes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ChangesScanRequest {
    pub(crate) generation: u64,
    /// Errands whose branch may hold unlanded work, in the order the view lists them.
    pub(crate) errands: Vec<ErrandSource>,
    /// Every working directory a pane of this hall has, deduplicated.
    pub(crate) folders: Vec<PathBuf>,
    /// Checkouts the errands cover (their worktrees), left out of the folders.
    pub(crate) exclude: Vec<PathBuf>,
}

/// One errand's work, as the listing's `work` field names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ErrandSource {
    pub(crate) id: String,
    /// The reeve that owns it, none for an errand no reeve owns.
    pub(crate) group: Option<String>,
    /// The hand's state, as the listing words it (`working`, `done` and the rest).
    pub(crate) state: String,
    pub(crate) repo: PathBuf,
    pub(crate) branch: String,
    pub(crate) base: String,
    /// The errand's worktree, whose uncommitted edits show under its commits; none when the
    /// listing names none.
    pub(crate) copy: Option<PathBuf>,
    /// The listing says the branch has landed (on its base, the holding's default or a
    /// long-lived branch): its commits are not shown, only its copy's uncommitted edits.
    pub(crate) landed: bool,
}

/// Where a set's diff comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangeSource {
    /// A branch against the point it forked from its base, in the primary checkout `repo`.
    Branch {
        repo: PathBuf,
        base: String,
        branch: String,
    },
    /// The working tree of `root` against `head` (HEAD, or the empty tree before any commit).
    Worktree { root: PathBuf, head: String },
}

impl ChangeSource {
    fn dir(&self) -> &Path {
        match self {
            Self::Branch { repo, .. } => repo,
            Self::Worktree { root, .. } => root,
        }
    }

    /// The revisions `git diff` takes for this set.
    fn range(&self) -> String {
        match self {
            Self::Branch { base, branch, .. } => format!("{base}...{branch}"),
            Self::Worktree { head, .. } => head.clone(),
        }
    }
}

/// One change set: an errand's branch or one repository's uncommitted edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangeSet {
    /// Unique within a scan: `errand:<id>` or `folder:<root>`.
    pub(crate) key: String,
    /// The reeve it is grouped under, none for the unowned group.
    pub(crate) group: Option<String>,
    pub(crate) label: String,
    /// The hand's state for an errand's set, none for a folder's.
    pub(crate) state: Option<String>,
    pub(crate) source: ChangeSource,
    /// An errand's copy, where its uncommitted files are diffed; none for a folder's set.
    pub(crate) copy: Option<ChangeSource>,
    /// Sorted by path; an errand's uncommitted files after its committed ones.
    pub(crate) files: Vec<ChangedFile>,
    /// How many changed files the set has beyond those listed.
    pub(crate) more_files: usize,
    /// What the set's diff was read from, hashed: the commits its ends name and each listed
    /// working tree file's size and time. Two reads of a set that are equal, this with them,
    /// show the same diff, so a read on the panel's own keeps the diffs and lines it has.
    pub(crate) stamp: u64,
    /// Git failed reading this set, and why: the scan gives it with no files, and the panel
    /// shows in its place the set's last good entry, marked stale, or, with none, the set and
    /// why, never nothing.
    pub(crate) failed: Option<String>,
}

impl ChangeSet {
    /// The set's name as the panel's stale word gives it: the errand, or the repository's
    /// folder.
    pub(crate) fn name(&self) -> String {
        match self.key.strip_prefix("errand:") {
            Some(id) => id.to_owned(),
            None => dir_name(self.source.dir()),
        }
    }

    /// The two read the same, whatever either says about a failed read.
    pub(crate) fn same_read(&self, other: &Self) -> bool {
        self.key == other.key
            && self.group == other.group
            && self.label == other.label
            && self.state == other.state
            && self.source == other.source
            && self.copy == other.copy
            && self.files == other.files
            && self.more_files == other.more_files
            && self.stamp == other.stamp
    }

    /// Where a file of this set is diffed: an uncommitted one in the errand's copy.
    pub(crate) fn source_of(&self, file: &ChangedFile) -> Option<&ChangeSource> {
        if file.uncommitted {
            self.copy.as_ref()
        } else {
            Some(&self.source)
        }
    }
}

/// One changed file of a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedFile {
    pub(crate) path: String,
    /// The path before a rename or copy.
    pub(crate) old_path: Option<String>,
    /// `M`, `A`, `D`, `R`, `C`, `T` or `U`, as git's name-status has it; `A` for untracked.
    pub(crate) status: char,
    /// Lines added and removed; none for a binary file.
    pub(crate) added: Option<usize>,
    pub(crate) removed: Option<usize>,
    /// An untracked file, read from disk rather than diffed by git.
    pub(crate) untracked: bool,
    /// An errand set's file from its copy's uncommitted edits, not from its commits.
    pub(crate) uncommitted: bool,
    /// An untracked entry that is no file or symlink: a repository, a directory, a FIFO and
    /// the like, listed but not read.
    pub(crate) special: Option<Special>,
}

/// What an untracked entry that is no file or symlink is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Special {
    Repository,
    Directory,
    Fifo,
    Socket,
    Device,
    Other,
}

impl Special {
    /// The word the files column shows in place of its line counts.
    pub(crate) fn short(self) -> &'static str {
        match self {
            Self::Repository => "repo",
            Self::Directory => "dir",
            Self::Fifo => "fifo",
            Self::Socket => "socket",
            Self::Device => "device",
            Self::Other => "special",
        }
    }

    /// The note the diff column shows in place of a diff.
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Self::Repository => "untracked repository, not shown",
            Self::Directory => "untracked directory, not shown",
            Self::Fifo => "untracked FIFO, not read",
            Self::Socket => "untracked socket, not read",
            Self::Device => "untracked device, not read",
            Self::Other => "untracked special file, not read",
        }
    }
}

/// What kind of line a diff line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffLineKind {
    Hunk,
    Context,
    Added,
    Removed,
    /// Git's `\ No newline at end of file` and the like.
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffLine {
    pub(crate) kind: DiffLineKind,
    pub(crate) old: Option<usize>,
    pub(crate) new: Option<usize>,
    pub(crate) text: String,
}

/// One file's diff, parsed for the view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileDiff {
    pub(crate) lines: Vec<DiffLine>,
    pub(crate) binary: bool,
    /// The diff ran past what is read or kept; the lines shown are its start.
    pub(crate) truncated: bool,
    /// Why the diff could not be read.
    pub(crate) error: Option<String>,
    /// A plain word in place of a diff, for an entry that has none to read.
    pub(crate) note: Option<String>,
}

/// A request for one file's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangesDiffRequest {
    pub(crate) generation: u64,
    pub(crate) set_key: String,
    pub(crate) source: ChangeSource,
    pub(crate) file: ChangedFile,
}

/// A request to read every listed file's diff of the sets at once, for the panel's search: one
/// `git diff` per part of a set, the files a part lists that are already read left out.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChangesIndexRequest {
    /// The scan whose sets these are.
    pub(crate) generation: u64,
    /// This read's own number: it stops once `latest` has moved past it (the panel hid, a scan
    /// started, or a newer read was asked for).
    pub(crate) ticket: u64,
    pub(crate) latest: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// The bytes of diff lines the sets may keep in all: what the search keeps less what it
    /// holds already.
    pub(crate) budget: usize,
    pub(crate) sets: Vec<IndexSetRequest>,
}

/// One set's parts: its commits' source and its copy's (or a folder's one source), each with
/// the files to read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexSetRequest {
    pub(crate) set_key: String,
    pub(crate) parts: Vec<(ChangeSource, Vec<ChangedFile>)>,
}

/// One file read for the search: its diff, for the preview, and its changed lines indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedFile {
    pub(crate) path: String,
    pub(crate) uncommitted: bool,
    pub(crate) diff: FileDiff,
    pub(crate) index: FileIndex,
}

/// Work for a thread of its own that runs it one piece after another: only the latest piece
/// waits, a newer one taking its place, so asking fast never piles up threads or runs.
struct LatestOnly<T> {
    next: Option<T>,
    /// The thread runs.
    running: bool,
    /// How many threads were started, for the tests.
    #[cfg(test)]
    started: usize,
}

impl<T> LatestOnly<T> {
    const fn new() -> Self {
        Self {
            next: None,
            running: false,
            #[cfg(test)]
            started: 0,
        }
    }
}

fn lock<T>(queue: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    queue
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Queues `work` for `queue`'s thread, in place of any still waiting, and starts that thread
/// when none runs. The thread runs the latest piece queued until none is left. The hand-over
/// is under the one lock, so a piece queued as the thread finds the queue empty starts a
/// thread of its own and is never lost. A piece that panics ends only itself: the thread goes
/// on to the piece queued meanwhile, so none is left waiting for a thread that is gone.
fn run_latest<T: Send + 'static>(
    queue: &'static std::sync::Mutex<LatestOnly<T>>,
    name: &str,
    work: T,
    run: fn(T),
) {
    let mut slot = lock(queue);
    slot.next = Some(work);
    if slot.running {
        return;
    }
    slot.running = true;
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            loop {
                let next = {
                    let mut slot = lock(queue);
                    let next = slot.next.take();
                    slot.running = next.is_some();
                    next
                };
                let Some(work) = next else {
                    return;
                };
                // The panic is told by the hook as ever; nothing the piece held is used after.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(work)));
            }
        });
    match spawned {
        #[cfg(test)]
        Ok(_) => slot.started += 1,
        #[cfg(not(test))]
        Ok(_) => {}
        Err(_) => {
            slot.running = false;
            slot.next = None;
        }
    }
}

type IndexWork = (
    ChangesIndexRequest,
    tokio::sync::mpsc::Sender<ClientLoopEvent>,
);

static INDEX_QUEUE: std::sync::Mutex<LatestOnly<IndexWork>> =
    std::sync::Mutex::new(LatestOnly::new());

/// Reads the sets' diffs on a thread of its own, one set after another, and sends each set's
/// files to the client loop as it is read, so the search fills in set by set. One thread reads
/// for the search: a read asked for while another runs waits for it, and the one running,
/// overtaken, stops at its next `git diff`, so two never read the same sets side by side.
pub(crate) fn spawn_index(
    request: ChangesIndexRequest,
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    run_latest(
        &INDEX_QUEUE,
        "hall-changes-index",
        (request, event_tx),
        |(request, event_tx)| {
            let generation = request.generation;
            run_index(&request, &mut |set_key, files| {
                event_tx
                    .blocking_send(ClientLoopEvent::ChangesIndexed {
                        generation,
                        set_key: set_key.to_owned(),
                        files,
                    })
                    .is_ok()
            });
        },
    );
}

/// Reads each set of the request, within its budget, and hands its files to `send`, set by
/// set, until `send` says no one listens or the read is overtaken. A set read once the budget
/// is spent is sent with no file, so its files' names alone are searched.
fn run_index(request: &ChangesIndexRequest, send: &mut dyn FnMut(&str, Vec<IndexedFile>) -> bool) {
    let cancelled = || request.latest.load(std::sync::atomic::Ordering::Relaxed) != request.ticket;
    let mut left = request.budget;
    for set in &request.sets {
        if cancelled() {
            return;
        }
        let files = index_set_within(set, &mut left, &cancelled);
        if cancelled() || !send(&set.set_key, files) {
            return;
        }
    }
}

/// Every file of a set's parts that could be read, its diff and its index, with no budget
/// but what one part keeps.
#[cfg(test)]
pub(crate) fn index_set(set: &IndexSetRequest) -> Vec<IndexedFile> {
    let mut left = MAX_INDEX_BYTES;
    index_set_within(set, &mut left, &|| false)
}

/// Every file of a set's parts that could be read within `left` bytes of diff lines, which
/// it takes what it kept from; each part keeps at most `MAX_PART_BYTES` of them.
fn index_set_within(
    set: &IndexSetRequest,
    left: &mut usize,
    cancelled: &dyn Fn() -> bool,
) -> Vec<IndexedFile> {
    let mut indexed = Vec::new();
    for (source, files) in &set.parts {
        let budget = (*left).min(MAX_PART_BYTES);
        let (read, spent) = read_part(source, files, budget, MAX_PATHSPEC_BYTES, cancelled);
        *left = left.saturating_sub(spent);
        indexed.extend(read.into_iter().map(|(file, mut diff)| {
            diff.lines.shrink_to_fit();
            IndexedFile {
                path: file.path.clone(),
                uncommitted: file.uncommitted,
                index: FileIndex::new(&diff),
                diff,
            }
        }));
    }
    indexed
}

/// The diffs of a part's files, and the memory they and their index take. First one `git diff`
/// of the whole part, given no path (git matches every path it is given against every file it
/// walks, which a big repository pays for on each read): its files come in path order, cut at
/// the bytes one file's diff may have, and are split at each file's header. When it is cut, the
/// rest is read with the fewest changed lines first, by the listing's counts, so what a part
/// keeps covers many files rather than a few big ones: its tracked files by `git diff`s of
/// their literal paths, as many to one as `chunk` bytes of paths and `MAX_BATCH_LINES` changed
/// lines take, its untracked files from disk, each at most as much as one is shown. A file a
/// diff's cut fell in is read alone, under its own cap, as the preview reads it, once the rest
/// is read. Once what is kept takes `budget` bytes, nothing more is read. It can pass that by
/// what one read keeps: the cap is on git's output, and a diff at its cap keeps more than that
/// once held and indexed (about 14 MB for one 4 MB diff). A file left out has its name still
/// searched, and the panel counts it as not searched. `cancelled` is asked before each read.
fn read_part<'a>(
    source: &ChangeSource,
    files: &'a [ChangedFile],
    budget: usize,
    chunk: usize,
    cancelled: &dyn Fn() -> bool,
) -> (Vec<(&'a ChangedFile, FileDiff)>, usize) {
    let mut read = Vec::new();
    let mut spent = 0;
    let worktree = matches!(source, ChangeSource::Worktree { .. });
    let mut rest: Vec<&ChangedFile> = files
        .iter()
        .filter(|file| file.untracked && worktree)
        .collect();
    let mut cut: Vec<&ChangedFile> = Vec::new();
    let tracked: Vec<&ChangedFile> = files.iter().filter(|file| !file.untracked).collect();
    if !tracked.is_empty() && spent < budget && !cancelled() {
        if let Some(diffed) = diff_files(source, &tracked, false) {
            for (file, diff) in diffed.whole {
                spent += resident_bytes(&diff);
                read.push((file, diff));
            }
            cut.extend(diffed.cut);
            rest.extend(diffed.after);
        }
    }
    rest.sort_by(smaller_first);
    while spent < budget && !cancelled() {
        let Some(&first) = rest.first() else {
            break;
        };
        if first.untracked {
            rest.remove(0);
            if let ChangeSource::Worktree { root, .. } = source {
                let diff = untracked_diff(&root.join(&first.path));
                spent += resident_bytes(&diff);
                read.push((first, diff));
            }
            continue;
        }
        let batch = next_batch(&mut rest, chunk);
        if let [file] = batch[..] {
            let diff = tracked_diff(source, file);
            spent += resident_bytes(&diff);
            read.push((file, diff));
            continue;
        }
        let Some(diffed) = diff_files(source, &batch, true) else {
            continue;
        };
        for (file, diff) in diffed.whole {
            spent += resident_bytes(&diff);
            read.push((file, diff));
        }
        cut.extend(diffed.cut);
        if !diffed.after.is_empty() {
            rest.extend(diffed.after);
            rest.sort_by(smaller_first);
        }
    }
    cut.sort_by(smaller_first);
    for file in cut {
        if spent >= budget || cancelled() {
            break;
        }
        let diff = tracked_diff(source, file);
        spent += resident_bytes(&diff);
        read.push((file, diff));
    }
    (read, spent)
}

/// A file's changed lines by the listing's counts; a file with none counted (a binary one, or
/// an untracked one too big to read) has none.
fn changed_lines(file: &ChangedFile) -> usize {
    file.added.unwrap_or(0) + file.removed.unwrap_or(0)
}

/// The order a part's files are read in once its first diff was cut: the fewest changed lines
/// first, then by path.
fn smaller_first(a: &&ChangedFile, b: &&ChangedFile) -> std::cmp::Ordering {
    changed_lines(a)
        .cmp(&changed_lines(b))
        .then_with(|| a.path.cmp(&b.path))
}

/// Takes the tracked files one `git diff` reads next out of `rest`, the smallest first: as
/// many as `chunk` bytes of their paths (and the paths they were renamed from) and
/// `MAX_BATCH_LINES` changed lines hold, and at least one. Untracked files are left in place.
fn next_batch<'a>(rest: &mut Vec<&'a ChangedFile>, chunk: usize) -> Vec<&'a ChangedFile> {
    let (mut lines, mut bytes) = (0, 0);
    let mut taken = vec![false; rest.len()];
    let mut count = 0;
    for (at, file) in rest.iter().enumerate() {
        if file.untracked {
            continue;
        }
        let (more_lines, more_bytes) = (
            changed_lines(file),
            pathspecs(file).map(|spec| spec.len() + 1).sum::<usize>(),
        );
        if count > 0 && (lines + more_lines > MAX_BATCH_LINES || bytes + more_bytes > chunk) {
            break;
        }
        lines += more_lines;
        bytes += more_bytes;
        taken[at] = true;
        count += 1;
    }
    let mut batch = Vec::with_capacity(count);
    let mut at = 0;
    rest.retain(|&file| {
        let take = taken[at];
        at += 1;
        if take {
            batch.push(file);
        }
        !take
    });
    batch
}

/// The paths `git diff` is given for a file: the one it was renamed from, then its own, each
/// taken literally, never as a pattern.
fn pathspecs(file: &ChangedFile) -> impl Iterator<Item = String> + '_ {
    file.old_path
        .iter()
        .chain(std::iter::once(&file.path))
        .map(|path| format!(":(literal){path}"))
}

/// What one `git diff` of some of a part's files gave.
struct Diffed<'a> {
    /// The files it showed whole.
    whole: Vec<(&'a ChangedFile, FileDiff)>,
    /// The file its cut fell in.
    cut: Option<&'a ChangedFile>,
    /// The files after its cut, which it did not reach.
    after: Vec<&'a ChangedFile>,
}

/// One `git diff` of `files`, cut at one file's cap; none when git failed. With `paths`, git
/// is given their literal paths; without, it diffs the whole part, and the sections of files
/// not asked for are passed over.
fn diff_files<'a>(
    source: &ChangeSource,
    files: &[&'a ChangedFile],
    paths: bool,
) -> Option<Diffed<'a>> {
    let headers: std::collections::HashMap<String, usize> = files
        .iter()
        .enumerate()
        .map(|(at, file)| (diff_header(file), at))
        .collect();
    let range = source.range();
    let specs: Vec<String> = if paths {
        files.iter().flat_map(|file| pathspecs(file)).collect()
    } else {
        Vec::new()
    };
    // The prefixes are pinned, so each section's header is the one `diff_header` builds
    // whatever `diff.noprefix`, `diff.mnemonicPrefix` or `diff.srcPrefix` say.
    let mut args = vec![
        "diff",
        "-M",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        range.as_str(),
        "--",
    ];
    args.extend(specs.iter().map(String::as_str));
    let (out, truncated) = git_capped(source.dir(), &args, MAX_DIFF_BYTES).ok()?;
    let text = String::from_utf8_lossy(&out);
    let sections = split_patch(&text);
    let last = sections.len().saturating_sub(1);
    let mut seen = vec![false; files.len()];
    let mut diffed = Diffed {
        whole: Vec::new(),
        cut: None,
        after: Vec::new(),
    };
    for (at, (header, body)) in sections.into_iter().enumerate() {
        let Some(&file) = headers.get(header) else {
            continue;
        };
        seen[file] = true;
        // The section the cut fell in is read again alone.
        if truncated && at == last {
            diffed.cut = Some(files[file]);
            continue;
        }
        diffed.whole.push((files[file], parse_unified_diff(body)));
    }
    // A cut diff of paths that showed none of its files is given up, so the next one reaches
    // further. The whole part's, given no path, may have shown only files not asked for before
    // its cut: its files not shown are read after it.
    if truncated && (!paths || seen.contains(&true)) {
        diffed.after = files
            .iter()
            .zip(&seen)
            .filter(|(_, seen)| !**seen)
            .map(|(&file, _)| file)
            .collect();
    }
    Some(diffed)
}

/// About the memory a diff read for the search takes while it is kept, with the index built
/// from it: each line and its text, and each changed line's text twice more (as written and
/// lowercased, each with a newline) and its place, as `FileIndex` keeps them.
pub(crate) fn resident_bytes(diff: &FileDiff) -> usize {
    diff.lines
        .iter()
        .map(|line| {
            let indexed = if matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed) {
                2 * (line.text.len() + 1) + 3 * std::mem::size_of::<usize>()
            } else {
                0
            };
            std::mem::size_of::<DiffLine>() + line.text.len() + indexed
        })
        .sum()
}

/// A whole patch cut at each `diff --git` line, as (that line, the section it starts). A hunk's
/// lines all start with a space, `+`, `-` or `\`, so none is taken for a header.
fn split_patch(text: &str) -> Vec<(&str, &str)> {
    let mut starts: Vec<usize> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(at);
        }
        at += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, &start)| {
            let end = starts.get(index + 1).copied().unwrap_or(text.len());
            let section = &text[start..end];
            let header = section.lines().next().unwrap_or_default();
            (header, section)
        })
        .collect()
}

/// The `diff --git` line git prints for a file: `a/old b/new`, each quoted as git quotes a path
/// with `core.quotepath=off`, only when it holds a quote, a backslash or a control character.
fn diff_header(file: &ChangedFile) -> String {
    let old = file.old_path.as_deref().unwrap_or(&file.path);
    format!(
        "diff --git {} {}",
        quote_path("a/", old),
        quote_path("b/", &file.path)
    )
}

fn quote_path(prefix: &str, path: &str) -> String {
    let needs = |c: char| c == '"' || c == '\\' || (c as u32) < 0x20 || c == '\u{7f}';
    if !path.chars().any(needs) {
        return format!("{prefix}{path}");
    }
    let mut out = String::from("\"");
    out.push_str(prefix);
    for c in path.chars() {
        match c {
            '\u{7}' => out.push_str("\\a"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{b}' => out.push_str("\\v"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if needs(c) => out.push_str(&format!("\\{:03o}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// One file's changed lines (added and removed, never context or headers), kept for the search:
/// their text and a lowercased copy, each line followed by a newline, which no query holds, so a
/// match never runs from one line into the next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileIndex {
    text: String,
    folded: String,
    /// Each changed line's place among the diff's lines, and where it starts in `text` and in
    /// `folded`.
    lines: Vec<(usize, usize, usize)>,
}

impl FileIndex {
    pub(crate) fn new(diff: &FileDiff) -> Self {
        let mut index = Self::default();
        for (at, line) in diff.lines.iter().enumerate() {
            if !matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed) {
                continue;
            }
            index.lines.push((at, index.text.len(), index.folded.len()));
            index.text.push_str(&line.text);
            index.text.push('\n');
            fold_into(&line.text, &mut index.folded);
            index.folded.push('\n');
        }
        // Kept for as long as the search is, at the size counted for it.
        index.text.shrink_to_fit();
        index.folded.shrink_to_fit();
        index.lines.shrink_to_fit();
        index
    }

    /// How many times the needle shows in the changed lines.
    pub(crate) fn count(&self, needle: &Needle) -> usize {
        needle
            .finder
            .find_iter(self.haystack(needle).as_bytes())
            .count()
    }

    /// The diff lines the needle shows in, in order.
    pub(crate) fn matching_lines(&self, needle: &Needle) -> Vec<usize> {
        let starts = |&(_, text, folded): &(usize, usize, usize)| {
            if needle.folded {
                folded
            } else {
                text
            }
        };
        let mut lines: Vec<usize> = Vec::new();
        for at in needle.finder.find_iter(self.haystack(needle).as_bytes()) {
            let line = self
                .lines
                .partition_point(|entry| starts(entry) <= at)
                .saturating_sub(1);
            let Some(&(diff_line, ..)) = self.lines.get(line) else {
                continue;
            };
            if lines.last() != Some(&diff_line) {
                lines.push(diff_line);
            }
        }
        lines
    }

    fn haystack(&self, needle: &Needle) -> &str {
        if needle.folded {
            &self.folded
        } else {
            &self.text
        }
    }

    /// The bytes a search for the needle looks through.
    pub(crate) fn search_bytes(&self, needle: &Needle) -> usize {
        self.haystack(needle).len()
    }

    /// The bytes it keeps.
    #[cfg(test)]
    pub(crate) fn size(&self) -> usize {
        self.text.len() + self.folded.len() + self.lines.len() * 3 * std::mem::size_of::<usize>()
    }
}

/// What a file of the list has of the query, while a filter is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangesHit {
    /// Only its path holds the query (or its lines are not read yet).
    Name,
    /// The query shows this many times in its changed lines.
    Lines(usize),
}

/// Each listed file's hit, by set and place in it; none for a file the query leaves out.
pub(crate) type SearchHits = Vec<Vec<Option<ChangesHit>>>;

/// What the search looks through: each listed file's path (and the path it was renamed from)
/// and its changed lines once read, by set and place in it. Shared with a search running off
/// the UI thread, so a key never copies the lines.
#[derive(Debug, Clone, Default)]
pub(crate) struct SearchCorpus {
    pub(crate) paths: Vec<Vec<(String, Option<String>)>>,
    pub(crate) index: Vec<Vec<Option<std::sync::Arc<FileIndex>>>>,
}

impl SearchCorpus {
    pub(crate) fn file(&self, set: usize, file: usize) -> Option<&FileIndex> {
        self.index.get(set)?.get(file)?.as_deref()
    }

    /// The bytes a search looks through: every read file's lines, or with `narrow` (the hits
    /// of a query this one extends), only those of the files whose lines held that one.
    pub(crate) fn search_bytes(&self, needle: &Needle, narrow: Option<&SearchHits>) -> usize {
        self.index
            .iter()
            .enumerate()
            .flat_map(|(set, row)| row.iter().enumerate().map(move |(file, f)| (set, file, f)))
            .filter(|&(set, file, _)| had_lines(narrow, set, file))
            .filter_map(|(_, _, index)| index.as_ref())
            .map(|index| index.search_bytes(needle))
            .sum()
    }
}

/// Whether a file's lines can hold a query whose prefix's hits are `narrow`: only when they
/// held the prefix. Without `narrow`, every file's can.
fn had_lines(narrow: Option<&SearchHits>, set: usize, file: usize) -> bool {
    narrow.is_none_or(|hits| {
        matches!(
            hits.get(set)
                .and_then(|row| row.get(file))
                .copied()
                .flatten(),
            Some(ChangesHit::Lines(_))
        )
    })
}

/// Every file's hit for the needle, and how many files it keeps. A file's lines are counted
/// first; a file whose lines hold none is kept when its path holds it. `narrow`, the hits of a
/// query this one extends, leaves out the lines of every file that did not hold that one.
/// `cancelled` is asked before each file, so a search no longer wanted stops early.
pub(crate) fn search(
    corpus: &SearchCorpus,
    needle: &Needle,
    narrow: Option<&SearchHits>,
    cancelled: &dyn Fn() -> bool,
) -> Option<(SearchHits, usize)> {
    let mut hits = Vec::with_capacity(corpus.paths.len());
    let mut matched = 0;
    for (set, paths) in corpus.paths.iter().enumerate() {
        let mut row = Vec::with_capacity(paths.len());
        for (file, (path, old_path)) in paths.iter().enumerate() {
            if cancelled() {
                return None;
            }
            let lines = match corpus.file(set, file) {
                Some(index) if had_lines(narrow, set, file) => index.count(needle),
                _ => 0,
            };
            let hit = if lines > 0 {
                Some(ChangesHit::Lines(lines))
            } else if needle.in_path(path)
                || old_path.as_deref().is_some_and(|old| needle.in_path(old))
            {
                Some(ChangesHit::Name)
            } else {
                None
            };
            matched += usize::from(hit.is_some());
            row.push(hit);
        }
        hits.push(row);
    }
    Some((hits, matched))
}

/// The hits to show while a search runs off the UI thread: every file whose path holds the
/// needle, cheap enough for a key, and the files whose lines held a query `keep` was for
/// (one this needle extends or shortens, so they likely hold it too), until the full hits come.
pub(crate) fn name_hits(
    corpus: &SearchCorpus,
    needle: &Needle,
    keep: Option<&SearchHits>,
) -> (SearchHits, usize) {
    let mut matched = 0;
    let hits = corpus
        .paths
        .iter()
        .enumerate()
        .map(|(set, paths)| {
            paths
                .iter()
                .enumerate()
                .map(|(file, (path, old_path))| {
                    let kept = keep
                        .and_then(|hits| hits.get(set)?.get(file).copied().flatten())
                        .filter(|hit| matches!(hit, ChangesHit::Lines(_)));
                    let hit = kept.or_else(|| {
                        (needle.in_path(path)
                            || old_path.as_deref().is_some_and(|old| needle.in_path(old)))
                        .then_some(ChangesHit::Name)
                    });
                    matched += usize::from(hit.is_some());
                    hit
                })
                .collect()
        })
        .collect();
    (hits, matched)
}

/// A search too big to run between two keys, run on the one search thread.
#[derive(Debug, Clone)]
pub(crate) struct ChangesSearchRequest {
    /// The search's own generation: a result of an older one is dropped, and one running
    /// stops once `latest` has moved past it.
    pub(crate) generation: u64,
    pub(crate) latest: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(crate) corpus: std::sync::Arc<SearchCorpus>,
    pub(crate) needle: Needle,
    pub(crate) narrow: Option<std::sync::Arc<SearchHits>>,
}

type SearchWork = (
    ChangesSearchRequest,
    tokio::sync::mpsc::Sender<ClientLoopEvent>,
);

static SEARCH_QUEUE: std::sync::Mutex<LatestOnly<SearchWork>> =
    std::sync::Mutex::new(LatestOnly::new());

/// Runs a search off the UI thread and sends its hits to the client loop, unless a newer
/// search took its place meanwhile. One thread runs the searches, one after another: a search
/// queued while another runs takes the place of any still waiting, and the running one, now
/// overtaken, stops at its next file. Fast typing so never piles up threads.
pub(crate) fn spawn_search(
    request: ChangesSearchRequest,
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    run_latest(
        &SEARCH_QUEUE,
        "hall-changes-search",
        (request, event_tx),
        |(request, event_tx)| run_search(&request, &event_tx),
    );
}

fn run_search(
    request: &ChangesSearchRequest,
    event_tx: &tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    let stale = || request.latest.load(std::sync::atomic::Ordering::Relaxed) != request.generation;
    let Some((hits, matched)) = search(
        &request.corpus,
        &request.needle,
        request.narrow.as_deref(),
        &stale,
    ) else {
        return;
    };
    let _ = event_tx.blocking_send(ClientLoopEvent::ChangesSearched {
        generation: request.generation,
        hits: Box::new(hits),
        matched,
    });
}

/// Lowercases `text` onto `out` character by character, the same way for a line and a query,
/// so a match in the one is a match in the other.
fn fold_into(text: &str, out: &mut String) {
    if text.is_ascii() {
        out.extend(
            text.bytes()
                .map(|byte| char::from(byte.to_ascii_lowercase())),
        );
    } else {
        out.extend(text.chars().flat_map(char::to_lowercase));
    }
}

/// A search query, as the panel matches it: a plain substring, any case unless it holds an
/// uppercase letter (smartcase).
#[derive(Debug, Clone)]
pub(crate) struct Needle {
    query: String,
    /// It matches any case: the query and what it is matched in are lowercased.
    folded: bool,
    finder: memchr::memmem::Finder<'static>,
}

impl Needle {
    /// None for an empty query, which matches nothing.
    pub(crate) fn new(query: &str) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let folded = !query.chars().any(char::is_uppercase);
        let mut text = String::new();
        if folded {
            fold_into(query, &mut text);
        } else {
            text.push_str(query);
        }
        Some(Self {
            finder: memchr::memmem::Finder::new(text.as_bytes()).into_owned(),
            query: query.to_owned(),
            folded,
        })
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    /// Whether it shows in a file's path.
    pub(crate) fn in_path(&self, path: &str) -> bool {
        if self.folded {
            let mut folded = String::with_capacity(path.len());
            fold_into(path, &mut folded);
            self.finder.find(folded.as_bytes()).is_some()
        } else {
            self.finder.find(path.as_bytes()).is_some()
        }
    }

    /// Where it shows in one line, as byte ranges of the line itself, in order.
    pub(crate) fn ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if !self.folded || text.is_ascii() {
            let haystack = if self.folded {
                std::borrow::Cow::Owned(text.to_ascii_lowercase())
            } else {
                std::borrow::Cow::Borrowed(text)
            };
            let len = self.finder.needle().len();
            return self
                .finder
                .find_iter(haystack.as_bytes())
                .map(|at| at..at + len)
                .collect();
        }
        // Lowercasing can change a character's length: each folded byte keeps the start and
        // the end of the character it came from.
        let mut folded = String::with_capacity(text.len());
        let mut origin: Vec<(usize, usize)> = Vec::with_capacity(text.len());
        for (at, character) in text.char_indices() {
            let end = at + character.len_utf8();
            for lower in character.to_lowercase() {
                folded.push(lower);
                origin.resize(folded.len(), (at, end));
            }
        }
        let len = self.finder.needle().len();
        self.finder
            .find_iter(folded.as_bytes())
            .map(|at| origin[at].0..origin[at + len - 1].1)
            .collect()
    }
}

/// Runs the scan on a thread of its own and sends its sets to the client loop, with the git
/// files that tell when the repositories it read change, stamped before git is run, so a change
/// made while it runs shows at the next look. A scan that panics says so, so the panel is never
/// left waiting on it.
pub(crate) fn spawn_scan(
    request: ChangesScanRequest,
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    std::thread::spawn(move || {
        let generation = request.generation;
        let read = std::panic::catch_unwind(|| {
            let watch = watch_stamps(&request);
            (scan(&request), watch)
        });
        let event = match read {
            Ok((sets, watch)) => ClientLoopEvent::ChangesScanned(generation, sets, watch),
            Err(_) => ClientLoopEvent::ChangesScanFailed(generation, "the read failed".into()),
        };
        let _ = event_tx.blocking_send(event);
    });
}

/// A git file's size, time and inode, none while it is missing: one that differs from before
/// says the repository changed. Git writes its index and refs whole and renames them into
/// place, so each write is a new inode and a new time.
pub(crate) type FileStamp = Option<(Option<std::time::SystemTime>, u64, u64)>;

/// The git files of a scan's repositories, each with its stamp.
pub(crate) type GitWatch = Vec<(PathBuf, FileStamp)>;

pub(crate) fn file_stamp(path: &Path) -> FileStamp {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((meta.modified().ok(), meta.len(), inode))
}

/// The git files a change to what a scan shows writes, found and stamped with no git process:
/// for each errand, its branch's and its base's refs and the packed refs, and its copy's index
/// and HEAD; for each folder's repository (the scan's, leaving out the errands' copies), its
/// index, its HEAD and the branch HEAD names. An edit no `git add` has touched writes none of
/// these: the panel's timer finds that.
pub(crate) fn watch_paths(request: &ChangesScanRequest) -> Vec<PathBuf> {
    fn refs(common: &Path, name: &str, paths: &mut Vec<PathBuf>) {
        paths.push(common.join("refs/heads").join(name));
        paths.push(common.join("refs/remotes").join(name));
    }
    fn worktree(info: &crate::workspace::GitWorktreeInfo, paths: &mut Vec<PathBuf>) {
        paths.push(info.git_dir.join("index"));
        let head = info.git_dir.join("HEAD");
        if let Some(name) = std::fs::read_to_string(&head)
            .ok()
            .and_then(|text| text.trim().strip_prefix("ref: ").map(str::to_owned))
        {
            paths.push(info.git_common_dir.join(name));
        }
        paths.push(head);
    }
    fn common(info: &crate::workspace::GitWorktreeInfo, paths: &mut Vec<PathBuf>) {
        paths.push(info.git_common_dir.join("packed-refs"));
        paths.push(info.git_common_dir.join("reftable/tables.list"));
    }
    let mut paths = Vec::new();
    for errand in &request.errands {
        if let Some(info) = crate::workspace::git_worktree_info(&errand.repo) {
            common(&info, &mut paths);
            refs(&info.git_common_dir, &errand.branch, &mut paths);
            refs(&info.git_common_dir, &errand.base, &mut paths);
        }
        if let Some(info) = errand
            .copy
            .as_deref()
            .and_then(crate::workspace::git_worktree_info)
        {
            worktree(&info, &mut paths);
        }
    }
    let exclude: Vec<PathBuf> = request
        .exclude
        .iter()
        .map(|path| crate::worktree::canonical_or_original(path))
        .collect();
    let mut roots: Vec<PathBuf> = Vec::new();
    for folder in &request.folders {
        let Some(root) = crate::workspace::git_status_cache_key(folder) else {
            continue;
        };
        if roots.contains(&root) || exclude.contains(&root) {
            continue;
        }
        let Some(info) = crate::workspace::git_worktree_info(&root) else {
            continue;
        };
        roots.push(root);
        common(&info, &mut paths);
        worktree(&info, &mut paths);
    }
    let mut seen = std::collections::HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    paths
}

pub(crate) fn watch_stamps(request: &ChangesScanRequest) -> GitWatch {
    watch_paths(request)
        .into_iter()
        .map(|path| {
            let stamp = file_stamp(&path);
            (path, stamp)
        })
        .collect()
}

/// Whether a git file of `watch` changed since it was stamped.
pub(crate) fn watch_changed(watch: &GitWatch) -> bool {
    watch.iter().any(|(path, stamp)| file_stamp(path) != *stamp)
}

/// Looks at the git files of the panel's watch `id` on a thread of its own, so a stat that
/// hangs (a network mount that does not answer) holds that thread and never the UI's, and
/// sends whether one changed to the client loop.
pub(crate) fn spawn_look(
    id: u64,
    watch: GitWatch,
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    std::thread::spawn(move || {
        let changed = watch_changed(&watch);
        let _ = event_tx.blocking_send(ClientLoopEvent::ChangesLooked(id, changed));
    });
}

/// A hash of what a set's diff is read from: `tips` (the commits its ends name) and each of
/// `files`, read from the working tree at `root`, with its size and time.
fn set_stamp<'a>(
    tips: &[&str],
    root: Option<&Path>,
    files: impl Iterator<Item = &'a ChangedFile>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tips.hash(&mut hasher);
    if let Some(root) = root {
        for file in files {
            file.path.hash(&mut hasher);
            file_stamp(&root.join(&file.path)).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Reads one file's diff on a thread of its own and sends it to the client loop.
pub(crate) fn spawn_diff(
    request: ChangesDiffRequest,
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    std::thread::spawn(move || {
        let diff = load_diff(&request);
        let _ = event_tx.blocking_send(ClientLoopEvent::ChangesDiff {
            generation: request.generation,
            set_key: request.set_key,
            path: request.file.path,
            uncommitted: request.file.uncommitted,
            diff: Box::new(diff),
        });
    });
}

/// Every set with changes: the errands' first, in the order asked, then each folder's
/// repository, once, unless an errand covers it. A set git failed to read is given in its place
/// with no files and why (`ChangeSet::failed`), never left out as though it had no changes.
pub(crate) fn scan(request: &ChangesScanRequest) -> Vec<ChangeSet> {
    let mut sets = Vec::new();
    for errand in &request.errands {
        match errand_set(errand) {
            Ok(Some(set)) => sets.push(set),
            Ok(None) => {}
            Err(reason) => sets.push(failed_errand_set(errand, reason)),
        }
    }
    let exclude: Vec<PathBuf> = request
        .exclude
        .iter()
        .map(|path| crate::worktree::canonical_or_original(path))
        .collect();
    let mut roots: Vec<(PathBuf, Option<String>)> = Vec::new();
    for folder in &request.folders {
        // A `.git` there that cannot be read is a set git failed to read, in the folder's
        // own name, not a folder with no repository. The repository git finds past it, as git
        // itself does, is a set of its own beside it.
        let (root, unreadable) = repo_roots(folder);
        let failed = unreadable.map(|(dir, reason)| (dir, Some(reason)));
        for (root, failed) in failed.into_iter().chain(root.map(|root| (root, None))) {
            if roots.iter().any(|(seen, _)| *seen == root) || exclude.contains(&root) {
                continue;
            }
            roots.push((root, failed));
        }
    }
    for (root, failed) in roots {
        let read = match failed {
            Some(reason) => Err(reason),
            None => folder_set(&root),
        };
        match read {
            Ok(Some(set)) => sets.push(set),
            Ok(None) => {}
            Err(reason) => sets.push(failed_folder_set(&root, reason)),
        }
    }
    sets
}

/// The repository `start` is in, as `git_status_cache_key` finds it, none when there is
/// none; an error, with the folder that holds it and why, when a `.git` on the way up to it
/// is there but cannot be read (a `.git` git may not open, a `gitdir:` file or worktree admin
/// folder it may not read), since git takes that as no repository and the folder's changes
/// would read as none. Only what is not there at all is no repository.
fn repo_root(start: &Path) -> Result<Option<PathBuf>, (PathBuf, String)> {
    match repo_roots(start) {
        (_, Some(unreadable)) => Err(unreadable),
        (root, None) => Ok(root),
    }
}

/// The repository `start` is in, as `git_status_cache_key` finds it, and the nearest `.git`
/// below it, on the way up from `start`, that is there but cannot be read, with the folder
/// that holds it and why. Git passes over that `.git` to the repository above, so a folder
/// in a nested repository it may not read gives both.
fn repo_roots(start: &Path) -> (Option<PathBuf>, Option<(PathBuf, String)>) {
    let root = crate::workspace::git_status_cache_key(start);
    let mut current = if start.is_dir() {
        Some(start)
    } else {
        start.parent()
    };
    while let Some(dir) = current {
        if root
            .as_deref()
            .is_some_and(|root| crate::worktree::canonical_or_original(dir) == root)
        {
            break;
        }
        if let Some(reason) = unreadable_git(dir) {
            return (
                root,
                Some((crate::worktree::canonical_or_original(dir), reason)),
            );
        }
        current = dir.parent();
    }
    (root, None)
}

/// Why the `.git` in `dir` is there but cannot be read: it, the `gitdir:` file it is or the
/// admin folder that names, or the `HEAD` in that, fails with anything but "not there". None
/// when there is none, or it can be read (whether git takes it as a repository or not).
fn unreadable_git(dir: &Path) -> Option<String> {
    use std::io::ErrorKind;
    let unread = |path: &Path, error: std::io::Error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidData => None,
        _ => Some(format!("{}: {}", path.display(), io_cause(&error))),
    };
    let git = dir.join(".git");
    if let Err(error) = std::fs::symlink_metadata(&git) {
        return unread(&git, error);
    }
    let admin = match std::fs::metadata(&git) {
        Ok(meta) if meta.is_dir() => git,
        Ok(_) => match std::fs::read_to_string(&git) {
            // A `.git` file that is no `gitdir:` file is no repository to git.
            Ok(text) => dir.join(text.trim().strip_prefix("gitdir:")?.trim()),
            Err(error) => return unread(&git, error),
        },
        Err(error) => return unread(&git, error),
    };
    let head = admin.join("HEAD");
    std::fs::metadata(&head)
        .err()
        .and_then(|error| unread(&head, error))
}

/// An IO error as words, without the `(os error 13)` it ends with.
fn io_cause(error: &std::io::Error) -> String {
    let text = error.to_string();
    match text.rfind(" (os error ") {
        Some(at) => text[..at].to_owned(),
        None => text,
    }
}

/// Why git failed, as short as says it: git's `fatal: <path>: <what>: <cause>` (and an IO
/// error's `<path>: <cause>`) to its cause, `Permission denied`, since the set's name already
/// says where and a line cut at the panel's width would keep the path and lose the cause.
/// Anything else is kept, less its `fatal: ` or `error: `.
pub(crate) fn short_reason(reason: &str) -> &str {
    let reason = reason.trim();
    let reason = reason
        .strip_prefix("fatal: ")
        .or_else(|| reason.strip_prefix("error: "))
        .unwrap_or(reason);
    match reason.split_once(": ") {
        Some((first, rest)) if first.contains('/') || first.starts_with('.') => {
            rest.rsplit(": ").next().unwrap_or(rest).trim()
        }
        _ => reason,
    }
}

/// An errand's set git failed to read: no files, and why.
fn failed_errand_set(errand: &ErrandSource, reason: String) -> ChangeSet {
    ChangeSet {
        key: format!("errand:{}", errand.id),
        group: errand.group.clone(),
        label: format!("{}: {}", dir_name(&errand.repo), errand.id),
        state: Some(errand.state.clone()),
        source: ChangeSource::Branch {
            repo: errand.repo.clone(),
            base: errand.base.clone(),
            branch: errand.branch.clone(),
        },
        copy: None,
        files: Vec::new(),
        more_files: 0,
        stamp: 0,
        failed: Some(reason),
    }
}

/// A repository's set git failed to read: no files, and why.
fn failed_folder_set(root: &Path, reason: String) -> ChangeSet {
    ChangeSet {
        key: format!("folder:{}", root.display()),
        group: None,
        label: format!("{}: uncommitted", dir_name(root)),
        state: None,
        source: ChangeSource::Worktree {
            root: root.to_path_buf(),
            head: "HEAD".to_owned(),
        },
        copy: None,
        files: Vec::new(),
        more_files: 0,
        stamp: 0,
        failed: Some(reason),
    }
}

/// An errand's set: its branch's commits since it forked off its base, then its copy's
/// uncommitted edits, each part sorted by path. A set with neither is none. A landed errand has
/// no commits to show, wherever it landed, so only its copy's edits count. Git failing on
/// either part, in a repository that is there, is an error, not a set with no changes.
fn errand_set(errand: &ErrandSource) -> Result<Option<ChangeSet>, String> {
    let repo = &errand.repo;
    let source = ChangeSource::Branch {
        repo: repo.clone(),
        base: errand.base.clone(),
        branch: errand.branch.clone(),
    };
    // A repository that is gone, or none, has no commits to show, as a gone copy has no edits:
    // git fails on what is there, not on what is not. One there that cannot be read fails.
    let gone = || repo_root(repo).map(|root| root.is_none());
    let (commits, mut files, mut tips) = if errand.landed || gone().map_err(|(_, why)| why)? {
        (0, Vec::new(), Vec::new())
    } else {
        branch_files(errand, &source)?.unwrap_or_default()
    };
    // A copy that is gone, or no repository, leaves the commits alone; one there that cannot be
    // read fails the set, which then shows stale, its uncommitted part with it.
    let copy_repo = errand.copy.as_deref().map(repo_root).transpose();
    let copy = match copy_repo.map_err(|(_, reason)| reason)?.flatten() {
        Some(root) => worktree_files(&root)?,
        None => None,
    };
    let copy_source = copy.as_ref().map(|(source, _, _)| source.clone());
    if let Some((_, copy_files, head)) = copy {
        tips.push(head);
        for mut file in copy_files {
            file.uncommitted = true;
            files.push(file);
        }
    }
    let more_files = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    if files.is_empty() {
        return Ok(None);
    }
    if let Some(copy) = &copy_source {
        fill_untracked_counts(copy, &mut files);
    }
    let copy_root = match &copy_source {
        Some(ChangeSource::Worktree { root, .. }) => Some(root.as_path()),
        _ => None,
    };
    let tips: Vec<&str> = tips.iter().map(String::as_str).collect();
    let stamp = set_stamp(
        &tips,
        copy_root,
        files.iter().filter(|file| file.uncommitted),
    );
    let holding = dir_name(repo);
    let label = if commits == 0 {
        format!("{holding}: {}, uncommitted", errand.id)
    } else {
        format!(
            "{holding}: {}, {commits} commit{}",
            errand.id,
            if commits == 1 { "" } else { "s" }
        )
    };
    Ok(Some(ChangeSet {
        key: format!("errand:{}", errand.id),
        group: errand.group.clone(),
        label,
        state: Some(errand.state.clone()),
        source,
        copy: copy_source,
        files,
        more_files,
        stamp,
        failed: None,
    }))
}

/// A branch's commits of its own, the files they change and the commits its two ends name.
type BranchFiles = (usize, Vec<ChangedFile>, Vec<String>);

/// How many commits a branch holds that its base does not, the files they change, and the
/// commits its two ends name; none when either end names no commit (a branch dropped since the
/// listing was read) or it has no commit of its own. Git failing is an error.
fn branch_files(
    errand: &ErrandSource,
    source: &ChangeSource,
) -> Result<Option<BranchFiles>, String> {
    let repo = &errand.repo;
    let mut tips = Vec::new();
    for name in [&errand.branch, &errand.base] {
        let Some(tip) = git_commit(repo, name)? else {
            return Ok(None);
        };
        tips.push(tip);
    }
    let out = git(
        repo,
        &[
            "rev-list",
            "--count",
            &format!("{}..{}", errand.base, errand.branch),
        ],
    )?;
    let commits = String::from_utf8_lossy(&out)
        .trim()
        .parse::<usize>()
        .map_err(|_| "git rev-list gave no count".to_owned())?;
    if commits == 0 {
        // Landed: every commit is already on the base.
        return Ok(None);
    }
    let files = tracked_files(source)?;
    if files.is_empty() {
        return Ok(None);
    }
    Ok(Some((commits, files, tips)))
}

fn folder_set(root: &Path) -> Result<Option<ChangeSet>, String> {
    let Some((source, mut files, head)) = worktree_files(root)? else {
        return Ok(None);
    };
    let more_files = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    fill_untracked_counts(&source, &mut files);
    let stamp = set_stamp(&[&head], Some(root), files.iter());
    Ok(Some(ChangeSet {
        key: format!("folder:{}", root.display()),
        group: None,
        label: format!("{}: uncommitted", dir_name(root)),
        state: None,
        source,
        copy: None,
        files,
        more_files,
        stamp,
        failed: None,
    }))
}

/// A working tree's source, its changed files and the commit its HEAD names.
type WorktreeFiles = (ChangeSource, Vec<ChangedFile>, String);

/// A working tree's uncommitted edits against its HEAD, untracked files among them, sorted by
/// path, and the commit HEAD names (none before the first); none when it has no edit, an error
/// when git fails (an index it cannot read, say), which is not the same.
/// Untracked files' line counts are left to `fill_untracked_counts`, so only those listed are
/// read. A repository with no working tree (a bare one) has no edits: none, not a failure.
fn worktree_files(root: &Path) -> Result<Option<WorktreeFiles>, String> {
    if crate::workspace::git_worktree_info(root).is_some_and(|info| info.is_bare) {
        return Ok(None);
    }
    let porcelain = match git_capped(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        MAX_LIST_BYTES,
    ) {
        Ok((porcelain, _)) => porcelain,
        // Bare by a spelling the look above does not read (`core.bare = 1`, say).
        Err(reason) if reason.contains("must be run in a work tree") => return Ok(None),
        Err(reason) => return Err(reason),
    };
    let entries = parse_porcelain(&porcelain);
    if entries.is_empty() {
        return Ok(None);
    }
    let tip = git_commit(root, "HEAD")?;
    let head = tip
        .as_ref()
        .map_or_else(|| EMPTY_TREE.to_owned(), |_| "HEAD".to_owned());
    let source = ChangeSource::Worktree {
        root: root.to_path_buf(),
        head,
    };
    let mut files = tracked_files(&source)?;
    files.extend(
        entries
            .iter()
            .filter(|entry| entry.untracked())
            .map(|entry| ChangedFile {
                path: entry.path.clone(),
                old_path: None,
                status: 'A',
                added: None,
                removed: None,
                untracked: true,
                uncommitted: false,
                special: None,
            }),
    );
    if files.is_empty() {
        return Ok(None);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Some((source, files, tip.unwrap_or_default())))
}

/// Reads the line counts of the untracked files listed, each in the working tree of `source`
/// (an errand's copy: its commits have no untracked file).
fn fill_untracked_counts(source: &ChangeSource, files: &mut [ChangedFile]) {
    let ChangeSource::Worktree { root, .. } = source else {
        return;
    };
    for file in files.iter_mut().filter(|file| file.untracked) {
        match read_untracked(&root.join(&file.path), MAX_UNTRACKED_BYTES) {
            Untracked::Bytes(bytes, _) if looks_binary(&bytes) => {}
            Untracked::Bytes(bytes, _) => {
                let newlines = bytes.iter().filter(|&&byte| byte == b'\n').count();
                let unterminated = usize::from(bytes.last().is_some_and(|&byte| byte != b'\n'));
                file.added = Some(newlines + unterminated);
                file.removed = Some(0);
            }
            Untracked::Link(_) => {
                file.added = Some(1);
                file.removed = Some(0);
            }
            Untracked::Special(special) => file.special = Some(special),
            // Its diff says why.
            Untracked::Error(_) => {
                file.added = Some(0);
                file.removed = Some(0);
            }
        }
    }
}

/// The files git's diff names for a set, with their status and line counts, sorted by path.
fn tracked_files(source: &ChangeSource) -> Result<Vec<ChangedFile>, String> {
    let range = source.range();
    let dir = source.dir();
    let numstat = git_capped(
        dir,
        &["diff", "--numstat", "-z", "-M", &range, "--"],
        MAX_LIST_BYTES,
    )?
    .0;
    let names = git_capped(
        dir,
        &["diff", "--name-status", "-z", "-M", &range, "--"],
        MAX_LIST_BYTES,
    )?
    .0;
    let counts: BTreeMap<String, (Option<usize>, Option<usize>)> = parse_numstat(&numstat)
        .into_iter()
        .map(|entry| (entry.path, (entry.added, entry.removed)))
        .collect();
    let mut files: Vec<ChangedFile> = parse_name_status(&names)
        .into_iter()
        .map(|entry| {
            let (added, removed) = counts.get(&entry.path).copied().unwrap_or((None, None));
            ChangedFile {
                path: entry.path,
                old_path: entry.old_path,
                status: entry.status,
                added,
                removed,
                untracked: false,
                uncommitted: false,
                special: None,
            }
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Reads one file's diff: git's for a tracked file, the file itself for an untracked one.
pub(crate) fn load_diff(request: &ChangesDiffRequest) -> FileDiff {
    let file = &request.file;
    if file.untracked {
        if let ChangeSource::Worktree { root, .. } = &request.source {
            return untracked_diff(&root.join(&file.path));
        }
    }
    tracked_diff(&request.source, file)
}

/// A tracked file's diff, read alone under one diff's cap. Its paths are taken literally, so
/// `a[1].txt` never matches `a1.txt` too, nor `:foo` reads as pathspec magic.
fn tracked_diff(source: &ChangeSource, file: &ChangedFile) -> FileDiff {
    let range = source.range();
    let specs: Vec<String> = pathspecs(file).collect();
    let mut args = vec!["diff", "-M", range.as_str(), "--"];
    args.extend(specs.iter().map(String::as_str));
    match git_capped(source.dir(), &args, MAX_DIFF_BYTES) {
        Ok((out, truncated)) => {
            let mut diff = parse_unified_diff(&String::from_utf8_lossy(&out));
            diff.truncated |= truncated;
            diff
        }
        Err(error) => FileDiff {
            error: Some(error),
            ..FileDiff::default()
        },
    }
}

/// What an untracked entry holds, read without following a symlink.
enum Untracked {
    /// A regular file's first bytes, up to the cap asked for; true when it has more.
    Bytes(Vec<u8>, bool),
    /// A symlink: the path it holds, which is what git stores for it.
    Link(String),
    Special(Special),
    Error(String),
}

/// Reads an untracked entry. A symlink is never followed, so one pointing at a FIFO or a
/// device cannot block the read; only a regular file is opened, and on unix opened so that it
/// cannot block either, should it be swapped for something else in between.
fn read_untracked(path: &Path, cap: u64) -> Untracked {
    let error = |error: std::io::Error| {
        Untracked::Error(format!("cannot read {}: {error}", path.display()))
    };
    let kind = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type(),
        Err(err) => return error(err),
    };
    if kind.is_symlink() {
        return match std::fs::read_link(path) {
            Ok(target) => Untracked::Link(target.to_string_lossy().into_owned()),
            Err(err) => error(err),
        };
    }
    if kind.is_dir() {
        // A nested repository is listed by its folder (`?? nested/`).
        return Untracked::Special(if std::fs::symlink_metadata(path.join(".git")).is_ok() {
            Special::Repository
        } else {
            Special::Directory
        });
    }
    if !kind.is_file() {
        return Untracked::Special(special_kind(&kind));
    }
    let file = match open_regular(path) {
        Ok(file) => file,
        Err(err) => return error(err),
    };
    match file.metadata() {
        Ok(meta) if meta.is_file() => {}
        Ok(meta) => return Untracked::Special(special_kind(&meta.file_type())),
        Err(err) => return error(err),
    }
    let mut bytes = Vec::new();
    if let Err(err) = file.take(cap + 1).read_to_end(&mut bytes) {
        return error(err);
    }
    let more = bytes.len() as u64 > cap;
    bytes.truncate(cap as usize);
    Untracked::Bytes(bytes, more)
}

#[cfg(unix)]
fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

#[cfg(not(unix))]
fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

#[cfg(unix)]
fn special_kind(kind: &std::fs::FileType) -> Special {
    use std::os::unix::fs::FileTypeExt;
    if kind.is_fifo() {
        Special::Fifo
    } else if kind.is_socket() {
        Special::Socket
    } else if kind.is_block_device() || kind.is_char_device() {
        Special::Device
    } else {
        Special::Other
    }
}

#[cfg(not(unix))]
fn special_kind(_kind: &std::fs::FileType) -> Special {
    Special::Other
}

/// An untracked entry as a diff: a file's body all added, or binary when it holds a NUL byte;
/// a symlink as git shows it, one line holding its target with no newline after it; anything
/// else a plain note.
fn untracked_diff(path: &Path) -> FileDiff {
    let (bytes, truncated) = match read_untracked(path, MAX_UNTRACKED_BYTES) {
        Untracked::Bytes(bytes, more) => (bytes, more),
        Untracked::Link(target) => {
            return FileDiff {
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
                        text: target,
                    },
                    DiffLine {
                        kind: DiffLineKind::Note,
                        old: None,
                        new: None,
                        text: "\\ No newline at end of file".into(),
                    },
                ],
                ..FileDiff::default()
            };
        }
        Untracked::Special(special) => {
            return FileDiff {
                note: Some(special.describe().to_owned()),
                ..FileDiff::default()
            };
        }
        Untracked::Error(error) => {
            return FileDiff {
                error: Some(error),
                ..FileDiff::default()
            };
        }
    };
    if looks_binary(&bytes) {
        return FileDiff {
            binary: true,
            ..FileDiff::default()
        };
    }
    let text = String::from_utf8_lossy(&bytes);
    let body: Vec<&str> = text.lines().collect();
    let mut lines = Vec::with_capacity(body.len() + 1);
    if !body.is_empty() {
        lines.push(DiffLine {
            kind: DiffLineKind::Hunk,
            old: None,
            new: None,
            text: format!("@@ -0,0 +1,{} @@", body.len()),
        });
    }
    for (index, line) in body.iter().enumerate() {
        if lines.len() > MAX_DIFF_LINES {
            return FileDiff {
                lines,
                truncated: true,
                ..FileDiff::default()
            };
        }
        lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old: None,
            new: Some(index + 1),
            text: (*line).to_owned(),
        });
    }
    FileDiff {
        lines,
        truncated,
        ..FileDiff::default()
    }
}

/// Git's own test: a NUL byte in the first 8000 bytes.
fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|&byte| byte == 0)
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// A read-only git command in `dir`: no colour, no external diff or text conversion, no optional
/// locks (so `status` writes no index), no prompt, and none of the caller's `GIT_DIR` and the
/// like, which would point it at another repository.
fn git_command(dir: &Path, args: &[&str]) -> std::process::Command {
    let mut command = crate::noninteractive_process::git_command();
    command.arg("--no-optional-locks").arg("-C").arg(dir).args([
        "-c",
        "core.quotepath=off",
        "-c",
        "color.ui=false",
    ]);
    let mut args = args.to_vec();
    if args.first() == Some(&"diff") {
        args.splice(1..1, ["--no-color", "--no-ext-diff", "--no-textconv"]);
    }
    command
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_EXTERNAL_DIFF",
        "GIT_PAGER",
    ] {
        command.env_remove(name);
    }
    command
}

#[cfg(test)]
thread_local! {
    /// How many git commands this thread ran, for the tests.
    static GIT_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The paths each git command this thread ran was given after its `--`, for the tests.
    static GIT_PATHS: std::cell::RefCell<Vec<Vec<String>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    git_capped(dir, args, MAX_LIST_BYTES).map(|(out, _)| out)
}

/// The commit `name` names in the repository at `dir`, none when it names none (a branch
/// dropped, HEAD before the first commit); an error when git fails otherwise (no repository it
/// can read, a spawn that failed), which is not the same.
fn git_commit(dir: &Path, name: &str) -> Result<Option<String>, String> {
    let rev = format!("{name}^{{commit}}");
    let args = ["rev-parse", "--verify", "--quiet", &rev];
    match git_run(dir, &args, MAX_LIST_BYTES) {
        Ok((out, _)) => {
            let tip = String::from_utf8_lossy(&out).trim().to_owned();
            Ok((!tip.is_empty()).then_some(tip))
        }
        // `--verify --quiet` exits 1, saying nothing, for a name that names no commit; git's
        // own failures exit 128.
        Err(GitFailure {
            code: Some(1),
            reason,
        }) if reason.is_none() => git_names(dir, name),
        Err(failure) => Err(failure.into()),
    }
}

/// A name that names no commit: none when it names nothing at all, an error when it names an
/// object that is not a commit git can read (a ref to an object that is not there, in a
/// repository half copied), which `^{commit}` says the same way.
fn git_names(dir: &Path, name: &str) -> Result<Option<String>, String> {
    match git_run(
        dir,
        &["rev-parse", "--verify", "--quiet", name],
        MAX_LIST_BYTES,
    ) {
        Ok((out, _)) => match String::from_utf8_lossy(&out).trim() {
            "" => Ok(None),
            oid => Err(format!("{name} names {oid}, no commit git can read")),
        },
        Err(GitFailure {
            code: Some(1),
            reason: None,
        }) => Ok(None),
        Err(failure) => Err(failure.into()),
    }
}

/// Why a git command failed: its exit code (none when it did not run or was killed) and the
/// first line it printed on stderr, if any.
struct GitFailure {
    code: Option<i32>,
    reason: Option<String>,
}

impl From<GitFailure> for String {
    fn from(failure: GitFailure) -> Self {
        failure.reason.unwrap_or_else(|| "git failed".to_owned())
    }
}

/// Runs a git command and reads at most `cap` bytes of what it prints; true when it printed
/// more, in which case it is killed rather than read to its end.
fn git_capped(dir: &Path, args: &[&str], cap: usize) -> Result<(Vec<u8>, bool), String> {
    git_run(dir, args, cap).map_err(String::from)
}

fn git_run(dir: &Path, args: &[&str], cap: usize) -> Result<(Vec<u8>, bool), GitFailure> {
    let spawned = |error: std::io::Error| GitFailure {
        code: None,
        reason: Some(format!("git: {error}")),
    };
    #[cfg(test)]
    {
        GIT_RUNS.with(|runs| runs.set(runs.get() + 1));
        let paths = args.iter().skip_while(|arg| **arg != "--").skip(1);
        let paths = paths.map(|path| (*path).to_owned()).collect();
        GIT_PATHS.with(|runs| runs.borrow_mut().push(paths));
    }
    let mut child = git_command(dir, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(spawned)?;
    let mut out = Vec::new();
    let stdout = child.stdout.take().expect("piped stdout");
    let read = stdout.take(cap as u64 + 1).read_to_end(&mut out);
    let truncated = out.len() > cap;
    if truncated {
        out.truncate(cap);
        let _ = child.kill();
        let _ = child.wait();
        return Ok((out, true));
    }
    let mut err = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = (&mut stderr).take(64 << 10).read_to_end(&mut err);
    }
    let status = child.wait().map_err(spawned)?;
    read.map_err(spawned)?;
    if status.success() {
        Ok((out, false))
    } else {
        let reason = String::from_utf8_lossy(&err)
            .lines()
            .find(|line| !line.trim().is_empty())
            .map(|line| line.trim().to_owned());
        Err(GitFailure {
            code: status.code(),
            reason,
        })
    }
}

/// One entry of `git diff --numstat -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumstatEntry {
    pub(crate) added: Option<usize>,
    pub(crate) removed: Option<usize>,
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
}

/// Parses `git diff --numstat -z`: `added\tremoved\tpath\0`, or for a rename or copy
/// `added\tremoved\t\0old\0new\0`; a binary file's counts are `-`.
pub(crate) fn parse_numstat(bytes: &[u8]) -> Vec<NumstatEntry> {
    let mut fields = bytes.split(|&byte| byte == 0);
    let mut entries = Vec::new();
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(field);
        let mut parts = text.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (path, old_path) = if path.is_empty() {
            let old = fields
                .next()
                .map(|f| String::from_utf8_lossy(f).into_owned());
            let new = fields
                .next()
                .map(|f| String::from_utf8_lossy(f).into_owned());
            match (old, new) {
                (Some(old), Some(new)) => (new, Some(old)),
                _ => continue,
            }
        } else {
            (path.to_owned(), None)
        };
        entries.push(NumstatEntry {
            added: added.parse().ok(),
            removed: removed.parse().ok(),
            path,
            old_path,
        });
    }
    entries
}

/// One entry of `git diff --name-status -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NameStatusEntry {
    pub(crate) status: char,
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
}

/// Parses `git diff --name-status -z`: `X\0path\0`, or `R<score>\0old\0new\0` for a rename and
/// `C<score>\0old\0new\0` for a copy.
pub(crate) fn parse_name_status(bytes: &[u8]) -> Vec<NameStatusEntry> {
    let mut fields = bytes.split(|&byte| byte == 0);
    let mut entries = Vec::new();
    while let Some(field) = fields.next() {
        let Some(&first) = field.first() else {
            continue;
        };
        let status = char::from(first);
        let Some(path) = fields.next() else {
            break;
        };
        let path = String::from_utf8_lossy(path).into_owned();
        if matches!(status, 'R' | 'C') {
            let Some(new) = fields.next() else {
                break;
            };
            entries.push(NameStatusEntry {
                status,
                path: String::from_utf8_lossy(new).into_owned(),
                old_path: Some(path),
            });
        } else {
            entries.push(NameStatusEntry {
                status,
                path,
                old_path: None,
            });
        }
    }
    entries
}

/// One entry of `git status --porcelain=v1 -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PorcelainEntry {
    /// The index and worktree columns, `XY`.
    pub(crate) code: [char; 2],
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
}

impl PorcelainEntry {
    pub(crate) fn untracked(&self) -> bool {
        self.code == ['?', '?']
    }
}

/// Parses `git status --porcelain=v1 -z`: `XY path\0`, followed by `old\0` when X or Y is a
/// rename or copy. Ignored files (`!!`) are skipped.
pub(crate) fn parse_porcelain(bytes: &[u8]) -> Vec<PorcelainEntry> {
    let mut fields = bytes.split(|&byte| byte == 0);
    let mut entries = Vec::new();
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let code = [char::from(field[0]), char::from(field[1])];
        let path = String::from_utf8_lossy(&field[3..]).into_owned();
        let old_path = if code.iter().any(|c| matches!(c, 'R' | 'C')) {
            fields
                .next()
                .map(|old| String::from_utf8_lossy(old).into_owned())
        } else {
            None
        };
        if code == ['!', '!'] {
            continue;
        }
        entries.push(PorcelainEntry {
            code,
            path,
            old_path,
        });
    }
    entries
}

/// Parses one file's unified diff into lines with their old and new line numbers. The header
/// before the first hunk is dropped; `Binary files ... differ` marks the diff binary.
pub(crate) fn parse_unified_diff(text: &str) -> FileDiff {
    let mut diff = FileDiff::default();
    let mut old = 0usize;
    let mut new = 0usize;
    let mut in_hunk = false;
    for line in text.lines() {
        if diff.lines.len() >= MAX_DIFF_LINES {
            diff.truncated = true;
            break;
        }
        if let Some(header) = line.strip_prefix("@@") {
            if let Some((old_start, new_start)) = hunk_starts(header) {
                old = old_start;
                new = new_start;
                in_hunk = true;
                diff.lines.push(DiffLine {
                    kind: DiffLineKind::Hunk,
                    old: None,
                    new: None,
                    text: line.to_owned(),
                });
                continue;
            }
        }
        if !in_hunk {
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                diff.binary = true;
            }
            continue;
        }
        if line.starts_with("diff --git ") {
            // A second file in the same output: its header until its first hunk.
            in_hunk = false;
            continue;
        }
        let (kind, old_no, new_no, body) = match line.as_bytes().first() {
            Some(b'+') => {
                new += 1;
                (DiffLineKind::Added, None, Some(new), &line[1..])
            }
            Some(b'-') => {
                old += 1;
                (DiffLineKind::Removed, Some(old), None, &line[1..])
            }
            Some(b' ') => {
                old += 1;
                new += 1;
                (DiffLineKind::Context, Some(old), Some(new), &line[1..])
            }
            Some(b'\\') => (DiffLineKind::Note, None, None, line),
            // An empty context line, when a tool strips its trailing space.
            None => {
                old += 1;
                new += 1;
                (DiffLineKind::Context, Some(old), Some(new), "")
            }
            Some(_) => continue,
        };
        diff.lines.push(DiffLine {
            kind,
            old: old_no,
            new: new_no,
            text: body.to_owned(),
        });
    }
    diff
}

/// The old and new start lines of a hunk header ` -a,b +c,d @@ ...`, each the number of the
/// line before the hunk's first, so counting up from it numbers the hunk's lines.
fn hunk_starts(header: &str) -> Option<(usize, usize)> {
    let mut parts = header.split_whitespace();
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let start = |range: &str| -> Option<usize> {
        let mut numbers = range.split(',');
        let start: usize = numbers.next()?.parse().ok()?;
        let count: usize = match numbers.next() {
            Some(count) => count.parse().ok()?,
            None => 1,
        };
        // A hunk with no lines on a side names the line before it, so it starts there.
        Some(if count == 0 {
            start
        } else {
            start.saturating_sub(1)
        })
    };
    Some((start(old)?, start(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_reads_counts_binaries_and_renames() {
        let bytes = b"3\t1\tsrc/a.rs\0-\t-\tlogo.png\0\x30\t0\t\0old/name.rs\0new/name.rs\0";
        assert_eq!(
            parse_numstat(bytes),
            vec![
                NumstatEntry {
                    added: Some(3),
                    removed: Some(1),
                    path: "src/a.rs".into(),
                    old_path: None,
                },
                NumstatEntry {
                    added: None,
                    removed: None,
                    path: "logo.png".into(),
                    old_path: None,
                },
                NumstatEntry {
                    added: Some(0),
                    removed: Some(0),
                    path: "new/name.rs".into(),
                    old_path: Some("old/name.rs".into()),
                },
            ]
        );
    }

    #[test]
    fn name_status_reads_letters_and_rename_pairs() {
        let bytes = b"M\0src/a.rs\0R087\0old.rs\0new.rs\0D\0gone.txt\0A\0with\ttab.txt\0";
        assert_eq!(
            parse_name_status(bytes),
            vec![
                NameStatusEntry {
                    status: 'M',
                    path: "src/a.rs".into(),
                    old_path: None
                },
                NameStatusEntry {
                    status: 'R',
                    path: "new.rs".into(),
                    old_path: Some("old.rs".into())
                },
                NameStatusEntry {
                    status: 'D',
                    path: "gone.txt".into(),
                    old_path: None
                },
                NameStatusEntry {
                    status: 'A',
                    path: "with\ttab.txt".into(),
                    old_path: None
                },
            ]
        );
    }

    #[test]
    fn porcelain_reads_codes_untracked_and_renames_and_skips_ignored() {
        let bytes = b" M src/a.rs\0?? notes/new file.md\0R  new.rs\0old.rs\0!! target/x\0";
        let entries = parse_porcelain(bytes);
        assert_eq!(
            entries,
            vec![
                PorcelainEntry {
                    code: [' ', 'M'],
                    path: "src/a.rs".into(),
                    old_path: None
                },
                PorcelainEntry {
                    code: ['?', '?'],
                    path: "notes/new file.md".into(),
                    old_path: None
                },
                PorcelainEntry {
                    code: ['R', ' '],
                    path: "new.rs".into(),
                    old_path: Some("old.rs".into())
                },
            ]
        );
        assert!(entries[1].untracked());
        assert!(!entries[0].untracked());
    }

    #[test]
    fn unified_diff_numbers_old_and_new_lines() {
        let text = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n\
@@ -2,3 +2,4 @@ fn main\n ctx\n-gone\n+came\n+also\n ctx2\n\\ No newline at end of file\n";
        let diff = parse_unified_diff(text);
        assert!(!diff.binary);
        let kinds: Vec<_> = diff
            .lines
            .iter()
            .map(|line| (line.kind, line.old, line.new, line.text.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (DiffLineKind::Hunk, None, None, "@@ -2,3 +2,4 @@ fn main"),
                (DiffLineKind::Context, Some(2), Some(2), "ctx"),
                (DiffLineKind::Removed, Some(3), None, "gone"),
                (DiffLineKind::Added, None, Some(3), "came"),
                (DiffLineKind::Added, None, Some(4), "also"),
                (DiffLineKind::Context, Some(4), Some(5), "ctx2"),
                (
                    DiffLineKind::Note,
                    None,
                    None,
                    "\\ No newline at end of file"
                ),
            ]
        );
    }

    #[test]
    fn unified_diff_of_a_new_file_starts_at_line_one_and_a_binary_is_marked() {
        let diff = parse_unified_diff("--- /dev/null\n+++ b/f\n@@ -0,0 +1,2 @@\n+a\n+b\n");
        assert_eq!(diff.lines[1].new, Some(1));
        assert_eq!(diff.lines[2].new, Some(2));
        let binary = parse_unified_diff(
            "diff --git a/x.png b/x.png\nindex 1..2\nBinary files a/x.png and b/x.png differ\n",
        );
        assert!(binary.binary);
        assert!(binary.lines.is_empty());
    }

    #[test]
    fn a_diff_past_the_line_cap_is_truncated() {
        let mut text = String::from("@@ -1,0 +1,30000 @@\n");
        for _ in 0..30_000 {
            text.push_str("+x\n");
        }
        let diff = parse_unified_diff(&text);
        assert!(diff.truncated);
        assert_eq!(diff.lines.len(), MAX_DIFF_LINES);
    }

    // Fixture repositories, each in a directory of its own under the system's temp directory.

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(name: &str) -> Fixture {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "hall-changes-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Fixture(crate::worktree::canonical_or_original(&path))
    }

    fn run(repo: &Path, args: &[&str]) {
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

    fn write(repo: &Path, path: &str, body: &[u8]) {
        let path = repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    /// A repository on `main` with three committed files.
    fn repo(base: &Path) -> PathBuf {
        let repo = base.join("holding");
        std::fs::create_dir_all(&repo).unwrap();
        run(&repo, &["init", "--quiet", "-b", "main"]);
        run(&repo, &["config", "user.email", "hall@example.invalid"]);
        run(&repo, &["config", "user.name", "Hall Test"]);
        run(&repo, &["config", "commit.gpgsign", "false"]);
        write(&repo, "src/lib.rs", b"one\ntwo\nthree\n");
        write(&repo, "old_name.txt", b"alpha\nbeta\ngamma\ndelta\n");
        write(&repo, "gone.txt", b"bye\n");
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "initial"]);
        repo
    }

    fn errand(repo: &Path, branch: &str) -> ErrandSource {
        ErrandSource {
            id: "ansel-fix".into(),
            group: Some("ansel".into()),
            state: "working".into(),
            repo: repo.to_path_buf(),
            branch: branch.into(),
            base: "main".into(),
            copy: None,
            landed: false,
        }
    }

    fn file<'a>(set: &'a ChangeSet, path: &str) -> &'a ChangedFile {
        set.files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("{path} in {:?}", set.files))
    }

    #[test]
    fn the_watch_names_each_repository_s_index_head_and_refs_and_tells_a_change() {
        let base = fixture("watch");
        let repo = repo(&base.0);
        let copy = base.0.join("copy");
        run(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "feat/x",
                copy.to_str().unwrap(),
            ],
        );
        let mut errand = errand(&repo, "feat/x");
        errand.copy = Some(copy.clone());
        let request = ChangesScanRequest {
            generation: 1,
            errands: vec![errand],
            folders: vec![repo.join("src"), copy.clone()],
            exclude: vec![copy.clone()],
        };
        let paths = watch_paths(&request);
        let git = repo.join(".git");
        for want in [
            git.join("index"),
            git.join("HEAD"),
            git.join("refs/heads/main"),
            git.join("refs/heads/feat/x"),
            git.join("packed-refs"),
            git.join("worktrees/copy/index"),
            git.join("worktrees/copy/HEAD"),
        ] {
            let want = crate::worktree::canonical_or_original(want.parent().unwrap())
                .join(want.file_name().unwrap());
            assert!(paths.contains(&want), "{want:?} in {paths:?}");
        }
        let watch = watch_stamps(&request);
        assert!(!watch_changed(&watch));
        // An edit no `git add` touched writes no git file: the timer finds that.
        write(&repo, "src/lib.rs", b"edited\n");
        assert!(!watch_changed(&watch));
        run(&repo, &["add", "src/lib.rs"]);
        assert!(watch_changed(&watch), "the index");
        let watch = watch_stamps(&request);
        run(&copy, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
        assert!(watch_changed(&watch), "the errand's branch");
    }

    #[test]
    fn a_set_s_stamp_changes_with_an_edit_its_counts_do_not_show() {
        let base = fixture("stamp");
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"one\nTWO\nthree\n");
        let request = ChangesScanRequest {
            generation: 1,
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        };
        let first = scan(&request);
        assert_eq!(scan(&request), first, "read again, the same");
        // The same counts (+1 -1), another line: the stamp tells it.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&repo, "src/lib.rs", b"one\ntwo\nTHREE\n");
        let second = scan(&request);
        assert_eq!(second[0].files, first[0].files);
        assert_ne!(second[0].stamp, first[0].stamp);
    }

    #[test]
    fn a_branch_ahead_of_its_base_is_a_set_diffed_from_the_fork_point() {
        let base = fixture("branch");
        let repo = repo(&base.0);
        let copy = base.0.join("copy");
        run(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "feat/x",
                copy.to_str().unwrap(),
            ],
        );
        write(&copy, "src/lib.rs", b"one\nTWO\nthree\nfour\n");
        run(&copy, &["mv", "old_name.txt", "new_name.txt"]);
        run(&copy, &["rm", "--quiet", "gone.txt"]);
        write(&copy, "logo.bin", b"\x89PNG\0\0\x01binary");
        run(&copy, &["add", "."]);
        run(&copy, &["commit", "--quiet", "-m", "work"]);
        // Work landing on main after the fork is not part of the branch's diff.
        write(&repo, "main_only.txt", b"later\n");
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "main moves on"]);

        let request = ChangesScanRequest {
            generation: 1,
            errands: vec![errand(&repo, "feat/x")],
            folders: vec![repo.clone(), copy.clone()],
            exclude: vec![copy.clone()],
        };
        let sets = scan(&request);
        assert_eq!(sets.len(), 1, "{sets:?}");
        let set = &sets[0];
        assert_eq!(set.key, "errand:ansel-fix");
        assert_eq!(set.label, "holding: ansel-fix, 1 commit");
        assert_eq!(set.group.as_deref(), Some("ansel"));
        assert_eq!(set.state.as_deref(), Some("working"));
        let paths: Vec<_> = set.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["gone.txt", "logo.bin", "new_name.txt", "src/lib.rs"]
        );
        let lib = file(set, "src/lib.rs");
        assert_eq!(
            (lib.status, lib.added, lib.removed),
            ('M', Some(2), Some(1))
        );
        let renamed = file(set, "new_name.txt");
        assert_eq!(renamed.status, 'R');
        assert_eq!(renamed.old_path.as_deref(), Some("old_name.txt"));
        assert_eq!(file(set, "gone.txt").status, 'D');
        let logo = file(set, "logo.bin");
        assert_eq!((logo.status, logo.added), ('A', None));

        let diff = load_diff(&ChangesDiffRequest {
            generation: 1,
            set_key: set.key.clone(),
            source: set.source.clone(),
            file: lib.clone(),
        });
        let added: Vec<_> = diff
            .lines
            .iter()
            .filter(|line| line.kind == DiffLineKind::Added)
            .map(|line| (line.new, line.text.as_str()))
            .collect();
        assert_eq!(added, vec![(Some(2), "TWO"), (Some(4), "four")]);
        let binary = load_diff(&ChangesDiffRequest {
            generation: 1,
            set_key: set.key.clone(),
            source: set.source.clone(),
            file: logo.clone(),
        });
        assert!(binary.binary);
        let rename = load_diff(&ChangesDiffRequest {
            generation: 1,
            set_key: set.key.clone(),
            source: set.source.clone(),
            file: renamed.clone(),
        });
        assert!(
            rename.error.is_none() && rename.lines.is_empty(),
            "{rename:?}"
        );
    }

    #[test]
    fn a_landed_or_missing_branch_is_no_set() {
        let base = fixture("landed");
        let repo = repo(&base.0);
        run(&repo, &["branch", "feat/landed"]);
        let request = ChangesScanRequest {
            generation: 1,
            errands: vec![errand(&repo, "feat/landed"), errand(&repo, "feat/gone")],
            ..ChangesScanRequest::default()
        };
        assert!(scan(&request).is_empty());
    }

    /// Makes a file unreadable until dropped, when its mode is put back.
    #[cfg(unix)]
    struct Unreadable(PathBuf, u32);

    #[cfg(unix)]
    impl Unreadable {
        fn new(path: PathBuf) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
            Self(path, mode)
        }
    }

    #[cfg(unix)]
    impl Drop for Unreadable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_set_git_fails_to_read_is_given_with_why_never_left_out() {
        let base = fixture("failed");
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"edited\n");
        run(&repo, &["add", "src/lib.rs"]);
        run(&repo, &["branch", "feat/work"]);
        let copy = base.0.join("copy");
        run(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                copy.to_str().unwrap(),
                "feat/work",
            ],
        );
        write(&copy, "src/lib.rs", b"copy\n");
        let request = ChangesScanRequest {
            generation: 1,
            errands: vec![
                ErrandSource {
                    copy: Some(copy.clone()),
                    ..errand(&repo, "feat/work")
                },
                // A branch gone since the listing was read is still no set, not a failure.
                ErrandSource {
                    id: "gone".into(),
                    ..errand(&repo, "feat/gone")
                },
            ],
            folders: vec![repo.clone()],
            exclude: vec![copy.clone()],
        };
        let good = scan(&request);
        assert_eq!(good.len(), 2, "{good:?}");
        assert!(good.iter().all(|set| set.failed.is_none()));
        let index = Unreadable::new(repo.join(".git/index"));
        if std::fs::read(&index.0).is_ok() {
            // Run as root: nothing is unreadable.
            return;
        }
        let copy_index = Unreadable::new(repo.join(".git/worktrees/copy/index"));
        let sets = scan(&request);
        let keys: Vec<_> = sets.iter().map(|set| set.key.as_str()).collect();
        assert_eq!(
            keys,
            vec!["errand:ansel-fix", &format!("folder:{}", repo.display())],
            "each in its place: {sets:?}"
        );
        for set in &sets {
            let reason = set.failed.as_deref().expect("failed");
            assert!(reason.contains("index"), "git's own words: {reason}");
            assert!(set.files.is_empty());
        }
        assert_eq!(sets[0].name(), "ansel-fix");
        assert_eq!(sets[1].name(), "holding");
        drop((index, copy_index));
        let again = scan(&request);
        assert!(again.iter().all(|set| set.failed.is_none()), "{again:?}");
        assert_eq!(again.len(), 2);
    }

    #[test]
    #[cfg(unix)]
    fn a_branch_git_cannot_read_is_a_failure_and_one_it_cannot_find_or_gone_is_none() {
        let base = fixture("unread");
        let repo = repo(&base.0);
        run(&repo, &["checkout", "--quiet", "-b", "feat/work"]);
        write(&repo, "src/lib.rs", b"branch\n");
        run(&repo, &["commit", "--quiet", "-am", "work"]);
        run(&repo, &["checkout", "--quiet", "main"]);
        assert_eq!(git_commit(&repo, "feat/gone"), Ok(None));
        let tip = git_commit(&repo, "feat/work").unwrap().expect("a commit");
        // A repository that is not there: no set, as a gone copy is none.
        let missing = base.0.join("no-repository");
        std::fs::create_dir_all(&missing).unwrap();
        let request = ChangesScanRequest {
            generation: 1,
            errands: vec![errand(&repo, "feat/work"), errand(&missing, "feat/work")],
            ..ChangesScanRequest::default()
        };
        let good = scan(&request);
        assert_eq!(good.len(), 1, "{good:?}");
        assert_eq!(good[0].failed, None);
        // The branch's commit unreadable: git fails, and the set says so.
        let objects = Unreadable::new(repo.join(".git/objects").join(&tip[..2]));
        if std::fs::read_dir(&objects.0).is_ok() {
            // Run as root: nothing is unreadable.
            return;
        }
        assert!(git_commit(&repo, "feat/work").is_err());
        let sets = scan(&request);
        assert_eq!(sets.len(), 1, "{sets:?}");
        assert!(sets[0].files.is_empty());
        assert!(
            sets[0]
                .failed
                .as_deref()
                .is_some_and(|reason| reason.contains("Permission denied")),
            "{sets:?}"
        );
    }

    /// The one set a scan of `folder` gives, as (key, why it failed).
    fn only_set(folder: &Path) -> (String, Option<String>) {
        let sets = scan(&ChangesScanRequest {
            generation: 1,
            folders: vec![folder.to_path_buf()],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets.len(), 1, "{sets:?}");
        (sets[0].key.clone(), sets[0].failed.clone())
    }

    #[test]
    #[cfg(unix)]
    fn a_repository_whose_git_cannot_be_read_is_a_failure_and_only_none_there_is_no_set() {
        // The reviewer's live case: `chmod 000 .git`. Git says "not a git repository", but the
        // folder is one, with an edit on disk: the set fails, it is never read as no changes.
        let base = fixture("unreadable-git");
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"edited\n");
        let key = format!("folder:{}", repo.display());
        // From the repository and from a folder in it alike, the set is the repository's.
        for folder in [repo.clone(), repo.join("src")] {
            assert_eq!(only_set(&folder), (key.clone(), None));
        }
        let git = Unreadable::new(repo.join(".git"));
        if std::fs::read_dir(&git.0).is_ok() {
            // Run as root: nothing is unreadable.
            return;
        }
        for folder in [repo.clone(), repo.join("src")] {
            let (got, failed) = only_set(&folder);
            assert_eq!(
                got, key,
                "kept in the repository's name, so its last entry stays"
            );
            let failed = failed.expect("a failure, not no set");
            assert_eq!(short_reason(&failed), "Permission denied", "{failed}");
        }
        let errand = errand(&repo, "feat/work");
        assert!(errand_set(&errand).is_err(), "an errand's repository alike");
        drop(git);
        assert_eq!(only_set(&repo), (key, None));
        // Nothing there, all the way up: no set. A `.git` with no HEAD is no repository either.
        let plain = base.0.join("plain");
        std::fs::create_dir_all(plain.join(".git")).unwrap();
        let none = scan(&ChangesScanRequest {
            generation: 1,
            folders: vec![plain, base.0.join("missing")],
            ..ChangesScanRequest::default()
        });
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_repository_with_no_working_tree_is_no_set_and_no_failure() {
        // The third review's live case: a pane standing in a bare repository. It has no
        // working tree, so no edits: no set, as on main, never a `cannot read` that no read
        // ever clears.
        let base = fixture("bare");
        let repo = repo(&base.0);
        let bare = base.0.join("bare.git");
        run(
            &base.0,
            &[
                "clone",
                "--quiet",
                "--bare",
                repo.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
        );
        // Bare by a spelling the look at its config does not read (`1` for `true`): git's own
        // words say so.
        let spelled = base.0.join("spelled");
        std::fs::create_dir_all(&spelled).unwrap();
        run(&spelled, &["init", "--quiet", "-b", "main"]);
        write(&spelled, "notes.txt", b"edited\n");
        run(&spelled, &["config", "core.bare", "1"]);
        assert!(!crate::workspace::git_worktree_info(&spelled).is_some_and(|info| info.is_bare));
        for folder in [bare.clone(), bare.join("refs"), spelled.clone()] {
            let sets = scan(&ChangesScanRequest {
                generation: 1,
                folders: vec![folder.clone(), repo.clone()],
                ..ChangesScanRequest::default()
            });
            assert!(sets.is_empty(), "{}: {sets:?}", folder.display());
        }
        // Beside a repository with an edit, that one shows as ever.
        write(&repo, "src/lib.rs", b"edited\n");
        let sets = scan(&ChangesScanRequest {
            generation: 1,
            folders: vec![bare, spelled, repo.clone()],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets.len(), 1, "{sets:?}");
        assert_eq!(sets[0].key, format!("folder:{}", repo.display()));
        assert_eq!(sets[0].failed, None);
    }

    #[test]
    #[cfg(unix)]
    fn a_nested_repository_git_cannot_read_fails_beside_the_repository_git_finds_past_it() {
        // The third review's live case: a pane in `outer/vendor/inner`, whose `.git` cannot be
        // read, in a healthy `outer` with an edit. Git passes over `inner` and reports `outer`:
        // the panel shows both, `inner` failed and `outer` with its edit.
        let base = fixture("nested");
        let outer = repo(&base.0);
        write(&outer, "src/lib.rs", b"edited\n");
        let inner = outer.join("vendor/inner");
        std::fs::create_dir_all(&inner).unwrap();
        run(&inner, &["init", "--quiet", "-b", "main"]);
        let git = Unreadable::new(inner.join(".git"));
        if std::fs::read_dir(&git.0).is_ok() {
            // Run as root: nothing is unreadable.
            return;
        }
        let request = ChangesScanRequest {
            generation: 1,
            folders: vec![inner.clone()],
            ..ChangesScanRequest::default()
        };
        let sets = scan(&request);
        let keys: Vec<_> = sets.iter().map(|set| set.key.clone()).collect();
        assert_eq!(
            keys,
            vec![
                format!("folder:{}", inner.display()),
                format!("folder:{}", outer.display()),
            ],
            "{sets:?}"
        );
        let failed = sets[0].failed.as_deref().expect("inner fails");
        assert_eq!(short_reason(failed), "Permission denied", "{failed}");
        assert_eq!(sets[1].failed, None);
        let paths: Vec<_> = sets[1]
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, vec!["src/lib.rs"], "outer's edit, as git reports it");
        // Read again with `inner` put back: no failure is left.
        drop(git);
        let sets = scan(&request);
        assert!(sets.iter().all(|set| set.failed.is_none()), "{sets:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_linked_worktree_whose_admin_folder_or_git_file_cannot_be_read_is_a_failure() {
        let base = fixture("unreadable-wt");
        let repo = repo(&base.0);
        let wt = base.0.join("wt");
        run(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "wt",
                wt.to_str().unwrap(),
            ],
        );
        write(&wt, "src/lib.rs", b"edited\n");
        let key = format!("folder:{}", wt.display());
        assert_eq!(only_set(&wt), (key.clone(), None));
        for unread in [repo.join(".git/worktrees/wt"), wt.join(".git")] {
            let unread = Unreadable::new(unread);
            let readable = if unread.0.is_dir() {
                std::fs::read_dir(&unread.0).is_ok()
            } else {
                std::fs::read(&unread.0).is_ok()
            };
            if readable {
                // Run as root: nothing is unreadable.
                return;
            }
            let (got, failed) = only_set(&wt);
            assert_eq!(got, key, "{}", unread.0.display());
            let failed = failed.expect("a failure, not no set");
            assert_eq!(short_reason(&failed), "Permission denied", "{failed}");
        }
        assert_eq!(only_set(&wt), (key, None));
        // An admin folder that is gone (a worktree removed by hand) is no repository: no set.
        std::fs::remove_dir_all(repo.join(".git/worktrees/wt")).unwrap();
        let none = scan(&ChangesScanRequest {
            generation: 1,
            folders: vec![wt],
            ..ChangesScanRequest::default()
        });
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    #[cfg(unix)]
    fn an_errand_whose_copy_or_repository_cannot_be_read_fails_rather_than_losing_a_part() {
        let base = fixture("unreadable-errand");
        let repo = repo(&base.0);
        run(&repo, &["branch", "feat/work"]);
        let copy = base.0.join("copy");
        run(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                copy.to_str().unwrap(),
                "feat/work",
            ],
        );
        write(&copy, "src/lib.rs", b"copy\n");
        run(&copy, &["commit", "--quiet", "-am", "work"]);
        write(&copy, "notes.txt", b"uncommitted\n");
        let errand = ErrandSource {
            copy: Some(copy.clone()),
            ..errand(&repo, "feat/work")
        };
        let request = ChangesScanRequest {
            generation: 1,
            errands: vec![errand],
            ..ChangesScanRequest::default()
        };
        let good = scan(&request);
        assert_eq!(good.len(), 1, "{good:?}");
        assert!(good[0].files.iter().any(|file| file.uncommitted));
        assert!(good[0].files.iter().any(|file| !file.uncommitted));
        // The copy's `.git` file unreadable: the set fails (and so shows its last entry,
        // stale), never its commits alone as though the copy had no edit.
        let git_file = Unreadable::new(copy.join(".git"));
        if std::fs::read(&git_file.0).is_ok() {
            // Run as root: nothing is unreadable.
            return;
        }
        let sets = scan(&request);
        assert_eq!(sets.len(), 1, "{sets:?}");
        assert_eq!(sets[0].key, "errand:ansel-fix");
        assert!(sets[0].files.is_empty());
        assert!(sets[0].failed.is_some(), "{sets:?}");
        drop(git_file);
        // The repository's `.git` unreadable: the set fails, its commits not dropped as gone.
        let without_copy = ChangesScanRequest {
            errands: vec![ErrandSource {
                copy: None,
                ..request.errands[0].clone()
            }],
            ..request.clone()
        };
        assert!(scan(&without_copy)[0].failed.is_none());
        let git = Unreadable::new(repo.join(".git"));
        let sets = scan(&without_copy);
        assert_eq!(sets.len(), 1, "{sets:?}");
        assert_eq!(sets[0].key, "errand:ansel-fix");
        let failed = sets[0].failed.as_deref().expect("a failure, not gone");
        assert_eq!(short_reason(failed), "Permission denied", "{failed}");
        drop(git);
        assert!(scan(&request)[0].failed.is_none());
    }

    #[test]
    fn a_ref_to_an_object_that_is_not_there_is_a_failure_not_no_commit() {
        let base = fixture("dangling");
        let repo = repo(&base.0);
        run(&repo, &["branch", "feat/work"]);
        // A branch whose ref holds a commit the repository does not have (one half copied).
        std::fs::write(
            repo.join(".git/refs/heads/feat/work"),
            "1234567890123456789012345678901234567890\n",
        )
        .unwrap();
        assert_eq!(git_commit(&repo, "feat/gone"), Ok(None));
        let error = git_commit(&repo, "feat/work").expect_err("a failure");
        assert!(error.contains("1234567890"), "{error}");
        let sets = scan(&ChangesScanRequest {
            generation: 1,
            errands: vec![errand(&repo, "feat/work")],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets.len(), 1, "{sets:?}");
        assert!(sets[0].failed.is_some(), "{sets:?}");
        // HEAD before the first commit still names none.
        let empty = base.0.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        run(&empty, &["init", "--quiet"]);
        assert_eq!(git_commit(&empty, "HEAD"), Ok(None));
    }

    #[test]
    fn why_git_failed_is_cut_to_its_cause() {
        let cases = [
            (
                "fatal: .git/index: index file open failed: Permission denied",
                "Permission denied",
            ),
            (
                "fatal: /Users/l/h/.git/worktrees/wt/index: index file open failed: \
                 Permission denied",
                "Permission denied",
            ),
            ("/r/.git/HEAD: Permission denied", "Permission denied"),
            (
                "fatal: index file open failed: Permission denied",
                "index file open failed: Permission denied",
            ),
            (
                "error: bad object refs/heads/feat",
                "bad object refs/heads/feat",
            ),
            (
                "fatal: not a git repository (or any of the parent directories): .git",
                "not a git repository (or any of the parent directories): .git",
            ),
            ("git failed", "git failed"),
        ];
        for (reason, short) in cases {
            assert_eq!(short_reason(reason), short, "{reason}");
        }
    }

    #[test]
    fn a_look_runs_off_the_ui_thread_and_sends_whether_a_git_file_changed() {
        let base = fixture("look");
        let repo = repo(&base.0);
        let request = ChangesScanRequest {
            generation: 1,
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        };
        let watch = watch_stamps(&request);
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        spawn_look(7, watch.clone(), tx.clone());
        assert!(matches!(
            rx.blocking_recv(),
            Some(ClientLoopEvent::ChangesLooked(7, false))
        ));
        write(&repo, "new.txt", b"new\n");
        run(&repo, &["add", "new.txt"]);
        spawn_look(8, watch, tx);
        assert!(matches!(
            rx.blocking_recv(),
            Some(ClientLoopEvent::ChangesLooked(8, true))
        ));
    }

    #[test]
    fn uncommitted_edits_and_untracked_files_are_a_folder_set() {
        let base = fixture("folder");
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"one\n2\nthree\n");
        write(&repo, "notes/todo.md", b"first\nsecond\nthird");
        write(&repo, "blob.dat", b"\0\0\0data");
        run(&repo, &["mv", "old_name.txt", "renamed.txt"]);
        let clean = base.0.join("clean");
        std::fs::create_dir_all(&clean).unwrap();
        run(&clean, &["init", "--quiet"]);

        let request = ChangesScanRequest {
            generation: 1,
            errands: Vec::new(),
            folders: vec![
                repo.join("src"),
                repo.clone(),
                clean.clone(),
                base.0.clone(),
            ],
            exclude: Vec::new(),
        };
        let sets = scan(&request);
        assert_eq!(sets.len(), 1, "{sets:?}");
        let set = &sets[0];
        assert_eq!(set.label, "holding: uncommitted");
        assert_eq!(set.group, None);
        assert_eq!(set.state, None);
        let lib = file(set, "src/lib.rs");
        assert_eq!(
            (lib.status, lib.added, lib.removed),
            ('M', Some(1), Some(1))
        );
        assert_eq!(file(set, "renamed.txt").status, 'R');
        let todo = file(set, "notes/todo.md");
        assert!(todo.untracked);
        assert_eq!(
            (todo.status, todo.added, todo.removed),
            ('A', Some(3), Some(0))
        );
        let blob = file(set, "blob.dat");
        assert_eq!((blob.status, blob.added), ('A', None));

        let request = |file: &ChangedFile| ChangesDiffRequest {
            generation: 1,
            set_key: set.key.clone(),
            source: set.source.clone(),
            file: file.clone(),
        };
        let todo_diff = load_diff(&request(todo));
        assert_eq!(todo_diff.lines[0].kind, DiffLineKind::Hunk);
        assert_eq!(
            todo_diff.lines[3],
            DiffLine {
                kind: DiffLineKind::Added,
                old: None,
                new: Some(3),
                text: "third".into()
            }
        );
        assert!(load_diff(&request(blob)).binary);
        let lib_diff = load_diff(&request(lib));
        let removed: Vec<_> = lib_diff
            .lines
            .iter()
            .filter(|line| line.kind == DiffLineKind::Removed)
            .map(|line| (line.old, line.text.as_str()))
            .collect();
        assert_eq!(removed, vec![(Some(2), "two")]);
        // Scanning wrote nothing: no index lock left, and the index still lists the old name.
        assert!(!repo.join(".git/index.lock").exists());
    }

    #[test]
    fn a_repository_with_no_commit_lists_its_files_as_added() {
        let base = fixture("unborn");
        let repo = base.0.join("fresh");
        std::fs::create_dir_all(&repo).unwrap();
        run(&repo, &["init", "--quiet"]);
        write(&repo, "a.txt", b"x\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].files[0].path, "a.txt");
        assert_eq!(sets[0].files[0].status, 'A');
    }

    fn diff_of(set: &ChangeSet, file: &ChangedFile) -> FileDiff {
        load_diff(&ChangesDiffRequest {
            generation: 1,
            set_key: set.key.clone(),
            source: set.source_of(file).expect("a source").clone(),
            file: file.clone(),
        })
    }

    /// `repo` with an errand worktree `copy` on `branch`.
    fn errand_copy(base: &Path, repo: &Path, branch: &str) -> PathBuf {
        let copy = base.join("copy");
        run(
            repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                copy.to_str().unwrap(),
            ],
        );
        copy
    }

    #[test]
    fn an_errand_set_shows_its_copy_s_uncommitted_edits_under_its_commits() {
        let base = fixture("copy-edits");
        let repo = repo(&base.0);
        let copy = errand_copy(&base.0, &repo, "feat/x");
        write(&copy, "src/lib.rs", b"one\nTWO\nthree\n");
        run(&copy, &["commit", "--quiet", "-am", "work"]);
        // Not committed yet: the same file again, a tracked edit and an untracked file.
        write(&copy, "src/lib.rs", b"one\nTWO\nthree\nfour\n");
        write(&copy, "gone.txt", b"bye\nagain\n");
        write(&copy, "draft.md", b"a\nb\n");
        let mut source = errand(&repo, "feat/x");
        source.copy = Some(copy.clone());
        let sets = scan(&ChangesScanRequest {
            generation: 1,
            errands: vec![source.clone()],
            folders: vec![copy.clone()],
            exclude: vec![copy.clone()],
        });
        assert_eq!(
            sets.len(),
            1,
            "the copy is no folder set of its own: {sets:?}"
        );
        let set = &sets[0];
        assert_eq!(set.label, "holding: ansel-fix, 1 commit");
        let listed: Vec<_> = set
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.uncommitted, f.status, f.added, f.removed))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("src/lib.rs", false, 'M', Some(1), Some(1)),
                ("draft.md", true, 'A', Some(2), Some(0)),
                ("gone.txt", true, 'M', Some(1), Some(0)),
                ("src/lib.rs", true, 'M', Some(1), Some(0)),
            ]
        );
        assert!(set.files[1].untracked);
        // The commits still diff base...branch; the uncommitted edit diffs in the copy.
        let committed = diff_of(set, &set.files[0]);
        let added: Vec<_> = committed
            .lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Added)
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(added, vec!["TWO"]);
        let uncommitted = diff_of(set, &set.files[3]);
        let added: Vec<_> = uncommitted
            .lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Added)
            .map(|l| (l.new, l.text.as_str()))
            .collect();
        assert_eq!(added, vec![(Some(4), "four")]);
        assert_eq!(diff_of(set, &set.files[1]).lines.len(), 3);

        // With no copy, or one that is gone, only the commits show.
        source.copy = Some(base.0.join("no-such-copy"));
        let sets = scan(&ChangesScanRequest {
            errands: vec![source.clone()],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets[0].files.len(), 1, "{:?}", sets[0].files);
        assert_eq!(sets[0].copy, None);
        source.copy = None;
        let sets = scan(&ChangesScanRequest {
            errands: vec![source],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets[0].files.len(), 1);
    }

    #[test]
    fn an_errand_with_no_commit_but_a_dirty_copy_is_a_set() {
        let base = fixture("copy-only");
        let repo = repo(&base.0);
        let copy = errand_copy(&base.0, &repo, "feat/fresh");
        let mut source = errand(&repo, "feat/fresh");
        source.copy = Some(copy.clone());
        let request = ChangesScanRequest {
            errands: vec![source],
            ..ChangesScanRequest::default()
        };
        assert!(
            scan(&request).is_empty(),
            "a clean copy and no commit: no set"
        );
        write(&copy, "src/lib.rs", b"one\n");
        let sets = scan(&request);
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].label, "holding: ansel-fix, uncommitted");
        assert_eq!(sets[0].files.len(), 1);
        assert!(sets[0].files[0].uncommitted);
        assert_eq!(sets[0].files[0].removed, Some(2));
    }

    #[test]
    fn a_landed_errand_shows_no_commits_even_off_its_base_only_its_copy_s_edits() {
        // The review's repro: `fix/mend-a` forks off `feat/a`, then lands on main by a
        // fast-forward, while `feat/a` (its `base=`) never receives it.
        let base = fixture("landed-off-base");
        let repo = repo(&base.0);
        run(&repo, &["checkout", "--quiet", "-b", "feat/a"]);
        write(&repo, "lib.txt", b"a\n");
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "feat a"]);
        let copy = errand_copy(&base.0, &repo, "fix/mend-a");
        write(&copy, "lib.txt", b"a\nmend\n");
        run(&copy, &["commit", "--quiet", "-am", "mend a"]);
        run(&repo, &["checkout", "--quiet", "main"]);
        run(&repo, &["merge", "--quiet", "--ff-only", "fix/mend-a"]);

        let mut source = errand(&repo, "fix/mend-a");
        source.id = "mend-a".into();
        source.base = "feat/a".into();
        source.copy = Some(copy.clone());
        source.landed = true;
        let request = ChangesScanRequest {
            errands: vec![source.clone()],
            folders: vec![copy.clone()],
            exclude: vec![copy.clone()],
            ..ChangesScanRequest::default()
        };
        assert!(
            scan(&request).is_empty(),
            "landed and its copy clean: no set"
        );
        // Unlanded, the same branch is one commit ahead of `feat/a`: only `landed` hides it.
        source.landed = false;
        let unlanded = scan(&ChangesScanRequest {
            errands: vec![source],
            ..ChangesScanRequest::default()
        });
        assert_eq!(unlanded[0].label, "holding: mend-a, 1 commit");

        // A landed errand whose copy is dirty shows only that copy's edits.
        write(&copy, "lib.txt", b"a\nmend\nmore\n");
        let sets = scan(&request);
        assert_eq!(sets.len(), 1, "{sets:?}");
        let set = &sets[0];
        assert_eq!(set.label, "holding: mend-a, uncommitted");
        let listed: Vec<_> = set
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.uncommitted, f.added, f.removed))
            .collect();
        assert_eq!(listed, vec![("lib.txt", true, Some(1), Some(0))]);
        let added: Vec<_> = diff_of(set, &set.files[0])
            .lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Added)
            .map(|l| l.text.clone())
            .collect();
        assert_eq!(added, vec!["more"]);
    }

    #[test]
    fn a_folder_set_lists_untracked_files_in_path_order() {
        let base = fixture("order");
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"one\n");
        run(&repo, &["mv", "old_name.txt", "renamed.txt"]);
        write(&repo, "blob.dat", b"\0x");
        write(&repo, "notes/todo.md", b"x\n");
        write(&repo, "zz.txt", b"x\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let paths: Vec<_> = sets[0].files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "blob.dat",
                "notes/todo.md",
                "renamed.txt",
                "src/lib.rs",
                "zz.txt"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_untracked_symlink_is_its_target_path_and_is_never_followed() {
        let base = fixture("links");
        let repo = repo(&base.0);
        write(&repo, "deep/dir/f.txt", b"one\ntwo\n");
        std::os::unix::fs::symlink("deep/dir/f.txt", repo.join("link.txt")).unwrap();
        // A FIFO with no writer outside the repository, and a link to it: opening either would
        // block for good.
        let fifo = base.0.join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        std::os::unix::fs::symlink(&fifo, repo.join("pipe-link")).unwrap();

        let (tx, rx) = std::sync::mpsc::channel();
        let folder = repo.clone();
        std::thread::spawn(move || {
            let sets = scan(&ChangesScanRequest {
                folders: vec![folder],
                ..ChangesScanRequest::default()
            });
            let diffs: Vec<_> = sets[0]
                .files
                .iter()
                .map(|file| (file.path.clone(), diff_of(&sets[0], file)))
                .collect();
            let _ = tx.send((sets, diffs));
        });
        let (sets, diffs) = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the scan and every diff finish: no FIFO is opened");
        let set = &sets[0];
        let link = file(set, "link.txt");
        assert_eq!(
            (link.added, link.removed, link.special),
            (Some(1), Some(0), None)
        );
        let diff = |path: &str| &diffs.iter().find(|(p, _)| p == path).unwrap().1;
        let lines: Vec<_> = diff("link.txt")
            .lines
            .iter()
            .map(|l| (l.kind, l.new, l.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            vec![
                (DiffLineKind::Hunk, None, "@@ -0,0 +1 @@"),
                (DiffLineKind::Added, Some(1), "deep/dir/f.txt"),
                (DiffLineKind::Note, None, "\\ No newline at end of file"),
            ]
        );
        let pipe_link = file(set, "pipe-link");
        assert_eq!(pipe_link.added, Some(1));
        assert_eq!(
            diff("pipe-link").lines[1].text,
            fifo.to_string_lossy(),
            "the link's own path, not the FIFO's content"
        );
        // Git lists no FIFO itself, but one met is named, not opened.
        let fifo_diff = untracked_diff(&fifo);
        assert_eq!(fifo_diff.note.as_deref(), Some("untracked FIFO, not read"));
        assert!(fifo_diff.error.is_none());
    }

    #[test]
    fn an_untracked_nested_repository_is_listed_with_a_plain_note() {
        let base = fixture("nested");
        let repo = repo(&base.0);
        let nested = repo.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        run(&nested, &["init", "--quiet"]);
        write(&nested, "inside.txt", b"x\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let set = &sets[0];
        let entry = file(set, "nested/");
        assert_eq!(entry.special, Some(Special::Repository));
        assert_eq!(entry.special.map(Special::short), Some("repo"));
        let diff = diff_of(set, entry);
        assert_eq!(diff.error, None);
        assert_eq!(
            diff.note.as_deref(),
            Some("untracked repository, not shown")
        );
        // A folder that is no repository reads as a directory.
        let plain = base.0.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert!(matches!(
            read_untracked(&plain, MAX_UNTRACKED_BYTES),
            Untracked::Special(Special::Directory)
        ));
    }

    // The search: the matcher and the index.

    fn line(kind: DiffLineKind, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old: None,
            new: None,
            text: text.into(),
        }
    }

    #[test]
    fn the_needle_is_smartcase_and_a_plain_substring() {
        let any = Needle::new("needle").unwrap();
        assert!(any.in_path("src/NeedLe.rs"));
        assert_eq!(any.ranges("a Needle and a NEEDLE"), vec![2..8, 15..21]);
        let exact = Needle::new("Needle").unwrap();
        assert!(!exact.in_path("src/needle.rs"));
        assert_eq!(exact.ranges("a Needle and a NEEDLE"), vec![2..8]);
        // No regex: a dot is a dot.
        let dot = Needle::new("a.b").unwrap();
        assert_eq!(dot.ranges("axb a.b"), vec![4..7]);
        assert!(Needle::new("").is_none());
        // Lowercasing that changes a character's length still marks the line's own bytes:
        // `İ` lowercases to two characters, three bytes for its two.
        let dotted = Needle::new("i̇stanbul").unwrap();
        let text = "to İSTANBUL now";
        let ranges = dotted.ranges(text);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&text[ranges[0].clone()], "İSTANBUL");
        let wide = Needle::new("漢字 x").unwrap();
        assert_eq!(wide.ranges("a 漢字 X b"), vec![2..10]);
    }

    #[test]
    fn the_index_holds_added_and_removed_lines_only() {
        let diff = FileDiff {
            lines: vec![
                line(DiffLineKind::Hunk, "@@ -1,3 +1,3 @@ fn needle()"),
                line(DiffLineKind::Context, "needle in context"),
                line(DiffLineKind::Removed, "old needle"),
                line(DiffLineKind::Added, "Needle, needle"),
                line(DiffLineKind::Note, "\\ needle"),
                line(DiffLineKind::Added, "nothing"),
                line(DiffLineKind::Added, "needle"),
            ],
            ..FileDiff::default()
        };
        let index = FileIndex::new(&diff);
        let any = Needle::new("needle").unwrap();
        assert_eq!(index.count(&any), 4);
        assert_eq!(index.matching_lines(&any), vec![2, 3, 6]);
        let exact = Needle::new("Needle").unwrap();
        assert_eq!(index.count(&exact), 1);
        assert_eq!(index.matching_lines(&exact), vec![3]);
        // A match never runs from one line into the next.
        assert_eq!(index.count(&Needle::new("needlenothing").unwrap()), 0);
        assert_eq!(index.count(&Needle::new("context").unwrap()), 0);
        assert!(index.size() > 0);
    }

    #[test]
    fn a_path_is_quoted_in_its_diff_header_as_git_quotes_it() {
        let file = |path: &str, old: Option<&str>| ChangedFile {
            path: path.into(),
            old_path: old.map(Into::into),
            status: 'M',
            added: None,
            removed: None,
            untracked: false,
            uncommitted: false,
            special: None,
        };
        assert_eq!(
            diff_header(&file("src/a b.rs", None)),
            "diff --git a/src/a b.rs b/src/a b.rs"
        );
        assert_eq!(
            diff_header(&file("new.rs", Some("old.rs"))),
            "diff --git a/old.rs b/new.rs"
        );
        assert_eq!(
            diff_header(&file("with\ttab \"q\"\\.txt", None)),
            "diff --git \"a/with\\ttab \\\"q\\\"\\\\.txt\" \"b/with\\ttab \\\"q\\\"\\\\.txt\""
        );
        assert_eq!(
            diff_header(&file("bell\u{7}\u{1}.txt", None)),
            "diff --git \"a/bell\\a\\001.txt\" \"b/bell\\a\\001.txt\""
        );
        assert_eq!(
            diff_header(&file("ünï.rs", None)),
            "diff --git a/ünï.rs b/ünï.rs"
        );
    }

    /// The index request a set makes: its commits' files from its source, its copy's from the
    /// copy.
    fn index_request_of(set: &ChangeSet) -> IndexSetRequest {
        let (commits, copy): (Vec<_>, Vec<_>) = set
            .files
            .iter()
            .cloned()
            .partition(|file| !file.uncommitted);
        let mut parts = vec![(set.source.clone(), commits)];
        if let Some(source) = &set.copy {
            parts.push((source.clone(), copy));
        }
        IndexSetRequest {
            set_key: set.key.clone(),
            parts,
        }
    }

    #[test]
    fn a_set_s_files_are_read_in_one_diff_a_part_as_each_reads_alone() {
        let base = fixture("index");
        let repo = repo(&base.0);
        let copy = errand_copy(&base.0, &repo, "feat/x");
        write(&copy, "src/lib.rs", b"one\nNEEDLE two\nthree\n");
        run(&copy, &["mv", "old_name.txt", "new_name.txt"]);
        write(&copy, "new_name.txt", b"alpha\nbeta needle\ngamma\ndelta\n");
        write(&copy, "with\ttab.txt", b"a needle\n");
        write(&copy, "logo.bin", b"\0\0needle");
        run(&copy, &["add", "."]);
        run(&copy, &["commit", "--quiet", "-m", "work"]);
        // Not committed: an edit, an untracked file, and a context line that holds the word.
        write(
            &copy,
            "src/lib.rs",
            b"one\nNEEDLE two\nthree\nfour needle\n",
        );
        write(&copy, "draft.md", b"needle\nneedle again\n");
        let mut source = errand(&repo, "feat/x");
        source.copy = Some(copy.clone());
        let sets = scan(&ChangesScanRequest {
            errands: vec![source],
            ..ChangesScanRequest::default()
        });
        let set = &sets[0];
        let read = index_set(&index_request_of(set));
        let listed: Vec<_> = set
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.uncommitted))
            .collect();
        let indexed: Vec<_> = read
            .iter()
            .map(|f| (f.path.as_str(), f.uncommitted))
            .collect();
        let mut sorted = indexed.clone();
        sorted.sort();
        let mut expected = listed.clone();
        expected.sort();
        assert_eq!(sorted, expected, "every listed file is read: {listed:?}");
        // Each file's diff is the one it reads alone, so the preview shows what is indexed.
        for file in &set.files {
            let alone = diff_of(set, file);
            let together = read
                .iter()
                .find(|f| f.path == file.path && f.uncommitted == file.uncommitted)
                .unwrap();
            assert_eq!(together.diff, alone, "{}", file.path);
            assert_eq!(together.index, FileIndex::new(&alone), "{}", file.path);
        }
        let needle = Needle::new("needle").unwrap();
        let count = |path: &str, uncommitted: bool| {
            read.iter()
                .find(|f| f.path == path && f.uncommitted == uncommitted)
                .map(|f| f.index.count(&needle))
                .unwrap()
        };
        assert_eq!(count("src/lib.rs", false), 1, "NEEDLE, any case");
        // The uncommitted edit's context line `NEEDLE two` does not count.
        assert_eq!(count("src/lib.rs", true), 1);
        assert_eq!(count("new_name.txt", false), 1);
        assert_eq!(count("with\ttab.txt", false), 1);
        assert_eq!(count("logo.bin", false), 0);
        assert_eq!(count("draft.md", true), 2);
        assert!(!repo.join(".git/index.lock").exists());
    }

    /// How many times "needle" shows in each file read for a set, by path and whether it is
    /// uncommitted.
    fn needles(read: &[IndexedFile]) -> Vec<(String, bool, usize)> {
        let needle = Needle::new("needle").unwrap();
        let mut counts: Vec<_> = read
            .iter()
            .map(|f| (f.path.clone(), f.uncommitted, f.index.count(&needle)))
            .collect();
        counts.sort();
        counts
    }

    #[test]
    fn a_set_s_lines_are_read_whatever_prefixes_the_diff_config_asks_for() {
        let configs: [&[(&str, &str)]; 4] = [
            &[("diff.noprefix", "true")],
            &[("diff.mnemonicPrefix", "true")],
            &[("diff.noprefix", "true"), ("diff.mnemonicPrefix", "true")],
            &[("diff.srcPrefix", "x/"), ("diff.dstPrefix", "y/")],
        ];
        for config in configs {
            let base = fixture("prefix");
            let repo = repo(&base.0);
            let copy = errand_copy(&base.0, &repo, "feat/x");
            // The copy's config is the repository's: both parts read under it.
            for (key, value) in config {
                run(&copy, &["config", key, value]);
            }
            write(&copy, "src/lib.rs", b"one\nneedle two\nthree\n");
            run(&copy, &["commit", "--quiet", "-am", "work"]);
            write(&copy, "gone.txt", b"bye\nneedle\n");
            let mut source = errand(&repo, "feat/x");
            source.copy = Some(copy.clone());
            let sets = scan(&ChangesScanRequest {
                errands: vec![source],
                ..ChangesScanRequest::default()
            });
            let read = index_set(&index_request_of(&sets[0]));
            assert_eq!(
                needles(&read),
                vec![
                    ("gone.txt".to_owned(), true, 1),
                    ("src/lib.rs".to_owned(), false, 1),
                ],
                "{config:?}"
            );
        }
    }

    #[test]
    fn the_files_after_a_part_s_cut_are_read_alone_and_searched() {
        let base = fixture("part-cut");
        let repo = repo(&base.0);
        write(&repo, "a_big.txt", b"small\n");
        write(&repo, "b_after.txt", b"plain\n");
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "more"]);
        // A change past one diff's cap, first in path order, then two small ones after it.
        let big: String = (0..300_000).map(|n| format!("big line {n:>9}\n")).collect();
        assert!(big.len() > MAX_DIFF_BYTES);
        write(&repo, "a_big.txt", big.as_bytes());
        write(&repo, "b_after.txt", b"plain\nneedle\n");
        write(&repo, "src/lib.rs", b"one\ntwo\nthree needle\n");
        write(&repo, "untracked.txt", b"a needle\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let set = &sets[0];
        let read = index_set(&index_request_of(set));
        assert_eq!(
            needles(&read),
            vec![
                ("a_big.txt".to_owned(), false, 0),
                ("b_after.txt".to_owned(), false, 1),
                ("src/lib.rs".to_owned(), false, 1),
                ("untracked.txt".to_owned(), false, 1),
            ],
            "every file after the cut is read"
        );
        // The cut file is read alone, as the preview reads it, under its own cap.
        let alone = diff_of(set, file(set, "a_big.txt"));
        let together = read.iter().find(|f| f.path == "a_big.txt").unwrap();
        assert_eq!(together.diff, alone);
        assert!(alone.truncated);
    }

    #[test]
    fn an_overtaken_search_stops_at_the_next_file() {
        let corpus = SearchCorpus {
            paths: vec![(0..50).map(|n| (format!("f{n}.rs"), None)).collect()],
            index: vec![vec![None; 50]],
        };
        let needle = Needle::new("f").unwrap();
        let asked = std::cell::Cell::new(0);
        let cancelled = || {
            asked.set(asked.get() + 1);
            asked.get() > 3
        };
        assert!(search(&corpus, &needle, None, &cancelled).is_none());
        assert_eq!(asked.get(), 4, "asked before each file, not once a set");
        let (_, matched) = search(&corpus, &needle, None, &|| false).unwrap();
        assert_eq!(matched, 50);
    }

    #[test]
    fn one_thread_runs_the_searches_and_only_the_latest_answers() {
        let corpus = std::sync::Arc::new(SearchCorpus {
            paths: vec![(0..2000).map(|n| (format!("f{n}.rs"), None)).collect()],
            index: vec![vec![None; 2000]],
        });
        // The loop's channel is full, so the thread, once its first search is done, waits to
        // send it, still running, while the others are queued behind it.
        let (event_tx, mut events) = tokio::sync::mpsc::channel(1);
        event_tx
            .try_send(ClientLoopEvent::ChangesSearched {
                generation: 0,
                hits: Box::default(),
                matched: 0,
            })
            .unwrap();
        let started = lock(&SEARCH_QUEUE).started;
        for generation in 1..=5 {
            // Each its own latest, so none is overtaken: only the queue keeps one from running.
            spawn_search(
                ChangesSearchRequest {
                    generation,
                    latest: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(generation)),
                    corpus: std::sync::Arc::clone(&corpus),
                    needle: Needle::new("f1").unwrap(),
                    narrow: None,
                },
                event_tx.clone(),
            );
            if generation == 1 {
                // The thread takes the first before the others are queued, so it runs that
                // one and the rest wait behind it.
                wait_until("the thread takes the first search", || {
                    lock(&SEARCH_QUEUE).next.is_none()
                });
            }
        }
        assert_eq!(
            lock(&SEARCH_QUEUE).started - started,
            1,
            "one thread for five searches"
        );
        drop(event_tx);
        // Every sender goes once the thread has nothing left to run, so this ends.
        let mut answered = Vec::new();
        while let Some(event) = events.blocking_recv() {
            if let ClientLoopEvent::ChangesSearched {
                generation,
                matched,
                ..
            } = event
            {
                answered.push((generation, matched));
            }
        }
        // The first runs; of those queued behind it, only the latest.
        assert_eq!(
            answered,
            vec![(0, 0), (1, 1111), (5, 1111)],
            "only the latest of those queued behind a running search"
        );
        assert_eq!(lock(&SEARCH_QUEUE).started - started, 1);
    }

    /// Waits, a few seconds at most, until `done` says so.
    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "{what}: timed out");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    type Panics = (bool, std::sync::mpsc::Sender<bool>);

    static PANIC_QUEUE: std::sync::Mutex<LatestOnly<Panics>> =
        std::sync::Mutex::new(LatestOnly::new());

    #[test]
    fn a_piece_that_panics_never_stops_its_queue() {
        let (sent, ran) = std::sync::mpsc::channel();
        let run: fn(Panics) = |(panics, sent)| {
            assert!(!panics, "a piece that panics, for the test");
            let _ = sent.send(true);
        };
        run_latest(&PANIC_QUEUE, "hall-test-panics", (true, sent.clone()), run);
        // The thread, with nothing left to run, is gone, and says so.
        wait_until("the queue no longer runs", || !lock(&PANIC_QUEUE).running);
        // The next piece starts a thread again and runs.
        run_latest(&PANIC_QUEUE, "hall-test-panics", (false, sent), run);
        assert_eq!(
            ran.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(true)
        );
        assert_eq!(lock(&PANIC_QUEUE).started, 2);
    }

    static PANICKING_QUEUE: std::sync::Mutex<LatestOnly<Panics>> =
        std::sync::Mutex::new(LatestOnly::new());

    /// The thread the hook below holds while it panics.
    const HELD_THREAD: &str = "hall-test-held-panic";

    #[test]
    fn a_piece_queued_while_another_panics_still_runs() {
        // The hook holds the queue's thread in its panic until a second piece is queued.
        let (panicking_tx, panicking) = std::sync::mpsc::channel::<()>();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Mutex::new(Some((panicking_tx, released)));
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().name() == Some(HELD_THREAD) {
                if let Some((panicking_tx, released)) = lock(&held).take() {
                    let _ = panicking_tx.send(());
                    let _ = released.recv();
                }
            }
            previous(info);
        }));
        let (sent, ran) = std::sync::mpsc::channel();
        let run: fn(Panics) = |(panics, sent)| {
            assert!(!panics, "a piece that panics, for the test");
            let _ = sent.send(true);
        };
        run_latest(&PANICKING_QUEUE, HELD_THREAD, (true, sent.clone()), run);
        panicking
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the first piece panics");
        // Queued while the thread panics: it still runs, so it waits.
        run_latest(&PANICKING_QUEUE, HELD_THREAD, (false, sent), run);
        assert!(lock(&PANICKING_QUEUE).next.is_some());
        release.send(()).unwrap();
        assert_eq!(
            ran.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(true),
            "the piece queued during the panic runs"
        );
        assert_eq!(lock(&PANICKING_QUEUE).started, 1, "on the same thread");
        wait_until("the queue no longer runs", || {
            !lock(&PANICKING_QUEUE).running
        });
    }

    /// How many git commands `read` runs on this thread.
    fn git_runs<T>(read: impl FnOnce() -> T) -> (T, usize) {
        let before = GIT_RUNS.with(std::cell::Cell::get);
        let out = read();
        (out, GIT_RUNS.with(std::cell::Cell::get) - before)
    }

    /// Text past one diff's cap.
    fn big_text() -> String {
        let big: String = (0..300_000).map(|n| format!("big line {n:>9}\n")).collect();
        assert!(big.len() > MAX_DIFF_BYTES);
        big
    }

    #[test]
    fn the_files_after_a_cut_are_read_by_one_git_diff_and_a_second_cut_by_another() {
        let base = fixture("after-cut");
        let repo = repo(&base.0);
        // Small changes before the second cut, and one after it.
        let small: Vec<String> = (0..30)
            .map(|n| format!("f{n:02}.txt"))
            .chain(["z_after.txt".to_owned()])
            .collect();
        for path in small
            .iter()
            .map(String::as_str)
            .chain(["a_big.txt", "m_big.txt"])
        {
            write(&repo, path, b"plain\n");
        }
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "more"]);
        // Two changes past one diff's cap: the first in path order, the other among the rest.
        let big = big_text();
        write(&repo, "a_big.txt", big.as_bytes());
        write(&repo, "m_big.txt", big.as_bytes());
        for path in &small {
            write(&repo, path, b"plain\nneedle\n");
        }
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let set = &sets[0];
        let (read, paths) = git_paths(|| index_set(&index_request_of(set)));
        let mut expected: Vec<_> = small
            .iter()
            .map(|path| (path.clone(), false, 1))
            .chain([
                ("a_big.txt".to_owned(), false, 0),
                ("m_big.txt".to_owned(), false, 0),
            ])
            .collect();
        expected.sort();
        assert_eq!(needles(&read), expected, "every file is read");
        // The whole part's diff, given no path, cut in a_big.txt; one diff of the small files
        // after it; then m_big.txt and a_big.txt alone, too many lines for one diff of them
        // all: never a git diff for each file.
        let mut smalls: Vec<String> = small.iter().map(|path| literal(path)).collect();
        smalls.sort();
        assert_eq!(
            paths,
            vec![
                Vec::new(),
                smalls,
                vec![literal("m_big.txt")],
                vec![literal("a_big.txt")],
            ]
        );
        // A diff of a few files at a time reads them all too.
        let files: Vec<ChangedFile> = set.files.clone();
        let ((read, _), runs) =
            git_runs(|| read_part(&set.source, &files, usize::MAX, 1, &|| false));
        assert_eq!(read.len(), files.len());
        assert_eq!(runs, files.len() + 1, "the whole part, then one a file");
    }

    /// The paths each git command `read` runs on this thread is given.
    fn git_paths<T>(read: impl FnOnce() -> T) -> (T, Vec<Vec<String>>) {
        let before = GIT_PATHS.with(|runs| runs.borrow().len());
        let out = read();
        let paths = GIT_PATHS.with(|runs| runs.borrow()[before..].to_vec());
        (out, paths)
    }

    fn literal(path: &str) -> String {
        format!(":(literal){path}")
    }

    #[test]
    fn a_part_s_first_diff_is_given_no_path() {
        let base = fixture("no-path");
        let repo = repo(&base.0);
        for n in 0..20 {
            write(&repo, &format!("f{n:02}.txt"), b"needle\n");
        }
        write(&repo, "src/lib.rs", b"one\ntwo\nthree needle\n");
        run(&repo, &["add", "."]);
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let (read, paths) = git_paths(|| index_set(&index_request_of(&sets[0])));
        assert_eq!(read.len(), 21);
        assert!(needles(&read).iter().all(|&(_, _, count)| count == 1));
        // One git diff, given no path: git matches no path against every file it walks.
        assert_eq!(paths, vec![Vec::<String>::new()]);
    }

    #[test]
    fn a_file_read_alone_is_its_own_path_never_a_pattern() {
        let base = fixture("literal");
        let repo = repo(&base.0);
        for path in ["a1.txt", "a[1].txt", ":colon.txt"] {
            write(&repo, path, b"plain\n");
        }
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "more"]);
        write(&repo, "a1.txt", b"plain\nneedle\n");
        write(&repo, "a[1].txt", b"plain\nother\n");
        write(&repo, ":colon.txt", b"plain\ncolon\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let set = &sets[0];
        let text = |path: &str| -> Vec<String> {
            diff_of(set, file(set, path))
                .lines
                .iter()
                .filter(|line| line.kind == DiffLineKind::Added)
                .map(|line| line.text.clone())
                .collect()
        };
        // As a pattern, `a[1].txt` matches a1.txt too, and `:colon.txt` reads as magic.
        assert_eq!(text("a[1].txt"), vec!["other"]);
        assert_eq!(text("a1.txt"), vec!["needle"]);
        assert_eq!(text(":colon.txt"), vec!["colon"]);
    }

    #[test]
    fn a_part_reads_its_smallest_files_first_so_big_ones_never_crowd_them_out() {
        let base = fixture("smallest");
        let repo = repo(&base.0);
        let bigs: Vec<String> = (0..10).map(|n| format!("a_big{n}.txt")).collect();
        let smalls: Vec<String> = (0..6).map(|n| format!("z_small{n}.txt")).collect();
        for path in bigs.iter().chain(&smalls) {
            write(&repo, path, b"plain\n");
        }
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "--quiet", "-m", "more"]);
        // Ten changes each past one diff's cap, before six small ones in path order: together
        // far past what a part keeps.
        let big: String = (0..25_000).map(|n| format!("{n:>199}\n")).collect();
        assert!(big.len() > MAX_DIFF_BYTES);
        for path in &bigs {
            write(&repo, path, big.as_bytes());
        }
        for path in &smalls {
            write(&repo, path, b"plain\nneedle\n");
        }
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone()],
            ..ChangesScanRequest::default()
        });
        let read = index_set(&index_request_of(&sets[0]));
        let found = needles(&read);
        for path in &smalls {
            assert!(
                found.contains(&(path.clone(), false, 1)),
                "{path} is searched: {found:?}"
            );
        }
        let bigs_read = found
            .iter()
            .filter(|(path, ..)| path.contains("big"))
            .count();
        assert!(
            (1..10).contains(&bigs_read),
            "the big files fill what is left: {bigs_read}"
        );
    }

    #[test]
    fn what_a_part_keeps_counts_its_diffs_and_their_index() {
        let diff = parse_unified_diff(
            "@@ -1,3 +1,3 @@\n ctx\n-Old Needle line\n+new needle line\n+another\n",
        );
        let index = FileIndex::new(&diff);
        let lines: usize = diff
            .lines
            .iter()
            .map(|line| std::mem::size_of::<DiffLine>() + line.text.len())
            .sum();
        assert_eq!(resident_bytes(&diff), lines + index.size());
        // The sets' budget counts them too: what held the first set's changed lines alone
        // is spent by it, and the second is sent with nothing read.
        let base = fixture("resident");
        let other = fixture("resident-other");
        let other = repo(&other.0);
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"one\nneedle\n");
        write(&other, "src/lib.rs", b"one\nneedle\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone(), other.clone()],
            ..ChangesScanRequest::default()
        });
        let first = index_set(&index_request_of(&sets[0]));
        let changed_lines: usize = first
            .iter()
            .flat_map(|file| &file.diff.lines)
            .map(|line| line.text.len() + 1)
            .sum();
        let mut sent = Vec::new();
        run_index(
            &ChangesIndexRequest {
                generation: 9,
                ticket: 1,
                latest: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
                budget: changed_lines + 1,
                sets: sets.iter().map(index_request_of).collect(),
            },
            &mut |key, files| {
                sent.push((key.to_owned(), files.len()));
                true
            },
        );
        assert_eq!(
            sent,
            vec![(sets[0].key.clone(), 1), (sets[1].key.clone(), 0)]
        );
    }

    #[test]
    fn an_overtaken_read_stops_before_its_next_git_diff() {
        let base = fixture("read-cancel");
        let other = fixture("read-cancel-other");
        let other = repo(&other.0);
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"one\nneedle\n");
        write(&other, "src/lib.rs", b"one\nneedle\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone(), other.clone()],
            ..ChangesScanRequest::default()
        });
        assert_eq!(sets.len(), 2);
        let latest = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
        let request = ChangesIndexRequest {
            generation: 9,
            ticket: 1,
            latest: std::sync::Arc::clone(&latest),
            budget: MAX_INDEX_BYTES,
            sets: sets.iter().map(index_request_of).collect(),
        };
        // A newer read is asked for as the first set's files are sent.
        let mut sent = Vec::new();
        let (_, runs) = git_runs(|| {
            run_index(&request, &mut |key, files| {
                sent.push((key.to_owned(), files.len()));
                latest.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                true
            })
        });
        assert_eq!(sent, vec![(sets[0].key.clone(), 1)]);
        assert_eq!(runs, 1, "the second set is never diffed");
        // Overtaken before it starts, a read runs no git at all.
        let ((read, spent), runs) = git_runs(|| {
            read_part(
                &sets[0].source,
                &sets[0].files,
                usize::MAX,
                MAX_PATHSPEC_BYTES,
                &|| true,
            )
        });
        assert!(read.is_empty());
        assert_eq!((spent, runs), (0, 0));
    }

    #[test]
    fn the_sets_keep_one_budget_of_lines_between_them() {
        let base = fixture("budget");
        let other = fixture("budget-other");
        let other = repo(&other.0);
        let repo = repo(&base.0);
        write(&repo, "src/lib.rs", b"one\nneedle\n");
        write(&other, "src/lib.rs", b"one\nneedle\n");
        let sets = scan(&ChangesScanRequest {
            folders: vec![repo.clone(), other.clone()],
            ..ChangesScanRequest::default()
        });
        let request = |budget| ChangesIndexRequest {
            generation: 9,
            ticket: 1,
            latest: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
            budget,
            sets: sets.iter().map(index_request_of).collect(),
        };
        let read = |budget| {
            let mut sent = Vec::new();
            run_index(&request(budget), &mut |key, files| {
                sent.push((key.to_owned(), needles(&files)));
                true
            });
            sent
        };
        let found = vec![("src/lib.rs".to_owned(), false, 1)];
        assert_eq!(
            read(MAX_INDEX_BYTES),
            vec![
                (sets[0].key.clone(), found.clone()),
                (sets[1].key.clone(), found.clone()),
            ]
        );
        // The first set's lines spend the budget: the second is sent with nothing read, so
        // the panel counts its files as not searched.
        assert_eq!(
            read(1),
            vec![
                (sets[0].key.clone(), found),
                (sets[1].key.clone(), Vec::new())
            ]
        );
        assert_eq!(MAX_INDEX_BYTES, 128 << 20);
    }
}
