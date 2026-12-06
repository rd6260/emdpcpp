//! Rule-based playlists: the daemon keeps them filled with the tracks that
//! match their rules. Mirrors the daemon's JSON (docs/API.md, "Rule-based
//! playlists") and the app's editor.

use serde_json::{Value, json};

use crate::api::Track;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Time,
    Bool,
}

pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}

pub const FIELDS: &[Field] = &[
    Field { name: "any", label: "Any text", kind: Kind::Text },
    Field { name: "title", label: "Title", kind: Kind::Text },
    Field { name: "artist", label: "Artist", kind: Kind::Text },
    Field { name: "album", label: "Album", kind: Kind::Text },
    Field { name: "album_artist", label: "Album artist", kind: Kind::Text },
    Field { name: "genre", label: "Genre", kind: Kind::Text },
    Field { name: "date", label: "Date", kind: Kind::Text },
    Field { name: "path", label: "File path", kind: Kind::Text },
    Field { name: "codec", label: "Format", kind: Kind::Text },
    Field { name: "year", label: "Year", kind: Kind::Number },
    Field { name: "duration", label: "Duration", kind: Kind::Number },
    Field { name: "track_no", label: "Track number", kind: Kind::Number },
    Field { name: "disc_no", label: "Disc number", kind: Kind::Number },
    Field { name: "bitrate", label: "Bitrate (kbit/s)", kind: Kind::Number },
    Field { name: "play_count", label: "Play count", kind: Kind::Number },
    Field { name: "added_at", label: "Date added", kind: Kind::Time },
    Field { name: "last_played", label: "Last played", kind: Kind::Time },
    Field { name: "favorite", label: "Favorite", kind: Kind::Bool },
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Matches,
    NotMatches,
    Is,
    IsNot,
    LessThan,
    GreaterThan,
    InLastDays,
    NotInLastDays,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Matches => "matches",
            Op::NotMatches => "not_matches",
            Op::Is => "is",
            Op::IsNot => "is_not",
            Op::LessThan => "less_than",
            Op::GreaterThan => "greater_than",
            Op::InLastDays => "in_last_days",
            Op::NotInLastDays => "not_in_last_days",
        }
    }

    fn from_name(name: &str) -> Option<Op> {
        Some(match name {
            "matches" => Op::Matches,
            "not_matches" => Op::NotMatches,
            "is" => Op::Is,
            "is_not" => Op::IsNot,
            "less_than" | "before" => Op::LessThan,
            "greater_than" | "after" => Op::GreaterThan,
            "in_last_days" => Op::InLastDays,
            "not_in_last_days" => Op::NotInLastDays,
            _ => return None,
        })
    }

    /// In words; times say "before", "after", "on".
    pub fn label(self, kind: Kind) -> &'static str {
        match (self, kind) {
            (Op::LessThan, Kind::Time) => "before",
            (Op::GreaterThan, Kind::Time) => "after",
            (Op::Is, Kind::Time) => "on",
            (Op::Matches, _) => "matches",
            (Op::NotMatches, _) => "doesn't match",
            (Op::Is, _) => "is",
            (Op::IsNot, _) => "is not",
            (Op::LessThan, _) => "less than",
            (Op::GreaterThan, _) => "greater than",
            (Op::InLastDays, _) => "in the last … days",
            (Op::NotInLastDays, _) => "not in the last … days",
        }
    }
}

/// The operators a kind of field takes, the first being the default.
pub fn ops(kind: Kind) -> &'static [Op] {
    match kind {
        Kind::Text => &[Op::Matches, Op::NotMatches, Op::Is, Op::IsNot],
        Kind::Number => &[Op::Is, Op::IsNot, Op::LessThan, Op::GreaterThan, Op::Matches, Op::NotMatches],
        Kind::Time => &[Op::InLastDays, Op::NotInLastDays, Op::LessThan, Op::GreaterThan, Op::Is, Op::Matches],
        Kind::Bool => &[Op::Is],
    }
}

#[derive(Clone)]
pub struct Condition {
    /// Index into [`FIELDS`].
    pub field: usize,
    pub op: Op,
    pub value: String,
    pub case_sensitive: bool,
}

