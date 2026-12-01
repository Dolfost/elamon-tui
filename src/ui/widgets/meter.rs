//! `meter`: the figure, and a bar under it filled from `min` to `max` (the state's, where it
//! changes), in the level's colour over a dim track; the caption under it. Compact, one line: its
//! label, its figure and its bar; the caption under it.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{buffer::Buffer, layout::Rect};

use super::common::{accent, caption, card_head, compact, figure, figure_under, fraction, head_rest, put, reading_line, state_color};
use super::value::put_figure;
use super::{Cmd, Cx, Outcome, View};
use crate::draw;
use crate::proto::Widget;
use unicode_width::UnicodeWidthStr;

pub struct Meter;

impl Meter {
	pub fn new(_w: &Widget) -> Meter {
		Meter
	}
}

/// The least a bar is wide on a compact title line: narrower, the figure alone.
pub(super) const HEAD_BAR_LEAST: u16 = 4;

/// Compact, the cells a reading keeps on its title line after its label: its figure and a bar.
pub(super) fn keep(cx: &Cx) -> u16 {
	figure(cx).width() as u16 + 1 + HEAD_BAR_LEAST
}

/// Compact, a reading's figure and its bar on its title line (`head`), the caption on the row
/// under it (`inner`'s first): for a meter and a gauge.
pub(super) fn compact_reading(cx: &Cx, buf: &mut Buffer, inner: Rect, head: Rect) {
	let used = put_figure(buf, head.x, head.y, head.width, cx, cx.theme.text);
	let rest = head_rest(buf, head, used);
	if rest.width >= HEAD_BAR_LEAST {
		let color = state_color(cx, accent(cx));
		draw::meter(rest, buf, fraction(cx), color, cx.theme.track);
	}
	if let Some(c) = caption(cx)
		&& inner.height > 0
		&& inner.width > 2
	{
		put(buf, inner.x + 1, inner.y, &c, inner.width - 2, cx.theme.dim_style());
	}
}

impl View for Meter {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let cap = u16::from(cx.widget.has_caption());
		if compact(cx) {
			return 1 + u16::from(figure_under(cx, width, 0)) + cap;
		}
		2 + 2 + cap
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let under = figure_under(cx, area.width, 0);
		let (inner, head) = card_head(cx, area, buf, focused, None, if under { 0 } else { keep(cx) });
		if compact(cx) {
			let (head, inner) = reading_line(inner, head, under);
			compact_reading(cx, buf, inner, head);
			return;
		}
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		put_figure(buf, x, inner.y, w, cx, cx.theme.text);
		if inner.height > 1 {
			let color = state_color(cx, accent(cx));
			draw::meter(Rect::new(x, inner.y + 1, w, 1), buf, fraction(cx), color, cx.theme.track);
		}
		if let Some(c) = caption(cx)
			&& inner.height > 2
		{
			put(buf, x, inner.y + 2, &c, w, cx.theme.dim_style());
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
	use crate::arrange::Density;
	use serde_json::json;

	#[test]
	fn the_bar_from_min_to_max() {
		let mut kit =
			Kit::new(json!({"id": "m", "type": "meter", "label": "Battery", "format": "percent", "min": 0, "max": 100, "caption": true}));
		kit.state(json!({"v": 50.0, "caption": "Charging"}));
		let out = kit.render(&mut Meter, 16, 5);
		assert_eq!(
			out,
			[
				"╭ ◇ Battery ───╮",
				"│ 50%          │",
				"│ ██████······ │",
				"│ Charging     │",
				"╰──────────────╯"
			]
		);
		// A `min` above nothing: 30 of 20–40 is half.
		let mut kit = Kit::new(json!({"id": "m", "type": "meter", "label": "T", "min": 20, "max": 40}));
		kit.state(json!({"v": 30.0}));
		assert_eq!(kit.render(&mut Meter, 14, 4)[2], "│ █████····· │");
	}

	#[test]
	fn compact_one_line_and_the_caption_under_it() {
		let mut kit =
			Kit::new(json!({"id": "m", "type": "meter", "label": "Battery", "format": "percent", "min": 0, "max": 100, "caption": true}));
		kit.density = Density::Compact;
		kit.state(json!({"v": 50.0, "caption": "Charging"}));
		assert_eq!(Meter.height(&kit.cx(), 24), 2);
		assert_eq!(
			kit.render(&mut Meter, 24, 2),
			[" ◇ Battery 50% ████···· ", " Charging               "]
		);
	}
}
