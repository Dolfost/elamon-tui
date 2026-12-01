//! Running actions (`POST /api/v1/actions/{id}`), as the page's actions.js does: the values a
//! widget leaves open asked in a form, then the text typed for a choice that carries
//! `confirm_text`, or the question of an action with `confirm` (the profile's `confirm_actions`
//! is already in it: the service's word is final), then the request, and how it went in words.
//! `unlock` has no meaning in a terminal and is ignored: nothing here says anything of it.
//!
//! The [`Runner`] holds every action asked for until it is answered, a request at a time for each
//! widget and action, each sent once and never again by itself (not after an error, not after a
//! reconnect: only the person sends again). One dialog asks at a time, the others wait their turn;
//! a request on its way shows as running in its dialog, which may be closed without stopping it.
//! Each `Cmd::Run` gets exactly one `Answer::Action`. The runner is a state machine: the app hands
//! it keys and answers, and does the [`Effect`]s it gives back.
mod dialog;
mod flow;
mod form;
#[cfg(test)]
pub mod kit;
pub mod settle;
pub mod words;

use crossterm::event::KeyEvent;
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::{Map, Value};

use crate::net::Error;
use crate::proto::{ActionRequest, ActionResult, Ui};
use crate::theme::Theme;
use crate::ui::widgets::{ActionEnd, Answer};
use dialog::Output;
pub use dialog::outcome_color;
use flow::{Flow, Step};
/// A number as a parameter takes it: an integer where its step and start are whole.
pub use form::as_number as form_number;

/// What the runner asks of the app.
#[derive(Debug)]
pub enum Effect {
	/// Hand `answer` (an `Answer::Action`) to the widget that asked.
	Answer { dashboard: String, widget: String, answer: Answer },
	/// Say it in the status line, loud for a failure.
	Toast { text: String, loud: bool },
	/// Send this, once: `POST /api/v1/actions/{action}`; its answer back to `Runner::answer(id, …)`.
	Send { id: u64, action: String, req: ActionRequest },
	/// The role, control or the action may have changed on the computer: read `ui` again.
	RefreshUi,
}

#[derive(Default)]
pub struct Runner {
	flows: Vec<Flow>,
	/// The flow whose dialog is on screen.
	front: Option<u64>,
	next: u64,
	output: Option<Output>,
}

impl Runner {
	/// Whether a dialog takes the keys.
	pub fn modal(&self) -> bool {
		self.front.is_some() || self.output.is_some()
	}

	/// Requests on their way.
	#[cfg(test)]
	pub fn running(&self) -> usize {
		self.flows.iter().filter(|f| !f.asking()).count()
	}

	/// Widget `widget` of `dashboard` asks to run `action` with the values it fixes.
	pub fn run(
		&mut self,
		ui: &Ui,
		dashboard: &str,
		widget: &str,
		action: &str,
		params: Map<String, Value>,
		phrase: Option<String>,
	) -> Vec<Effect> {
		// One at a time of each widget's action: a second would be sent beside the first.
		if self
			.flows
			.iter()
			.any(|f| f.dashboard == dashboard && f.widget == widget && f.action.id == action)
		{
			let name = phrase.unwrap_or_else(|| action.to_owned());
			return vec![
				Effect::Toast {
					text: format!("{name}: still running"),
					loud: false,
				},
				answer(dashboard, widget, action, ActionEnd::Failed("Still running".into())),
			];
		}
		self.next += 1;
		let id = self.next;
		match Flow::start(ui, id, dashboard, widget, action, params, phrase) {
			Ok((flow, step)) => {
				self.flows.push(flow);
				self.step(id, step)
			}
			Err(Step::End { end, say, .. }) => {
				let mut fx: Vec<Effect> = say.map(|(text, loud)| Effect::Toast { text, loud }).into_iter().collect();
				fx.push(answer(dashboard, widget, action, end));
				fx
			}
			Err(_) => Vec::new(),
		}
	}

