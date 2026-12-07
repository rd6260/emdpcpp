//! What the UI shows and what the keys do.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};

use crate::api::{Api, Lyrics, Playlist, Queue, Status, Track};
use crate::net::{self, Msg, Tx};
use crate::rules::{self, Editor, Kind, Row, Rules};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Queue,
    Browser,
    Search,
    Playlists,
    Clock,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Queue, Tab::Browser, Tab::Search, Tab::Playlists, Tab::Clock];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Queue => "queue",
            Tab::Browser => "browse",
            Tab::Search => "search",
            Tab::Playlists => "playlists",
            Tab::Clock => "clock",
        }
    }
}

/// A full-screen page over the current screen.
pub enum View {
    /// Everything about a track (`i`).
    Info { track: Track, details: Option<Result<Value, String>> },
    /// A track's lyrics (`.`). `follow`: opened on the playing track, so it
    /// moves on to each new one.
    Lyrics { track: Track, follow: bool },
}

pub enum LyricsState {
    Loading,
    Ready(Lyrics),
    Failed(String),
}

/// A list's selected row and first visible row.
#[derive(Default, Clone, Copy)]
pub struct Cursor {
    pub pos: usize,
    pub offset: usize,
}

impl Cursor {
    fn clamp(&mut self, len: usize) {
        self.pos = self.pos.min(len.saturating_sub(1));
    }

    fn step(&mut self, delta: isize, len: usize) {
        self.pos = (self.pos as isize + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
    }
}

pub enum Entry {
    Up,
    Dir(String),
    /// Index into the library.
    File(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SearchMode {
    Contains,
    Regex,
    Exact,
}

impl SearchMode {
    pub fn label(self) -> &'static str {
        match self {
            SearchMode::Contains => "Match if tag contains searched phrase (no regexes)",
            SearchMode::Regex => "Match if tag contains searched phrase (regexes supported)",
            SearchMode::Exact => "Match only if both values are the same",
        }
    }
}

pub const FIELDS: [&str; 8] = ["Any", "Artist", "Album Artist", "Title", "Album", "Filename", "Genre", "Date"];

/// Selectable rows of the search screen before the results: the fields,
/// "Search in", "Search mode", "Search" and "Reset".
pub const SEARCH_ROWS: usize = FIELDS.len() + 4;
pub const ROW_IN: usize = FIELDS.len();
pub const ROW_MODE: usize = FIELDS.len() + 1;
pub const ROW_SEARCH: usize = FIELDS.len() + 2;
pub const ROW_RESET: usize = FIELDS.len() + 3;

pub struct Search {
    pub values: [String; FIELDS.len()],
    pub in_queue: bool,
    pub mode: SearchMode,
    pub results: Option<Vec<Track>>,
    pub cur: Cursor,
}

pub enum PromptKind {
    Field(usize),
    /// Find as you type, from the cursor position when it started.
    Find { origin: usize },
    ClearQueue,
    /// Clear the queue except this entry.
    ClearQueueExcept(i64),
    /// Remove this entry, the one playing, from the queue.
    RemovePlaying(i64),
    /// The name of a new playlist holding these tracks.
    NewPlaylist(Vec<i64>),
    Rename(i64),
    DeletePlaylist(i64, String),
    /// Leave the rule editor without saving.
    Discard,
    RuleName,
    RuleValue(usize),
    RuleLimit,
}

impl PromptKind {
    /// Answered with y or n.
    fn confirm(&self) -> bool {
        matches!(
            self,
            PromptKind::ClearQueue
                | PromptKind::ClearQueueExcept(_)
                | PromptKind::RemovePlaying(_)
                | PromptKind::DeletePlaylist(..)
                | PromptKind::Discard
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    Artist,
    AlbumArtist,
    Album,
    Title,
    Genre,
    Date,
    Filename,
    Length,
    Added,
}

impl SortKey {
    const ALL: [SortKey; 9] = [
        SortKey::Artist,
        SortKey::AlbumArtist,
        SortKey::Album,
        SortKey::Title,
        SortKey::Genre,
        SortKey::Date,
        SortKey::Filename,
        SortKey::Length,
        SortKey::Added,
    ];

    fn label(self) -> &'static str {
        match self {
            SortKey::Artist => "Artist",
            SortKey::AlbumArtist => "Album Artist",
            SortKey::Album => "Album",
            SortKey::Title => "Title",
            SortKey::Genre => "Genre",
            SortKey::Date => "Date",
            SortKey::Filename => "Filename",
            SortKey::Length => "Length",
            SortKey::Added => "Date added",
        }
    }

    /// The two orders this key offers, the usual one first: (label, descending).
    fn orders(self) -> [(&'static str, bool); 2] {
        match self {
            SortKey::Date | SortKey::Added => [("Newest first", true), ("Oldest first", false)],
            SortKey::Length => [("Shortest first", false), ("Longest first", true)],
            _ => [("A to Z", false), ("Z to A", true)],
        }
    }

    /// What tracks are ordered by: this key, then what keeps albums together.
    fn of(self, t: &Track) -> Vec<String> {
        let s = |o: &Option<String>| o.as_deref().unwrap_or("").to_lowercase();
        let n = |o: Option<i64>| format!("{:012}", o.unwrap_or(0));
        let date = t.date.clone().filter(|d| !d.is_empty()).or(t.year.map(|y| y.to_string())).unwrap_or_default();
        let album_artist = t.album_artist.clone().filter(|a| !a.is_empty()).or(t.artist.clone());
        let (album, disc, track, title) = (s(&t.album), n(t.disc_no), n(t.track_no), t.title().to_lowercase());
        match self {
            SortKey::Artist => vec![t.artists().to_lowercase(), date, album, disc, track, title],
            SortKey::AlbumArtist => vec![s(&album_artist), date, album, disc, track, title],
            SortKey::Album => vec![album, s(&album_artist), disc, track, title],
            SortKey::Title => vec![title, t.artists().to_lowercase()],
            SortKey::Genre => vec![s(&t.genre), t.artists().to_lowercase(), date, album, disc, track],
            SortKey::Date => vec![date, album, disc, track],
            SortKey::Filename => vec![t.path.to_lowercase()],
            SortKey::Length => vec![n(t.duration_ms), title],
            SortKey::Added => vec![n(t.added_at), t.path.to_lowercase()],
        }
    }
}

/// How songs are sorted; the browser's is remembered across runs.
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sort {
    pub by: SortKey,
    pub desc: bool,
}

impl Sort {
    fn arrange(self, tracks: &mut [Track]) {
        if self.desc {
            tracks.sort_by_cached_key(|t| std::cmp::Reverse(self.by.of(t)));
        } else {
            tracks.sort_by_cached_key(|t| self.by.of(t));
        }
    }

    fn label(self) -> String {
        let order = self.by.orders().iter().find(|o| o.1 == self.desc).map_or("", |o| o.0);
        format!("{}, {}", self.by.label().to_lowercase(), order.to_lowercase())
    }
}

fn sorts_path() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_STATE_HOME")
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state")))?;
    Some(dir.join("emdpcpp/sort.json"))
}

fn load_sorts() -> HashMap<String, Sort> {
    sorts_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<HashMap<String, Sort>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(tab, _)| tab == Tab::Browser.name())
        .collect()
}

#[derive(Clone)]
pub enum MenuAction {
    Queue,
    NewPlaylist,
    Playlist(i64, String),
    /// A sort key was picked: now its order.
    SortBy(SortKey),
    SortOrder(Sort),
    Cancel,
    // A playlist's actions.
    Play(i64),
    Shuffle(i64),
    Enqueue(i64),
    EditRules(i64),
    Rename(i64),
    Delete(i64),
    NewRules,
    SaveQueue,
    // The rule editor's choices.
    RuleField(usize, usize),
    RuleOp(usize, rules::Op),
    RuleSort(Option<usize>),
}

/// A popup list of choices; `None` items are separators.
pub struct Menu {
    pub title: String,
    pub items: Vec<Option<(String, MenuAction)>>,
    pub cur: usize,
    pub offset: usize,
    /// The tracks being added, and how to name them.
    ids: Vec<i64>,
    what: String,
}

impl Menu {
    fn new(title: &str, items: Vec<Option<(String, MenuAction)>>, ids: Vec<i64>, what: String) -> Self {
        let cur = items.iter().position(Option::is_some).unwrap_or(0);
        Self { title: title.into(), items, cur, offset: 0, ids, what }
    }

    /// Moves over `delta` choices, skipping separators.
    fn step(&mut self, delta: isize) {
        let mut left = delta.unsigned_abs();
        let mut i = self.cur as isize;
        while left > 0 {
            i += delta.signum();
            if i < 0 || i as usize >= self.items.len() {
                return;
            }
            if self.items[i as usize].is_some() {
                self.cur = i as usize;
                left -= 1;
            }
        }
    }
}

/// The id of the "Favorites" entry at the top of the playlists.
pub const FAVORITES: i64 = -1;

pub struct Prompt {
    pub label: String,
    pub text: String,
    pub kind: PromptKind,
}

pub struct App {
    api: Api,
    tx: Tx,
    pub address: String,
    pub tab: Tab,
    pub connected: bool,
    pub status: Option<Status>,
    status_at: Instant,

