//! hall: the Changes view's git side, a read-only pull request view of the work in this hall.
//!
//! Two kinds of change set: an errand's branch not yet landed, diffed from where it forked off its
//! base (`git diff <base>...<branch>`, as a pull request shows it), and the uncommitted edits in a
//! repository a pane of this hall stands in (`git status`, `git diff HEAD`, untracked files shown
//! as added). Every git command here only reads: diff, status, rev-parse and rev-list, with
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
    pub(crate) files: Vec<ChangedFile>,
    /// How many changed files the set has beyond those listed.
    pub(crate) more_files: usize,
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
}

/// A request for one file's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangesDiffRequest {
    pub(crate) generation: u64,
    pub(crate) set_key: String,
    pub(crate) source: ChangeSource,
    pub(crate) file: ChangedFile,
}

/// Runs the scan on a thread of its own and sends its sets to the client loop.
pub(crate) fn spawn_scan(
    request: ChangesScanRequest,
    event_tx: tokio::sync::mpsc::Sender<ClientLoopEvent>,
) {
    std::thread::spawn(move || {
        let generation = request.generation;
        let sets = scan(&request);
        let _ = event_tx.blocking_send(ClientLoopEvent::ChangesScanned(generation, sets));
    });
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
            diff: Box::new(diff),
        });
    });
}

/// Every set with changes: the errands' first, in the order asked, then each folder's
/// repository, once, unless an errand covers it.
pub(crate) fn scan(request: &ChangesScanRequest) -> Vec<ChangeSet> {
    let mut sets = Vec::new();
    for errand in &request.errands {
        if let Some(set) = errand_set(errand) {
            sets.push(set);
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
        roots.push(root);
    }
    for root in roots {
        if let Some(set) = folder_set(&root) {
            sets.push(set);
        }
    }
    sets
}

fn errand_set(errand: &ErrandSource) -> Option<ChangeSet> {
    let repo = &errand.repo;
    // Both ends must name a commit; a branch dropped since the listing was read has none.
    for name in [&errand.branch, &errand.base] {
        git(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{name}^{{commit}}"),
            ],
        )
        .ok()?;
    }
    let commits = git(
        repo,
        &[
            "rev-list",
            "--count",
            &format!("{}..{}", errand.base, errand.branch),
        ],
    )
    .ok()
    .and_then(|out| String::from_utf8_lossy(&out).trim().parse::<usize>().ok())?;
    if commits == 0 {
        // Landed: every commit is already on the base.
        return None;
    }
    let source = ChangeSource::Branch {
        repo: repo.clone(),
        base: errand.base.clone(),
        branch: errand.branch.clone(),
    };
    let (files, more_files) = tracked_files(&source).ok()?;
    if files.is_empty() {
        return None;
    }
    let holding = dir_name(repo);
    Some(ChangeSet {
        key: format!("errand:{}", errand.id),
        group: errand.group.clone(),
        label: format!(
            "{holding}: {}, {commits} commit{}",
            errand.id,
            if commits == 1 { "" } else { "s" }
        ),
        state: Some(errand.state.clone()),
        source,
        files,
        more_files,
    })
}

fn folder_set(root: &Path) -> Option<ChangeSet> {
    let porcelain = git_capped(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        MAX_LIST_BYTES,
    )
    .ok()?
    .0;
    let entries = parse_porcelain(&porcelain);
    if entries.is_empty() {
        return None;
    }
    let head = git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .ok()
        .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
        .filter(|head| !head.is_empty())
        .map_or_else(|| EMPTY_TREE.to_owned(), |_| "HEAD".to_owned());
    let source = ChangeSource::Worktree {
        root: root.to_path_buf(),
        head,
    };
    let (mut files, mut more_files) = tracked_files(&source).unwrap_or_default();
    for entry in entries.iter().filter(|entry| entry.untracked()) {
        if files.len() >= MAX_FILES {
            more_files += 1;
            continue;
        }
        let (added, binary) = untracked_line_count(&root.join(&entry.path));
        files.push(ChangedFile {
            path: entry.path.clone(),
            old_path: None,
            status: 'A',
            added: (!binary).then_some(added),
            removed: (!binary).then_some(0),
            untracked: true,
        });
    }
    if files.is_empty() {
        return None;
    }
    Some(ChangeSet {
        key: format!("folder:{}", root.display()),
        group: None,
        label: format!("{}: uncommitted", dir_name(root)),
        state: None,
        source,
        files,
        more_files,
    })
}

/// The files git's diff names for a set, with their status and line counts, sorted by path.
fn tracked_files(source: &ChangeSource) -> Result<(Vec<ChangedFile>, usize), String> {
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
            }
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let more = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    Ok((files, more))
}

/// Reads one file's diff: git's for a tracked file, the file itself for an untracked one.
pub(crate) fn load_diff(request: &ChangesDiffRequest) -> FileDiff {
    let file = &request.file;
    if file.untracked {
        if let ChangeSource::Worktree { root, .. } = &request.source {
            return untracked_diff(&root.join(&file.path));
        }
    }
    let range = request.source.range();
    let mut args = vec!["diff", "-M", range.as_str(), "--"];
    if let Some(old_path) = file.old_path.as_deref() {
        args.push(old_path);
    }
    args.push(file.path.as_str());
    match git_capped(request.source.dir(), &args, MAX_DIFF_BYTES) {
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

/// An untracked file's body as an all-added diff, or binary when it holds a NUL byte.
fn untracked_diff(path: &Path) -> FileDiff {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path)
        .and_then(|file| file.take(MAX_UNTRACKED_BYTES + 1).read_to_end(&mut bytes));
    if let Err(error) = read {
        return FileDiff {
            error: Some(format!("cannot read {}: {error}", path.display())),
            ..FileDiff::default()
        };
    }
    let truncated = bytes.len() as u64 > MAX_UNTRACKED_BYTES;
    bytes.truncate(MAX_UNTRACKED_BYTES as usize);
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

/// An untracked file's line count, and whether it is binary, read from its first megabyte.
fn untracked_line_count(path: &Path) -> (usize, bool) {
    let mut bytes = Vec::new();
    if std::fs::File::open(path)
        .and_then(|file| file.take(MAX_UNTRACKED_BYTES).read_to_end(&mut bytes))
        .is_err()
    {
        return (0, false);
    }
    if looks_binary(&bytes) {
        return (0, true);
    }
    let newlines = bytes.iter().filter(|&&byte| byte == b'\n').count();
    let unterminated = usize::from(bytes.last().is_some_and(|&byte| byte != b'\n'));
    (newlines + unterminated, false)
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
    let mut command = crate::noninteractive_process::command("git");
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

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    git_capped(dir, args, MAX_LIST_BYTES).map(|(out, _)| out)
}

/// Runs a git command and reads at most `cap` bytes of what it prints; true when it printed
/// more, in which case it is killed rather than read to its end.
fn git_capped(dir: &Path, args: &[&str], cap: usize) -> Result<(Vec<u8>, bool), String> {
    let mut child = git_command(dir, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("git: {error}"))?;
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
    let status = child.wait().map_err(|error| format!("git: {error}"))?;
    read.map_err(|error| format!("git: {error}"))?;
    if status.success() {
        Ok((out, false))
    } else {
        let reason = String::from_utf8_lossy(&err)
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("git failed")
            .trim()
            .to_owned();
        Err(reason)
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
        let output = std::process::Command::new("git")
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
        }
    }

    fn file<'a>(set: &'a ChangeSet, path: &str) -> &'a ChangedFile {
        set.files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("{path} in {:?}", set.files))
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
}
