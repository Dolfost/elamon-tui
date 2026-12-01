//! `slider`: a number in an action's range, on its step, in its unit. ←/→ (or `h`/`l`, `-`/`+`)
//! move it a step, Shift with them or PgUp/PgDn a tenth of the range, Home/End to its ends; it is
//! sent as a slider is let go: once the keys stop for a moment, or at once on Enter (Esc puts it
//! back before then). Sent, it shows the value asked until the stream says it, then the truth.
//! Alone, a card; in a group, a row. With no reading there is nothing to move it from.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};
use serde_json::Value;

use super::common::{DASH, accent, bar, caption, card, fill, put, put_right, row_form};
use super::{Answer, Cmd, Cx, Outcome, View};
use crate::actions::settle::{Debounce, Settle, same, settle_wait, spinner};
use crate::actions::words;
use crate::proto::{Param, Widget};

pub struct Slider {
	/// Being moved, not sent yet.
	moving: Debounce<f64>,
	settle: Settle,
	/// Where its bar was drawn last, in its area: x, y, width (for a click).
	bar_at: Option<(u16, u16, u16)>,
}

/// What the value shown is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
	/// Being moved by the keys, not sent yet.
	Moving(f64),
	/// Sent; the stream hasn't said it yet.
	Pending(f64),
	Now(f64),
	None,
}

impl Shown {
	fn value(self) -> Option<f64> {
		match self {
			Shown::Moving(v) | Shown::Pending(v) | Shown::Now(v) => Some(v),
			Shown::None => None,
		}
	}
}

impl Slider {
	pub fn new(_w: &Widget) -> Slider {
		Slider {
			moving: Debounce::default(),
			settle: Settle::default(),
			bar_at: None,
		}
	}

	fn param<'a>(cx: &Cx<'a>) -> Option<&'a Param> {
		cx.own_action()?.param(cx.widget.str("param")?)
	}

	/// Its range and step, as the page reads them.
	fn range(cx: &Cx) -> (f64, f64, f64) {
		let p = Self::param(cx);
		let min = p.and_then(|p| p.min).unwrap_or(0.0);
		let max = p.and_then(|p| p.max).unwrap_or(100.0).max(min + 1.0);
		let step = p.and_then(|p| p.step).filter(|s| *s > 0.0).unwrap_or(1.0);
		(min, max, step)
	}

	fn words(cx: &Cx, v: f64) -> String {
		words::number(v, Self::param(cx).and_then(|p| p.unit.as_deref()))
	}

	fn shown(&mut self, cx: &Cx) -> Shown {
		if let Some(v) = self.moving.get() {
			return Shown::Moving(*v);
		}
		let state = cx.st().map(|s| s.v());
		if let Some(v) = self
			.settle
			.pending(state, cx.now, settle_wait(cx.ui.interval_ms()))
			.and_then(Value::as_f64)
		{
			return Shown::Pending(v);
		}
		match cx.st().and_then(|s| s.num()) {
			Some(v) => Shown::Now(v),
			None => Shown::None,
		}
	}

	fn blocked(cx: &Cx) -> Option<String> {
		if Self::param(cx).is_none() {
			Some("The computer doesn't offer this setting now".into())
		} else if !cx.control_on {
			Some(words::control_off(cx.ui.control.off_reason.as_deref()).into())
		} else if cx.st().and_then(|s| s.num()).is_none() {
			Some("Not read yet".into())
		} else if !cx.st().is_none_or(|s| s.enabled()) {
			Some("Not available now".into())
		} else {
			None
		}
	}

	/// Moves it `steps` steps (to an end for an infinite one), from what it shows.
	fn nudge(&mut self, cx: &Cx, steps: f64) -> Outcome {
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		let (min, max, step) = Self::range(cx);
		let Some(from) = self.shown(cx).value() else {
			return Outcome::Consumed;
		};
		let to = if steps.is_infinite() {
			if steps > 0.0 { max } else { min }
		} else {
			let k = ((from - min) / step).round() + steps;
			(min + k * step).clamp(min, max)
		};
		self.moving.set(to, cx.now);
		Outcome::Consumed
	}

	/// Sends what it was moved to (once its request before is answered); nothing when it is
	/// where the computer has it already.
	fn send(&mut self, cx: &Cx) -> Outcome {
		if self.settle.running() || self.moving.get().is_none() {
			return Outcome::Consumed;
		}
		let Some(v) = self.moving.take() else { return Outcome::Consumed };
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		let (Some(action), Some(param), Some(p)) = (cx.own_action(), cx.widget.str("param"), Self::param(cx)) else {
			return Outcome::Consumed;
		};
		if cx.st().is_some_and(|s| same(s.v(), &Value::from(v))) {
			return Outcome::Consumed;
		}
		let value = crate::actions::form_number(v, p);
		let mut params = cx.widget.params();
		params.insert(param.to_owned(), value.clone());
		let label = cx.widget.label.clone().unwrap_or_else(|| action.name.clone());
		self.settle.start(value);
		Outcome::Cmd(Cmd::Run {
			action: action.id.clone(),
			params,
			phrase: Some(format!("{label}{}{}", words::SEPARATOR, Self::words(cx, v))),
		})
	}

	/// A tenth of its range, in steps.
	fn big(cx: &Cx) -> f64 {
		let (min, max, step) = Self::range(cx);
		((max - min) / step / 10.0).round().max(1.0)
	}

	/// The value's words and style, and the bar's fraction.
	fn figure(&mut self, cx: &Cx, enabled: bool) -> (String, Style, f64) {
		let (min, max, _) = Self::range(cx);
		let shown = self.shown(cx);
		let frac = shown.value().map(|v| ((v - min) / (max - min)).clamp(0.0, 1.0)).unwrap_or(0.0);
		let base = Style::default().fg(if enabled { cx.theme.text } else { cx.theme.dim });
		let (text, style) = match shown {
			Shown::Moving(v) => (
				format!("→ {}", Self::words(cx, v)),
				base.fg(accent(cx)).add_modifier(Modifier::BOLD),
			),
			Shown::Pending(v) => (
				format!("{} {}", spinner(cx.now), Self::words(cx, v)),
				base.add_modifier(Modifier::ITALIC),
			),
			Shown::Now(v) => (Self::words(cx, v), base),
			Shown::None if cx.st().is_none() => ("…".into(), base),
			Shown::None => (DASH.into(), base),
		};
		(text, style, frac)
	}
}

