//! The answers of the other routes: `hello`, `pair`, `/history`, `/log`, an action's, an error's.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::state::{LogLine, Segment};
use super::{lenient_str, lenient_strings, lenient_vec};

/// `GET /api/v1/hello`: which service this is; anyone may ask.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Hello {
	pub app: String,
	pub api: u64,
	pub widgets: u64,
	pub id: String,
	pub name: String,
	pub version: String,
	pub min_app: String,
	/// The SHA-256 of the certificate it presents (since 0.11).
	#[serde(deserialize_with = "lenient_str", skip_serializing_if = "Option::is_none")]
	pub fingerprint: Option<String>,
}

/// `POST /api/v1/pair`'s body.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct PairRequest {
	pub code: String,
	pub device: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub previous: Option<Previous>,
}

/// The entry this client had on that computer, as proof it is the same client pairing again.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Previous {
	pub client_id: String,
	pub token: String,
}

/// `POST /api/v1/pair`'s answer (and `rekey`'s).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PairAnswer {
	pub token: String,
	pub client_id: String,
	pub id: String,
	pub name: String,
	pub role: String,
	pub profile: String,
	#[serde(deserialize_with = "lenient_strings")]
	pub endpoints: Vec<String>,
}

/// `GET /api/v1/history`: a graph's buckets, or a timeline's segments.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HistoryAnswer {
	pub widget: String,
	pub range: String,
	pub from: i64,
	pub to: i64,
	pub step_ms: i64,
	pub t: Vec<i64>,
	pub v: Vec<Vec<Option<f64>>>,
	#[serde(deserialize_with = "lenient_vec")]
	pub segments: Vec<Segment>,
}

/// `GET /api/v1/log`: older lines, oldest first; `before` where to go on from, none at the start.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LogAnswer {
	pub widget: String,
	#[serde(deserialize_with = "lenient_vec")]
	pub lines: Vec<LogLine>,
	pub before: Option<i64>,
}

/// `POST /api/v1/actions/{id}`'s body: the parameters, and the text typed for one that asks it.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ActionRequest {
	#[serde(default)]
	pub params: serde_json::Map<String, Value>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub confirm_text: Option<String>,
}

/// What an action answered: `ok`, and for one the settings define how its command ended.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActionResult {
	pub ok: bool,
	pub exit_code: Option<i64>,
	pub timed_out: Option<bool>,
	pub output: Option<String>,
}

impl ActionResult {
	pub fn from_value(v: &Value) -> ActionResult {
		let mut r: ActionResult = serde_json::from_value(v.clone()).unwrap_or_default();
		if v.is_null() {
			r.ok = true;
		}
		r
	}

	/// Whether it tells how a command ended (an action the settings define).
	pub fn is_command(&self) -> bool {
		self.exit_code.is_some() || self.timed_out.is_some()
	}
}

/// An error's body: `{ "error": "<code>", "message": "…" }`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ErrorBody {
	pub error: String,
	#[serde(deserialize_with = "lenient_str")]
	pub message: Option<String>,
}
