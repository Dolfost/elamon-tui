//! `bars`: one bar per item of a collection (CPU cores), each in its level's colour, full at `max`
//! (the state's where it changes; 100 without one). Under each, where there is room, its label
//! and its figure in its level's colour; where there isn't, how many, their average and highest.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Style},
};
use unicode_width::UnicodeWidthStr;

use super::common::{DASH, Frame, LOADING, accent, caption, card, compact, put};
use super::value::level_style;
use super::{Cmd, Cx, Outcome, View};
use crate::arrange::Density;
use crate::draw;
use crate::format;
use crate::proto::Widget;

pub struct Bars;

impl Bars {
	pub fn new(_w: &Widget) -> Bars {
		Bars
	}
}

/// The bars' rows: 4; 2 compact, 5 roomy.
const BAR_ROWS: u16 = 4;

fn bar_rows(cx: &Cx) -> u16 {
	match cx.density {
		Density::Compact => 2,
		Density::Normal => BAR_ROWS,
		Density::Roomy => BAR_ROWS + 1,
	}
}

/// Each bar's columns, from and to, across `width` (as `draw::bars` shares it: a column apart
/// where each can have two); none when there are more bars than columns.
fn places(n: usize, width: u16) -> Option<Vec<(u16, u16)>> {
	let w = usize::from(width);
	if n == 0 || n > w {
		return None;
	}
	let gap = usize::from(w / n >= 2);
	let room = w - gap * (n - 1);
	Some(
		(0..n)
			.map(|i| ((i * room / n + i * gap) as u16, ((i + 1) * room / n + i * gap) as u16))
			.collect(),
	)
}

/// What goes under the bars at `width`: each one's label and figure, each row only where every
/// one of them fits under its bar (and the gap after it); none for either, the summary instead.
struct Cells {
	labels: Option<Vec<String>>,
	figures: Option<Vec<String>>,
}

fn cells(cx: &Cx, width: u16) -> Cells {
	let none = Cells {
		labels: None,
		figures: None,
	};
	let Some(s) = cx.st() else { return none };
	let values = s.values();
	let Some(places) = places(values.len(), width) else {
		return none;
	};
	// Each text's room: its bar and the gap after it, but a cell to keep it from the next.
	let slot = |i: usize| match places.get(i + 1) {
		Some(next) => usize::from(next.0 - places[i].0).saturating_sub(1),
		None => usize::from(width - places[i].0),
	};
	let fits = |texts: &[String]| texts.iter().enumerate().all(|(i, t)| t.width() <= slot(i));
	let names = s.strings("labels");
	let labels: Vec<String> = (0..values.len())
		.map(|i| names.get(i).cloned().flatten().unwrap_or_else(|| i.to_string()))
		.collect();
	let (fmt, unit) = (cx.widget.format(), cx.widget.unit());
	let figure = |short: bool| -> Vec<String> {
		values
			.iter()
			.map(|v| match v {
				None => DASH.to_owned(),
				Some(v) if short => format::axis(*v, fmt, unit, cx.opts),
				Some(v) => format::number(*v, fmt, unit, cx.opts),
			})
			.collect()
	};
	let (long, short) = (figure(false), figure(true));
	let figures = if fits(&long) {
		Some(long)
	} else if fits(&short) {
		Some(short)
	} else {
		None
	};
	Cells {
		labels: fits(&labels).then_some(labels),
		figures,
	}
}