impl Condition {
    pub fn new() -> Self {
        Self { field: 2, op: Op::Matches, value: String::new(), case_sensitive: false }
    }

    pub fn kind(&self) -> Kind {
        FIELDS[self.field].kind
    }

    /// Changes the field, keeping the operator and value where they still fit.
    pub fn set_field(&mut self, field: usize) {
        let old = self.kind();
        self.field = field;
        let kind = self.kind();
        if !ops(kind).contains(&self.op) {
            self.op = ops(kind)[0];
        }
        if kind != old {
            self.value = if kind == Kind::Bool { "true".into() } else { String::new() };
            self.case_sensitive = false;
        }
    }

    /// Case matters only for text compared as text.
    pub fn has_case(&self) -> bool {
        self.kind() == Kind::Text
    }

    /// An empty value only means something for "is (not)" on text: missing.
    pub fn complete(&self) -> bool {
        !self.value.trim().is_empty() || (self.kind() == Kind::Text && matches!(self.op, Op::Is | Op::IsNot))
    }

    /// An example value.
    pub fn hint(&self) -> &'static str {
        let f = FIELDS[self.field].name;
        match (self.kind(), self.op) {
            (_, Op::Matches | Op::NotMatches) => match f {
                "date" => "^199",
                "genre" => "rock|metal",
                "added_at" | "last_played" => "^2024-0[6-8]",
                "year" => r"^19[89]\d$",
                _ => "regular expression",
            },
            (Kind::Time, Op::InLastDays | Op::NotInLastDays) => "30",
            (Kind::Time, _) => "2024-05-21",
            (Kind::Number, _) if f == "duration" => "4:30",
            (Kind::Number, _) => "2000",
            _ => "",
        }
    }

    pub fn summary(&self) -> String {
        let field = FIELDS[self.field].label.to_lowercase();
        let v = match self.kind() {
            Kind::Bool => if self.value == "true" { "yes" } else { "no" }.to_string(),
            _ if self.value.is_empty() => "(empty)".into(),
            _ => self.value.clone(),
        };
        match self.op {
            Op::InLastDays => format!("{field} in the last {v} days"),
            Op::NotInLastDays => format!("{field} not in the last {v} days"),
            op => format!("{field} {} {v}", op.label(self.kind())),
        }
    }
}

#[derive(Clone)]
pub struct Rules {
    pub match_all: bool,
    pub conditions: Vec<Condition>,
    /// Index into [`FIELDS`]; `None` for album order.
    pub sort: Option<usize>,
    pub desc: bool,
    pub limit: Option<i64>,
}

impl Default for Rules {
    fn default() -> Self {
        Self { match_all: true, conditions: Vec::new(), sort: None, desc: false, limit: None }
    }
}

fn field_index(name: &str) -> Option<usize> {
    FIELDS.iter().position(|f| f.name == name)
}

impl Rules {
    pub fn from_json(v: &Value) -> Self {
        let conditions = v["conditions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let field = field_index(c["field"].as_str()?)?;
                let op = Op::from_name(c["op"].as_str()?)?;
                let value = match &c["value"] {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                Some(Condition { field, op, value, case_sensitive: c["case_sensitive"].as_bool().unwrap_or(false) })
            })
            .collect();
        Self {
            match_all: v["match"].as_str() != Some("any"),
            conditions,
            sort: v["sort"]["by"].as_str().and_then(field_index),
            desc: v["sort"]["desc"].as_bool().unwrap_or(false),
            limit: v["limit"].as_i64().filter(|l| *l > 0),
        }
    }

    pub fn to_json(&self) -> Value {
        let conditions: Vec<Value> = self
            .conditions
            .iter()
            .map(|c| {
                let mut v = json!({ "field": FIELDS[c.field].name, "op": c.op.name(), "value": c.value.trim() });
                if c.case_sensitive {
                    v["case_sensitive"] = json!(true);
                }
                v
            })
            .collect();
        let mut v = json!({ "match": if self.match_all { "all" } else { "any" }, "conditions": conditions });
        if let Some(s) = self.sort {
            v["sort"] = json!({ "by": FIELDS[s].name, "desc": self.desc });
        }
        if let Some(l) = self.limit.filter(|l| *l > 0) {
            v["limit"] = json!(l);
        }
        v
    }

