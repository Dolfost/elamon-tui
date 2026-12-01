//! A log's lines as this client keeps them (the page's logs.js, the app's LogLines.kt): those the
//! stream sent since its last reset, after pages of older ones from `/api/v1/log`; "… n more"
//! where the stream left some out. And what a log's filter and its lines' words are. Pure.
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::proto::{LogAnswer, LogFilter, LogLine, State};

/// Lines a log keeps at most, older pages included.
pub const LINES_MAX: usize = 2000;
/// A search's length at most, as the service takes it.
pub const SEARCH_MAX: usize = 100;
/// The least level a log shows when its widget doesn't say.
pub const LEVEL_DEFAULT: &str = "info";
/// Lines a log keeps from the stream when its widget doesn't say.
pub const KEEP_DEFAULT: usize = 200;

/// The levels a journal's log offers, least first: critical too for a log that starts there.
const JOURNAL_LEVELS: [&str; 5] = ["debug", "info", "notice", "warning", "error"];
/// The levels events have.
const EVENT_LEVELS: [&str; 3] = ["info", "warning", "critical"];

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
	Line {
		key: u64,
		line: LogLine,
	},
	/// The stream left this many out here.
	More {
		key: u64,
		n: u64,
	},
}

impl Item {
	pub fn key(&self) -> u64 {
		match self {
			Item::Line { key, .. } | Item::More { key, .. } => *key,
		}
	}
}

#[derive(Debug, Clone, Default)]
pub struct Lines {
	pub items: Vec<Item>,
	/// The stream's lines kept: the widget's `lines`.
	pub keep: usize,
	/// Lines that came in older pages, kept besides.
	pub loaded: usize,
	/// Where the next older page starts (`/log`'s `before`); none: before the oldest held.
	pub cursor: Option<i64>,
	/// The start of the journal was reached: no older lines.
	pub at_start: bool,
	pub note: Option<String>,
	/// Counts its resets: a page asked for before the last one is late.
	pub generation: u64,
	/// An older page is asked for.
	pub loading: bool,
	/// Why the last older page didn't come.
	pub failed: Option<String>,
	next_key: u64,
}

impl Lines {
	pub fn new(keep: usize) -> Lines {
		Lines { keep, ..Lines::default() }
	}

	pub fn line_count(&self) -> usize {
		self.items.iter().filter(|i| matches!(i, Item::Line { .. })).count()
	}

	/// The oldest line held.
	pub fn oldest(&self) -> Option<&LogLine> {
		self.items.iter().find_map(|i| match i {
			Item::Line { line, .. } => Some(line),
			Item::More { .. } => None,
		})
	}

	/// `before` for the next older page: where the last one ended, or the oldest line held; none
	/// for the newest of the journal.
	pub fn before(&self) -> Option<i64> {
		self.cursor.or_else(|| self.oldest().map(|l| l.c))
	}

	/// Whether there may be older lines to load, and room for them.
	pub fn can_load_older(&self) -> bool {
		!self.at_start && self.line_count() < LINES_MAX
	}

	fn key(&mut self) -> u64 {
		self.next_key += 1;
		self.next_key
	}

	/// The state the stream sent, for a widget that keeps `keep` lines: its lines in place of these
	/// on a reset, else after them, "… n more" before them where it left some out. A note stays
	/// until a reset comes without one. While `hold` (scrolled up, being read), none is let go but
	/// past `LINES_MAX`; following, the oldest past `keep` (and the older pages loaded) go.
	pub fn take(&mut self, s: State, keep: usize, hold: bool) {
		if s.reset() {
			*self = Lines {
				keep,
				note: s.note().map(str::to_owned),
				generation: self.generation + 1,
				next_key: self.next_key,
				..Lines::default()
			};
		} else {
			self.keep = keep;
			if let Some(n) = s.note() {
				self.note = Some(n.to_owned());
			}
		}
		let more = s.more();
		if more > 0 {
			match self.items.last_mut() {
				Some(Item::More { n, .. }) => *n = n.saturating_add(more),
				_ => {
					let key = self.key();
					self.items.push(Item::More { key, n: more });
				}
			}
		}
		for line in s.lines() {
			let key = self.key();
			self.items.push(Item::Line { key, line });
		}
		self.trim(hold);
	}

