//! `group`: a card around widgets. Its children are laid out by the app inside `inner`, on a grid
//! of as many columns as the group spans, right under its title (its caption between), so this
//! file draws only the frame, its caption and its fold. One with `collapsed` folds (space or
//! Enter, or a click on its title): as it started until folded or opened here, then as left, kept
//! across runs. Folded, it is one line naming what is in it.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use super::common::{caption, card_head, compact, head_rest, put, put_right};
use super::{Cmd, Cx, Outcome, View};
use crate::proto::Widget;

pub struct Group {
	/// Folded or not, once changed here; until then the kept choice or how it starts.
	folded: Option<bool>,
}

impl Group {
	pub fn new(_w: &Widget) -> Group {
		Group { folded: None }
	}

	fn foldable(cx: &Cx) -> bool {
		cx.widget.collapsed().is_some()
	}

	fn is_folded(&self, cx: &Cx) -> bool {
		Self::foldable(cx)
			&& self
				.folded
				.or_else(|| cx.choice("folded").and_then(Value::as_bool))
				.or(cx.widget.collapsed())
				.unwrap_or(false)
	}

	fn caption_rows(cx: &Cx) -> u16 {
		u16::from(cx.widget.has_caption())
	}
}

/// What a folded group holds, by its widgets' labels: `Lock · Sleep · Restart`.
fn contents(w: &Widget) -> String {
	let names: Vec<&str> = w.widgets.iter().filter_map(|c| c.label.as_deref()).collect();
	if names.is_empty() {
		match w.widgets.len() {
			1 => "1 widget".into(),
			n => format!("{n} widgets"),
		}
	} else {
		names.join(" · ")
	}
}

impl View for Group {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		// Compact, folded, a line: its label and what it holds.
		match (compact(cx), self.is_folded(cx)) {
			(true, true) => 1,
			(true, false) => 1 + Self::caption_rows(cx),
			(false, true) => 3,
			(false, false) => 2 + Self::caption_rows(cx),
		}
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let label = cx.widget.label.clone().unwrap_or_default();
		let title = if Self::foldable(cx) {
			format!("{} {label}", if self.is_folded(cx) { "▸" } else { "▾" })
		} else {
			label
		};
		let (inner, head) = card_head(cx, area, buf, focused, Some(&title), 0);
		let dim = cx.theme.dim_style();
		if compact(cx) {
			// A heavier rule than its widgets' titles', for the group they are in.
			for x in head.left()..head.right() {
				if buf[(x, head.y)].symbol() == "─" {
					buf[(x, head.y)].set_symbol("━");
				}
			}
			if self.is_folded(cx) {
				let what = contents(cx.widget);
				let w = put(buf, head.x, head.y, &what, head.width, dim);
				head_rest(buf, head, w);
				if focused && head.width > w + 2 + 11 {
					put_right(buf, head.right(), head.y, " space opens", head.width - w - 2, dim);
				}
			} else if let Some(c) = caption(cx)
				&& inner.height > 0
				&& inner.width > 2
			{
				put(buf, inner.x + 1, inner.y, &c, inner.width - 2, dim);
			}
			return;
		}
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let (x, w) = (inner.x + 1, inner.width - 2);
		if self.is_folded(cx) {
			// The key that opens it, while it has the focus and there's room for both.
			let hint = "space opens";
			let what = contents(cx.widget);
			let hint_w = if focused && what.width() as u16 + hint.width() as u16 + 3 <= w {
				put_right(buf, x + w, inner.y, hint, w, dim)
			} else {
				0
			};
			put(buf, x, inner.y, &what, w.saturating_sub(hint_w + u16::from(hint_w > 0) * 2), dim);
		} else if let Some(c) = caption(cx) {
			put(buf, x, inner.y, &c, w, dim);
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		if !Self::foldable(cx) || !matches!(key.code, KeyCode::Char(' ') | KeyCode::Enter) {
			return Outcome::Ignored;
		}
		let folded = !self.is_folded(cx);
		self.folded = Some(folded);
		Outcome::Cmd(Cmd::Remember("folded".into(), Value::Bool(folded)))
	}

	fn click(&mut self, cx: &Cx, _x: u16, y: u16) -> Outcome {
		if y == 0 || self.is_folded(cx) {
			self.key(cx, KeyEvent::from(KeyCode::Enter))
		} else {
			Outcome::Ignored
		}
	}

	fn focusable(&self, cx: &Cx) -> bool {
		Self::foldable(cx)
	}

	fn inner(&self, cx: &Cx, area: Rect) -> Option<Rect> {
		if self.is_folded(cx) || area.width < 2 {
			return None;
		}
		let top = 1 + Self::caption_rows(cx);
		// Compact, its widgets under its title, a cell in: no box around them.
		if compact(cx) {
			return Some(Rect::new(area.x + 1, area.y + top, area.width - 1, area.height.saturating_sub(top)));
		}
		Some(Rect::new(
			area.x + 1,
			area.y + top,
			area.width - 2,
			area.height.saturating_sub(top + 1),
		))
	}
}

#[cfg(test)]
mod tests {
	use super::super::graph::kit::Kit;
	use super::*;
	use serde_json::json;

	#[test]
	fn folds_and_says_what_it_holds() {
		let kit = Kit::new(json!({"id": "g", "type": "group", "label": "Power", "collapsed": true, "widgets": [
			{"id": "a", "type": "button", "label": "Lock"}, {"id": "b", "type": "button", "label": "Sleep"}
		]}));
		let mut g = Group::new(&kit.widget);
		assert_eq!(g.height(&kit.cx(), 30), 3);
		assert!(g.inner(&kit.cx(), Rect::new(0, 0, 30, 3)).is_none());
		let out = kit.render(&mut g, 30, 3);
		assert_eq!(out[0], "╭ ◇ ▸ Power ─────────────────╮");
		assert_eq!(out[1], "│ Lock · Sleep               │");
		// Space opens it and keeps that.
		let Outcome::Cmd(Cmd::Remember(name, v)) = g.key(&kit.cx(), KeyEvent::from(KeyCode::Char(' '))) else {
			panic!("remembers")
		};
		assert_eq!((name.as_str(), v), ("folded", Value::Bool(false)));
		assert_eq!(g.height(&kit.cx(), 30), 2);
		assert_eq!(g.inner(&kit.cx(), Rect::new(0, 0, 30, 10)), Some(Rect::new(1, 1, 28, 8)));
	}
}
