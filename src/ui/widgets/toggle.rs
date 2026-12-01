//! `toggle`: a switch, the action's `param` set to its `on` or `off` value; on while the state's
//! value is its `on` (read through its `map` by the service), off while it is its `off`, unknown
//! otherwise (said as the state says it). Enter or a click turns it to the other side; what was
//! asked shows as pending until the stream says it (or a while after the answer), then the
//! truth. A choice that carries `confirm_text` (a station's outlet, the last monitor) is typed in
//! first, as the flow asks it.
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Modifier, Style},
};
use serde_json::Value;

use super::common::{LOADING, accent, caption, card, fill, put, put_right, row_form};
use super::{Answer, Cmd, Cx, Outcome, View};
use crate::actions::settle::{Presses, Settle, same, settle_wait, spinner};
use crate::actions::words;
use crate::proto::Widget;

pub struct Toggle {
	settle: Settle,
	presses: Presses,
}

/// Which side it is on, as shown.
#[derive(Debug, PartialEq)]
enum Side {
	/// No state yet (or offline).
	Loading,
	On,
	Off,
	/// A value that is neither: the state's words for it.
	Unknown(String),
}

impl Toggle {
	pub fn new(_w: &Widget) -> Toggle {
		Toggle {
			settle: Settle::default(),
			presses: Presses::default(),
		}
	}

	fn on(cx: &Cx) -> Value {
		cx.widget.get("on").cloned().unwrap_or(Value::Bool(true))
	}

	fn off(cx: &Cx) -> Value {
		cx.widget.get("off").cloned().unwrap_or(Value::Bool(false))
	}

	fn side_of(cx: &Cx, v: &Value) -> Side {
		if same(v, &Self::on(cx)) {
			Side::On
		} else if same(v, &Self::off(cx)) {
			Side::Off
		} else {
			let words = cx.st().and_then(|s| s.text().map(words::clean)).unwrap_or_else(|| match v {
				Value::Null => "unknown".into(),
				Value::String(s) => words::clean(s),
				v => v.to_string(),
			});
			Side::Unknown(words)
		}
	}

	/// The side the stream says; none while it says nothing.
	fn truth(cx: &Cx) -> Side {
		match cx.st() {
			None => Side::Loading,
			Some(s) => Self::side_of(cx, s.v()),
		}
	}

	/// The side shown, and whether it is the asked one, pending.
	fn shown(&mut self, cx: &Cx) -> (Side, bool) {
		let state = cx.st().map(|s| s.v());
		match self.settle.pending(state, cx.now, settle_wait(cx.ui.interval_ms())) {
			Some(asked) => (Self::side_of(cx, &asked.clone()), true),
			None => (Self::truth(cx), false),
		}
	}

	/// A side's words: the choice's label where the parameter is a choice ("On", "Off").
	fn words(cx: &Cx, side: &Side) -> String {
		let value = match side {
			Side::On => Self::on(cx),
			Side::Off => Self::off(cx),
			Side::Unknown(w) => return w.clone(),
			Side::Loading => return LOADING.into(),
		};
		let param = cx.own_action().and_then(|a| a.param(cx.widget.str("param")?));
		param
			.filter(|p| p.kind == "choice")
			.and_then(|p| words::value(p, &value))
			.map(|w| words::clean(&w))
			.unwrap_or_else(|| if *side == Side::On { "On".into() } else { "Off".into() })
	}

	fn blocked(cx: &Cx) -> Option<String> {
		if cx.own_action().is_none() || cx.widget.str("param").is_none() {
			Some("The computer doesn't offer this switch now".into())
		} else if !cx.control_on {
			Some(words::control_off(cx.ui.control.off_reason.as_deref()).into())
		} else if cx.st().is_none() {
			Some("Not read yet".into())
		} else if !cx.st().is_none_or(|s| s.enabled()) {
			Some("Not available now".into())
		} else {
			None
		}
	}

	fn press(&mut self, cx: &Cx, repeat: bool) -> Outcome {
		// A key held down turns it once, never back and forth.
		if !self.presses.take(cx.now, repeat) || self.settle.running() {
			return Outcome::Consumed;
		}
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		let (Some(action), Some(param)) = (cx.own_action(), cx.widget.str("param")) else {
			return Outcome::Ignored;
		};
		// From what it shows: the asked side while it settles. Unknown turns it on, as the page.
		let value = if self.shown(cx).0 == Side::On {
			Self::off(cx)
		} else {
			Self::on(cx)
		};
		let label = cx.widget.label.clone().unwrap_or_else(|| action.name.clone());
		let phrase = words::toggle_phrase(&label, action.param(param), &value);
		let mut params = cx.widget.params();
		params.insert(param.to_owned(), value.clone());
		self.settle.start(value);
		Outcome::Cmd(Cmd::Run {
			action: action.id.clone(),
			params,
			phrase: Some(phrase),
		})
	}
}

