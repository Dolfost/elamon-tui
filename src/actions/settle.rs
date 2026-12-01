//! What the control widgets share between a press and the stream catching up.
//!
//! - **Settling.** A switch, a choice or a number asked of the computer shows what was asked, as
//!   pending, from the press until a `data` line reports it, or until a while after the answer
//!   (three intervals, four seconds at least: what a monitor or a station takes to say so); then
//!   what the stream says, whatever it is. A refusal or a cancel shows the truth at once. The page
//!   and the app jump back to the last reading until the next line; a terminal redraws at most
//!   twice a second, so a toggle flicking back and forth would be read as having failed.
//! - **Debounce.** A slider, a seek or the volume moved key by key is sent once, with its last
//!   value, a moment after the keys stop (or at once on Enter): "on release", as the page's input
//!   sends on `change`.
//! - **Presses.** A key held down repeats: a press that comes within a moment of the one before (or
//!   of the end of its run) is the key repeating, and runs nothing; neither does a press while its
//!   request is out.
use serde_json::Value;

use crate::ui::widgets::ActionEnd;

/// How long a moved value waits for more keys before it is sent.
pub const DEBOUNCE_MS: i64 = 600;
/// How long after its answer an asked value stays shown at least while the stream hasn't said it.
pub const SETTLE_MIN_MS: i64 = 4_000;
/// A press this soon after the last press, or the end of its run, is the key repeating.
pub const REPEAT_MS: i64 = 700;

/// Whether two values of a state are the same value: a number as a number whatever its writing
/// (`"1"`, `1`, `1.0`; the stream rounds to a tenth), a bool as a bool, text as text.
pub fn same(a: &Value, b: &Value) -> bool {
	let num = |v: &Value| match v {
		Value::Number(n) => n.as_f64(),
		Value::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
		_ => None,
	};
	if let (Some(x), Some(y)) = (num(a), num(b)) {
		return (x - y).abs() < 0.051;
	}
	match (a, b) {
		(Value::String(x), Value::String(y)) => x == y,
		_ => a == b,
	}
}

/// A value asked of the computer, shown until the stream says so.
#[derive(Debug, Default)]
pub struct Settle {
	asked: Option<Value>,
	/// Its request is out (or a dialog asks about it).
	running: bool,
	/// When its answer came (ms).
	since: i64,
}

impl Settle {
	/// `v` asked: shown as pending from now.
	pub fn start(&mut self, v: Value) {
		self.asked = Some(v);
		self.running = true;
	}

	/// Its answer: done, it stays until the stream says it or the wait is over; else it goes.
	pub fn end(&mut self, end: &ActionEnd, now: i64) {
		self.running = false;
		match end {
			ActionEnd::Done(_) => self.since = now,
			_ => self.asked = None,
		}
	}

	pub fn running(&self) -> bool {
		self.running
	}

	/// What to show in place of `state`, the state's value now: the asked value while it is
	/// pending; none once the stream has it or `wait_ms` passed since the answer.
	pub fn pending(&mut self, state: Option<&Value>, now: i64, wait_ms: i64) -> Option<&Value> {
		if !self.running
			&& let Some(a) = &self.asked
			&& (state.is_some_and(|v| same(v, a)) || now - self.since >= wait_ms.max(SETTLE_MIN_MS))
		{
			self.asked = None;
		}
		self.asked.as_ref()
	}

	/// The connection went: nothing is pending any more.
	pub fn clear(&mut self) {
		if !self.running {
			self.asked = None;
		}
	}
}

/// How long an asked value waits for the stream, by the profile's interval.
pub fn settle_wait(interval_ms: u64) -> i64 {
	(interval_ms as i64 * 3).max(SETTLE_MIN_MS)
}

/// A value moved key by key, sent once the keys stop.
#[derive(Debug)]
pub struct Debounce<T> {
	value: Option<T>,
	at: i64,
}

impl<T> Default for Debounce<T> {
	fn default() -> Self {
		Debounce { value: None, at: 0 }
	}
}

impl<T> Debounce<T> {
	pub fn set(&mut self, v: T, now: i64) {
		self.value = Some(v);
		self.at = now;
	}

	pub fn get(&self) -> Option<&T> {
		self.value.as_ref()
	}

	/// The keys stopped a moment ago.
	pub fn due(&self, now: i64) -> bool {
		self.value.is_some() && now - self.at >= DEBOUNCE_MS
	}

	pub fn take(&mut self) -> Option<T> {
		self.value.take()
	}

	pub fn clear(&mut self) {
		self.value = None;
	}
}

/// Tells a deliberate press from a key held down.
#[derive(Debug, Default)]
pub struct Presses {
	last: Option<i64>,
}

