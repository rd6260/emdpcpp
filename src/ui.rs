//! Drawing, in the terminal's own colours plus gray.

mod pages;

use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::api::Track;
use crate::app::{App, Entry, FAVORITES, FIELDS, ROW_IN, ROW_RESET, SEARCH_ROWS, Tab, is_rule_based};
use crate::rules::{self, Editor, Kind, Row as Form};

const GRAY: Color = Color::Rgb(76, 76, 76);
const KHAKI: Color = Color::Rgb(172, 169, 138);
const TEAL: Color = Color::Rgb(140, 172, 172);
const GREEN: Color = Color::Rgb(138, 172, 139);
const DIM: Style = Style::new().fg(GRAY);
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
/// The selected row: a khaki bar with dark text.
const CURSOR: Style = Style::new().bg(KHAKI).fg(Color::Rgb(40, 42, 38));
/// The selected row of a list that doesn't have the focus.
const CURSOR_INACTIVE: Style = Style::new().bg(GRAY).fg(Color::Rgb(200, 200, 200));
const MESSAGE_FOR: Duration = Duration::from_secs(4);

pub fn draw(f: &mut Frame, app: &mut App) {
    let top = if app.bare { 0 } else { 1 };
    let [header, sep, main, progress, status] = Layout::vertical([
        Constraint::Length(2 * top),
        Constraint::Length(top),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());

    if !app.bare {
        draw_header(f, header, app);
    }
    f.render_widget(Paragraph::new("─".repeat(sep.width as usize)).style(DIM), sep);
    app.page = main.height as usize;
    match app.tab {
        _ if app.view.is_some() => pages::draw_view(f, main, app),
        Tab::Clock => pages::draw_clock(f, main, app),
        Tab::Queue => draw_queue(f, main, app),
        Tab::Browser => draw_browser(f, main, app),
        Tab::Search => draw_search(f, main, app),
        Tab::Playlists if app.editor.is_some() => draw_editor(f, main, app),
        Tab::Playlists => draw_playlists(f, main, app),
    }
    draw_progress(f, progress, app);
    draw_status(f, status, app);
    if app.menu.is_some() {
        draw_menu(f, main, app);
    }
    if app.help {
        draw_help(f);
    }
}

// ---- text helpers ----

/// `s` cut to `w` columns.
fn fit(s: &str, w: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w {
            break;
        }
        used += cw;
        out.push(c);
    }
    out
}

fn width(s: &str) -> usize {
    s.width()
}

