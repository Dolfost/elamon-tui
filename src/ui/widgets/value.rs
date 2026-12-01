//! `value`: a number or text, large, coloured by its level; with `spark`, a small graph of it under it.
//! Also the figure and level helpers the other readings (gauge, meter, status, list, bars) share.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Modifier, Style},
};
use unicode_width::UnicodeWidthStr;

use super::common::{DASH, LOADING, accent, caption, card_head, compact, figure, figure_under, head_rest, put, reading_line, state_color};
use super::{Cmd, Cx, Outcome, View};
use crate::app::hist::Hist;
use crate::arrange::Density;
use crate::draw::{self, Series};
use crate::format;
use crate::proto::{State, Widget};
use crate::theme::{Depth, Level};

pub struct Value {
	spark: bool,
}

impl Value {
	pub fn new(w: &Widget) -> Value {
		Value {
			spark: w.bool("spark") == Some(true),
		}
	}
}

/// The least rows a spark gets; it takes the rows a taller row of the grid leaves over.
const SPARK_ROWS: u16 = 2;
const SPARK_ROWS_ROOMY: u16 = 3;

impl View for Value {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let cap = u16::from(cx.widget.has_caption());
		// Compact, one line: its label, its figure, its spark; the caption under it. On a tile too
		// narrow for the label and the figure, the figure on a row of its own.
		if compact(cx) {
			return 1 + u16::from(figure_under(cx, width, 0)) + cap;
		}
		let spark = if cx.density == Density::Roomy {
			SPARK_ROWS_ROOMY
		} else {
			SPARK_ROWS
		};
		2 + 1 + if self.spark { spark } else { 0 } + cap
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let under = figure_under(cx, area.width, 0);
		let keep = if under { 0 } else { 1 + figure(cx).width() as u16 };
		let (inner, head) = card_head(cx, area, buf, focused, None, keep);
		if compact(cx) {
			let (head, inner) = reading_line(inner, head, under);
			let used = put_figure(buf, head.x, head.y, head.width, cx, cx.theme.text);
			// The spark over the rule: where it has no points yet, the rule.
			let rest = head_rest(buf, head, used);
			if self.spark
				&& let Some(h) = cx.hist
				&& rest.width >= 3
			{
				let (values, scale) = spark(cx, h, rest.width);
				draw::spark_in(rest, buf, &values, state_color(cx, accent(cx)), scale);
			}
			if let Some(c) = caption(cx)
				&& inner.height > 0
				&& inner.width > 2
			{
				put(buf, inner.x + 1, inner.y, &c, inner.width - 2, cx.theme.dim_style());
			}
			return;
		}
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		put_figure(buf, x, inner.y, w, cx, cx.theme.text);
		let cap = caption(cx);
		let cap_rows = u16::from(cap.is_some());
		let mut y = inner.y + 1;
		if self.spark {
			let rows = inner.bottom().saturating_sub(y + cap_rows);
			if let Some(h) = cx.hist
				&& rows > 0
			{
				let (values, scale) = spark(cx, h, w);
				draw::spark_in(Rect::new(x, y, w, rows), buf, &values, state_color(cx, accent(cx)), scale);
			}
			y += rows;
		}
		if let Some(c) = cap
			&& y < inner.bottom()
		{
			put(buf, x, y, &c, w, cx.theme.dim_style());
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		match (key.code, cx.opens()) {
			(KeyCode::Enter, Some(d)) => Outcome::Cmd(Cmd::Open(d.to_owned())),
			_ => Outcome::Ignored,
		}
	}

	fn click(&mut self, cx: &Cx, _x: u16, _y: u16) -> Outcome {
		cx.opens().map(|d| Outcome::Cmd(Cmd::Open(d.to_owned()))).unwrap_or_default()
	}
}