    pub queue: Queue,
    pub queue_cur: Cursor,
    /// The queue cursor goes to this entry (the new playing track) once it is in the queue.
    follow_qid: Option<i64>,
    /// Center the queue list at its next draw.
    pub center_queue: bool,

    /// Every track, by path.
    pub library: Vec<Track>,
    /// The browsed folder: "" or "a/b/".
    pub dir: String,
    /// Scroll the list so its cursor is in the middle, at the next draw.
    pub center: bool,
    /// `o` on the playlists waits for their contents.
    find_pending: bool,
    pub entries: Vec<Entry>,
    pub browser_cur: Cursor,
    dir_stack: Vec<usize>,

    pub search: Search,

    pub playlists: Vec<Playlist>,
    pub playlist_cur: Cursor,
    pub contents: HashMap<i64, Vec<Track>>,
    loading: HashSet<i64>,
    pub content_cur: Cursor,
    /// The playlist's contents have the focus.
    pub in_content: bool,

    pub message: Option<(String, Instant)>,
    pub prompt: Option<Prompt>,
    pub menu: Option<Menu>,
    /// The rule editor, over the playlists screen.
    pub editor: Option<Editor>,
    /// Put the cursor on this playlist once the list is in.
    select_playlist: Option<String>,
    find: Option<String>,
    /// How the browser orders files (None: by path), and reversed.
    /// Each screen's sort, by screen name.
    sorts: HashMap<String, Sort>,
    pub help: bool,
    /// `\`: hide the header and the tab list for a bare view.
    pub bare: bool,
    pub view: Option<View>,
    /// First visible line of the page.
    pub view_scroll: usize,
    /// Scrolled by hand: the lyrics page stops keeping the sung line in the middle.
    pub view_manual: bool,
    /// Lyrics by track id, for the lyrics page and the clock.
    pub lyrics: HashMap<i64, LyricsState>,
    /// The clock screen has no list.
    no_cursor: Cursor,
    /// Rows the main area shows, for paging.
    pub page: usize,
    pub quit: bool,
}

impl App {
    pub fn new(api: Api, tx: Tx) -> Self {
        Self {
            address: api.address(),
            api,
            tx,
            tab: Tab::Queue,
            connected: false,
            status: None,
            status_at: Instant::now(),
            queue: Queue::default(),
            queue_cur: Cursor::default(),
            follow_qid: None,
            center_queue: false,
            library: Vec::new(),
            dir: String::new(),
            center: false,
            find_pending: false,
            entries: Vec::new(),
            browser_cur: Cursor::default(),
            dir_stack: Vec::new(),
            search: Search {
                values: Default::default(),
                in_queue: false,
                mode: SearchMode::Contains,
                results: None,
                cur: Cursor::default(),
            },
            playlists: Vec::new(),
            playlist_cur: Cursor::default(),
            contents: HashMap::new(),
            loading: HashSet::new(),
            content_cur: Cursor::default(),
            in_content: false,
            message: None,
            prompt: None,
            menu: None,
            editor: None,
            select_playlist: None,
            find: None,
            sorts: load_sorts(),
            help: false,
            bare: false,
            view: None,
            view_scroll: 0,
            view_manual: false,
            lyrics: HashMap::new(),
            no_cursor: Cursor::default(),
            page: 20,
            quit: false,
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), Instant::now()));
    }

    /// The playing position now, estimated from the last status.
    pub fn position_ms(&self) -> i64 {
        let Some(s) = &self.status else { return 0 };
        let pos = s.position_ms.unwrap_or(0);
        let pos = if s.state == "play" { pos + self.status_at.elapsed().as_millis() as i64 } else { pos };
        match s.duration_ms {
            Some(d) if d > 0 => pos.min(d),
            _ => pos,
        }
    }

    pub fn playing_qid(&self) -> Option<i64> {
        self.status.as_ref().filter(|s| s.state != "stop" || s.track.is_some()).and_then(|s| s.qid)
    }

