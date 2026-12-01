//! `list`: rows of a label (left, dim) and a value (right, in its level's colour); once readings
//! come, a row with nothing to show is left out. A row too long for its line wraps: the label in
//! a column of its own, the value in the rest, each over as many lines as it needs (three at most).
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use super::common::{DASH, Frame, LOADING, caption, card, compact, figure_of, put, put_right, wrap};
use super::value::level_style;
use super::{Cmd, Cx, Outcome, View};
use crate::proto::Widget;

pub struct List {
	/// Each item's label, format and unit.
	items: Vec<(String, Option<String>, Option<String>)>,
}

/// Lines a label or a value wraps to at most.
const MOST_LINES: usize = 3;

/// A row as shown: its label, its value, and the value's level.
struct Row {
	label: String,
	value: String,
	level: Option<String>,
}

impl List {
	pub fn new(w: &Widget) -> List {
		let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
		List {
			items: w
				.list("items")
				.iter()
				.map(|i| (s(i, "label").unwrap_or_default(), s(i, "format"), s(i, "unit")))
				.collect(),
		}
	}

	/// The rows shown: before any reading, every row with "…"; after, those with something to show.
	fn rows(&self, cx: &Cx) -> Vec<Row> {
		let Some(s) = cx.st() else {
			return self
				.items
				.iter()
				.map(|(l, _, _)| Row {
					label: l.clone(),
					value: LOADING.to_owned(),
					level: None,
				})
				.collect();
		};
		let states = s.items();
		self.items
			.iter()
			.enumerate()
			.filter_map(|(i, (label, fmt, unit))| {
				let st = *states.get(i)?;
				let shows = st.text().is_some() || st.num().is_some() || matches!(st.v(), Value::String(_) | Value::Bool(_));
				if !shows {
					return None;
				}
				Some(Row {
					label: label.clone(),
					value: figure_of(cx, st, fmt.as_deref(), unit.as_deref()),
					level: st.level().map(str::to_owned),
				})
			})
			.collect()
	}
}

/// A row's lines at `w` columns: (label, value) each, the value to be put at the right.
fn lines(label: &str, value: &str, w: u16) -> Vec<(String, String)> {
	let (lw, vw) = (label.width() as u16, value.width() as u16);
	if lw + 1 + vw <= w || w < 3 {
		return vec![(label.to_owned(), value.to_owned())];
	}
	// The label keeps a third of the line at least, or what the value leaves it.
	let label_col = lw.min((w / 3).max(w.saturating_sub(vw + 1))).max(1);
	let value_col = w.saturating_sub(label_col + 1).max(1);
	let ls = wrap(label, label_col, MOST_LINES);
	let vs = wrap(value, value_col, MOST_LINES);
	(0..ls.len().max(vs.len()))
		.map(|i| (ls.get(i).cloned().unwrap_or_default(), vs.get(i).cloned().unwrap_or_default()))
		.collect()
}

/// Compact, a wide list's rows side by side, in columns this wide at least, this far apart.
const COLUMN_LEAST: u16 = 26;
const COLUMN_GAP: u16 = 3;

/// The columns `rows` are laid out in at `w` cells: compact, as many (3 at most) as leave each
/// its least and every row on one line of its column; else one.
fn columns(cx: &Cx, rows: &[Row], w: u16) -> u16 {
	if !compact(cx) {
		return 1;
	}
	(2..=3u16)
		.rev()
		.find(|&n| {
			let col = w.saturating_sub((n - 1) * COLUMN_GAP) / n;
			rows.len() >= usize::from(n)
				&& col >= COLUMN_LEAST
				&& rows.iter().all(|r| r.label.width() + 1 + r.value.width() <= usize::from(col))
		})
		.unwrap_or(1)
}

/// A row's style: its level's colour, bold above normal.
fn row_style(cx: &Cx, row: &Row) -> ratatui::style::Style {
	let style = level_style(cx, row.level.as_deref(), 0.0, cx.theme.text);
	if row.level.as_deref().is_some_and(|l| l != "normal") {
		style.add_modifier(Modifier::BOLD)
	} else {
		style
	}
}

