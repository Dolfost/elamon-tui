//! `graph`: lines over time with the newest values. Small, a tile (the overview's network): the
//! figures over the lines. Medium or large, a card: the legend, the value axis in the widget's
//! format beside the lines, the times under them, and the long ranges `/history` gives beside its
//! own as chips (`r`/`R` go through them). `←`/`→` read the values at a moment, as the page's pointer.
//!
//! A long range is fetched when chosen, again when the dashboard comes back on screen or the
//! connection does (its first line), and carried on by the stream: a point joins its buckets only
//! once its `step_ms` has passed since the newest (protocol.md, "Widgets in ui").
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Modifier, Style},
};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use super::common::{DASH, Frame, LOADING, caption, card_head, compact, head_room, put, put_center};
use super::{Answer, Cmd, Cx, Outcome, View};
use crate::app::hist::Hist;
use crate::arrange::Density;
use crate::draw::{self, LineOpts, Series};
use crate::format;
use crate::proto::{HistEntry, Widget};
use crate::theme::Depth;

/// A series as `ui` describes it.
struct Ser {
	label: Option<String>,
	color: Option<String>,
	unit: Option<String>,
	format: Option<String>,
}

pub struct Graph {
	series: Vec<Ser>,
	/// The long range shown and its points; none for its own range, live.
	long: Option<Long>,
	/// Whether the range kept from last time was taken up (at the first line).
	restored: bool,
	/// The connection went: a long range is asked for anew with the next line.
	stale: bool,
	/// A long range that couldn't be loaded, said in the card until then (Unix ms).
	note: Option<(String, i64)>,
	/// The keyboard's reading: columns left of the lines' right edge; none while not reading.
	cursor: Option<u16>,
	/// Where the lines were drawn last, from the widget's top left (for the cursor and clicks).
	plot: Rect,
	/// Where the chips were drawn last: from x, to x, row (from the widget's top left), chip.
	chip_hits: Vec<(u16, u16, u16, usize)>,
}

/// A long range as fetched.
struct Long {
	key: String,
	/// Its buckets, carried on by the stream; none until `/history` answered.
	hist: Option<Hist>,
	step_ms: i64,
	from: i64,
	to: i64,
	/// Asked for, not answered yet.
	loading: bool,
}

impl Long {
	fn asked(key: &str) -> Long {
		Long {
			key: key.to_owned(),
			hist: None,
			step_ms: 0,
			from: 0,
			to: 0,
			loading: true,
		}
	}
}

/// How long a note that a range couldn't be loaded stays.
pub(super) const NOTE_MS: i64 = 10_000;
/// Said while a long range is loading.
pub(super) const LOADING_WORDS: &str = "Loading…";
/// Said for a long range while the computer can't be reached.
pub(super) const OFFLINE_RANGES: &str = "The long ranges come from the computer: not while it can't be reached";

impl Graph {
	pub fn new(w: &Widget) -> Graph {
		let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
		let mut series: Vec<Ser> = w
			.list("series")
			.iter()
			.map(|x| Ser {
				label: s(x, "label").filter(|l| !l.is_empty()),
				color: s(x, "color"),
				unit: s(x, "unit"),
				format: s(x, "format"),
			})
			.collect();
		if series.is_empty() {
			series.push(Ser {
				label: None,
				color: None,
				unit: w.unit().map(str::to_owned),
				format: w.format().map(str::to_owned),
			});
		}
		Graph {
			series,
			long: None,
			restored: false,
			stale: false,
			note: None,
			cursor: None,
			plot: Rect::default(),
			chip_hits: Vec::new(),
		}
	}

	fn small(cx: &Cx) -> bool {
		cx.widget.str("height") == Some("small")
	}

	/// Rows of the lines, the times under them included: by its height, fewer compact, more roomy.
	fn plot_rows(cx: &Cx) -> u16 {
		let (compact, normal, roomy) = match cx.widget.str("height") {
			Some("small") => (2, 3, 4),
			Some("large") => (9, 13, 16),
			_ => (5, 7, 9),
		};
		match cx.density {
			Density::Compact => compact,
			Density::Normal => normal,
			Density::Roomy => roomy,
		}
	}

	/// The live range, ms: its own `range`, else all the service keeps.
	fn live_ms(cx: &Cx) -> i64 {
		cx.widget
			.num("range")
			.map(|s| (s * 1000.0) as i64)
			.filter(|ms| *ms > 0)
			.unwrap_or(cx.ui.history_ms())
	}

	/// The chips it offers: none for a small one.
	fn chips(cx: &Cx) -> Vec<Chip> {
		if Self::small(cx) {
			return Vec::new();
		}
		chips(Self::live_ms(cx), &cx.widget.strings("ranges"))
	}

	fn color(&self, cx: &Cx, k: usize) -> Color {
		cx.theme.named(self.series[k].color.as_deref().or(cx.widget.color.as_deref()))
	}

	/// About how wide the legend is, for where the chips go: each series' dot, label and a figure.
	fn legend_estimate(&self) -> u16 {
		let items: usize = self
			.series
			.iter()
			.map(|s| 2 + s.label.as_deref().map_or(0, |l| l.width() + 1) + 10)
			.sum();
		(items + 2 * self.series.len().saturating_sub(1)) as u16
	}

	/// Whether the chips share the legend's row at `w` columns (else they have one of their own).
	fn chips_inline(&self, chips: &[Chip], w: u16) -> bool {
		self.legend_estimate() + 2 + compact_width(chips) <= w
	}