    // ---- messages from the background ----

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Connected(c) => {
                self.connected = c;
                if !c {
                    self.say(format!("Lost the connection to {}, reconnecting …", self.address));
                }
            }
            Msg::Status(s) => {
                let before = self.playing_qid();
                let track_before = self.playing_track().map(|t| t.id);
                self.status = Some(s);
                self.status_at = Instant::now();
                let now = self.playing_qid();
                if now.is_some() && now != before {
                    self.follow_qid = now;
                    self.follow_playing();
                }
                if self.playing_track().map(|t| t.id) != track_before {
                    self.track_changed();
                }
            }
            Msg::Queue(q) => {
                self.queue = q;
                // Hearts follow the favorites list we know of.
                if let Some(fav) = self.contents.get(&FAVORITES) {
                    let ids: HashSet<i64> = fav.iter().map(|t| t.id).collect();
                    for t in &mut self.queue.items {
                        t.favorite = ids.contains(&t.id);
                    }
                }
                self.queue_cur.clamp(self.queue.items.len());
                self.follow_playing();
            }
            Msg::Library(mut tracks) => {
                tracks.sort_by_cached_key(|t| t.path.to_lowercase());
                self.library = tracks;
                self.rebuild_browser();
            }
            Msg::Playlists(p) => {
                self.playlists = p;
                self.playlists.sort_by_cached_key(|p| p.name.to_lowercase());
                self.playlists.insert(0, Playlist { id: FAVORITES, name: "Favorites".into(), ..Default::default() });
                if let Some(name) = self.select_playlist.take() {
                    if let Some(i) = self.playlists.iter().position(|p| p.name == name) {
                        self.playlist_cur.pos = i;
                        self.in_content = false;
                    } else {
                        self.select_playlist = Some(name);
                    }
                }
                // Favourites come by their own event.
                self.contents.retain(|id, _| *id == FAVORITES);
                self.loading.retain(|id| *id == FAVORITES);
                self.playlist_cur.clamp(self.playlists.len());
                self.load_content();
            }
            Msg::PlaylistTracks(id, tracks) => {
                if id == FAVORITES {
                    let ids: HashSet<i64> = tracks.iter().map(|t| t.id).collect();
                    self.mark_favorites(|id| ids.contains(&id));
                }
                self.loading.remove(&id);
                self.contents.insert(id, tracks);
                if let Some(c) = self.current_content() {
                    let len = c.len();
                    self.content_cur.clamp(len);
                }
                if self.find_pending && self.playlists.iter().all(|p| self.contents.contains_key(&p.id)) {
                    self.find_pending = false;
                    self.next_in_playlists();
                }
            }
            Msg::Preview(generation, res) => {
                if let Some(e) = &mut self.editor
                    && e.generation == generation
                {
                    match res {
                        Ok(p) => {
                            e.preview = Some(p);
                            e.error = None;
                        }
                        Err(err) => e.error = Some(err),
                    }
                }
            }
            Msg::RulesSaved(name) => {
                self.editor = None;
                self.say(format!("Saved {name}"));
                self.tab = Tab::Playlists;
                self.select_playlist = Some(name);
                net::fetch_playlists(&self.api, &self.tx);
            }
            Msg::TrackInfo(id, res) => {
                if let Some(View::Info { track, details }) = &mut self.view
                    && track.id == id
                {
                    *details = Some(res);
                }
            }
            Msg::Lyrics(id, res) => {
                let state = match res {
                    Ok(l) => LyricsState::Ready(l),
                    Err(e) => LyricsState::Failed(e),
                };
                self.lyrics.insert(id, state);
            }
            Msg::Info(text) => self.say(text),
            Msg::Error(text) => self.say(format!("Error: {text}")),
        }
    }

    // ---- browser ----

    fn rebuild_browser(&mut self) {
        let mut dirs = BTreeMap::new();
        let mut files = Vec::new();
        for (i, t) in self.library.iter().enumerate() {
            if let Some(rest) = t.path.strip_prefix(self.dir.as_str()) {
                match rest.split_once('/') {
                    Some((d, _)) => {
                        dirs.entry(d.to_lowercase()).or_insert_with(|| d.to_string());
                    }
                    None => files.push(i),
                }
            }
        }
        if dirs.is_empty() && files.is_empty() && !self.dir.is_empty() {
            // The folder is gone.
            self.dir.clear();
            self.dir_stack.clear();
            return self.rebuild_browser();
        }
        if let Some(sort) = self.sorts.get(Tab::Browser.name()) {
            let key = |i: &usize| sort.by.of(&self.library[*i]);
            if sort.desc {
                files.sort_by_cached_key(|i| std::cmp::Reverse(key(i)));
            } else {
                files.sort_by_cached_key(key);
            }
        }
        self.entries = (!self.dir.is_empty()).then_some(Entry::Up).into_iter().collect();
        self.entries.extend(dirs.into_values().map(Entry::Dir));
        self.entries.extend(files.into_iter().map(Entry::File));
        self.browser_cur.clamp(self.entries.len());
    }

    fn enter_dir(&mut self, name: &str) {
        self.dir_stack.push(self.browser_cur.pos);
        self.dir = format!("{}{name}/", self.dir);
        self.browser_cur = Cursor::default();
        self.rebuild_browser();
    }

    fn leave_dir(&mut self) {
        if self.dir.is_empty() {
            return;
        }
        let trimmed = self.dir.trim_end_matches('/');
        let (parent, name) = match trimmed.rsplit_once('/') {
            Some((p, n)) => (format!("{p}/"), n.to_string()),
            None => (String::new(), trimmed.to_string()),
        };
        self.dir = parent;
        self.rebuild_browser();
        let back = self.entries.iter().position(|e| matches!(e, Entry::Dir(d) if *d == name));
        let pos = back.or(self.dir_stack.pop()).unwrap_or(0);
        self.dir_stack.pop();
        self.browser_cur = Cursor { pos, offset: 0 };
        self.browser_cur.clamp(self.entries.len());
    }

    /// Moves to the next place, among all playlists, that holds the playing
    /// track, loading the playlists' contents first if needed.
    fn next_in_playlists(&mut self) {
        let Some(track) = self.status.as_ref().and_then(|s| s.track.as_ref()).map(|t| t.id) else {
            return self.say("Nothing is playing");
        };
        let missing: Vec<i64> =
            self.playlists.iter().map(|p| p.id).filter(|id| !self.contents.contains_key(id)).collect();
        if !missing.is_empty() {
            for id in missing {
                self.loading.insert(id);
                if id == FAVORITES {
                    net::fetch_favorites(&self.api, &self.tx);
                } else {
                    net::fetch_playlist(&self.api, &self.tx, id);
                }
            }
            self.find_pending = true;
            return self.say("Looking through the playlists …");
        }
        let spots: Vec<(usize, usize)> = self
            .playlists
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                let c = &self.contents[&p.id];
                c.iter().enumerate().filter(|(_, t)| t.id == track).map(move |(ti, _)| (pi, ti))
            })
            .collect();
        if spots.is_empty() {
            return self.say("The playing track isn't in any playlist");
        }
        let here = (self.playlist_cur.pos, if self.in_content { self.content_cur.pos as isize } else { -1 });
        let n = spots.iter().position(|&(p, t)| (p, t as isize) > here).unwrap_or(0);
        let (p, t) = spots[n];
        self.playlist_cur.pos = p;
        self.content_cur = Cursor { pos: t, offset: 0 };
        self.in_content = true;
        self.center = true;
        let msg = format!("In {} ({} of {})", self.playlists[p].name, n + 1, spots.len());
        self.say(msg);
    }

    fn reset_search(&mut self) {
        self.search.values = Default::default();
        self.search.results = None;
        self.search.cur = Cursor::default();
    }

    /// The track the player is on (playing, paused or stopped on it).
    pub fn playing_track(&self) -> Option<&Track> {
        self.status.as_ref().filter(|_| self.connected)?.track.as_ref()
    }

    /// Fetches a track's lyrics unless they are known or on their way.
    fn want_lyrics(&mut self, id: i64) {
        if matches!(self.lyrics.get(&id), None | Some(LyricsState::Failed(_))) {
            self.lyrics.insert(id, LyricsState::Loading);
            net::fetch_lyrics(&self.api, &self.tx, id);
        }
    }

    /// A new track is playing: the lyrics page (if it follows) and the clock move to it.
    fn track_changed(&mut self) {
        let Some(t) = self.playing_track().cloned() else { return };
        if let Some(View::Lyrics { track, follow: true }) = &mut self.view {
            *track = t.clone();
            self.view_scroll = 0;
            self.view_manual = false;
            self.want_lyrics(t.id);
        }
        if self.tab == Tab::Clock {
            self.want_lyrics(t.id);
        }
    }

    fn set_tab(&mut self, tab: Tab) {
        self.view = None;
        self.tab = tab;
        if tab == Tab::Clock
            && let Some(id) = self.playing_track().map(|t| t.id)
        {
            self.want_lyrics(id);
        }
    }

    fn open_view(&mut self, view: View) {
        match &view {
            View::Info { track, .. } => net::fetch_track_info(&self.api, &self.tx, track.id),
            View::Lyrics { track, .. } => {
                let id = track.id;
                self.want_lyrics(id);
            }
        }
        self.view = Some(view);
        self.view_scroll = 0;
        self.view_manual = false;
    }

    /// `i`: everything about the track under the cursor (or the playing one).
    fn open_info(&mut self, track: Option<Track>) {
        match track.or_else(|| self.current_track()) {
            Some(track) => self.open_view(View::Info { track, details: None }),
            None => self.say("No track here"),
        }
    }

    /// `.`: the lyrics of the track under the cursor (or the playing one).
    fn open_lyrics(&mut self, track: Option<Track>) {
        match track.or_else(|| self.current_track()) {
            Some(track) => {
                let follow = self.playing_track().is_some_and(|p| p.id == track.id);
                self.open_view(View::Lyrics { track, follow });
            }
            None => self.say("No track here"),
        }
    }

    /// Keys of an open page; true if handled.
    fn view_key(&mut self, code: KeyCode) -> bool {
        let page = self.page.max(1);
        let (is_info, track) = match &self.view {
            Some(View::Info { track, .. }) => (true, track.clone()),
            Some(View::Lyrics { track, .. }) => (false, track.clone()),
            None => return false,
        };
        let scroll = |app: &mut App, to: usize| {
            app.view_scroll = to;
            app.view_manual = true;
        };
        match code {
            KeyCode::Esc | KeyCode::Backspace => self.view = None,
            KeyCode::Char('i') if is_info => self.view = None,
            KeyCode::Char('.') if !is_info => self.view = None,
            KeyCode::Char('i') => self.open_info(Some(track)),
            KeyCode::Char('.') => self.open_lyrics(Some(track)),
            KeyCode::Up | KeyCode::Char('k') => scroll(self, self.view_scroll.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => scroll(self, self.view_scroll + 1),
            KeyCode::PageUp => scroll(self, self.view_scroll.saturating_sub(page)),
            KeyCode::PageDown => scroll(self, self.view_scroll + page),
            KeyCode::Home | KeyCode::Char('g') => scroll(self, 0),
            KeyCode::End | KeyCode::Char('G') => scroll(self, usize::MAX / 2),
            // Back to the line being sung.
            KeyCode::Char('o') => self.view_manual = false,
            _ => return false,
        }
        true
    }

    /// On a song change, the queue cursor moves to the new track, centered as
    /// `o` does. Waits for the queue if the track isn't in it yet.
    fn follow_playing(&mut self) {
        let Some(qid) = self.follow_qid else { return };
        if let Some(i) = self.queue.items.iter().position(|t| t.qid == Some(qid)) {
            self.queue_cur.pos = i;
            self.center_queue = true;
            self.follow_qid = None;
        }
    }

    /// Puts the cursor on the playing track: in the queue, or in the
    /// browser (opening its folder). Elsewhere it does nothing.
    fn go_to_playing(&mut self) {
        match self.tab {
            Tab::Queue => {
                let qid = self.playing_qid();
                match self.queue.items.iter().position(|t| t.qid.is_some() && t.qid == qid) {
                    Some(i) => {
                        self.queue_cur.pos = i;
                        self.center = true;
                    }
                    None => self.say("Nothing is playing"),
                }
            }
            Tab::Browser => {
                let Some(t) = self.status.as_ref().and_then(|s| s.track.as_ref()) else {
                    return self.say("Nothing is playing");
                };
                let Some(i) = self.library.iter().position(|l| l.id == t.id) else {
                    return self.say("The playing track isn't in the library");
                };
                let path = self.library[i].path.clone();
                self.dir = path.rsplit_once('/').map_or(String::new(), |(d, _)| format!("{d}/"));
                self.dir_stack.clear();
                self.rebuild_browser();
                let pos = self.entries.iter().position(|e| matches!(e, Entry::File(f) if *f == i)).unwrap_or(0);
                self.browser_cur = Cursor { pos, offset: 0 };
                self.center = true;
            }
            Tab::Playlists if self.editor.is_none() => self.next_in_playlists(),
            _ => {}
        }
    }

    fn tracks_in(&self, dir: &str) -> Vec<i64> {
        let prefix = format!("{}{dir}/", self.dir);
        self.library.iter().filter(|t| t.path.starts_with(&prefix)).map(|t| t.id).collect()
    }

    // ---- playlists ----

    pub fn current_playlist(&self) -> Option<&Playlist> {
        self.playlists.get(self.playlist_cur.pos)
    }

    pub fn current_content(&self) -> Option<&Vec<Track>> {
        self.current_playlist().and_then(|p| self.contents.get(&p.id))
    }

    fn load_content(&mut self) {
        if let Some(id) = self.current_playlist().map(|p| p.id)
            && !self.contents.contains_key(&id)
            && self.loading.insert(id)
        {
            if id == FAVORITES {
                net::fetch_favorites(&self.api, &self.tx);
            } else {
                net::fetch_playlist(&self.api, &self.tx, id);
            }
        }
    }

    /// Sets the favourite flag of every copy of track `id`.
    fn set_favorite(&mut self, id: i64, on: bool) {
        self.for_each_track(|t| {
            if t.id == id {
                t.favorite = on;
            }
        });
    }

    /// Sets every copy of the tracks' favourite flags.
    fn mark_favorites(&mut self, is_favorite: impl Fn(i64) -> bool) {
        self.for_each_track(|t| t.favorite = is_favorite(t.id));
    }

    /// Every track the app keeps, but the favourites list itself.
    fn for_each_track(&mut self, mut f: impl FnMut(&mut Track)) {
        let lists = self
            .library
            .iter_mut()
            .chain(self.queue.items.iter_mut())
            .chain(self.search.results.iter_mut().flatten())
            .chain(self.contents.iter_mut().filter(|(id, _)| **id != FAVORITES).flat_map(|(_, c)| c.iter_mut()))
            .chain(self.status.iter_mut().filter_map(|s| s.track.as_mut()));
        for t in lists {
            f(t);
        }
    }

    /// The track under the cursor, or else the playing one.
    fn current_track(&self) -> Option<Track> {
        let under = match self.tab {
            Tab::Queue => self.queue.items.get(self.queue_cur.pos).cloned(),
            Tab::Browser => match self.entries.get(self.browser_cur.pos) {
                Some(Entry::File(i)) => self.library.get(*i).cloned(),
                _ => None,
            },
            Tab::Search => self
                .search
                .cur
                .pos
                .checked_sub(SEARCH_ROWS)
                .and_then(|i| self.search.results.as_ref()?.get(i).cloned()),
            Tab::Playlists if self.in_content => self.current_content().and_then(|c| c.get(self.content_cur.pos).cloned()),
            Tab::Playlists | Tab::Clock => None,
        };
        under.or_else(|| self.status.as_ref()?.track.clone())
    }

    /// Favourites the track under the cursor, or un-favourites it.
    fn toggle_favorite(&mut self) {
        let Some(t) = self.current_track() else { return self.say("No track here") };
        let on = !t.favorite;
        let (id, title) = (t.id, t.title());
        self.set_favorite(id, on);
        if let Some(c) = self.contents.get_mut(&FAVORITES) {
            if on {
                let mut t = t.clone();
                t.favorite = true;
                c.insert(0, t);
            } else {
                c.retain(|x| x.id != id);
            }
            let len = c.len();
            if self.current_playlist().is_some_and(|p| p.id == FAVORITES) {
                self.content_cur.clamp(len);
                if len == 0 {
                    self.in_content = false;
                }
            }
        }
        let (method, msg) = if on { ("PUT", format!("♥ {title}")) } else { ("DELETE", format!("Unfavorited {title}")) };
        net::command(&self.api, &self.tx, method, format!("tracks/{id}/favorite"), json!({}), Some(msg));
    }

    // ---- commands ----

    fn player(&self, path: &'static str, body: serde_json::Value) {
        net::player(&self.api, &self.tx, path, body, None);
    }

    /// Plays the track: its queue entry if queued, otherwise added at the end.
    fn play_track(&mut self, t: &Track) {
        match self.queue.items.iter().find(|q| q.id == t.id).and_then(|q| q.qid) {
            Some(qid) => self.player("player/play", json!({ "qid": qid })),
            None => net::command(
                &self.api,
                &self.tx,
                "POST",
                "queue/add",
                json!({ "track_ids": [t.id], "play": true }),
                None,
            ),
        }
    }

    fn add_tracks(&mut self, ids: Vec<i64>, what: String) {
        if ids.is_empty() {
            return self.say("Nothing to add");
        }
        net::command(&self.api, &self.tx, "POST", "queue/add", json!({ "track_ids": ids }), Some(format!("Added {what}")));
    }

    fn toggle_mode(&self, mode: &str) {
        let Some(s) = &self.status else { return };
        let (now, label) = match mode {
            "repeat" => (s.repeat, "Repeat"),
            "random" => (s.random, "Random"),
            "single" => (s.single, "Single"),
            _ => (s.consume, "Consume"),
        };
        let next = !now;
        let msg = format!("{label} mode is {}", if next { "on" } else { "off" });
        net::player(&self.api, &self.tx, "player/mode", json!({ mode: next }), Some(msg));
    }

    fn seek(&mut self, delta_ms: i64) {
        if self.status.as_ref().is_some_and(|s| s.track.is_some()) {
            let to = (self.position_ms() + delta_ms).max(0);
            self.player("player/seek", json!({ "position_ms": to }));
        }
    }

    // ---- lists ----

    fn list_len(&self) -> usize {
        match self.tab {
            Tab::Queue => self.queue.items.len(),
            Tab::Browser => self.entries.len(),
            Tab::Search => SEARCH_ROWS + self.search.results.as_ref().map_or(0, Vec::len),
            Tab::Playlists if self.in_content => self.current_content().map_or(0, Vec::len),
            Tab::Playlists => self.playlists.len(),
            Tab::Clock => 0,
        }
    }

    fn cursor(&mut self) -> &mut Cursor {
        match self.tab {
            Tab::Queue => &mut self.queue_cur,
            Tab::Browser => &mut self.browser_cur,
            Tab::Search => &mut self.search.cur,
            Tab::Playlists if self.in_content => &mut self.content_cur,
            Tab::Playlists => &mut self.playlist_cur,
            Tab::Clock => &mut self.no_cursor,
        }
    }

    fn step(&mut self, delta: isize) {
        let len = self.list_len();
        let before = self.playlist_cur.pos;
        self.cursor().step(delta, len);
        if self.tab == Tab::Playlists && !self.in_content && self.playlist_cur.pos != before {
            self.content_cur = Cursor::default();
            self.load_content();
        }
    }

    /// Text of each row of the focused list, for finding.
    fn row_texts(&self) -> Vec<String> {
        let track = |t: &Track| format!("{} {} {}", t.artists(), t.title(), t.album.as_deref().unwrap_or(""));
        match self.tab {
            Tab::Queue => self.queue.items.iter().map(track).collect(),
            Tab::Browser => self
                .entries
                .iter()
                .map(|e| match e {
                    Entry::Up => String::new(),
                    Entry::Dir(d) => d.clone(),
                    Entry::File(i) => track(&self.library[*i]),
                })
                .collect(),
            Tab::Search => {
                let mut rows: Vec<String> = (0..SEARCH_ROWS).map(|_| String::new()).collect();
                rows.extend(self.search.results.iter().flatten().map(track));
                rows
            }
            Tab::Playlists if self.in_content => self.current_content().into_iter().flatten().map(track).collect(),
            Tab::Playlists => self.playlists.iter().map(|p| p.name.clone()).collect(),
            Tab::Clock => Vec::new(),
        }
    }

    fn find_next(&mut self) {
        let start = self.cursor().pos;
        self.find_from(start, false);
    }

    /// Moves to the first row matching `find` after `start` (or at it, if
    /// `inclusive`), wrapping around.
    fn find_from(&mut self, start: usize, inclusive: bool) {
        let Some(needle) = self.find.clone().filter(|n| !n.is_empty()) else { return };
        let needle = needle.to_lowercase();
        let rows = self.row_texts();
        let n = rows.len();
        let first = if inclusive { 0 } else { 1 };
        let hit = (first..first + n).map(|i| (start + i) % n).find(|&i| rows[i].to_lowercase().contains(&needle));
        match hit {
            Some(i) => {
                let delta = i as isize - self.cursor().pos as isize;
                self.step(delta);
                // Show the match in the middle of the list (as far as the list allows).
                self.center = true;
            }
            None => self.say(format!("Not found: {needle}")),
        }
    }

    /// Find as you type: the first match from where the find started.
    fn find_live(&mut self, origin: usize, text: &str) {
        self.find = Some(text.to_string());
        if text.is_empty() {
            let delta = origin as isize - self.cursor().pos as isize;
            return self.step(delta);
        }
        self.find_from(origin, true);
    }

    // ---- keys ----

    pub fn on_event(&mut self, ev: Event) {
        if let Event::Key(k) = ev
            && k.kind != KeyEventKind::Release
        {
            self.on_key(k);
        }
    }

    fn on_key(&mut self, k: KeyEvent) {
        if self.prompt.is_some() {
            return self.prompt_key(k);
        }
        if self.menu.is_some() {
            return self.menu_key(k);
        }
        if self.editor.is_some() && self.editor_key(k) {
            return;
        }
        if self.help {
            self.help = false;
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let page = self.page.max(1) as isize;
        if ctrl {
            match k.code {
                KeyCode::Char('c') => self.quit = true,
                KeyCode::Char('u') => self.step(-page / 2),
                KeyCode::Char('d') => self.step(page / 2),
                _ => {}
            }
            return;
        }
        if self.view.is_some() {
            if self.view_key(k.code) {
                return;
            }
            // Over a page, only player and screen keys work.
            let passes = matches!(
                k.code,
                KeyCode::Char('p' | 's' | '>' | '<' | 'f' | 'b' | '+' | '=' | '-' | 'r' | 'z' | 'y' | 'R' | 'q' | '?' | '1'..='5')
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Tab
                    | KeyCode::BackTab
            );
            if !passes {
                return;
            }
        } else if self.tab_key(k.code, shift) {
            return;
        }
        let tabs = Tab::ALL.len();
        match k.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('3') if self.tab == Tab::Search && self.view.is_none() => self.reset_search(),
            KeyCode::Char(c @ '1'..='5') => self.set_tab(Tab::ALL[c as usize - '1' as usize]),
            KeyCode::Tab => self.set_tab(Tab::ALL[(self.tab as usize + 1) % tabs]),
            KeyCode::BackTab => self.set_tab(Tab::ALL[(self.tab as usize + tabs - 1) % tabs]),
            KeyCode::Char('i') => self.open_info(None),
            KeyCode::Char('.') => self.open_lyrics(None),
            KeyCode::Char('p') => self.player("player/toggle", json!({})),
            KeyCode::Char('s') => self.player("player/stop", json!({})),
            KeyCode::Char('>') => self.player("player/next", json!({})),
            KeyCode::Char('<') => self.player("player/previous", json!({})),
            KeyCode::Char('f') => self.seek(5_000),
            KeyCode::Char('b') => self.seek(-5_000),
            KeyCode::Right | KeyCode::Char('+' | '=') => self.player("player/volume", json!({ "delta": 5 })),
            KeyCode::Left | KeyCode::Char('-') => self.player("player/volume", json!({ "delta": -5 })),
            KeyCode::Char('r') => self.toggle_mode("repeat"),
            KeyCode::Char('z') => self.toggle_mode("random"),
            KeyCode::Char('y') => self.toggle_mode("single"),
            KeyCode::Char('R') => self.toggle_mode("consume"),
            KeyCode::Char('u') => net::command(
                &self.api,
                &self.tx,
                "POST",
                "library/scan",
                json!({}),
                Some("Updating the library …".into()),
            ),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('\\') => self.bare = !self.bare,
            KeyCode::Char('a') => self.open_add_menu(),
            KeyCode::Char('F') => self.toggle_favorite(),
            KeyCode::Char(',') if self.tab != Tab::Clock => self.open_sort_menu(None),
            KeyCode::Char('/') => {
                let origin = self.cursor().pos;
                self.prompt = Some(Prompt { label: "Find".into(), text: String::new(), kind: PromptKind::Find { origin } })
            }
            KeyCode::Char('n') => self.find_next(),
            KeyCode::Char('o') => self.go_to_playing(),
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            KeyCode::PageUp => self.step(-page),
            KeyCode::PageDown => self.step(page),
            KeyCode::Home | KeyCode::Char('g') => self.step(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => self.step(isize::MAX / 2),
            _ => {}
        }
    }

    /// Keys of the current screen; true if handled.
    fn tab_key(&mut self, code: KeyCode, shift: bool) -> bool {
        match self.tab {
            Tab::Queue => self.queue_key(code, shift),
            Tab::Browser => self.browser_key(code),
            Tab::Search => self.search_key(code),
            Tab::Playlists => self.playlists_key(code),
            Tab::Clock => false,
        }
    }

    fn queue_key(&mut self, code: KeyCode, shift: bool) -> bool {
        let pos = self.queue_cur.pos;
        let qid = self.queue.items.get(pos).and_then(|t| t.qid);
        match code {
            KeyCode::Enter => {
                if let Some(qid) = qid {
                    self.player("player/play", json!({ "qid": qid }));
                }
            }
            // Removing the track that's playing asks first.
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('d') => match qid {
                Some(qid) if Some(qid) == self.playing_qid() => {
                    self.prompt = Some(Prompt {
                        label: "Remove the playing track from the queue? [y/n]".into(),
                        text: String::new(),
                        kind: PromptKind::RemovePlaying(qid),
                    })
                }
                Some(qid) => net::command(&self.api, &self.tx, "DELETE", "queue", json!({ "qids": [qid] }), None),
                None => {}
            },
            KeyCode::Char('c') => {
                self.prompt = Some(Prompt {
                    label: "Clear the queue? [y/n]".into(),
                    text: String::new(),
                    kind: PromptKind::ClearQueue,
                })
            }
            KeyCode::Char('C') => {
                if let Some(qid) = qid {
                    self.prompt = Some(Prompt {
                        label: "Clear the queue except the track under the cursor? [y/n]".into(),
                        text: String::new(),
                        kind: PromptKind::ClearQueueExcept(qid),
                    })
                }
            }
            KeyCode::Char('Z') => net::command(
                &self.api,
                &self.tx,
                "POST",
                "queue/shuffle",
                json!({}),
                Some("Shuffled the queue".into()),
            ),
            KeyCode::Up if shift => self.move_entry(-1),
            KeyCode::Down if shift => self.move_entry(1),
            KeyCode::Char('K') => self.move_entry(-1),
            KeyCode::Char('J') => self.move_entry(1),
            _ => return false,
        }
        true
    }

    fn move_entry(&mut self, delta: isize) {
        let from = self.queue_cur.pos;
        let to = from as isize + delta;
        if self.queue.items.is_empty() || to < 0 || to as usize >= self.queue.items.len() {
            return;
        }
        // Moved here at once; the server's queue follows.
        self.queue.items.swap(from, to as usize);
        self.queue_cur.pos = to as usize;
        net::command(&self.api, &self.tx, "POST", "queue/move", json!({ "from": from, "to": to }), None);
    }

    fn browser_key(&mut self, code: KeyCode) -> bool {
        let pos = self.browser_cur.pos;
        match code {
            KeyCode::Enter | KeyCode::Char('l') => match self.entries.get(pos) {
                Some(Entry::Up) => self.leave_dir(),
                Some(Entry::Dir(d)) => {
                    let d = d.clone();
                    self.enter_dir(&d);
                }
                Some(Entry::File(i)) if code == KeyCode::Enter => {
                    let t = self.library[*i].clone();
                    self.play_track(&t);
                }
                _ => {}
            },
            KeyCode::Backspace | KeyCode::Char('h') => self.leave_dir(),
            KeyCode::Char(' ') => {
                match self.entries.get(pos) {
                    Some(Entry::Dir(d)) => {
                        let ids = self.tracks_in(d);
                        let what = format!("{} tracks from {d}", ids.len());
                        self.add_tracks(ids, what);
                    }
                    Some(Entry::File(i)) => {
                        let t = &self.library[*i];
                        let (id, what) = (t.id, t.title());
                        self.add_tracks(vec![id], what);
                    }
                    _ => {}
                }
                self.step(1);
            }
            _ => return false,
        }
        true
    }

    fn search_key(&mut self, code: KeyCode) -> bool {
        let pos = self.search.cur.pos;
        let result = pos.checked_sub(SEARCH_ROWS).and_then(|i| self.search.results.as_ref()?.get(i).cloned());
        match code {
            KeyCode::Char('y') => self.run_search(),
            KeyCode::Enter => match pos {
                i if i < FIELDS.len() => {
                    self.prompt = Some(Prompt {
                        label: FIELDS[i].into(),
                        text: self.search.values[i].clone(),
                        kind: PromptKind::Field(i),
                    })
                }
                ROW_IN => self.search.in_queue = !self.search.in_queue,
                ROW_MODE => {
                    self.search.mode = match self.search.mode {
                        SearchMode::Contains => SearchMode::Regex,
                        SearchMode::Regex => SearchMode::Exact,
                        SearchMode::Exact => SearchMode::Contains,
                    }
                }
                ROW_SEARCH => self.run_search(),
                ROW_RESET => self.reset_search(),
                _ => {
                    if let Some(t) = result {
                        self.play_track(&t);
                    }
                }
            },
            KeyCode::Char(' ') if result.is_some() => {
                let t = result.unwrap();
                self.add_tracks(vec![t.id], t.title());
                self.step(1);
            }
            KeyCode::Delete | KeyCode::Backspace if pos < FIELDS.len() => self.search.values[pos].clear(),
            _ => return false,
        }
        true
    }

    fn run_search(&mut self) {
        enum Matcher {
            Contains(String),
            Exact(String),
            Regex(Regex),
        }
        impl Matcher {
            fn hit(&self, v: &str) -> bool {
                match self {
                    Matcher::Contains(s) => v.to_lowercase().contains(s),
                    Matcher::Exact(s) => v.to_lowercase() == *s,
                    Matcher::Regex(r) => r.is_match(v),
                }
            }
        }
        let mut matchers = Vec::new();
        for (i, v) in self.search.values.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            let m = match self.search.mode {
                SearchMode::Contains => Matcher::Contains(v.to_lowercase()),
                SearchMode::Exact => Matcher::Exact(v.to_lowercase()),
                SearchMode::Regex => match RegexBuilder::new(v).case_insensitive(true).build() {
                    Ok(r) => Matcher::Regex(r),
                    Err(e) => return self.say(format!("{}: {e}", FIELDS[i])),
                },
            };
            matchers.push((i, m));
        }
        if matchers.is_empty() {
            return self.say("Nothing to search for: fill in a field first");
        }
        let source = if self.search.in_queue { &self.queue.items } else { &self.library };
        let results: Vec<Track> = source
            .iter()
            .filter(|t| matchers.iter().all(|(field, m)| field_values(t, *field).iter().any(|v| m.hit(v))))
            .cloned()
            .collect();
        let n = results.len();
        self.say(match n {
            0 => "No results".to_string(),
            1 => "1 result".to_string(),
            n => format!("{n} results"),
        });
        if n > 0 {
            self.search.cur.pos = SEARCH_ROWS;
        }
        self.search.results = Some(results);
    }

    fn playlists_key(&mut self, code: KeyCode) -> bool {
        let id = self.current_playlist().map(|p| p.id);
        let rule_based = self.current_playlist().is_some_and(is_rule_based);
        let favorites = id == Some(FAVORITES);
        match code {
            KeyCode::Delete | KeyCode::Char('d') if favorites && !self.in_content => {
                return self.say_true("Favorites stay: F on a track removes it from them");
            }
            KeyCode::Delete | KeyCode::Char('d') if favorites => self.toggle_favorite(),
            KeyCode::Char('K' | 'J') if favorites && self.in_content => {
                return self.say_true("Favorites are in the order they were added");
            }
            KeyCode::Char('m') => self.open_playlist_menu(),
            KeyCode::Char('N') => self.open_editor(None),
            KeyCode::Char('S') => self.save_queue(),
            KeyCode::Char('e') => match id {
                Some(id) if rule_based => self.open_editor(Some(id)),
                Some(_) => self.say("This playlist isn't rule-based: N makes a new one"),
                None => {}
            },
            KeyCode::Delete | KeyCode::Char('d') if !self.in_content => {
                if let Some(id) = id {
                    self.delete_playlist(id);
                }
            }
            KeyCode::Delete | KeyCode::Char('d') => {
                if rule_based {
                    return self.say_true("The rules decide what is in this playlist");
                }
                if let Some(id) = id
                    && self.current_content().is_some_and(|c| self.content_cur.pos < c.len())
                {
                    let pos = self.content_cur.pos;
                    if let Some(c) = self.contents.get_mut(&id) {
                        c.remove(pos);
                        self.content_cur.clamp(c.len());
                    }
                    net::command(&self.api, &self.tx, "DELETE", format!("playlists/{id}/tracks"), json!({ "positions": [pos] }), None);
                }
            }
            KeyCode::Char('K' | 'J') if self.in_content => {
                if rule_based {
                    return self.say_true("The rules decide the order of this playlist");
                }
                let from = self.content_cur.pos;
                let to = if code == KeyCode::Char('K') { from as isize - 1 } else { from as isize + 1 };
                if let Some(id) = id
                    && let Some(c) = self.contents.get_mut(&id)
                    && to >= 0
                    && (to as usize) < c.len()
                {
                    c.swap(from, to as usize);
                    self.content_cur.pos = to as usize;
                    net::command(&self.api, &self.tx, "POST", format!("playlists/{id}/move"), json!({ "from": from, "to": to }), None);
                }
            }
            KeyCode::Char('h') => self.in_content = false,
            KeyCode::Char('l') => {
                if self.current_content().is_some_and(|c| !c.is_empty()) {
                    self.in_content = true;
                }
            }
            KeyCode::Enter if !self.in_content => {
                if let Some(id) = id {
                    self.run_menu(MenuAction::Play(id), Vec::new(), String::new());
                }
            }
            KeyCode::Char(' ') if !self.in_content => {
                if let Some(id) = id {
                    self.run_menu(MenuAction::Enqueue(id), Vec::new(), String::new());
                }
                self.step(1);
            }
            KeyCode::Enter => {
                if let Some(t) = self.current_content().and_then(|c| c.get(self.content_cur.pos)).cloned() {
                    self.play_track(&t);
                }
            }
            KeyCode::Char(' ') => {
                if let Some(t) = self.current_content().and_then(|c| c.get(self.content_cur.pos)).cloned() {
                    self.add_tracks(vec![t.id], t.title());
                }
                self.step(1);
            }
            _ => return false,
        }
        true
    }

    fn prompt_key(&mut self, k: KeyEvent) {
        let Some(p) = &mut self.prompt else { return };
        if p.kind.confirm() {
            let p = self.prompt.take().unwrap();
            if k.code != KeyCode::Char('y') {
                return;
            }
            match p.kind {
                PromptKind::ClearQueue => {
                    net::command(&self.api, &self.tx, "POST", "queue/clear", json!({}), Some("Cleared the queue".into()))
                }
                PromptKind::RemovePlaying(qid) => {
                    net::command(&self.api, &self.tx, "DELETE", "queue", json!({ "qids": [qid] }), None)
                }
                PromptKind::ClearQueueExcept(keep) => {
                    let qids: Vec<i64> = self.queue.items.iter().filter_map(|t| t.qid).filter(|q| *q != keep).collect();
                    let msg = format!("Removed {} tracks from the queue", qids.len());
                    net::command(&self.api, &self.tx, "DELETE", "queue", json!({ "qids": qids }), Some(msg));
                }
                PromptKind::DeletePlaylist(id, name) => net::command(
                    &self.api,
                    &self.tx,
                    "DELETE",
                    format!("playlists/{id}"),
                    json!({}),
                    Some(format!("Deleted {name}")),
                ),
                PromptKind::Discard => self.editor = None,
                _ => {}
            }
            return;
        }
        match k.code {
            KeyCode::Esc => {
                // A cancelled find goes back to where it started.
                if let Some(Prompt { kind: PromptKind::Find { origin }, .. }) = self.prompt.take() {
                    let delta = origin as isize - self.cursor().pos as isize;
                    self.step(delta);
                }
            }
            KeyCode::Enter => {
                let p = self.prompt.take().unwrap();
                match p.kind {
                    PromptKind::Field(i) => self.search.values[i] = p.text.trim().to_string(),
                    // Already there: the find followed every key.
                    PromptKind::Find { .. } => self.find = Some(p.text),
                    PromptKind::ClearQueue
                    | PromptKind::ClearQueueExcept(_)
                    | PromptKind::RemovePlaying(_)
                    | PromptKind::DeletePlaylist(..)
                    | PromptKind::Discard => {}
                    PromptKind::Rename(id) => {
                        let name = p.text.trim().to_string();
                        if !name.is_empty() {
                            net::command(
                                &self.api,
                                &self.tx,
                                "PATCH",
                                format!("playlists/{id}"),
                                json!({ "name": name }),
                                Some(format!("Renamed to {name}")),
                            );
                            self.select_playlist = Some(name);
                        }
                    }
                    PromptKind::RuleName => {
                        if let Some(e) = &mut self.editor {
                            e.name = p.text.trim().to_string();
                            e.dirty = true;
                        }
                    }
                    PromptKind::RuleValue(i) => {
                        if let Some(c) = self.editor.as_mut().and_then(|e| e.rules.conditions.get_mut(i)) {
                            c.value = p.text.trim().to_string();
                        }
                        self.rules_changed();
                    }
                    PromptKind::RuleLimit => {
                        let t = p.text.trim();
                        match t.parse::<i64>() {
                            _ if t.is_empty() => self.set_limit(None),
                            Ok(n) if n >= 0 => self.set_limit((n > 0).then_some(n)),
                            _ => self.say("The limit is a number of tracks"),
                        }
                    }
                    PromptKind::NewPlaylist(ids) => {
                        let name = p.text.trim().to_string();
                        if !name.is_empty() {
                            let msg = format!("Created {name}");
                            net::command(
                                &self.api,
                                &self.tx,
                                "POST",
                                "playlists",
                                json!({ "name": name, "track_ids": ids }),
                                Some(msg),
                            );
                        }
                    }
                }
            }
            KeyCode::Backspace => {
                p.text.pop();
            }
            KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => p.text.clear(),
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => p.text.push(c),
            _ => return,
        }
        if let Some(Prompt { kind: PromptKind::Find { origin }, text, .. }) = &self.prompt {
            let (origin, text) = (*origin, text.clone());
            self.find_live(origin, &text);
        }
    }
}