/// `spans` cut to `w` columns.
fn fit_spans(spans: Vec<Span<'static>>, w: usize) -> Vec<Span<'static>> {
    let mut left = w;
    let mut out = Vec::new();
    for s in spans {
        if left == 0 {
            break;
        }
        let text = fit(&s.content, left);
        left -= width(&text);
        out.push(Span::styled(text, s.style));
    }
    out
}

fn spans_width(spans: &[Span]) -> usize {
    spans.iter().map(|s| width(&s.content)).sum()
}

/// Room for a row's left and right texts in `w` columns: the right side
/// gives way first, but keeps at least half the row.
fn room(lw: usize, rw: usize, w: usize) -> (usize, usize) {
    let right = rw.min(w.saturating_sub(lw.min(w / 2) + 1));
    let left = w.saturating_sub(right + usize::from(right > 0));
    (left, right)
}

/// `left` at the start and `right` at the end of `w` columns.
fn row_line(left: Vec<Span<'static>>, right: &str, right_style: Style, w: usize) -> Vec<Span<'static>> {
    let (lroom, rroom) = room(spans_width(&left), width(right), w);
    let mut spans = fit_spans(left, lroom);
    let right = fit(right, rroom);
    let gap = w.saturating_sub(spans_width(&spans) + width(&right));
    spans.push(Span::raw(" ".repeat(gap)));
    spans.push(Span::styled(right, right_style));
    spans
}

/// Spans laid out left, centred and right on one line of `w` columns.
fn three(left: Span<'static>, center: Vec<Span<'static>>, right: Span<'static>, w: usize) -> Line<'static> {
    let (lw, rw) = (width(&left.content), width(&right.content));
    let side = lw.max(rw);
    let room = w.saturating_sub(2 * side + 2);
    let center = fit_spans(center, room);
    let cw = spans_width(&center);
    let start = (w.saturating_sub(cw)) / 2;
    let pad1 = start.saturating_sub(lw);
    let pad2 = w.saturating_sub(lw + pad1 + cw + rw);
    let mut spans = vec![left, Span::raw(" ".repeat(pad1))];
    spans.extend(center);
    spans.push(Span::raw(" ".repeat(pad2)));
    spans.push(right);
    Line::from(spans)
}

fn clock(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

// ---- header, progress, status ----

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let w = area.width as usize;
    let status = app.status.as_ref();
    let track = status.and_then(|s| s.track.as_ref()).filter(|_| app.connected);

    let (time, title) = match (status, track) {
        (Some(s), Some(t)) => {
            let total = s.duration_ms.or(t.duration_ms).unwrap_or(0);
            let title = if t.favorite { format!("{} ♥", t.title()) } else { t.title() };
            (format!("{}/{}", clock(app.position_ms()), clock(total)), title)
        }
        _ => (String::new(), "emdpcpp".to_string()),
    };
    let title = vec![Span::styled("──┤ ", DIM), Span::styled(title, BOLD), Span::styled(" ├──", DIM)];
    let volume = status.and_then(|s| s.volume).filter(|_| app.connected).map(|v| format!("Vol: {v}%")).unwrap_or_default();

    let state = match status.map(|s| s.state.as_str()) {
        _ if !app.connected => "[offline]",
        Some("play") => "[playing]",
        Some("pause") => "[paused]",
        _ => "[stopped]",
    };
    let about = match track {
        Some(t) => describe(t),
        None if !app.connected => vec![Span::raw(format!("connecting to {} …", app.address))],
        None => Vec::new(),
    };
    let flags = match status {
        Some(s) if app.connected => {
            let flag = |on: bool, c: char| if on { c } else { '-' };
            format!(
                "[{}{}{}{}]",
                flag(s.repeat, 'r'),
                flag(s.random, 'z'),
                flag(s.single, 's'),
                flag(s.consume, 'c'),
            )
        }
        _ => String::new(),
    };

    let lines = vec![
        three(Span::raw(time), title, Span::raw(volume), w),
        three(Span::raw(state), about, Span::raw(flags), w),
    ];
    f.render_widget(Paragraph::new(lines), area);
}

/// "Artist – Album (date | year)": the artist and dates in khaki, the album
/// in teal.
fn describe(t: &Track) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let artist = t.artists();
    if !artist.is_empty() {
        spans.push(Span::styled(artist, Style::new().fg(KHAKI)));
    }
    if let Some(album) = t.album.as_deref().filter(|a| !a.is_empty()) {
        if !spans.is_empty() {
            spans.push(Span::raw(" – "));
        }
        spans.push(Span::styled(album.to_string(), Style::new().fg(TEAL)));
    }
    let khaki = |s: String| Span::styled(s, Style::new().fg(KHAKI));
    let date = t.date.as_deref().filter(|d| !d.is_empty()).map(str::to_string);
    let year = t.year.map(|y| y.to_string());
    let when: Vec<Span<'static>> = match (date, year) {
        (Some(d), Some(y)) if d != y => vec![khaki(d), khaki(" | ".into()), khaki(y)],
        (Some(d), _) => vec![khaki(d)],
        (None, Some(y)) => vec![khaki(y)],
        (None, None) => Vec::new(),
    };
    if !when.is_empty() {
        spans.push(Span::raw(" ("));
        spans.extend(when);
        spans.push(Span::raw(")"));
    }
    spans
}

fn draw_progress(f: &mut Frame, area: Rect, app: &App) {
    let w = area.width as usize;
    let status = app.status.as_ref().filter(|s| s.track.is_some() && app.connected);
    let filled = match status {
        Some(s) => {
            let total = s.duration_ms.unwrap_or(0);
            if total > 0 { (w as i64 * app.position_ms() / total).clamp(0, w as i64) as usize } else { 0 }
        }
        None => 0,
    };
    let line = Line::from(vec![Span::raw("━".repeat(filled)), Span::styled("━".repeat(w - filled), DIM)]);
    f.render_widget(Paragraph::new(line), area);
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let w = area.width as usize;
    if let Some(p) = &app.prompt {
        let text = format!("{}: {}", p.label, p.text);
        // Keep the end of long input visible.
        let shown: String = {
            let tw = width(&text);
            if tw < w { text } else { text.chars().rev().take(w.saturating_sub(1)).collect::<Vec<_>>().into_iter().rev().collect() }
        };
        let x = area.x + width(&shown) as u16;
        f.render_widget(Paragraph::new(shown), area);
        f.set_cursor_position((x.min(area.right().saturating_sub(1)), area.y));
        return;
    }

    let mut tabs = Vec::new();
    for (i, t) in Tab::ALL.iter().enumerate().filter(|_| !app.bare) {
        if i > 0 {
            tabs.push(Span::styled("  ", DIM));
        }
        let style = if *t == app.tab { BOLD } else { DIM };
        tabs.push(Span::styled(format!("{} {}", i + 1, t.name()), style));
    }
    let tabs_w: usize = tabs.iter().map(|s| width(&s.content)).sum();
    let message = app
        .message
        .as_ref()
        .filter(|(_, at)| at.elapsed() < MESSAGE_FOR)
        .map(|(m, _)| fit(m, w.saturating_sub(tabs_w + 2)))
        .unwrap_or_default();
    let gap = w.saturating_sub(width(&message) + tabs_w);
    let mut spans = vec![Span::raw(message), Span::raw(" ".repeat(gap))];
    spans.extend(tabs);
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ---- lists ----

struct Row {
    left: Vec<Span<'static>>,
    right: String,
    right_style: Style,
    style: Style,
    separator: bool,
}

impl Row {
    fn new(left: impl Into<String>, right: impl Into<String>) -> Self {
        Self {
            left: vec![Span::raw(left.into())],
            right: right.into(),
            right_style: Style::new(),
            style: Style::new(),
            separator: false,
        }
    }

    fn spans(left: Vec<Span<'static>>) -> Self {
        Self { left, right: String::new(), right_style: Style::new(), style: Style::new(), separator: false }
    }

    fn track(t: &Track) -> Self {
        let title = if t.favorite { format!("♥ {}", t.title()) } else { t.title() };
        Self::new(t.artists(), title)
    }

    fn separator() -> Self {
        Self { left: Vec::new(), right: String::new(), right_style: Style::new(), style: DIM, separator: true }
    }

    fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }
}

/// Rows with the cursor on row `cursor` (a row index), scrolled by `offset`.
fn draw_rows(f: &mut Frame, area: Rect, rows: &[Row], cursor: Option<usize>, offset: &mut usize, active: bool) {
    let h = area.height as usize;
    let w = area.width as usize;
    if h == 0 {
        return;
    }
    if let Some(c) = cursor {
        if c < *offset {
            *offset = c;
        } else if c >= *offset + h {
            *offset = c + 1 - h;
        }
    }
    *offset = (*offset).min(rows.len().saturating_sub(h));
    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .skip(*offset)
        .take(h)
        .map(|(i, r)| {
            if r.separator {
                return Line::styled("─".repeat(w), r.style);
            }
            let mut line = Line::from(row_line(r.left.clone(), &r.right, r.right_style, w)).style(r.style);
            if Some(i) == cursor {
                // One flat bar: the cursor's colours over everything.
                let bar = if active { CURSOR } else { CURSOR_INACTIVE };
                for span in &mut line.spans {
                    span.style = bar;
                }
                line.style = line.style.patch(bar);
            }
            line
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

fn empty(f: &mut Frame, area: Rect, text: &str) {
    f.render_widget(Paragraph::new(Span::styled(text.to_string(), DIM)), area);
}

/// Scrolls `cur`'s list so the cursor is in the middle, if asked.
fn center(area: Rect, asked: &mut bool, cur: &mut crate::app::Cursor) {
    if std::mem::take(asked) {
        cur.offset = cur.pos.saturating_sub(area.height as usize / 2);
    }
}

fn draw_queue(f: &mut Frame, area: Rect, app: &mut App) {
    if app.queue.items.is_empty() {
        return empty(f, area, if app.connected { "The queue is empty" } else { "" });
    }
    let playing = app.playing_qid();
    let rows: Vec<Row> = app
        .queue
        .items
        .iter()
        .map(|t| {
            let row = Row::track(t);
            if t.qid.is_some() && t.qid == playing { row.style(BOLD) } else { row }
        })
        .collect();
    let cursor = Some(app.queue_cur.pos);
    if std::mem::take(&mut app.center_queue) {
        app.center = true;
    }
    center(area, &mut app.center, &mut app.queue_cur);
    draw_rows(f, area, &rows, cursor, &mut app.queue_cur.offset, true);
}

/// The tracks in the queue (and the playing one), shown in bold elsewhere.
fn queued(app: &App) -> std::collections::HashSet<i64> {
    let playing = app.status.as_ref().and_then(|s| s.track.as_ref()).map(|t| t.id);
    app.queue.items.iter().map(|t| t.id).chain(playing).collect()
}

fn draw_browser(f: &mut Frame, area: Rect, app: &mut App) {
    if app.entries.is_empty() {
        return empty(f, area, if app.connected { "The library is empty" } else { "" });
    }
    let queued = queued(app);
    let rows: Vec<Row> = app
        .entries
        .iter()
        .map(|e| match e {
            Entry::Up => Row::new("[..]", ""),
            Entry::Dir(d) => Row::new(format!("[{d}]"), ""),
            Entry::File(i) => {
                let t = &app.library[*i];
                let row = Row::track(t);
                if queued.contains(&t.id) { row.style(BOLD) } else { row }
            }
        })
        .collect();
    let cursor = Some(app.browser_cur.pos);
    center(area, &mut app.center, &mut app.browser_cur);
    draw_rows(f, area, &rows, cursor, &mut app.browser_cur.offset, true);
}

fn draw_search(f: &mut Frame, area: Rect, app: &mut App) {
    let s = &app.search;
    let label_w = FIELDS.iter().map(|l| l.len()).max().unwrap_or(0);
    let mut rows = Vec::new();
    for (i, name) in FIELDS.iter().enumerate() {
        let v = &s.values[i];
        let value = if v.is_empty() {
            Span::styled("<empty>", DIM)
        } else {
            Span::raw(v.clone())
        };
        rows.push(Row::spans(vec![Span::styled(format!("{name:<label_w$} :"), BOLD), Span::raw(" "), value]));
    }
    rows.push(Row::separator());
    rows.push(Row::new(format!("Search in: {}", if s.in_queue { "Current queue" } else { "Database" }), ""));
    rows.push(Row::new(format!("Search mode: {}", s.mode.label()), ""));
    rows.push(Row::separator());
    rows.push(Row::new("Search", ""));
    rows.push(Row::new("Reset", ""));
    if let Some(results) = &s.results {
        rows.push(Row::separator());
        let queued = queued(app);
        rows.extend(results.iter().map(|t| {
            let row = Row::track(t);
            if queued.contains(&t.id) { row.style(BOLD) } else { row }
        }));
    }
    // Selectable row → row index, skipping the separators.
    let sel = s.cur.pos;
    let visual = sel + usize::from(sel >= ROW_IN) + usize::from(sel > ROW_IN + 1) + usize::from(sel > ROW_RESET);
    debug_assert!(SEARCH_ROWS == ROW_RESET + 1);
    if std::mem::take(&mut app.center) {
        app.search.cur.offset = visual.saturating_sub(area.height as usize / 2);
    }
    draw_rows(f, area, &rows, Some(visual), &mut app.search.cur.offset, true);
}

fn draw_playlists(f: &mut Frame, area: Rect, app: &mut App) {
    let left_w = (area.width / 3).max(12).min(area.width.saturating_sub(10));
    let [left, mid, right] =
        Layout::horizontal([Constraint::Length(left_w), Constraint::Length(1), Constraint::Min(1)]).areas(area);
    let split = |r: Rect| Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)]).areas::<3>(r);
    let [lh, ls, ll] = split(left);
    let [rh, rs, rl] = split(right);

    let mut bar: Vec<Line> = vec![Line::styled("│", DIM); mid.height as usize];
    if bar.len() > 1 {
        bar[1] = Line::styled("│", DIM);
    }
    f.render_widget(Paragraph::new(bar), mid);

    let content = app.current_content();
    let mut content_title = match (app.current_playlist(), content) {
        (Some(_), Some(c)) => {
            vec![Span::raw(format!("Content ({} {})", c.len(), if c.len() == 1 { "item" } else { "items" }))]
        }
        (Some(_), None) => vec![Span::raw("Content")],
        (None, _) => Vec::new(),
    };
    if let Some(p) = app.current_playlist().filter(|p| is_rule_based(p)) {
        let r = rules::Rules::from_json(p.rules.as_ref().unwrap());
        content_title.push(Span::styled(format!(" · {}", r.summary()), DIM));
    }
    f.render_widget(Paragraph::new("Playlists"), lh);
    f.render_widget(Paragraph::new(Line::from(fit_spans(content_title, rh.width as usize))), rh);
    f.render_widget(Paragraph::new("─".repeat(ls.width as usize)).style(DIM), ls);
    f.render_widget(Paragraph::new("─".repeat(rs.width as usize)).style(DIM), rs);

    let playing = app.status.as_ref().and_then(|s| s.track.as_ref()).map(|t| t.id);
    let content_rows: Option<Vec<Row>> = content.map(|c| {
        c.iter()
            .map(|t| {
                let row = Row::track(t);
                if Some(t.id) == playing { row.style(BOLD) } else { row }
            })
            .collect()
    });
    let rows: Vec<Row> = app
        .playlists
        .iter()
        .map(|p| {
            let tag = if p.id == FAVORITES {
                "♥"
            } else if is_rule_based(p) {
                "rules"
            } else {
                ""
            };
            let mut row = Row::new(p.name.clone(), tag);
            row.right_style = DIM;
            row
        })
        .collect();

    if rows.is_empty() && app.connected {
        empty(f, ll, "No playlists");
    } else {
        let cursor = Some(app.playlist_cur.pos);
        if app.center {
            center(ll, &mut true, &mut app.playlist_cur);
            center(rl, &mut app.center, &mut app.content_cur);
        }
        draw_rows(f, ll, &rows, cursor, &mut app.playlist_cur.offset, !app.in_content);
    }
    match content_rows {
        Some(rows) if !rows.is_empty() => {
            let cursor = app.in_content.then_some(app.content_cur.pos);
            draw_rows(f, rl, &rows, cursor, &mut app.content_cur.offset, true);
        }
        Some(_) => empty(f, rl, "Empty"),
        None if !app.playlists.is_empty() => empty(f, rl, "Loading …"),
        None => {}
    }
}

/// A popup over the main area: a green frame, its title, then the choices.
fn draw_menu(f: &mut Frame, area: Rect, app: &mut App) {
    let Some(menu) = &mut app.menu else { return };
    let w = (area.width * 3 / 5).max(40).min(area.width);
    let h = (area.height * 9 / 10).max((menu.items.len() + 4) as u16).min(area.height);
    let rect = Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h };
    let green = Style::new().fg(GREEN);
    f.render_widget(Clear, rect);
    f.render_widget(Block::bordered().border_style(green), rect);
    if rect.height < 5 {
        return;
    }
    let inner_w = rect.width.saturating_sub(2);
    let title = Rect { x: rect.x + 1, y: rect.y + 1, width: inner_w, height: 1 };
    f.render_widget(Paragraph::new(Span::styled(menu.title.clone(), green.add_modifier(Modifier::BOLD))), title);
    let rule = Rect { x: rect.x, y: rect.y + 2, width: rect.width, height: 1 };
    let line = format!("├{}┤", "─".repeat(inner_w as usize));
    f.render_widget(Paragraph::new(Span::styled(line, green)), rule);

    let list = Rect { x: rect.x + 1, y: rect.y + 3, width: inner_w, height: rect.height - 4 };
    let rows: Vec<Row> = menu
        .items
        .iter()
        .map(|item| match item {
            Some((label, _)) => Row::new(label.clone(), ""),
            None => Row::separator().style(Style::new()),
        })
        .collect();
    draw_rows(f, list, &rows, Some(menu.cur), &mut menu.offset, true);
}

