//! The flow as a state machine, driven as the app drives it: keys, answers, and what comes out.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::{Map, Value, json};

use super::*;
use crate::net::client::ApiError;

fn fixture(path: &str) -> String {
	std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(path)).expect(path)
}

fn ui(path: &str) -> Ui {
	serde_json::from_str(&fixture(path)).expect("ui")
}

fn params(v: Value) -> Map<String, Value> {
	v.as_object().cloned().unwrap_or_default()
}

fn key(r: &mut Runner, code: KeyCode) -> Vec<Effect> {
	r.key(KeyEvent::from(code))
}

fn typed(r: &mut Runner, s: &str) -> Vec<Effect> {
	s.chars().flat_map(|c| key(r, KeyCode::Char(c))).collect()
}

fn refused(status: u16, code: &str, message: Option<&str>) -> Error {
	Error::Api(Box::new(ApiError {
		status,
		code: code.into(),
		message: message.map(str::to_owned),
	}))
}

/// The requests sent, by flow id.
fn sends(fx: &[Effect]) -> Vec<(u64, ActionRequest)> {
	fx.iter()
		.filter_map(|e| match e {
			Effect::Send { id, req, .. } => Some((*id, req.clone())),
			_ => None,
		})
		.collect()
}

/// How the widget was told it ended, each time it was.
fn ends(fx: &[Effect]) -> Vec<ActionEnd> {
	fx.iter()
		.filter_map(|e| match e {
			Effect::Answer {
				answer: Answer::Action { end, .. },
				..
			} => Some(end.clone()),
			_ => None,
		})
		.collect()
}

fn toasts(fx: &[Effect]) -> Vec<(String, bool)> {
	fx.iter()
		.filter_map(|e| match e {
			Effect::Toast { text, loud } => Some((text.clone(), *loud)),
			_ => None,
		})
		.collect()
}

fn cancelled(fx: &[Effect]) -> bool {
	matches!(ends(fx).as_slice(), [ActionEnd::Cancelled]) && sends(fx).is_empty()
}

/// The text of a drawn buffer, row by row.
fn text(buf: &Buffer) -> String {
	let a = buf.area;
	(a.top()..a.bottom())
		.map(|y| (a.left()..a.right()).map(|x| buf[(x, y)].symbol()).collect::<String>())
		.collect::<Vec<_>>()
		.join("\n")
}

fn drawn(r: &mut Runner, w: u16, h: u16) -> String {
	let area = Rect::new(0, 0, w, h);
	let mut buf = Buffer::empty(area);
	r.render(area, &mut buf, &Theme::new(crate::theme::Depth::None, false), 0);
	text(&buf)
}

#[test]
fn a_confirmed_action_asks_on_cancel_then_sends_once() {
	let ui = ui("ui.json");
	let mut r = Runner::default();
	let fx = r.run(
		&ui,
		"home",
		"home/backup",
		"backup",
		params(json!({"verify": true})),
		Some("Back up now".into()),
	);
	assert!(fx.is_empty() && r.modal());
	let screen = drawn(&mut r, 120, 40);
	assert!(screen.contains("Back up now?"), "{screen}");
	assert!(screen.contains("[ Cancel ]") && screen.contains("[ Back up now ]"));
	// Cancel has the focus: Enter at once cancels.
	let fx = key(&mut r, KeyCode::Enter);
	assert!(cancelled(&fx), "{fx:?}");
	assert!(!r.modal());
	// Again, and yes.
	r.run(
		&ui,
		"home",
		"home/backup",
		"backup",
		params(json!({"verify": true})),
		Some("Back up now".into()),
	);
	let fx = key(&mut r, KeyCode::Char('y'));
	let sent = sends(&fx);
	assert_eq!(sent.len(), 1);
	assert_eq!(sent[0].1.params.get("verify"), Some(&json!(true)));
	assert_eq!(sent[0].1.confirm_text, None);
	assert!(ends(&fx).is_empty());
	// Running: its dialog says so; no key sends it again.
	assert!(drawn(&mut r, 120, 40).contains("Running…"));
	for code in [KeyCode::Char('y'), KeyCode::Enter, KeyCode::Char('y'), KeyCode::Enter] {
		assert!(sends(&key(&mut r, code)).is_empty());
	}
	// Enter closed it; the request goes on and its answer still comes, once.
	assert!(!r.modal());
	assert_eq!(r.running(), 1);
	let fx = r.answer(
		sent[0].0,
		Ok(json!({ "ok": true, "exit_code": 0, "timed_out": false, "output": "done\n" })),
		Some(&ui),
	);
	match ends(&fx).as_slice() {
		[ActionEnd::Done(res)] => assert_eq!(res.output.as_deref(), Some("done\n")),
		other => panic!("{other:?}"),
	}
	assert_eq!(toasts(&fx), vec![("Back up now · Done · done".to_owned(), false)]);
	// A late or doubled answer does nothing.
	assert!(r.answer(sent[0].0, Ok(json!({"ok": true})), Some(&ui)).is_empty());
	assert_eq!(r.running(), 0);
}

