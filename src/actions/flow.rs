//! One action being run, from its widget's press to its answer, as a state machine the runner
//! drives with keys and the request's answer (the page's `actionRunner`): the form for what the
//! widget leaves open, then the text typed in for a choice that carries `confirm_text` (whatever
//! `confirm` says), else the question of an action with `confirm`; then the request, sent once.
//! The computer may still ask for a text as the action comes (`confirm_required`, the last
//! monitor showing a picture): asked once, and sent again only once it is typed. A parameter it
//! didn't take (`bad_param`) is said on its field of the form, to send again from there.
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Map, Value};

use super::form::{Form, FormStep, asked};
use super::words;
use crate::net::Error;
use crate::proto::{Action, ActionRequest, ActionResult, Ui};
use crate::ui::widgets::ActionEnd;

/// What the flow wants of the runner next.
#[derive(Debug)]
pub enum Step {
	/// A dialog asks: it takes the keys.
	Ask,
	/// Send this request, once; its answer comes to `Flow::answer`.
	Send(ActionRequest),
	/// The dialog of the request on its way was closed: it goes on, its answer still comes.
	Hide,
	/// Over: the widget is told `end`, the status line says `say` (loud for a failure), and the
	/// `ui` is read again when `refresh`.
	End {
		end: ActionEnd,
		say: Option<(String, bool)>,
		refresh: bool,
	},
}

pub struct Confirm {
	pub title: String,
	pub body: Option<String>,
	pub danger: bool,
	/// The confirming button has the focus; Cancel has it first.
	pub yes: bool,
}

pub struct Typed {
	pub title: String,
	pub body: String,
	pub field: String,
	/// The text, exactly as the computer gave it.
	pub expect: String,
	pub input: String,
	/// Enter was pressed on another text.
	pub wrong: bool,
}

pub enum Stage {
	Params(Form),
	Confirm(Confirm),
	Typed(Typed),
	/// The request is on its way.
	Sending,
}

pub struct Flow {
	pub id: u64,
	/// The widget that asked, for the answer: its dashboard and id.
	pub dashboard: String,
	pub widget: String,
	pub action: Action,
	params: Map<String, Value>,
	/// What the widget called it ("Power profile", "Quit: firefox").
	phrase: String,
	/// What it does, with what the form gave ("Mode: Server").
	pub said: String,
	/// What the confirming button says.
	pub button: String,
	typed: Option<String>,
	/// The computer asked for a text as it came: once.
	asked_again: bool,
	/// The form as last filled, for a parameter the computer didn't take.
	form: Option<Form>,
	pub stage: Stage,
	/// A dialog was shown for it: its request shows as running until it is closed.
	pub shown: bool,
	/// Its running dialog was closed: the request goes on behind.
	pub hidden: bool,
	pub sent: Option<Instant>,
}

impl Flow {
	/// Starts running `action_id` for `widget` of `dashboard` with the values it fixes; what ends
	/// it at once (an action the computer doesn't offer, control off) as the step that says so.
	pub fn start(
		ui: &Ui,
		id: u64,
		dashboard: &str,
		widget: &str,
		action_id: &str,
		fixed: Map<String, Value>,
		phrase: Option<String>,
	) -> Result<(Flow, Step), Step> {
		let Some(action) = ui.action(action_id).cloned() else {
			let words = "The computer no longer offers that action, or can't do it now".to_owned();
			return Err(Step::End {
				end: ActionEnd::Failed(words.clone()),
				say: Some((words, true)),
				refresh: false,
			});
		};
		if !ui.control_on() {
			let words = words::control_off(ui.control.off_reason.as_deref()).to_owned();
			return Err(Step::End {
				end: ActionEnd::Failed(words.clone()),
				say: Some((words, true)),
				refresh: false,
			});
		}
		let phrase = phrase.filter(|p| !p.trim().is_empty()).unwrap_or_else(|| {
			if action.name.is_empty() {
				action.id.clone()
			} else {
				action.name.clone()
			}
		});
		// A label or a name as the computer gave it: said in dialogs and the status line, so made safe.
		let phrase = words::clean(&phrase);
		let open = asked(&action.params, &fixed);
		let mut flow = Flow {
			id,
			dashboard: dashboard.to_owned(),
			widget: widget.to_owned(),
			params: fixed,
			said: phrase.clone(),
			button: String::new(),
			phrase,
			typed: None,
			asked_again: false,
			form: None,
			stage: Stage::Sending,
			shown: false,
			hidden: false,
			sent: None,
			action,
		};
		flow.button = flow.button_words();
		if !open.is_empty() {
			let title = if flow.action.name.is_empty() {
				flow.phrase.clone()
			} else {
				flow.action.name.clone()
			};
			flow.stage = Stage::Params(Form::new(open, title));
			flow.shown = true;
			return Ok((flow, Step::Ask));
		}
		let step = flow.after_params();
		Ok((flow, step))
	}