fn length(ms: i64) -> String {
    let m = ms / 60_000;
    if m >= 60 { format!("{} h {} min", m / 60, m % 60) } else { format!("{m} min") }
}

/// The rule editor: the form on the left, what matches on the right.
fn draw_editor(f: &mut Frame, area: Rect, app: &mut App) {
    let Some(e) = &mut app.editor else { return };
    let left_w = (area.width / 2).max(30).min(area.width.saturating_sub(10));
    let [left, mid, right] =
        Layout::horizontal([Constraint::Length(left_w), Constraint::Length(1), Constraint::Min(1)]).areas(area);
    let split = |r: Rect| Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)]).areas::<3>(r);
    let [lh, ls, ll] = split(left);
    let [rh, rs, rl] = split(right);
    f.render_widget(Paragraph::new(vec![Line::styled("│", DIM); mid.height as usize]), mid);
    f.render_widget(Paragraph::new("─".repeat(ls.width as usize)).style(DIM), ls);
    f.render_widget(Paragraph::new("─".repeat(rs.width as usize)).style(DIM), rs);
    let title = if e.id.is_some() { "Edit rules" } else { "New rule-based playlist" };
    f.render_widget(Paragraph::new(Span::styled(title, BOLD)), lh);

    let complete = e.rules.complete();
    let mut heading = vec![Span::raw("Matching tracks")];
    if let (Some(p), true, None) = (&e.preview, complete, &e.error) {
        let tracks = if p.count == 1 { "track" } else { "tracks" };
        heading.push(Span::raw(format!(" ({} {tracks} · {})", p.count, length(p.duration_ms))));
    }
    f.render_widget(Paragraph::new(Line::from(heading)), rh);

    // The form.
    let rows: Vec<Row> = e.rows().iter().map(|r| form_row(e, *r)).collect();
    let cur = e.cur;
    draw_rows(f, ll, &rows, Some(cur), &mut e.offset, true);

    // What matches.
    let note = if !complete {
        Some(Span::styled("Fill in every condition to see which tracks match.", DIM))
    } else if let Some(err) = &e.error {
        Some(Span::raw(err.clone()))
    } else if e.preview.as_ref().is_some_and(|p| p.tracks.is_empty()) {
        Some(Span::styled("No tracks match these rules.", DIM))
    } else {
        None
    };
    let [rnote, rlist] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(rl);
    let mut notes = vec![Line::styled("Updates by itself whenever the library changes.", DIM)];
    notes.extend(note.map(Line::from));
    f.render_widget(Paragraph::new(notes), rnote);
    if let Some(p) = e.preview.as_ref().filter(|_| complete && e.error.is_none()) {
        let h = rlist.height as usize;
        let more = (p.count as usize).saturating_sub(h.min(p.tracks.len()));
        let shown = if more > 0 { h.saturating_sub(1).min(p.tracks.len()) } else { p.tracks.len() };
        let mut rows: Vec<Row> = p.tracks.iter().take(shown).map(Row::track).collect();
        let more = p.count as usize - shown;
        if more > 0 {
            rows.push(Row::new(format!("and {more} more"), "").style(DIM));
        }
        draw_rows(f, rlist, &rows, None, &mut 0, false);
    }
}

