//! hall: drawing the Changes panel on the right edge, and its preview: the selected file's
//! unified diff over the panes to the panel's left.

use super::*;
use crate::client::changes::{
    short_reason, ChangedFile, ChangesHit, DiffLine, DiffLineKind, FileDiff, Needle,
};
use crate::client::shell::changes::{diff_key, ChangesFocus, ChangesView, ClientChangesPanel};

/// A file row drawn, with its set and its place in that set.
pub(crate) type FileRowHit = (Rect, (usize, usize));

/// Where the panel drew what the mouse and the keys need to know.
#[derive(Debug, Default)]
pub(crate) struct ChangesPanelRender {
    pub(crate) panel: Rect,
    pub(crate) preview: Rect,
    pub(crate) file_rows: Vec<FileRowHit>,
    /// The first row of the file list drawn.
    pub(crate) list_scroll: usize,
    pub(crate) diff_height: usize,
    pub(crate) diff_max_scroll: usize,
    /// The row the diff was drawn from; none when no preview was drawn, so it keeps its place.
    pub(crate) diff_scroll: Option<usize>,
    /// The preview went to the line it was asked to (`diff_target`), so that is done.
    pub(crate) diff_target_used: bool,
    /// Where the cursor stands while the query line has the keys.
    pub(crate) cursor: Option<(u16, u16)>,
}

/// Draws the panel in `area` and, while it has the keys, the preview in `preview`.
pub(crate) fn render_changes_panel(
    b: &mut Buffer,
    area: Rect,
    preview: Option<Rect>,
    o: &ClientChangesPanel,
    focus_key: Option<&str>,
    p: &Palette,
) -> ChangesPanelRender {
    let mut render = ChangesPanelRender {
        panel: area,
        ..ChangesPanelRender::default()
    };
    let base = Style::default()
        .bg(p.sidebar_bg)
        .remove_modifier(Modifier::DIM);
    clear(b, area, base);
    // A rule down its left edge, as the left sidebar has down its right: in the accent while
    // the panel has the keys, so its focus shows the whole height of the screen.
    let rule = if o.focused() { p.accent } else { p.surface_dim };
    for y in area.y..area.bottom() {
        b[(area.x, y)].set_symbol("│").set_style(base.fg(rule));
    }
    let inner = Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(1),
        area.height,
    );
    if inner.width < 4 || inner.height < 4 {
        return render;
    }
    render.cursor = render_panel_header(b, inner, o, base, p);
    render_panel_title(b, inner, o, base, p);
    let footer_y = inner.bottom() - 1;
    // `a` names the scope it switches to.
    let scope = scope_key_word(o);
    let footers: Vec<String> = match o.focus {
        _ if o.search.editing && o.focused() => vec![
            " type to search · enter keep · esc clear".into(),
            " enter keep · esc clear".into(),
            " esc clear".into(),
        ],
        ChangesFocus::List if o.filtering() => vec![
            format!(" j/k match · enter diff · / edit · {scope} · r refresh · esc back"),
            " j/k match · enter diff · / edit · r refresh · esc back".into(),
            " j/k match · enter diff · / edit · esc back".into(),
            " j/k match · / edit · esc back".into(),
            " esc back".into(),
        ],
        ChangesFocus::List => vec![
            format!(
                " j/k file · enter diff · / search · {scope} · d/u scroll · r refresh · esc back"
            ),
            " j/k file · enter diff · / search · d/u scroll · r refresh · esc back".into(),
            format!(" j/k file · enter diff · / search · {scope} · r · esc back"),
            " j/k file · enter diff · / search · r · esc back".into(),
            " j/k · enter diff · / search · esc back".into(),
            " j/k · enter diff · esc back".into(),
            " esc back".into(),
        ],
        ChangesFocus::Preview if o.filtering() => vec![
            " j/k scroll · n/N match · g/G ends · / edit · esc list".into(),
            " j/k scroll · n/N match · esc list".into(),
            " n/N match · esc list".into(),
            " esc list".into(),
        ],
        ChangesFocus::Preview => vec![
            " j/k scroll · n/p file · g/G ends · / search · esc list".into(),
            " j/k scroll · n/p file · g/G ends · esc list".into(),
            " j/k scroll · n/p file · esc list".into(),
            " esc list".into(),
        ],
        ChangesFocus::Off => Vec::new(),
    };
    let unfocused = focus_key.map(|key| format!(" {key} to look"));
    let footer = footers
        .iter()
        .map(String::as_str)
        .chain(unfocused.as_deref())
        .find(|line| display_width(line) <= inner.width)
        .unwrap_or("");
    put_text(
        b,
        inner.x,
        footer_y,
        inner.width,
        footer,
        base.fg(p.overlay0),
    );
    let mut body = Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 3);
    // A failed read says so on the header's second row; while the query line takes that row,
    // it says so here, under it.
    if let Some(error) = o
        .error
        .as_deref()
        .filter(|_| o.search.active() && body.height > 1)
    {
        put_text(
            b,
            body.x,
            body.y,
            body.width,
            &fit_end(&format!(" {error}"), body.width as usize),
            base.fg(p.yellow),
        );
        body.y += 1;
        body.height -= 1;
    }
    // The note on what the listing names takes the header's second row only when it is free:
    // with a failed read's word there, it gets a row of its own, so neither hides the other.
    if let Some(note) = o
        .note
        .as_deref()
        .filter(|_| o.error.is_some() && (o.search.active() || !o.loading) && body.height > 1)
    {
        put_text(
            b,
            body.x,
            body.y,
            body.width,
            &fit_end(&format!(" {note}"), body.width as usize),
            base.fg(p.peach),
        );
        body.y += 1;
        body.height -= 1;
    }
    // A read older than the panel reads on its own says how old it is, right under the
    // header, and its list is dimmed: what it shows may be long gone.
    if let Some(age) = o.age.as_deref().filter(|_| body.height > 1) {
        let forms = [
            format!(" read {age} ago, r to refresh"),
            format!(" read {age} ago"),
            format!(" {age} ago"),
        ];
        let text = forms
            .iter()
            .find(|form| display_width(form) <= body.width)
            .unwrap_or(&forms[2]);
        put_text(
            b,
            body.x,
            body.y,
            body.width,
            &fit_end(text, body.width as usize),
            base.fg(p.yellow),
        );
        body.y += 1;
        body.height -= 1;
    }
    // Under a filter, a word on the files whose lines it does not look through, and one on
    // those it looks through only up to their diff's cut, right under the query line. Each
    // has shorter forms, as the footers do, so a narrow panel keeps what it means.
    let (unsearched, partial) = (o.unsearched(), o.searched_in_part());
    let notes = [
        (unsearched > 0).then(|| {
            vec![
                format!(
                    " content of {unsearched} file{} not searched",
                    plural(unsearched)
                ),
                format!(" {unsearched} not searched"),
            ]
        }),
        (partial > 0).then(|| {
            vec![
                format!(
                    " content of {partial} file{} searched in part",
                    plural(partial)
                ),
                format!(" {partial} searched in part"),
                format!(" {partial} in part"),
            ]
        }),
    ];
    for forms in notes.into_iter().flatten() {
        if !o.filtering() || body.height <= 1 {
            break;
        }
        let width = body.width as usize;
        let text = forms
            .iter()
            .find(|form| display_width(form) <= body.width)
            .or(forms.last())
            .map(|form| fit_end(form, width))
            .unwrap_or_default();
        put_text(b, body.x, body.y, body.width, &text, base.fg(p.peach));
        body.y += 1;
        body.height -= 1;
    }
    // What the list shows, right over it, under the words on the read and the search: `All`,
    // or what the pane followed works on.
    if body.height > 1 {
        render_scope_row(b, Rect::new(body.x, body.y, body.width, 1), o, base, p);
        body.y += 1;
        body.height -= 1;
    }
    let (scroll, rows) = render_panel_list(b, body, o, base, p);
    if o.old {
        b.set_style(body, Style::default().add_modifier(Modifier::DIM));
    }
    render.list_scroll = scroll;
    render.file_rows = rows;
    if let Some(preview) = preview.filter(|area| area.width > 0 && area.height > 1) {
        let style = Style::default()
            .bg(p.panel_bg)
            .remove_modifier(Modifier::DIM);
        clear(b, preview, style);
        let (height, max_scroll, scroll, target_used) =
            render_diff(b, preview, o, o.focus == ChangesFocus::Preview, style, p);
        render.preview = preview;
        render.diff_height = height;
        render.diff_max_scroll = max_scroll;
        render.diff_scroll = Some(scroll);
        render.diff_target_used = target_used;
    }
    render
}

/// `a` and the scope it switches to: `a all` under follow, `a follow` under all.
fn scope_key_word(o: &ClientChangesPanel) -> &'static str {
    match o.view {
        ChangesView::All => "a follow",
        _ => "a all",
    }
}

