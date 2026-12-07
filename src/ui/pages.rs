//! Full-screen pages: track info (`i`), lyrics (`.`) and the clock (tab 5).

use chrono::{DateTime, Local};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use serde_json::Value;
use unicode_width::UnicodeWidthChar;

use super::{DIM, KHAKI, clock, fit, width};
use crate::api::Track;
use crate::app::{App, LyricsState, View};

const ACCENT: Style = Style::new().fg(KHAKI).add_modifier(Modifier::BOLD);

pub fn draw_view(f: &mut Frame, area: Rect, app: &mut App) {
    match &app.view {
        Some(View::Info { track, details }) => {
            let (track, details) = (track.clone(), details.clone());
            draw_info(f, area, app, &track, details.as_ref());
        }
        Some(View::Lyrics { track, .. }) => {
            let track = track.clone();
            draw_lyrics(f, area, app, &track);
        }
        None => {}
    }
}

fn draw_info(f: &mut Frame, area: Rect, app: &mut App, track: &Track, details: Option<&Result<Value, String>>) {
    let [head, body, hints] =
        Layout::vertical([Constraint::Length(3), Constraint::Min(1), Constraint::Length(1)]).areas(area);
    f.render_widget(Paragraph::new(title_lines(track)), head);
    let lines = info_lines(details, body.width as usize);
    let height = body.height as usize;
    app.view_scroll = app.view_scroll.min(lines.len().saturating_sub(height));
    let shown: Vec<Line> = lines.into_iter().skip(app.view_scroll).take(height).collect();
    f.render_widget(Paragraph::new(shown), body);
    f.render_widget(Paragraph::new(Span::styled("Esc back · j k scroll · . lyrics", DIM)), hints);
}

/// Only the lyrics, centered. Live ones keep the sung line in the middle row,
/// from the first line to the last (half a screen of space above and below).
fn draw_lyrics(f: &mut Frame, area: Rect, app: &mut App, track: &Track) {
    let height = area.height as usize;
    let (mut lines, sung) = lyrics_lines(app, track);
    match sung {
        Some(sung) => {
            let top = height / 2;
            lines.splice(0..0, std::iter::repeat_n(Line::default(), top));
            lines.extend(std::iter::repeat_n(Line::default(), height - top));
            // Before the first line, the first line waits in the middle.
            if !app.view_manual {
                app.view_scroll = sung.unwrap_or(0);
            }
        }
        // Short text (or a note) sits in the middle of the screen.
        None if lines.len() < height => {
            let top = (height - lines.len()) / 2;
            lines.splice(0..0, std::iter::repeat_n(Line::default(), top));
        }
        None => {}
    }
    app.view_scroll = app.view_scroll.min(lines.len().saturating_sub(height));
    let shown: Vec<Line> = lines.into_iter().skip(app.view_scroll).take(height).collect();
    f.render_widget(Paragraph::new(shown).alignment(Alignment::Center), area);
}

fn title_lines(t: &Track) -> Vec<Line<'static>> {
    let mut about = t.artists();
    if let Some(album) = t.album.as_deref().filter(|a| !a.is_empty()) {
        about = format!("{about} · {album}");
    }
    vec![Line::styled(t.title(), ACCENT), Line::styled(about, DIM), Line::default()]
}

// ---- lyrics ----

/// The lyrics and, when they play live (synced, this track playing), the line
/// being sung (`None` before the first).
fn lyrics_lines(app: &App, track: &Track) -> (Vec<Line<'static>>, Option<Option<usize>>) {
    let note = |s: &str| (vec![Line::styled(s.to_string(), DIM)], None);
    let lyrics = match app.lyrics.get(&track.id) {
        None | Some(LyricsState::Loading) => return note("Looking for lyrics …"),
        Some(LyricsState::Failed(e)) => return note(&format!("Couldn't get the lyrics: {e}")),
        Some(LyricsState::Ready(l)) if l.is_empty() => return note("No lyrics found"),
        Some(LyricsState::Ready(l)) => l,
    };
    let live = lyrics.synced && app.playing_track().is_some_and(|p| p.id == track.id);
    let sung = if live { lyrics.line_at(app.position_ms()) } else { None };
    let lines = lyrics
        .texts()
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let style = match sung {
                Some(s) if i == s => ACCENT,
                Some(s) if i < s => DIM,
                _ => Style::new(),
            };
            Line::styled(text, style)
        })
        .collect();
    (lines, live.then_some(sung))
}

