//! `GET /api/v1/ui`: the profile, the tabs, the dashboards and their widgets, the actions.
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{lenient_str, lenient_strings, lenient_vec, strings_of};

/// The whole document. `version` changes whenever anything else in it would.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Ui {
	#[serde(deserialize_with = "lenient_str_default")]
	pub version: String,
	pub service: Service,
	#[serde(deserialize_with = "lenient_str_default")]
	pub role: String,
	pub control: Control,
	pub profile: Profile,
	#[serde(deserialize_with = "lenient_strings")]
	pub tabs: Vec<String>,
	/// The dashboard whose widgets are the chips under the computer's name; none when null.
	#[serde(deserialize_with = "lenient_str")]
	pub header: Option<String>,
	#[serde(deserialize_with = "lenient_vec")]
	pub dashboards: Vec<Dashboard>,
	#[serde(deserialize_with = "lenient_vec")]
	pub actions: Vec<Action>,
}

fn lenient_str_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
	Ok(lenient_str(d)?.unwrap_or_default())
}

impl Ui {
	pub fn dashboard(&self, id: &str) -> Option<&Dashboard> {
		self.dashboards.iter().find(|d| d.id == id)
	}

	pub fn action(&self, id: &str) -> Option<&Action> {
		self.actions.iter().find(|a| a.id == id)
	}

	/// The tabs there are dashboards for, once each, in order.
	pub fn tab_ids(&self) -> Vec<String> {
		let mut out: Vec<String> = Vec::new();
		for t in &self.tabs {
			if !out.contains(t) && self.dashboard(t).is_some() {
				out.push(t.clone());
			}
		}
		out
	}

	/// Whether control is on: actions may run (as far as the role goes).
	pub fn control_on(&self) -> bool {
		self.control.enabled
	}

	/// The interval of readings: the profile's, else the service's, else a second.
	pub fn interval_ms(&self) -> u64 {
		self.profile
			.interval_ms
			.filter(|v| *v > 0)
			.or(self.service.interval_ms.filter(|v| *v > 0))
			.unwrap_or(1000)
	}