impl App {
    /// The tracks under the cursor, and how to name them.
    fn selected_tracks(&mut self) -> Option<(Vec<i64>, String)> {
        let one = |t: &Track| Some((vec![t.id], t.title()));
        match self.tab {
            Tab::Queue => self.queue.items.get(self.queue_cur.pos).and_then(one),
            Tab::Browser => match self.entries.get(self.browser_cur.pos)? {
                Entry::Up => None,
                Entry::Dir(d) => {
                    let ids = self.tracks_in(d);
                    let what = format!("{} tracks from {d}", ids.len());
                    Some((ids, what))
                }
                Entry::File(i) => one(&self.library[*i]),
            },
            Tab::Search => {
                let i = self.search.cur.pos.checked_sub(SEARCH_ROWS)?;
                self.search.results.as_ref()?.get(i).and_then(one)
            }
            Tab::Playlists if self.in_content => self.current_content()?.get(self.content_cur.pos).and_then(one),
            Tab::Playlists => {
                let p = self.current_playlist()?;
                let name = p.name.clone();
                let ids = self.current_content()?.iter().map(|t| t.id).collect();
                Some((ids, name))
            }
            Tab::Clock => None,
        }
    }

    fn open_add_menu(&mut self) {
        let Some((ids, what)) = self.selected_tracks().filter(|(ids, _)| !ids.is_empty()) else {
            return self.say("Nothing to add here");
        };
        let mut items = vec![
            Some(("Current playlist".to_string(), MenuAction::Queue)),
            Some(("New playlist".to_string(), MenuAction::NewPlaylist)),
            None,
        ];
        // Rule-based playlists fill themselves.
        let lists: Vec<_> = self.playlists.iter().filter(|p| p.id != FAVORITES && !is_rule_based(p)).collect();
        for p in &lists {
            items.push(Some((p.name.clone(), MenuAction::Playlist(p.id, p.name.clone()))));
        }
        if !lists.is_empty() {
            items.push(None);
        }
        items.push(Some(("Cancel".to_string(), MenuAction::Cancel)));
        self.menu = Some(Menu::new("Add selected item(s) to...", items, ids, what));
    }

