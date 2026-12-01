//! The values an action needs that the widget leaves open, asked in a form (the page's
//! `paramDialog`, the app's `ParamForm`): a choice among its labels, a number on its range's
//! steps, a switch, or typed; each prefilled with its default and checked as the service checks
//! it before the form lets the action go on.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Map, Value, json};

use super::words;
use crate::proto::Param;

const EPSILON: f64 = 1e-9;
/// Steps a range moves with PgUp/PgDn or Shift and an arrow.
const BIG_STEP: f64 = 10.0;

/// A parameter being filled in.
pub struct Field {
	pub param: Param,
	pub value: Value,
	/// What is typed, for a number, a text, or a range typed into.
	pub text: String,
	/// Why it can't go as it is: what it takes, or what the computer said of it.
	pub error: Option<String>,
	/// A range's text is its value as set by the keys: a digit typed starts it anew.
	fresh: bool,
}

impl Field {
	fn new(p: Param) -> Field {
		let value = initial(&p);
		let text = text_of(&value);
		Field {
			param: p,
			value,
			text,
			error: None,
			fresh: true,
		}
	}

	/// Typed into, as text.
	pub fn typed(&self) -> bool {
		!matches!(self.param.kind.as_str(), "choice" | "bool" | "range")
	}

	pub fn valid(&self) -> bool {
		valid(&self.param, &self.value)
	}

	/// What it takes, in words: "0–100 %, steps of 5", "a whole number".
	pub fn takes(&self) -> String {
		let p = &self.param;
		match p.kind.as_str() {
			"range" => {
				let (min, max) = (p.min.unwrap_or(0.0), p.max.unwrap_or(f64::MAX));
				let unit = p.unit.as_deref().filter(|u| !u.is_empty());
				let span = format!("{}–{}", crate::format::round(min, decimals(min)), words::number(max, unit));
				match p.step.filter(|s| *s > 0.0) {
					Some(s) => format!("{span}, steps of {}", crate::format::round(s, decimals(s))),
					None => span,
				}
			}
			"integer" => "a whole number".into(),
			"number" => "a number".into(),
			"choice" => "one of its choices".into(),
			"bool" => "yes or no".into(),
			_ => "text".into(),
		}
	}

	/// ←/→ (`by` steps; a choice its next): the next choice, a step of the range, the switch.
	fn nudge(&mut self, by: f64) {
		let p = &self.param;
		match p.kind.as_str() {
			"choice" if !p.choices.is_empty() => {
				let n = p.choices.len() as i64;
				let i = self
					.value
					.as_str()
					.and_then(|v| p.choices.iter().position(|c| c.value == v))
					.map(|i| i as i64)
					.unwrap_or(if by > 0.0 { -1 } else { 0 });
				let next = (i + by.signum() as i64).rem_euclid(n) as usize;
				self.value = json!(p.choices[next].value);
			}
			"bool" => self.value = json!(!self.value.as_bool().unwrap_or(false)),
			"range" => {
				let step = p.step.filter(|s| *s > 0.0).unwrap_or(1.0);
				let base = p.min.unwrap_or(0.0);
				let now = self.value.as_f64().or(p.min).unwrap_or(0.0);
				// From a value between steps, the step on that side first.
				let k = (now - base) / step;
				let k = if by > 0.0 { (k + EPSILON).floor() } else { (k - EPSILON).ceil() };
				self.value = as_number(snap(base + (k + by) * step, p), p);
				self.text = text_of(&self.value);
				self.fresh = true;
			}
			_ => {}
		}
		self.error = None;
	}

	/// Home and End: a range's ends.
	fn end(&mut self, last: bool) {
		let p = &self.param;
		if p.kind == "range"
			&& let Some(v) = if last { p.max } else { p.min }
		{
			self.value = as_number(snap(v, p), p);
			self.text = text_of(&self.value);
			self.fresh = true;
			self.error = None;
		}
	}

