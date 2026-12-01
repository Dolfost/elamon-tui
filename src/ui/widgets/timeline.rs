//! `timeline`: when a source was on line, on battery, or nothing was known, as a bar over its
//! range with the times under it; under them each state's duration, share of the time something
//! was known, or both (`legend`), worked out from the segments drawn. The long ranges come from
//! `/history` as chips beside its own (`r`/`R`), carried on to now by the stream's segments;
//! `←`/`→` read one stretch, as the page's pointer. Where there are no colours, each state has a
//! pattern of its own on the bar and in the legend.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use super::common::{Frame, caption, card_head, compact, head_room, put, put_center};
use super::graph::{
	Chip, LOADING_WORDS, NOTE_MS, OFFLINE_RANGES, air, chips, compact_width, draw_chips, failed_words, range_ms, step_chip, when,
};
use super::{Answer, Cmd, Cx, Outcome, View};
use crate::arrange::Density;
use crate::draw;
use crate::format;
use crate::proto::{Segment, Widget};
use crate::theme::Depth;

/// A timeline's range while the service doesn't say: a day.
const DEFAULT_S: i64 = 86_400;
/// The states a timeline draws, in the order its legend has them.
const STATES: [&str; 3] = ["line", "battery", "none"];
/// The states that count as known, for the shares.
const KNOWN: [&str; 2] = ["line", "battery"];
const BAR_ROWS: u16 = 2;
/// Cells between two items of the legend.
const LEGEND_GAP: u16 = 3;

pub struct Timeline {
	/// The long range shown; none for its own.
	long: Option<Long>,
	/// Whether the range kept from last time was taken up (at the first line).
	restored: bool,
	/// The connection went: a long range is asked for anew with the next line.
	stale: bool,
	/// A long range that couldn't be loaded, said in the card until then (Unix ms).
	note: Option<(String, i64)>,
	/// The keyboard's reading: a column of the bar, from its left.
	cursor: Option<u16>,
	/// Where the bar was drawn last, from the widget's top left.
	bar: Rect,
	/// Where the chips were drawn last: from x, to x, row (from the widget's top left), chip.
	chip_hits: Vec<(u16, u16, u16, usize)>,
}

struct Long {
	key: String,
	/// `from`, `to` and the segments of `/history`'s answer; none until it came.
	history: Option<(i64, i64, Vec<Segment>)>,
	loading: bool,
}

impl Long {
	fn asked(key: &str) -> Long {
		Long {
			key: key.to_owned(),
			history: None,
			loading: true,
		}
	}
}

/// What the legend tells of each state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
	Duration,
	Percent,
	Both,
}

impl Mode {
	/// The widget's `legend`; a word this client doesn't know, or none, tells durations.
	fn of(w: &Widget) -> Mode {
		match w.str("legend") {
			Some("percent") => Mode::Percent,
			Some("both") => Mode::Both,
			_ => Mode::Duration,
		}
	}
}

/// One state in the legend: how long it lasted (s), and its share of the time something was known.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
	state: &'static str,
	seconds: Option<i64>,
	share: Option<f64>,
}

fn state_words(state: &str) -> &str {
	match state {
		"line" => "On line",
		"battery" => "On battery",
		_ => "No data",
	}
}

/// The legend of `segments` over `start`–`end` in `mode`: the states in order, those the range has.
/// A state without a share (`none`, or any where nothing was known) is told by its duration.
fn entries(segments: &[Segment], start: i64, end: i64, mode: Mode) -> Vec<Entry> {
	let spans: Vec<(i64, i64, &str)> = segments.iter().map(|s| (s.from, s.to, s.state.as_str())).collect();
	let totals = draw::math::time_in(&spans, start, end);
	let shares = if mode == Mode::Duration {
		Vec::new()
	} else {
		draw::math::shares(&totals, &KNOWN)
	};
	STATES
		.iter()
		.filter_map(|&state| {
			let ms = totals.iter().find(|(s, _)| *s == state)?.1;
			let share = shares.iter().find(|(s, _)| *s == state).map(|(_, p)| *p);
			let seconds = (mode != Mode::Percent || share.is_none()).then_some(ms / 1000);
			Some(Entry { state, seconds, share })
		})
		.collect()
}

