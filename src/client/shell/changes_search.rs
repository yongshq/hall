//! hall: the Changes panel's search. `/` opens a query over the panel; the list keeps only the
//! files whose path or changed lines (added and removed, never context) hold it, smartcase, a
//! plain substring. The first `/` reads every listed file's diff once, off the UI thread (one
//! `git diff` per part of a set, under the caps one file's diff has), and indexes the changed
//! lines in memory; every key after that searches the index, never git. Names are searched at
//! once, while the files are still being read.
//!
//! A key searches between two frames when the lines it looks through are few (a query that
//! extends the last one looks only through the files whose lines held that one); past that it
//! searches on a thread of its own, the list keeping the last hits until the new ones come, a
//! search overtaken by a newer key stopping where it is.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::client::changes::{
    self, ChangesHit, ChangesIndexRequest, ChangesSearchRequest, FileIndex, IndexSetRequest,
    IndexedFile, Needle, SearchCorpus, SearchHits,
};
use crate::client::shell::changes::{diff_key, ClientChangesPanel};

/// The most bytes of changed lines a key searches through itself; more is searched on a
/// thread of its own. A full search runs at about 2 to 4 GB/s here, a query with a hit on
/// every line far slower, so this keeps a key under a millisecond or so.
const SEARCH_IN_LOOP_BYTES: usize = 1 << 20;

#[derive(Debug, Default)]
pub(crate) struct ChangesSearch {
    pub(crate) query: String,
    /// The query line takes the keys.
    pub(crate) editing: bool,
    /// The query as matched; none while it is empty, when no filter is on.
    pub(crate) needle: Option<Needle>,
    /// The scan whose files the index was asked for; none before the first `/`.
    pub(crate) indexed_for: Option<u64>,
    /// Sets whose files are still being read.
    pub(crate) pending: usize,
    /// The paths and the lines read, by set and place in it, as the panel lists them.
    corpus: Arc<SearchCorpus>,
    /// Counts the corpus's changes, so hits of an older one are not narrowed from.
    version: u64,
    /// Each file's hit for the needle (or for the query before it, while a search runs).
    hits: Arc<SearchHits>,
    /// How many files the filter keeps.
    pub(crate) matched: usize,
    /// The query and the corpus the hits are for.
    hits_for: Option<(String, u64)>,
    /// The latest search's generation, shared with the one running off the UI thread.
    latest: Arc<AtomicU64>,
    /// A search runs off the UI thread; the hits shown are the last ones.
    pub(crate) searching: bool,
    /// The search to run off the UI thread, for the client loop to take.
    request: Option<ChangesSearchRequest>,
    /// The query changed: once its hits are in, the preview goes to the first match.
    aim: bool,
    /// The match `n` and `N` last went to: set, file and diff line.
    pub(crate) current: Option<(usize, usize, usize)>,
}

impl ChangesSearch {
    /// The query line is open or a filter is on: the index is wanted.
    pub(crate) fn active(&self) -> bool {
        self.editing || !self.query.is_empty()
    }

    pub(crate) fn filtering(&self) -> bool {
        self.needle.is_some()
    }

    pub(crate) fn indexing(&self) -> bool {
        self.pending > 0
    }

    pub(crate) fn hit(&self, set: usize, file: usize) -> Option<ChangesHit> {
        self.hits.get(set)?.get(file).copied().flatten()
    }

    /// No file's lines are kept.
    #[cfg(test)]
    pub(crate) fn index_is_empty(&self) -> bool {
        self.corpus.index.iter().flatten().all(Option::is_none)
    }

    /// The diff lines the query shows in, in one file.
    pub(crate) fn matching_lines(&self, set: usize, file: usize) -> Vec<usize> {
        match (self.needle.as_ref(), self.corpus.file(set, file)) {
            (Some(needle), Some(index)) => index.matching_lines(needle),
            _ => Vec::new(),
        }
    }

    /// The search queued to run off the UI thread.
    pub(crate) fn take_request(&mut self) -> Option<ChangesSearchRequest> {
        self.request.take()
    }