	fn type_char(&mut self, c: char) {
		let range = self.param.kind == "range";
		if !self.typed() && !(range && (c.is_ascii_digit() || matches!(c, '.' | ',' | '-'))) {
			return;
		}
		if range && self.fresh {
			// Typing over a range starts it anew.
			self.text.clear();
		}
		self.fresh = false;
		self.text.push(c);
		self.reparse();
	}

	fn backspace(&mut self) {
		self.fresh = false;
		self.text.pop();
		self.reparse();
	}

	fn clear(&mut self) {
		self.text.clear();
		self.reparse();
	}

	fn reparse(&mut self) {
		let t = self.text.trim();
		let number = || {
			t.replace(',', ".")
				.parse::<f64>()
				.ok()
				.filter(|n| n.is_finite())
				.map(|n| json!(n))
				.unwrap_or(Value::Null)
		};
		self.value = match self.param.kind.as_str() {
			"integer" => t.parse::<i64>().map(|n| json!(n)).unwrap_or(Value::Null),
			"number" => number(),
			"range" => match number().as_f64() {
				Some(n) => as_number(n, &self.param),
				None => Value::Null,
			},
			_ => json!(self.text),
		};
		self.error = None;
	}
}

/// A value as a field shows it typed.
fn text_of(v: &Value) -> String {
	match v {
		Value::Null => String::new(),
		Value::String(s) => s.clone(),
		v => v.to_string(),
	}
}

fn decimals(v: f64) -> usize {
	if v.fract() == 0.0 { 0 } else { 2 }
}

fn whole(v: f64) -> bool {
	v.is_finite() && v.fract() == 0.0
}

/// `v` as the number `p` takes: an integer where its step and start are whole.
pub fn as_number(v: f64, p: &Param) -> Value {
	if whole(p.step.unwrap_or(1.0)) && whole(p.min.unwrap_or(0.0)) && whole(v) {
		json!(v as i64)
	} else {
		json!(v)
	}
}

/// `v` on `p`'s range and step, the nearest it takes.
pub fn snap(v: f64, p: &Param) -> f64 {
	let Some(min) = p.min else { return v };
	let max = p.max.unwrap_or(f64::MAX);
	let on = match p.step.filter(|s| *s > 0.0) {
		Some(step) => min + ((v - min) / step).round() * step,
		None => v,
	};
	on.clamp(min, max)
}

/// What the form starts with: its default, else the first choice, the range's start, or off.
pub fn initial(p: &Param) -> Value {
	if let Some(d) = p.default.clone().filter(|d| !d.is_null()) {
		return d;
	}
	match p.kind.as_str() {
		"choice" => p.choices.first().map(|c| json!(c.value)).unwrap_or(Value::Null),
		"range" => p.min.map(|m| as_number(m, p)).unwrap_or(Value::Null),
		"bool" => json!(false),
		_ => Value::Null,
	}
}

/// Whether `v` is a value `p` takes, as the service checks it (none: its default, if it has one).
pub fn valid(p: &Param, v: &Value) -> bool {
	if v.is_null() {
		return p.optional || p.default.as_ref().is_some_and(|d| !d.is_null());
	}
	match p.kind.as_str() {
		"choice" => v.as_str().is_some_and(|s| p.choice(s).is_some()),
		"bool" => v.is_boolean(),
		"string" => v.is_string(),
		"integer" => v.as_f64().is_some_and(whole),
		"number" => v.as_f64().is_some_and(f64::is_finite),
		"range" => v.as_f64().is_some_and(|n| {
			if !n.is_finite() {
				return false;
			}
			let (min, max) = (p.min.unwrap_or(f64::MIN), p.max.unwrap_or(f64::MAX));
			if n < min - EPSILON || n > max + EPSILON {
				return false;
			}
			match p.step.filter(|s| *s > 0.0) {
				Some(step) => {
					let k = (n - p.min.unwrap_or(0.0)) / step;
					(k - k.round()).abs() < EPSILON
				}
				None => true,
			}
		}),
		// A kind from a newer service: the service checks it.
		_ => true,
	}
}