	/// The points drawn, from and to (Unix ms), and how their gaps are told; none when there are
	/// none to draw yet (a long range loading: `Some(true)` in the second place).
	fn shown<'s>(&'s self, cx: &Cx<'s>) -> (Option<(&'s Hist, i64, i64, LineOpts)>, bool) {
		match &self.long {
			Some(l) => match &l.hist {
				// From the range's start to now: the buckets end at the last whole step.
				Some(h) => {
					let to = h.last_time().unwrap_or(l.to).max(l.to).max(cx.t);
					let opts = LineOpts {
						step_ms: l.step_ms,
						fixed_step: true,
						fill: None,
					};
					(Some((h, to - h.window_ms, to, opts)), false)
				}
				None => (None, l.loading),
			},
			None => match cx.hist.and_then(|h| h.last_time().map(|to| (h, to))) {
				Some((h, to)) => {
					let opts = LineOpts {
						step_ms: h.step_hint_ms,
						fixed_step: false,
						fill: None,
					};
					(Some((h, to - h.window_ms, to, opts)), false)
				}
				None => (None, false),
			},
		}
	}

	/// Chooses `chip`: its own range, or a long one asked of the computer.
	fn pick(&mut self, cx: &Cx, chip: &Chip) -> Outcome {
		if !cx.live {
			return Outcome::Cmd(Cmd::Toast(OFFLINE_RANGES.into()));
		}
		self.cursor = None;
		self.note = None;
		match chip.key.as_deref() {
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

	/// The legend's items: each series' colour, label and figure (the newest, or at the cursor).
	fn legend(&self, cx: &Cx, at: Option<&[Option<f64>]>) -> Vec<(Color, Option<String>, String)> {
		let values = match at {
			Some(v) => v.to_vec(),
			None => cx.st().map(|s| s.values()).unwrap_or_default(),
		};
		let empty = cx.st().and_then(|s| s.text()).filter(|_| at.is_none());
		self.series
			.iter()
			.enumerate()
			.map(|(k, ser)| {
				let figure = match (cx.state, values.get(k).copied().flatten()) {
					(None, _) if at.is_none() => LOADING.to_owned(),
					(_, Some(v)) => format::number(v, ser.format.as_deref(), ser.unit.as_deref(), cx.opts),
					// The widget's `empty` stands for the first series while it has no value.
					(_, None) if k == 0 && empty.is_some() => empty.unwrap_or(DASH).to_owned(),
					(_, None) => DASH.to_owned(),
				};
				(self.color(cx, k), ser.label.clone(), figure)
			})
			.collect()
	}

	/// The values at column `col` of the lines (from their left): the time of the point nearest
	/// it, said as the page's pointer says it, and each series' value there.
	fn reading(&self, cx: &Cx, col: u16) -> Option<(String, Vec<Option<f64>>)> {
		let (Some((h, from, to, _)), _) = self.shown(cx) else { return None };
		if self.plot.width == 0 || to <= from {
			return None;
		}
		// The columns from the window's start to its end, both included: the first ← reads the newest.
		let last = f64::from(self.plot.width.saturating_sub(1).max(1));
		let at = from + (f64::from(col) / last * (to - from) as f64) as i64;
		let i = draw::math::nearest_index(&h.t, at)?;
		let t = h.t[i];
		let words = if self.long.is_some() {
			when(t, cx.now)
		} else {
			let ago = format::ago(((to - t).max(0) / 1000) as f64);
			if ago == "now" { ago } else { format!("{ago} ago") }
		};
		Some((words, h.v.iter().map(|s| s.get(i).copied().flatten()).collect()))
	}
}

impl View for Graph {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let f = Frame::of(cx);
		let chips = Self::chips(cx);
		let w = width.saturating_sub(f.cols());
		// Compact, the legend on its title line, and the chips at its right where they fit there.
		let head = if compact(cx) {
			u16::from(!chips.is_empty() && !self.chips_inline(&chips, head_room(cx, width, None)))
		} else {
			1 + u16::from(!chips.is_empty() && !self.chips_inline(&chips, w))
		};
		f.rows() + head + Self::plot_rows(cx) + u16::from(cx.widget.has_caption())
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		self.chip_hits.clear();
		self.plot = Rect::default();
		let (inner, head) = card_head(cx, area, buf, focused, None, 0);
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		let dim = cx.theme.dim_style();
		let mut y = inner.y;
		// Where the legend's row is: its first, or compact the title line's room.
		let (lx, ly, lw) = if compact(cx) { (head.x, head.y, head.width) } else { (x, y, w) };

		// The chips: at the right of the legend's row, or on a row of their own above it. While a
		// note says a range couldn't be loaded, the chips on its row draw compact to leave it room.
		let chips = Self::chips(cx);
		let shown_key = self.long.as_ref().map(|l| l.key.as_str());
		let note = self.note.as_ref().filter(|(_, until)| *until > cx.now).map(|(n, _)| n.clone());
		let mut legend_w = lw;
		let mut hits = Vec::new();
		let mut chips_y = ly;
		if !chips.is_empty() {
			if self.chips_inline(&chips, lw) {
				let room = if note.is_some() {
					compact_width(&chips)
				} else {
					lw.saturating_sub(self.legend_estimate() + 2)
				};
				hits = draw_chips(buf, cx, (lx + lw, ly), room, &chips, shown_key);
				legend_w = hits.first().map_or(lw, |h| h.0.saturating_sub(lx + 2));
			} else {
				hits = draw_chips(buf, cx, (x + w, y), w, &chips, shown_key);
				chips_y = y;
				y += 1;
			}
		}
		self.chip_hits = hits
			.iter()
			.map(|&(a, b, i)| (a - area.x, b - area.x, chips_y - area.y, i))
			.collect();
		let legend_y = if compact(cx) { ly } else { y };
		if !compact(cx) {
			y += 1;
		}

		// The lines, with their axes (a small one: alone), in all the rows the grid gives (a row
		// made taller by a neighbour too).
		let cap = caption(cx);
		let rows = inner.bottom().saturating_sub(y + u16::from(cap.is_some()));
		let rect = Rect::new(x, y, w, rows);
		let (drawn, loading) = self.shown(cx);
		let colors: Vec<Color> = (0..self.series.len()).map(|k| self.color(cx, k)).collect();
		let mut plot = Rect::default();
		match drawn {
			Some((h, from, to, mut opts)) => {
				let series: Vec<Series> = colors
					.iter()
					.enumerate()
					.map(|(k, &color)| Series {
						t: &h.t,
						v: h.v.get(k).map(Vec::as_slice).unwrap_or(&[]),
						color,
					})
					.collect();
				let colours = cx.theme.depth != Depth::None;
				if series.len() == 1 && colours {
					opts.fill = Some(cx.theme.fade(colors[0], 0.7));
				}
				let first = &self.series[0];
				let binary = matches!(first.format.as_deref(), Some("bytes" | "rate"));
				let max = cx.st().and_then(|s| s.max()).or(cx.widget.num("max"));
				let scale = draw::scale_with(&series, from, cx.widget.num("min"), max, cx.widget.num("floor"), binary);
				if Self::small(cx) {
					draw::lines_with(rect, buf, &series, from, to, scale, &opts);
					plot = rect;
				} else {
					let label = |v: f64| format::axis(v, first.format.as_deref(), first.unit.as_deref(), cx.opts);
					let axes = draw::Axes {
						lines: opts,
						label: Some(&label),
						style: dim,
						grid: colours.then_some(cx.theme.track),
						times: true,
					};
					plot = draw::chart(rect, buf, &series, (from, to), scale, &axes);
				}
				if h.t.is_empty() && self.long.is_some() {
					put_center(buf, rect, rect.y + rect.height / 2, "No readings in this range", dim);
				}
			}
			None if loading => put_center(buf, rect, rect.y + rect.height / 2, LOADING_WORDS, dim),
			None => {}
		}
		self.plot = Rect {
			x: plot.x.saturating_sub(area.x),
			y: plot.y.saturating_sub(area.y),
			..plot
		};

		// The keyboard's reading: a marker down the lines, the values there in the legend.
		let mut reading = None;
		if let Some(c) = self.cursor
			&& plot.width > 0
		{
			let c = c.min(plot.width - 1);
			self.cursor = Some(c);
			let col = plot.width - 1 - c;
			marker(buf, cx, plot.x + col, plot);
			reading = self.reading(cx, col);
		}

		// The legend: the newest values (or those read), each series' dot in its colour; or a
		// range that couldn't be loaded, for a while.
		let mut at = lx;
		if let Some(n) = note {
			at += put(buf, lx, legend_y, &n, legend_w, Style::new().fg(cx.theme.warn)) + 2;
		} else {
			let end = lx + legend_w;
			if let Some((words, _)) = &reading {
				at += put(buf, at, legend_y, words, end.saturating_sub(at), dim.add_modifier(Modifier::BOLD));
				at += 2;
			}
			let items = self.legend(cx, reading.as_ref().map(|r| r.1.as_slice()));
			let many = items.len() > 1;
			// The labels where the figures keep their room with them; else the figures alone.
			let whole: usize = items
				.iter()
				.map(|(_, l, f)| 4 + l.as_deref().map_or(0, |l| l.width() + 1) + f.width())
				.sum();
			let labels = whole <= usize::from(end.saturating_sub(at)) + 2;
			for (color, label, figure) in items {
				if at + 2 >= end {
					break;
				}
				at += put(buf, at, legend_y, "● ", end - at, Style::new().fg(color));
				if let Some(l) = label.filter(|_| labels && (many || !Self::small(cx) || reading.is_some())) {
					at += put(buf, at, legend_y, &format!("{l} "), end.saturating_sub(at), dim);
				}
				let bold = Style::new().fg(cx.theme.text).add_modifier(Modifier::BOLD);
				at += put(buf, at, legend_y, &figure, end.saturating_sub(at), bold) + 2;
			}
		}
		if compact(cx) {
			// The chips' air only where they are on the title line too.
			let inline: &[(u16, u16, usize)] = if chips_y == legend_y { &hits } else { &[] };
			air(buf, inline, lx, legend_y, at.saturating_sub(lx + 2));
		}

		if let Some(c) = cap {
			put(buf, x, inner.bottom() - 1, &c, w, dim);
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let chips = Self::chips(cx);
		let shown = self.long.as_ref().map(|l| l.key.clone());
		let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
			(self.plot.width / 10).max(1)
		} else {
			1
		};
		match key.code {
			KeyCode::Enter => cx.opens().map(|d| Outcome::Cmd(Cmd::Open(d.to_owned()))).unwrap_or_default(),
			KeyCode::Char(c @ ('r' | 'R')) if !chips.is_empty() => match step_chip(&chips, shown.as_deref(), c == 'r') {
				Some(chip) => self.pick(cx, &chip.clone()),
				None => Outcome::Ignored,
			},
			// A small graph is a tile without a reading, as the page's: the arrows move on.
			// At the oldest end (or with no lines drawn), the arrow moves the focus on.
			KeyCode::Left if !Self::small(cx) && self.plot.width > 0 && self.cursor != Some(self.plot.width - 1) => {
				let max = self.plot.width.saturating_sub(1);
				self.cursor = Some(self.cursor.map_or(0, |c| (c + step).min(max)));
				Outcome::Consumed
			}
			KeyCode::Right => match self.cursor {
				None => Outcome::Ignored,
				Some(0) => {
					self.cursor = None;
					Outcome::Consumed
				}
				Some(c) => {
					self.cursor = Some(c.saturating_sub(step));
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
			// The one shown alone between arrows: the next.
			let chip = if self.chip_hits.len() == 1 {
				step_chip(&chips, shown.as_deref(), true).cloned()
			} else {
				chips.get(i).cloned()
			};
			return match chip {
				Some(c) if c.key != shown => self.pick(cx, &c),
				_ => Outcome::Consumed,
			};
		}
		if self.plot.width > 0 && self.plot.contains((x, y).into()) && !Self::small(cx) {
			self.cursor = Some(self.plot.right() - 1 - x);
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
			if let Some(chip) = kept_chip(&Self::chips(cx), kept) {
				let key = chip.key.as_deref().unwrap_or_default();
				self.long = Some(Long::asked(key));
				return Outcome::Cmd(Cmd::History(key.to_owned()));
			}
			return Outcome::Ignored;
		}
		let mut out = Outcome::Ignored;
		if let Some(l) = &mut self.long {
			// A stream's point joins the buckets once a step has passed since the newest.
			if let (Some(h), Some(s)) = (&mut l.hist, cx.st()) {
				h.append_every(cx.t, &s.values(), l.step_ms.max(1));
			}
			// The first line of the dashboard (a new stream, or back on screen): asked anew, as
			// it may have moved on.
			if cx.first_line || cx.line_history.is_some() || self.stale {
				l.loading = true;
				out = Outcome::Cmd(Cmd::History(l.key.clone()));
			}
		}
		self.stale = false;
		out
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::History { range, result } = answer else {
			return Outcome::Ignored;
		};
		let series = self.series.len();
		let Some(l) = self.long.as_mut().filter(|l| l.key == range) else {
			return Outcome::Ignored;
		};
		l.loading = false;
		match result {
			Ok(h) => {
				let span = range_ms(&range).unwrap_or((h.to - h.from).max(60_000));
				let mut hist = Hist::new(series, span, h.step_ms.max(1000));
				hist.replace(&HistEntry { t: h.t, v: h.v });
				l.hist = Some(hist);
				l.step_ms = h.step_ms.max(1);
				l.from = h.from;
				l.to = h.to;
				Outcome::Consumed
			}
			// Asked again and refused: what was loaded stays.
			Err(_) if l.hist.is_some() => Outcome::Consumed,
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
		// No stale lines: a long range's points go with the connection, asked anew with its next line.
		self.stale = true;
		self.cursor = None;
		if let Some(l) = &mut self.long {
			l.hist = None;
		}
	}
}

/// A vertical marker down `plot` at column `x`: a line in the empty cells, the lines' cells it
/// crosses shown behind.
pub(super) fn marker(buf: &mut Buffer, cx: &Cx, x: u16, plot: Rect) {
	for y in plot.top()..plot.bottom() {
		let Some(cell) = buf.cell_mut((x, y)) else { continue };
		let blank = cell.symbol() == " " || cell.symbol() == "\u{2800}";
		if blank {
			cell.set_symbol("│").set_style(cx.theme.dim_style());
		} else if cx.theme.depth == Depth::None {
			cell.modifier.insert(Modifier::REVERSED);
		} else {
			cell.set_bg(cx.theme.surface);
		}
	}
}

/// A moment as a reading says it: the time today, the day and time this year, else the day.
pub(super) fn when(ms: i64, now: i64) -> String {
	let (l, n) = (format::local(ms), format::local(now));
	if (l.year, l.month, l.day) == (n.year, n.month, n.day) {
		format!("{:02}:{:02}", l.hour, l.minute)
	} else if l.year == n.year {
		format!("{} {} {:02}:{:02}", l.day, format::month_name(l.month), l.hour, l.minute)
	} else {
		format!("{} {} {}", l.day, format::month_name(l.month), l.year)
	}
}

// ---- range chips: a graph's and a timeline's -----------------------------------------------------

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// A year of a range's name is 365 days.
const YEAR_MS: i64 = 365 * DAY_MS;
/// The shortest range a name gives, and the longest but `all`.
const RANGE_LEAST_MS: i64 = HOUR_MS;
const RANGE_MOST_MS: i64 = 10 * YEAR_MS;

/// A long range by its name (protocol.md, "Range names"; history.js `historyRange`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Range {
	/// Its span, ms; none for all of it.
	pub ms: Option<i64>,
	/// As its name says it: the unit (`h`, `d`, `y`) and the count; none for `all`.
	pub says: Option<(char, i64)>,
}

/// The long range `name` says, or none for what is no range's name: `all`, or a whole number of
/// ASCII digits, six at most, without a leading zero, and `h`, `d` or `y` (365 days), an hour to
/// ten years long. One that is no name is skipped wherever it comes, never an error.
pub(super) fn range_of(name: &str) -> Option<Range> {
	if name == "all" {
		return Some(Range { ms: None, says: None });
	}
	let unit = name.chars().last()?;
	let digits = &name[..name.len() - unit.len_utf8()];
	let unit_ms = match unit {
		'h' => HOUR_MS,
		'd' => DAY_MS,
		'y' => YEAR_MS,
		_ => return None,
	};
	if digits.is_empty() || digits.len() > 6 || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	let n: i64 = digits.parse().ok()?;
	let ms = n * unit_ms;
	(RANGE_LEAST_MS..=RANGE_MOST_MS).contains(&ms).then_some(Range {
		ms: Some(ms),
		says: Some((unit, n)),
	})
}

/// A long range's span, ms; none for `all` (or what is no name).
pub(super) fn range_ms(key: &str) -> Option<i64> {
	range_of(key).and_then(|r| r.ms)
}

/// One of the chips over a graph or a timeline: its own range, live (`key` none), or a long one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Chip {
	pub key: Option<String>,
	/// Its span, ms; `all` longer than any.
	pub ms: i64,
}

/// The chips of a widget whose own range is `live_ms` and which offers `ranges`: its own and the
/// long ones whose names this client reads, shortest first and `all` last, whatever the list's
/// order; of two as long, the first named; none as long as its own. None where it offers none (a
/// small graph, a service before 0.7), or only its own would be left.
pub(super) fn chips(live_ms: i64, ranges: &[String]) -> Vec<Chip> {
	let mut out: Vec<Chip> = Vec::new();
	for name in ranges {
		let Some(r) = range_of(name) else { continue };
		let ms = r.ms.unwrap_or(i64::MAX);
		if ms != live_ms && !out.iter().any(|c| c.ms == ms) {
			out.push(Chip {
				key: Some(name.clone()),
				ms,
			});
		}
	}
	if out.is_empty() {
		return out;
	}
	out.push(Chip { key: None, ms: live_ms });
	out.sort_by_key(|c| c.ms);
	out
}

/// The chip of the range kept from last time (`kept`, a name), where it is still offered: by its
/// name, else one as long (`24h` kept, `1d` offered now). None where it isn't: its own range then.
pub(super) fn kept_chip<'c>(chips: &'c [Chip], kept: Option<&str>) -> Option<&'c Chip> {
	let kept = kept?;
	let long = |c: &&Chip| c.key.is_some();
	chips.iter().filter(long).find(|c| c.key.as_deref() == Some(kept)).or_else(|| {
		let ms = range_of(kept)?.ms.unwrap_or(i64::MAX);
		chips.iter().filter(long).find(|c| c.ms == ms)
	})
}