/// The scope row: ` All`, or ` This reeve: ansel`, a folder's path cut at its start, so its
/// end, the repository's name, shows. While the panel has the keys, `a` and the scope it
/// switches to stand at its right end, where they fit beside the words.
fn render_scope_row(b: &mut Buffer, rect: Rect, o: &ClientChangesPanel, base: Style, p: &Palette) {
    let (words, name) = o.view_words();
    let mut right = rect.right();
    if o.focused() {
        let key = format!(" {} ", scope_key_word(o));
        let key_width = display_width(&key);
        let needed = 1 + display_width(words) + 4 + key_width;
        if rect.width >= needed {
            right -= key_width;
            put_segment(b, right, rect.y, rect.right(), &key, base.fg(p.overlay0));
        }
    }
    let x = put_segment(b, rect.x, rect.y, right, " ", base);
    let x = put_segment(
        b,
        x,
        rect.y,
        right,
        words,
        base.fg(p.overlay1).add_modifier(Modifier::BOLD),
    );
    if let Some(name) = name {
        let room = right.saturating_sub(x) as usize;
        let name = if matches!(o.view, ChangesView::Folder { .. }) {
            fit_start(&name, room)
        } else {
            fit_end(&name, room)
        };
        put_segment(b, x, rect.y, right, &name, base.fg(p.text));
    }
}

/// Resets every cell of `area` to a blank in `style`: what the panes drew there goes, its
/// bold, italics and underlines too, which a style set over it would keep.
fn clear(b: &mut Buffer, area: Rect, style: Style) {
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            b[(x, y)].reset();
        }
    }
    b.set_style(area, style);
}

const PANEL_TITLE: &str = " Changes";

/// The title, drawn over the header's first cells once the counts are down. While the panel
/// has the keys it is a pill, as the tab bar draws its active tab, ` Changes `: its closing
/// blank is the first of the two blanks the counts start with, so they stay where they are
/// either way, and the header fits what it fitted before.
fn render_panel_title(
    b: &mut Buffer,
    inner: Rect,
    o: &ClientChangesPanel,
    base: Style,
    p: &Palette,
) {
    let right = inner.right();
    if !o.focused() {
        put_segment(
            b,
            inner.x,
            inner.y,
            right,
            PANEL_TITLE,
            base.fg(p.text).add_modifier(Modifier::BOLD),
        );
        return;
    }
    let pill = Style::default()
        .fg(panel_contrast_fg(p))
        .bg(p.accent)
        .add_modifier(Modifier::BOLD);
    let x = put_segment(b, inner.x, inner.y, right, PANEL_TITLE, pill);
    put_segment(b, x, inner.y, right, " ", pill);
}

/// The count of files and lines (under a filter, of the files it keeps) after the title's
/// place, and the second row: the query line while the search is open or a filter is on, else
/// a word on loading or a note. Returns where the cursor stands while the query line has the
/// keys.
fn render_panel_header(
    b: &mut Buffer,
    inner: Rect,
    o: &ClientChangesPanel,
    base: Style,
    p: &Palette,
) -> Option<(u16, u16)> {
    let right = inner.right();
    let x = inner
        .x
        .saturating_add(display_width(PANEL_TITLE))
        .min(right);
    if o.search.active() {
        if o.filtering() {
            let matched = o.matched_in_view();
            let style = base.fg(p.accent);
            let full = format!(
                "  {matched} file{} match{}",
                plural(matched),
                if matched == 1 { "es" } else { "" }
            );
            let short = format!("  {matched} match");
            put_whole(
                b,
                x,
                inner.y,
                right,
                &[vec![(full, style)], vec![(short, style)]],
            );
        }
        return render_query_line(b, inner, o, base, p);
    }
    // The counts are of the sets the view shows.
    let files: usize = o
        .sets_in_view()
        .map(|(_, set)| set.files.len() + set.more_files)
        .sum();
    let added: usize = o
        .sets_in_view()
        .flat_map(|(_, set)| &set.files)
        .filter_map(|f| f.added)
        .sum();
    let removed: usize = o
        .sets_in_view()
        .flat_map(|(_, set)| &set.files)
        .filter_map(|f| f.removed)
        .sum();
    put_whole(
        b,
        x,
        inner.y,
        right,
        &count_forms(
            format!("  {files} file{}", plural(files)),
            Vec::new(),
            added,
            removed,
            base,
            p,
        ),
    );
    let (text, color) = if o.loading {
        (" reading git…".to_owned(), p.yellow)
    } else if let Some(error) = o.error.as_deref() {
        (format!(" {error}"), p.yellow)
    } else if let Some(note) = o.note.as_deref() {
        (format!(" {note}"), p.peach)
    } else {
        return None;
    };
    put_text(
        b,
        inner.x,
        inner.y + 1,
        inner.width,
        &fit_end(&text, inner.width as usize),
        base.fg(color),
    );
    None
}

/// The query line, ` / query`, its end kept in view, with `reading git…` or `indexing…` at
/// its right while the files are read. Returns the cursor's place while it has the keys.
fn render_query_line(
    b: &mut Buffer,
    inner: Rect,
    o: &ClientChangesPanel,
    base: Style,
    p: &Palette,
) -> Option<(u16, u16)> {
    let y = inner.y + 1;
    let editing = o.search.editing && o.focused();
    let status = if o.loading {
        "reading git… "
    } else if o.search.indexing() {
        "indexing… "
    } else if o.search.searching {
        "searching… "
    } else {
        ""
    };
    let status_width = display_width(status) as usize;
    let room = (inner.width as usize).saturating_sub(status_width + 4);
    let query = fit_start(&o.search.query, room);
    let x = put_segment(b, inner.x, y, inner.right(), " / ", base.fg(p.accent));
    let style = if editing {
        base.fg(p.text)
    } else {
        base.fg(p.overlay1)
    };
    let end = put_segment(b, x, y, inner.right(), &query, style);
    if !status.is_empty() {
        let at = inner.right().saturating_sub(status_width as u16);
        put_segment(b, at, y, inner.right(), status, base.fg(p.yellow));
    }
    editing.then(|| (end.min(inner.right().saturating_sub(1)), y))
}

/// One line of the panel's list.
enum PanelRow {
    /// A reeve's name over its errands' sets, or `unowned` over the rest.
    Group(Option<String>),
    /// A set's label, then its state, file count and lines.
    Label(usize),
    Detail(usize),
    /// The heading over an errand's uncommitted edits, after its committed files.
    Uncommitted,
    File(usize, usize),
    /// Files a set has past the cap, not listed.
    More(usize),
}

/// The list's rows; under a filter, only the files it keeps, and the sets with none left out.
fn panel_rows(o: &ClientChangesPanel) -> Vec<PanelRow> {
    let mut rows = Vec::new();
    let mut group: Option<Option<&str>> = None;
    let filtering = o.filtering();
    for (index, set) in o.sets_in_view() {
        let shown: Vec<usize> = (0..set.files.len())
            .filter(|&file| o.shown(index, file))
            .collect();
        if filtering && shown.is_empty() {
            continue;
        }
        if group != Some(set.group.as_deref()) {
            group = Some(set.group.as_deref());
            rows.push(PanelRow::Group(set.group.clone()));
        }
        rows.push(PanelRow::Label(index));
        rows.push(PanelRow::Detail(index));
        let mut uncommitted = false;
        for file in shown {
            if set.files[file].uncommitted && !uncommitted {
                uncommitted = true;
                rows.push(PanelRow::Uncommitted);
            }
            rows.push(PanelRow::File(index, file));
        }
        // The files past the cap are not searched: under a filter, the word above the list
        // counts them.
        if set.more_files > 0 && !filtering {
            rows.push(PanelRow::More(set.more_files));
        }
    }
    rows
}