	/// A key, while `modal()`: the front dialog's, else the output's.
	pub fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
		if let Some(id) = self.front {
			let Some(flow) = self.flows.iter_mut().find(|f| f.id == id) else {
				self.front = self.next_front();
				return Vec::new();
			};
			let step = flow.key(key);
			return self.step(id, step);
		}
		let ctrl_c = key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL) && key.code == crossterm::event::KeyCode::Char('c');
		if let Some(o) = self.output.as_mut()
			&& (ctrl_c || !o.key(key.code))
		{
			self.output = None;
		}
		Vec::new()
	}

	/// The answer of request `id`; `ui` as it is now (why control is off).
	pub fn answer(&mut self, id: u64, result: Result<Value, Error>, ui: Option<&Ui>) -> Vec<Effect> {
		let off_reason = ui.filter(|u| !u.control_on()).and_then(|u| u.control.off_reason.as_deref());
		let Some(flow) = self.flows.iter_mut().find(|f| f.id == id) else {
			return Vec::new();
		};
		// An answer for a flow that isn't waiting for one (it can't be) is dropped.
		if flow.asking() {
			return Vec::new();
		}
		let step = flow.answer(result, off_reason);
		self.step(id, step)
	}

	/// Shows what a command printed (`Cmd::Output`).
	pub fn show_output(&mut self, title: String, result: ActionResult) {
		self.output = Some(Output::new(title, result));
	}

	/// What `step` of flow `id` means: its dialog in front or waiting, its request, its end.
	fn step(&mut self, id: u64, step: Step) -> Vec<Effect> {
		let Some(i) = self.flows.iter().position(|f| f.id == id) else {
			return Vec::new();
		};
		match step {
			Step::Ask => {
				self.flows[i].hidden = false;
				// A dialog that asks goes before one that only says a request runs; else it waits.
				let front_runs = self
					.front
					.and_then(|f| self.flows.iter().find(|x| x.id == f))
					.is_some_and(|f| !f.asking());
				if self.front.is_none() || front_runs {
					if let Some(f) = self.front.and_then(|f| self.flows.iter_mut().find(|x| x.id == f))
						&& f.id != id
					{
						f.hidden = true;
					}
					self.front = Some(id);
				}
				Vec::new()
			}
			Step::Send(req) => {
				let f = &mut self.flows[i];
				// Without a dialog before it, it runs behind its widget's spinner.
				if !f.shown {
					f.hidden = true;
				}
				let action = f.action.id.clone();
				if self.front == Some(id) && self.flows[i].hidden {
					self.front = self.next_front();
				}
				vec![Effect::Send { id, action, req }]
			}
			Step::Hide => {
				self.flows[i].hidden = true;
				if self.front == Some(id) {
					self.front = self.next_front();
				}
				Vec::new()
			}
			Step::End { end, say, refresh } => {
				let f = self.flows.remove(i);
				if self.front == Some(id) {
					self.front = self.next_front();
				}
				let mut fx = Vec::new();
				if let Some((text, loud)) = say {
					fx.push(Effect::Toast { text, loud });
				}
				if refresh {
					fx.push(Effect::RefreshUi);
				}
				fx.push(answer(&f.dashboard, &f.widget, &f.action.id, end));
				fx
			}
		}
	}

	/// The dialog to show next: the first that asks.
	fn next_front(&self) -> Option<u64> {
		self.flows.iter().find(|f| f.asking()).map(|f| f.id)
	}

	/// Draws the output and the front dialog over `area`.
	pub fn render(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme, now_ms: i64) {
		if let Some(o) = self.output.as_mut() {
			o.render(area, buf, theme);
		}
		if let Some(f) = self.front.and_then(|id| self.flows.iter().find(|f| f.id == id)) {
			dialog::render_flow(f, area, buf, theme, now_ms);
		}
	}
}

fn answer(dashboard: &str, widget: &str, action: &str, end: ActionEnd) -> Effect {
	Effect::Answer {
		dashboard: dashboard.to_owned(),
		widget: widget.to_owned(),
		answer: Answer::Action {
			action: action.to_owned(),
			end,
		},
	}
}

#[cfg(test)]
mod tests;
