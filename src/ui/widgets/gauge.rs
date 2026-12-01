//! `gauge`: a ring filled from `min` to `max` (the state's, where it changes), in the level's colour,
//! the figure inside it (beside it when too long), the caption beside it; on a narrow tile, the
//! caption under the ring. Compact, one line: its label, its figure and a bar for the ring; the
//! caption under it.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};
use unicode_width::UnicodeWidthStr;

use super::common::{accent, caption, card_head, compact, figure, figure_under, fraction, put, reading_line, state_color, wrap};
use super::value::{figure_parts, put_parts, state_style};
use super::{Cmd, Cx, Outcome, View};
use crate::arrange::Density;
use crate::draw;
use crate::proto::Widget;

pub struct Gauge;

impl Gauge {
	pub fn new(_w: &Widget) -> Gauge {
		Gauge
	}
}

/// The ring's rows; it is as wide as round at the terminal's cells (9 columns where a cell is
/// twice as tall as wide, 11 where 2.5). Roomy, a row more.
const RING_ROWS: u16 = 4;
const RING_ROWS_ROOMY: u16 = 5;

/// The ring's rows at the layout's density.
fn ring_rows(cx: &Cx) -> u16 {
	if cx.density == Density::Roomy { RING_ROWS_ROOMY } else { RING_ROWS }
}
/// The least room beside the ring for its caption; narrower, the caption goes under it.
const BESIDE_MIN: u16 = 10;
/// Rows a caption under the ring wraps to at most.
const CAPTION_ROWS: usize = 2;

/// The ring's columns at `rows` rows: as wide as it is round on the terminal's cells.
fn ring_cols(cx: &Cx, rows: u16) -> u16 {
	draw::ring_width(rows, cx.theme.cell)
}

/// The ring's rectangle at the top left of `inner` (centred when nothing goes beside it): as tall
/// as the rows left over the `under` ones (a row of the grid made taller by a neighbour gives it
/// more), as wide as round, never wider than leaves the caption its room.
fn ring_rect(cx: &Cx, inner: Rect, beside: bool, under: u16) -> Rect {
	let room = if beside {
		inner.width.saturating_sub(1 + 2 + BESIDE_MIN)
	} else {
		inner.width.saturating_sub(2)
	};
	let mut rows = inner.height.saturating_sub(under).max(ring_rows(cx).min(inner.height));
	let mut w = ring_cols(cx, rows);
	if w > room {
		// Narrower: as many rows as a ring that wide is round in.
		w = room.max(ring_cols(cx, ring_rows(cx)).min(inner.width.saturating_sub(1)));
		while rows > 1 && ring_cols(cx, rows) > w {
			rows -= 1;
		}
	}
	let x = if beside {
		inner.x + 1
	} else {
		inner.x + inner.width.saturating_sub(w) / 2
	};
	Rect::new(x, inner.y, w, rows)
}

/// Whether the caption and a long figure go beside the ring at `inner_w` columns.
fn beside(cx: &Cx, inner_w: u16) -> bool {
	inner_w >= 1 + ring_cols(cx, ring_rows(cx)) + 2 + BESIDE_MIN
}

/// Rows under the ring where nothing goes beside it: the caption, and a figure too long for the
/// hole (a percentage fits).
fn under_rows(cx: &Cx, inner_w: u16) -> u16 {
	if beside(cx, inner_w) {
		return 0;
	}
	let fig = u16::from(cx.widget.format() != Some("percent"));
	let cap = match caption(cx) {
		Some(c) => wrap(&c, inner_w.saturating_sub(2), CAPTION_ROWS).len() as u16,
		None => u16::from(cx.widget.has_caption()),
	};
	fig + cap
}