/// What a long range's chip says, from its name, not from its length: `36 h`, `1 day`, `2 days`,
/// `Year`, `2 years`, `All`.
fn range_label(r: &Range) -> String {
	match r.says {
		None => "All".into(),
		Some(('y', 1)) => "Year".into(),
		Some(('y', n)) => format!("{n} years"),
		Some(('d', 1)) => "1 day".into(),
		Some(('d', n)) => format!("{n} days"),
		Some((_, n)) => format!("{n} h"),
	}
}

/// What a chip says: its own range by its length (`10 min`), a long one by its name.
pub(super) fn chip_label(c: &Chip) -> String {
	match c.key.as_deref().and_then(range_of) {
		Some(r) => range_label(&r),
		None => format::span(c.ms),
	}
}

/// The words for a long range that couldn't be loaded (strings.js `rangeFailed`).
pub(super) fn failed_words(key: &str) -> String {
	let label = range_of(key).map_or_else(|| key.to_owned(), |r| range_label(&r));
	format!("Couldn’t load “{label}”. Showing the live readings.")
}

/// The chip after the one `shown` (none: its own), or before it, round.
pub(super) fn step_chip<'c>(chips: &'c [Chip], shown: Option<&str>, forward: bool) -> Option<&'c Chip> {
	let n = chips.len();
	if n == 0 {
		return None;
	}
	let i = chips.iter().position(|c| c.key.as_deref() == shown).unwrap_or(0);
	chips.get(if forward { (i + 1) % n } else { (i + n - 1) % n })
}