impl View for Toggle {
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
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let enabled = Self::blocked(cx).is_none();
		let (side, pending) = self.shown(cx);
		let words = Self::words(cx, &side);
		let (mark, color): (&str, Color) = match (&side, pending) {
			(_, true) => (spinner(cx.now), accent(cx)),
			(Side::On, _) => ("●", if enabled { accent(cx) } else { cx.theme.dim }),
			(Side::Off, _) => ("○", cx.theme.dim),
			(Side::Unknown(_), _) => ("?", cx.theme.warn),
			(Side::Loading, _) => ("", cx.theme.dim),
		};
		let mut sw_style = Style::default().fg(color);
		if side == Side::On && !pending {
			sw_style = sw_style.add_modifier(Modifier::BOLD);
		}
		if pending {
			sw_style = sw_style.add_modifier(Modifier::ITALIC);
		}
		let reverse = row_form(cx) && focused;
		if reverse {
			sw_style = sw_style.add_modifier(Modifier::REVERSED);
		}
		let switch = if mark.is_empty() { words } else { format!("{mark} {words}") };
		let w = inner.width.saturating_sub(2);
		let sw = put_right(buf, inner.right() - 1, inner.y, &switch, w / 2, sw_style);
		let label = cx
			.widget
			.label
			.clone()
			.or_else(|| cx.own_action().map(|a| a.name.clone()))
			.unwrap_or_default();
		let mut style = Style::default().fg(if enabled { cx.theme.text } else { cx.theme.dim });
		if reverse {
			style = style.add_modifier(Modifier::REVERSED);
		}
		let room = w.saturating_sub(sw + 1);
		let used = put(buf, inner.x + 1, inner.y, &label, room, style);
		let note = if !cx.control_on {
			Some("control off".to_owned())
		} else {
			caption(cx)
		};
		if let Some(c) = note {
			let mut dim = Style::default().fg(cx.theme.dim);
			if reverse {
				dim = dim.add_modifier(Modifier::REVERSED);
			}
			put(buf, inner.x + 2 + used, inner.y, &c, room.saturating_sub(used + 1), dim);
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		match key.code {
			// Enter alone: space scrolls, and folds the group it is in.
			KeyCode::Enter => self.press(cx, key.kind == KeyEventKind::Repeat),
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
		self.settle.end(&end, cx.now);
		self.presses.ended(cx.now);
		Outcome::Consumed
	}

	fn clear(&mut self) {
		self.settle.clear();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::actions::kit::Kit;
	use crate::proto::ActionResult;
	use crate::ui::widgets::ActionEnd;
	use serde_json::json;

	fn enter() -> KeyEvent {
		KeyEvent::from(KeyCode::Enter)
	}

	#[test]
	fn turns_to_the_other_side_shows_it_pending_then_the_truth() {
		let mut kit = Kit::new("0.10/ui-displays.json");
		let w = kit.widget(
			json!({"id": "t", "type": "toggle", "label": "DP-1", "action": "display.output.DP-1", "param": "state", "on": "on", "off": "off"}),
		);
		let mut t = Toggle::new(&w);
		// Not read yet: said, nothing run.
		assert!(kit.draw(&mut t, &w, 30, 3, false).contains('…'));
		assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Cmd(Cmd::Toast(_))));
		kit.now += 1_000;
		kit.state(&w, json!({"v": "on", "enabled": true}));
		assert!(kit.draw(&mut t, &w, 30, 3, false).contains("● On"));
		match t.key(&kit.cx(&w), enter()) {
			Outcome::Cmd(Cmd::Run { action, params, phrase }) => {
				assert_eq!(action, "display.output.DP-1");
				assert_eq!(params.get("state"), Some(&json!("off")));
				// Named as the page names it; DP-1's off is typed in, as the flow asks.
				assert_eq!(phrase.as_deref(), Some("DP-1: Off"));
			}
			other => panic!("{other:?}"),
		}
		// Pending from the press: the asked side, with a spinner, whatever the stream says.
		let screen = kit.draw(&mut t, &w, 30, 3, false);
		assert!(screen.contains(" Off") && !screen.contains("○"), "{screen}");
		kit.now += 2_000;
		t.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "display.output.DP-1".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		kit.now += 1_000;
		assert!(!kit.draw(&mut t, &w, 30, 3, false).contains("● On"));
		// The stream says it: the truth.
		kit.state(&w, json!({"v": "off", "enabled": true}));
		assert!(kit.draw(&mut t, &w, 30, 3, false).contains("○ Off"));
		kit.state(&w, json!({"v": "on", "enabled": true}));
		assert!(kit.draw(&mut t, &w, 30, 3, false).contains("● On"));
	}

