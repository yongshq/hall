//! hall: drawing the Changes view: sets, files and a unified diff in up to three columns.

use super::*;
use crate::client::changes::{ChangeSet, ChangedFile, DiffLine, DiffLineKind, FileDiff};
use crate::client::shell::changes::{diff_key, ChangesFocus, ClientChangesOverlay};

/// Where the view drew what the mouse and the keys need to know.
#[derive(Debug, Default)]
pub(crate) struct ChangesRender {
    pub(crate) sets: Rect,
    pub(crate) files: Rect,
    pub(crate) diff: Rect,
    pub(crate) set_rows: Vec<(Rect, usize)>,
    pub(crate) file_rows: Vec<(Rect, usize)>,
    pub(crate) list_height: usize,
    pub(crate) diff_height: usize,
    pub(crate) diff_max_scroll: usize,
}

/// Columns shown at an inner width: all three from 100 columns, a list and the diff from 56,
/// else the focused column alone.
fn columns(width: u16, focus: ChangesFocus) -> Vec<(ChangesFocus, u16)> {
    let clamp = |share: u16, min: u16, max: u16| (width * share / 100).clamp(min, max);
    if width >= 100 {
        let sets = clamp(24, 26, 44);
        let files = clamp(28, 28, 52);
        let diff = width.saturating_sub(sets + files + 2);
        vec![
            (ChangesFocus::Sets, sets),
            (ChangesFocus::Files, files),
            (ChangesFocus::Diff, diff),
        ]
    } else if width >= 56 {
        let list = if focus == ChangesFocus::Sets {
            ChangesFocus::Sets
        } else {
            ChangesFocus::Files
        };
        let list_width = clamp(40, 22, 38);
        vec![
            (list, list_width),
            (ChangesFocus::Diff, width.saturating_sub(list_width + 1)),
        ]
    } else {
        vec![(focus, width)]
    }
}

pub(super) fn render_changes_overlay(
    b: &mut Buffer,
    o: &ClientChangesOverlay,
    p: &Palette,
) -> Option<OverlayRender> {
    let a = b.area;
    let mx = (a.width / 40).max(1);
    let my = (a.height / 20).max(1);
    let outer = Rect::new(
        a.x + mx.min(a.width / 2),
        a.y + my.min(a.height / 2),
        a.width.saturating_sub(mx * 2).max(4),
        a.height.saturating_sub(my * 2).max(4),
    );
    let inner = panel(b, outer, p.accent, p.panel_bg)?;
    let base = Style::default()
        .bg(p.panel_bg)
        .remove_modifier(Modifier::DIM);
    render_header(b, inner, o, base, p);
    if inner.height < 4 {
        return Some(OverlayRender::default());
    }
    let footer_y = inner.bottom() - 1;
    // The longest key line that fits, so `esc close` always shows.
    let footer = [
        " tab column · j/k move · n/p file · g/G ends · pgup/pgdn page · r refresh · esc close",
        " tab column · j/k move · n/p file · r refresh · esc close",
        " tab · j/k · n/p · r · esc close",
    ]
    .into_iter()
    .find(|line| display_width(line) <= inner.width)
    .unwrap_or(" esc close");
    put_text(
        b,
        inner.x,
        footer_y,
        inner.width,
        footer,
        base.fg(p.overlay0),
    );
    let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 2);
    let mut render = ChangesRender::default();
    let mut x = body.x;
    let shown = columns(body.width, o.focus);
    for (index, (column, width)) in shown.iter().enumerate() {
        if index > 0 {
            for y in body.y..body.bottom() {
                b[(x, y)].set_symbol("│").set_style(base.fg(p.surface_dim));
            }
            x += 1;
        }
        let area = Rect::new(
            x,
            body.y,
            (*width).min(body.right().saturating_sub(x)),
            body.height,
        );
        x = x.saturating_add(*width);
        let focused = o.focus == *column;
        match column {
            ChangesFocus::Sets => {
                render.sets = area;
                render.list_height = area.height.saturating_sub(1) as usize;
                render_sets(b, area, o, focused, base, p, &mut render.set_rows);
            }
            ChangesFocus::Files => {
                render.files = area;
                render.list_height = area.height.saturating_sub(1) as usize;
                render_files(b, area, o, focused, base, p, &mut render.file_rows);
            }
            ChangesFocus::Diff => {
                render.diff = area;
                let (height, max_scroll) = render_diff(b, area, o, focused, base, p);
                render.diff_height = height;
                render.diff_max_scroll = max_scroll;
            }
        }
    }
    Some(OverlayRender {
        changes: Some(render),
        ..OverlayRender::default()
    })
}