	/// Asking for an older page.
	pub fn asking(&mut self) {
		self.loading = true;
		self.failed = None;
	}

	/// The older page didn't come: why, in words.
	pub fn fail(&mut self, why: String) {
		self.loading = false;
		self.failed = Some(why);
	}

	/// The older `page` before these: its lines older than the oldest held, as many as there is
	/// room for, the newest of them kept; its `before` where the next starts. The number added.
	pub fn older(&mut self, page: LogAnswer) -> usize {
		let first = self.oldest().map(|l| l.c);
		let fresh: Vec<LogLine> = page.lines.into_iter().filter(|x| first.is_none_or(|c| x.c < c)).collect();
		let room = LINES_MAX.saturating_sub(self.line_count());
		let kept = &fresh[fresh.len().saturating_sub(room)..];
		// "… n more" above the oldest is of lines before these: the page tells them now.
		let lead = self.items.iter().take_while(|i| matches!(i, Item::More { .. })).count();
		let mut items = Vec::with_capacity(kept.len() + self.items.len());
		for line in kept {
			let key = self.key();
			items.push(Item::Line { key, line: line.clone() });
		}
		items.extend(self.items.drain(lead..));
		self.items = items;
		self.loaded += kept.len();
		self.cursor = page.before;
		self.at_start = page.before.is_none();
		self.loading = false;
		self.failed = None;
		kept.len()
	}

	/// Back to the newest `keep` (following the newest, what was held to be read isn't needed).
	pub fn drop_older(&mut self) {
		self.loaded = 0;
		self.trim(false);
	}

	/// Without the oldest lines past what is kept; the next older page then starts at the oldest left.
	fn trim(&mut self, hold: bool) {
		let most = if hold { LINES_MAX } else { LINES_MAX.min(self.keep + self.loaded) };
		let mut drop = self.line_count().saturating_sub(most);
		if drop == 0 {
			return;
		}
		let mut i = 0;
		while drop > 0 && i < self.items.len() {
			if matches!(self.items[i], Item::Line { .. }) {
				drop -= 1;
			}
			i += 1;
		}
		while i < self.items.len() && matches!(self.items[i], Item::More { .. }) {
			i += 1;
		}
		self.items.drain(..i);
		self.cursor = None;
		self.at_start = false;
	}
}

/// The levels a log offers to filter by, least first.
pub fn levels(own: &str, events: bool) -> Vec<&'static str> {
	if events {
		return EVENT_LEVELS.to_vec();
	}
	let mut out = JOURNAL_LEVELS.to_vec();
	if own == "critical" {
		out.push("critical");
	}
	out
}

/// A level as its chip says it.
pub fn level_word(level: &str) -> &str {
	match level {
		"debug" => "Debug",
		"info" => "Info",
		"notice" => "Notice",
		"warning" => "Warning",
		"error" => "Error",
		"critical" => "Critical",
		other => other,
	}
}

/// A log's filter as the stream is told it: none for its own (its level, no search), else the
/// level and the search (trimmed, 100 characters at most).
pub fn filter_for(own: &str, level: &str, search: &str) -> Option<LogFilter> {
	let q: String = search.trim().chars().take(SEARCH_MAX).collect();
	if level == own && q.is_empty() {
		return None;
	}
	Some(LogFilter {
		level: level.to_owned(),
		search: (!q.is_empty()).then_some(q),
	})
}

/// How a line's level looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
	Error,
	Warning,
	Notice,
	Normal,
	Dimmed,
}

/// Critical and error alike, debug dimmed.
pub fn tone(level: Option<&str>) -> Tone {
	match level {
		Some("critical" | "error") => Tone::Error,
		Some("warning") => Tone::Warning,
		Some("notice") => Tone::Notice,
		Some("debug") => Tone::Dimmed,
		_ => Tone::Normal,
	}
}