	/// The confirming button: what it does, before the values ("Mode"), else the action's name.
	fn button_words(&self) -> String {
		let head = self.said.split(words::SEPARATOR).next().unwrap_or("").trim();
		if head.is_empty() {
			self.action.name.clone()
		} else {
			head.to_owned()
		}
	}

	/// Whether a dialog asks now (its keys are the dialog's).
	pub fn asking(&self) -> bool {
		!matches!(self.stage, Stage::Sending)
	}

	/// The values are all there: the text to type, the question, or the request.
	fn after_params(&mut self) -> Step {
		if let Some((value, text)) = self.typed_choice() {
			self.stage = self.typed_stage(&value, &text);
			self.shown = true;
			return Step::Ask;
		}
		if self.action.confirm {
			let id = self.action.id.as_str();
			let (title, body) = match words::power(id) {
				Some((q, b)) => (q.to_owned(), Some(b.to_owned())),
				None if id == "process.signal" => {
					let kill = self.params.get("signal").and_then(Value::as_str) == Some("kill");
					(format!("{}?", self.said), Some(words::signal_body(kill).to_owned()))
				}
				None => (format!("{}?", self.said), None),
			};
			self.stage = Stage::Confirm(Confirm {
				title,
				body,
				danger: words::danger(id, &self.params),
				yes: false,
			});
			self.shown = true;
			return Step::Ask;
		}
		self.send()
	}

	fn send(&mut self) -> Step {
		self.stage = Stage::Sending;
		self.sent = Some(Instant::now());
		Step::Send(ActionRequest {
			params: self.params.clone(),
			confirm_text: self.typed.clone(),
		})
	}

	/// The choice whose `confirm_text` is to be typed before it runs with these values.
	fn typed_choice(&self) -> Option<(String, String)> {
		self.action.params.iter().find_map(|p| {
			let v = self.params.get(&p.id)?.as_str()?;
			let text = p.choice(v)?.confirm_text.clone()?;
			Some((v.to_owned(), text))
		})
	}

	fn typed_stage(&self, value: &str, text: &str) -> Stage {
		let (title, body, field) = words::typed(&self.action.kind, value, text);
		Stage::Typed(Typed {
			title: title.into(),
			body,
			field: field.into(),
			expect: text.to_owned(),
			input: String::new(),
			wrong: false,
		})
	}

	fn cancelled() -> Step {
		Step::End {
			end: ActionEnd::Cancelled,
			say: None,
			refresh: false,
		}
	}