/// Draws the list from where it was scrolled, moved as little as keeps the selected file in
/// view, with its set's label above it when they fit together. Returns the first row drawn
/// and the file rows' hits.
fn render_panel_list(
    b: &mut Buffer,
    body: Rect,
    o: &ClientChangesPanel,
    base: Style,
    p: &Palette,
) -> (usize, Vec<FileRowHit>) {
    let mut hits = Vec::new();
    if o.sets.is_empty() {
        let text = if o.loading {
            " reading git…"
        } else {
            " no changes in this hall"
        };
        put_text(b, body.x, body.y, body.width, text, base.fg(p.overlay0));
        return (0, hits);
    }
    let rows = panel_rows(o);
    // The pane followed works on nothing read: one line says so, and how to see every set.
    if o.sets_in_view().next().is_none() {
        let text = if o.loading {
            " reading git…".to_owned()
        } else {
            format!(" nothing here · {}", scope_key_word(o))
        };
        put_text(
            b,
            body.x,
            body.y,
            body.width,
            &fit_end(&text, body.width as usize),
            base.fg(p.overlay0),
        );
        return (0, hits);
    }
    if rows.is_empty() {
        let text = if o.search.indexing() || o.loading {
            " no file matches yet: indexing…"
        } else {
            " no file matches"
        };
        put_text(b, body.x, body.y, body.width, text, base.fg(p.overlay0));
        return (0, hits);
    }
    let height = body.height as usize;
    let selected = rows
        .iter()
        .position(|row| {
            matches!(row, PanelRow::File(set, file)
                if (*set, *file) == (o.selected_set, o.selected_file))
        })
        .unwrap_or(0);
    // The set's own heading rows above the selected file, its group's too when directly above.
    let head = rows[..selected]
        .iter()
        .rposition(|row| matches!(row, PanelRow::Label(_)))
        .map_or(selected, |label| {
            if label > 0 && matches!(rows[label - 1], PanelRow::Group(_)) {
                label - 1
            } else {
                label
            }
        });
    let mut offset = o.list_scroll.min(rows.len().saturating_sub(height));
    if selected < offset {
        offset = if selected - head < height {
            head
        } else {
            selected
        };
    }
    if selected >= offset + height {
        offset = selected + 1 - height;
    }
    let width = body.width as usize;
    let list_focused = o.focus == ChangesFocus::List;
    // The set each row is of, so a set git could not read is dimmed whole.
    let mut row_set = None;
    for row in rows.iter().take(offset) {
        if let PanelRow::Label(index) = row {
            row_set = Some(*index);
        }
    }
    for (line, row) in rows.iter().skip(offset).take(height).enumerate() {
        let y = body.y + line as u16;
        let rect = Rect::new(body.x, y, body.width, 1);
        match row {
            PanelRow::Group(_) => row_set = None,
            PanelRow::Label(index) => row_set = Some(*index),
            _ => {}
        }
        match row {
            PanelRow::Group(name) => {
                let (text, style) = match name {
                    Some(name) => (name.as_str(), base.fg(p.mauve).add_modifier(Modifier::BOLD)),
                    None => ("unowned", base.fg(p.overlay1).add_modifier(Modifier::BOLD)),
                };
                put_text(
                    b,
                    rect.x,
                    y,
                    rect.width,
                    &fit_end(&format!(" {text}"), width),
                    style,
                );
            }
            PanelRow::Label(index) => {
                let set = &o.sets[*index];
                // A set git could not read shows its last good entry, said to be stale.
                let (label, color) = match &set.failed {
                    Some(_) if !set.files.is_empty() => {
                        (format!("  {} · stale", set.label), p.yellow)
                    }
                    _ => (format!("  {}", set.label), p.text),
                };
                put_text(
                    b,
                    rect.x,
                    y,
                    rect.width,
                    &fit_end(&label, width),
                    base.fg(color),
                );
            }
            PanelRow::Detail(index) => render_set_detail(b, rect, o, *index, base, p),
            PanelRow::Uncommitted => put_text(
                b,
                rect.x,
                y,
                rect.width,
                &fit_end("    uncommitted", width),
                base.fg(p.peach).add_modifier(Modifier::BOLD),
            ),
            PanelRow::File(set, file) => {
                let selected = (*set, *file) == (o.selected_set, o.selected_file);
                let style = match (selected, list_focused) {
                    (true, true) => base.bg(p.surface1),
                    (true, false) => base.bg(p.surface0),
                    _ => base,
                };
                let hit = if o.filtering() {
                    o.search.hit(*set, *file)
                } else {
                    None
                };
                render_file_row(b, rect, &o.sets[*set].files[*file], hit, style, p);
                hits.push((rect, (*set, *file)));
            }
            PanelRow::More(count) => put_text(
                b,
                rect.x,
                y,
                rect.width,
                &fit_end(&format!("    … {count} more files not listed"), width),
                base.fg(p.overlay0),
            ),
        }
        if row_set.is_some_and(|index| o.sets[index].failed.is_some()) {
            b.set_style(rect, Style::default().add_modifier(Modifier::DIM));
        }
    }
    (offset, hits)
}

/// A set's state, file count and lines; under a filter, how many of its files it keeps
/// (`6 of 36 files`) and the lines of those. The count always shows whole: when not even its
/// barest form (`18`, `6/36`) fits after the state, the state is cut, never the count.
fn render_set_detail(
    b: &mut Buffer,
    rect: Rect,
    o: &ClientChangesPanel,
    index: usize,
    style: Style,
    p: &Palette,
) {
    let set = &o.sets[index];
    // A set git could not read, with no good entry to show: why, never `0 files`.
    if let Some(reason) = set.failed.as_deref().filter(|_| set.files.is_empty()) {
        put_text(
            b,
            rect.x,
            rect.y,
            rect.width,
            &fit_end(
                &format!("    cannot read: {}", short_reason(reason)),
                rect.width as usize,
            ),
            style.fg(p.yellow),
        );
        return;
    }
    let right = rect.right();
    let mut x = rect.x + 4.min(rect.width);
    let count = set.files.len() + set.more_files;
    let files: Vec<&ChangedFile> = set
        .files
        .iter()
        .enumerate()
        .filter(|&(file, _)| o.shown(index, file))
        .map(|(_, file)| file)
        .collect();
    let (text, shorter) = if o.filtering() {
        (
            format!("{} of {count} file{}", files.len(), plural(count)),
            vec![
                format!("{} of {count}", files.len()),
                format!("{}/{count}", files.len()),
            ],
        )
    } else {
        (
            format!("{count} file{}", plural(count)),
            vec![count.to_string()],
        )
    };
    let added: usize = files.iter().filter_map(|file| file.added).sum();
    let removed: usize = files.iter().filter_map(|file| file.removed).sum();
    let forms = count_forms(text, shorter, added, removed, style, p);
    if let Some(state) = set.state.as_deref() {
        let color = match state {
            "working" => p.yellow,
            "done" => p.green,
            "failed" | "blocked" | "needs-decision" => p.red,
            _ => p.overlay1,
        };
        let separator = " · ";
        let barest = forms.last().map_or(0, |form| {
            form.iter()
                .map(|(text, _)| display_width(text) as usize)
                .sum::<usize>()
        });
        let room = (right.saturating_sub(x) as usize)
            .saturating_sub(display_width(separator) as usize + barest);
        let state = fit_end(state, room);
        // A cut state keeps at least one letter before its ellipsis, or goes with its `·`.
        if !state.is_empty() && state != "…" {
            x = put_segment(b, x, rect.y, right, &state, style.fg(color));
            x = put_segment(b, x, rect.y, right, separator, style.fg(p.overlay0));
        }
    }
    put_whole(b, x, rect.y, right, &forms);
}

/// A line's file count and lines, `12 files +250012 -22`, from its fullest form to its
/// shortest: the removed lines go first, then the added, then the count's own shorter forms
/// (`12 of 18`, then `12/18`, for `12 of 18 files`) when it has them.
fn count_forms(
    count: String,
    shorter: Vec<String>,
    added: usize,
    removed: usize,
    style: Style,
    p: &Palette,
) -> Vec<Vec<(String, Style)>> {
    let count = (count, style.fg(p.overlay1));
    let added = (format!(" +{added}"), style.fg(p.green));
    let removed = (format!(" -{removed}"), style.fg(p.red));
    let mut forms = vec![
        vec![count.clone(), added.clone(), removed],
        vec![count.clone(), added],
        vec![count],
    ];
    forms.extend(
        shorter
            .into_iter()
            .map(|short| vec![(short, style.fg(p.overlay1))]),
    );
    forms
}

