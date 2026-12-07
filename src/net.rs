//! Background work: the event socket, fetches and commands. Results come
//! back to the UI loop as [`Msg`]s.

use std::time::Duration;

use futures::StreamExt;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use tokio_tungstenite::tungstenite::Message;

use crate::api::{Api, Lyrics, Page, Playlist, PlaylistTracks, Queue, Status, Track};
use crate::rules::Preview;

pub enum Msg {
    Connected(bool),
    Status(Status),
    Queue(Queue),
    Library(Vec<Track>),
    Playlists(Vec<Playlist>),
    PlaylistTracks(i64, Vec<Track>),
    /// A rules preview, for the editor's `generation`.
    Preview(u64, Result<Preview, String>),
    /// A rule-based playlist was saved under this name.
    RulesSaved(String),
    /// Everything the daemon knows about a track.
    TrackInfo(i64, Result<Value, String>),
    Lyrics(i64, Result<Lyrics, String>),
    Info(String),
    Error(String),
}

pub type Tx = UnboundedSender<Msg>;

/// Keeps the event socket open (reconnecting) and refetches what changes.
pub fn spawn_events(api: Api, tx: Tx) {
    tokio::spawn(async move {
        loop {
            if let Ok((mut ws, _)) = tokio_tungstenite::connect_async(api.events_url()).await {
                let _ = tx.send(Msg::Connected(true));
                refresh_all(&api, &tx);
                while let Some(Ok(msg)) = ws.next().await {
                    if let Message::Text(text) = msg {
                        on_event(&api, &tx, text.as_str());
                    }
                }
                let _ = tx.send(Msg::Connected(false));
            }
            if tx.is_closed() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

fn on_event(api: &Api, tx: &Tx, text: &str) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    match v["type"].as_str() {
        Some("player") => {
            if let Ok(s) = serde_json::from_value(v["data"].clone()) {
                let _ = tx.send(Msg::Status(s));
            }
        }
        Some("queue") => fetch_queue(api, tx),
        Some("library") => fetch_library(api, tx),
        Some("playlists") => fetch_playlists(api, tx),
        Some("favorites") => fetch_favorites(api, tx),
        Some("resync") => refresh_all(api, tx),
        _ => {}
    }
}

pub fn refresh_all(api: &Api, tx: &Tx) {
    fetch_queue(api, tx);
    fetch_library(api, tx);
    fetch_playlists(api, tx);
    fetch_favorites(api, tx);
    let (api, tx) = (api.clone(), tx.clone());
    tokio::spawn(async move {
        if let Ok(s) = api.get::<Status>("player").await {
            let _ = tx.send(Msg::Status(s));
        }
    });
}

/// Runs `f` in the background; an error goes to the status line.
fn spawn<F>(tx: &Tx, f: F)
where
    F: Future<Output = anyhow::Result<Option<Msg>>> + Send + 'static,
{
    let tx = tx.clone();
    tokio::spawn(async move {
        match f.await {
            Ok(Some(m)) => {
                let _ = tx.send(m);
            }
            Ok(None) => {}
            Err(e) => {
                let _ = tx.send(Msg::Error(format!("{e:#}")));
            }
        }
    });
}

pub fn fetch_track_info(api: &Api, tx: &Tx, id: i64) {
    let (api, tx) = (api.clone(), tx.clone());
    tokio::spawn(async move {
        let res = api.get::<Value>(&format!("tracks/{id}")).await.map_err(|e| format!("{e:#}"));
        let _ = tx.send(Msg::TrackInfo(id, res));
    });
}

/// Lyrics, looked up on lrclib if the daemon has none yet.
pub fn fetch_lyrics(api: &Api, tx: &Tx, id: i64) {
    let (api, tx) = (api.clone(), tx.clone());
    tokio::spawn(async move {
        let res = api.get::<Lyrics>(&format!("tracks/{id}/lyrics?fetch=true")).await.map_err(|e| format!("{e:#}"));
        let _ = tx.send(Msg::Lyrics(id, res));
    });
}

pub fn fetch_queue(api: &Api, tx: &Tx) {
    let api = api.clone();
    spawn(tx, async move { Ok(Some(Msg::Queue(api.get("queue").await?))) });
}

pub fn fetch_library(api: &Api, tx: &Tx) {
    let api = api.clone();
    spawn(tx, async move {
        let page: Page<Track> = api.get("tracks?limit=100000&sort=title").await?;
        Ok(Some(Msg::Library(page.items)))
    });
}

pub fn fetch_playlists(api: &Api, tx: &Tx) {
    let api = api.clone();
    spawn(tx, async move { Ok(Some(Msg::Playlists(api.get("playlists").await?))) });
}

/// The favourites, as the contents of the "Favorites" entry.
pub fn fetch_favorites(api: &Api, tx: &Tx) {
    let api = api.clone();
    spawn(tx, async move {
        let page: Page<Track> = api.get("favorites?limit=100000").await?;
        Ok(Some(Msg::PlaylistTracks(crate::app::FAVORITES, page.items)))
    });
}

pub fn fetch_playlist(api: &Api, tx: &Tx, id: i64) {
    let api = api.clone();
    spawn(tx, async move {
        let p: PlaylistTracks = api.get(&format!("playlists/{id}")).await?;
        Ok(Some(Msg::PlaylistTracks(id, p.tracks)))
    });
}

/// A player command; the new status comes back, with an optional message once it's done.
pub fn player(api: &Api, tx: &Tx, path: &'static str, body: Value, done: Option<String>) {
    let api = api.clone();
    let out = tx.clone();
    spawn(tx, async move {
        let status = api.post(path, body).await?;
        if let Some(msg) = done {
            let _ = out.send(Msg::Info(msg));
        }
        Ok(Some(Msg::Status(status)))
    });
}

/// Any other command, with a message once it's done.
pub fn command(api: &Api, tx: &Tx, method: &'static str, path: impl Into<String>, body: Value, done: Option<String>) {
    let (api, path) = (api.clone(), path.into());
    spawn(tx, async move {
        let _: Value = match method {
            "DELETE" => api.delete(&path, body).await?,
            "PUT" => api.put(&path, body).await?,
            "PATCH" => api.patch(&path, body).await?,
            _ => api.post(&path, body).await?,
        };
        Ok(done.map(Msg::Info))
    });
}

/// What `rules` would hold; the answer comes back tagged with `generation`.
pub fn preview(api: &Api, tx: &Tx, generation: u64, rules: Value) {
    let (api, tx) = (api.clone(), tx.clone());
    tokio::spawn(async move {
        let res = api.post::<Value>("playlists/preview", serde_json::json!({ "rules": rules, "limit": 500 })).await;
        let res = res
            .map(|v| Preview {
                count: v["track_count"].as_i64().unwrap_or(0),
                duration_ms: v["duration_ms"].as_i64().unwrap_or(0),
                tracks: serde_json::from_value(v["tracks"].clone()).unwrap_or_default(),
            })
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(Msg::Preview(generation, res));
    });
}

/// Creates a rule-based playlist (`id` None) or changes one's name and rules.
pub fn save_rules(api: &Api, tx: &Tx, id: Option<i64>, name: String, rules: Value) {
    let api = api.clone();
    spawn(tx, async move {
        let body = serde_json::json!({ "name": name, "rules": rules });
        let _: Value = match id {
            Some(id) => api.patch(&format!("playlists/{id}"), body).await?,
            None => api.post("playlists", body).await?,
        };
        Ok(Some(Msg::RulesSaved(name)))
    });
}