    /// The sort menu: the keys, then (once a key is picked) its two orders,
    /// then Cancel. The cursor starts on the screen's current choice.
    fn open_sort_menu(&mut self, picked: Option<SortKey>) {
        let current = self.sorts.get(self.tab.name()).copied();
        let key = picked.or(current.map(|s| s.by));
        let mark = |on: bool, label: &str| format!("{} {label}", if on { "•" } else { " " });
        let mut items: Vec<_> = SortKey::ALL
            .iter()
            .map(|k| Some((mark(Some(*k) == key, k.label()), MenuAction::SortBy(*k))))
            .collect();
        let mut cur = key.and_then(|k| SortKey::ALL.iter().position(|x| *x == k)).unwrap_or(0);
        if let Some(by) = key {
            // The order already in use, if it is this key's; else the usual one.
            let desc = current.filter(|s| s.by == by).map_or(by.orders()[0].1, |s| s.desc);
            items.push(None);
            for (label, d) in by.orders() {
                if picked.is_some() && d == desc {
                    cur = items.len();
                }
                let on = current.is_some_and(|s| s.by == by) && d == desc;
                items.push(Some((mark(on, label), MenuAction::SortOrder(Sort { by, desc: d }))));
            }
        }
        items.push(None);
        items.push(Some(("  Cancel".to_string(), MenuAction::Cancel)));
        let mut menu = Menu::new("Sort songs by...", items, Vec::new(), String::new());
        menu.cur = cur;
        self.menu = Some(menu);
    }