/// One row of the rule form.
fn form_row(e: &Editor, row: Form) -> Row {
    const W: usize = 16;
    let field = |indent: bool, label: &str, value: Span<'static>| {
        let label = if indent { format!("  {label}") } else { label.to_string() };
        Row::spans(vec![Span::styled(format!("{label:<W$} :"), BOLD), Span::raw(" "), value])
    };
    let r = &e.rules;
    let empty = |hint: &str| {
        let text = if hint.is_empty() { "<empty>".to_string() } else { format!("<empty>  e.g. {hint}") };
        Span::styled(text, DIM)
    };
    match row {
        Form::Name => {
            let v = if e.name.is_empty() { empty("") } else { Span::raw(e.name.clone()) };
            field(false, "Name", v)
        }
        Form::Match => {
            let v = match (r.conditions.is_empty(), r.match_all) {
                (true, _) => "every track (no conditions)",
                (false, true) => "all of the conditions",
                (false, false) => "any of the conditions",
            };
            field(false, "Tracks matching", Span::raw(v))
        }
        Form::Separator => Row::separator(),
        Form::Heading(i) => Row::spans(vec![Span::styled(format!("Condition {}", i + 1), BOLD)]),
        Form::Field(i) => field(true, "Field", Span::raw(rules::FIELDS[r.conditions[i].field].label)),
        Form::Op(i) => {
            let c = &r.conditions[i];
            field(true, "Operator", Span::raw(c.op.label(c.kind())))
        }
        Form::Value(i) => {
            let c = &r.conditions[i];
            let v = match c.kind() {
                Kind::Bool => Span::raw(if c.value == "true" { "yes" } else { "no" }),
                _ if c.value.is_empty() => empty(c.hint()),
                _ => Span::raw(c.value.clone()),
            };
            field(true, "Value", v)
        }
        Form::Case(i) => field(true, "Case sensitive", Span::raw(if r.conditions[i].case_sensitive { "yes" } else { "no" })),
        Form::Remove(_) => Row::new("  Remove condition", ""),
        Form::Add => Row::new("Add condition", ""),
        Form::Sort => {
            let v = r.sort.map_or("Album order", |s| rules::FIELDS[s].label);
            field(false, "Sort by", Span::raw(v))
        }
        Form::Direction => field(false, "Order", Span::raw(r.direction(r.desc))),
        Form::Limit => {
            let v = r.limit.map_or("all tracks".to_string(), |l| format!("{l} tracks at most"));
            field(false, "Keep", Span::raw(v))
        }
        Form::Save => Row::new("Save", ""),
        Form::Cancel => Row::new("Cancel", ""),
    }
}

