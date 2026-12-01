//! `select`: one of an action's choices (the power profiles), the one now marked. Alone, a card
//! with the choices side by side; in a group, a row with the one now. Enter opens a picker in
//! place, a choice a row: ↑/↓ move, Enter picks, Esc closes; a click on a choice picks it. A
//! choice that carries `confirm_text` is typed in first, as the flow asks it. The one picked
//! shows as pending until the stream says it, then the truth.
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use super::common::{LOADING, accent, caption, card, fill, fit, put, put_right, row_form};
use super::{Answer, Cmd, Cx, Outcome, View};
use crate::actions::settle::{Presses, Settle, same, settle_wait, spinner};
use crate::actions::words;
use crate::proto::{Choice, Widget};

pub struct Select {
	/// The picker is open, its cursor on this choice.
	open: Option<usize>,
	settle: Settle,
	presses: Presses,
}

/// Between two choices side by side.
const GAP: u16 = 2;

impl Select {
	pub fn new(_w: &Widget) -> Select {
		Select {
			open: None,
			settle: Settle::default(),
			presses: Presses::default(),
		}
	}

	fn choices<'a>(cx: &Cx<'a>) -> &'a [Choice] {
		cx.own_action()
			.and_then(|a| a.param(cx.widget.str("param")?))
			.map(|p| p.choices.as_slice())
			.unwrap_or(&[])
	}

	fn index(cx: &Cx, v: &Value) -> Option<usize> {
		Self::choices(cx).iter().position(|c| same(&Value::String(c.value.clone()), v))
	}

	/// The choice the stream says.
	fn now(cx: &Cx) -> Option<usize> {
		Self::index(cx, cx.st()?.v())
	}

	/// The choice shown as now, and whether it is the one asked, pending.
	fn shown(&mut self, cx: &Cx) -> (Option<usize>, bool) {
		let state = cx.st().map(|s| s.v());
		match self.settle.pending(state, cx.now, settle_wait(cx.ui.interval_ms())) {
			Some(asked) => (Self::index(cx, &asked.clone()), true),
			None => (Self::now(cx), false),
		}
	}

	fn label(cx: &Cx) -> String {
		cx.widget
			.label
			.clone()
			.or_else(|| cx.own_action().map(|a| a.name.clone()))
			.unwrap_or_default()
	}

	fn blocked(cx: &Cx) -> Option<String> {
		if Self::choices(cx).is_empty() || cx.widget.str("param").is_none() {
			Some("The computer doesn't offer these choices now".into())
		} else if !cx.control_on {
			Some(words::control_off(cx.ui.control.off_reason.as_deref()).into())
		} else if !cx.st().is_none_or(|s| s.enabled()) {
			Some("Not available now".into())
		} else {
			None
		}
	}

	/// Opens the picker on the choice now.
	fn open(&mut self, cx: &Cx) -> Outcome {
		if self.settle.running() {
			return Outcome::Consumed;
		}
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		self.open = Some(self.shown(cx).0.unwrap_or(0));
		Outcome::Consumed
	}

	/// Runs choice `i`; the one now runs nothing.
	fn pick(&mut self, cx: &Cx, i: usize, repeat: bool) -> Outcome {
		self.open = None;
		if !self.presses.take(cx.now, repeat) || self.settle.running() {
			return Outcome::Consumed;
		}
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		if self.shown(cx).0 == Some(i) {
			return Outcome::Consumed;
		}
		let (Some(action), Some(param), Some(choice)) = (cx.own_action(), cx.widget.str("param"), Self::choices(cx).get(i)) else {
			return Outcome::Consumed;
		};
		let mut params = cx.widget.params();
		let value = Value::String(choice.value.clone());
		params.insert(param.to_owned(), value.clone());
		self.settle.start(value);
		Outcome::Cmd(Cmd::Run {
			action: action.id.clone(),
			params,
			phrase: Some(format!("{}{}{}", Self::label(cx), words::SEPARATOR, choice.name())),
		})
	}

	/// The choices side by side fit in `width`.
	fn fits(cx: &Cx, width: u16) -> bool {
		let total: u16 = Self::choices(cx).iter().map(|c| c.name().width() as u16 + 2 + GAP).sum();
		total <= width + GAP
	}

	/// The rows above the picker's list: the card's border, or the group's row.
	fn list_top(cx: &Cx) -> u16 {
		if row_form(cx) { 1 } else { 1 + u16::from(cx.widget.has_caption()) }
	}
}