    fn set_index(&mut self, set: usize, file: usize, index: Option<FileIndex>) {
        let corpus = Arc::make_mut(&mut self.corpus);
        if let Some(slot) = corpus.index.get_mut(set).and_then(|row| row.get_mut(file)) {
            *slot = index.map(Arc::new);
            self.version += 1;
        }
    }
}

impl ClientChangesPanel {
    /// A filter is on: the list shows only the files it keeps.
    pub(crate) fn filtering(&self) -> bool {
        self.search.filtering()
    }

    /// Whether the list shows a file.
    pub(crate) fn shown(&self, set: usize, file: usize) -> bool {
        !self.filtering() || self.search.hit(set, file).is_some()
    }

    /// The corpus's paths, from the sets, its lines all unread; built again when the sets
    /// changed under it.
    fn ensure_corpus(&mut self) {
        let fits = self.search.corpus.paths.len() == self.sets.len()
            && self
                .search
                .corpus
                .paths
                .iter()
                .zip(&self.sets)
                .all(|(paths, set)| paths.len() == set.files.len());
        if fits {
            return;
        }
        self.search.corpus = Arc::new(SearchCorpus {
            paths: self
                .sets
                .iter()
                .map(|set| {
                    set.files
                        .iter()
                        .map(|file| (file.path.clone(), file.old_path.clone()))
                        .collect()
                })
                .collect(),
            index: self
                .sets
                .iter()
                .map(|set| vec![None; set.files.len()])
                .collect(),
        });
        self.search.version += 1;
    }

    /// The query changed, or what it is matched in did: every file's hit again. A query that
    /// extends the last one counts lines only in the files whose lines held that one, since no
    /// other can hold it. Few lines to look through, the hits are in when it returns (true);
    /// more, a search off the UI thread is queued (`take_request`) and its hits come later.
    pub(crate) fn refresh_hits(&mut self) -> bool {
        self.ensure_corpus();
        let search = &mut self.search;
        let generation = search.latest.fetch_add(1, Ordering::Relaxed) + 1;
        search.request = None;
        search.needle = Needle::new(&search.query);
        let Some(needle) = search.needle.clone() else {
            search.hits = Arc::default();
            search.hits_for = None;
            search.matched = 0;
            search.searching = false;
            return true;
        };
        let narrow = search
            .hits_for
            .as_ref()
            .filter(|(last, version)| {
                *version == search.version && needle.query().starts_with(last.as_str())
            })
            .map(|_| Arc::clone(&search.hits));
        let corpus = Arc::clone(&search.corpus);
        if corpus.search_bytes(&needle, narrow.as_deref()) > SEARCH_IN_LOOP_BYTES {
            search.searching = true;
            search.request = Some(ChangesSearchRequest {
                generation,
                latest: Arc::clone(&search.latest),
                corpus,
                needle,
                narrow,
            });
            return false;
        }
        let (hits, matched) =
            changes::search(&corpus, &needle, narrow.as_deref(), &|| false).unwrap_or_default();
        self.take_hits(hits, matched);
        true
    }

    fn take_hits(&mut self, hits: SearchHits, matched: usize) {
        let search = &mut self.search;
        search.hits = Arc::new(hits);
        search.matched = matched;
        search.searching = false;
        search.hits_for = search
            .needle
            .as_ref()
            .map(|needle| (needle.query().to_owned(), search.version));
    }

    /// A search run off the UI thread is done. True when it is the latest, so its hits show.
    pub(crate) fn receive_search(
        &mut self,
        generation: u64,
        hits: SearchHits,
        matched: usize,
    ) -> bool {
        if self.search.latest.load(Ordering::Relaxed) != generation || !self.search.searching {
            return false;
        }
        self.take_hits(hits, matched);
        true
    }

    /// The query changed: once its hits are in, the preview goes to its first match.
    pub(crate) fn aim_when_found(&mut self) {
        self.search.aim = true;
    }