// ---- track info ----

fn info_lines(details: Option<&Result<Value, String>>, w: usize) -> Vec<Line<'static>> {
    let d = match details {
        None => return vec![Line::styled("Loading …", DIM)],
        Some(Err(e)) => return vec![Line::styled(format!("Couldn't get the track: {e}"), DIM)],
        Some(Ok(d)) => d,
    };
    let rows = info_rows(d);
    let label_w = rows.iter().map(|(l, _)| width(l)).max().unwrap_or(0) + 3;
    let value_w = w.saturating_sub(label_w).max(10);
    let mut lines = Vec::new();
    for (label, value) in rows {
        if label.is_empty() {
            lines.push(Line::default());
            continue;
        }
        for (i, part) in wrap(&value, value_w).into_iter().enumerate() {
            let head = if i == 0 { format!("{label:<label_w$}") } else { " ".repeat(label_w) };
            lines.push(Line::from(vec![Span::styled(head, DIM), Span::raw(part)]));
        }
    }
    lines
}

/// Label and value of every field the track has; an empty label separates groups.
fn info_rows(d: &Value) -> Vec<(&'static str, String)> {
    let s = |k: &str| d[k].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let n = |k: &str| d[k].as_i64();
    let list = |k: &str, fallback: &str| match d[k].as_array() {
        Some(a) if !a.is_empty() => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
        _ => s(fallback),
    };
    let of = |a: Option<i64>, b: Option<i64>| match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} of {b}")),
        (Some(a), None) => Some(a.to_string()),
        _ => None,
    };
    let gain = |k: &str| d[k].as_f64().map(|g| format!("{g:+.2} dB"));
    let replay_gain = match (gain("rg_track_gain"), gain("rg_album_gain")) {
        (None, None) => None,
        (t, a) => Some(
            [t.map(|t| format!("track {t}")), a.map(|a| format!("album {a}"))]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", "),
        ),
    };
    let lyrics = match n("lyrics") {
        Some(2) => "embedded, synced",
        Some(1) => "embedded, plain",
        _ => "not embedded",
    };

    let rows: Vec<(&'static str, Option<String>)> = vec![
        ("Title", s("title")),
        ("Artists", list("artists", "artist")),
        ("Album", s("album")),
        ("Album artists", list("album_artists", "album_artist")),
        ("Genre", s("genre")),
        ("Date", s("date").or_else(|| n("year").map(|y| y.to_string()))),
        ("Track", of(n("track_no"), n("track_total"))),
        ("Disc", of(n("disc_no"), n("disc_total"))),
        ("Length", n("duration_ms").filter(|d| *d > 0).map(clock)),
        ("", Some(String::new())),
        ("Format", format_line(d)),
        ("Size", n("file_size").map(size)),
        ("File", s("path")),
        ("ReplayGain", replay_gain),
        ("Lyrics", Some(lyrics.to_string())),
        ("", Some(String::new())),
        ("Favorite", d["favorite"].as_bool().map(|f| if f { "yes" } else { "no" }.to_string())),
        ("Plays", n("play_count").map(|p| p.to_string())),
        ("Last played", n("last_played").and_then(date)),
        ("Added", n("added_at").and_then(date)),
        ("Updated", n("updated_at").and_then(date)),
        ("", Some(String::new())),
        ("YouTube Music", s("ytm_url")),
        ("Spotify", s("spotify_url")),
        ("YouTube", s("youtube_url")),
        ("MusicBrainz", s("mbid")),
        ("Id", n("id").map(|i| i.to_string())),
        ("Cover", s("cover_id")),
    ];
    let mut out: Vec<(&'static str, String)> =
        rows.into_iter().filter_map(|(l, v)| v.map(|v| (l, v))).collect();
    // No blank first, last or doubled.
    out.dedup_by(|b, a| a.0.is_empty() && b.0.is_empty());
    while out.last().is_some_and(|r| r.0.is_empty()) {
        out.pop();
    }
    out
}

