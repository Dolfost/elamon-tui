//! `GET /api/v1/stream`: its lines, and `POST /api/v1/stream/{id}`'s body.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A line of the stream by its `type`; what isn't one this client reads is `Other`.
#[derive(Debug, Clone)]
pub enum Line {
	/// First: the stream's id (for changing what it sends) and the version of `ui` now.
	Open {
		stream: String,
		ui: Option<String>,
	},
	/// The states of the dashboard on screen and of the header, every interval.
	Data(Data),
	/// `ui` changed: fetch it again when the version differs; `endpoints` are where the computer is now.
	Ui {
		ui: String,
		endpoints: Vec<String>,
	},
	Other,
}

impl Line {
	pub fn read(v: Value) -> Line {
		match v.get("type").and_then(Value::as_str) {
			Some("open") => match v.get("stream").and_then(Value::as_str) {
				Some(stream) => Line::Open {
					stream: stream.to_owned(),
					ui: v.get("ui").and_then(Value::as_str).map(str::to_owned),
				},
				None => Line::Other,
			},
			Some("data") => Data::from_value(v).map(Line::Data).unwrap_or(Line::Other),
			Some("ui") => match v.get("ui").and_then(Value::as_str) {
				Some(ui) => Line::Ui {
					ui: ui.to_owned(),
					endpoints: v.get("endpoints").map(super::strings_of).unwrap_or_default(),
				},
				None => Line::Other,
			},
			_ => Line::Other,
		}
	}
}

/// A `data` line (or a snapshot, which is one without `type`).
#[derive(Debug, Clone, Default)]
pub struct Data {
	/// The service's time of the reading, Unix ms.
	pub t: i64,
	pub dashboard: String,
	/// Each widget's state by its id, those in groups and the header's included.
	pub widgets: Map<String, Value>,
	/// The first line of a dashboard: each graph's and spark's points so far.
	pub history: Option<Map<String, Value>>,
}

impl Data {
	/// None for an object without a dashboard or widgets.
	pub fn from_value(v: Value) -> Option<Data> {
		let Value::Object(mut o) = v else { return None };
		let dashboard = o.get("dashboard")?.as_str()?.to_owned();
		let Some(Value::Object(widgets)) = o.remove("widgets") else {
			return None;
		};
		let t = o.get("t").and_then(Value::as_f64).map(|t| t as i64).unwrap_or(0);
		let history = match o.remove("history") {
			Some(Value::Object(h)) => Some(h),
			_ => None,
		};
		Some(Data {
			t,
			dashboard,
			widgets,
			history,
		})
	}

	/// The history of one widget in this line, when it has one.
	pub fn history_of(&self, id: &str) -> Option<HistEntry> {
		self.history.as_ref()?.get(id).map(HistEntry::from_value)
	}
}

/// A graph's points so far: `t` Unix ms oldest first, one array of `v` per series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HistEntry {
	pub t: Vec<i64>,
	pub v: Vec<Vec<Option<f64>>>,
}

impl HistEntry {
	pub fn from_value(v: &Value) -> HistEntry {
		let t = v
			.get("t")
			.and_then(Value::as_array)
			.map(|ts| ts.iter().map(|x| x.as_f64().unwrap_or(0.0) as i64).collect())
			.unwrap_or_default();
		let v = v
			.get("v")
			.and_then(Value::as_array)
			.map(|series| {
				series
					.iter()
					.map(|s| {
						s.as_array()
							.map(|xs| xs.iter().map(|x| x.as_f64().filter(|f| f.is_finite())).collect())
							.unwrap_or_default()
					})
					.collect()
			})
			.unwrap_or_default();
		HistEntry { t, v }
	}
}

/// A log's filter: the least level, and words its lines hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogFilter {
	pub level: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub search: Option<String>,
}

/// `POST /api/v1/stream/{id}`: each key optional; `null` in `sort` or `log` returns that widget to
/// its own order or filter.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamChange {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub dashboard: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub interval: Option<u64>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub sort: BTreeMap<String, Option<String>>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub log: BTreeMap<String, Option<LogFilter>>,
}

impl StreamChange {
	pub fn is_empty(&self) -> bool {
		self.dashboard.is_none() && self.interval.is_none() && self.sort.is_empty() && self.log.is_empty()
	}
}