impl Presses {
	/// A press at `now`: whether it is one to act on (not the key repeating). `repeat` is a key
	/// the terminal says repeats.
	pub fn take(&mut self, now: i64, repeat: bool) -> bool {
		let fresh = !repeat && self.last.is_none_or(|t| now - t >= REPEAT_MS || now < t);
		self.last = Some(now);
		fresh
	}

	/// Its run ended now: a press held through it waits for the key to be let go.
	pub fn ended(&mut self, now: i64) {
		self.last = Some(now);
	}

	/// Whether a key at `now` is one held down since the last press (or pressed again at once):
	/// then it is taken as that press's still, and the moment goes on from it.
	pub fn held(&mut self, now: i64) -> bool {
		let held = self.last.is_some_and(|t| now >= t && now - t < REPEAT_MS);
		if held {
			self.last = Some(now);
		}
		held
	}
}

/// A spinner's frame at `now` (ms): the next at each of the app's redraws, twice a second.
pub fn spinner(now: i64) -> &'static str {
	const FRAMES: [&str; 6] = ["⠋", "⠙", "⠸", "⠴", "⠦", "⠇"];
	FRAMES[(now.rem_euclid(3_000) / 500) as usize]
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::proto::ActionResult;
	use serde_json::json;

	#[test]
	fn values_the_same_whatever_their_writing() {
		assert!(same(&json!(1), &json!(1.0)));
		assert!(same(&json!("40"), &json!(40)));
		assert!(same(&json!(33.3), &json!(33.33)));
		assert!(!same(&json!(33.3), &json!(33.5)));
		assert!(same(&json!("on"), &json!("on")));
		assert!(!same(&json!("on"), &json!("off")));
		assert!(same(&json!(true), &json!(true)));
		assert!(!same(&json!(true), &json!("true")));
		assert!(!same(&Value::Null, &json!(false)));
	}

	#[test]
	fn asked_until_the_stream_says_so() {
		let mut s = Settle::default();
		let off = json!("off");
		s.start(json!("on"));
		// While it runs: the asked value, whatever the stream says.
		assert_eq!(s.pending(Some(&off), 0, 0), Some(&json!("on")));
		s.end(&ActionEnd::Done(ActionResult::default()), 1_000);
		// Answered, the stream behind: still the asked value.
		assert_eq!(s.pending(Some(&off), 2_000, 3_000), Some(&json!("on")));
		// The stream says it: the truth from then on.
		assert_eq!(s.pending(Some(&json!("on")), 2_500, 3_000), None);
		assert_eq!(s.pending(Some(&off), 2_600, 3_000), None);
	}

	#[test]
	fn the_truth_after_a_while_or_at_once_when_it_failed() {
		let mut s = Settle::default();
		s.start(json!(40));
		s.end(&ActionEnd::Done(ActionResult::default()), 1_000);
		assert!(s.pending(Some(&json!(20)), 1_000 + SETTLE_MIN_MS - 1, 0).is_some());
		assert!(s.pending(Some(&json!(20)), 1_000 + SETTLE_MIN_MS, 0).is_none());
		// The wait follows the interval past the least.
		s.start(json!(40));
		s.end(&ActionEnd::Done(ActionResult::default()), 0);
		assert!(s.pending(None, 9_000, settle_wait(5_000)).is_some());
		assert!(s.pending(None, 15_000, settle_wait(5_000)).is_none());
		s.start(json!(40));
		s.end(&ActionEnd::Failed("no".into()), 0);
		assert!(s.pending(Some(&json!(20)), 0, 10_000).is_none());
		s.start(json!(40));
		s.end(&ActionEnd::Cancelled, 0);
		assert!(s.pending(None, 0, 10_000).is_none());
	}

	#[test]
	fn sent_once_the_keys_stop() {
		let mut d = Debounce::default();
		assert!(!d.due(10_000));
		d.set(5, 0);
		d.set(10, 300);
		assert!(!d.due(800));
		assert!(d.due(300 + DEBOUNCE_MS));
		assert_eq!(d.take(), Some(10));
		assert!(!d.due(5_000));
	}

	#[test]
	fn a_key_held_down_runs_once() {
		let mut p = Presses::default();
		assert!(p.take(0, false));
		// The terminal's repeat, after its delay, then fast: nothing.
		assert!(!p.take(500, false));
		for t in (533..3_000).step_by(33) {
			assert!(!p.take(t, false));
		}
		// Let go, then pressed again.
		assert!(p.take(4_000, false));
		// What the terminal says repeats never runs.
		assert!(!p.take(9_000, true));
		// Held through its run: still nothing until let go.
		p.ended(10_000);
		assert!(!p.take(10_300, false));
		assert!(p.take(11_500, false));
	}
}