/// Draws the first of `forms` that fits whole between `x` and `right`, and none when none
/// does: a count is shown whole or not at all, never cut mid-number.
fn put_whole(b: &mut Buffer, x: u16, y: u16, right: u16, forms: &[Vec<(String, Style)>]) {
    let room = right.saturating_sub(x) as usize;
    let fits = |form: &&Vec<(String, Style)>| {
        form.iter()
            .map(|(text, _)| display_width(text) as usize)
            .sum::<usize>()
            <= room
    };
    if let Some(form) = forms.iter().find(fits) {
        form.iter().fold(x, |x, (text, style)| {
            put_segment(b, x, y, right, text, *style)
        });
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

fn status_color(status: char, p: &Palette) -> ratatui::style::Color {
    match status {
        'A' => p.green,
        'D' => p.red,
        'M' | 'T' => p.yellow,
        'R' | 'C' => p.blue,
        _ => p.overlay1,
    }
}

fn counts(file: &ChangedFile) -> Option<(String, String)> {
    Some((format!("+{}", file.added?), format!("-{}", file.removed?)))
}

/// A file's row: its status letter, its path cut from the start so the name shows, and its
/// `+added -removed` at the right edge (or what it is, when it has no lines); under a filter,
/// its hits there instead (`name` when only its path holds the query).
fn render_file_row(
    b: &mut Buffer,
    rect: Rect,
    file: &ChangedFile,
    hit: Option<ChangesHit>,
    style: Style,
    p: &Palette,
) {
    let y = rect.y;
    let width = rect.width as usize;
    b.set_style(rect, style);
    let (plus, minus) = match (hit, file.special) {
        (Some(ChangesHit::Lines(count)), _) => (
            format!("{count} hit{}", if count == 1 { "" } else { "s" }),
            String::new(),
        ),
        (Some(ChangesHit::Name), _) => ("name".to_owned(), String::new()),
        (None, Some(special)) => (special.short().to_owned(), String::new()),
        (None, None) => counts(file).unwrap_or_else(|| ("bin".to_owned(), String::new())),
    };
    // The counts end a column short of the right edge, and a column parts them from the path.
    let counts_width = plus.len() + minus.len() + usize::from(!minus.is_empty()) + 1;
    let path_width = width.saturating_sub(5 + counts_width + 1);
    let x = put_segment(
        b,
        rect.x,
        y,
        rect.right(),
        &format!("   {} ", file.status),
        style
            .fg(status_color(file.status, p))
            .add_modifier(Modifier::BOLD),
    );
    put_segment(
        b,
        x,
        y,
        rect.right(),
        &fit_start(&file.path, path_width),
        style.fg(p.text),
    );
    let counts_x = rect.right().saturating_sub(counts_width as u16);
    if matches!(hit, Some(ChangesHit::Lines(_))) {
        put_segment(b, counts_x, y, rect.right(), &plus, style.fg(p.accent));
    } else if minus.is_empty() {
        put_segment(b, counts_x, y, rect.right(), &plus, style.fg(p.overlay0));
    } else {
        let x = put_segment(b, counts_x, y, rect.right(), &plus, style.fg(p.green));
        put_segment(b, x + 1, y, rect.right(), &minus, style.fg(p.red));
    }
}

fn column_title(b: &mut Buffer, area: Rect, title: &str, focused: bool, base: Style, p: &Palette) {
    let style = if focused {
        base.fg(p.accent).add_modifier(Modifier::BOLD)
    } else {
        base.fg(p.overlay1).add_modifier(Modifier::BOLD)
    };
    b.set_style(
        Rect::new(area.x, area.y, area.width, 1),
        base.bg(p.surface0),
    );
    put_text(
        b,
        area.x,
        area.y,
        area.width,
        &fit_end(&format!(" {title}"), area.width as usize),
        style.bg(p.surface0),
    );
}

/// Draws the selected file's diff; returns the rows its lines get, how far they scroll, the
/// row it was drawn from, and whether it went to the line asked for (`diff_target`).
fn render_diff(
    b: &mut Buffer,
    area: Rect,
    o: &ClientChangesPanel,
    focused: bool,
    base: Style,
    p: &Palette,
) -> (usize, usize, usize, bool) {
    let file = o.selected().and_then(|(_, file)| file);
    let title = match o.selected() {
        Some((set, Some(file))) => {
            let name = match file.old_path.as_deref() {
                Some(old) => format!("{old} → {}", file.path),
                None => file.path.clone(),
            };
            let uncommitted = if file.uncommitted {
                " · uncommitted"
            } else {
                ""
            };
            format!("{} {name}{uncommitted} · {}", file.status, set.label)
        }
        _ => "diff".to_owned(),
    };
    column_title(b, area, &title, focused, base, p);
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    let height = body.height as usize;
    let message = |b: &mut Buffer, text: &str, color| {
        put_text(
            b,
            body.x,
            body.y,
            body.width,
            &format!(" {text}"),
            base.fg(color),
        );
    };
    let hidden = o.filtering() && !o.shown(o.selected_set, o.selected_file);
    let Some(file) = file.filter(|_| !hidden) else {
        let text = if hidden {
            "no file matches the search"
        } else {
            "no file selected"
        };
        message(b, text, p.overlay0);
        return (height, 0, 0, false);
    };
    let Some(diff) = o.selected_diff() else {
        message(b, "reading diff…", p.overlay0);
        return (height, 0, 0, false);
    };
    if let Some(error) = diff.error.as_deref() {
        message(b, &format!("cannot read the diff: {error}"), p.red);
        return (height, 0, 0, false);
    }
    if diff.binary {
        message(b, "binary, not shown", p.overlay1);
        return (height, 0, 0, false);
    }
    if let Some(note) = diff.note.as_deref() {
        message(b, note, p.overlay1);
        return (height, 0, 0, false);
    }
    if diff.lines.is_empty() {
        let text = if file.old_path.is_some() {
            "renamed, content unchanged"
        } else {
            "no content change (mode or type only)"
        };
        message(b, text, p.overlay1);
        return (height, 0, 0, false);
    }
    let width = body.width as usize;
    let key = o
        .selected()
        .map(|(set, _)| diff_key(set, file))
        .unwrap_or_default();
    let mut cached = o.diff_layout.borrow_mut();
    let mut scroll = o.diff_scroll;
    let layout = match cached.take() {
        Some(layout) if layout.fits(&key, diff, width) => cached.insert(layout),
        old => {
            let layout = DiffLayout::new(key, diff, width);
            // The same diff laid out at a new width: the text that was at the top stays there.
            if let Some(old) = old.filter(|old| old.key == layout.key && old.lines == layout.lines)
            {
                scroll = old.same_place(scroll, &layout);
            }
            cached.insert(layout)
        }
    };
    // A match asked for goes two rows below the top, so the lines before it show.
    let target = o.diff_target.filter(|&line| line < layout.lines);
    if let Some(line) = target {
        scroll = layout.starts[line].saturating_sub(2);
    }
    let total = layout.total() + usize::from(diff.truncated);
    let max_scroll = total.saturating_sub(height);
    let scroll = scroll.min(max_scroll);
    let marks = o.search.needle.as_ref().map(|needle| {
        let current = o
            .search
            .current
            .filter(|&(set, file, _)| (set, file) == (o.selected_set, o.selected_file))
            .map(|(_, _, line)| line);
        (needle, current)
    });
    render_diff_lines(b, body, diff, layout, scroll, marks, base, p);
    (height, max_scroll, scroll, target.is_some())
}

/// How a diff's lines fold into rows at one width: a line wider than the column wraps onto
/// rows below it, whose number gutter is left blank. Built once per diff and width and kept in
/// the overlay, so a frame wraps only the rows it draws, from where each row starts.
#[derive(Debug)]
pub(crate) struct DiffLayout {
    /// The diff it was built for (set key, path, uncommitted), its line count and the width.
    key: (String, String, bool),
    lines: usize,
    width: usize,
    /// The digits of the widest line number.
    digits: usize,
    /// Columns a hunk header's text gets, after its leading space.
    hunk_width: usize,
    /// Columns a line's text gets, after the gutter and its marker.
    text_width: usize,
    /// The first row of each line, then the diff's row count.
    starts: Vec<usize>,
    /// Each row's start in its line's text, a byte offset. Wrapping starts afresh at a row's
    /// start, so a frame deep inside one long line wraps from its first row in view.
    row_starts: Vec<usize>,
}

impl DiffLayout {
    fn new(key: (String, String, bool), diff: &FileDiff, width: usize) -> Self {
        let widest = diff
            .lines
            .iter()
            .flat_map(|line| [line.old, line.new])
            .flatten()
            .max()
            .unwrap_or(0);
        let digits = widest.to_string().len().max(2);
        let mut layout = Self {
            key,
            lines: diff.lines.len(),
            width,
            digits,
            hunk_width: width.saturating_sub(1).max(1),
            text_width: width.saturating_sub(digits * 2 + 3).max(1),
            starts: Vec::with_capacity(diff.lines.len() + 1),
            row_starts: Vec::with_capacity(diff.lines.len()),
        };
        for line in &diff.lines {
            layout.starts.push(layout.row_starts.len());
            let width = layout.width_of(line);
            wrap_ranges(&line.text, width, |_, _, at| {
                layout.row_starts.push(at);
                true
            });
        }
        layout.starts.push(layout.row_starts.len());
        layout
    }

    /// Whether this layout is the one for `diff`, under `key`, at `width`.
    fn fits(&self, key: &(String, String, bool), diff: &FileDiff, width: usize) -> bool {
        self.key == *key && self.lines == diff.lines.len() && self.width == width
    }

    fn width_of(&self, line: &DiffLine) -> usize {
        if line.kind == DiffLineKind::Hunk {
            self.hunk_width
        } else {
            self.text_width
        }
    }

    /// Rows all the lines take.
    fn total(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    /// The line row `row` falls in, and how many of that line's rows lie above it.
    fn line_at(&self, row: usize) -> (usize, usize) {
        let line = self
            .starts
            .partition_point(|&start| start <= row)
            .saturating_sub(1);
        (line, row - self.starts.get(line).copied().unwrap_or(0))
    }

    /// Where row `row` starts in its line's text.
    fn row_start(&self, row: usize) -> usize {
        self.row_starts.get(row).copied().unwrap_or(0)
    }

    /// The row of `other`, the same diff at another width, that holds the text row `row` of
    /// this layout starts with: the same line, at the same place in it.
    fn same_place(&self, row: usize, other: &DiffLayout) -> usize {
        let row = row.min(self.total().saturating_sub(1));
        let (line, _) = self.line_at(row);
        let at = self.row_start(row);
        let (Some(&first), Some(&end)) = (other.starts.get(line), other.starts.get(line + 1))
        else {
            return 0;
        };
        let within = other.row_starts[first..end].partition_point(|&start| start <= at);
        first + within.saturating_sub(1)
    }
}

/// What the search marks in the preview: the needle, and the line `n` or `N` last went to.
type SearchMarks<'a> = Option<(&'a Needle, Option<usize>)>;

/// Draws the diff's rows from row `scroll` on: each line's first row with its numbers and
/// marker, its wrapped rows below with the gutter blank, all in the line's colour. Only the
/// rows in view are wrapped: the first line from the row at the top. Under a filter, each match
/// in an added or removed line is drawn on the accent colour, those of the line last gone to on
/// yellow, cell by cell as the row's graphemes are drawn, so a wide one is marked whole.
#[allow(clippy::too_many_arguments)]
fn render_diff_lines(
    b: &mut Buffer,
    body: Rect,
    diff: &FileDiff,
    layout: &DiffLayout,
    scroll: usize,
    marks: SearchMarks<'_>,
    base: Style,
    p: &Palette,
) {
    let digits = layout.digits;
    let height = body.height as usize;
    let number =
        |n: Option<usize>| n.map_or_else(|| " ".repeat(digits), |n| format!("{n:>digits$}"));
    let blank_gutter = " ".repeat(digits * 2 + 2);
    let (first, mut skip) = layout.line_at(scroll);
    let mut row = 0;
    for (index, line) in diff.lines.iter().enumerate().skip(first) {
        if row >= height {
            break;
        }
        let offset = if skip > 0 {
            layout.row_start(scroll)
        } else {
            0
        };
        let text = line.text.get(offset..).unwrap_or_default();
        let rows = wrap_pieces(text, layout.width_of(line), height - row);
        let changed = matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed);
        let found = marks
            .filter(|_| changed)
            .map(|(needle, current)| {
                let mark = if current == Some(index) {
                    p.yellow
                } else {
                    p.accent
                };
                (needle.ranges(&line.text), mark)
            })
            .filter(|(ranges, _)| !ranges.is_empty());
        let (marker, style) = match line.kind {
            DiffLineKind::Hunk => ("", base.fg(p.blue).bg(p.surface0)),
            DiffLineKind::Context => (" ", base.fg(p.text)),
            DiffLineKind::Added => ("+", base.fg(p.green)),
            DiffLineKind::Removed => ("-", base.fg(p.red)),
            DiffLineKind::Note => ("", base.fg(p.overlay0).add_modifier(Modifier::ITALIC)),
        };
        for (part, pieces) in rows.iter().enumerate() {
            let text: String = pieces.iter().map(|piece| piece.text).collect();
            let part = skip + part;
            if row >= height {
                break;
            }
            let y = body.y + row as u16;
            row += 1;
            let rect = Rect::new(body.x, y, body.width, 1);
            if line.kind == DiffLineKind::Hunk {
                b.set_style(rect, style);
                put_text(b, rect.x, y, rect.width, &format!(" {text}"), style);
                continue;
            }
            let (gutter, marker) = if part == 0 {
                (
                    format!("{} {} ", number(line.old), number(line.new)),
                    marker,
                )
            } else {
                (
                    blank_gutter.clone(),
                    if marker.is_empty() { "" } else { " " },
                )
            };
            let x = put_segment(b, rect.x, y, rect.right(), &gutter, base.fg(p.overlay0));
            // Clipped as ratatui draws it, grapheme by grapheme, the rule the wrap measured the
            // row by: a whole-string width can be narrower (an Arabic lam-alef pair is one
            // column as a string, two as drawn) and would cut the row's end.
            put_text(
                b,
                x,
                y,
                rect.right().saturating_sub(x),
                &format!("{marker}{text}"),
                style,
            );
            if let Some((ranges, mark)) = found.as_ref() {
                let mark = style.bg(*mark).fg(contrast(p));
                let mut at = x + display_width(marker);
                for piece in pieces {
                    let byte = offset + piece.at;
                    if ranges.iter().any(|range| range.contains(&byte)) {
                        for cell in at..(at + piece.width as u16).min(rect.right()) {
                            b[(cell, y)].set_style(mark);
                        }
                    }
                    at += piece.width as u16;
                }
            }
        }
        skip = 0;
    }
    if diff.truncated && row < height {
        put_text(
            b,
            body.x,
            body.y + row as u16,
            body.width,
            &format!(" … diff cut at {} lines", diff.lines.len()),
            base.fg(p.yellow),
        );
    }
}

/// The first `limit` rows of a diff line made safe to draw (`pieces`) and wrapped to `width`
/// columns as `wrap_ranges` cuts it; an empty line is one empty row.
#[cfg(test)]
fn wrap_rows(text: &str, width: usize, limit: usize) -> Vec<String> {
    wrap_pieces(text, width, limit)
        .into_iter()
        .map(|row| row.iter().map(|piece| piece.text).collect())
        .collect()
}

/// The first `limit` rows of a diff line as `wrap_rows` gives them, each as its pieces, so
/// what is drawn can be traced back to the bytes of the line.
fn wrap_pieces(text: &str, width: usize, limit: usize) -> Vec<Vec<Piece<'_>>> {
    let mut ranges = Vec::new();
    wrap_ranges(text, width, |start, end, _| {
        ranges.push(start..end);
        ranges.len() < limit
    });
    let end = ranges.last().map_or(0, |range| range.end);
    let pieces: Vec<Piece<'_>> = pieces(text).take(end).collect();
    ranges
        .into_iter()
        .map(|range| pieces[range].to_vec())
        .collect()
}