fn render_header(b: &mut Buffer, inner: Rect, o: &ClientChangesOverlay, base: Style, p: &Palette) {
    let mut x = put_segment(
        b,
        inner.x,
        inner.y,
        inner.right(),
        " changes",
        base.fg(p.text).add_modifier(Modifier::BOLD),
    );
    let files: usize = o
        .sets
        .iter()
        .map(|set| set.files.len() + set.more_files)
        .sum();
    let summary = format!(
        "  {} set{} · {} file{}",
        o.sets.len(),
        if o.sets.len() == 1 { "" } else { "s" },
        files,
        if files == 1 { "" } else { "s" }
    );
    x = put_segment(b, x, inner.y, inner.right(), &summary, base.fg(p.overlay1));
    if o.loading {
        x = put_segment(
            b,
            x,
            inner.y,
            inner.right(),
            "  reading git…",
            base.fg(p.yellow),
        );
    }
    if let Some(note) = o.note.as_deref() {
        put_segment(
            b,
            x,
            inner.y,
            inner.right(),
            &format!("  {note}"),
            base.fg(p.peach),
        );
    }
}

fn column_title(b: &mut Buffer, area: Rect, title: &str, focused: bool, base: Style, p: &Palette) {
    let style = if focused {
        base.fg(p.accent).add_modifier(Modifier::BOLD)
    } else {
        base.fg(p.overlay1)
    };
    put_text(
        b,
        area.x,
        area.y,
        area.width,
        &fit_end(&format!(" {title}"), area.width as usize),
        style,
    );
}

fn row_style(selected: bool, focused: bool, base: Style, p: &Palette) -> Style {
    match (selected, focused) {
        (true, true) => base.bg(p.surface1),
        (true, false) => base.bg(p.surface0),
        _ => base,
    }
}

/// One line of the sets column.
enum SetRow {
    Group(Option<String>),
    Label(usize),
    Detail(usize),
}