/// The parameters a form asks for: those `fixed` leaves open that must be given.
pub fn asked(params: &[Param], fixed: &Map<String, Value>) -> Vec<Param> {
	params
		.iter()
		.filter(|p| !fixed.contains_key(&p.id) && !p.optional)
		.cloned()
		.collect()
}

pub struct Form {
	pub title: String,
	pub fields: Vec<Field>,
	pub cursor: usize,
}

pub enum FormStep {
	Stay,
	Cancel,
	Done(Map<String, Value>),
}

impl Form {
	pub fn new(params: Vec<Param>, title: String) -> Form {
		Form {
			title,
			fields: params.into_iter().map(Field::new).collect(),
			cursor: 0,
		}
	}

	/// One choice alone: drawn as a list to pick from, ↑/↓ moving through it.
	pub fn picker(&self) -> bool {
		self.fields.len() == 1 && self.fields[0].param.kind == "choice" && !self.fields[0].param.choices.is_empty()
	}

	/// The values given, as the action takes them (none: its default).
	pub fn values(&self) -> Map<String, Value> {
		self.fields.iter().map(|f| (f.param.id.clone(), f.value.clone())).collect()
	}

	/// The computer didn't take `param`'s value (400 `bad_param`): said on its field, the cursor
	/// on it. False when the form has no such field.
	pub fn refused(&mut self, param: &str) -> bool {
		match self.fields.iter().position(|f| f.param.id == param) {
			Some(i) => {
				self.cursor = i;
				self.fields[i].error = Some("The computer didn’t take this value".into());
				true
			}
			None => false,
		}
	}