	#[test]
	fn the_truth_when_the_stream_never_says_it_or_it_failed() {
		let mut kit = Kit::new("0.10/ui-displays.json");
		let w = kit.widget(
			json!({"id": "t", "type": "toggle", "label": "Panel", "action": "display.output.eDP-1", "param": "state", "on": "on", "off": "off"}),
		);
		let mut t = Toggle::new(&w);
		kit.state(&w, json!({"v": "off"}));
		assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Cmd(Cmd::Run { .. })));
		t.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "display.output.eDP-1".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		kit.now += 3_000;
		assert!(!kit.draw(&mut t, &w, 30, 3, false).contains("○ Off"));
		kit.now += 2_000;
		assert!(kit.draw(&mut t, &w, 30, 3, false).contains("○ Off"));
		// Refused: the truth at once.
		kit.now += 5_000;
		assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Cmd(Cmd::Run { .. })));
		t.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "display.output.eDP-1".into(),
				end: ActionEnd::Failed("no".into()),
			},
		);
		assert!(kit.draw(&mut t, &w, 30, 3, false).contains("○ Off"));
	}

	#[test]
	fn unknown_said_as_such_and_held_keys_turn_it_once() {
		let mut kit = Kit::new("0.7/ui-ups.json");
		let w = kit.widget(json!({"id": "o", "type": "toggle", "label": "AC outlets, group 1", "action": "nut.command.eco", "param": "cmd", "on": "outlet.1.load.on", "off": "outlet.1.load.off"}));
		let mut t = Toggle::new(&w);
		kit.state(&w, json!({"v": null, "text": "No data"}));
		assert!(kit.draw(&mut t, &w, 50, 3, false).contains("? No data"));
		kit.state(&w, json!({"v": "outlet.1.load.on"}));
		// The choice's label for its side.
		assert!(kit.draw(&mut t, &w, 70, 3, false).contains("● Turn on AC outlets, group 1"));
		match t.key(&kit.cx(&w), enter()) {
			Outcome::Cmd(Cmd::Run { params, phrase, .. }) => {
				assert_eq!(params.get("cmd"), Some(&json!("outlet.1.load.off")));
				assert_eq!(phrase.as_deref(), Some("AC outlets, group 1: Turn off AC outlets, group 1"));
			}
			other => panic!("{other:?}"),
		}
		// Held: the repeats run nothing, before the answer and after it.
		for i in 1..20 {
			kit.now += 33;
			assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Consumed), "{i}");
		}
		t.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "nut.command.eco".into(),
				end: ActionEnd::Cancelled,
			},
		);
		kit.now += 33;
		assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Consumed));
		let repeat = KeyEvent {
			kind: KeyEventKind::Repeat,
			..enter()
		};
		kit.now += 5_000;
		assert!(matches!(t.key(&kit.cx(&w), repeat), Outcome::Consumed));
		kit.now += 5_000;
		assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Cmd(Cmd::Run { .. })));
	}

	#[test]
	fn a_row_in_a_group_and_off_with_control() {
		let mut kit = Kit::new("0.10/ui-displays.json");
		kit.in_group = true;
		let w = kit.widget(json!({"id": "t", "type": "toggle", "label": "DP-1", "caption": "Some monitor", "action": "display.output.DP-1", "param": "state", "on": "on", "off": "off"}));
		let mut t = Toggle::new(&w);
		kit.state(&w, json!({"v": "on"}));
		assert_eq!(t.height(&kit.cx(&w), 40), 1);
		let screen = kit.draw(&mut t, &w, 40, 1, true);
		assert!(screen.contains("DP-1 Some monitor") && screen.contains("● On"), "{screen}");
		kit.ui.control.enabled = false;
		assert!(kit.draw(&mut t, &w, 40, 1, false).contains("control off"));
		assert!(matches!(t.key(&kit.cx(&w), enter()), Outcome::Cmd(Cmd::Toast(ref w)) if w.starts_with("Control is off")));
	}
}