/// `On battery · 12 min`, `On battery · 4%`, `On battery · 4% · 12 min`.
fn entry_text(e: &Entry) -> String {
	let told: Vec<String> = [e.share.map(format::share), e.seconds.map(|s| format::duration(s as f64))]
		.into_iter()
		.flatten()
		.collect();
	format!("{} · {}", state_words(e.state), told.join(" · "))
}

/// A long range's `history`, which reaches `to`, carried on to now by the stream's `live`
/// segments from then on; a stretch that goes on across `to` is one (timeline.js `splice`).
fn splice(history: &[Segment], to: i64, live: &[Segment]) -> Vec<Segment> {
	let mut out = history.to_vec();
	for s in live {
		if s.to <= to {
			continue;
		}
		let next = Segment {
			from: s.from.max(to),
			..s.clone()
		};
		match out.last_mut() {
			Some(last) if last.state == next.state && last.to == next.from => last.to = next.to,
			_ => out.push(next),
		}
	}
	out
}

/// Each cell's state across `width` cells, where there are no colours to draw it by eighths: the
/// state most of the cell is; a stretch shorter than a cell (widened to be seen at all, or not)
/// above the others, so that one across two cells never loses both to its neighbours.
fn cell_states(segments: &[Segment], start: i64, end: i64, width: u16) -> Vec<Option<usize>> {
	let eighths = usize::from(width) * 8;
	let times: Vec<(i64, i64)> = segments.iter().map(|s| (s.from, s.to)).collect();
	let all = draw::math::stretches(&times, start, end, eighths as f64, f64::from(draw::SEGMENT_MIN_EIGHTHS));
	let mut fine: Vec<Option<(usize, bool)>> = vec![None; eighths];
	let short = |s: &draw::math::Stretch| s.widened || s.x1 - s.x0 < 8.0;
	for wide in [false, true] {
		for s in all.iter().filter(|s| short(s) == wide) {
			let a = (s.x0.round().max(0.0) as usize).min(eighths);
			let b = (s.x1.round().max(0.0) as usize).min(eighths);
			for e in &mut fine[a..b.max(a)] {
				*e = Some((s.index, wide));
			}
		}
	}
	fine.chunks(8)
		.map(|cell| {
			// The most of the cell among the short ones there, else among all.
			let mut counts: Vec<(usize, bool, usize)> = Vec::new();
			for (i, wide) in cell.iter().flatten() {
				match counts.iter_mut().find(|(k, _, _)| k == i) {
					Some(c) => c.2 += 1,
					None => counts.push((*i, *wide, 1)),
				}
			}
			let any_short = counts.iter().any(|c| c.1);
			counts.iter().filter(|c| c.1 || !any_short).max_by_key(|c| c.2).map(|c| c.0)
		})
		.collect()
}

impl Timeline {
	pub fn new(_w: &Widget) -> Timeline {
		Timeline {
			long: None,
			restored: false,
			stale: false,
			note: None,
			cursor: None,
			bar: Rect::default(),
			chip_hits: Vec::new(),
		}
	}

	fn live_ms(cx: &Cx) -> i64 {
		cx.widget
			.num("range")
			.map(|s| s as i64)
			.filter(|s| *s > 0)
			.unwrap_or(DEFAULT_S)
			.saturating_mul(1000)
	}

	fn chips(cx: &Cx) -> Vec<Chip> {
		chips(Self::live_ms(cx), &cx.widget.strings("ranges"))
	}

	/// The segments drawn and their window, start to end (Unix ms): the stream's over its own
	/// range, or a long range's carried on by them. None while there is nothing to draw yet.
	fn view(&self, cx: &Cx) -> Option<(Vec<Segment>, i64, i64)> {
		let live = cx.st().map(|s| s.segments()).unwrap_or_default();
		match &self.long {
			None => {
				let end = live.last()?.to;
				Some((live, end - Self::live_ms(cx), end))
			}
			Some(l) => {
				let (from, to, history) = l.history.as_ref()?;
				let segments = splice(history, *to, &live);
				let end = segments.last().map_or(*to, |s| s.to).max(*to);
				let start = match range_ms(&l.key) {
					Some(ms) => end - ms,
					None => *from,
				};
				Some((segments, start, end))
			}
		}
	}