	pub fn key(&mut self, key: KeyEvent) -> FormStep {
		let n = self.fields.len().max(1);
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);
		let picker = self.picker();
		let Some(f) = self.fields.get_mut(self.cursor) else {
			return match key.code {
				KeyCode::Esc => FormStep::Cancel,
				KeyCode::Enter => FormStep::Done(Map::new()),
				_ => FormStep::Stay,
			};
		};
		match key.code {
			KeyCode::Esc => return FormStep::Cancel,
			KeyCode::Char('c') if ctrl => return FormStep::Cancel,
			KeyCode::Enter => return self.submit(),
			KeyCode::Up | KeyCode::Char('k') if picker => f.nudge(-1.0),
			KeyCode::Down | KeyCode::Char('j') if picker => f.nudge(1.0),
			KeyCode::Up | KeyCode::BackTab => self.cursor = (self.cursor + n - 1) % n,
			KeyCode::Down | KeyCode::Tab => self.cursor = (self.cursor + 1) % n,
			KeyCode::Left | KeyCode::Right if !f.typed() => {
				let sign = if key.code == KeyCode::Right { 1.0 } else { -1.0 };
				f.nudge(if shift && f.param.kind == "range" { sign * BIG_STEP } else { sign });
			}
			KeyCode::PageUp | KeyCode::PageDown if f.param.kind == "range" => {
				f.nudge(if key.code == KeyCode::PageUp { BIG_STEP } else { -BIG_STEP })
			}
			KeyCode::Home | KeyCode::End => f.end(key.code == KeyCode::End),
			KeyCode::Char(' ') if matches!(f.param.kind.as_str(), "bool" | "choice") => f.nudge(1.0),
			KeyCode::Char(c @ ('y' | 'n')) if f.param.kind == "bool" => {
				f.value = json!(c == 'y');
				f.error = None;
			}
			KeyCode::Char('u') if ctrl => f.clear(),
			KeyCode::Backspace => f.backspace(),
			KeyCode::Char(c) if !ctrl => f.type_char(c),
			_ => {}
		}
		FormStep::Stay
	}

	/// Enter: the values, once each is one its parameter takes; else the first that isn't, saying
	/// what it takes.
	fn submit(&mut self) -> FormStep {
		match self.fields.iter().position(|f| !f.valid()) {
			Some(i) => {
				self.cursor = i;
				let f = &mut self.fields[i];
				f.error = Some(if f.value.is_null() && f.text.trim().is_empty() {
					format!("Needed: {}", f.takes())
				} else {
					format!("It takes {}", f.takes())
				});
				FormStep::Stay
			}
			None => FormStep::Done(self.values()),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn param(v: Value) -> Param {
		serde_json::from_value(v).expect("param")
	}

	fn press(f: &mut Form, code: KeyCode) -> FormStep {
		f.key(KeyEvent::from(code))
	}

	fn typed(f: &mut Form, s: &str) {
		for c in s.chars() {
			press(f, KeyCode::Char(c));
		}
	}

	#[test]
	fn values_checked_as_the_service_checks_them() {
		let speed = param(json!({"id": "speed", "kind": "range", "min": 0, "max": 100, "step": 5, "unit": "%", "default": 50}));
		assert!(valid(&speed, &json!(55)));
		assert!(valid(&speed, &json!(55.0)));
		assert!(!valid(&speed, &json!(53)));
		assert!(!valid(&speed, &json!(105)));
		assert!(!valid(&speed, &json!(-5)));
		assert!(!valid(&speed, &json!("55")));
		// None: its default goes.
		assert!(valid(&speed, &Value::Null));
		assert_eq!(snap(53.0, &speed), 55.0);
		assert_eq!(snap(130.0, &speed), 100.0);
		assert_eq!(as_number(55.0, &speed), json!(55));
		let tenths = param(json!({"id": "v", "kind": "range", "min": 0.5, "max": 2, "step": 0.1}));
		assert!(valid(&tenths, &json!(0.7)));
		assert!(!valid(&tenths, &json!(0.75)));
		assert_eq!(as_number(1.0, &tenths), json!(1.0));
		let pid = param(json!({"id": "pid", "kind": "integer"}));
		assert!(valid(&pid, &json!(4242)));
		assert!(!valid(&pid, &json!(4.5)));
		assert!(!valid(&pid, &Value::Null));
		assert!(!valid(&pid, &json!("4242")));
		let pos = param(json!({"id": "position", "kind": "number", "unit": "s"}));
		assert!(valid(&pos, &json!(12.5)));
		assert!(!valid(&pos, &json!(true)));
		let name = param(json!({"id": "player", "kind": "string"}));
		assert!(valid(&name, &json!("")));
		assert!(!valid(&name, &json!(1)));
		let mode = param(json!({"id": "mode", "kind": "choice", "choices": [{"value": "a"}, {"value": "b"}]}));
		assert!(valid(&mode, &json!("b")));
		assert!(!valid(&mode, &json!("c")));
		let verify = param(json!({"id": "verify", "kind": "bool"}));
		assert!(valid(&verify, &json!(false)));
		assert!(!valid(&verify, &json!("false")));
		let newer = param(json!({"id": "x", "kind": "colour"}));
		assert!(valid(&newer, &json!("#fff")));
		let optional = param(json!({"id": "start", "kind": "integer", "optional": true}));
		assert!(valid(&optional, &Value::Null));
	}

	#[test]
	fn defaults_prefilled_then_changed_by_keys() {
		let mut f = Form::new(
			vec![
				param(
					json!({"id": "mode", "kind": "choice", "choices": [{"value": "server", "label": "Server"}, {"value": "desktop", "label": "Desktop"}], "default": "desktop"}),
				),
				param(json!({"id": "speed", "kind": "range", "min": 0, "max": 100, "step": 5, "unit": "%", "default": 50})),
				param(json!({"id": "verify", "kind": "bool", "default": true})),
				param(json!({"id": "pid", "kind": "integer"})),
				param(json!({"id": "pos", "kind": "number"})),
				param(json!({"id": "note", "kind": "string"})),
			],
			"Run".into(),
		);
		assert!(!f.picker());
		assert_eq!(f.values()["mode"], json!("desktop"));
		assert_eq!(f.values()["speed"], json!(50));
		assert_eq!(f.values()["verify"], json!(true));
		// The choice turns round.
		press(&mut f, KeyCode::Right);
		assert_eq!(f.values()["mode"], json!("server"));
		press(&mut f, KeyCode::Down);
		press(&mut f, KeyCode::Right);
		assert_eq!(f.values()["speed"], json!(55));
		press(&mut f, KeyCode::PageDown);
		assert_eq!(f.values()["speed"], json!(5));
		press(&mut f, KeyCode::End);
		assert_eq!(f.values()["speed"], json!(100));
		// A range typed into, then put on its step by Enter's check.
		typed(&mut f, "42");
		assert_eq!(f.values()["speed"], json!(42));
		press(&mut f, KeyCode::Down);
		typed(&mut f, "n");
		assert_eq!(f.values()["verify"], json!(false));
		press(&mut f, KeyCode::Down);
		typed(&mut f, "12x");
		assert_eq!(f.values()["pid"], Value::Null);
		// Enter: on the first that isn't right, saying what it takes.
		assert!(matches!(press(&mut f, KeyCode::Enter), FormStep::Stay));
		assert_eq!(f.cursor, 1);
		assert_eq!(f.fields[1].error.as_deref(), Some("It takes 0–100%, steps of 5"));
		// From between two steps, the one on that side.
		press(&mut f, KeyCode::Left);
		assert_eq!(f.values()["speed"], json!(40));
		assert!(matches!(press(&mut f, KeyCode::Enter), FormStep::Stay));
		assert_eq!(f.cursor, 3);
		assert_eq!(f.fields[3].error.as_deref(), Some("It takes a whole number"));
		press(&mut f, KeyCode::Backspace);
		assert_eq!(f.values()["pid"], json!(12));
		assert!(matches!(press(&mut f, KeyCode::Enter), FormStep::Stay));
		assert_eq!(f.cursor, 4);
		assert_eq!(f.fields[4].error.as_deref(), Some("Needed: a number"));
		typed(&mut f, "2,5");
		assert_eq!(f.values()["pos"], json!(2.5));
		// A text never typed into is none, which a required one can't be; typed, even empty, it is.
		assert!(matches!(press(&mut f, KeyCode::Enter), FormStep::Stay));
		assert_eq!(f.cursor, 5);
		typed(&mut f, "a");
		press(&mut f, KeyCode::Backspace);
		match press(&mut f, KeyCode::Enter) {
			FormStep::Done(v) => {
				assert_eq!(v["note"], json!(""));
				assert_eq!(v["mode"], json!("server"));
				assert_eq!(v["speed"], json!(40));
				assert_eq!(v["verify"], json!(false));
			}
			_ => panic!("not done"),
		}
		assert!(matches!(press(&mut f, KeyCode::Esc), FormStep::Cancel));
	}

	#[test]
	fn one_choice_is_a_list_to_pick_from() {
		let mut f = Form::new(
			vec![param(
				json!({"id": "profile", "kind": "choice", "choices": [{"value": "a"}, {"value": "b"}, {"value": "c"}]}),
			)],
			"Profile".into(),
		);
		assert!(f.picker());
		press(&mut f, KeyCode::Down);
		press(&mut f, KeyCode::Down);
		press(&mut f, KeyCode::Down);
		assert_eq!(f.values()["profile"], json!("a"));
		press(&mut f, KeyCode::Up);
		assert_eq!(f.values()["profile"], json!("c"));
	}

	#[test]
	fn what_the_computer_refused_is_said_on_its_field() {
		let mut f = Form::new(
			vec![
				param(json!({"id": "a", "kind": "string"})),
				param(json!({"id": "b", "kind": "string"})),
			],
			"T".into(),
		);
		assert!(f.refused("b"));
		assert_eq!(f.cursor, 1);
		assert!(f.fields[1].error.is_some());
		assert!(!f.refused("c"));
		typed(&mut f, "x");
		assert!(f.fields[1].error.is_none());
	}
}