/// A spark's columns over its window, `width` of them, oldest at the left, and its scale.
///
/// By time, as the page's chart: each column the highest point in its share of the window; one
/// without a point carries the one before it on, unless a gap (a pause of the stream) is there.
/// The scale is fixed, as a graph's: the widget's `min` and `max` (the state's, where it changes),
/// 0–100 for a percentage, else from nothing up to the round figure over the highest (in powers
/// of two for bytes): a value that holds steady doesn't fill it.
pub(super) fn spark(cx: &Cx, h: &Hist, width: u16) -> (Vec<Option<f64>>, (f64, f64)) {
	let w = cx.widget;
	let fmt = w.format();
	let max = cx
		.st()
		.and_then(|s| s.max())
		.or(w.num("max"))
		.or((fmt == Some("percent")).then_some(100.0));
	let binary = matches!(fmt, Some("bytes" | "rate"));
	let Some(last) = h.last_time() else {
		return (Vec::new(), (0.0, 1.0));
	};
	let from = last - h.window_ms;
	let v = h.v.first().map(Vec::as_slice).unwrap_or(&[]);
	let series = [Series {
		t: &h.t,
		v,
		color: Color::Reset,
	}];
	let scale = draw::scale_with(&series, from, w.num("min"), max, None, binary);
	(columns(&h.gapped_times(), &h.gapped(0), from, last, width), scale)
}

/// Points (`t`, `v`; a `None` a gap) as `width` columns from `from` to `to`.
fn columns(t: &[i64], v: &[Option<f64>], from: i64, to: i64, width: u16) -> Vec<Option<f64>> {
	let width = usize::from(width);
	if width == 0 || to <= from {
		return Vec::new();
	}
	let span = (to - from) as f64;
	let mut out = vec![None; width];
	let mut i = t.partition_point(|&x| x < from);
	for (c, col) in out.iter_mut().enumerate() {
		// The column's end; the last one holds the newest point.
		let end = if c + 1 == width {
			i64::MAX
		} else {
			from + (span * (c + 1) as f64 / width as f64) as i64
		};
		let start = i;
		let mut top: Option<f64> = None;
		while i < t.len() && t[i] < end {
			if let Some(x) = v.get(i).copied().flatten() {
				top = Some(top.map_or(x, |m: f64| m.max(x)));
			}
			i += 1;
		}
		*col = if i > start {
			top
		} else if start > 0 && start < t.len() {
			// None here: the line goes on through it from the point before, gaps aside.
			v.get(start - 1).copied().flatten()
		} else {
			None
		};
	}
	out
}

/// A state's figure as two parts, the number and its unit (which reads dimmer, attached as
/// `format` writes it: `42` `%`, `1.50` ` GiB`): the word the service gave, the value by the
/// widget's format, a dash for a missing one, "…" before any state.
pub(super) fn figure_parts(cx: &Cx, s: Option<State>, fmt: Option<&str>, unit: Option<&str>) -> (String, String) {
	let Some(s) = s else {
		return (LOADING.into(), String::new());
	};
	if let Some(t) = s.text() {
		return (t.to_owned(), String::new());
	}
	if let Some(n) = s.num() {
		let (num, u) = format::parts(n, fmt, unit, cx.opts);
		let u = match u {
			Some(u) if format::attached(&u) => u,
			Some(u) => format!(" {u}"),
			None => String::new(),
		};
		return (num, u);
	}
	(
		format::value(s.v(), fmt, unit, cx.opts).unwrap_or_else(|| DASH.into()),
		String::new(),
	)
}

/// The style of a level: its colour, blended toward the next, over `base`; where there are no
/// colours, a warning underlined and a critical reversed, so it still stands out.
pub(super) fn level_style(cx: &Cx, level: Option<&str>, blend: f64, base: Color) -> Style {
	let lv = Level::parse(level);
	if cx.theme.depth == Depth::None {
		return match lv {
			Level::Normal => Style::new(),
			Level::Warning => Style::new().add_modifier(Modifier::UNDERLINED),
			Level::Critical => Style::new().add_modifier(Modifier::REVERSED),
		};
	}
	Style::new().fg(cx.theme.level(lv, blend, base))
}

/// The style of the widget's own state's level, over `base`.
pub(super) fn state_style(cx: &Cx, base: Color) -> Style {
	match cx.st() {
		Some(s) => level_style(cx, s.level(), s.blend(), base),
		None => Style::new().fg(base),
	}
}