#[test]
fn cancelled_at_each_step_exactly_once() {
	let ui = ui("ui.json");
	// The form: Esc.
	let mut r = Runner::default();
	r.run(&ui, "d", "w", "mode", Map::new(), None);
	assert!(cancelled(&key(&mut r, KeyCode::Esc)));
	assert!(!r.modal());
	assert!(key(&mut r, KeyCode::Esc).is_empty());
	// The question: n, Esc, q, Ctrl-C, Enter on Cancel.
	for k in [
		KeyEvent::from(KeyCode::Char('n')),
		KeyEvent::from(KeyCode::Esc),
		KeyEvent::from(KeyCode::Char('q')),
		KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
		KeyEvent::from(KeyCode::Enter),
	] {
		let mut r = Runner::default();
		r.run(
			&ui,
			"d",
			"w",
			"mode",
			params(json!({"mode": "server"})),
			Some("Mode: Server".into()),
		);
		let fx = r.key(k);
		assert!(cancelled(&fx), "{k:?}: {fx:?}");
		assert!(r.key(k).is_empty());
	}
	// The question moved to yes and back.
	let mut r = Runner::default();
	r.run(&ui, "d", "w", "mode", params(json!({"mode": "server"})), None);
	key(&mut r, KeyCode::Right);
	key(&mut r, KeyCode::Left);
	assert!(cancelled(&key(&mut r, KeyCode::Enter)));
	// The typed text: Esc, after some typing.
	let ups = self::ui("0.7/ui-ups.json");
	let mut r = Runner::default();
	r.run(&ups, "d", "w", "nut.command.eco", params(json!({"cmd": "outlet.1.load.off"})), None);
	typed(&mut r, "outlet");
	assert!(cancelled(&key(&mut r, KeyCode::Esc)));
	assert!(!r.modal());
}

#[test]
fn the_form_asks_what_the_widget_leaves_open_then_names_it() {
	let ui = ui("ui.json");
	let mut r = Runner::default();
	r.run(&ui, "d", "w", "mode", Map::new(), None);
	let screen = drawn(&mut r, 70, 30);
	// One choice: a list to pick from, its default chosen.
	assert!(screen.contains("● Desktop") && screen.contains("○ Server"), "{screen}");
	key(&mut r, KeyCode::Up);
	assert!(key(&mut r, KeyCode::Enter).is_empty());
	let screen = drawn(&mut r, 70, 30);
	assert!(screen.contains("Mode: Server?"), "{screen}");
	let fx = key(&mut r, KeyCode::Char('y'));
	assert_eq!(sends(&fx)[0].1.params, params(json!({"mode": "server"})));
}

#[test]
fn a_value_the_computer_didnt_take_is_said_on_its_field() {
	let ui = ui("ui.json");
	let mut r = Runner::default();
	// Fan speed has no confirm: the form, then the request at once.
	r.run(&ui, "d", "w", "fan", Map::new(), Some("Fan speed".into()));
	key(&mut r, KeyCode::Right);
	let fx = key(&mut r, KeyCode::Enter);
	let (id, req) = sends(&fx).pop().expect("sent");
	assert_eq!(req.params, params(json!({"speed": 55})));
	let fx = r.answer(id, Err(refused(400, "bad_param", Some("speed"))), Some(&ui));
	assert!(fx.is_empty() && r.modal(), "{fx:?}");
	let screen = drawn(&mut r, 70, 30);
	assert!(screen.contains("The computer didn’t take this value"), "{screen}");
	// Sent again only by the person.
	let fx = key(&mut r, KeyCode::Enter);
	assert_eq!(sends(&fx).len(), 1);
	// A parameter the form didn't ask: the words, and the end.
	let fx = r.answer(sends(&fx)[0].0, Err(refused(400, "bad_param", Some("other"))), Some(&ui));
	assert_eq!(ends(&fx).len(), 1);
	assert!(matches!(&ends(&fx)[0], ActionEnd::Failed(w) if w.contains("“other”")));
}