impl View for Gauge {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		if compact(cx) {
			return 1 + u16::from(figure_under(cx, width, 0)) + u16::from(cx.widget.has_caption());
		}
		2 + ring_rows(cx) + under_rows(cx, width.saturating_sub(2))
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let under = figure_under(cx, area.width, 0);
		let keep = if under { 0 } else { super::meter::keep(cx) };
		let (inner, head) = card_head(cx, area, buf, focused, None, keep);
		if compact(cx) {
			let (head, inner) = reading_line(inner, head, under);
			super::meter::compact_reading(cx, buf, inner, head);
			return;
		}
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let side = beside(cx, inner.width);
		let ring = ring_rect(cx, inner, side, under_rows(cx, inner.width));
		let aspect = cx.theme.cell;
		draw::ring(ring, buf, fraction(cx), state_color(cx, accent(cx)), cx.theme.track, aspect);
		let (num, unit) = figure_parts(cx, cx.st(), cx.widget.format(), cx.widget.unit());
		let bold = state_style(cx, cx.theme.text).add_modifier(Modifier::BOLD);
		let hole = draw::ring_inner(ring, aspect);
		let whole = figure(cx).width();
		// With a cell of air on either side, or it reads as part of the ring.
		let inside = !hole.is_empty() && whole + 2 <= usize::from(hole.width);
		if inside {
			let x = hole.x + (hole.width - whole as u16) / 2;
			put_parts(
				buf,
				(x, hole.y + hole.height.saturating_sub(1) / 2),
				hole.width,
				cx,
				(&num, &unit),
				bold,
			);
		}
		let dim = cx.theme.dim_style();
		let cap = caption(cx);
		if side {
			// Beside: the figure when the hole hasn't room for it, then the caption.
			let x = ring.right() + 2;
			let room = inner.right().saturating_sub(x + 1);
			let mut y = inner.y;
			if !inside {
				put_parts(buf, (x, y), room, cx, (&num, &unit), bold);
				y += 1;
			}
			if let Some(c) = cap {
				for line in wrap(&c, room.max(1), usize::from(inner.bottom().saturating_sub(y))) {
					put(buf, x, y, &line, room, dim);
					y += 1;
				}
			}
			return;
		}
		// Under: centred, the figure first when it isn't in the ring.
		let mut y = ring.bottom();
		let w = inner.width.saturating_sub(2);
		let centre = |text_w: usize| inner.x + 1 + w.saturating_sub(text_w as u16) / 2;
		if !inside && y < inner.bottom() {
			put_parts(buf, (centre(whole.min(usize::from(w))), y), w, cx, (&num, &unit), bold);
			y += 1;
		}
		if let Some(c) = cap {
			let rows = usize::from(inner.bottom().saturating_sub(y)).min(CAPTION_ROWS);
			for line in wrap(&c, w.max(1), rows) {
				put(buf, centre(line.width()), y, &line, w, dim);
				y += 1;
			}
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
	fn a_percentage_inside_the_ring_the_caption_beside() {
		let mut kit = Kit::new(json!({"id": "g", "type": "gauge", "label": "CPU", "format": "percent", "unit": "%", "caption": true}));
		kit.state(json!({"v": 42.0, "caption": "54°C · 2.39 GHz"}));
		let g = Gauge::new(&kit.widget);
		assert_eq!(g.height(&kit.cx(), 40), 6);
		let out = kit.render(&mut Gauge, 40, 6);
		assert!(out.iter().any(|l| l.contains("42%")), "{out:#?}");
		assert!(out[1].contains("54°C · 2.39 GHz"), "{out:#?}");
		// The figure in the ring's hole: between its two sides on one row.
		let row = out.iter().find(|l| l.contains("42%")).expect("figure");
		let at = row.find("42%").expect("figure");
		assert!(
			row[..at].chars().filter(|c| ('\u{2801}'..='\u{28ff}').contains(c)).count() > 0,
			"{out:#?}"
		);
	}

	#[test]
	fn max_from_the_state_and_a_long_figure_beside() {
		let mut kit = Kit::new(json!({"id": "g", "type": "gauge", "label": "Used", "format": "bytes", "unit": "B", "caption": true}));
		kit.state(json!({"v": 536870912.0, "max": 1073741824.0, "caption": "of 1 GiB"}));
		let out = kit.render(&mut Gauge, 40, 6);
		assert!(out[1].contains("512 MiB"), "{out:#?}");
		assert!(out[2].contains("of 1 GiB"), "{out:#?}");
		// Narrow: everything under the ring, centred; as tall as it said.
		let g = Gauge::new(&kit.widget);
		let h = g.height(&kit.cx(), 19);
		let out = kit.render(&mut Gauge, 19, h);
		assert!(out[5].contains("512 MiB"), "{out:#?}");
		assert!(out[6].contains("of 1 GiB"), "{out:#?}");
	}
}