/// `text` in lines by words: the first `first` cells wide, the others `rest`; a word longer than
/// a line is cut where it must be. Line breaks in it start lines of their own.
pub fn wrap_hanging(text: &str, first: usize, rest: usize) -> Vec<String> {
	let rest = rest.max(1);
	let mut out: Vec<String> = Vec::new();
	let mut cur = String::new();
	let mut cur_w = 0;
	let room = |out: &Vec<String>| if out.is_empty() { first } else { rest };
	for (p, para) in text.split('\n').enumerate() {
		if p > 0 {
			out.push(std::mem::take(&mut cur));
			cur_w = 0;
		}
		for (k, word) in para.split(' ').enumerate() {
			let ww = word.width();
			let sep = usize::from(k > 0 && cur_w > 0);
			if cur_w + sep + ww <= room(&out) {
				if sep == 1 {
					cur.push(' ');
				}
				cur.push_str(word);
				cur_w += sep + ww;
				continue;
			}
			if cur_w > 0 || (out.is_empty() && first == 0) {
				out.push(std::mem::take(&mut cur));
				cur_w = 0;
			}
			// A word longer than a line, cut where it must be.
			for c in word.chars() {
				let cw = c.width().unwrap_or(0);
				if cur_w + cw > room(&out) && cur_w > 0 {
					out.push(std::mem::take(&mut cur));
					cur_w = 0;
				}
				cur.push(c);
				cur_w += cw;
			}
		}
	}
	out.push(cur);
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::{Value, json};

	fn fixture(name: &str) -> Value {
		let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
		serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
	}

	fn texts(l: &Lines) -> Vec<String> {
		l.items
			.iter()
			.map(|i| match i {
				Item::Line { line, .. } => line.text.clone(),
				Item::More { n, .. } => format!("… {n}"),
			})
			.collect()
	}

	fn take(l: &mut Lines, v: &Value, keep: usize) {
		l.take(State(v), keep, false);
	}

	fn held(l: &mut Lines, v: &Value, keep: usize) {
		l.take(State(v), keep, true);
	}

	#[test]
	fn a_reset_replaces_and_later_lines_follow_with_more_before_a_gap() {
		let first = &fixture("0.8/stream-sources.json")["widgets"]["sources/app_log"];
		let mut l = Lines::new(200);
		take(&mut l, first, 200);
		assert_eq!(l.line_count(), 3);
		let generation = l.generation;
		let next = &fixture("0.8/stream-log-next.json")["widgets"]["journal/system"];
		take(&mut l, next, 200);
		assert_eq!(
			texts(&l)[3..],
			[
				"… 12".to_owned(),
				next["lines"][0]["text"].as_str().unwrap_or_default().to_owned(),
				next["lines"][1]["text"].as_str().unwrap_or_default().to_owned()
			]
		);
		// Left out again with no line since: one "… n more" for both.
		take(&mut l, &json!({ "lines": [], "more": 3 }), 200);
		take(&mut l, &json!({ "lines": [], "more": 2 }), 200);
		assert_eq!(texts(&l).last().map(String::as_str), Some("… 5"));
		assert_eq!(l.generation, generation);
		take(&mut l, &json!({ "lines": [], "reset": true }), 200);
		assert!(l.items.is_empty());
		assert!(l.generation > generation);
	}

	#[test]
	fn a_note_stays_until_a_reset_comes_without_one() {
		let mut l = Lines::new(200);
		take(&mut l, &json!({ "lines": [], "reset": true, "note": "Only this user" }), 200);
		take(&mut l, &json!({ "lines": [] }), 200);
		assert_eq!(l.note.as_deref(), Some("Only this user"));
		take(&mut l, &json!({ "lines": [], "reset": true }), 200);
		assert_eq!(l.note, None);
	}

	#[test]
	fn only_the_newest_lines_a_widget_keeps() {
		let lines: Vec<Value> = (0..15).map(|i| json!({ "c": i, "t": i, "text": format!("l{i}") })).collect();
		let mut l = Lines::new(10);
		take(&mut l, &json!({ "lines": lines, "reset": true }), 10);
		assert_eq!(l.line_count(), 10);
		assert_eq!(l.oldest().map(|x| x.text.as_str()), Some("l5"));
		assert_eq!(l.before(), Some(5));
	}

	#[test]
	fn an_older_page_goes_before_without_what_is_held_and_its_before_is_the_next() {
		let page: LogAnswer = serde_json::from_value(fixture("0.8/log.json")).expect("page");
		let mut l = Lines::new(200);
		take(
			&mut l,
			&json!({ "lines": [{ "c": 1699999935250000i64, "t": 1699999935250i64, "text": "held" }], "more": 4, "reset": true }),
			200,
		);
		assert_eq!(texts(&l), ["… 4", "held"]);
		l.asking();
		assert!(l.loading);
		assert_eq!(l.older(page.clone()), 2);
		assert_eq!(texts(&l), [page.lines[0].text.clone(), page.lines[1].text.clone(), "held".into()]);
		assert_eq!(l.cursor, page.before);
		assert_eq!(l.before(), page.before);
		assert!(l.can_load_older() && !l.loading);
		// An empty page with a before: there may be more still.
		assert_eq!(
			l.older(LogAnswer {
				before: Some(5),
				..LogAnswer::default()
			}),
			0
		);
		assert_eq!(l.before(), Some(5));
		assert!(l.can_load_older());
		let events: LogAnswer = serde_json::from_value(fixture("0.9/log-events.json")).expect("page");
		let mut at_start = Lines::new(200);
		at_start.older(events);
		assert!(at_start.at_start && !at_start.can_load_older());
		l.asking();
		l.fail("Timed out".into());
		assert_eq!(l.failed.as_deref(), Some("Timed out"));
		assert!(!l.loading);
	}

	#[test]
	fn following_again_drops_the_older_pages() {
		let lines: Vec<Value> = (100..110).map(|i| json!({ "c": i, "t": i, "text": format!("l{i}") })).collect();
		let mut l = Lines::new(10);
		take(&mut l, &json!({ "lines": lines, "reset": true }), 10);
		let older: Vec<LogLine> = (0..5)
			.map(|i| LogLine {
				c: i,
				t: i,
				text: format!("o{i}"),
				..LogLine::default()
			})
			.collect();
		l.older(LogAnswer {
			lines: older,
			before: Some(0),
			..LogAnswer::default()
		});
		assert_eq!(l.line_count(), 15);
		// Scrolled up, being read: nothing goes, however many come.
		let many: Vec<Value> = (200..230).map(|i| json!({ "c": i, "t": i, "text": format!("n{i}") })).collect();
		held(&mut l, &json!({ "lines": many }), 10);
		assert_eq!(l.line_count(), 45);
		assert_eq!(l.oldest().map(|x| x.text.as_str()), Some("o0"));
		assert_eq!(l.cursor, Some(0));
		// Following again: back to the newest the widget keeps.
		l.drop_older();
		assert_eq!(l.line_count(), 10);
		assert_eq!(l.oldest().map(|x| x.text.as_str()), Some("n220"));
		assert_eq!(l.cursor, None, "the next page starts at the oldest left");
	}

	#[test]
	fn levels_tones_and_filters() {
		assert_eq!(levels("info", false), ["debug", "info", "notice", "warning", "error"]);
		assert_eq!(levels("critical", false).last(), Some(&"critical"));
		assert_eq!(levels("info", true), ["info", "warning", "critical"]);
		assert_eq!(tone(Some("critical")), Tone::Error);
		assert_eq!(tone(None), Tone::Normal);
		assert_eq!(filter_for("warning", "warning", "  "), None);
		assert_eq!(
			filter_for("warning", "error", ""),
			Some(LogFilter {
				level: "error".into(),
				search: None
			})
		);
		assert_eq!(
			filter_for("info", "info", " timeout "),
			Some(LogFilter {
				level: "info".into(),
				search: Some("timeout".into())
			})
		);
		assert_eq!(
			filter_for("info", "info", &"x".repeat(150)).and_then(|f| f.search).map(|s| s.len()),
			Some(100)
		);
	}

	#[test]
	fn words_wrapped_under_a_hanging_indent() {
		assert_eq!(wrap_hanging("a bb ccc dddd", 6, 4), ["a bb", "ccc", "dddd"]);
		assert_eq!(wrap_hanging("one\ntwo three", 10, 5), ["one", "two", "three"]);
		assert_eq!(wrap_hanging("abcdefghij", 4, 3), ["abcd", "efg", "hij"]);
		assert_eq!(wrap_hanging("", 4, 3), [""]);
		// No room on the first line: the text starts on the next.
		assert_eq!(wrap_hanging("ab cd", 0, 5), ["", "ab cd"]);
	}
}