    /// With the hits in: a filter that leaves the selected file out selects the first file it
    /// keeps, and the preview goes to the selected file's first match when the query changed
    /// or no match of that file was gone to yet. True when the selection moved.
    pub(crate) fn settle_selection(&mut self) -> bool {
        if !self.filtering() {
            self.search.current = None;
            self.search.aim = false;
            return false;
        }
        let mut moved = false;
        if !self.shown(self.selected_set, self.selected_file) {
            if let Some((set, file)) = self.first_shown() {
                self.selected_set = set;
                self.selected_file = file;
                self.diff_scroll = 0;
                self.diff_target = None;
                moved = true;
            }
        }
        let at = (self.selected_set, self.selected_file);
        let elsewhere = self
            .search
            .current
            .is_none_or(|(set, file, _)| (set, file) != at);
        if std::mem::take(&mut self.search.aim) || elsewhere {
            self.aim_at_first_match();
        }
        moved
    }

    /// Forgets the lines read and the hits: a scan replaced the sets. The paths are the new
    /// sets', so names are searched at once.
    pub(crate) fn drop_search_index(&mut self) {
        let search = &mut self.search;
        search.indexed_for = None;
        search.pending = 0;
        search.corpus = Arc::default();
        search.hits_for = None;
        search.current = None;
        self.ensure_corpus();
    }

    /// The files to read for the search, once per scan, while the search is open and no scan
    /// runs (the scan's arrival asks then). A file whose diff is read already is indexed here,
    /// from that diff, and not read again.
    pub(crate) fn index_request(&mut self) -> Option<ChangesIndexRequest> {
        if !self.search.active()
            || self.loading
            || self.sets.is_empty()
            || self.search.indexed_for == Some(self.generation)
        {
            return None;
        }
        self.ensure_corpus();
        let mut sets = Vec::new();
        for (set_index, set) in self.sets.iter().enumerate() {
            let mut commits = Vec::new();
            let mut copy = Vec::new();
            for (file_index, file) in set.files.iter().enumerate() {
                if let Some(read) = self.diffs.get(&diff_key(set, file)) {
                    let corpus = Arc::make_mut(&mut self.search.corpus);
                    corpus.index[set_index][file_index] = Some(Arc::new(FileIndex::new(read)));
                } else if file.special.is_none() {
                    if file.uncommitted {
                        copy.push(file.clone());
                    } else {
                        commits.push(file.clone());
                    }
                }
            }
            let mut parts = Vec::new();
            if !commits.is_empty() {
                parts.push((set.source.clone(), commits));
            }
            if let (Some(source), false) = (set.copy.as_ref(), copy.is_empty()) {
                parts.push((source.clone(), copy));
            }
            if !parts.is_empty() {
                sets.push(IndexSetRequest {
                    set_key: set.key.clone(),
                    parts,
                });
            }
        }
        self.search.version += 1;
        self.search.indexed_for = Some(self.generation);
        self.search.pending = sets.len();
        (!sets.is_empty()).then_some(ChangesIndexRequest {
            generation: self.generation,
            sets,
        })
    }

    /// Takes one set's files read for the search: each diff not read yet serves the preview
    /// too, and every file's lines go into the index. True when it is this scan's.
    pub(crate) fn receive_index(
        &mut self,
        generation: u64,
        set_key: &str,
        files: Vec<IndexedFile>,
    ) -> bool {
        if self.generation != generation || self.search.indexed_for != Some(generation) {
            return false;
        }
        self.search.pending = self.search.pending.saturating_sub(1);
        let Some(set_index) = self.sets.iter().position(|set| set.key == set_key) else {
            return true;
        };
        for file in files {
            let Some(file_index) = self.sets[set_index]
                .files
                .iter()
                .position(|f| f.path == file.path && f.uncommitted == file.uncommitted)
            else {
                continue;
            };
            let key = (set_key.to_owned(), file.path, file.uncommitted);
            // A diff read on its own since the request is what the preview shows: its lines
            // are the ones indexed.
            let index = match self.diffs.get(&key) {
                Some(read) => FileIndex::new(read),
                None => {
                    self.diffs.insert(key, file.diff);
                    file.index
                }
            };
            self.search.set_index(set_index, file_index, Some(index));
        }
        true
    }

