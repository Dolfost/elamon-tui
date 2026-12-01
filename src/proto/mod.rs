//! The protocol's shapes (elamon's docs/protocol.md), as serde types. Every type here takes what
//! the service sends leniently: unknown fields are ignored, a missing one takes its default, and a
//! list item that doesn't decode (a widget, an action, a parameter of a newer service) is dropped
//! or kept as its raw JSON rather than failing the whole document.
pub mod answers;
pub mod state;
pub mod stream;
pub mod ui;

pub use answers::{ActionRequest, ActionResult, ErrorBody, Hello, HistoryAnswer, LogAnswer, PairAnswer, PairRequest, Previous};
pub use state::{LogLine, Player, Row, Segment, State};
pub use stream::{Data, HistEntry, Line, LogFilter, StreamChange};
pub use ui::{Action, Choice, Param, Ui, Widget};

/// The API this client speaks (`hello.api`).
pub const API: u64 = 2;

/// Every widget type this client draws, as `ui`, the stream and a snapshot are asked for them.
pub const WIDGETS: &str = "value,gauge,meter,status,bars,graph,list,table,button,toggle,select,slider,text,group,media,timeline,log";

/// A list of `T` from whatever JSON is there: items that don't decode are left out, and anything
/// but an array (null, a missing key) is an empty list. A newer service's item never takes the
/// document down with it.
pub(crate) fn lenient_vec<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
	D: serde::Deserializer<'de>,
	T: serde::de::DeserializeOwned,
{
	use serde::Deserialize;
	let v = serde_json::Value::deserialize(d)?;
	Ok(match v {
		serde_json::Value::Array(items) => items.into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect(),
		_ => Vec::new(),
	})
}

/// A list of strings from whatever JSON is there: anything but a string in it is left out.
pub(crate) fn lenient_strings<'de, D>(d: D) -> Result<Vec<String>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	use serde::Deserialize;
	let v = serde_json::Value::deserialize(d)?;
	Ok(strings_of(&v))
}

pub(crate) fn strings_of(v: &serde_json::Value) -> Vec<String> {
	match v {
		serde_json::Value::Array(items) => items.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
		_ => Vec::new(),
	}
}

/// An optional string from whatever JSON is there: anything but a string is none.
pub(crate) fn lenient_str<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	use serde::Deserialize;
	let v = serde_json::Value::deserialize(d)?;
	Ok(v.as_str().map(str::to_owned))
}

#[cfg(test)]
mod tests;