impl View for List {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let f = Frame::of(cx);
		let w = width.saturating_sub(f.cols());
		let shown = self.rows(cx);
		let n = columns(cx, &shown, w);
		let rows: usize = if n > 1 {
			shown.len().div_ceil(usize::from(n))
		} else {
			shown.iter().map(|r| lines(&r.label, &r.value, w).len()).sum()
		};
		f.rows() + (rows as u16).max(1) + u16::from(cx.widget.has_caption())
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let inner = card(cx, area, buf, focused, None);
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		let dim = cx.theme.dim_style();
		let cap = caption(cx);
		let bottom = inner.bottom() - u16::from(cap.is_some() && inner.height > 1);
		let mut y = inner.y;
		let rows = self.rows(cx);
		if rows.is_empty() {
			put(buf, x, y, DASH, w, dim);
		}
		let n = columns(cx, &rows, w);
		if n > 1 {
			// Down each column, then the next.
			let col = w.saturating_sub((n - 1) * COLUMN_GAP) / n;
			let per = rows.len().div_ceil(usize::from(n));
			for (i, row) in rows.iter().enumerate() {
				let (c, line) = ((i / per) as u16, (i % per) as u16);
				let (cx0, ly) = (x + c * (col + COLUMN_GAP), y + line);
				if ly >= bottom {
					continue;
				}
				let vw = put_right(buf, cx0 + col, ly, &row.value, col, row_style(cx, row));
				put(buf, cx0, ly, &row.label, col.saturating_sub(vw + 1), dim);
			}
			if let Some(c) = cap
				&& inner.height > 1
			{
				put(buf, x, inner.bottom() - 1, &c, w, dim);
			}
			return;
		}
		for row in rows {
			let style = row_style(cx, &row);
			for (label, value) in lines(&row.label, &row.value, w) {
				if y >= bottom {
					break;
				}
				let vw = put_right(buf, x + w, y, &value, w, style);
				put(buf, x, y, &label, w.saturating_sub(vw + 1), dim);
				y += 1;
			}
		}
		if let Some(c) = cap
			&& inner.height > 1
		{
			put(buf, x, inner.bottom() - 1, &c, w, dim);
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

#[cfg(test)]
mod tests {
	use super::super::graph::kit::Kit;
	use super::*;
	use serde_json::json;

	#[test]
	fn a_long_row_wraps_in_columns() {
		assert_eq!(lines("Temp", "54°C", 20), [("Temp".into(), "54°C".into())]);
		assert_eq!(
			lines("Model", "Intel(R) Core(TM) i7-14700HX", 24),
			[
				("Model".to_string(), "Intel(R) Core(TM)".to_string()),
				(String::new(), "i7-14700HX".to_string())
			]
		);
		// A long label keeps a third of the line.
		let l = lines("A label that is rather long", "39%", 15);
		assert_eq!(l[0].1, "39%");
		assert!(l.iter().all(|(a, _)| a.width() <= 11));
	}

	#[test]
	fn rows_with_nothing_are_left_out_once_readings_come() {
		let mut kit = Kit::new(json!({"id": "l", "type": "list", "label": "Details", "items": [
			{"label": "Model", "format": "text"},
			{"label": "Missing"},
			{"label": "Temperature", "format": "temp", "unit": "°C"}
		]}));
		let list = List::new(&kit.widget);
		assert_eq!(list.height(&kit.cx(), 30), 2 + 3);
		kit.state(json!({"items": [{"v": "Ryzen"}, {"v": null}, {"v": 54.0, "level": "warning"}]}));
		assert_eq!(list.height(&kit.cx(), 30), 2 + 2);
		let out = kit.render(&mut List::new(&kit.widget), 30, 4);
		assert_eq!(out[1], "│ Model                Ryzen │");
		assert_eq!(out[2], "│ Temperature           54°C │");
	}
}