	/// The legend's items as drawn: each state's swatch, its style, and its words.
	fn legend(&self, cx: &Cx) -> Vec<(&'static str, Style, String)> {
		let Some((segments, start, end)) = self.view(cx) else {
			return Vec::new();
		};
		entries(&segments, start, end, Mode::of(cx.widget))
			.iter()
			.map(|e| {
				let (glyph, style) = swatch(cx, e.state);
				(glyph, style, entry_text(e))
			})
			.collect()
	}

	/// The legend laid out on rows `w` wide: each row its items, by index.
	fn legend_rows(items: &[(&str, Style, String)], w: u16) -> Vec<Vec<usize>> {
		let mut rows: Vec<Vec<usize>> = Vec::new();
		let mut used = 0u16;
		for (i, (_, _, text)) in items.iter().enumerate() {
			let iw = 2 + text.width() as u16;
			match rows.last_mut() {
				Some(row) if used + LEGEND_GAP + iw <= w => {
					row.push(i);
					used += LEGEND_GAP + iw;
				}
				_ => {
					rows.push(vec![i]);
					used = iw;
				}
			}
		}
		rows
	}

	/// The stretch under column `col` of the bar, in words: `On battery · 14:02 – 14:14 · 12 min`.
	fn reading(&self, cx: &Cx, col: u16) -> Option<String> {
		let (segments, start, end) = self.view(cx)?;
		let width = f64::from(self.bar.width.max(1)) * 8.0;
		let times: Vec<(i64, i64)> = segments.iter().map(|s| (s.from, s.to)).collect();
		let all = draw::math::stretches(&times, start, end, width, f64::from(draw::SEGMENT_MIN_EIGHTHS));
		let k = draw::math::stretch_at(&all, f64::from(col) * 8.0 + 4.0)?;
		let s = &segments[all[k].index];
		let (from, to) = (s.from.max(start), s.to.min(end));
		let (a, b) = (format::local(from), format::local(to));
		let to_words = if (a.year, a.month, a.day) == (b.year, b.month, b.day) {
			format!("{:02}:{:02}", b.hour, b.minute)
		} else {
			when(to, cx.now)
		};
		Some(format!(
			"{} · {} – {} · {}",
			state_words(&s.state),
			when(from, cx.now),
			to_words,
			format::duration(((to - from) / 1000) as f64)
		))
	}

	fn pick(&mut self, cx: &Cx, chip: &Chip) -> Outcome {
		if !cx.live {
			return Outcome::Cmd(Cmd::Toast(OFFLINE_RANGES.into()));
		}
		self.cursor = None;
		self.note = None;
		match chip.key {
			None => {
				self.long = None;
				Outcome::Cmd(Cmd::Remember("range".into(), Value::Null))
			}
			Some(k) => {
				self.long = Some(Long::asked(k));
				Outcome::Cmd(Cmd::Many(vec![Cmd::History(k.to_owned()), Cmd::Remember("range".into(), k.into())]))
			}
		}
	}
}

/// A state's swatch: a square in its colour; where there are no colours, its pattern on the bar.
fn swatch(cx: &Cx, state: &str) -> (&'static str, Style) {
	if cx.theme.depth == Depth::None {
		return (pattern(state), Style::new());
	}
	("■", Style::new().fg(cx.theme.state(state)))
}

/// A state's pattern without colours: on line solid, on battery shaded, nothing known dotted.
fn pattern(state: &str) -> &'static str {
	match state {
		"line" => "█",
		"battery" => "▒",
		_ => "·",
	}
}

/// The bar's least rows: 2; 1 compact, 3 roomy.
fn bar_rows(cx: &Cx) -> u16 {
	match cx.density {
		Density::Compact => 1,
		Density::Normal => BAR_ROWS,
		Density::Roomy => BAR_ROWS + 1,
	}
}