	/// How far back the service keeps graphs' readings, in ms.
	pub fn history_ms(&self) -> i64 {
		(self.service.history_seconds.filter(|v| *v > 0).unwrap_or(600).min(i64::MAX as u64) as i64).saturating_mul(1000)
	}
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Service {
	#[serde(deserialize_with = "lenient_str_default")]
	pub id: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub name: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub version: String,
	pub interval_ms: Option<u64>,
	pub history_seconds: Option<u64>,
	#[serde(deserialize_with = "lenient_strings")]
	pub features: Vec<String>,
	#[serde(deserialize_with = "lenient_strings")]
	pub endpoints: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Control {
	pub enabled: bool,
	/// `settings`, `held_off` or `settings_unreadable` while control is off.
	#[serde(deserialize_with = "lenient_str")]
	pub off_reason: Option<String>,
}

impl Default for Control {
	fn default() -> Self {
		Control {
			enabled: true,
			off_reason: None,
		}
	}
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Profile {
	#[serde(deserialize_with = "lenient_str_default")]
	pub id: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub name: String,
	pub interval_ms: Option<u64>,
	pub fahrenheit: bool,
	pub network_bits: bool,
	pub confirm_actions: bool,
}

impl Default for Profile {
	fn default() -> Self {
		Profile {
			id: String::new(),
			name: String::new(),
			interval_ms: None,
			fahrenheit: false,
			network_bits: false,
			confirm_actions: true,
		}
	}
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Dashboard {
	#[serde(deserialize_with = "lenient_str_default")]
	pub id: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub title: String,
	#[serde(deserialize_with = "lenient_str")]
	pub icon: Option<String>,
	#[serde(deserialize_with = "lenient_vec")]
	pub widgets: Vec<Widget>,
}

impl Dashboard {
	/// Every widget of it, those in groups too, depth first.
	pub fn all_widgets(&self) -> Vec<&Widget> {
		fn walk<'a>(ws: &'a [Widget], out: &mut Vec<&'a Widget>) {
			for w in ws {
				out.push(w);
				walk(&w.widgets, out);
			}
		}
		let mut out = Vec::new();
		walk(&self.widgets, &mut out);
		out
	}
}

/// One widget as `ui` describes it, resolved by the service. What every type has is typed; the
/// keys of its own type are read from `raw` with the accessors below, so a widget of a type this
/// client doesn't know (or a key it doesn't) still decodes.
#[derive(Debug, Clone, Default)]
pub struct Widget {
	pub id: String,
	/// Its `type`: `value`, `gauge`, … or one this client doesn't know.
	pub kind: String,
	/// Its width in columns of four, 1–4.
	pub span: u8,
	pub label: Option<String>,
	pub icon: Option<String>,
	pub color: Option<String>,
	/// The dashboard it opens.
	pub open: Option<String>,
	/// A group's widgets.
	pub widgets: Vec<Widget>,
	/// The whole object as it came.
	pub raw: Value,
}

impl<'de> Deserialize<'de> for Widget {
	fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let v = Value::deserialize(d)?;
		if !v.is_object() {
			return Err(serde::de::Error::custom("a widget is an object"));
		}
		Ok(Widget::from_value(v))
	}
}

impl Widget {
	/// Never fails: what isn't there, or isn't of its kind, is left at its default.
	pub fn from_value(raw: Value) -> Widget {
		let s = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
		let span = raw.get("span").and_then(Value::as_f64).map(|v| v.clamp(1.0, 4.0) as u8);
		let widgets = match raw.get("widgets") {
			Some(Value::Array(items)) => items.iter().filter(|x| x.is_object()).cloned().map(Widget::from_value).collect(),
			_ => Vec::new(),
		};
		Widget {
			id: s("id").unwrap_or_default(),
			kind: s("type").unwrap_or_default(),
			span: span.unwrap_or(2),
			label: s("label").filter(|l| !l.is_empty()),
			icon: s("icon"),
			color: s("color"),
			open: s("open").filter(|o| !o.is_empty()),
			widgets,
			raw,
		}
	}

	pub fn get(&self, key: &str) -> Option<&Value> {
		self.raw.get(key).filter(|v| !v.is_null())
	}

	pub fn str(&self, key: &str) -> Option<&str> {
		self.raw.get(key).and_then(Value::as_str)
	}

	pub fn num(&self, key: &str) -> Option<f64> {
		self.raw.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
	}

	pub fn bool(&self, key: &str) -> Option<bool> {
		self.raw.get(key).and_then(Value::as_bool)
	}

	pub fn list(&self, key: &str) -> &[Value] {
		self.raw.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
	}

	pub fn strings(&self, key: &str) -> Vec<String> {
		self.raw.get(key).map(strings_of).unwrap_or_default()
	}

	pub fn object(&self, key: &str) -> Option<&Map<String, Value>> {
		self.raw.get(key).and_then(Value::as_object)
	}

	pub fn format(&self) -> Option<&str> {
		self.str("format")
	}

	pub fn unit(&self) -> Option<&str> {
		self.str("unit")
	}

	/// Its own caption, when it holds no values (`caption` a string); a `true` says the state brings it.
	pub fn caption(&self) -> Option<&str> {
		self.str("caption").filter(|c| !c.is_empty())
	}

	/// Whether it has a caption line at all, its own or the state's.
	pub fn has_caption(&self) -> bool {
		self.caption().is_some() || self.bool("caption") == Some(true)
	}

	/// A group or table that folds: `Some(start folded)`.
	pub fn collapsed(&self) -> Option<bool> {
		self.bool("collapsed")
	}

	/// The action it runs.
	pub fn action(&self) -> Option<&str> {
		self.str("action").filter(|a| !a.is_empty())
	}

	/// The parameters it fixes (`params`), as an object.
	pub fn params(&self) -> Map<String, Value> {
		self.object("params").cloned().unwrap_or_default()
	}

	/// Whether it, or one in it, acts on the computer: drawn disabled while control is off.
	pub fn acts(&self) -> bool {
		self.action().is_some() || self.kind == "media" || self.widgets.iter().any(Widget::acts)
	}
}

/// One of `ui`'s actions: what the role may run and the computer can do.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Action {
	pub id: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub name: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub kind: String,
	#[serde(deserialize_with = "lenient_str")]
	pub icon: Option<String>,
	/// Ask before running it (the profile's `confirm_actions` already in it).
	pub confirm: bool,
	/// The phone unlocks first: no meaning in a terminal.
	pub unlock: bool,
	#[serde(deserialize_with = "lenient_vec")]
	pub params: Vec<Param>,
}

impl Action {
	pub fn param(&self, id: &str) -> Option<&Param> {
		self.params.iter().find(|p| p.id == id)
	}
}

/// A parameter of an action: `choice`, `range`, `bool`, `integer`, `number`, `string`, or a kind
/// of a newer service (which the service checks).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Param {
	pub id: String,
	#[serde(deserialize_with = "lenient_str_default")]
	pub kind: String,
	#[serde(deserialize_with = "lenient_str")]
	pub label: Option<String>,
	#[serde(deserialize_with = "lenient_vec")]
	pub choices: Vec<Choice>,
	pub min: Option<f64>,
	pub max: Option<f64>,
	pub step: Option<f64>,
	#[serde(deserialize_with = "lenient_str")]
	pub unit: Option<String>,
	pub default: Option<Value>,
	pub optional: bool,
}

impl Param {
	pub fn name(&self) -> &str {
		self.label.as_deref().unwrap_or(&self.id)
	}

	pub fn choice(&self, value: &str) -> Option<&Choice> {
		self.choices.iter().find(|c| c.value == value)
	}
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Choice {
	pub value: String,
	#[serde(deserialize_with = "lenient_str")]
	pub label: Option<String>,
	/// What the person has to type before it runs (a station's command, the last monitor's name).
	#[serde(deserialize_with = "lenient_str")]
	pub confirm_text: Option<String>,
}

impl Choice {
	pub fn name(&self) -> &str {
		self.label.as_deref().unwrap_or(&self.value)
	}
}