    fn menu_key(&mut self, k: KeyEvent) {
        let Some(menu) = &mut self.menu else { return };
        let page = self.page.max(1) as isize;
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') => self.menu = None,
            KeyCode::Up | KeyCode::Char('k') => menu.step(-1),
            KeyCode::Down | KeyCode::Char('j') => menu.step(1),
            KeyCode::PageUp => menu.step(-page),
            KeyCode::PageDown => menu.step(page),
            KeyCode::Home | KeyCode::Char('g') => menu.step(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => menu.step(isize::MAX / 2),
            KeyCode::Enter => {
                let menu = self.menu.take().unwrap();
                let Some(Some((_, action))) = menu.items.get(menu.cur).cloned() else { return };
                self.run_menu(action, menu.ids, menu.what);
            }
            _ => {}
        }
    }

    fn run_menu(&mut self, action: MenuAction, ids: Vec<i64>, what: String) {
        match action {
            MenuAction::Queue => self.add_tracks(ids, what),
            MenuAction::NewPlaylist => {
                self.prompt =
                    Some(Prompt { label: "New playlist".into(), text: String::new(), kind: PromptKind::NewPlaylist(ids) })
            }
            MenuAction::Playlist(id, name) => net::command(
                &self.api,
                &self.tx,
                "POST",
                format!("playlists/{id}/tracks"),
                json!({ "track_ids": ids }),
                Some(format!("Added {what} to {name}")),
            ),
            MenuAction::SortBy(key) => self.open_sort_menu(Some(key)),
            MenuAction::SortOrder(sort) => self.reorder(sort),
            MenuAction::Cancel => {}
            MenuAction::Play(id) | MenuAction::Shuffle(id) | MenuAction::Enqueue(id) => {
                let name = self.playlists.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
                let mut body = if id == FAVORITES { json!({ "favorites": true }) } else { json!({ "playlist_id": id }) };
                let msg = match action {
                    MenuAction::Play(_) => "Playing",
                    MenuAction::Shuffle(_) => "Shuffling",
                    _ => "Added",
                };
                if !matches!(action, MenuAction::Enqueue(_)) {
                    body["replace"] = json!(true);
                    body["play"] = json!(true);
                }
                if matches!(action, MenuAction::Shuffle(_)) {
                    body["shuffle"] = json!(true);
                }
                net::command(&self.api, &self.tx, "POST", "queue/add", body, Some(format!("{msg} {name}")));
            }
            MenuAction::EditRules(id) => self.open_editor(Some(id)),
            MenuAction::Rename(id) => {
                let name = self.playlists.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
                self.prompt = Some(Prompt { label: "Rename to".into(), text: name, kind: PromptKind::Rename(id) });
            }
            MenuAction::Delete(id) => self.delete_playlist(id),
            MenuAction::NewRules => self.open_editor(None),
            MenuAction::SaveQueue => self.save_queue(),
            MenuAction::RuleField(i, field) => {
                if let Some(c) = self.editor.as_mut().and_then(|e| e.rules.conditions.get_mut(i)) {
                    c.set_field(field);
                }
                self.rules_changed();
            }
            MenuAction::RuleOp(i, op) => {
                if let Some(c) = self.editor.as_mut().and_then(|e| e.rules.conditions.get_mut(i)) {
                    c.op = op;
                }
                self.rules_changed();
            }
            MenuAction::RuleSort(field) => {
                if let Some(e) = &mut self.editor {
                    e.rules.sort = field;
                    if field.is_none() {
                        e.rules.desc = false;
                    }
                }
                self.rules_changed();
            }
        }
    }