impl Timeline {
	/// Whether its chips go on its title line (compact, where they fit there), not a row of their own.
	fn chips_in_head(cx: &Cx, width: u16) -> bool {
		compact(cx) && compact_width(&Self::chips(cx)) < head_room(cx, width, None)
	}
}

impl View for Timeline {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let f = Frame::of(cx);
		let w = width.saturating_sub(f.cols());
		let head = u16::from(!Self::chips(cx).is_empty() && !Self::chips_in_head(cx, width));
		let legend = Self::legend_rows(&self.legend(cx), w).len().max(1) as u16;
		f.rows() + head + bar_rows(cx) + 1 + legend + u16::from(cx.widget.has_caption())
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		self.chip_hits.clear();
		self.bar = Rect::default();
		let (inner, head) = card_head(cx, area, buf, focused, None, 0);
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		let dim = cx.theme.dim_style();
		let mut y = inner.y;

		// The chips at the right of a row of their own (compact, of its title line where they fit
		// there); at its left, how a long range is coming.
		let chips = Self::chips(cx);
		if !chips.is_empty() {
			let in_head = Self::chips_in_head(cx, area.width);
			let (cx0, cy, cw) = if in_head { (head.x, head.y, head.width) } else { (x, y, w) };
			let shown = self.long.as_ref().map(|l| l.key.as_str());
			let hits = draw_chips(buf, cx, (cx0 + cw, cy), cw, &chips, shown);
			let left = hits.first().map_or(cw, |h| h.0.saturating_sub(cx0 + 2));
			self.chip_hits = hits.iter().map(|&(a, b, i)| (a - area.x, b - area.x, cy - area.y, i)).collect();
			let note = self.note.as_ref().filter(|(_, until)| *until > cx.now).map(|(n, _)| n.clone());
			let said = if let Some(n) = note {
				put(buf, cx0, cy, &n, left, Style::new().fg(cx.theme.warn))
			} else if self.long.as_ref().is_some_and(|l| l.loading && l.history.is_none()) {
				put(buf, cx0, cy, LOADING_WORDS, left, dim)
			} else {
				0
			};
			if in_head {
				air(buf, &hits, cx0, cy, said);
			} else {
				y += 1;
			}
		}

		// The bar, the times under it; the bar takes what rows a taller row of the grid leaves over.
		let below = 1 + Self::legend_rows(&self.legend(cx), w).len().max(1) as u16 + u16::from(cx.widget.has_caption());
		let rows = inner.bottom().saturating_sub(y + below).max(bar_rows(cx));
		let bar = Rect::new(x, y, w, rows.min(inner.bottom().saturating_sub(y)));
		let Some((segments, start, end)) = self.view(cx) else {
			let words = if self.long.is_some() {
				LOADING_WORDS
			} else {
				super::common::LOADING
			};
			put_center(buf, bar, bar.y, words, dim);
			return;
		};
		if cx.theme.depth == Depth::None {
			let states = cell_states(&segments, start, end, bar.width);
			for (col, s) in states.iter().enumerate() {
				let Some(i) = s else { continue };
				for row in bar.top()..bar.bottom() {
					put(buf, bar.x + col as u16, row, pattern(&segments[*i].state), 1, Style::new());
				}
			}
		} else {
			let colored: Vec<(i64, i64, ratatui::style::Color)> =
				segments.iter().map(|s| (s.from, s.to, cx.theme.state(&s.state))).collect();
			draw::segments(bar, buf, &colored, start, end);
		}
		self.bar = Rect {
			x: bar.x - area.x,
			y: bar.y - area.y,
			..bar
		};
		y = bar.bottom();
		if y < inner.bottom() {
			for (col, label) in draw::time_ticks(start, end, w) {
				put(buf, x + col, y, &label, w.saturating_sub(col), dim);
			}
			y += 1;
		}

