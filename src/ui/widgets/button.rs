//! `button`: runs an action with the values it fixes (the app asks for those it leaves open), or
//! opens a dashboard. Alone, a card of one row; in a group, a row (a centred tile at span 1, as
//! the power buttons). While it runs, a spinner in its icon's place; how a command ended beside
//! its name ("Done", "Exit 1", "Timed out"), and what it printed a key away (`o`), opened at once
//! when it printed something.
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};

use super::common::{caption, card, fill, icon, put, put_center, put_right, row_form};
use super::{ActionEnd, Answer, Cmd, Cx, Outcome, View};
use crate::actions::settle::{Presses, spinner};
use crate::actions::words;
use crate::proto::{ActionResult, Widget};

/// How it ended last.
enum Ended {
	/// A command's result ("Done", "Exit 1", "Timed out"), or the service's own done.
	Ran(ActionResult),
	/// Refused, or failed: why.
	Failed(String),
}

pub struct Button {
	running: bool,
	ended: Option<Ended>,
	presses: Presses,
}

impl Button {
	pub fn new(_w: &Widget) -> Button {
		Button {
			running: false,
			ended: None,
			presses: Presses::default(),
		}
	}

	fn opens_only(cx: &Cx) -> bool {
		cx.widget.action().is_none() && cx.widget.open.is_some()
	}

	/// Why it can't be pressed now; none when it can.
	fn blocked(cx: &Cx) -> Option<String> {
		if Self::opens_only(cx) {
			return cx
				.opens()
				.is_none()
				.then(|| "This computer doesn't show that page to this client".into());
		}
		if cx.own_action().is_none() {
			Some("The computer doesn't offer this action now".into())
		} else if !cx.control_on {
			Some(words::control_off(cx.ui.control.off_reason.as_deref()).into())
		} else if !cx.st().is_none_or(|s| s.enabled()) {
			Some("Not available now".into())
		} else {
			None
		}
	}

	fn label(cx: &Cx) -> String {
		cx.widget
			.label
			.clone()
			.or_else(|| cx.own_action().map(|a| a.name.clone()))
			.unwrap_or_default()
	}

	fn press(&mut self, cx: &Cx, repeat: bool) -> Outcome {
		// A key held down runs it once; a press while it runs, never.
		if !self.presses.take(cx.now, repeat) || self.running {
			return Outcome::Consumed;
		}
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		if Self::opens_only(cx) {
			return cx.opens().map(|d| Outcome::Cmd(Cmd::Open(d.to_owned()))).unwrap_or_default();
		}
		let Some(action) = cx.widget.action() else {
			return Outcome::Ignored;
		};
		self.running = true;
		self.ended = None;
		Outcome::Cmd(Cmd::Run {
			action: action.to_owned(),
			params: cx.widget.params(),
			phrase: Some(Self::label(cx)),
		})
	}

	/// What it printed last, in its dialog.
	fn output(&self, cx: &Cx) -> Outcome {
		match &self.ended {
			Some(Ended::Ran(r)) if Self::printed(cx, r) => Outcome::Cmd(Cmd::Output {
				title: Self::label(cx),
				result: r.clone(),
			}),
			_ => Outcome::Ignored,
		}
	}

	/// Whether `r` is a command's, with an output to read.
	fn printed(cx: &Cx, r: &ActionResult) -> bool {
		let kind = cx.own_action().map(|a| a.kind.as_str()).unwrap_or("actions");
		words::prints(kind, r)
	}

	fn tile(cx: &Cx) -> bool {
		cx.in_group && cx.widget.span <= 1
	}

	/// How it ended, in a word or two, in its colour.
	fn ended_words(&self, cx: &Cx) -> Option<(String, ratatui::style::Color)> {
		match self.ended.as_ref()? {
			Ended::Ran(r) if Self::printed(cx, r) || r.is_command() => {
				let (w, good) = words::outcome(r);
				Some((w, crate::actions::outcome_color(cx.theme, good)))
			}
			Ended::Ran(_) => Some(("Done".into(), cx.theme.good)),
			Ended::Failed(why) => Some((why.clone(), cx.theme.crit)),
		}
	}
}