    fn say_true(&mut self, text: &str) -> bool {
        self.say(text);
        true
    }

    // ---- playlists and rules ----

    fn open_playlist_menu(&mut self) {
        let mut items = Vec::new();
        let mut title = "Playlists".to_string();
        if let Some(p) = self.current_playlist() {
            let id = p.id;
            title = format!("Playlist: {}", p.name);
            items.push(Some(("Play".to_string(), MenuAction::Play(id))));
            items.push(Some(("Shuffle".to_string(), MenuAction::Shuffle(id))));
            items.push(Some(("Add to queue".to_string(), MenuAction::Enqueue(id))));
            if is_rule_based(p) {
                items.push(Some(("Edit rules".to_string(), MenuAction::EditRules(id))));
            }
            if id != FAVORITES {
                items.push(Some(("Rename".to_string(), MenuAction::Rename(id))));
                items.push(Some(("Delete".to_string(), MenuAction::Delete(id))));
            }
            items.push(None);
        }
        items.push(Some(("New rule-based playlist".to_string(), MenuAction::NewRules)));
        items.push(Some(("New playlist from the queue".to_string(), MenuAction::SaveQueue)));
        items.push(None);
        items.push(Some(("Cancel".to_string(), MenuAction::Cancel)));
        self.menu = Some(Menu::new(&title, items, Vec::new(), String::new()));
    }

    fn delete_playlist(&mut self, id: i64) {
        let name = self.playlists.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
        self.prompt = Some(Prompt {
            label: format!("Delete the playlist {name}? [y/n]"),
            text: String::new(),
            kind: PromptKind::DeletePlaylist(id, name),
        });
    }

    fn save_queue(&mut self) {
        let ids: Vec<i64> = self.queue.items.iter().map(|t| t.id).collect();
        if ids.is_empty() {
            return self.say("The queue is empty");
        }
        self.prompt = Some(Prompt { label: "New playlist".into(), text: String::new(), kind: PromptKind::NewPlaylist(ids) });
    }