		// The stretch read, or the legend.
		let reading = match self.cursor {
			Some(c) if bar.width > 0 => {
				let c = c.min(bar.width - 1);
				self.cursor = Some(c);
				for row in bar.top()..bar.bottom() {
					if let Some(cell) = buf.cell_mut((bar.x + c, row)) {
						if cx.theme.depth == Depth::None {
							cell.modifier.insert(Modifier::REVERSED);
						} else {
							let under = cell.fg;
							cell.set_symbol("┃").set_fg(cx.theme.text).set_bg(under);
						}
					}
				}
				self.reading(cx, c)
			}
			_ => None,
		};
		let cap = caption(cx);
		let bottom = inner.bottom() - u16::from(cap.is_some() && inner.bottom() > y + 1);
		if let Some(r) = reading {
			put(buf, x, y, &r, w, Style::new().fg(cx.theme.text).add_modifier(Modifier::BOLD));
		} else {
			let items = self.legend(cx);
			for row in Self::legend_rows(&items, w) {
				if y >= bottom {
					break;
				}
				let mut at = x;
				for i in row {
					let (glyph, style, text) = &items[i];
					let end = x + w;
					at += put(buf, at, y, glyph, end.saturating_sub(at), *style);
					at += 1;
					at += put(buf, at, y, text, end.saturating_sub(at), dim) + LEGEND_GAP;
				}
				y += 1;
			}
		}
		if let Some(c) = cap {
			put(buf, x, inner.bottom() - 1, &c, w, dim);
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let chips = Self::chips(cx);
		let shown = self.long.as_ref().map(|l| l.key.clone());
		let last = self.bar.width.saturating_sub(1);
		let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
			(self.bar.width / 10).max(1)
		} else {
			1
		};
		match key.code {
			KeyCode::Enter => cx.opens().map(|d| Outcome::Cmd(Cmd::Open(d.to_owned()))).unwrap_or_default(),
			KeyCode::Char(c @ ('r' | 'R')) if !chips.is_empty() => match step_chip(&chips, shown.as_deref(), c == 'r') {
				Some(chip) => self.pick(cx, &chip.clone()),
				None => Outcome::Ignored,
			},
			// From the newest end leftward, as a graph's.
			// At the oldest end (or with no bar drawn), the arrow moves the focus on.
			KeyCode::Left if self.bar.width > 0 && self.cursor != Some(0) => {
				self.cursor = Some(self.cursor.map_or(last, |c| c.saturating_sub(step)));
				Outcome::Consumed
			}
			KeyCode::Right => match self.cursor {
				None => Outcome::Ignored,
				Some(c) if c >= last => {
					self.cursor = None;
					Outcome::Consumed
				}
				Some(c) => {
					self.cursor = Some((c + step).min(last));
					Outcome::Consumed
				}
			},
			KeyCode::Esc if self.cursor.is_some() => {
				self.cursor = None;
				Outcome::Consumed
			}
			_ => Outcome::Ignored,
		}
	}

	fn click(&mut self, cx: &Cx, x: u16, y: u16) -> Outcome {
		if let Some(&(_, _, _, i)) = self.chip_hits.iter().find(|h| h.2 == y && x >= h.0 && x < h.1) {
			let chips = Self::chips(cx);
			let shown = self.long.as_ref().map(|l| l.key.clone());
			let chip = if self.chip_hits.len() == 1 {
				step_chip(&chips, shown.as_deref(), true).cloned()
			} else {
				chips.get(i).cloned()
			};
			return match chip {
				Some(c) if c.key != shown.as_deref() => self.pick(cx, &c),
				_ => Outcome::Consumed,
			};
		}
		if self.bar.width > 0 && self.bar.contains((x, y).into()) {
			self.cursor = Some(x - self.bar.x);
			return Outcome::Consumed;
		}
		cx.opens().map(|d| Outcome::Cmd(Cmd::Open(d.to_owned()))).unwrap_or_default()
	}

	fn data(&mut self, cx: &Cx) -> Outcome {
		// The range left chosen last time, taken up with the first line.
		if !self.restored {
			self.restored = true;
			self.stale = false;
			let kept = cx.choice("range").and_then(Value::as_str);
			if let Some(chip) = Self::chips(cx).iter().find(|c| c.key.is_some() && c.key == kept) {
				let key = chip.key.unwrap_or_default();
				self.long = Some(Long::asked(key));
				return Outcome::Cmd(Cmd::History(key.to_owned()));
			}
			return Outcome::Ignored;
		}
		let mut out = Outcome::Ignored;
		// The first line of the dashboard (a new stream, or back on screen): a long range asked
		// anew, as it may have moved on; the stream's segments carry it on meanwhile.
		if let Some(l) = &mut self.long
			&& (cx.first_line || self.stale)
		{
			l.loading = true;
			out = Outcome::Cmd(Cmd::History(l.key.clone()));
		}
		self.stale = false;
		out
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::History { range, result } = answer else {
			return Outcome::Ignored;
		};
		let Some(l) = self.long.as_mut().filter(|l| l.key == range) else {
			return Outcome::Ignored;
		};
		l.loading = false;
		match result {
			Ok(h) => {
				l.history = Some((h.from, h.to, h.segments));
				Outcome::Consumed
			}
			Err(_) if l.history.is_some() => Outcome::Consumed,
			Err(e) => {
				let words = failed_words(&range);
				self.long = None;
				self.cursor = None;
				self.note = Some((words.clone(), cx.now + NOTE_MS));
				Outcome::Cmd(Cmd::Toast(format!("{words} {e}")))
			}
		}
	}

	fn clear(&mut self) {
		self.stale = true;
		self.cursor = None;
	}
}