impl View for Select {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		let list = self.open.map(|_| Self::choices(cx).len() as u16).unwrap_or(0);
		if row_form(cx) {
			1 + list
		} else {
			3 + u16::from(cx.widget.has_caption()) + list.saturating_sub(1)
		}
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		// The picker closes as the focus goes.
		if !focused {
			self.open = None;
		}
		let enabled = Self::blocked(cx).is_none();
		let (now, pending) = self.shown(cx);
		let choices = Self::choices(cx);
		let text = Style::default().fg(if enabled { cx.theme.text } else { cx.theme.dim });
		let marked = Style::default()
			.fg(if enabled { accent(cx) } else { cx.theme.dim })
			.add_modifier(Modifier::BOLD);
		let mark = |i: usize| -> &'static str {
			if now == Some(i) {
				if pending { spinner(cx.now) } else { "●" }
			} else {
				"○"
			}
		};
		let inner = if row_form(cx) {
			let row = Rect::new(area.x, area.y, area.width, 1.min(area.height));
			if focused && self.open.is_none() {
				fill(buf, row, Style::default().add_modifier(Modifier::REVERSED));
			}
			let reverse = |s: Style| {
				if focused && self.open.is_none() {
					s.add_modifier(Modifier::REVERSED)
				} else {
					s
				}
			};
			let w = row.width.saturating_sub(2);
			let current = match (now.and_then(|i| Some((i, choices.get(i)?))), cx.st()) {
				(Some((i, c)), _) => format!("{} {} ▾", mark(i), words::clean(c.name())),
				(None, None) => LOADING.to_owned(),
				(None, Some(s)) => format!(
					"? {} ▾",
					s.text().map(words::clean).unwrap_or_else(|| words::clean(&s.v().to_string()))
				),
			};
			let cw = put_right(buf, row.right().saturating_sub(1), row.y, &current, w / 2, reverse(marked));
			let used = put(buf, row.x + 1, row.y, &Self::label(cx), w.saturating_sub(cw + 1), reverse(text));
			let note = if !cx.control_on {
				Some("control off".to_owned())
			} else {
				caption(cx)
			};
			if let Some(c) = note {
				put(
					buf,
					row.x + 2 + used,
					row.y,
					&c,
					w.saturating_sub(cw + used + 2),
					reverse(Style::default().fg(cx.theme.dim)),
				);
			}
			Rect::new(area.x, area.y + 1, area.width, area.height.saturating_sub(1))
		} else {
			let inner = card(cx, area, buf, focused, Some(&Self::label(cx)));
			if inner.height == 0 {
				return;
			}
			let mut y = inner.y;
			if let Some(c) = caption(cx) {
				put(
					buf,
					inner.x + 1,
					y,
					&c,
					inner.width.saturating_sub(2),
					Style::default().fg(cx.theme.dim),
				);
				y += 1;
			}
			if self.open.is_none() && y < inner.bottom() {
				let right = inner.right().saturating_sub(1);
				if cx.st().is_none() {
					put(buf, inner.x + 1, y, LOADING, 1, text);
				} else if Self::fits(cx, inner.width.saturating_sub(2)) {
					let mut x = inner.x + 1;
					for (i, c) in choices.iter().enumerate() {
						let style = if now == Some(i) { marked } else { text };
						x += put(
							buf,
							x,
							y,
							&format!("{} {}", mark(i), words::clean(c.name())),
							right.saturating_sub(x),
							style,
						) + GAP;
						if x >= right {
							break;
						}
					}
				} else {
					// Too many to show side by side: the one now, and how to choose.
					let current = match now.and_then(|i| Some((i, choices.get(i)?))) {
						Some((i, c)) => format!("{} {}", mark(i), words::clean(c.name())),
						None => "? none of its choices".into(),
					};
					let used = put(buf, inner.x + 1, y, &current, right.saturating_sub(inner.x + 1), marked);
					put(
						buf,
						inner.x + 3 + used,
						y,
						&format!("▾ {} choices", choices.len()),
						right.saturating_sub(inner.x + 3 + used),
						Style::default().fg(cx.theme.dim),
					);
				}
			}
			// In the bottom border: why it can't be used, or its key.
			let note = if !cx.control_on {
				Some((" control off ", cx.theme.dim))
			} else if focused && self.open.is_none() && enabled {
				Some((" ⏎ choose ", cx.theme.focus))
			} else {
				None
			};
			if let Some((note, color)) = note
				&& inner.width > 14
			{
				put_right(
					buf,
					area.right().saturating_sub(2),
					area.bottom().saturating_sub(1),
					note,
					inner.width / 2,
					Style::default().fg(color),
				);
			}
			Rect::new(inner.x, y, inner.width, inner.bottom().saturating_sub(y))
		};
		// The picker: a choice a row, the cursor reversed.
		if let Some(cursor) = self.open {
			for (i, c) in choices.iter().enumerate() {
				let y = inner.y + i as u16;
				if y >= inner.bottom() {
					break;
				}
				let here = i == cursor;
				let style = if here {
					text.add_modifier(Modifier::REVERSED | Modifier::BOLD)
				} else if now == Some(i) {
					marked
				} else {
					text
				};
				let line = format!("{} {} {}", if here { "›" } else { " " }, mark(i), words::clean(c.name()));
				put(
					buf,
					inner.x + 1,
					y,
					&fit(&line, inner.width.saturating_sub(2)),
					inner.width.saturating_sub(2),
					style,
				);
			}
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let n = Self::choices(cx).len();
		let repeat = key.kind == KeyEventKind::Repeat;
		match (self.open, key.code) {
			(None, KeyCode::Enter) => self.open(cx),
			(Some(i), KeyCode::Up | KeyCode::Char('k')) => {
				self.open = Some(i.saturating_sub(1));
				Outcome::Consumed
			}
			(Some(i), KeyCode::Down | KeyCode::Char('j')) => {
				self.open = Some((i + 1).min(n.saturating_sub(1)));
				Outcome::Consumed
			}
			(Some(_), KeyCode::Home) => {
				self.open = Some(0);
				Outcome::Consumed
			}
			(Some(_), KeyCode::End) => {
				self.open = Some(n.saturating_sub(1));
				Outcome::Consumed
			}
			(Some(i), KeyCode::Enter) => self.pick(cx, i, repeat),
			(Some(_), KeyCode::Esc | KeyCode::Backspace) => {
				self.open = None;
				Outcome::Consumed
			}
			// Anything else closes it and goes on to the app (Tab moves on).
			(Some(_), _) => {
				self.open = None;
				Outcome::Ignored
			}
			_ => Outcome::Ignored,
		}
	}

	fn click(&mut self, cx: &Cx, x: u16, y: u16) -> Outcome {
		if self.open.is_some() {
			let top = Self::list_top(cx);
			return match y.checked_sub(top).map(usize::from) {
				Some(i) if i < Self::choices(cx).len() => self.pick(cx, i, false),
				_ => {
					self.open = None;
					Outcome::Consumed
				}
			};
		}
		if row_form(cx) || cx.st().is_none() {
			return self.open(cx);
		}
		// A choice side by side: the one under the click, as laid out in `render`.
		let mut at = 2u16;
		for (i, c) in Self::choices(cx).iter().enumerate() {
			let w = 2 + c.name().width() as u16;
			if x >= at && x < at + w {
				return self.pick(cx, i, false);
			}
			at += w + GAP;
		}
		self.open(cx)
	}

	fn cursor(&self, cx: &Cx) -> Option<u16> {
		self.open.map(|i| Self::list_top(cx) + i as u16)
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::Action { action, end } = answer else {
			return Outcome::Ignored;
		};
		if cx.widget.action() != Some(action.as_str()) {
			return Outcome::Ignored;
		}
		self.settle.end(&end, cx.now);
		self.presses.ended(cx.now);
		Outcome::Consumed
	}

	fn clear(&mut self) {
		self.settle.clear();
		self.open = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::actions::kit::Kit;
	use crate::proto::ActionResult;
	use crate::ui::widgets::ActionEnd;
	use serde_json::json;

	fn press(s: &mut Select, kit: &Kit, w: &Widget, code: KeyCode) -> Outcome {
		s.key(&kit.cx(w), KeyEvent::from(code))
	}

	#[test]
	fn a_picker_opens_in_place_and_runs_the_one_picked() {
		let mut kit = Kit::new("ui-default.json");
		kit.ui.control.enabled = true;
		let w = kit
			.widget(json!({"id": "p", "type": "select", "label": "Power profile", "action": "profile.set", "param": "profile", "span": 4}));
		let mut s = Select::new(&w);
		kit.state(&w, json!({"v": "balanced", "enabled": true}));
		let screen = kit.draw(&mut s, &w, 70, 3, true);
		assert!(screen.contains("○ Power saver  ● Balanced  ○ Performance"), "{screen}");
		assert_eq!(s.height(&kit.cx(&w), 70), 3);
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Enter), Outcome::Consumed));
		assert_eq!(s.height(&kit.cx(&w), 70), 5);
		assert_eq!(s.cursor(&kit.cx(&w)), Some(2));
		let screen = kit.draw(&mut s, &w, 70, 5, true);
		assert!(screen.contains("› ● Balanced") && screen.contains("  ○ Performance"), "{screen}");
		// The one now picked again runs nothing.
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Enter), Outcome::Consumed));
		kit.now += 1_000;
		press(&mut s, &kit, &w, KeyCode::Enter);
		press(&mut s, &kit, &w, KeyCode::Down);
		press(&mut s, &kit, &w, KeyCode::Down);
		match press(&mut s, &kit, &w, KeyCode::Enter) {
			Outcome::Cmd(Cmd::Run { action, params, phrase }) => {
				assert_eq!(action, "profile.set");
				assert_eq!(params.get("profile"), Some(&json!("performance")));
				assert_eq!(phrase.as_deref(), Some("Power profile: Performance"));
			}
			other => panic!("{other:?}"),
		}
		// Pending: the one picked is marked, with a spinner, until the stream says it.
		let screen = kit.draw(&mut s, &w, 70, 3, true);
		assert!(screen.contains("○ Balanced") && !screen.contains("● Performance"), "{screen}");
		s.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "profile.set".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		kit.state(&w, json!({"v": "performance", "enabled": true}));
		assert!(kit.draw(&mut s, &w, 70, 3, true).contains("● Performance"));
		// Esc closes it; so does the focus going.
		kit.now += 1_000;
		press(&mut s, &kit, &w, KeyCode::Enter);
		press(&mut s, &kit, &w, KeyCode::Esc);
		assert_eq!(s.height(&kit.cx(&w), 70), 3);
		press(&mut s, &kit, &w, KeyCode::Enter);
		kit.draw(&mut s, &w, 70, 5, false);
		assert_eq!(s.height(&kit.cx(&w), 70), 3);
	}

	#[test]
	fn a_row_in_a_group_and_many_choices() {
		let mut kit = Kit::new("0.7/ui-ups.json");
		kit.in_group = true;
		let w = kit.widget(json!({"id": "c", "type": "select", "label": "Station", "action": "nut.command.eco", "param": "cmd"}));
		let mut s = Select::new(&w);
		kit.state(&w, json!({"v": "beeper.enable"}));
		let screen = kit.draw(&mut s, &w, 60, 1, false);
		assert!(screen.contains("Station") && screen.contains("● Turn the beeper on ▾"), "{screen}");
		press(&mut s, &kit, &w, KeyCode::Enter);
		assert_eq!(s.height(&kit.cx(&w), 60), 7);
		kit.now += 1_000;
		for _ in 0..3 {
			press(&mut s, &kit, &w, KeyCode::Down);
		}
		match press(&mut s, &kit, &w, KeyCode::Enter) {
			// The choice to type in: the flow asks for its text.
			Outcome::Cmd(Cmd::Run { params, .. }) => assert_eq!(params.get("cmd"), Some(&json!("outlet.1.load.off"))),
			other => panic!("{other:?}"),
		}
		// Too many for a card side by side: the one now, and how many.
		kit.in_group = false;
		let mut s = Select::new(&w);
		assert!(kit.draw(&mut s, &w, 40, 3, false).contains("▾ 6 choices"));
	}
}