    /// A file's diff read on its own, while the index is kept: its lines are indexed again, as
    /// the preview shows them. True when it was indexed.
    pub(crate) fn reindex_file(&mut self, set_key: &str, path: &str, uncommitted: bool) -> bool {
        if self.search.indexed_for != Some(self.generation) {
            return false;
        }
        let Some(set_index) = self.sets.iter().position(|set| set.key == set_key) else {
            return false;
        };
        let Some(file_index) = self.sets[set_index]
            .files
            .iter()
            .position(|f| f.path == path && f.uncommitted == uncommitted)
        else {
            return false;
        };
        let index = self
            .diffs
            .get(&(set_key.to_owned(), path.to_owned(), uncommitted))
            .map(FileIndex::new);
        self.search.set_index(set_index, file_index, index);
        true
    }

    /// The first file the filter keeps, in the panel's order.
    pub(crate) fn first_shown(&self) -> Option<(usize, usize)> {
        self.sets.iter().enumerate().find_map(|(set, s)| {
            (0..s.files.len())
                .find(|&file| self.shown(set, file))
                .map(|file| (set, file))
        })
    }

    /// The first match in the selected file, as where the preview goes and `n` counts from.
    pub(crate) fn aim_at_first_match(&mut self) {
        let (set, file) = (self.selected_set, self.selected_file);
        let first = self.search.matching_lines(set, file).first().copied();
        self.search.current = first.map(|line| (set, file, line));
        if first.is_some() {
            self.diff_target = first;
        }
    }

    /// The match after (or before) the one last gone to, through the kept files in the panel's
    /// order, round from the end to the start.
    pub(crate) fn next_match(&self, forward: bool) -> Option<(usize, usize, usize)> {
        let at = (self.selected_set, self.selected_file);
        let pick = |lines: &[usize]| {
            if forward {
                lines.first().copied()
            } else {
                lines.last().copied()
            }
        };
        // Within the selected file: after (or before) the match last gone to, or from its
        // first (or last) when none of its matches was gone to.
        let lines = self.search.matching_lines(at.0, at.1);
        let within = match self.search.current.filter(|c| (c.0, c.1) == at) {
            Some((_, _, line)) if forward => lines.iter().find(|&&l| l > line).copied(),
            Some((_, _, line)) => lines.iter().rev().find(|&&l| l < line).copied(),
            None => pick(&lines),
        };
        if let Some(line) = within {
            return Some((at.0, at.1, line));
        }
        // The files after (or before) the selected one, round to itself.
        let order: Vec<(usize, usize)> = self
            .sets
            .iter()
            .enumerate()
            .flat_map(|(set, s)| (0..s.files.len()).map(move |file| (set, file)))
            .filter(|&(set, file)| matches!(self.search.hit(set, file), Some(ChangesHit::Lines(_))))
            .collect();
        let count = order.len();
        if count == 0 {
            return None;
        }
        let start = order.iter().position(|&f| f >= at);
        let first = if forward {
            match start {
                Some(index) if order[index] == at => index + 1,
                Some(index) => index,
                None => 0,
            }
        } else {
            start.unwrap_or(count) + count - 1
        };
        (0..count)
            .map(|k| {
                if forward {
                    order[(first + k) % count]
                } else {
                    order[(first + count - k) % count]
                }
            })
            .find_map(|(set, file)| {
                pick(&self.search.matching_lines(set, file)).map(|line| (set, file, line))
            })
    }

    /// Drops the diffs read and the search with them, as the panel hides.
    pub(crate) fn forget_search(&mut self) {
        // A search still running stops.
        self.search.latest.fetch_add(1, Ordering::Relaxed);
        self.search = ChangesSearch::default();
        self.diffs.clear();
        self.diff_layout.take();
        self.diff_target = None;
    }

    /// The corpus, for the bench.
    #[cfg(test)]
    pub(crate) fn search_corpus(&self) -> Arc<SearchCorpus> {
        Arc::clone(&self.search.corpus)
    }
}

/// Typing into the query line: printable characters, never a control one.
pub(crate) fn push_query_text(query: &mut String, text: &str) {
    query.extend(text.chars().filter(|character| !character.is_control()));
}