/// "FLAC · 1674 kbps · 96 kHz · 24-bit · stereo"
fn format_line(d: &Value) -> Option<String> {
    let n = |k: &str| d[k].as_i64().filter(|v| *v > 0);
    let parts: Vec<String> = [
        d["codec"].as_str().filter(|c| !c.is_empty()).map(str::to_uppercase),
        n("bitrate").map(|b| format!("{b} kbps")),
        n("sample_rate").map(|r| {
            let khz = r as f64 / 1000.0;
            if khz.fract() == 0.0 { format!("{khz:.0} kHz") } else { format!("{khz:.1} kHz") }
        }),
        n("bit_depth").map(|b| format!("{b}-bit")),
        n("channels").map(|c| match c {
            1 => "mono".to_string(),
            2 => "stereo".to_string(),
            c => format!("{c} channels"),
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn size(bytes: i64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1.0 { format!("{mb:.1} MB") } else { format!("{:.0} KB", bytes as f64 / 1024.0) }
}

fn date(unix: i64) -> Option<String> {
    let t = DateTime::from_timestamp(unix, 0)?.with_timezone(&Local);
    Some(t.format("%-d %b %Y, %H:%M").to_string())
}

/// `s` in pieces of at most `w` columns (paths and links have no spaces to break at).
fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw > w && used > 0 {
            out.push(String::new());
            used = 0;
        }
        out.last_mut().unwrap().push(c);
        used += cw;
    }
    out
}

// ---- clock ----

/// Digits 3 wide and 5 tall; each `#` is drawn two columns wide.
fn glyph(c: char) -> [&'static str; 5] {
    match c {
        '0' => ["###", "# #", "# #", "# #", "###"],
        '1' => ["## ", " # ", " # ", " # ", "###"],
        '2' => ["###", "  #", "###", "#  ", "###"],
        '3' => ["###", "  #", "###", "  #", "###"],
        '4' => ["# #", "# #", "###", "  #", "  #"],
        '5' => ["###", "#  ", "###", "  #", "###"],
        '6' => ["###", "#  ", "###", "# #", "###"],
        '7' => ["###", "  #", "  #", "  #", "  #"],
        '8' => ["###", "# #", "###", "# #", "###"],
        '9' => ["###", "# #", "###", "  #", "###"],
        _ => [" ", "#", " ", "#", " "],
    }
}

fn big(text: &str) -> Vec<String> {
    (0..5)
        .map(|row| {
            text.chars()
                .map(|c| glyph(c)[row].chars().map(|p| if p == '#' { "██" } else { "  " }).collect::<String>())
                .collect::<Vec<_>>()
                .join("  ")
        })
        .collect()
}

pub fn draw_clock(f: &mut Frame, area: Rect, app: &App) {
    let now = Local::now();
    let time = now.format("%H:%M").to_string();
    let w = area.width as usize;

    let mut lines: Vec<Line> = Vec::new();
    let digits = big(&time);
    if digits.iter().all(|d| width(d) <= w) {
        lines.extend(digits.into_iter().map(|d| Line::styled(d, Style::new().fg(KHAKI))));
    } else {
        lines.push(Line::styled(time, ACCENT));
    }
    lines.push(Line::default());
    lines.push(Line::styled(now.format("%A, %-d %B").to_string(), DIM));

    if let Some(t) = app.playing_track() {
        let sung = match app.lyrics.get(&t.id) {
            Some(LyricsState::Ready(l)) => l.line_at(app.position_ms()).map(|i| l.lines[i].text.clone()),
            _ => None,
        };
        lines.push(Line::default());
        lines.push(Line::default());
        lines.push(Line::styled(fit(sung.as_deref().unwrap_or(""), w), Style::new().fg(KHAKI)));
    }

    let top = (area.height as usize).saturating_sub(lines.len()) / 2;
    let rect = Rect { y: area.y + top as u16, height: area.height.saturating_sub(top as u16), ..area };
    f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), rect);
}