/// Compact: what a graph or a timeline wrote on its title line's rule kept apart from it by air:
/// the rule cleared between the `said` cells from `x` (a legend, a note) and in the cell after
/// them, and in the cell before the chips (`hits`).
pub(super) fn air(buf: &mut Buffer, hits: &[(u16, u16, usize)], x: u16, y: u16, said: u16) {
	let mut clear = |at: u16| {
		if let Some(c) = buf.cell_mut((at, y))
			&& c.symbol() == "─"
		{
			c.set_symbol(" ");
		}
	};
	if said > 0 {
		for at in x..=x.saturating_add(said) {
			clear(at);
		}
	}
	if let Some(first) = hits.first() {
		clear(first.0.saturating_sub(1));
	}
}

/// Cells all the chips take side by side.
pub(super) fn full_width(chips: &[Chip]) -> u16 {
	chips.iter().map(|c| chip_label(c).width() as u16 + 2).sum()
}

/// Cells the one shown takes alone between arrows, at the most.
pub(super) fn compact_width(chips: &[Chip]) -> u16 {
	chips.iter().map(|c| chip_label(c).width() as u16 + 4).max().unwrap_or(0)
}

/// The chips, ending at (`right`, `y`): all of them where they fit in `room`, the one `shown`
/// marked; else that one alone between arrows (`r` and `R` step through them). Where each went:
/// from x, to x, chip.
pub(super) fn draw_chips(
	buf: &mut Buffer,
	cx: &Cx,
	(right, y): (u16, u16),
	room: u16,
	chips: &[Chip],
	shown: Option<&str>,
) -> Vec<(u16, u16, usize)> {
	let picked = Style::new().fg(cx.theme.text).add_modifier(Modifier::BOLD);
	let picked = if cx.theme.depth == Depth::None {
		picked.add_modifier(Modifier::REVERSED)
	} else {
		picked.bg(cx.theme.surface)
	};
	let dim = cx.theme.dim_style();
	let current = chips.iter().position(|c| c.key.as_deref() == shown).unwrap_or(0);
	if full_width(chips) <= room {
		let mut x = right - full_width(chips);
		let mut out = Vec::new();
		for (i, c) in chips.iter().enumerate() {
			let text = format!(" {} ", chip_label(c));
			let w = text.width() as u16;
			put(buf, x, y, &text, w, if i == current { picked } else { dim });
			out.push((x, x + w, i));
			x += w;
		}
		return out;
	}
	let Some(c) = chips.get(current) else { return Vec::new() };
	let text = format!("‹ {} ›", chip_label(c));
	let w = text.width() as u16;
	if w > room {
		return Vec::new();
	}
	let x = right - w;
	put(buf, x, y, "‹ ", 2, dim);
	put(buf, x + 2, y, &chip_label(c), w - 4, picked);
	put(buf, x + w - 2, y, " ›", 2, dim);
	vec![(x, right, current)]
}

