//! `status`: a state as a coloured word, a dot before it in its level's colour; where there are
//! no colours, the dot's shape tells the level (● normal, ▲ warning, ■ critical).
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};

use super::common::{caption, card_head, compact, figure, figure_under, head_rest, put, reading_line, wrap};
use super::value::{figure_parts, put_parts, state_style};
use super::{Cmd, Cx, Outcome, View};
use crate::proto::Widget;
use crate::theme::{Depth, Level};
use unicode_width::UnicodeWidthStr;

pub struct Status;

impl Status {
	pub fn new(_w: &Widget) -> Status {
		Status
	}
}

/// The dot before the word: its shape by the level where colours can't tell it.
fn dot(cx: &Cx) -> &'static str {
	let level = Level::parse(cx.st().and_then(|s| s.level()));
	match (cx.theme.depth, level) {
		(Depth::None, Level::Warning) => "▲",
		(Depth::None, Level::Critical) => "■",
		_ => "●",
	}
}

impl View for Status {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		// Compact, one line: its label and its word; the caption on a row under it.
		if compact(cx) {
			return 1 + u16::from(figure_under(cx, width, 2)) + u16::from(cx.widget.has_caption());
		}
		// A caption that holds values may be long: it wraps to two rows on a narrow tile.
		let cap = match caption(cx) {
			Some(c) => wrap(&c, width.saturating_sub(4), 2).len() as u16,
			None => u16::from(cx.widget.has_caption()),
		};
		2 + 1 + cap
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let under = figure_under(cx, area.width, 2);
		let keep = if under { 0 } else { 3 + figure(cx).width() as u16 };
		let (inner, head) = card_head(cx, area, buf, focused, None, keep);
		if compact(cx) {
			let (head, inner) = reading_line(inner, head, under);
			let used = self.word(cx, buf, head.x, head.y, head.width);
			head_rest(buf, head, used);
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
		self.word(cx, buf, x, inner.y, w);
		if let Some(c) = caption(cx) {
			let rows = usize::from(inner.height.saturating_sub(1));
			for (i, line) in wrap(&c, w.max(1), rows).iter().enumerate() {
				put(buf, x, inner.y + 1 + i as u16, line, w, cx.theme.dim_style());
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

impl Status {
	/// The dot and the word at (`x`, `y`), at most `w` cells; the cells they took.
	fn word(&self, cx: &Cx, buf: &mut Buffer, x: u16, y: u16, w: u16) -> u16 {
		let has_level = cx.st().and_then(|s| s.level()).is_some();
		let dot_style = if has_level {
			state_style(cx, cx.theme.good).remove_modifier(Modifier::UNDERLINED | Modifier::REVERSED)
		} else {
			cx.theme.dim_style()
		};
		let used = if cx.st().is_some() {
			put(buf, x, y, &format!("{} ", dot(cx)), w, dot_style)
		} else {
			0
		};
		let (num, unit) = figure_parts(cx, cx.st(), cx.widget.format(), cx.widget.unit());
		let word = state_style(cx, cx.theme.text).add_modifier(Modifier::BOLD);
		used + put_parts(buf, (x + used, y), w.saturating_sub(used), cx, (&num, &unit), word)
	}
}

#[cfg(test)]
mod tests {
	use super::super::graph::kit::Kit;
	use super::*;
	use serde_json::json;

	#[test]
	fn a_word_with_its_level_told_by_shape_without_colours() {
		let mut kit = Kit::new(json!({"id": "s", "type": "status", "label": "UPS", "caption": true}));
		kit.state(json!({"v": "OB", "text": "On battery", "level": "warning", "caption": "12 min · Discharging"}));
		let out = kit.render(&mut Status, 26, 4);
		assert_eq!(out[1], "│ ▲ On battery           │");
		assert_eq!(out[2], "│ 12 min · Discharging   │");
		kit.state(json!({"v": "LB", "text": "Low battery", "level": "critical"}));
		assert_eq!(kit.render(&mut Status, 26, 4)[1], "│ ■ Low battery          │");
		// Before any state: loading, no dot.
		kit.value = None;
		assert_eq!(kit.render(&mut Status, 26, 4)[1], "│ …                      │");
	}
}
