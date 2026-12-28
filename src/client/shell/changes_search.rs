//! hall: the Changes panel's search. `/` opens a query over the panel; the list keeps only the
//! files whose path or changed lines (added and removed, never context) hold it, smartcase, a
//! plain substring. The first `/` reads every listed file's diff once, off the UI thread (one
//! `git diff` per part of a set, and after a cut a few more, the smallest files first, under
//! the caps one file's diff has), and indexes the changed lines in memory; every key after
//! that searches the index, never git. Names are searched at once, while the files are still
//! being read.
//!
//! A key searches between two frames when the lines it looks through are few (a query that
//! extends the last one looks only through the files whose lines held that one); past that it
//! searches on the one search thread, the list keeping the last hits until the new ones come,
//! a search overtaken by a newer key stopping where it is.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::client::changes::{
    self, ChangeSet, ChangesHit, ChangesIndexRequest, ChangesSearchRequest, FileIndex,
    IndexSetRequest, IndexedFile, Needle, SearchCorpus, SearchHits,
};
use crate::client::shell::changes::{diff_key, ChangesView, ClientChangesPanel};

/// The most bytes of changed lines a key searches through itself; more is searched on the one
/// search thread. A full search runs at about 2 to 4 GB/s here, a query with a hit on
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
    /// The keys of the sets whose files are still being read. Until a set's come, the lines
    /// read for it before (by the scan before) stay searched, so its files do not drop out of
    /// the list and come back.
    pending: HashSet<String>,
    /// The keys of the sets the panel's own read found as they were, whose lines were all read
    /// already: the next read for the search leaves them alone.
    settled: HashSet<String>,
    /// By set key, how many of a set's files could not be read for the search (past what a
    /// part or the whole search keeps, or a failed read): their names are searched, their
    /// lines are not.
    unsearched: HashMap<String, usize>,
    /// By set key, how many of a set's files had their diff cut: only the lines before the cut
    /// are searched.
    partial: HashMap<String, usize>,
    /// The paths and the lines read, by set and place in it, as the panel lists them.
    corpus: Arc<SearchCorpus>,
    /// Counts the corpus's changes, so hits of an older one are not narrowed from.
    version: u64,
    /// Each file's hit as the list shows it: for the needle, or while a search runs off the UI
    /// thread, the names that hold it and the files whose lines held a query close to it.
    hits: Arc<SearchHits>,
    /// How many files the filter keeps.
    pub(crate) matched: usize,
    /// The query the hits shown are for.
    shown_for: Option<String>,
    /// The last whole search's query, corpus and hits: a query extending it narrows from them.
    found: Option<(String, u64, Arc<SearchHits>)>,
    /// The latest search's generation, shared with the one running off the UI thread. It only
    /// grows, the panel hiding included, so a result queued before never passes for a newer one.
    latest: Arc<AtomicU64>,
    /// The latest read of the sets' files, shared with the one running: one overtaken stops.
    index_latest: Arc<AtomicU64>,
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
        !self.pending.is_empty()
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

    /// A read of the sets' files still running stops: the panel hid, or a scan started whose
    /// sets will be read again.
    pub(crate) fn stop_index(&mut self) {
        self.index_latest.fetch_add(1, Ordering::Relaxed);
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

    /// Whether the list shows a file: its set is in the view, and the filter, if one is on,
    /// keeps it.
    pub(crate) fn shown(&self, set: usize, file: usize) -> bool {
        self.in_view(set) && (!self.filtering() || self.search.hit(set, file).is_some())
    }

    /// How many files the filter keeps in the sets the view shows.
    pub(crate) fn matched_in_view(&self) -> usize {
        if self.view == ChangesView::All {
            return self.search.matched;
        }
        self.sets_in_view()
            .map(|(set, s)| {
                (0..s.files.len())
                    .filter(|&file| self.search.hit(set, file).is_some())
                    .count()
            })
            .sum()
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
            search.shown_for = None;
            search.found = None;
            search.matched = 0;
            search.searching = false;
            return true;
        };
        let narrow = search
            .found
            .as_ref()
            .filter(|(last, version, _)| {
                *version == search.version && needle.query().starts_with(last.as_str())
            })
            .map(|(_, _, hits)| Arc::clone(hits));
        let corpus = Arc::clone(&search.corpus);
        if corpus.search_bytes(&needle, narrow.as_deref()) > SEARCH_IN_LOOP_BYTES {
            // Until its hits come, the names that hold it show at once, with the files whose
            // lines held the query shown before when this one extends or shortens it.
            let query = needle.query();
            let close = search
                .shown_for
                .as_deref()
                .is_some_and(|shown| query.starts_with(shown) || shown.starts_with(query));
            let (hits, matched) =
                changes::name_hits(&corpus, &needle, close.then_some(&*search.hits));
            search.hits = Arc::new(hits);
            search.matched = matched;
            search.shown_for = Some(query.to_owned());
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
        search.shown_for = search
            .needle
            .as_ref()
            .map(|needle| needle.query().to_owned());
        search.found = search.needle.as_ref().map(|needle| {
            (
                needle.query().to_owned(),
                search.version,
                Arc::clone(&search.hits),
            )
        });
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

    /// A scan replaced the sets (`before`): each file still listed keeps its lines read, its
    /// hit and the match last gone to in it, at its new place, until its set's files are read
    /// again (`index_request`). So a filter keeps showing a file found by its lines, and keeps
    /// it selected, while its set is read again; a file no longer listed drops out. A set of
    /// `unchanged` (read as before by the panel's own read) whose lines were read in full is
    /// not read again: its lines and its counts of files not searched stay.
    pub(crate) fn carry_search_over(&mut self, before: &[ChangeSet], unchanged: &HashSet<String>) {
        let place: HashMap<(&str, &str, bool), (usize, usize)> = before
            .iter()
            .enumerate()
            .flat_map(|(set_index, set)| {
                set.files.iter().enumerate().map(move |(file_index, file)| {
                    (
                        (set.key.as_str(), file.path.as_str(), file.uncommitted),
                        (set_index, file_index),
                    )
                })
            })
            .collect();
        let search = &mut self.search;
        let old_index = std::mem::take(&mut search.corpus);
        let old_hits = std::mem::take(&mut search.hits);
        let mut corpus = SearchCorpus::default();
        let mut hits = SearchHits::new();
        let mut moved: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
        for (set_index, set) in self.sets.iter().enumerate() {
            let mut paths = Vec::with_capacity(set.files.len());
            let mut index = Vec::with_capacity(set.files.len());
            let mut row = Vec::with_capacity(set.files.len());
            for (file_index, file) in set.files.iter().enumerate() {
                let old = place
                    .get(&(set.key.as_str(), file.path.as_str(), file.uncommitted))
                    .copied();
                if let Some(old) = old {
                    moved.insert(old, (set_index, file_index));
                }
                paths.push((file.path.clone(), file.old_path.clone()));
                index.push(old.and_then(|(s, f)| old_index.index.get(s)?.get(f)?.clone()));
                row.push(old.and_then(|(s, f)| old_hits.get(s)?.get(f).copied().flatten()));
            }
            corpus.paths.push(paths);
            corpus.index.push(index);
            hits.push(row);
        }
        search.matched = hits.iter().flatten().filter(|hit| hit.is_some()).count();
        search.corpus = Arc::new(corpus);
        search.hits = Arc::new(hits);
        search.version += 1;
        search.found = None;
        search.settled = if search.indexed_for.is_some() {
            unchanged
                .iter()
                .filter(|key| !search.pending.contains(*key))
                .cloned()
                .collect()
        } else {
            HashSet::new()
        };
        search.indexed_for = None;
        search.pending.clear();
        let settled = &search.settled;
        search.unsearched.retain(|key, _| settled.contains(key));
        search.partial.retain(|key, _| settled.contains(key));
        search.current = search
            .current
            .and_then(|(set, file, line)| moved.get(&(set, file)).map(|&(s, f)| (s, f, line)));
    }

    /// How many files' lines the search does not look through: those of a set not read (past
    /// what a part or the whole search keeps, or a failed read) and those past a set's cap, not
    /// listed.
    pub(crate) fn unsearched(&self) -> usize {
        self.sets_in_view()
            .map(|(_, set)| {
                self.search.unsearched.get(&set.key).copied().unwrap_or(0) + set.more_files
            })
            .sum()
    }

    /// How many files' lines the search looks through only in part: their diff was cut, and
    /// the lines past the cut are not searched.
    pub(crate) fn searched_in_part(&self) -> usize {
        self.sets_in_view()
            .filter_map(|(_, set)| self.search.partial.get(&set.key))
            .sum()
    }

    /// Counts a set's files whose lines could not be read (no diff read, or one that failed)
    /// and those whose diff was cut.
    fn count_unsearched(&mut self, set_index: usize) {
        let set = &self.sets[set_index];
        let (mut unsearched, mut partial) = (0, 0);
        for file in set.files.iter().filter(|file| file.special.is_none()) {
            match self.diffs.get(&diff_key(set, file)) {
                Some(diff) if diff.error.is_none() => partial += usize::from(diff.truncated),
                _ => unsearched += 1,
            }
        }
        self.search.unsearched.insert(set.key.clone(), unsearched);
        self.search.partial.insert(set.key.clone(), partial);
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
        let mut read_all = Vec::new();
        // The diffs read already, and the index of their lines, count against what the search
        // keeps in all.
        let mut kept = 0;
        let settled = std::mem::take(&mut self.search.settled);
        for (set_index, set) in self.sets.iter().enumerate() {
            if settled.contains(&set.key) {
                // Read as before: its lines stay, and its diffs still count.
                kept += set
                    .files
                    .iter()
                    .filter_map(|file| self.diffs.get(&diff_key(set, file)))
                    .map(changes::resident_bytes)
                    .sum::<usize>();
                continue;
            }
            let mut commits = Vec::new();
            let mut copy = Vec::new();
            for (file_index, file) in set.files.iter().enumerate() {
                let corpus = Arc::make_mut(&mut self.search.corpus);
                let slot = &mut corpus.index[set_index][file_index];
                if let Some(read) = self.diffs.get(&diff_key(set, file)) {
                    kept += changes::resident_bytes(read);
                    *slot = Some(Arc::new(FileIndex::new(read)));
                } else if file.special.is_some() {
                    *slot = None;
                } else if file.uncommitted {
                    // Its lines read before stay searched until it is read again.
                    copy.push(file.clone());
                } else {
                    commits.push(file.clone());
                }
            }
            let mut parts = Vec::new();
            if !commits.is_empty() {
                parts.push((set.source.clone(), commits));
            }
            if let (Some(source), false) = (set.copy.as_ref(), copy.is_empty()) {
                parts.push((source.clone(), copy));
            }
            if parts.is_empty() {
                read_all.push(set_index);
            } else {
                sets.push(IndexSetRequest {
                    set_key: set.key.clone(),
                    parts,
                });
            }
        }
        for set_index in read_all {
            self.count_unsearched(set_index);
        }
        self.search.version += 1;
        self.search.indexed_for = Some(self.generation);
        self.search.pending = sets.iter().map(|set| set.set_key.clone()).collect();
        // A read still running, of the sets before, stops: this one takes its place.
        let ticket = self.search.index_latest.fetch_add(1, Ordering::Relaxed) + 1;
        (!sets.is_empty()).then_some(ChangesIndexRequest {
            generation: self.generation,
            ticket,
            latest: Arc::clone(&self.search.index_latest),
            budget: changes::MAX_INDEX_BYTES.saturating_sub(kept),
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
        self.search.pending.remove(set_key);
        let Some(set_index) = self.sets.iter().position(|set| set.key == set_key) else {
            return true;
        };
        // The set's lines are this scan's from here on: a file's lines read for the scan before
        // go, whether or not it was read again.
        for file_index in 0..self.sets[set_index].files.len() {
            let set = &self.sets[set_index];
            if !self
                .diffs
                .contains_key(&diff_key(set, &set.files[file_index]))
            {
                self.search.set_index(set_index, file_index, None);
            }
        }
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
        self.count_unsearched(set_index);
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
        if !self.search.pending.contains(set_key) {
            self.count_unsearched(set_index);
        }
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

    /// The match after (or before) the one last gone to, through the kept files of the sets the
    /// view shows in the panel's order, round from the end to the start.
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
            .filter(|&(set, file)| {
                self.in_view(set)
                    && matches!(self.search.hit(set, file), Some(ChangesHit::Lines(_)))
            })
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
        // A search or a read still running stops. The counters are kept, never started again
        // from naught, so a result sent before the panel hid never matches a newer search.
        self.search.latest.fetch_add(1, Ordering::Relaxed);
        self.search.stop_index();
        self.search = ChangesSearch {
            latest: Arc::clone(&self.search.latest),
            index_latest: Arc::clone(&self.search.index_latest),
            ..ChangesSearch::default()
        };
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