/// Writes the widget's figure at (`x`, `y`), at most `max` cells: the number bold in its level's
/// colour (over `base`), the unit after it dimmer. The cells it took.
pub(super) fn put_figure(buf: &mut Buffer, x: u16, y: u16, max: u16, cx: &Cx, base: Color) -> u16 {
	let (num, unit) = figure_parts(cx, cx.st(), cx.widget.format(), cx.widget.unit());
	put_parts(
		buf,
		(x, y),
		max,
		cx,
		(&num, &unit),
		state_style(cx, base).add_modifier(Modifier::BOLD),
	)
}

/// Writes a number in `style` and its unit dimmer after it, the unit left out where only the
/// number fits.
pub(super) fn put_parts(buf: &mut Buffer, (x, y): (u16, u16), max: u16, cx: &Cx, (num, unit): (&str, &str), style: Style) -> u16 {
	let whole = num.width() + unit.width();
	let used = put(buf, x, y, num, max, style);
	if whole <= usize::from(max) && !unit.is_empty() {
		used + put(buf, x + used, y, unit, max - used, cx.theme.dim_style())
	} else {
		used
	}
}

#[cfg(test)]
mod tests {
	use super::super::graph::kit::Kit;
	use super::*;
	use serde_json::json;

	#[test]
	fn columns_by_time_carry_on_but_not_across_a_gap() {
		let t = [0, 1000, 2000, 3000, 5000];
		let v = [Some(1.0), Some(3.0), None, Some(2.0), Some(4.0)];
		// Five columns a second wide each.
		assert_eq!(columns(&t, &v, 0, 5000, 5), [Some(1.0), Some(3.0), None, Some(2.0), Some(4.0)]);
		// Two points a column: the highest.
		assert_eq!(columns(&t, &v, 0, 4000, 2), [Some(3.0), Some(4.0)]);
		// Wider than the points: a column without one carries the one before.
		let t = [0, 10_000];
		let v = [Some(1.0), Some(2.0)];
		assert_eq!(columns(&t, &v, 0, 10_000, 4), [Some(1.0), Some(1.0), Some(1.0), Some(2.0)]);
		assert!(columns(&t, &v, 5, 5, 4).is_empty());
	}

	#[test]
	fn a_steady_percentage_fills_half_the_spark() {
		let mut kit = Kit::new(json!({"id": "v", "type": "value", "label": "Steady", "format": "percent", "spark": true}));
		kit.state(json!({"v": 50.0}));
		let mut h = Hist::new(1, 600_000, 1000);
		for i in 0..600 {
			h.append(i * 1000, &[Some(50.0)]);
		}
		kit.hist = Some(h);
		let v = Value::new(&kit.widget);
		assert_eq!(v.height(&kit.cx(), 30), 5);
		let out = kit.render(&mut Value::new(&kit.widget), 30, 5);
		assert_eq!(out[1], "│ 50%                        │");
		// Two rows of spark: the lower full, the upper empty; a steady 50% doesn't fill it.
		assert!(out[2].trim_matches(|c| c == '│' || c == ' ').is_empty(), "{out:#?}");
		assert!(out[3].contains("████"), "{out:#?}");
		// A taller row of the grid: the spark takes it, half full still.
		let out = kit.render(&mut Value::new(&kit.widget), 30, 6);
		assert_eq!(out[3], format!("│ {} │", "▄".repeat(26)));
	}

	#[test]
	fn a_word_and_the_unit_apart() {
		let mut kit = Kit::new(json!({"id": "v", "type": "value", "label": "GPU", "format": "bytes", "caption": true}));
		kit.state(json!({"v": 1536.0, "caption": "of 16 GiB"}));
		let out = kit.render(&mut Value::new(&kit.widget), 20, 4);
		assert_eq!(
			out,
			[
				"╭ ◇ GPU ───────────╮",
				"│ 1.50 KiB         │",
				"│ of 16 GiB        │",
				"╰──────────────────╯"
			]
		);
		kit.state(json!({"v": null, "text": "Asleep"}));
		let out = kit.render(&mut Value::new(&kit.widget), 20, 4);
		assert_eq!(out[1], "│ Asleep           │");
		// Narrower than the figure and its unit: the number alone.
		kit.state(json!({"v": 1536.0}));
		let out = kit.render(&mut Value::new(&kit.widget), 8, 4);
		assert_eq!(out[1], "│ 1.50 │");
	}
}