/// Cuts a diff line into rows of at most `width` columns, as a pull request page soft-wraps
/// it: at a space, the word after it carried whole onto the next row, or between graphemes
/// when a word is wider than the column, a grapheme (a wide character, an emoji with its
/// modifiers or joined parts) never split across two. The space a row breaks at is dropped,
/// so no row after the first starts with a space; a line that starts with a space keeps it as
/// its first row when the word after it is carried. Calls `row` with each row's piece range
/// (into `pieces`) and the byte its first piece starts at, in order, until it returns false.
/// Wrapping from a row's byte gives the rows from that one on.
fn wrap_ranges(text: &str, width: usize, mut row: impl FnMut(usize, usize, usize) -> bool) {
    // The current row starts at piece `start`, byte `start_at`, and has `used` columns.
    let mut start = 0;
    let mut start_at = 0;
    let mut used = 0;
    // The row's last space: its piece, its byte and the columns after it.
    let mut space: Option<(usize, usize, usize)> = None;
    // A row just broke at a space: the spaces that follow are dropped until a word.
    let mut dropping = false;
    let mut end = 0;
    for (index, piece) in pieces(text).enumerate() {
        end = index + 1;
        let w = piece.width;
        let is_space = piece.text == " ";
        if dropping {
            if is_space {
                continue;
            }
            dropping = false;
            start = index;
            start_at = piece.at;
        }
        if used + w > width && used > 0 {
            if is_space {
                if !row(start, index, start_at) {
                    return;
                }
                dropping = true;
                used = 0;
                space = None;
                continue;
            }
            match space {
                Some((at, byte, after)) if after + w <= width => {
                    // A space can begin only the line's first row: kept, so it is not empty.
                    let cut = if at == start { at + 1 } else { at };
                    if !row(start, cut, start_at) {
                        return;
                    }
                    // A space, or a tab drawn as spaces, is one byte.
                    start = at + 1;
                    start_at = byte + 1;
                    used = after;
                }
                _ => {
                    if !row(start, index, start_at) {
                        return;
                    }
                    start = index;
                    start_at = piece.at;
                    used = 0;
                }
            }
            space = None;
        }
        if is_space {
            space = Some((index, piece.at, 0));
        } else if let Some((_, _, after)) = space.as_mut() {
            *after += w;
        }
        used += w;
    }
    if !dropping {
        row(start, end, start_at);
    }
}

/// One piece of a diff line as it is drawn: a grapheme, measured as ratatui draws it, or one of
/// the four spaces a tab is drawn as. `at` is the byte it starts at.
#[derive(Clone, Copy)]
struct Piece<'a> {
    at: usize,
    text: &'a str,
    width: usize,
}

/// A diff line made safe to draw, in pieces: tabs as four spaces, control characters dropped.
fn pieces(text: &str) -> impl Iterator<Item = Piece<'_>> {
    use unicode_segmentation::UnicodeSegmentation;
    // An ASCII byte followed by another is a grapheme on its own (but `\r` before `\n`), so a
    // long minified line is laid out without segmenting it. Anything else is segmented from
    // where it starts, a grapheme boundary.
    let mut at = 0;
    let graphemes = std::iter::from_fn(move || {
        let rest = text.get(at..).filter(|rest| !rest.is_empty())?;
        let bytes = rest.as_bytes();
        let len =
            if bytes[0].is_ascii() && bytes[0] != b'\r' && bytes.get(1).is_none_or(u8::is_ascii) {
                1
            } else {
                rest.graphemes(true).next().map_or(rest.len(), str::len)
            };
        let grapheme = (at, &rest[..len]);
        at += len;
        Some(grapheme)
    });
    graphemes.flat_map(|(at, grapheme)| {
        let (repeat, text, width) = match grapheme {
            "\t" => (4, " ", 1),
            g if g.len() == 1 && !g.as_bytes()[0].is_ascii_control() => (1, g, 1),
            g if g.contains(char::is_control) => (0, g, 0),
            g => (1, g, UnicodeWidthStr::width(g)),
        };
        std::iter::repeat_n(Piece { at, text, width }, repeat)
    })
}