impl View for Button {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		// In a group, a row of its own rather than a card.
		if row_form(cx) { 1 } else { 3 }
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let inner = if row_form(cx) {
			let row = Rect::new(area.x, area.y, area.width, 1.min(area.height));
			if focused {
				fill(buf, row, Style::default().add_modifier(Modifier::REVERSED));
			}
			row
		} else {
			card(cx, area, buf, focused, Some(""))
		};
		if inner.height == 0 || inner.width == 0 {
			return;
		}
		let blocked = Self::blocked(cx);
		let enabled = blocked.is_none();
		let danger = matches!(cx.widget.action(), Some("power.poweroff" | "power.reboot"));
		let fg = if !enabled {
			cx.theme.dim
		} else if danger {
			cx.theme.crit
		} else {
			cx.theme.text
		};
		let glyph = icon(cx.widget.icon.as_deref().or(cx.own_action().and_then(|a| a.icon.as_deref())));
		let mark = if self.running {
			spinner(cx.now)
		} else if Self::opens_only(cx) {
			"›"
		} else if Self::tile(cx) {
			glyph
		} else {
			"▶"
		};
		let mut style = Style::default().fg(fg);
		if enabled {
			style = style.add_modifier(Modifier::BOLD);
		}
		if row_form(cx) && focused {
			style = style.add_modifier(Modifier::REVERSED);
		}
		let text = format!("{mark} {}", Self::label(cx));
		if Self::tile(cx) {
			put_center(buf, inner, inner.y, &text, style);
			return;
		}
		let w = inner.width.saturating_sub(2);
		let used = put(buf, inner.x + 1, inner.y, &text, w, style);
		// Beside it: how it ended, else why it can't run, else its caption; the key for what it
		// printed while it has the focus.
		let note = if self.running { None } else { self.ended_words(cx) };
		let mut right = match (note, &blocked) {
			(Some((said, color)), _) => Some((said, color)),
			(None, Some(_)) if !cx.control_on => Some(("control off".to_owned(), cx.theme.dim)),
			(None, Some(why)) if why == "Not available now" => Some(("not available now".to_owned(), cx.theme.dim)),
			_ => caption(cx).map(|c| (c, cx.theme.dim)),
		};
		if focused
			&& let (Some((said, _)), Some(Ended::Ran(r))) = (&mut right, &self.ended)
			&& Self::printed(cx, r)
			&& r.output.as_deref().is_some_and(|o| !o.trim().is_empty())
		{
			said.push_str(" · o output");
		}
		if let Some((said, color)) = right {
			let mut style = Style::default().fg(color);
			if row_form(cx) && focused {
				style = style.add_modifier(Modifier::REVERSED);
			}
			put_right(buf, inner.right() - 1, inner.y, &said, w.saturating_sub(used + 2), style);
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		match key.code {
			// Enter alone: space scrolls, and folds the group it is in.
			KeyCode::Enter => self.press(cx, key.kind == KeyEventKind::Repeat),
			KeyCode::Char('o') => self.output(cx),
			_ => Outcome::Ignored,
		}
	}

	fn click(&mut self, cx: &Cx, _x: u16, _y: u16) -> Outcome {
		self.press(cx, false)
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::Action { action, end } = answer else {
			return Outcome::Ignored;
		};
		if cx.widget.action() != Some(action.as_str()) {
			return Outcome::Ignored;
		}
		self.running = false;
		self.presses.ended(cx.now);
		self.ended = match end {
			ActionEnd::Done(r) => Some(Ended::Ran(r)),
			// Short words beside it; the status line says the rest.
			ActionEnd::Failed(why) if why.chars().count() <= 28 => Some(Ended::Failed(why)),
			ActionEnd::Failed(_) => Some(Ended::Failed("Failed".into())),
			ActionEnd::Cancelled => None,
		};
		// What a command printed, opened as it ends (the app's way: the page waits for a click).
		match &self.ended {
			Some(Ended::Ran(r)) if Self::printed(cx, r) && r.output.as_deref().is_some_and(|o| !o.trim().is_empty()) => self.output(cx),
			_ => Outcome::Consumed,
		}
	}