#[cfg(test)]
mod tests {
	use super::super::graph::kit::Kit;
	use super::*;
	use crate::proto::HistoryAnswer;
	use serde_json::json;

	const MIN: i64 = 60_000;

	fn fixture(name: &str) -> serde_json::Value {
		let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
		serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
	}

	fn seg(from: i64, to: i64, state: &str) -> Segment {
		Segment {
			from,
			to,
			state: state.into(),
		}
	}

	#[test]
	fn without_colours_a_stretch_across_two_cells_still_shows() {
		// Four cells of eight eighths, an eighth a second: five seconds on battery, two eighths in
		// the first cell and three in the second, a minority in both.
		let segs = [seg(0, 6_000, "line"), seg(6_000, 11_000, "battery"), seg(11_000, 32_000, "line")];
		for shift in 0..8 {
			let at = |ms: i64| ms + shift * 1_000;
			let segs: Vec<Segment> = segs.iter().map(|s| seg(at(s.from), at(s.to), &s.state)).collect();
			let cells = cell_states(&segs, 0, 32_000, 4);
			assert!(cells.contains(&Some(1)), "shifted {shift}: {cells:?}");
		}
	}

	#[test]
	fn legend_in_durations_shares_or_both() {
		let segs = [
			seg(0, 96 * MIN, "line"),
			seg(96 * MIN, 100 * MIN, "battery"),
			seg(100 * MIN, 120 * MIN, "none"),
		];
		let texts = |mode| entries(&segs, 0, 120 * MIN, mode).iter().map(entry_text).collect::<Vec<_>>();
		assert_eq!(
			texts(Mode::Duration),
			["On line · 1 h 36 min", "On battery · 4 min", "No data · 20 min"]
		);
		assert_eq!(texts(Mode::Percent), ["On line · 96%", "On battery · 4%", "No data · 20 min"]);
		assert_eq!(texts(Mode::Both)[1], "On battery · 4% · 4 min");
		// Above nothing but under 1%: <1%. Nothing known at all: durations only.
		let tiny = [seg(0, 999_000, "line"), seg(999_000, 1_000_000, "battery")];
		assert_eq!(entry_text(&entries(&tiny, 0, 1_000_000, Mode::Percent)[1]), "On battery · <1%");
		let unknown = [seg(0, MIN, "none")];
		assert_eq!(
			entries(&unknown, 0, MIN, Mode::Percent),
			[Entry {
				state: "none",
				seconds: Some(60),
				share: None
			}]
		);
		// Only what falls in the range counts.
		assert_eq!(
			entries(&segs, 90 * MIN, 100 * MIN, Mode::Percent)
				.iter()
				.map(entry_text)
				.collect::<Vec<_>>(),
			["On line · 60%", "On battery · 40%"]
		);
	}