    pub fn complete(&self) -> bool {
        self.conditions.iter().all(Condition::complete)
    }

    /// One line: "genre matches rock · date matches ^199".
    pub fn summary(&self) -> String {
        if self.conditions.is_empty() {
            return "All tracks".into();
        }
        let parts: Vec<String> = self.conditions.iter().map(Condition::summary).collect();
        parts.join(if self.match_all { " · " } else { " or " })
    }

    /// "A to Z", "Newest first", …
    pub fn direction(&self, desc: bool) -> &'static str {
        match self.sort.map(|s| FIELDS[s].kind) {
            Some(Kind::Time) => if desc { "Newest first" } else { "Oldest first" },
            Some(Kind::Number) => if desc { "Highest first" } else { "Lowest first" },
            Some(Kind::Bool) => if desc { "Yes first" } else { "No first" },
            _ => if desc { "Z to A" } else { "A to Z" },
        }
    }
}

/// What the rules would hold now.
#[derive(Clone, Default)]
pub struct Preview {
    pub count: i64,
    pub duration_ms: i64,
    pub tracks: Vec<Track>,
}

/// One row of the editor's form.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Name,
    Match,
    Separator,
    Heading(usize),
    Field(usize),
    Op(usize),
    Value(usize),
    Case(usize),
    Remove(usize),
    Add,
    Sort,
    Direction,
    Limit,
    Save,
    Cancel,
}

impl Row {
    pub fn selectable(self) -> bool {
        !matches!(self, Row::Separator | Row::Heading(_))
    }
}

/// The rule editor: a new playlist (`id` None) or an existing one's rules.
pub struct Editor {
    pub id: Option<i64>,
    pub name: String,
    pub rules: Rules,
    /// Index into [`Editor::rows`].
    pub cur: usize,
    pub offset: usize,
    pub dirty: bool,
    pub preview: Option<Preview>,
    pub error: Option<String>,
    /// Answers to older previews are dropped.
    pub generation: u64,
}

impl Editor {
    pub fn new(id: Option<i64>, name: String, rules: Rules) -> Self {
        Self { id, name, rules, cur: 0, offset: 0, dirty: false, preview: None, error: None, generation: 0 }
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Name, Row::Match, Row::Separator];
        for (i, c) in self.rules.conditions.iter().enumerate() {
            rows.extend([Row::Heading(i), Row::Field(i), Row::Op(i), Row::Value(i)]);
            if c.has_case() {
                rows.push(Row::Case(i));
            }
            rows.push(Row::Remove(i));
        }
        rows.extend([Row::Add, Row::Separator, Row::Sort]);
        if self.rules.sort.is_some() {
            rows.push(Row::Direction);
        }
        rows.extend([Row::Limit, Row::Separator, Row::Save, Row::Cancel]);
        rows
    }

    pub fn row(&self) -> Row {
        let rows = self.rows();
        rows.get(self.cur).copied().unwrap_or(Row::Name)
    }

    /// Puts the cursor on `row`, if there is one.
    pub fn select(&mut self, row: Row) {
        if let Some(i) = self.rows().iter().position(|r| *r == row) {
            self.cur = i;
        }
    }

    pub fn step(&mut self, delta: isize) {
        let rows = self.rows();
        let mut left = delta.unsigned_abs();
        let mut i = self.cur as isize;
        while left > 0 {
            i += delta.signum();
            if i < 0 || i as usize >= rows.len() {
                break;
            }
            if rows[i as usize].selectable() {
                self.cur = i as usize;
                left -= 1;
            }
        }
    }

    /// Keeps the cursor on a selectable row after the rows changed.
    pub fn settle(&mut self) {
        let rows = self.rows();
        self.cur = self.cur.min(rows.len() - 1);
        if !rows[self.cur].selectable() {
            self.step(1);
            if !self.rows()[self.cur].selectable() {
                self.step(-1);
            }
        }
    }
}