#[test]
fn a_typed_command_carries_its_text() {
	// fixtures/0.7/action-request-typed.json: the request a station's command typed in makes.
	let ups = ui("0.7/ui-ups.json");
	let want: Value = serde_json::from_str(&fixture("0.7/action-request-typed.json")).expect("json");
	let mut r = Runner::default();
	let fx = r.run(
		&ups,
		"ups.eco",
		"ups.eco/switches/outlet.eco.1",
		"nut.command.eco",
		params(json!({"cmd": "outlet.1.load.off"})),
		Some("AC outlets, group 1: Turn off AC outlets, group 1".into()),
	);
	assert!(fx.is_empty());
	let screen = drawn(&mut r, 70, 30);
	assert!(screen.contains("Type the command to run it"), "{screen}");
	assert!(screen.contains("Type “outlet.1.load.off” to run it."), "{screen}");
	// Enter on another text sends nothing, and says so.
	typed(&mut r, "outlet.1.load.of");
	assert!(sends(&key(&mut r, KeyCode::Enter)).is_empty());
	assert!(drawn(&mut r, 70, 30).contains("type it exactly"));
	// Exactly: case and spaces count.
	typed(&mut r, "F");
	assert!(sends(&key(&mut r, KeyCode::Enter)).is_empty());
	key(&mut r, KeyCode::Backspace);
	let fx = typed(&mut r, "f");
	assert!(fx.is_empty());
	let fx = key(&mut r, KeyCode::Enter);
	let (_, req) = sends(&fx).pop().expect("sent");
	assert_eq!(serde_json::to_value(&req).expect("json"), want);
	// Typed whatever `confirm` says: the question isn't asked as well.
	assert!(!r.modal() || drawn(&mut r, 70, 30).contains("Running…"));
	// Another outlet is asked as any action is.
	let mut r = Runner::default();
	r.run(&ups, "d", "w", "nut.command.eco", params(json!({"cmd": "outlet.2.load.off"})), None);
	assert!(drawn(&mut r, 70, 30).contains("[ Cancel ]"));
	assert!(!drawn(&mut r, 70, 30).contains("Type"));
}

#[test]
fn a_monitor_turned_off_is_typed_and_asked_again_when_the_computer_says() {
	let displays = ui("0.10/ui-displays.json");
	let want: Value = serde_json::from_str(&fixture("0.10/action-display-typed.json")).expect("json");
	let answers: Value = serde_json::from_str(&fixture("0.10/actions-displays.json")).expect("json");
	let body = |name: &str| answers[name]["body"].clone();
	// DP-1's off carries its name to type.
	let mut r = Runner::default();
	r.run(
		&displays,
		"control",
		"t",
		"display.output.DP-1",
		params(json!({"state": "off"})),
		Some("DP-1: Off".into()),
	);
	assert!(drawn(&mut r, 70, 30).contains("Type the monitor’s name"));
	typed(&mut r, "DP-1");
	let fx = key(&mut r, KeyCode::Enter);
	let (id, req) = sends(&fx).pop().expect("sent");
	assert_eq!(serde_json::to_value(&req).expect("json"), want);
	let fx = r.answer(id, Ok(body("done")), Some(&displays));
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Done(_)]));
	// A monitor's "done" is its effect: nothing said.
	assert!(toasts(&fx).is_empty());

	// eDP-1's off has none: asked as any, then the computer says it is the last screen.
	let mut r = Runner::default();
	r.run(
		&displays,
		"control",
		"t",
		"display.output.eDP-1",
		params(json!({"state": "off"})),
		Some("eDP-1: Off".into()),
	);
	let screen = drawn(&mut r, 70, 30);
	assert!(screen.contains("eDP-1: Off?"), "{screen}");
	let fx = key(&mut r, KeyCode::Char('y'));
	let (id, req) = sends(&fx).pop().expect("sent");
	assert_eq!(req.confirm_text, None);
	let fx = r.answer(id, Err(refused(403, "confirm_required", Some("DP-1"))), Some(&displays));
	// Not sent again by itself: the text is asked first.
	assert!(sends(&fx).is_empty() && ends(&fx).is_empty() && r.modal());
	assert!(drawn(&mut r, 70, 30).contains("Type “DP-1” to go on."));
	assert!(sends(&key(&mut r, KeyCode::Enter)).is_empty());
	typed(&mut r, "DP-1");
	let fx = key(&mut r, KeyCode::Enter);
	let (id2, req) = sends(&fx).pop().expect("sent again");
	assert_eq!(req.confirm_text.as_deref(), Some("DP-1"));
	assert_eq!(id2, id);
	// Asked once: a second refusal ends it, in words, and `ui` is read again.
	let fx = r.answer(id, Err(refused(403, "confirm_required", Some("HDMI-A-1"))), Some(&displays));
	assert!(sends(&fx).is_empty());
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Failed(w)] if w.contains("“HDMI-A-1”")));
	assert!(fx.iter().any(|e| matches!(e, Effect::RefreshUi)));
	assert!(!r.modal());

	// Every other answer of the fixture, in words.
	for name in ["not_applied", "waiting_for_a_screen", "gone", "not_allowed"] {
		let mut r = Runner::default();
		r.run(&displays, "c", "t", "display.brightness.DP-1", params(json!({"level": 40})), None);
		let a = &answers[name];
		let e = refused(
			a["status"].as_u64().expect("status") as u16,
			a["body"]["error"].as_str().expect("error"),
			a["body"]["message"].as_str(),
		);
		let fx = r.answer(1, Err(e), Some(&displays));
		match ends(&fx).as_slice() {
			[ActionEnd::Failed(w)] => assert!(!w.contains('_'), "{name}: {w}"),
			other => panic!("{name}: {other:?}"),
		}
		assert!(toasts(&fx).iter().all(|(_, loud)| *loud));
	}
}