	/// A key while its dialog is up.
	pub fn key(&mut self, key: KeyEvent) -> Step {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let cancel = key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c'));
		match &mut self.stage {
			// Closing it doesn't stop what was sent; it isn't sent again either.
			Stage::Sending => match key.code {
				_ if cancel => Step::Hide,
				KeyCode::Enter | KeyCode::Char(' ' | 'q' | 'h') => Step::Hide,
				_ => Step::Ask,
			},
			Stage::Confirm(c) => match key.code {
				_ if cancel => Self::cancelled(),
				KeyCode::Char('n' | 'q') => Self::cancelled(),
				KeyCode::Char('y') => self.send(),
				KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab | KeyCode::Char('h' | 'l') => {
					c.yes = !c.yes;
					Step::Ask
				}
				KeyCode::Enter if c.yes => self.send(),
				KeyCode::Enter => Self::cancelled(),
				_ => Step::Ask,
			},
			Stage::Typed(t) => match key.code {
				_ if cancel => Self::cancelled(),
				// Exactly: nothing trimmed, nothing folded.
				KeyCode::Enter if t.input == t.expect => {
					self.typed = Some(t.input.clone());
					self.send()
				}
				KeyCode::Enter => {
					t.wrong = true;
					Step::Ask
				}
				KeyCode::Backspace => {
					t.input.pop();
					t.wrong = false;
					Step::Ask
				}
				KeyCode::Char('u') if ctrl => {
					t.input.clear();
					t.wrong = false;
					Step::Ask
				}
				KeyCode::Char(c) if !ctrl => {
					t.input.push(c);
					t.wrong = false;
					Step::Ask
				}
				_ => Step::Ask,
			},
			Stage::Params(form) => match form.key(key) {
				FormStep::Stay => Step::Ask,
				FormStep::Cancel => Self::cancelled(),
				FormStep::Done(values) => {
					let asked: Vec<_> = form.fields.iter().map(|f| f.param.clone()).collect();
					self.said = words::phrase_with(&self.phrase, &asked, &values);
					for (k, v) in values {
						// None: the service takes its default.
						if v.is_null() {
							self.params.remove(&k);
						} else {
							self.params.insert(k, v);
						}
					}
					if let Stage::Params(form) = std::mem::replace(&mut self.stage, Stage::Sending) {
						self.form = Some(form);
					}
					self.after_params()
				}
			},
		}
	}

	/// The request's answer; `off_reason` is why control is off, as the `ui` says now.
	pub fn answer(&mut self, result: Result<Value, Error>, off_reason: Option<&str>) -> Step {
		match result {
			Ok(v) => {
				let r = ActionResult::from_value(&v);
				Step::End {
					say: words::done(&self.action, &self.params, &self.said, &r),
					end: ActionEnd::Done(r),
					refresh: false,
				}
			}
			Err(e) => {
				if let Error::Api(a) = &e {
					// The computer decides as the action comes that it is to be typed in, and says
					// what: asked once, and sent again only once it is typed.
					if a.code == "confirm_required"
						&& !self.asked_again
						&& let Some(text) = a.message.clone().filter(|m| !m.is_empty())
					{
						self.asked_again = true;
						let value = self
							.params
							.values()
							.filter_map(Value::as_str)
							.find(|v| *v == text)
							.unwrap_or("")
							.to_owned();
						self.stage = self.typed_stage(&value, &text);
						self.shown = true;
						self.hidden = false;
						return Step::Ask;
					}
					// A value of the form it didn't take: said on its field, to send again from there.
					if a.code == "bad_param"
						&& let Some(name) = a.message.as_deref()
						&& let Some(mut form) = self.form.take()
					{
						if form.refused(name) {
							self.stage = Stage::Params(form);
							self.shown = true;
							self.hidden = false;
							return Step::Ask;
						}
						self.form = Some(form);
					}
				}
				let words = words::error(&e, off_reason);
				Step::End {
					say: Some((format!("{} · {words}", self.said), true)),
					end: ActionEnd::Failed(words),
					refresh: e.is_unauthorized() || e.code().is_some_and(|c| words::UI_CHANGED.contains(&c)),
				}
			}
		}
	}

	/// Seconds since it was sent.
	pub fn running_for(&self) -> u64 {
		self.sent.map(|t| t.elapsed().as_secs()).unwrap_or(0)
	}
}