fn render_sets(
    b: &mut Buffer,
    area: Rect,
    o: &ClientChangesOverlay,
    focused: bool,
    base: Style,
    p: &Palette,
    hits: &mut Vec<(Rect, usize)>,
) {
    column_title(b, area, "sets", focused, base, p);
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    if o.sets.is_empty() {
        let text = if o.loading {
            " reading git…"
        } else {
            " no changes in this hall"
        };
        put_text(b, body.x, body.y, body.width, text, base.fg(p.overlay0));
        return;
    }
    let mut rows = Vec::new();
    let mut group: Option<Option<&str>> = None;
    for (index, set) in o.sets.iter().enumerate() {
        if group != Some(set.group.as_deref()) {
            group = Some(set.group.as_deref());
            rows.push(SetRow::Group(set.group.clone()));
        }
        rows.push(SetRow::Label(index));
        rows.push(SetRow::Detail(index));
    }
    let selected_row = rows
        .iter()
        .position(|row| matches!(row, SetRow::Label(index) if *index == o.selected_set))
        .unwrap_or(0);
    let height = body.height as usize;
    // Keep the selected set's two lines, and its group's heading when it fits, in view.
    let offset = (selected_row + 2).saturating_sub(height);
    let width = body.width as usize;
    for (line, row) in rows.iter().skip(offset).take(height).enumerate() {
        let y = body.y + line as u16;
        let rect = Rect::new(body.x, y, body.width, 1);
        match row {
            SetRow::Group(name) => {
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
            SetRow::Label(index) => {
                let set = &o.sets[*index];
                let style = row_style(*index == o.selected_set, focused, base, p);
                b.set_style(rect, style);
                put_text(
                    b,
                    rect.x,
                    y,
                    rect.width,
                    &fit_end(&format!("  {}", set.label), width),
                    style.fg(p.text),
                );
                hits.push((rect, *index));
            }
            SetRow::Detail(index) => {
                let set = &o.sets[*index];
                let style = row_style(*index == o.selected_set, focused, base, p);
                b.set_style(rect, style);
                render_set_detail(b, rect, set, style, p);
                hits.push((rect, *index));
            }
        }
    }
}

fn render_set_detail(b: &mut Buffer, rect: Rect, set: &ChangeSet, style: Style, p: &Palette) {
    let right = rect.right();
    let mut x = rect.x + 4.min(rect.width);
    if let Some(state) = set.state.as_deref() {
        let color = match state {
            "working" => p.yellow,
            "done" => p.green,
            "failed" | "blocked" | "needs-decision" => p.red,
            _ => p.overlay1,
        };
        x = put_segment(b, x, rect.y, right, state, style.fg(color));
        x = put_segment(b, x, rect.y, right, " · ", style.fg(p.overlay0));
    }
    let count = set.files.len() + set.more_files;
    x = put_segment(
        b,
        x,
        rect.y,
        right,
        &format!("{count} file{} ", if count == 1 { "" } else { "s" }),
        style.fg(p.overlay1),
    );
    let added: usize = set.files.iter().filter_map(|file| file.added).sum();
    let removed: usize = set.files.iter().filter_map(|file| file.removed).sum();
    x = put_segment(
        b,
        x,
        rect.y,
        right,
        &format!("+{added} "),
        style.fg(p.green),
    );
    put_segment(b, x, rect.y, right, &format!("-{removed}"), style.fg(p.red));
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

/// One line of the files column.
enum FileRow {
    /// The heading over an errand's uncommitted edits, after its committed files.
    Uncommitted,
    File(usize),
}

fn render_files(
    b: &mut Buffer,
    area: Rect,
    o: &ClientChangesOverlay,
    focused: bool,
    base: Style,
    p: &Palette,
    hits: &mut Vec<(Rect, usize)>,
) {
    let set = o.sets.get(o.selected_set);
    column_title(
        b,
        area,
        set.map_or("files", |set| set.label.as_str()),
        focused,
        base,
        p,
    );
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    let Some(set) = set else {
        return;
    };
    let mut file_rows = Vec::with_capacity(set.files.len() + 1);
    for (index, file) in set.files.iter().enumerate() {
        if file.uncommitted && !set.files[..index].iter().any(|f| f.uncommitted) {
            file_rows.push(FileRow::Uncommitted);
        }
        file_rows.push(FileRow::File(index));
    }
    let selected_row = file_rows
        .iter()
        .position(|row| matches!(row, FileRow::File(index) if *index == o.selected_file))
        .unwrap_or(0);
    let height = body.height as usize;
    // Keep the selected file, and the heading just above it when it is the first uncommitted
    // one, in view.
    let keep = if selected_row > 0 && matches!(file_rows[selected_row - 1], FileRow::Uncommitted) {
        selected_row - 1
    } else {
        selected_row
    };
    let offset = (selected_row + 1).saturating_sub(height).min(keep);
    let width = body.width as usize;
    let mut rows = 0;
    for (line, row) in file_rows.iter().skip(offset).take(height).enumerate() {
        let y = body.y + line as u16;
        rows += 1;
        let rect = Rect::new(body.x, y, body.width, 1);
        let FileRow::File(index) = *row else {
            put_text(
                b,
                rect.x,
                y,
                rect.width,
                &fit_end(" uncommitted", width),
                base.fg(p.peach).add_modifier(Modifier::BOLD),
            );
            continue;
        };
        let file = &set.files[index];
        let style = row_style(index == o.selected_file, focused, base, p);
        b.set_style(rect, style);
        let (plus, minus) = match file.special {
            Some(special) => (special.short().to_owned(), String::new()),
            None => counts(file).unwrap_or_else(|| ("bin".to_owned(), String::new())),
        };
        let counts_width = plus.len() + minus.len() + usize::from(!minus.is_empty()) + 1;
        let path_width = width.saturating_sub(3 + counts_width);
        let x = put_segment(
            b,
            rect.x,
            y,
            rect.right(),
            &format!(" {} ", file.status),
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
        if minus.is_empty() {
            put_segment(b, counts_x, y, rect.right(), &plus, style.fg(p.overlay0));
        } else {
            let x = put_segment(b, counts_x, y, rect.right(), &plus, style.fg(p.green));
            put_segment(b, x + 1, y, rect.right(), &minus, style.fg(p.red));
        }
        hits.push((rect, index));
    }
    if set.more_files > 0 && rows < height {
        put_text(
            b,
            body.x,
            body.y + rows as u16,
            body.width,
            &format!(" … {} more files not listed", set.more_files),
            base.fg(p.overlay0),
        );
    }
}

/// Draws the selected file's diff; returns the rows its lines get and how far they scroll.
fn render_diff(
    b: &mut Buffer,
    area: Rect,
    o: &ClientChangesOverlay,
    focused: bool,
    base: Style,
    p: &Palette,
) -> (usize, usize) {
    let file = o.selected().and_then(|(_, file)| file);
    let title = match file {
        Some(file) => {
            let name = match file.old_path.as_deref() {
                Some(old) => format!("{old} → {}", file.path),
                None => file.path.clone(),
            };
            if file.uncommitted {
                format!("{name} · uncommitted")
            } else {
                name
            }
        }
        None => "diff".to_owned(),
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
    let Some(file) = file else {
        message(b, "no file selected", p.overlay0);
        return (height, 0);
    };
    let Some(diff) = o.selected_diff() else {
        message(b, "reading diff…", p.overlay0);
        return (height, 0);
    };
    if let Some(error) = diff.error.as_deref() {
        message(b, &format!("cannot read the diff: {error}"), p.red);
        return (height, 0);
    }
    if diff.binary {
        message(b, "binary, not shown", p.overlay1);
        return (height, 0);
    }
    if let Some(note) = diff.note.as_deref() {
        message(b, note, p.overlay1);
        return (height, 0);
    }
    if diff.lines.is_empty() {
        let text = if file.old_path.is_some() {
            "renamed, content unchanged"
        } else {
            "no content change (mode or type only)"
        };
        message(b, text, p.overlay1);
        return (height, 0);
    }
    let width = body.width as usize;
    let key = o
        .selected()
        .map(|(set, _)| diff_key(set, file))
        .unwrap_or_default();
    let mut cached = o.diff_layout.borrow_mut();
    if !cached
        .as_ref()
        .is_some_and(|layout| layout.fits(&key, diff, width))
    {
        *cached = None;
    }
    let layout = cached.get_or_insert_with(|| DiffLayout::new(key, diff, width));
    let total = layout.total() + usize::from(diff.truncated);
    let max_scroll = total.saturating_sub(height);
    let scroll = o.diff_scroll.min(max_scroll);
    render_diff_lines(b, body, diff, layout, scroll, base, p);
    (height, max_scroll)
}

/// How a diff's lines fold into rows at one width: a line wider than the column wraps onto
/// rows below it, whose number gutter is left blank. Built once per diff and width and kept in
/// the overlay, so a frame wraps only the lines it draws.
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
        };
        let mut total = 0;
        for line in &diff.lines {
            layout.starts.push(total);
            let mut rows = 0;
            wrap_ranges(&line.text, layout.width_of(line), |_, _| {
                rows += 1;
                true
            });
            total += rows;
        }
        layout.starts.push(total);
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
}

/// Draws the diff's rows from row `scroll` on: each line's first row with its numbers and
/// marker, its wrapped rows below with the gutter blank, all in the line's colour. Only the
/// lines in view are wrapped.
fn render_diff_lines(
    b: &mut Buffer,
    body: Rect,
    diff: &FileDiff,
    layout: &DiffLayout,
    scroll: usize,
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
    for line in diff.lines.iter().skip(first) {
        if row >= height {
            break;
        }
        let rows = wrap_rows(&line.text, layout.width_of(line), skip + height - row);
        let (marker, style) = match line.kind {
            DiffLineKind::Hunk => ("", base.fg(p.blue).bg(p.surface0)),
            DiffLineKind::Context => (" ", base.fg(p.text)),
            DiffLineKind::Added => ("+", base.fg(p.green)),
            DiffLineKind::Removed => ("-", base.fg(p.red)),
            DiffLineKind::Note => ("", base.fg(p.overlay0).add_modifier(Modifier::ITALIC)),
        };
        for (part, text) in rows.iter().enumerate().skip(skip) {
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
            put_segment(b, x, y, rect.right(), &format!("{marker}{text}"), style);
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

/// The first `limit` rows of a diff line cleaned (`clean`) and wrapped to `width` columns as
/// `wrap_ranges` cuts it; an empty line is one empty row.
fn wrap_rows(text: &str, width: usize, limit: usize) -> Vec<String> {
    let mut ranges = Vec::new();
    wrap_ranges(text, width, |start, end| {
        ranges.push(start..end);
        ranges.len() < limit
    });
    let end = ranges.last().map_or(0, |range| range.end);
    let chars: Vec<char> = cleaned_chars(text).take(end).collect();
    ranges
        .into_iter()
        .map(|range| chars[range].iter().collect())
        .collect()
}

/// Cuts a cleaned diff line into rows of at most `width` columns, as a pull request page
/// soft-wraps it: at a space, the word after it carried whole onto the next row, or at the
/// character when a word is wider than the column, a wide character never split across two.
/// The space a row breaks at is dropped, so no row after the first starts with a space. Calls
/// `row` with each row's char range (into `cleaned_chars`) in order, until it returns false.
fn wrap_ranges(text: &str, width: usize, mut row: impl FnMut(usize, usize) -> bool) {
    // The current row starts at `start` and has `used` columns.
    let mut start = 0;
    let mut used = 0;
    // The row's last space after its first character, with the columns after it.
    let mut space: Option<(usize, usize)> = None;
    // A row just broke at a space: the spaces that follow are dropped until a word.
    let mut dropping = false;
    let mut end = 0;
    for (index, character) in cleaned_chars(text).enumerate() {
        end = index + 1;
        let w = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
        if dropping {
            if character == ' ' {
                continue;
            }
            dropping = false;
            start = index;
        }
        if used + w > width && used > 0 {
            if character == ' ' {
                if !row(start, index) {
                    return;
                }
                dropping = true;
                used = 0;
                space = None;
                continue;
            }
            match space {
                Some((at, after)) if after + w <= width => {
                    if !row(start, at) {
                        return;
                    }
                    start = at + 1;
                    used = after;
                }
                _ => {
                    if !row(start, index) {
                        return;
                    }
                    start = index;
                    used = 0;
                }
            }
            space = None;
        }
        if character == ' ' && index > start {
            space = Some((index, 0));
        } else if let Some((_, after)) = space.as_mut() {
            *after += w;
        }
        used += w;
    }
    if !dropping {
        row(start, end);
    }
}

/// A diff line made safe to draw: tabs as four spaces, other control characters dropped.
fn cleaned_chars(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(|character| {
        let (repeat, character) = match character {
            '\t' => (4, ' '),
            c if c.is_control() => (0, c),
            c => (1, c),
        };
        std::iter::repeat_n(character, repeat)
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
}