    /// Opens the rule editor on playlist `id`, or on a new playlist.
    fn open_editor(&mut self, id: Option<i64>) {
        let editor = match id.and_then(|id| self.playlists.iter().find(|p| p.id == id)) {
            Some(p) => Editor::new(Some(p.id), p.name.clone(), Rules::from_json(p.rules.as_ref().unwrap_or(&Value::Null))),
            None => Editor::new(None, String::new(), Rules::default()),
        };
        self.tab = Tab::Playlists;
        self.editor = Some(editor);
        self.rules_changed();
        if let Some(e) = &mut self.editor {
            e.dirty = false;
        }
    }

    fn set_limit(&mut self, limit: Option<i64>) {
        if let Some(e) = &mut self.editor {
            e.rules.limit = limit;
        }
        self.rules_changed();
    }

    /// After any change to the rules: a new preview.
    fn rules_changed(&mut self) {
        let Some(e) = &mut self.editor else { return };
        e.dirty = true;
        e.settle();
        e.generation += 1;
        if e.rules.complete() {
            net::preview(&self.api, &self.tx, e.generation, e.rules.to_json());
        }
    }

    /// The editor's keys; false lets the key through (playback keys).
    fn editor_key(&mut self, k: KeyEvent) -> bool {
        let page = self.page.max(1) as isize;
        let Some(e) = &mut self.editor else { return false };
        let row = e.row();
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => e.step(-1),
            KeyCode::Down | KeyCode::Char('j') => e.step(1),
            KeyCode::PageUp => e.step(-page),
            KeyCode::PageDown => e.step(page),
            KeyCode::Home | KeyCode::Char('g') => e.step(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => e.step(isize::MAX / 2),
            KeyCode::Esc | KeyCode::Char('q') => self.leave_editor(),
            KeyCode::Char('a') => self.editor_enter(Row::Add),
            KeyCode::Delete | KeyCode::Char('d') => match row {
                Row::Field(i) | Row::Op(i) | Row::Value(i) | Row::Case(i) | Row::Remove(i) => {
                    self.editor_enter(Row::Remove(i))
                }
                _ => {}
            },
            KeyCode::Enter | KeyCode::Char(' ') => self.editor_enter(row),
            // Playback keys go through; anything else stays here.
            KeyCode::Left | KeyCode::Right | KeyCode::Char('p' | 's' | '<' | '>' | 'f' | 'b' | '+' | '=' | '-' | '?') => {
                return false;
            }
            _ => {}
        }
        true
    }

    fn leave_editor(&mut self) {
        match &self.editor {
            Some(e) if e.dirty => {
                self.prompt =
                    Some(Prompt { label: "Discard the changes? [y/n]".into(), text: String::new(), kind: PromptKind::Discard })
            }
            _ => self.editor = None,
        }
    }

    fn editor_enter(&mut self, row: Row) {
        let Some(e) = &mut self.editor else { return };
        match row {
            Row::Name => {
                self.prompt = Some(Prompt { label: "Name".into(), text: e.name.clone(), kind: PromptKind::RuleName })
            }
            Row::Match => {
                e.rules.match_all = !e.rules.match_all;
                self.rules_changed();
            }
            Row::Field(i) => {
                let current = e.rules.conditions[i].field;
                let items = rules::FIELDS
                    .iter()
                    .enumerate()
                    .map(|(f, field)| Some((field.label.to_string(), MenuAction::RuleField(i, f))))
                    .collect();
                let mut menu = Menu::new("Field", items, Vec::new(), String::new());
                menu.cur = current;
                self.menu = Some(menu);
            }
            Row::Op(i) => {
                let c = &e.rules.conditions[i];
                let ops = rules::ops(c.kind());
                let items = ops.iter().map(|o| Some((o.label(c.kind()).to_string(), MenuAction::RuleOp(i, *o)))).collect();
                let mut menu = Menu::new("Operator", items, Vec::new(), String::new());
                menu.cur = ops.iter().position(|o| *o == c.op).unwrap_or(0);
                self.menu = Some(menu);
            }
            Row::Value(i) => {
                let c = &mut e.rules.conditions[i];
                if c.kind() == Kind::Bool {
                    c.value = if c.value == "true" { "false" } else { "true" }.into();
                    self.rules_changed();
                } else {
                    let label = format!("{} {}", rules::FIELDS[c.field].label, c.op.label(c.kind()));
                    self.prompt = Some(Prompt { label, text: c.value.clone(), kind: PromptKind::RuleValue(i) });
                }
            }
            Row::Case(i) => {
                let c = &mut e.rules.conditions[i];
                c.case_sensitive = !c.case_sensitive;
                self.rules_changed();
            }
            Row::Remove(i) => {
                e.rules.conditions.remove(i);
                self.rules_changed();
            }
            Row::Add => {
                e.rules.conditions.push(rules::Condition::new());
                let i = e.rules.conditions.len() - 1;
                e.select(Row::Field(i));
                self.rules_changed();
            }
            Row::Sort => {
                let mut items = vec![Some(("Album order".to_string(), MenuAction::RuleSort(None)))];
                items.extend(
                    rules::FIELDS
                        .iter()
                        .enumerate()
                        .skip(1)
                        .map(|(f, field)| Some((field.label.to_string(), MenuAction::RuleSort(Some(f))))),
                );
                let mut menu = Menu::new("Sort by", items, Vec::new(), String::new());
                menu.cur = e.rules.sort.unwrap_or(0);
                self.menu = Some(menu);
            }
            Row::Direction => {
                e.rules.desc = !e.rules.desc;
                self.rules_changed();
            }
            Row::Limit => {
                let text = e.rules.limit.map(|l| l.to_string()).unwrap_or_default();
                self.prompt = Some(Prompt { label: "Keep at most (tracks, empty for all)".into(), text, kind: PromptKind::RuleLimit })
            }
            Row::Save => {
                if e.name.trim().is_empty() {
                    e.select(Row::Name);
                    return self.say("Give the playlist a name");
                }
                if !e.rules.complete() {
                    return self.say("Fill in every condition first");
                }
                net::save_rules(&self.api, &self.tx, e.id, e.name.trim().to_string(), e.rules.to_json());
            }
            Row::Cancel => self.leave_editor(),
            Row::Separator | Row::Heading(_) => {}
        }
    }

    /// Sorts the current list by `key`, or reverses it.
    fn reorder(&mut self, sort: Sort) {
        let arrange = |tracks: &mut Vec<Track>| sort.arrange(tracks);
        let done = format!("Sorted by {}", sort.label());
        // Only the browser keeps its sort; elsewhere sorting is a one-off.
        if self.tab == Tab::Browser {
            self.sorts.insert(self.tab.name().to_string(), sort);
        }
        if let Some(path) = sorts_path().filter(|_| self.tab == Tab::Browser) {
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let _ = std::fs::write(path, serde_json::to_string_pretty(&self.sorts).unwrap_or_default());
        }
        match self.tab {
            Tab::Queue => {
                if self.queue.items.len() < 2 {
                    return;
                }
                arrange(&mut self.queue.items);
                let qids: Vec<i64> = self.queue.items.iter().filter_map(|t| t.qid).collect();
                net::command(&self.api, &self.tx, "POST", "queue/reorder", json!({ "qids": qids }), Some(done));
            }
            Tab::Browser => {
                self.rebuild_browser();
                self.say(done);
            }
            Tab::Search => {
                if let Some(results) = &mut self.search.results {
                    arrange(results);
                    self.say(done);
                }
            }
            Tab::Playlists => {
                let Some(p) = self.current_playlist() else { return };
                if p.id == FAVORITES {
                    // Only on screen: the server keeps them by date.
                    if let Some(tracks) = self.contents.get_mut(&FAVORITES) {
                        arrange(tracks);
                    }
                    return self.say(done);
                }
                if p.rules.as_ref().is_some_and(|r| !r.is_null()) {
                    return self.say("A rule-based playlist is ordered by its rules");
                }
                let id = p.id;
                let Some(tracks) = self.contents.get_mut(&id) else { return };
                arrange(tracks);
                let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
                net::command(&self.api, &self.tx, "PUT", format!("playlists/{id}/tracks"), json!({ "track_ids": ids }), Some(done));
            }
            Tab::Clock => {}
        }
    }
}

pub fn is_rule_based(p: &Playlist) -> bool {
    p.rules.as_ref().is_some_and(|r| !r.is_null())
}

/// The values a search field compares with.
fn field_values(t: &Track, field: usize) -> Vec<String> {
    let opt = |v: &Option<String>| v.iter().cloned().collect::<Vec<_>>();
    match field {
        0 => (1..FIELDS.len()).flat_map(|f| field_values(t, f)).collect(),
        1 => [t.artists.clone().unwrap_or_default(), opt(&t.artist)].concat(),
        2 => [t.album_artists.clone().unwrap_or_default(), opt(&t.album_artist)].concat(),
        3 => vec![t.title()],
        4 => opt(&t.album),
        5 => vec![t.path.clone()],
        6 => {
            let g = t.genre.clone().unwrap_or_default();
            let mut v: Vec<String> = g.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            v.push(g);
            v
        }
        _ => [opt(&t.date), t.year.iter().map(|y| y.to_string()).collect()].concat(),
    }
}