	#[test]
	fn a_long_range_carried_on_by_the_stream() {
		let h = fixture("0.7/history-timeline.json");
		let to = h["to"].as_i64().expect("to");
		let history: Vec<Segment> = serde_json::from_value(h["segments"].clone()).expect("segments");
		let live = [seg(to - 10_000, to + 5_000, "battery"), seg(to + 5_000, to + 9_000, "line")];
		let out = splice(&history, to, &live);
		assert_eq!(out.len(), history.len() + 1);
		assert_eq!(out[out.len() - 2].state, "battery");
		assert_eq!(out[out.len() - 2].to, to + 5_000);
		assert_eq!(out[out.len() - 1], seg(to + 5_000, to + 9_000, "line"));
	}

	fn ups() -> Kit {
		let data = fixture("0.7/stream-ups.json");
		let mut kit = Kit::new(json!({
			"id": "ups.eco/power", "type": "timeline", "label": "Power", "span": 4, "range": 86400,
			"ranges": ["1h", "24h", "7d", "30d", "1y", "all"], "legend": "both"
		}));
		kit.state(data["widgets"]["ups.eco/power"].clone());
		kit.t = data["t"].as_i64().expect("t");
		kit.now = kit.t;
		kit
	}

	#[test]
	fn drawn_with_patterns_without_colours() {
		let kit = ups();
		let mut tl = Timeline::new(&kit.widget);
		let h = tl.height(&kit.cx(), 80);
		let out = kit.render(&mut tl, 80, h);
		let text = out.join("\n");
		assert!(out[1].ends_with("‹ 24 h › │") || out[1].contains(" 1 h  24 h "), "{text}");
		// The bar: nothing known for most of the day, on line, then on battery at the end.
		assert!(out[2].contains("·····") && out[2].contains("███") && out[2].contains('▒'), "{text}");
		assert_eq!(out[2], out[3]);
		// The legend, by the shares of the time something was known (5 h 1 min on line, 12 min on
		// battery: 96% and 4%); nothing known, by its duration alone.
		assert!(text.contains("█ On line · 96% · 5 h 1 min"), "{text}");
		assert!(text.contains("▒ On battery · 4% · 12 min"), "{text}");
		assert!(text.contains("· No data · 18 h 46 min"), "{text}");
	}

	#[test]
	fn r_takes_a_long_range_and_the_cursor_reads_a_stretch() {
		let mut kit = ups();
		let mut tl = Timeline::new(&kit.widget);
		let Outcome::Cmd(Cmd::Many(cmds)) = tl.key(&kit.cx(), KeyEvent::from(KeyCode::Char('R'))) else {
			panic!()
		};
		assert!(matches!(&cmds[0], Cmd::History(k) if k == "1h"));
		let out = kit.render(&mut tl, 80, 9);
		assert!(out.iter().any(|l| l.contains(LOADING_WORDS)), "{out:#?}");
		let h = fixture("0.7/history-timeline.json");
		let answer: HistoryAnswer = serde_json::from_value(h).expect("answer");
		// An answer for another range than the one shown is left.
		let other = Answer::History {
			range: "7d".into(),
			result: Ok(answer.clone()),
		};
		assert!(matches!(tl.answer(&kit.cx(), other), Outcome::Ignored));
		let ok = Answer::History {
			range: "1h".into(),
			result: Ok(answer),
		};
		assert!(matches!(tl.answer(&kit.cx(), ok), Outcome::Consumed));
		let out = kit.render(&mut tl, 80, 9);
		assert!(out.join("\n").contains("On battery"), "{out:#?}");
		// The newest stretch, read by ←: on battery to now.
		tl.key(&kit.cx(), KeyEvent::from(KeyCode::Left));
		let out = kit.render(&mut tl, 80, 9);
		assert!(out.iter().any(|l| l.contains("On battery · ") && l.contains(" – ")), "{out:#?}");
		// Back on screen: asked anew.
		kit.first_line = true;
		tl.restored = true;
		assert!(matches!(tl.data(&kit.cx()), Outcome::Cmd(Cmd::History(k)) if k == "1h"));
	}
}