#[test]
fn one_request_at_a_time_for_each_widgets_action() {
	let ui = ui("ui.json");
	let mut r = Runner::default();
	let fx = r.run(&ui, "d", "w", "fan", params(json!({"speed": 50})), None);
	let (id, _) = sends(&fx).pop().expect("sent");
	// Pressed again while it runs: told so, not sent.
	let fx = r.run(&ui, "d", "w", "fan", params(json!({"speed": 50})), None);
	assert!(sends(&fx).is_empty());
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Failed(w)] if w == "Still running"));
	// Another widget, or another action, may.
	assert_eq!(sends(&r.run(&ui, "d", "w2", "fan", params(json!({"speed": 50})), None)).len(), 1);
	assert_eq!(r.running(), 2);
	// No answer, no second request: a network failure ends it, in words, and nothing is sent again.
	let fx = r.answer(id, Err(Error::Unreachable("connection refused".into())), Some(&ui));
	assert!(sends(&fx).is_empty());
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Failed(w)] if w.contains("connection refused")));
	assert_eq!(r.running(), 1);
}

#[test]
fn a_dialog_that_asks_waits_for_the_one_in_front() {
	let displays = ui("0.10/ui-displays.json");
	let mut r = Runner::default();
	// A runs behind (no dialog), B asks.
	let fx = r.run(&displays, "c", "a", "display.brightness.DP-1", params(json!({"level": 40})), None);
	let (a, _) = sends(&fx).pop().expect("sent");
	assert!(!r.modal());
	r.run(
		&displays,
		"c",
		"b",
		"display.output.eDP-1",
		params(json!({"state": "on"})),
		Some("eDP-1: On".into()),
	);
	assert!(drawn(&mut r, 70, 30).contains("eDP-1: On?"));
	// A's computer asks for a text meanwhile: B stays in front until it is answered.
	r.answer(a, Err(refused(403, "confirm_required", Some("DP-1"))), Some(&displays));
	assert!(drawn(&mut r, 70, 30).contains("eDP-1: On?"));
	assert!(cancelled(&key(&mut r, KeyCode::Esc)));
	assert!(drawn(&mut r, 70, 30).contains("Type “DP-1”"));
	assert!(cancelled(&key(&mut r, KeyCode::Esc)));
	assert!(!r.modal());
}

#[test]
fn control_off_or_an_action_gone_runs_nothing() {
	let mut ui = ui("ui.json");
	ui.control.enabled = false;
	ui.control.off_reason = Some("held_off".into());
	let mut r = Runner::default();
	let fx = r.run(&ui, "d", "w", "backup", Map::new(), None);
	assert!(sends(&fx).is_empty() && !r.modal());
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Failed(w)] if w.contains("elamond control on")));
	let ui = self::ui("ui.json");
	let fx = r.run(&ui, "d", "w", "nope", Map::new(), None);
	assert!(sends(&fx).is_empty() && !r.modal());
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Failed(_)]));
	// The computer turned it off since: its words, with why, and `ui` read again.
	let fx = r.run(&ui, "d", "w", "fan", params(json!({"speed": 50})), None);
	let (id, _) = sends(&fx).pop().expect("sent");
	let mut off = ui.clone();
	off.control.enabled = false;
	off.control.off_reason = Some("settings_unreadable".into());
	let fx = r.answer(id, Err(refused(403, "control_disabled", None)), Some(&off));
	assert!(matches!(ends(&fx).as_slice(), [ActionEnd::Failed(w)] if w.contains("elamond check")));
	assert!(fx.iter().any(|e| matches!(e, Effect::RefreshUi)));
}

