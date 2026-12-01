//! `text`: words, wrapped, line breaks kept; at level warning or critical, a notice: a card
//! bordered in that colour (the focus aside), titled with its label or "Notice", a mark before.
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};

use super::common::{Frame, card, icon_at, put, wrap};
use super::value::level_style;
use super::{Cx, View};
use crate::proto::Widget;
use crate::theme::Depth;

pub struct Text;

impl Text {
	pub fn new(_w: &Widget) -> Text {
		Text
	}
}

/// Lines a text wraps to at most.
const MOST_LINES: usize = 20;

/// What it says and at which level: the state's (when it holds values), else its own.
fn said<'a>(cx: &Cx<'a>) -> (Option<&'a str>, &'a str) {
	let s = cx.st();
	let text = s.and_then(|s| s.text()).or(cx.widget.str("text")).filter(|t| !t.is_empty());
	let level = s.and_then(|s| s.level()).or(cx.widget.str("level")).unwrap_or("normal");
	(text, level)
}

fn loud(level: &str) -> bool {
	level == "warning" || level == "critical"
}

impl View for Text {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let f = Frame::of(cx);
		match said(cx) {
			(None, _) => 0,
			(Some(t), level) if loud(level) => f.rows() + wrap(t, width.saturating_sub(f.cols()), MOST_LINES).len() as u16,
			(Some(t), _) => wrap(t, width.saturating_sub(f.cols()), MOST_LINES).len() as u16,
		}
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let (Some(text), level) = said(cx) else { return };
		if !loud(level) {
			// Plain words, where a card's would be: in line with the cards around.
			let f = Frame::of(cx);
			let w = area.width.saturating_sub(f.cols());
			for (i, line) in wrap(text, w, usize::from(area.height)).iter().enumerate() {
				put(buf, area.x + f.side, area.y + i as u16, line, w, cx.theme.dim_style());
			}
			return;
		}
		let color = if level == "critical" { cx.theme.crit } else { cx.theme.warn };
		let title = cx.widget.label.as_deref().unwrap_or("Notice");
		let inner = card(cx, area, buf, focused, Some(title));
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let style = level_style(cx, Some(level), 0.0, color);
		if !focused && cx.theme.depth != Depth::None {
			// The border in the level's colour.
			for y in area.top()..area.bottom() {
				for x in area.left()..area.right() {
					let border = y == area.top() || y == area.bottom() - 1 || x == area.left() || x == area.right() - 1;
					if border
						&& let Some(c) = buf.cell_mut((x, y))
						&& "╭╮╰╯─│".contains(c.symbol())
					{
						c.set_fg(color);
					}
				}
			}
		}
		// The mark where a card has its icon.
		if area.width > 4 {
			let mark = if level == "critical" { "✖" } else { "⚠" };
			let (mx, my) = icon_at(cx, area);
			put(buf, mx, my, mark, 1, Style::new().fg(color).add_modifier(Modifier::BOLD));
		}
		let w = inner.width - 2;
		for (i, line) in wrap(text, w, usize::from(inner.height)).iter().enumerate() {
			put(buf, inner.x + 1, inner.y + i as u16, line, w, style);
		}
	}

	fn focusable(&self, _cx: &Cx) -> bool {
		false
	}
}

#[cfg(test)]
mod tests {
	use super::super::graph::kit::Kit;
	use super::*;
	use serde_json::json;

	#[test]
	fn plain_words_wrap_and_a_notice_has_its_card() {
		let kit = Kit::new(json!({"id": "t", "type": "text", "text": "One two three four.\nFive.", "level": "normal"}));
		assert_eq!(Text.height(&kit.cx(), 16), 3);
		assert_eq!(
			kit.render(&mut Text, 16, 3),
			["  One two      ", "  three four.  ", "  Five.        "].map(|s| format!("{s} "))
		);
		let mut kit = Kit::new(json!({"id": "t", "type": "text", "text": "{x}", "label": "Heads up"}));
		kit.state(json!({"text": "Low battery", "level": "critical"}));
		assert_eq!(Text.height(&kit.cx(), 20), 3);
		assert_eq!(
			kit.render(&mut Text, 20, 3),
			["╭ ✖ Heads up ──────╮", "│ Low battery      │", "╰──────────────────╯"]
		);
		// Nothing to say: not there at all.
		let kit = Kit::new(json!({"id": "t", "type": "text"}));
		assert_eq!(Text.height(&kit.cx(), 20), 0);
	}
}
