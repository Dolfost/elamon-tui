//! A widget's state as the stream sends it (protocol.md, "A widget's state"), read through typed
//! accessors over the JSON: a state is whatever its type needs, and a newer service may add to it.
use serde::Deserialize;
use serde_json::{Map, Value};

/// One widget's state from a `data` line.
#[derive(Debug, Clone, Copy)]
pub struct State<'a>(pub &'a Value);

impl<'a> State<'a> {
	/// `v`: the value (a number, a string, a bool), null when missing.
	pub fn v(&self) -> &'a Value {
		self.0.get("v").unwrap_or(&Value::Null)
	}

	/// `v` as a number, when it is one.
	pub fn num(&self) -> Option<f64> {
		self.v().as_f64().filter(|v| v.is_finite())
	}

	/// The word the service gave in place of the value (a `map`, or `empty` for a missing one).
	pub fn text(&self) -> Option<&'a str> {
		self.0.get("text").and_then(Value::as_str)
	}

	/// `normal`, `warning`, `critical`, or none.
	pub fn level(&self) -> Option<&'a str> {
		self.0.get("level").and_then(Value::as_str)
	}

	/// How far it has turned toward the next level, 0–1.
	pub fn blend(&self) -> f64 {
		self.0.get("blend").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0)
	}

	/// `max` when it is an address (it changes).
	pub fn max(&self) -> Option<f64> {
		self.0.get("max").and_then(Value::as_f64).filter(|v| v.is_finite())
	}

	pub fn caption(&self) -> Option<&'a str> {
		self.0.get("caption").and_then(Value::as_str).filter(|c| !c.is_empty())
	}

	/// A control the service turned off (`enabled: false`); on otherwise.
	pub fn enabled(&self) -> bool {
		self.0.get("enabled").and_then(Value::as_bool) != Some(false)
	}

	/// `v` as numbers (a graph's newest point of each series, a bars' values).
	pub fn values(&self) -> Vec<Option<f64>> {
		match self.v() {
			Value::Array(xs) => xs.iter().map(|x| x.as_f64().filter(|f| f.is_finite())).collect(),
			_ => Vec::new(),
		}
	}

	pub fn strings(&self, key: &str) -> Vec<Option<String>> {
		match self.0.get(key) {
			Some(Value::Array(xs)) => xs.iter().map(|x| x.as_str().map(str::to_owned)).collect(),
			_ => Vec::new(),
		}
	}

	/// A list's items: each a state of its own (`v`, `text`, `level`).
	pub fn items(&self) -> Vec<State<'a>> {
		match self.0.get("items") {
			Some(Value::Array(xs)) => xs.iter().map(State).collect(),
			_ => Vec::new(),
		}
	}

	/// A table's rows, in the table's order.
	pub fn rows(&self) -> Vec<Row> {
		decode_list(self.0.get("rows"))
	}

	/// How many rows the table has in all (more than it sent, past its `limit`).
	pub fn total(&self) -> Option<u64> {
		self.0.get("total").and_then(Value::as_u64)
	}

	/// A timeline's segments, oldest first.
	pub fn segments(&self) -> Vec<Segment> {
		decode_list(self.0.get("segments"))
	}

	/// A log's lines, oldest first.
	pub fn lines(&self) -> Vec<LogLine> {
		decode_list(self.0.get("lines"))
	}

	/// A log's lines replace those held.
	pub fn reset(&self) -> bool {
		self.0.get("reset").and_then(Value::as_bool) == Some(true)
	}

	/// Lines the stream left out before these.
	pub fn more(&self) -> u64 {
		self.0.get("more").and_then(Value::as_u64).unwrap_or(0)
	}

	pub fn note(&self) -> Option<&'a str> {
		self.0.get("note").and_then(Value::as_str).filter(|n| !n.is_empty())
	}

	/// The media players.
	pub fn players(&self) -> Vec<Player> {
		decode_list(self.0.get("players"))
	}

	/// The computer's volume (%) and whether it is muted, where it can be read.
	pub fn volume(&self) -> Option<(f64, bool)> {
		let v = self.0.get("volume")?;
		Some((
			v.get("level").and_then(Value::as_f64)?,
			v.get("muted").and_then(Value::as_bool).unwrap_or(false),
		))
	}
}

fn decode_list<T: serde::de::DeserializeOwned>(v: Option<&Value>) -> Vec<T> {
	match v {
		Some(Value::Array(xs)) => xs.iter().filter_map(|x| serde_json::from_value(x.clone()).ok()).collect(),
		_ => Vec::new(),
	}
}

/// A table's row: its key, its level, and the fields its columns, `expand` and actions need.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Row {
	#[serde(deserialize_with = "key_string")]
	pub key: String,
	pub level: Option<String>,
	pub blend: Option<f64>,
	pub f: Map<String, Value>,
}

/// A row's key as text, whether it came as a string or a number.
fn key_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
	Ok(match Value::deserialize(d)? {
		Value::String(s) => s,
		Value::Null => String::new(),
		other => other.to_string(),
	})
}

/// A stretch of a timeline: `line`, `battery` or `none`, from and to Unix ms.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Segment {
	pub from: i64,
	pub to: i64,
	pub state: String,
}

/// A line of a log: `c` the journal's time in µs (for `/log`'s `before`), `t` in ms.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LogLine {
	pub c: i64,
	pub t: i64,
	pub level: Option<String>,
	pub unit: Option<String>,
	pub id: Option<String>,
	pub text: String,
}

/// A media player (MPRIS).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Player {
	pub id: String,
	pub name: String,
	/// `Playing`, `Paused` or `Stopped`.
	pub status: String,
	pub title: Option<String>,
	pub artist: Option<String>,
	pub album: Option<String>,
	/// Seconds.
	pub length: Option<f64>,
	pub position: Option<f64>,
	pub volume: Option<f64>,
	pub has_art: bool,
	pub can_next: bool,
	pub can_previous: bool,
	pub can_play: bool,
	pub can_pause: bool,
	pub can_seek: bool,
}