/// What the tests of the readings' widgets draw with: a widget, its state and points, a `Cx` over
/// them, and a render into a buffer read back as text.
#[cfg(test)]
pub(super) mod kit {
	use ratatui::{buffer::Buffer, layout::Rect};
	use serde_json::Value;

	use super::super::{Cx, View};
	use crate::app::hist::Hist;
	use crate::arrange::Density;
	use crate::format;
	use crate::proto::{Ui, Widget};
	use crate::store::Choices;
	use crate::theme::{Depth, Theme};

	pub struct Kit {
		pub ui: Ui,
		pub theme: Theme,
		pub choices: Choices,
		pub widget: Widget,
		pub value: Option<Value>,
		pub hist: Option<Hist>,
		pub t: i64,
		pub now: i64,
		pub live: bool,
		pub first_line: bool,
		pub density: Density,
		pub in_group: bool,
	}

	impl Kit {
		/// Without colours, so a render reads as its text.
		pub fn new(widget: Value) -> Kit {
			Kit {
				ui: Ui::default(),
				theme: Theme::new(Depth::None, false),
				choices: Choices::none(),
				widget: Widget::from_value(widget),
				value: None,
				hist: None,
				t: 0,
				now: 0,
				live: true,
				first_line: false,
				density: Density::Normal,
				in_group: false,
			}
		}