	fn clear(&mut self) {
		// What it said of its last run stays; a run still out is answered all the same.
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::actions::kit::Kit;
	use serde_json::json;

	#[test]
	fn runs_once_shows_how_it_ended_and_opens_what_it_printed() {
		let mut kit = Kit::new("ui.json");
		let w = kit.widget(json!({"id": "b", "type": "button", "action": "backup", "label": "Back up", "params": {"verify": true}}));
		let mut b = Button::new(&w);
		let cx = kit.cx(&w);
		match b.key(&cx, KeyEvent::from(KeyCode::Enter)) {
			Outcome::Cmd(Cmd::Run { action, params, phrase }) => {
				assert_eq!(action, "backup");
				assert_eq!(params.get("verify"), Some(&json!(true)));
				assert_eq!(phrase.as_deref(), Some("Back up"));
			}
			other => panic!("{other:?}"),
		}
		// While it runs: nothing more, whatever the keys.
		kit.now += 2_000;
		let cx = kit.cx(&w);
		assert!(matches!(b.key(&cx, KeyEvent::from(KeyCode::Enter)), Outcome::Consumed));
		let r = ActionResult::from_value(&json!({"ok": true, "exit_code": 1, "timed_out": false, "output": "oops\n"}));
		let out = b.answer(
			&cx,
			Answer::Action {
				action: "backup".into(),
				end: ActionEnd::Done(r),
			},
		);
		assert!(matches!(out, Outcome::Cmd(Cmd::Output { ref title, .. }) if title == "Back up"));
		assert!(kit.draw(&mut b, &w, 40, 3, true).contains("Exit 1 · o output"));
		assert!(matches!(
			b.key(&kit.cx(&w), KeyEvent::from(KeyCode::Char('o'))),
			Outcome::Cmd(Cmd::Output { .. })
		));
		// The key held through it runs nothing until let go.
		kit.now += 300;
		assert!(matches!(b.key(&kit.cx(&w), KeyEvent::from(KeyCode::Enter)), Outcome::Consumed));
		kit.now += 2_000;
		assert!(matches!(
			b.key(&kit.cx(&w), KeyEvent::from(KeyCode::Enter)),
			Outcome::Cmd(Cmd::Run { .. })
		));
	}

	#[test]
	fn control_off_says_why_and_is_drawn_so() {
		let mut kit = Kit::new("ui.json");
		kit.ui.control.enabled = false;
		kit.ui.control.off_reason = Some("held_off".into());
		let w = kit.widget(json!({"id": "b", "type": "button", "action": "backup", "label": "Back up"}));
		let mut b = Button::new(&w);
		match b.key(&kit.cx(&w), KeyEvent::from(KeyCode::Enter)) {
			Outcome::Cmd(Cmd::Toast(why)) => assert!(why.contains("elamond control on"), "{why}"),
			other => panic!("{other:?}"),
		}
		assert!(kit.draw(&mut b, &w, 40, 3, false).contains("control off"));
	}

	#[test]
	fn opens_a_page_and_rows_in_a_group() {
		let mut kit = Kit::new("ui-default.json");
		let w = kit.widget(json!({"id": "j", "type": "button", "label": "Journal", "open": "journal"}));
		let mut b = Button::new(&w);
		assert!(matches!(b.key(&kit.cx(&w), KeyEvent::from(KeyCode::Enter)), Outcome::Cmd(Cmd::Open(ref d)) if d == "journal"));
		// A card of one row: its `›` and name inside, nothing in its border.
		let screen = kit.draw(&mut b, &w, 24, 3, false);
		let rows: Vec<&str> = screen.lines().collect();
		assert_eq!(rows[0], format!("╭{}╮", "─".repeat(22)), "{screen}");
		assert!(rows[1].starts_with("│ › Journal"), "{screen}");
		kit.in_group = true;
		let w = kit.widget(json!({"id": "p", "type": "button", "action": "power.lock", "label": "Lock", "icon": "lock", "span": 1}));
		let mut b = Button::new(&w);
		let screen = kit.draw(&mut b, &w, 20, 1, false);
		assert!(screen.contains("⚿ Lock"), "{screen}");
		assert_eq!(b.height(&kit.cx(&w), 20), 1);
	}
}