#[test]
fn unlock_is_never_mentioned() {
	// `backup` unlocks the phone first: a terminal has nothing to unlock, and says nothing of it.
	let ui = ui("ui.json");
	assert!(ui.action("backup").is_some_and(|a| a.unlock));
	let mut r = Runner::default();
	r.run(&ui, "d", "w", "backup", Map::new(), None);
	let screen = drawn(&mut r, 120, 40).to_lowercase();
	assert!(!screen.contains("unlock") && !screen.contains("lock"), "{screen}");
}

#[test]
fn every_dialog_fits_40x12() {
	let mut ui = ui("ui-default.json");
	// The fixture's computer has control off: on, to ask.
	ui.control.enabled = true;
	let ups = self::ui("0.7/ui-ups.json");
	let mut cases: Vec<Runner> = Vec::new();
	let mut r = Runner::default();
	// Every kind of field at once.
	let mut wide = ui.clone();
	let mut a = wide.action("process.signal").cloned().expect("signal");
	a.id = "everything".into();
	a.confirm = true;
	a.params.extend(
		ups.action("nut.set.eco.experimental.battery.charge.max")
			.expect("range")
			.params
			.clone(),
	);
	a.params.extend(ui.action("media.seek").expect("seek").params.clone());
	a.params
		.push(serde_json::from_value(json!({"id": "verify", "kind": "bool", "label": "Verify"})).expect("bool"));
	wide.actions.push(a);
	r.run(
		&wide,
		"d",
		"w",
		"everything",
		Map::new(),
		Some("Everything at once, named at some length".into()),
	);
	cases.push(r);
	let mut r = Runner::default();
	r.run(&ui, "d", "w", "power.poweroff", Map::new(), Some("Shut down".into()));
	cases.push(r);
	let mut r = Runner::default();
	r.run(&ups, "d", "w", "nut.command.eco", params(json!({"cmd": "outlet.1.load.off"})), None);
	typed(&mut r, "a long text typed in that is wrong");
	key(&mut r, KeyCode::Enter);
	cases.push(r);
	let mut r = Runner::default();
	r.show_output(
		"Chatty".into(),
		ActionResult::from_value(&json!({"ok": true, "exit_code": 2, "timed_out": false, "output": "x\n".repeat(300)})),
	);
	cases.push(r);
	for mut r in cases {
		for (w, h) in [(40u16, 12u16), (70, 30), (120, 40), (20, 6)] {
			let screen = drawn(&mut r, w, h);
			if w >= 40 {
				assert!(screen.contains("Cancel") || screen.contains("Esc closes"), "{w}x{h}:\n{screen}");
			}
		}
	}
}

#[test]
fn the_output_reads_through() {
	let mut r = Runner::default();
	let out: String = (1..=100).map(|i| format!("line {i}\n")).collect();
	r.show_output(
		"Chatty".into(),
		ActionResult::from_value(&json!({"ok": true, "exit_code": 0, "timed_out": false, "output": out})),
	);
	assert!(r.modal());
	let screen = drawn(&mut r, 70, 20);
	assert!(
		screen.contains("Chatty") && screen.contains("Done") && screen.contains("line 1 "),
		"{screen}"
	);
	assert!(screen.contains("1–14 of 100"), "{screen}");
	key(&mut r, KeyCode::End);
	let screen = drawn(&mut r, 70, 20);
	assert!(screen.contains("line 100") && screen.contains("87–100 of 100"), "{screen}");
	key(&mut r, KeyCode::PageUp);
	assert!(drawn(&mut r, 70, 20).contains("74–87 of 100"));
	key(&mut r, KeyCode::Esc);
	assert!(!r.modal());
	// None: said so.
	r.show_output(
		"Quiet".into(),
		ActionResult::from_value(&json!({"ok": true, "exit_code": 0, "timed_out": false, "output": ""})),
	);
	assert!(drawn(&mut r, 70, 20).contains("(no output)"));
	// Ctrl-C closes it too (the app quits on it only once nothing asks).
	r.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
	assert!(!r.modal());
}
