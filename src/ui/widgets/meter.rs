//! `meter`: the figure, and a bar under it filled from `min` to `max` (the state's, where it
//! changes), in the level's colour over a dim track; the caption under it.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{buffer::Buffer, layout::Rect};

use super::common::{accent, caption, card, fraction, put, state_color};
use super::value::put_figure;
use super::{Cmd, Cx, Outcome, View};
use crate::draw;
use crate::proto::Widget;

pub struct Meter;

impl Meter {
	pub fn new(_w: &Widget) -> Meter {
		Meter
	}
}

impl View for Meter {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		2 + 2 + u16::from(cx.widget.has_caption())
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let inner = card(cx, area, buf, focused, None);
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
}