impl View for Bars {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		// The labels where they fit (not compact); the figures, or the summary in their place.
		let f = Frame::of(cx);
		let c = cells(cx, width.saturating_sub(f.cols()));
		let labels = c.labels.is_some() && !compact(cx);
		f.rows() + bar_rows(cx) + u16::from(labels) + 1 + u16::from(cx.widget.has_caption())
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let inner = card(cx, area, buf, focused, None);
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		let dim = cx.theme.dim_style();
		let Some(s) = cx.st() else {
			put(buf, x, inner.y, LOADING, w, dim);
			return;
		};
		let values = s.values();
		let levels = s.strings("levels");
		let max = cx.widget.num("max").or(s.max()).filter(|m| *m > 0.0).unwrap_or(100.0);
		let level = |i: usize| levels.get(i).cloned().flatten();
		let fracs: Vec<(f64, Color)> = values
			.iter()
			.enumerate()
			.map(|(i, v)| {
				let style = level_style(cx, level(i).as_deref(), 0.0, accent(cx));
				((v.unwrap_or(0.0) / max).clamp(0.0, 1.0), style.fg.unwrap_or(accent(cx)))
			})
			.collect();
		let rows = bar_rows(cx).min(inner.height);
		let places = places(values.len(), w);
		match &places {
			Some(places) => {
				for (&(a, b), &f) in places.iter().zip(&fracs) {
					draw::bars(Rect::new(x + a, inner.y, b - a, rows), buf, &[f], cx.theme.track);
				}
			}
			None => draw::bars(Rect::new(x, inner.y, w, rows), buf, &fracs, cx.theme.track),
		}
		let mut y = inner.y + rows;
		let c = cells(cx, w);
		let centred = |buf: &mut Buffer, y: u16, i: usize, text: &str, style: Style| {
			if let Some(places) = &places {
				let (a, b) = places[i];
				let bar = usize::from(b - a);
				let left = if text.width() <= bar { (bar - text.width()) / 2 } else { 0 };
				put(buf, x + a + left as u16, y, text, w.saturating_sub(a), style);
			}
		};
		if let Some(labels) = c.labels.as_ref().filter(|_| !compact(cx))
			&& y < inner.bottom()
		{
			for (i, l) in labels.iter().enumerate() {
				centred(buf, y, i, l, dim);
			}
			y += 1;
		}
		if let Some(figures) = &c.figures
			&& y < inner.bottom()
		{
			for (i, f) in figures.iter().enumerate() {
				let style = level_style(cx, level(i).as_deref(), 0.0, cx.theme.text);
				centred(buf, y, i, f, style);
			}
			y += 1;
		}
		let known: Vec<f64> = values.iter().flatten().copied().collect();
		if c.figures.is_none() && !known.is_empty() && y < inner.bottom() {
			let avg = known.iter().sum::<f64>() / known.len() as f64;
			let top = known.iter().copied().fold(f64::MIN, f64::max);
			let (fmt, unit) = (cx.widget.format(), cx.widget.unit());
			let text = format!(
				"{} bars · average {} · highest {}",
				values.len(),
				format::number(avg, fmt, unit, cx.opts),
				format::number(top, fmt, unit, cx.opts)
			);
			put(buf, x, y, &text, w, dim);
			y += 1;
		}
		if let Some(cap) = caption(cx)
			&& y < inner.bottom()
		{
			put(buf, x, inner.bottom() - 1, &cap, w, dim);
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
	fn labels_and_figures_under_the_bars_where_they_fit() {
		let mut kit = Kit::new(json!({"id": "b", "type": "bars", "label": "Cores", "format": "percent", "unit": "%", "max": 100}));
		kit.state(
			json!({"v": [100.0, 50.0, 0.0, 25.0], "labels": ["0", "1", "2", "3"], "levels": ["critical", "normal", "normal", "normal"]}),
		);
		let b = Bars::new(&kit.widget);
		assert_eq!(b.height(&kit.cx(), 24), 2 + 4 + 2);
		let out = kit.render(&mut Bars, 24, 8);
		assert_eq!(
			out,
			[
				"╭ ◇ Cores ─────────────╮",
				"│ ████ ···· ···· ····· │",
				"│ ████ ···· ···· ····· │",
				"│ ████ ████ ···· ····· │",
				"│ ████ ████ ···· █████ │",
				"│  0    1    2     3   │",
				"│ 100% 50%   0%   25%  │",
				"╰──────────────────────╯",
			]
		);
		// Too many for their figures: how many, the average and the highest.
		kit.state(json!({ "v": vec![10.0; 12] }));
		let b = Bars::new(&kit.widget);
		assert_eq!(b.height(&kit.cx(), 40), 2 + 4 + 1 + 1, "the labels fit, the figures don't");
		let out = kit.render(&mut Bars, 40, 8);
		assert_eq!(out[5], "│ 0  1  2  3  4  5  6  7  8  9  10 11  │");
		assert_eq!(out[6], "│ 12 bars · average 10% · highest 10%  │");
		// Narrower: no labels either.
		assert_eq!(b.height(&kit.cx(), 24), 2 + 4 + 1);
	}
}