/// `text` cut to `width` columns, an ellipsis at its end when cut.
fn fit_end(text: &str, width: usize) -> String {
    if UnicodeWidthStr::width(text) <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for character in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        out.push(character);
    }
    if width > 0 {
        out.push('…');
    }
    out
}

/// `text` cut to `width` columns from its start, so a path keeps its file name.
fn fit_start(text: &str, width: usize) -> String {
    if UnicodeWidthStr::width(text) <= width {
        return text.to_owned();
    }
    let mut kept = Vec::new();
    let mut used = 0;
    for character in text.chars().rev() {
        let w = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        kept.push(character);
    }
    let mut out = String::from(if width > 0 { "…" } else { "" });
    out.extend(kept.into_iter().rev());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_and_the_panel_keep_nothing_of_the_panes_under_them() {
        use crate::client::changes::{ChangeSet, ChangeSource, ChangedFile};
        let p = Palette::catppuccin();
        let area = Rect::new(0, 0, 80, 12);
        let mut b = Buffer::empty(area);
        // Panes drawn bold, italic and underlined everywhere, as a shell prompt may be.
        let loud = Style::default()
            .fg(p.red)
            .add_modifier(Modifier::BOLD | Modifier::ITALIC | Modifier::UNDERLINED);
        for y in 0..area.height {
            put_text(&mut b, 0, y, area.width, &"X".repeat(80), loud);
        }
        let mut panel = ClientChangesPanel {
            focus: ChangesFocus::List,
            sets: vec![ChangeSet {
                key: "folder:/r".into(),
                group: None,
                label: "r: uncommitted".into(),
                state: None,
                source: ChangeSource::Worktree {
                    root: "/r".into(),
                    head: "HEAD".into(),
                },
                copy: None,
                stamp: 0,
                failed: None,
                files: vec![ChangedFile {
                    path: "a.rs".into(),
                    old_path: None,
                    status: 'M',
                    added: Some(1),
                    removed: Some(0),
                    untracked: false,
                    uncommitted: false,
                    special: None,
                }],
                more_files: 0,
            }],
            ..ClientChangesPanel::default()
        };
        panel.diffs.insert(
            ("folder:/r".into(), "a.rs".into(), false),
            FileDiff {
                lines: vec![DiffLine {
                    kind: DiffLineKind::Context,
                    old: Some(1),
                    new: Some(1),
                    text: "plain".into(),
                }],
                ..FileDiff::default()
            },
        );
        let preview = Rect::new(0, 0, 50, 12);
        render_changes_panel(
            &mut b,
            Rect::new(50, 0, 30, 12),
            Some(preview),
            &panel,
            None,
            &p,
        );
        for y in 0..area.height {
            for x in 0..area.width {
                let cell = &b[(x, y)];
                assert_ne!(cell.symbol(), "X", "a pane's text at {x},{y}");
                assert!(
                    !cell
                        .modifier
                        .intersects(Modifier::ITALIC | Modifier::UNDERLINED),
                    "a pane's style at {x},{y}"
                );
            }
        }
        // The diff's text row is plain: neither bold nor in the pane's colour.
        let row: String = (0..50).map(|x| b[(x, 1)].symbol().to_owned()).collect();
        assert!(row.contains("plain"), "{row:?}");
        assert!((0..50).all(|x| !b[(x, 1)].modifier.contains(Modifier::BOLD)));
    }

    #[test]
    fn an_old_read_says_its_age_under_the_header_and_dims_its_list() {
        use crate::client::changes::{ChangeSet, ChangeSource, ChangedFile};
        let p = Palette::catppuccin();
        let draw = |age: Option<&str>, width: u16| {
            let panel = ClientChangesPanel {
                age: age.map(str::to_owned),
                old: age.is_some(),
                sets: vec![ChangeSet {
                    key: "folder:/r".into(),
                    group: None,
                    label: "reeve: uncommitted".into(),
                    state: None,
                    source: ChangeSource::Worktree {
                        root: "/r".into(),
                        head: "HEAD".into(),
                    },
                    copy: None,
                    files: vec![ChangedFile {
                        path: ".claude/settings.json".into(),
                        old_path: None,
                        status: 'M',
                        added: Some(1),
                        removed: Some(1),
                        untracked: false,
                        uncommitted: false,
                        special: None,
                    }],
                    more_files: 0,
                    stamp: 0,
                    failed: None,
                }],
                ..ClientChangesPanel::default()
            };
            let area = Rect::new(0, 0, width, 10);
            let mut b = Buffer::empty(area);
            render_changes_panel(&mut b, area, None, &panel, None, &p);
            let rows: Vec<String> = (0..10)
                .map(|y| (0..width).map(|x| b[(x, y)].symbol().to_owned()).collect())
                .collect();
            let file_row = rows
                .iter()
                .position(|row| row.contains("ettings.json"))
                .unwrap_or_else(|| panic!("the file listed: {rows:#?}"));
            let dim = (1..width).all(|x| b[(x, file_row as u16)].modifier.contains(Modifier::DIM));
            (rows, dim)
        };
        let (rows, dim) = draw(None, 40);
        assert!(!rows.iter().any(|row| row.contains(" ago")), "{rows:?}");
        assert!(!dim, "a fresh read is not dimmed");
        let (rows, dim) = draw(Some("1h 20m"), 40);
        assert!(
            rows[2].contains("read 1h 20m ago, r to refresh"),
            "{rows:?}"
        );
        assert!(dim, "an old read is dimmed");
        // Narrow, the age keeps what it means.
        let (rows, _) = draw(Some("1h 20m"), 26);
        assert!(rows[2].contains("read 1h 20m ago"), "{rows:?}");
    }

    #[test]
    fn a_set_git_could_not_read_is_dimmed_and_said_stale_and_one_never_read_says_why() {
        use crate::client::changes::{ChangeSet, ChangeSource, ChangedFile};
        let p = Palette::catppuccin();
        let set = |key: &str, label: &str, path: &str, failed: Option<&str>| ChangeSet {
            key: key.into(),
            group: None,
            label: label.into(),
            state: None,
            source: ChangeSource::Worktree {
                root: "/r".into(),
                head: "HEAD".into(),
            },
            copy: None,
            files: (!path.is_empty())
                .then(|| ChangedFile {
                    path: path.into(),
                    old_path: None,
                    status: 'M',
                    added: Some(1),
                    removed: Some(1),
                    untracked: false,
                    uncommitted: false,
                    special: None,
                })
                .into_iter()
                .collect(),
            more_files: 0,
            stamp: 0,
            failed: failed.map(str::to_owned),
        };
        // Git puts the path first: the row keeps the cause, which a cut at the width would lose.
        let why = "fatal: /home/liege/very/long/path/.git/index: index file open failed: \
                   Permission denied";
        let panel = ClientChangesPanel {
            error: Some("stale: wt: Permission denied".into()),
            note: Some("the listing names no errand's work: folders only".into()),
            age: Some("1h 20m".into()),
            sets: vec![
                set("folder:/wt", "wt: uncommitted", "notes.txt", Some(why)),
                set("folder:/ok", "ok: uncommitted", "fresh.txt", None),
                set("folder:/new", "new: uncommitted", "", Some(why)),
            ],
            ..ClientChangesPanel::default()
        };
        let (width, height) = (40, 16);
        let area = Rect::new(0, 0, width, height);
        let mut b = Buffer::empty(area);
        render_changes_panel(&mut b, area, None, &panel, None, &p);
        let rows: Vec<String> = (0..height)
            .map(|y| (0..width).map(|x| b[(x, y)].symbol().to_owned()).collect())
            .collect();
        let row = |text: &str| {
            rows.iter()
                .position(|row| row.contains(text))
                .unwrap_or_else(|| panic!("{text}: {rows:#?}"))
        };
        let dim =
            |y: usize| (1..width - 1).all(|x| b[(x, y as u16)].modifier.contains(Modifier::DIM));
        assert!(
            rows[1].contains("stale: wt: Permission denied"),
            "{rows:#?}"
        );
        // The listing's note is not hidden by the stale word: it has a row of its own.
        assert!(rows[2].contains("the listing names no errand"), "{rows:#?}");
        // The hint stays beside a set that cannot be read: what kept it from being read may
        // be gone by now.
        assert!(
            rows[3].contains("read 1h 20m ago, r to refresh"),
            "{rows:#?}"
        );
        assert!(rows[row("wt: uncommitted")].contains("· stale"));
        assert!(dim(row("wt: uncommitted")) && dim(row("notes.txt")));
        assert!(!dim(row("ok: uncommitted")) && !dim(row("fresh.txt")));
        assert!(!rows[row("ok: uncommitted")].contains("stale"));
        // Never read: why, in place of a count that would read as nothing changed.
        let why = row("cannot read: Permission denied");
        assert_eq!(why, row("new: uncommitted") + 1);
        assert!(!rows[why].contains("0 files"));
    }

    fn file_row(path: &str, width: u16, hit: Option<ChangesHit>) -> String {
        let file = ChangedFile {
            path: path.into(),
            old_path: None,
            status: 'M',
            added: Some(1),
            removed: Some(0),
            untracked: false,
            uncommitted: false,
            special: None,
        };
        let rect = Rect::new(0, 0, width, 1);
        let mut b = Buffer::empty(rect);
        let p = Palette::catppuccin();
        render_file_row(&mut b, rect, &file, hit, Style::default(), &p);
        (0..width).map(|x| b[(x, 0)].symbol().to_owned()).collect()
    }

    #[test]
    fn a_column_parts_a_path_that_fills_its_width_from_the_counts() {
        // A path just as wide as the row leaves it, then one a cut shortens.
        assert_eq!(
            file_row("z_small0.txt", 24, None),
            "   M z_small0.txt +1 -0 "
        );
        assert_eq!(
            file_row("z_small0.txt", 24, Some(ChangesHit::Lines(1))),
            "   M z_small0.txt 1 hit "
        );
        assert_eq!(
            file_row("z_small0.txt", 23, Some(ChangesHit::Name)),
            "   M z_small0.txt name "
        );
        assert_eq!(
            file_row("src/deep/name.txt", 20, None),
            "   M …ame.txt +1 -0 "
        );
        assert_eq!(
            file_row("src/deep/name.txt", 20, Some(ChangesHit::Lines(2))),
            "   M …me.txt 2 hits "
        );
    }

    /// The numbers in a drawn row, each run of digits whole.
    fn numbers(row: &str) -> Vec<String> {
        row.split(|c: char| !c.is_ascii_digit())
            .filter(|run| !run.is_empty())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_header_and_a_set_s_line_never_cut_a_number() {
        use crate::client::changes::{ChangeSet, ChangeSource, ChangedFile};
        use crate::client::shell::config::CHANGES_MIN_WIDTH;
        // 18 files, +250012 -22; the 12 named `needle` hold +100012 -16.
        let file = |path: String, added: usize, removed: usize| ChangedFile {
            path,
            old_path: None,
            status: 'M',
            added: Some(added),
            removed: Some(removed),
            untracked: false,
            uncommitted: false,
            special: None,
        };
        let mut files: Vec<ChangedFile> = (0..12)
            .map(|i| {
                let (added, removed) = if i == 0 { (100_001, 5) } else { (1, 1) };
                file(format!("needle{i}.txt"), added, removed)
            })
            .collect();
        files.extend((0..6).map(|i| file(format!("other{i}.txt"), 25_000, 1)));
        let mut panel = ClientChangesPanel {
            focus: ChangesFocus::List,
            sets: vec![ChangeSet {
                key: "folder:/r".into(),
                group: None,
                label: "r: uncommitted".into(),
                state: None,
                source: ChangeSource::Worktree {
                    root: "/r".into(),
                    head: "HEAD".into(),
                },
                copy: None,
                files,
                more_files: 0,
                stamp: 0,
                failed: None,
            }],
            ..ClientChangesPanel::default()
        };
        let p = Palette::catppuccin();
        let draw = |panel: &ClientChangesPanel, width: u16| {
            let area = Rect::new(0, 0, width, 12);
            let mut b = Buffer::empty(area);
            render_changes_panel(&mut b, area, None, panel, None, &p);
            let row = |y: u16| -> String { (0..width).map(|x| b[(x, y)].symbol()).collect() };
            // The header, and the set's line: the row under its label.
            let label = (2..11)
                .find(|&y| row(y).contains("r: uncommitted"))
                .unwrap_or_else(|| panic!("{width}: no set label drawn"));
            (row(0), row(label + 1))
        };
        // From the narrowest panel drawn (a 70 or 90 column hall) to one wide enough for all.
        // `counted` are the numbers the set's line keeps at every width.
        let check =
            |panel: &ClientChangesPanel, header_ok: &[&str], set_ok: &[&str], counted: &[&str]| {
                for width in CHANGES_MIN_WIDTH..=60 {
                    let (header, set) = draw(panel, width);
                    for n in numbers(&header) {
                        assert!(header_ok.contains(&n.as_str()), "{width}: {header:?}");
                    }
                    let drawn = numbers(&set);
                    for n in &drawn {
                        assert!(set_ok.contains(&n.as_str()), "{width}: {set:?}");
                    }
                    for n in counted {
                        assert!(drawn.iter().any(|d| d == n), "{width}: {set:?}");
                    }
                }
                let (header, set) = draw(panel, 60);
                assert_eq!(numbers(&header), header_ok, "{header:?}");
                assert_eq!(numbers(&set), set_ok, "{set:?}");
            };
        // No state, then the states the line draws before its count, `needs-decision` the
        // longest.
        for state in [
            None,
            Some("working"),
            Some("blocked"),
            Some("needs-decision"),
        ] {
            panel.sets[0].state = state.map(str::to_owned);
            panel.search.query.clear();
            panel.refresh_hits();
            assert!(!panel.filtering());
            check(
                &panel,
                &["18", "250012", "22"],
                &["18", "250012", "22"],
                &["18"],
            );
            let (_, set) = draw(&panel, CHANGES_MIN_WIDTH);
            assert!(set.contains(" 18"), "{state:?}: {set:?}");
            panel.search.query = "needle".into();
            panel.refresh_hits();
            assert!(panel.filtering());
            check(
                &panel,
                &["12"],
                &["12", "18", "100012", "16"],
                &["12", "18"],
            );
            // At the narrowest, each line still says how many files it counts.
            let (header, set) = draw(&panel, CHANGES_MIN_WIDTH);
            assert!(header.contains(" 12 match"), "{state:?}: {header:?}");
            assert!(
                set.contains("12 of 18") || set.contains("12/18"),
                "{state:?}: {set:?}"
            );
        }
    }

    fn wrapped(text: &str, width: usize) -> Vec<String> {
        wrap_rows(text, width, usize::MAX)
    }

    #[test]
    fn a_line_wraps_at_spaces_and_drops_the_space_it_breaks_at() {
        assert_eq!(
            wrapped("word9 word10 word11 word20", 10),
            vec!["word9", "word10", "word11", "word20"]
        );
        assert_eq!(wrapped("aa bb cc dd", 5), vec!["aa bb", "cc dd"]);
        // A run of spaces at the break is dropped whole: the next row starts at the word.
        assert_eq!(wrapped("aaaa     bbbb", 5), vec!["aaaa ", "bbbb"]);
        // Spaces past the end of a full row make no empty row.
        assert_eq!(wrapped("abcde   ", 5), vec!["abcde"]);
        // A tab is four spaces, a place to break like any other.
        assert_eq!(wrapped("abc\tdef", 5), vec!["abc  ", "def"]);
    }

    #[test]
    fn a_word_wider_than_the_column_breaks_at_the_character() {
        assert_eq!(
            wrapped("go abcdefghijkl end", 5),
            vec!["go", "abcde", "fghij", "kl", "end"]
        );
        // A wide character is never split across two rows.
        assert_eq!(wrapped("漢字漢字", 5), vec!["漢字", "漢字"]);
        assert_eq!(wrapped("", 5), vec![""]);
    }

    #[test]
    fn rows_start_after_any_indent_and_the_count_matches_what_is_drawn() {
        let line = DiffLine {
            kind: DiffLineKind::Added,
            old: None,
            new: Some(1),
            text: "    let value = compute(first_argument, second_argument);".into(),
        };
        let diff = FileDiff {
            lines: vec![line.clone(), line],
            ..FileDiff::default()
        };
        let key = ("errand:a".to_owned(), "a.rs".to_owned(), false);
        let layout = DiffLayout::new(key.clone(), &diff, 30);
        let rows = wrapped(&diff.lines[0].text, layout.text_width);
        assert_eq!(
            rows,
            vec![
                "    let value =",
                "compute(first_argument,",
                "second_argument);"
            ]
        );
        assert_eq!(layout.total(), 6);
        assert_eq!(layout.line_at(0), (0, 0));
        assert_eq!(layout.line_at(4), (1, 1));
        assert_eq!(layout.text_width, 23);
        assert!(layout.fits(&key, &diff, 30));
        assert!(!layout.fits(&key, &diff, 31), "a resize lays out again");
        // Only the rows asked for are built.
        assert_eq!(
            wrap_rows(&diff.lines[0].text, layout.text_width, 2).len(),
            2
        );
    }

    #[test]
    fn a_line_that_starts_with_one_space_breaks_there_before_splitting_a_word() {
        assert_eq!(wrapped(" b漢bax", 6), vec![" ", "b漢bax"]);
        assert_eq!(wrapped("  b漢bax", 6), vec![" ", "b漢bax"]);
        assert_eq!(wrapped(" ab", 6), vec![" ab"]);
    }

    /// The columns ratatui gives a row as it draws it: each grapheme's width.
    fn drawn_width(row: &str) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        row.graphemes(true).map(UnicodeWidthStr::width).sum()
    }

    #[test]
    fn emoji_are_measured_as_drawn_and_never_split() {
        let heart = "\u{2764}\u{fe0f}";
        let line = format!("hearts {} end", heart.repeat(8));
        assert_eq!(
            wrapped(&line, 10),
            vec![
                "hearts".to_owned(),
                heart.repeat(5),
                format!("{} end", heart.repeat(3))
            ]
        );
        let keycaps: String = ('1'..='5')
            .map(|n| format!("{n}\u{fe0f}\u{20e3}"))
            .collect();
        assert_eq!(
            wrapped(&format!("{keycaps} x"), 5),
            vec![
                "1\u{fe0f}\u{20e3}2\u{fe0f}\u{20e3}",
                "3\u{fe0f}\u{20e3}4\u{fe0f}\u{20e3}",
                "5\u{fe0f}\u{20e3} x"
            ]
        );
        let thumb = "\u{1f44d}\u{1f3fd}";
        assert_eq!(
            wrapped(&thumb.repeat(3), 4),
            vec![thumb.repeat(2), thumb.to_owned()]
        );
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(
            wrapped(&family.repeat(2), 3),
            vec![family.to_owned(), family.to_owned()]
        );
        assert_eq!(wrapped(&family.repeat(2), 4), vec![family.repeat(2)]);
        // Every row fits as drawn, and the rows give the line back.
        for (text, width) in [
            (line.as_str(), 10),
            (&format!("{keycaps} x"), 5),
            (&format!("a{thumb}{family}b {heart}{heart} 漢"), 3),
        ] {
            let rows = wrapped(text, width);
            assert!(rows.iter().all(|row| drawn_width(row) <= width), "{rows:?}");
            assert_eq!(rows.concat().replace(' ', ""), text.replace(' ', ""));
        }
    }

    #[test]
    fn wrapping_from_any_row_s_start_gives_the_rows_from_that_one_on() {
        let lines = [
            "var a=function(b){return b*2};".repeat(40),
            format!(" x \t\tlet {} and so\u{7} on 漢字漢字", "word ".repeat(30)),
            format!(
                "{}\u{2764}\u{fe0f} 1\u{fe0f}\u{20e3}",
                "\u{1f44d}\u{1f3fd}".repeat(9)
            ),
            "  ".into(),
            String::new(),
        ];
        for text in &lines {
            for width in 1..14 {
                let all = wrapped(text, width);
                let mut starts = Vec::new();
                wrap_ranges(text, width, |_, _, at| {
                    starts.push(at);
                    true
                });
                assert_eq!(starts.len(), all.len(), "{text:?} at {width}");
                for (row, at) in starts.iter().enumerate() {
                    assert_eq!(
                        wrap_rows(&text[*at..], width, usize::MAX),
                        all[row..],
                        "{text:?} at {width}, from row {row}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_resize_keeps_the_text_at_the_top_of_the_diff_there() {
        let diff = FileDiff {
            lines: (0..20)
                .map(|n| DiffLine {
                    kind: DiffLineKind::Added,
                    old: None,
                    new: Some(n + 1),
                    text: (0..30).map(|k| format!("l{n}w{k} ")).collect(),
                })
                .collect(),
            ..FileDiff::default()
        };
        let key = ("errand:a".to_owned(), "a.rs".to_owned(), false);
        let narrow = DiffLayout::new(key.clone(), &diff, 40);
        let wide = DiffLayout::new(key, &diff, 90);
        let top = |layout: &DiffLayout, row: usize| {
            let (line, _) = layout.line_at(row);
            let text = &diff.lines[line].text[layout.row_start(row)..];
            text.split(' ').next().unwrap_or_default().to_owned()
        };
        for row in 0..narrow.total() {
            let moved = narrow.same_place(row, &wide);
            let rows = wrap_rows(
                &diff.lines[wide.line_at(moved).0].text[wide.row_start(moved)..],
                wide.text_width,
                1,
            );
            let word = top(&narrow, row);
            assert!(
                rows[0].split(' ').any(|w| w == word),
                "row {row} ({word}) moved to {moved}: {rows:?}"
            );
            // And back: a row's own text stays at the top.
            let back = wide.same_place(moved, &narrow);
            assert_eq!(narrow.line_at(back).0, narrow.line_at(row).0);
            assert!(back <= row);
        }
    }

    #[test]
    fn the_panel_s_title_is_a_pill_and_its_edge_the_accent_only_while_it_has_the_keys() {
        use crate::client::changes::{ChangeSet, ChangeSource, ChangedFile};
        use crate::client::shell::config::CHANGES_MIN_WIDTH;
        let p = Palette::catppuccin();
        let panel = |focus: ChangesFocus, editing: bool| {
            let mut panel = ClientChangesPanel {
                focus,
                sets: vec![ChangeSet {
                    key: "folder:/r".into(),
                    group: None,
                    label: "r: uncommitted".into(),
                    state: None,
                    source: ChangeSource::Worktree {
                        root: "/r".into(),
                        head: "HEAD".into(),
                    },
                    copy: None,
                    files: vec![ChangedFile {
                        path: "a.rs".into(),
                        old_path: None,
                        status: 'M',
                        added: Some(120_000),
                        removed: Some(34),
                        untracked: false,
                        uncommitted: false,
                        special: None,
                    }],
                    more_files: 0,
                    stamp: 0,
                    failed: None,
                }],
                ..ClientChangesPanel::default()
            };
            panel.search.editing = editing;
            panel
        };
        let draw = |panel: &ClientChangesPanel, width: u16| {
            let area = Rect::new(0, 0, width, 10);
            let mut b = Buffer::empty(area);
            let preview = (panel.focus != ChangesFocus::Off).then(|| Rect::new(0, 0, 0, 0));
            render_changes_panel(&mut b, area, preview, panel, None, &p);
            b
        };
        let row = |b: &Buffer, width: u16| -> String {
            (0..width).map(|x| b[(x, 0)].symbol().to_owned()).collect()
        };
        let pill = Style::default()
            .fg(panel_contrast_fg(&p))
            .bg(p.accent)
            .add_modifier(Modifier::BOLD);
        for width in CHANGES_MIN_WIDTH..=60 {
            let off = draw(&panel(ChangesFocus::Off, false), width);
            for (name, on) in [
                ("list", draw(&panel(ChangesFocus::List, false), width)),
                ("preview", draw(&panel(ChangesFocus::Preview, false), width)),
                ("search", draw(&panel(ChangesFocus::List, true), width)),
            ] {
                let header = row(&on, width);
                assert!(
                    header.starts_with("│ Changes "),
                    "{name} {width}: {header:?}"
                );
                // ` Changes `, its closing blank too, in the tab bar's active tab's colours.
                for x in 1..=9 {
                    let cell = &on[(x, 0)];
                    assert_eq!(cell.fg, pill.fg.unwrap(), "{name} {width}: fg at {x}");
                    assert_eq!(cell.bg, p.accent, "{name} {width}: bg at {x}");
                    assert!(
                        cell.modifier.contains(Modifier::BOLD),
                        "{name} {width}: {x}"
                    );
                }
                // Nothing past it is in the pill.
                assert!(
                    (10..width).all(|x| on[(x, 0)].bg != p.accent),
                    "{name} {width}: {header:?}"
                );
                // The edge, all the way down, is the accent.
                for y in 0..10 {
                    assert_eq!(on[(0, y)].symbol(), "│");
                    assert_eq!(on[(0, y)].fg, p.accent, "{name} {width}: edge at {y}");
                }
                // The counts stand where they stand unfocused, whole or not at all.
                if name != "search" {
                    let plain = row(&off, width);
                    let past = |row: &str| row.chars().skip(10).collect::<String>();
                    assert_eq!(past(&header), past(&plain), "{name} {width}");
                    for n in numbers(&header) {
                        assert!(
                            ["1", "120000", "34"].contains(&n.as_str()),
                            "{width}: {header:?}"
                        );
                    }
                }
            }
            // Unfocused: the title in the text colour on the panel's own ground, and the edge dim.
            let header = row(&off, width);
            assert!(
                header.starts_with("│ Changes  1 file"),
                "{width}: {header:?}"
            );
            for x in 1..=8 {
                let cell = &off[(x, 0)];
                assert_eq!(cell.fg, p.text, "off {width}: fg at {x}");
                assert_eq!(cell.bg, p.sidebar_bg, "off {width}: bg at {x}");
                assert!(cell.modifier.contains(Modifier::BOLD), "off {width}: {x}");
            }
            assert_eq!(off[(9, 0)].bg, p.sidebar_bg, "off {width}");
            for y in 0..10 {
                assert_eq!(off[(0, y)].fg, p.surface_dim, "off {width}: edge at {y}");
            }
        }
    }
}