const HELP: &[(&str, &str)] = &[
    ("1 2 3 4 5, Tab", "queue, browse, search, playlists, clock"),
    ("↑ ↓ j k", "move"),
    ("PgUp PgDn g G", "page, top, bottom"),
    ("Enter", "play / open / edit"),
    ("Space", "add to the queue"),
    ("a", "add to the queue or a playlist …"),
    ("F", "favorite / unfavorite the track"),
    (",", "sort the list (key, then order) …"),
    ("h l", "folder up / in, playlist columns"),
    ("p  s", "play-pause, stop"),
    ("<  >", "previous, next"),
    ("b  f", "seek -5 s, +5 s"),
    ("← →  -  +", "volume"),
    ("r z y R", "repeat, random, single, consume"),
    ("o", "go to the playing track; in playlists, the next one holding it"),
    ("i", "everything about the track (or the playing one)"),
    (".", "lyrics, live for the playing track"),
    ("3 on 3", "reset the search"),
    ("y on 3", "search"),
    ("⌫ d Del", "remove from the queue (asks for the playing track)"),
    ("K J, Shift ↑↓", "move in the queue"),
    ("c  C  Z", "clear the queue, all but the cursor's track, shuffle"),
    ("m", "playlist menu: play, rename, delete …"),
    ("N  e", "new rule-based playlist, edit rules"),
    ("S", "save the queue as a playlist"),
    ("d", "delete a playlist / remove a track"),
    ("/  n", "find as you type (Esc goes back), find next"),
    ("u", "update the library"),
    ("\\", "hide / show the header and tabs"),
    ("q", "quit"),
];

fn draw_help(f: &mut Frame) {
    let key_w = HELP.iter().map(|(k, _)| width(k)).max().unwrap_or(0);
    let text_w = HELP.iter().map(|(_, t)| width(t)).max().unwrap_or(0);
    let w = (key_w + text_w + 7) as u16;
    let h = HELP.len() as u16 + 2;
    let area = f.area();
    let rect = Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w.min(area.width),
        height: h.min(area.height),
    };
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(k, t)| Line::from(vec![Span::styled(format!(" {k:<key_w$}   "), BOLD), Span::raw(*t)]))
        .collect();
    f.render_widget(Clear, rect);
    f.render_widget(Paragraph::new(lines).block(Block::bordered().border_style(DIM).title(" keys ")), rect);
}
