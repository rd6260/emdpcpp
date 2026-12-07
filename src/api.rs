//! The daemon's HTTP API and the objects it returns.

use anyhow::{Context, Result, bail};
use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Clone)]
pub struct Api {
    http: reqwest::Client,
    base: Url,
    token: Option<String>,
}

impl Api {
    pub fn new(host: &str, port: u16, token: Option<String>) -> Result<Self> {
        let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
        let base = Url::parse(&format!("http://{host}:{port}/api/")).context("bad host")?;
        Ok(Self { http: reqwest::Client::new(), base, token })
    }

    /// `host:port`, for messages.
    pub fn address(&self) -> String {
        format!("{}:{}", self.base.host_str().unwrap_or("?"), self.base.port().unwrap_or(80))
    }

    pub fn events_url(&self) -> String {
        let mut url = self.base.join("events").expect("valid path");
        let _ = url.set_scheme("ws");
        if let Some(t) = &self.token {
            url.query_pairs_mut().append_pair("token", t);
        }
        url.to_string()
    }

    async fn send<T: DeserializeOwned>(&self, req: RequestBuilder) -> Result<T> {
        let req = match &self.token {
            Some(t) => req.bearer_auth(t),
            None => req,
        };
        let resp = req.send().await.with_context(|| format!("can't reach {}", self.address()))?;
        let status = resp.status();
        if !status.is_success() {
            let body: Value = resp.json().await.unwrap_or_default();
            match body["error"].as_str() {
                Some(e) => bail!("{e}"),
                None => bail!("server answered {status}"),
            }
        }
        Ok(resp.json().await?)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send(self.http.get(self.base.join(path)?)).await
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        self.send(self.http.post(self.base.join(path)?).json(&body)).await
    }

    pub async fn patch<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        self.send(self.http.patch(self.base.join(path)?).json(&body)).await
    }

    pub async fn put<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        self.send(self.http.put(self.base.join(path)?).json(&body)).await
    }

    pub async fn delete<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        self.send(self.http.delete(self.base.join(path)?).json(&body)).await
    }
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Track {
    pub id: i64,
    /// Set for queue entries.
    pub qid: Option<i64>,
    pub path: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub artists: Option<Vec<String>>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub album_artists: Option<Vec<String>>,
    pub genre: Option<String>,
    pub year: Option<i64>,
    pub date: Option<String>,
    pub duration_ms: Option<i64>,
    pub disc_no: Option<i64>,
    pub track_no: Option<i64>,
    pub added_at: Option<i64>,
    pub favorite: bool,
}

impl Track {
    /// The title tag, or the file name without its extension.
    pub fn title(&self) -> String {
        match self.title.as_deref().filter(|t| !t.is_empty()) {
            Some(t) => t.to_string(),
            None => {
                let name = self.path.rsplit('/').next().unwrap_or(&self.path);
                name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_string()
            }
        }
    }

    /// Every artist, separated by " | ".
    pub fn artists(&self) -> String {
        match &self.artists {
            Some(list) if !list.is_empty() => list.join(" | "),
            _ => self.artist.clone().unwrap_or_default(),
        }
    }
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Status {
    pub state: String,
    pub qid: Option<i64>,
    pub track: Option<Track>,
    pub position_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub volume: Option<i64>,
    pub repeat: bool,
    pub random: bool,
    pub single: bool,
    pub consume: bool,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Queue {
    pub items: Vec<Track>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Page<T> {
    pub items: Vec<T>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub track_count: Option<i64>,
    pub rules: Option<Value>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct PlaylistTracks {
    pub tracks: Vec<Track>,
}

/// `GET /tracks/{id}/lyrics`: synced `lines`, or `plain` text.
#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Lyrics {
    pub source: String,
    pub synced: bool,
    pub lines: Vec<LyricLine>,
    pub plain: Option<String>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct LyricLine {
    pub time_ms: i64,
    pub text: String,
}

impl Lyrics {
    /// The text, one entry per line.
    pub fn texts(&self) -> Vec<String> {
        if self.synced && !self.lines.is_empty() {
            self.lines.iter().map(|l| l.text.clone()).collect()
        } else {
            self.plain.as_deref().unwrap_or("").trim_end().lines().map(str::to_string).collect()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.texts().iter().all(|t| t.trim().is_empty())
    }

    /// The line being sung at `pos_ms`, for synced lyrics.
    pub fn line_at(&self, pos_ms: i64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        self.lines.partition_point(|l| l.time_ms <= pos_ms).checked_sub(1)
    }
}