impl View for Slider {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		if row_form(cx) { 1 } else { 3 + u16::from(cx.widget.has_caption()) }
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let enabled = Self::blocked(cx).is_none();
		let color = if enabled { accent(cx) } else { cx.theme.dim };
		let (text, style, frac) = self.figure(cx, enabled);
		if row_form(cx) {
			// A row: its label, its bar, its value.
			let row = Rect::new(area.x, area.y, area.width, 1.min(area.height));
			if row.height == 0 || row.width < 4 {
				return;
			}
			let reverse = |s: Style| if focused { s.add_modifier(Modifier::REVERSED) } else { s };
			if focused {
				fill(buf, row, Style::default().add_modifier(Modifier::REVERSED));
			}
			let w = row.width.saturating_sub(2);
			let tw = put_right(buf, row.right() - 1, row.y, &text, w / 3, reverse(style));
			let label = cx
				.widget
				.label
				.clone()
				.or_else(|| cx.own_action().map(|a| a.name.clone()))
				.unwrap_or_default();
			let room = w.saturating_sub(tw + 1);
			let lw = put(
				buf,
				row.x + 1,
				row.y,
				&label,
				room / 2,
				reverse(Style::default().fg(if enabled { cx.theme.text } else { cx.theme.dim })),
			);
			let bar_w = room.saturating_sub(lw + 2);
			self.bar_at = None;
			if bar_w >= 3 {
				bar(buf, row.x + 2 + lw, row.y, bar_w, frac, color, cx.theme.track);
				self.bar_at = Some((2 + lw, 0, bar_w));
			}
			return;
		}
		let title = cx.widget.label.clone().or_else(|| cx.own_action().map(|a| a.name.clone()));
		let inner = card(cx, area, buf, focused, title.as_deref());
		if inner.height == 0 || inner.width < 4 {
			return;
		}
		let tw = put_right(buf, inner.right() - 1, inner.y, &text, inner.width / 2, style);
		let bar_w = inner.width.saturating_sub(tw + 3);
		bar(buf, inner.x + 1, inner.y, bar_w, frac, color, cx.theme.track);
		self.bar_at = Some((inner.x + 1 - area.x, inner.y - area.y, bar_w));
		if let Some(c) = caption(cx)
			&& inner.height > 1
		{
			put(
				buf,
				inner.x + 1,
				inner.y + 1,
				&c,
				inner.width.saturating_sub(2),
				Style::default().fg(cx.theme.dim),
			);
		}
		// In the bottom border: why it can't be moved, or its keys.
		let note = if !cx.control_on {
			Some((" control off ", cx.theme.dim))
		} else if focused && enabled {
			Some((
				if self.moving.get().is_some() {
					" ⏎ send · Esc back "
				} else {
					" ←→ set "
				},
				cx.theme.focus,
			))
		} else {
			None
		};
		if let Some((note, color)) = note
			&& inner.width > 20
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
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);
		let big = Self::big(cx);
		// Not h and l: those move the focus on, and never set anything on the way through.
		match key.code {
			KeyCode::Left | KeyCode::Char('-') => self.nudge(cx, if shift { -big } else { -1.0 }),
			KeyCode::Right | KeyCode::Char('+' | '=') => self.nudge(cx, if shift { big } else { 1.0 }),
			KeyCode::PageDown => self.nudge(cx, -big),
			KeyCode::PageUp => self.nudge(cx, big),
			KeyCode::Home => self.nudge(cx, f64::NEG_INFINITY),
			KeyCode::End => self.nudge(cx, f64::INFINITY),
			KeyCode::Enter => {
				if self.moving.get().is_none() {
					return Outcome::Consumed;
				}
				// Sent now, or as soon as the one before is answered.
				if self.settle.running() {
					self.moving
						.set(*self.moving.get().unwrap_or(&0.0), cx.now - crate::actions::settle::DEBOUNCE_MS);
					return Outcome::Consumed;
				}
				self.send(cx)
			}
			KeyCode::Esc if self.moving.get().is_some() => {
				self.moving.clear();
				Outcome::Consumed
			}
			_ => Outcome::Ignored,
		}
	}

	fn tick(&mut self, cx: &Cx) -> Outcome {
		if self.moving.due(cx.now) && !self.settle.running() {
			return self.send(cx);
		}
		Outcome::Ignored
	}

	fn leave(&mut self, cx: &Cx) -> Outcome {
		// Moved and left: sent now (the keys stopped), or, while the one before still runs,
		// dropped; never sent when the page comes back.
		if self.moving.get().is_none() {
			return Outcome::Ignored;
		}
		if self.settle.running() {
			self.moving.clear();
			return Outcome::Consumed;
		}
		self.send(cx)
	}

	fn click(&mut self, cx: &Cx, x: u16, y: u16) -> Outcome {
		// On the bar: the value there, sent as a slider let go is.
		let Some((bx, _, bw)) = self.bar_at.filter(|&(bx, by, bw)| y == by && x >= bx && x < bx + bw) else {
			return Outcome::Consumed;
		};
		if let Some(why) = Self::blocked(cx) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		let (min, max, step) = Self::range(cx);
		let frac = if bw > 1 { f64::from(x - bx) / f64::from(bw - 1) } else { 1.0 };
		let k = ((max - min) * frac / step).round();
		self.moving.set((min + k * step).clamp(min, max), cx.now);
		if self.settle.running() {
			return Outcome::Consumed;
		}
		self.send(cx)
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::Action { action, end } = answer else {
			return Outcome::Ignored;
		};
		if cx.widget.action() != Some(action.as_str()) {
			return Outcome::Ignored;
		}
		self.settle.end(&end, cx.now);
		Outcome::Consumed
	}

	fn clear(&mut self) {
		self.settle.clear();
		self.moving.clear();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::actions::kit::Kit;
	use crate::actions::settle::DEBOUNCE_MS;
	use crate::proto::ActionResult;
	use crate::ui::widgets::ActionEnd;
	use serde_json::json;

	fn press(s: &mut Slider, kit: &Kit, w: &Widget, code: KeyCode) -> Outcome {
		s.key(&kit.cx(w), KeyEvent::from(code))
	}

	#[test]
	fn moved_key_by_key_then_sent_once_the_keys_stop() {
		let mut kit = Kit::new("0.10/ui-displays.json");
		let w = kit.widget(
			json!({"id": "s", "type": "slider", "label": "DP-1 brightness", "action": "display.brightness.DP-1", "param": "level"}),
		);
		let mut s = Slider::new(&w);
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Right), Outcome::Cmd(Cmd::Toast(_))));
		kit.state(&w, json!({"v": 40.0, "enabled": true}));
		assert!(kit.draw(&mut s, &w, 40, 3, false).contains("40%"));
		// Each key moves it; nothing is sent while they come.
		for _ in 0..3 {
			kit.now += 100;
			press(&mut s, &kit, &w, KeyCode::Right);
			assert!(matches!(s.tick(&kit.cx(&w)), Outcome::Ignored));
		}
		assert!(kit.draw(&mut s, &w, 40, 3, true).contains("→ 55%"));
		kit.now += DEBOUNCE_MS - 1;
		assert!(matches!(s.tick(&kit.cx(&w)), Outcome::Ignored));
		kit.now += 1;
		match s.tick(&kit.cx(&w)) {
			Outcome::Cmd(Cmd::Run { action, params, phrase }) => {
				assert_eq!(action, "display.brightness.DP-1");
				assert_eq!(params.get("level"), Some(&json!(55)));
				assert_eq!(phrase.as_deref(), Some("DP-1 brightness: 55%"));
			}
			other => panic!("{other:?}"),
		}
		// Once.
		kit.now += 10_000;
		assert!(matches!(s.tick(&kit.cx(&w)), Outcome::Ignored));
		// Pending until the stream says it.
		assert!(kit.draw(&mut s, &w, 40, 3, false).contains(" 55%"));
		// Moved again while that runs: sent once it is answered, not before.
		press(&mut s, &kit, &w, KeyCode::End);
		kit.now += 10_000;
		assert!(matches!(s.tick(&kit.cx(&w)), Outcome::Ignored));
		s.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "display.brightness.DP-1".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		match s.tick(&kit.cx(&w)) {
			Outcome::Cmd(Cmd::Run { params, .. }) => assert_eq!(params.get("level"), Some(&json!(100))),
			other => panic!("{other:?}"),
		}
	}

	#[test]
	fn enter_sends_at_once_esc_puts_it_back() {
		let mut kit = Kit::new("ui.json");
		let w = kit.widget(json!({"id": "f", "type": "slider", "label": "Fan", "action": "fan", "param": "speed"}));
		let mut s = Slider::new(&w);
		kit.state(&w, json!({"v": 50}));
		press(&mut s, &kit, &w, KeyCode::Left);
		press(&mut s, &kit, &w, KeyCode::Esc);
		kit.now += 10_000;
		assert!(matches!(s.tick(&kit.cx(&w)), Outcome::Ignored));
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Esc), Outcome::Ignored));
		press(&mut s, &kit, &w, KeyCode::PageUp);
		match press(&mut s, &kit, &w, KeyCode::Enter) {
			Outcome::Cmd(Cmd::Run { params, .. }) => assert_eq!(params.get("speed"), Some(&json!(60))),
			other => panic!("{other:?}"),
		}
		// Back where the computer has it: nothing to send.
		s.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "fan".into(),
				end: ActionEnd::Failed("no".into()),
			},
		);
		press(&mut s, &kit, &w, KeyCode::Right);
		press(&mut s, &kit, &w, KeyCode::Left);
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Enter), Outcome::Consumed));
		assert!(kit.draw(&mut s, &w, 40, 3, false).contains("50%"));
	}

	#[test]
	fn left_behind_it_is_sent_as_its_page_goes_never_when_it_comes_back() {
		let mut kit = Kit::new("ui.json");
		let w = kit.widget(json!({"id": "f", "type": "slider", "label": "Fan", "action": "fan", "param": "speed"}));
		let mut s = Slider::new(&w);
		kit.state(&w, json!({"v": 50}));
		// h and l move the focus on, never the slider.
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Char('l')), Outcome::Ignored));
		assert!(matches!(press(&mut s, &kit, &w, KeyCode::Char('h')), Outcome::Ignored));
		assert!(matches!(s.leave(&kit.cx(&w)), Outcome::Ignored));
		// Moved, then another tab at once: sent as the page goes.
		press(&mut s, &kit, &w, KeyCode::Right);
		match s.leave(&kit.cx(&w)) {
			Outcome::Cmd(Cmd::Run { params, .. }) => assert_eq!(params.get("speed"), Some(&json!(55))),
			other => panic!("{other:?}"),
		}
		// Moved while that runs, then left: dropped, and nothing when the page is back.
		press(&mut s, &kit, &w, KeyCode::Right);
		assert!(matches!(s.leave(&kit.cx(&w)), Outcome::Consumed));
		s.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "fan".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		kit.now += 60_000;
		assert!(matches!(s.tick(&kit.cx(&w)), Outcome::Ignored));
	}

	#[test]
	fn a_row_in_a_group() {
		let mut kit = Kit::new("ui.json");
		kit.in_group = true;
		let w = kit.widget(json!({"id": "f", "type": "slider", "label": "Fan", "action": "fan", "param": "speed"}));
		let mut s = Slider::new(&w);
		kit.state(&w, json!({"v": 50}));
		assert_eq!(s.height(&kit.cx(&w), 40), 1);
		let screen = kit.draw(&mut s, &w, 40, 1, false);
		assert!(screen.starts_with(" Fan ") && screen.trim_end().ends_with("50%"), "{screen}");
	}
}