		pub fn state(&mut self, v: Value) {
			self.value = Some(v);
		}

		pub fn cx(&self) -> Cx<'_> {
			Cx {
				widget: &self.widget,
				state: self.value.as_ref(),
				hist: self.hist.as_ref(),
				line_history: None,
				first_line: self.first_line,
				t: self.t,
				now: self.now,
				ui: &self.ui,
				theme: &self.theme,
				opts: format::Opts::default(),
				control_on: true,
				live: self.live,
				in_group: self.in_group,
				viewport: 40,
				sort_asked: None,
				log_asked: None,
				choices: &self.choices,
				density: self.density,
			}
		}

		pub fn buffer(&self, view: &mut dyn View, w: u16, h: u16) -> Buffer {
			let area = Rect::new(0, 0, w, h);
			let mut buf = Buffer::empty(area);
			view.render(&self.cx(), area, &mut buf, false);
			buf
		}

		/// The rows drawn, as text.
		pub fn render(&self, view: &mut dyn View, w: u16, h: u16) -> Vec<String> {
			text(&self.buffer(view, w, h))
		}
	}

	pub fn text(buf: &Buffer) -> Vec<String> {
		let a = buf.area;
		(a.y..a.bottom())
			.map(|y| (a.x..a.right()).map(|x| buf[(x, y)].symbol().to_string()).collect())
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use super::kit::Kit;
	use super::*;
	use crate::proto::HistoryAnswer;
	use serde_json::json;

	const ALL: [&str; 6] = ["1h", "24h", "7d", "30d", "1y", "all"];

	fn all() -> Vec<String> {
		ALL.iter().map(|s| s.to_string()).collect()
	}

	#[test]
	fn chips_leave_out_one_as_long_as_its_own() {
		let keys = |c: &[Chip]| c.iter().map(|c| c.key.clone().unwrap_or_default()).collect::<Vec<_>>();
		assert_eq!(keys(&chips(600_000, &all())), ["", "1h", "24h", "7d", "30d", "1y", "all"]);
		assert_eq!(keys(&chips(86_400_000, &all())), ["1h", "", "7d", "30d", "1y", "all"]);
		assert!(chips(600_000, &[]).is_empty());
		assert!(chips(600_000, &["nope".into()]).is_empty());
		let labels: Vec<String> = chips(600_000, &all()).iter().map(chip_label).collect();
		assert_eq!(labels, ["10 min", "1 h", "24 h", "7 days", "30 days", "Year", "All"]);
		// Round, both ways.
		let c = chips(600_000, &all());
		assert_eq!(step_chip(&c, None, true).and_then(|c| c.key.as_deref()), Some("1h"));
		assert_eq!(step_chip(&c, None, false).and_then(|c| c.key.as_deref()), Some("all"));
		assert_eq!(step_chip(&c, Some("all"), true).map(|c| c.key.as_deref()), Some(None));
	}

	fn shared(name: &str) -> Value {
		let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
		serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
	}

	/// The cases the service, the page and the app are tested on (fixtures/range-names.json).
	#[test]
	fn range_names_as_the_service_the_page_and_the_app_read_them() {
		let f = shared("range-names.json");
		for case in f["names"].as_array().expect("names") {
			let name = case["name"].as_str().expect("name");
			let r = range_of(name).unwrap_or_else(|| panic!("{name} is a name"));
			assert_eq!(r.ms, case["seconds"].as_i64().map(|s| s * 1000), "{name}");
			assert_eq!(range_label(&r), case["text"].as_str().expect("text"), "{name}");
			assert!(failed_words(name).contains(case["text"].as_str().expect("text")), "{name}");
		}
		for name in f["not_names"].as_array().expect("not_names") {
			let name = name.as_str().expect("a string");
			assert_eq!(range_of(name), None, "{name:?} is no name");
			assert_eq!(range_ms(name), None);
		}
		for case in f["chips"].as_array().expect("chips") {
			let ranges = crate::proto::strings_of(&case["ranges"]);
			let own = case["own_seconds"].as_i64().expect("own") * 1000;
			let got: Vec<String> = chips(own, &ranges).iter().map(|c| c.key.clone().unwrap_or_default()).collect();
			assert_eq!(got, crate::proto::strings_of(&case["chips"]), "{case}");
		}
	}

	/// A `ui` whose settings name nine ranges (fixtures/0.11.6): every graph and timeline that
	/// offers ranges has a chip for each, in order, its own among them.
	#[test]
	fn a_ui_with_ranges_of_the_settings_own() {
		let ui: crate::proto::Ui = serde_json::from_value(shared("0.11.6/ui-ranges.json")).expect("ui");
		let mut seen = 0;
		for d in &ui.dashboards {
			for w in d.all_widgets() {
				let ranges = w.strings("ranges");
				if ranges.is_empty() {
					continue;
				}
				seen += 1;
				let c = chips(600_000, &ranges);
				assert_eq!(c.len(), ranges.len() + 1, "{}", w.id);
				assert!(c.windows(2).all(|p| p[0].ms < p[1].ms), "{}", w.id);
				let labels: Vec<String> = c.iter().map(chip_label).collect();
				assert_eq!(
					labels,
					["10 min", "1 h", "12 h", "24 h", "36 h", "48 h", "7 days", "30 days", "Year", "All"]
				);
			}
		}
		assert!(seen > 0);
	}

	#[test]
	fn a_kept_range_by_its_name_else_by_its_length() {
		let names = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
		let c = chips(600_000, &names(&["1h", "1d", "36h", "all"]));
		let key = |kept| kept_chip(&c, kept).and_then(|c| c.key.as_deref());
		assert_eq!(key(Some("36h")), Some("36h"));
		assert_eq!(key(Some("24h")), Some("1d"), "as long as one offered");
		assert_eq!(key(Some("all")), Some("all"));
		assert_eq!(key(Some("7d")), None, "no longer offered");
		assert_eq!(key(Some("soon")), None);
		assert_eq!(key(None), None);
		// Never its own range for a name as long as it.
		let c = chips(3_600_000, &names(&["1h", "12h"]));
		assert_eq!(kept_chip(&c, Some("1h")), None);
	}

	fn graph() -> Kit {
		let mut kit = Kit::new(json!({
			"id": "cpu/load", "type": "graph", "label": "Load", "span": 4, "height": "medium", "range": 600,
			"min": 0, "max": 100, "ranges": ALL,
			"series": [{"label": "CPU", "color": "cpu", "unit": "%", "format": "percent"}]
		}));
		let mut h = Hist::new(1, 600_000, 1000);
		for i in 0..=600 {
			h.append(1_700_000_000_000 + i * 1000, &[Some(50.0)]);
		}
		kit.hist = Some(h);
		kit.t = 1_700_000_600_000;
		kit.now = kit.t;
		kit.state(json!({"v": [50.0]}));
		kit
	}

	#[test]
	fn r_asks_for_a_long_range_and_a_stream_point_joins_only_a_step_later() {
		let mut kit = graph();
		let mut g = Graph::new(&kit.widget);
		let r = KeyEvent::from(KeyCode::Char('r'));
		let Outcome::Cmd(Cmd::Many(cmds)) = g.key(&kit.cx(), r) else {
			panic!("asks")
		};
		assert!(matches!(&cmds[0], Cmd::History(k) if k == "1h"));
		assert!(matches!(&cmds[1], Cmd::Remember(n, v) if n == "range" && v == "1h"));
		// Loading, in words.
		let out = kit.render(&mut g, 60, 11);
		assert!(out.iter().any(|l| l.contains("Loading…")), "{out:#?}");
		// The answer: 360 buckets of 10 s.
		let to = 1_700_000_600_000 / 10_000 * 10_000;
		let answer = HistoryAnswer {
			range: "1h".into(),
			from: to - 3_600_000,
			to,
			step_ms: 10_000,
			t: (0..360).map(|i| to - 3_600_000 + i * 10_000).collect(),
			v: vec![(0..360).map(|i| Some(f64::from(i % 100))).collect()],
			..HistoryAnswer::default()
		};
		let ok = Answer::History {
			range: "1h".into(),
			result: Ok(answer),
		};
		assert!(matches!(g.answer(&kit.cx(), ok), Outcome::Consumed));
		let last = |g: &Graph| g.long.as_ref().and_then(|l| l.hist.as_ref()).and_then(Hist::last_time);
		let newest = last(&g).expect("buckets");
		// A stream point under a step after the newest stays out; one a step after joins.
		kit.t = newest + 9_000;
		kit.state(json!({"v": [10.0]}));
		g.restored = true;
		assert!(matches!(g.data(&kit.cx()), Outcome::Ignored));
		assert_eq!(last(&g), Some(newest));
		kit.t = newest + 10_000;
		g.data(&kit.cx());
		assert_eq!(last(&g), Some(newest + 10_000));
		// The dashboard back on screen: asked anew.
		kit.first_line = true;
		assert!(matches!(g.data(&kit.cx()), Outcome::Cmd(Cmd::History(k)) if k == "1h"));
		// R goes back to its own range and forgets the choice.
		let back = KeyEvent::from(KeyCode::Char('R'));
		assert!(matches!(g.key(&kit.cx(), back), Outcome::Cmd(Cmd::Remember(_, Value::Null))));
		assert!(g.long.is_none());
	}

	#[test]
	fn a_range_that_fails_says_so_and_goes_back_to_live() {
		let kit = graph();
		let mut g = Graph::new(&kit.widget);
		g.key(&kit.cx(), KeyEvent::from(KeyCode::Char('R')));
		assert_eq!(g.long.as_ref().map(|l| l.key.as_str()), Some("all"));
		let failed = Answer::History {
			range: "all".into(),
			result: Err("The computer can't read its history".into()),
		};
		assert!(matches!(g.answer(&kit.cx(), failed), Outcome::Cmd(Cmd::Toast(_))));
		assert!(g.long.is_none());
		let out = kit.render(&mut g, 70, 11);
		assert!(out[1].contains("Couldn’t load “All”"), "{out:#?}");
	}

	#[test]
	fn a_kept_range_is_taken_up_with_the_first_line() {
		let mut kit = graph();
		kit.choices.set("cpu/load", "range", json!("7d"));
		let mut g = Graph::new(&kit.widget);
		assert!(matches!(g.data(&kit.cx()), Outcome::Cmd(Cmd::History(k)) if k == "7d"));
		// One not offered is left.
		let mut kit = graph();
		kit.choices.set("cpu/load", "range", json!("10y"));
		let mut g = Graph::new(&kit.widget);
		assert!(matches!(g.data(&kit.cx()), Outcome::Ignored));
	}

	#[test]
	fn a_medium_graph_with_its_axes_legend_and_chips() {
		let kit = graph();
		let mut g = Graph::new(&kit.widget);
		assert_eq!(g.height(&kit.cx(), 100), 10);
		let out = kit.render(&mut g, 100, 10);
		assert!(out[1].starts_with("│ ● CPU 50%"), "{out:#?}");
		assert!(out[1].ends_with(" 10 min  1 h  24 h  7 days  30 days  Year  All  │"), "{out:#?}");
		// The value axis in the widget's format, the times under the lines.
		assert!(out[2].starts_with("│ 100% "), "{out:#?}");
		assert!(out[7].starts_with("│    0 "), "{out:#?}");
		assert!(out[8].contains(':'), "{out:#?}");
		// A steady 50 on 0–100: the line halfway, across.
		assert!(out[5].starts_with("│  50% ⠉⠉⠉⠉"), "{out:#?}");
		// Narrow: the chips on a row of their own, or the one shown alone.
		let out = kit.render(&mut g, 40, 11);
		assert!(out[1].contains("‹ 10 min ›"), "{out:#?}");
	}

	#[test]
	fn the_cursor_reads_values_at_a_moment() {
		let mut kit = graph();
		let mut h = Hist::new(1, 600_000, 1000);
		for i in 0..=600 {
			h.append(1_700_000_000_000 + i * 1000, &[Some(i as f64 / 6.0)]);
		}
		kit.hist = Some(h);
		let mut g = Graph::new(&kit.widget);
		kit.render(&mut g, 100, 10);
		let left = KeyEvent::from(KeyCode::Left);
		assert!(matches!(g.key(&kit.cx(), left), Outcome::Consumed));
		let out = kit.render(&mut g, 100, 10);
		assert!(out[1].starts_with("│ now  ● CPU 100%"), "{out:#?}");
		// Half way back: five minutes ago, the value then; a marker down the lines.
		let half = KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT);
		for _ in 0..5 {
			g.key(&kit.cx(), half);
		}
		let out = kit.render(&mut g, 100, 10);
		assert!(out[1].contains("min ago"), "{out:#?}");
		assert!(out.iter().filter(|l| l.contains('│')).count() > 3);
		// → past the newest ends it; → without one is the app's.
		let right = KeyEvent::from(KeyCode::Right);
		assert!(matches!(g.key(&kit.cx(), KeyEvent::from(KeyCode::Esc)), Outcome::Consumed));
		assert!(matches!(g.key(&kit.cx(), right), Outcome::Ignored));
	}

	#[test]
	fn small_and_empty() {
		let mut kit = Kit::new(json!({
			"id": "overview/network", "type": "graph", "label": "Network", "span": 4, "height": "small",
			"series": [{"label": "Download", "format": "rate", "unit": "B/s"}, {"label": "Upload", "format": "rate", "unit": "B/s"}]
		}));
		let g = Graph::new(&kit.widget);
		assert_eq!(g.height(&kit.cx(), 60), 2 + 1 + 3);
		kit.state(json!({"v": [null, 2048.0], "text": "Asleep"}));
		let out = kit.render(&mut Graph::new(&kit.widget), 60, 6);
		assert!(out[1].starts_with("│ ● Download Asleep  ● Upload 2.00 KiB/s"), "{out:#?}");
	}
}
