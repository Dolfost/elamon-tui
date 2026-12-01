//! What the flow says, in the page's words (strings.js, errors.js) and the app's where the page has
//! none (Errors.kt, `done()` in MachineViewModel.kt): the questions, how an action ended, why it
//! didn't run. Also what the computer said, made safe to draw: nothing it sends reaches the
//! terminal as a control character or an escape sequence.
use serde_json::{Map, Value};

use crate::net::Error;
use crate::proto::{Action, ActionResult, Param};

/// Between a widget's label and the value it sets: "Power profile: Performance".
pub const SEPARATOR: &str = ": ";

/// Codes after which the `ui` is read again: the role, control or the action changed on the
/// computer since it was read (the app's `UI_CHANGED`).
pub const UI_CHANGED: [&str; 5] = [
	"not_allowed",
	"control_disabled",
	"no_such_action",
	"confirm_required",
	"unauthorized",
];

/// The words power actions ask with, as the page's (`P.power*`), and whether they end what runs.
pub fn power(id: &str) -> Option<(&'static str, &'static str)> {
	Some(match id {
		"power.lock" => ("Lock the screen?", "Every session of this user is locked."),
		// The page says "The page loses…": this is a terminal.
		"power.suspend" => ("Put it to sleep?", "This client loses the connection until the computer wakes up."),
		"power.reboot" => ("Restart the computer?", "Unsaved work in open programs is lost."),
		"power.poweroff" => (
			"Shut down the computer?",
			"Unsaved work is lost, and only someone at the computer can turn it back on.",
		),
		_ => return None,
	})
}

/// Drawn in red, the question starting on Cancel: they end what runs.
pub fn danger(id: &str, params: &Map<String, Value>) -> bool {
	matches!(id, "power.poweroff" | "power.reboot")
		|| (id == "process.signal" && params.get("signal").and_then(Value::as_str) == Some("kill"))
}

/// What the question says under a signal's: the page's `signalQuitBody`, `signalKillBody`.
pub fn signal_body(kill: bool) -> &'static str {
	if kill {
		"It ends at once, without saving anything."
	} else {
		"It’s asked to close, the way a window’s close button would. Most programs save and exit."
	}
}

/// The typed confirmation's title, text and field, as the page's `typedDialog` chooses them: a
/// monitor's name, a command typed to run it, or another text.
pub fn typed(kind: &str, value: &str, text: &str) -> (&'static str, String, &'static str) {
	let text = clean(text);
	if kind == "display" {
		(
			"Type the monitor’s name",
			format!("No other screen shows a picture now. Type “{text}” to go on."),
			"Monitor",
		)
	} else if text == value {
		("Type the command to run it", format!("Type “{text}” to run it."), "Command")
	} else {
		("Type the text to go on", format!("Type “{text}” to go on."), "Text")
	}
}

/// Why nothing runs while control is off, and where it is turned on (the page's `controlOff*`),
/// short enough for the status line with the command whole.
pub fn control_off(reason: Option<&str>) -> &'static str {
	match reason {
		Some("held_off") => "Control is held off at the computer (elamond control on, there)",
		Some("settings_unreadable") => "Control is off: its settings don’t parse (elamond check, there)",
		_ => "Control is off: control = true in its settings turns it on",
	}
}

/// How a command ended, as the page's pill: done, its exit code, or timed out; and whether it
/// went well (`Some(true)`), badly (`Some(false)`), or timed out (none: a warning).
pub fn outcome(r: &ActionResult) -> (String, Option<bool>) {
	if r.timed_out == Some(true) {
		("Timed out".into(), None)
	} else {
		match r.exit_code {
			Some(code) if code != 0 => (format!("Exit {code}"), Some(false)),
			_ => ("Done".into(), Some(true)),
		}
	}
}

/// Whether an answer is a command's (how it ended, what it printed), not the service's own word:
/// a station's or a monitor's `{ "ok": true, "output": "done" }` says only that it was done.
pub fn prints(kind: &str, r: &ActionResult) -> bool {
	!matches!(kind, "nut" | "display") && (r.is_command() || r.output.is_some())
}

/// What the status line says once `action` ran with `params`; none where its effect shows by
/// itself (playback, the volume, the power profile, a monitor), as the app's `done()`. `said` is
/// what the question called it.
pub fn done(action: &Action, params: &Map<String, Value>, said: &str, r: &ActionResult) -> Option<(String, bool)> {
	if prints(&action.kind, r) {
		let (head, good) = outcome(r);
		let first = r
			.output
			.as_deref()
			.and_then(|o| o.lines().map(|l| clean(l).trim().to_owned()).find(|l| !l.is_empty()))
			.map(|l| format!(" · {l}"))
			.unwrap_or_default();
		return Some((format!("{said} · {head}{first}"), good != Some(true)));
	}
	let words = match action.id.as_str() {
		"power.lock" => "Locked",
		"power.poweroff" => "Shutting down",
		"power.reboot" => "Restarting",
		"power.suspend" => "Going to sleep",
		"process.signal" if params.get("signal").and_then(Value::as_str) == Some("kill") => "Killed",
		"process.signal" => "Asked to quit",
		"unit.start" => "Started",
		"unit.stop" => "Stopped",
		"unit.restart" => "Restarted",
		// A station's answer comes once it did it, which may take a while: said.
		_ if matches!(action.kind.as_str(), "actions" | "nut") => return Some((format!("{said} · done"), false)),
		_ => return None,
	};
	Some((words.into(), false))
}

/// What a `failed` says, where it is one of the service's own words rather than the system's
/// (protocol.md, "Errors"): the page's for the monitors and a timeout, this client's for the rest.
fn failed(said: &str) -> Option<&'static str> {
	Some(match said {
		"not_applied" => "The monitor didn’t change in time. Check it at the computer, or try again.",
		"waiting_for_a_screen" => "It turns on once a screen wakes up: no screen shows a picture now.",
		"timed_out" => "Timed out",
		"unknown_player" => "That player is gone",
		"no_value" => "Nothing was given to set",
		"no_track" => "The player has no track to do that in",
		"no_session" => "This user has no session on the computer to do it in",
		"no_system_bus" => "The service can’t reach the computer’s system bus (D-Bus)",
		"no_session_bus" => "The service can’t reach the user’s session bus (D-Bus), which media and the volume go through",
		"no_power_profiles" => "The computer has no power profiles (power-profiles-daemon) now",
		"volume_failed" => "The volume couldn’t be set",
		"mute_failed" => "The sound couldn’t be muted or unmuted",
		"unknown_action" | "unknown_operation" => "The computer doesn’t know how to do that",
		_ => return None,
	})
}

/// Why an action didn't run, in words: the page's by code, a failed command in the computer's own
/// words, and `control_disabled` with why control is off where the `ui` says (`off_reason`).
pub fn error(e: &Error, off_reason: Option<&str>) -> String {
	match e {
		Error::Api(a) => {
			let said = a.message.as_deref().map(clean).unwrap_or_default();
			match a.code.as_str() {
				"failed" if said.is_empty() => "It didn’t work".into(),
				"failed" => failed(&said).map(str::to_owned).unwrap_or(said),
				"control_disabled" => match off_reason {
					Some(_) => control_off(off_reason).into(),
					None => "Control is off on this computer".into(),
				},
				"not_allowed" => "This client’s role on the computer doesn’t allow that".into(),
				_ => e.words(),
			}
		}
		// The request went, and no answer came: whether it ran isn't known. (One that never left
		// says why it couldn't connect, and nothing ran.)
		Error::Unreachable(why) if why == "no answer in time" => {
			"No answer from the computer in time: it may still have run. Look before trying again.".into()
		}
		Error::Unreachable(why) if why.starts_with("error sending request") || why.starts_with("error decoding") => {
			"The connection went before the computer answered: it may have run. Look before trying again.".into()
		}
		_ => e.words(),
	}
}

/// A value of `p` as it reads: a choice by its label, a number with its unit, a switch yes or no
/// (the page's `valueWords`).
pub fn value(p: &Param, v: &Value) -> Option<String> {
	match p.kind.as_str() {
		"choice" => v
			.as_str()
			.map(|s| p.choice(s).map(|c| c.name().to_owned()).unwrap_or_else(|| s.to_owned())),
		"bool" => v.as_bool().map(|b| if b { "yes".into() } else { "no".into() }),
		"range" | "integer" | "number" => v.as_f64().map(|n| number(n, p.unit.as_deref())),
		_ => v.as_str().filter(|s| !s.is_empty()).map(str::to_owned),
	}
}

/// A number as a form says it: whole, else to the tenth, with its unit.
pub fn number(n: f64, unit: Option<&str>) -> String {
	let digits = if n.fract() == 0.0 { 0 } else { 1 };
	crate::format::with_unit(&crate::format::round(n, digits), unit)
}

/// `phrase` with the values given the asked parameters: "Mode: Fast"; several, each after its name
/// ("Backup: Target Disk, Verify yes"); as it is when none has a value to name.
pub fn phrase_with(phrase: &str, params: &[Param], values: &Map<String, Value>) -> String {
	let named: Vec<(&Param, String)> = params.iter().filter_map(|p| Some((p, value(p, values.get(&p.id)?)?))).collect();
	match named.as_slice() {
		[] => phrase.to_owned(),
		[(_, w)] if params.len() == 1 => format!("{phrase}{SEPARATOR}{w}"),
		_ => format!(
			"{phrase}{SEPARATOR}{}",
			named
				.iter()
				.map(|(p, w)| format!("{} {w}", p.name()))
				.collect::<Vec<_>>()
				.join(", ")
		),
	}
}

/// What asks before a switch sets `p` to `value`: its label and the choice ("DP-1: Off"), the label
/// alone where the choice is called the same, or isn't one (the page's `togglePhrase`).
pub fn toggle_phrase(label: &str, p: Option<&Param>, v: &Value) -> String {
	let Some(p) = p.filter(|p| p.kind == "choice") else {
		return label.to_owned();
	};
	match value(p, v) {
		Some(w) if !w.trim().eq_ignore_ascii_case(label.trim()) => format!("{label}{SEPARATOR}{w}"),
		_ => label.to_owned(),
	}
}

/// One line of what the computer said, safe to draw (one helper for the whole client).
pub use crate::format::clean;

/// What a command printed, line by line, safe to draw; carriage returns end nothing (a progress
/// line rewritten in place keeps its last text).
pub fn output_lines(output: &str) -> Vec<String> {
	let text = output.trim_end_matches(['\n', '\r']);
	if text.trim().is_empty() {
		return Vec::new();
	}
	text.split('\n')
		.map(|l| clean(l.rsplit('\r').find(|p| !p.is_empty()).unwrap_or("")))
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::net::client::ApiError;

	fn api(status: u16, code: &str, message: Option<&str>) -> Error {
		Error::Api(Box::new(ApiError {
			status,
			code: code.into(),
			message: message.map(str::to_owned),
		}))
	}

	#[test]
	fn every_error_an_action_can_get_has_words() {
		let text =
			std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/errors.json")).expect("errors.json");
		let all: Vec<Value> = serde_json::from_str(&text).expect("json");
		assert!(all.len() >= 31);
		for e in &all {
			let code = e["error"].as_str().expect("code");
			let status = e["status"].as_u64().expect("status") as u16;
			let words = error(&api(status, code, None), None);
			assert!(!words.is_empty(), "{code}");
			// Every code of the list has words of its own but those of the admin API (which an
			// action never answers): those say the code.
			let admin = matches!(
				code,
				"bad_name" | "bad_origin" | "admin_off" | "writes_off" | "read_only" | "at_computer" | "changed_on_disk" | "bad_settings"
			);
			assert_eq!(words.contains(code), admin, "{code}: {words}");
		}
		// The page's words for those an action gets.
		assert_eq!(error(&api(403, "control_disabled", None), None), "Control is off on this computer");
		assert!(error(&api(403, "control_disabled", None), Some("held_off")).contains("elamond control on"));
		assert!(error(&api(403, "control_disabled", None), Some("settings_unreadable")).contains("elamond check"));
		assert_eq!(
			error(&api(403, "not_allowed", None), None),
			"This client’s role on the computer doesn’t allow that"
		);
		assert_eq!(error(&api(403, "not_permitted", None), None), "The computer didn't allow that");
		assert_eq!(
			error(&api(404, "no_such_action", None), None),
			"The computer no longer offers that action, or can't do it now"
		);
		assert!(error(&api(409, "process_changed", None), None).starts_with("That process has ended or been replaced"));
		assert_eq!(
			error(&api(400, "bad_param", Some("speed")), None),
			"The computer didn't take the value of “speed”"
		);
		assert!(error(&api(403, "confirm_required", Some("DP-1")), None).contains("“DP-1”"));
	}

	#[test]
	fn a_failure_in_the_services_words_or_the_systems() {
		let f = |m: &str| error(&api(502, "failed", Some(m)), None);
		assert_eq!(error(&api(502, "failed", None), None), "It didn’t work");
		assert_eq!(f("timed_out"), "Timed out");
		assert!(f("not_applied").starts_with("The monitor didn’t change in time"));
		assert!(f("waiting_for_a_screen").starts_with("It turns on once a screen wakes up"));
		for code in [
			"unknown_player",
			"no_value",
			"no_track",
			"no_session",
			"no_system_bus",
			"no_session_bus",
			"no_power_profiles",
			"volume_failed",
			"mute_failed",
		] {
			assert!(!f(code).contains('_'), "{code}: {}", f(code));
		}
		// The system's own text, as it said it but safe to draw.
		assert_eq!(
			f("access denied\u{1b}[31m (check upsd.users)\u{7}"),
			"access denied (check upsd.users)"
		);
		assert_eq!(
			f("accepted by upsd but not confirmed by the station"),
			"accepted by upsd but not confirmed by the station"
		);
		// No answer in time: it may have run.
		assert!(error(&Error::Unreachable("no answer in time".into()), None).contains("may still have run"));
		assert!(error(&Error::Unreachable("connection refused".into()), None).contains("connection refused"));
		let cut = error(
			&Error::Unreachable("error sending request for url (https://127.0.0.1:1/api/v1/actions/x)".into()),
			None,
		);
		assert!(cut.contains("may have run") && !cut.contains("https://"), "{cut}");
	}

	#[test]
	fn the_fixtures_answers_in_words() {
		let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/0.10/actions-displays.json"))
			.expect("fixture");
		let all: serde_json::Map<String, Value> = serde_json::from_str(&text).expect("json");
		for (name, a) in &all {
			let status = a["status"].as_u64().expect("status") as u16;
			let body = &a["body"];
			if status == 200 {
				let r = ActionResult::from_value(body);
				assert!(r.ok && !prints("display", &r), "{name}");
				continue;
			}
			let e = api(
				status,
				body["error"].as_str().expect("error"),
				body.get("message").and_then(Value::as_str),
			);
			let words = error(&e, None);
			assert!(!words.contains('_') || name == "confirm_required", "{name}: {words}");
		}
	}

	#[test]
	fn how_it_ended() {
		let r = |v: Value| ActionResult::from_value(&v);
		assert_eq!(
			outcome(&r(serde_json::json!({"ok": true, "exit_code": 0, "timed_out": false}))),
			("Done".into(), Some(true))
		);
		assert_eq!(
			outcome(&r(serde_json::json!({"ok": true, "exit_code": 3, "timed_out": false}))),
			("Exit 3".into(), Some(false))
		);
		assert_eq!(
			outcome(&r(serde_json::json!({"ok": true, "exit_code": null, "timed_out": true}))),
			("Timed out".into(), None)
		);
		// A station's "done" is the service's word, not output.
		assert!(!prints("nut", &r(serde_json::json!({"ok": true, "output": "done"}))));
		assert!(prints(
			"actions",
			&r(serde_json::json!({"ok": true, "exit_code": 0, "timed_out": false, "output": ""}))
		));
	}

	#[test]
	fn what_is_said_once_it_ran() {
		let a = |id: &str, kind: &str| Action {
			id: id.into(),
			name: "Name".into(),
			kind: kind.into(),
			..Action::default()
		};
		let none = Map::new();
		let ok = ActionResult::from_value(&serde_json::json!({"ok": true}));
		let cmd =
			ActionResult::from_value(&serde_json::json!({"ok": true, "exit_code": 1, "timed_out": false, "output": "\n  oops\nmore"}));
		assert_eq!(
			done(&a("greet", "actions"), &none, "Greet", &cmd),
			Some(("Greet · Exit 1 · oops".into(), true))
		);
		assert_eq!(
			done(&a("nut.command.eco", "nut"), &none, "Eco", &ok),
			Some(("Eco · done".into(), false))
		);
		assert_eq!(
			done(&a("power.reboot", "power"), &none, "Restart", &ok),
			Some(("Restarting".into(), false))
		);
		assert_eq!(done(&a("volume.set", "media"), &none, "Volume", &ok), None);
		assert_eq!(done(&a("display.output.DP-1", "display"), &none, "DP-1", &ok), None);
	}

	#[test]
	fn what_the_form_gave_is_named() {
		let ui: crate::proto::Ui = serde_json::from_str(
			&std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/ui.json")).expect("ui.json"),
		)
		.expect("ui");
		let mode = ui.action("mode").expect("mode").params.clone();
		let fan = ui.action("fan").expect("fan").params.clone();
		let v = |pairs: &[(&str, Value)]| {
			pairs
				.iter()
				.map(|(k, v)| (k.to_string(), v.clone()))
				.collect::<Map<String, Value>>()
		};
		assert_eq!(phrase_with("Mode", &mode, &v(&[("mode", "server".into())])), "Mode: Server");
		assert_eq!(phrase_with("Fan speed", &fan, &v(&[("speed", 50.into())])), "Fan speed: 50%");
		let both: Vec<Param> = mode.iter().chain(fan.iter()).cloned().collect();
		assert_eq!(
			phrase_with("Run", &both, &v(&[("mode", "desktop".into()), ("speed", 25.into())])),
			"Run: Mode Desktop, Speed 25%"
		);
		assert_eq!(phrase_with("Mode", &mode, &Map::new()), "Mode");
	}

	#[test]
	fn a_toggle_names_the_choice_it_turns_to() {
		let ui: crate::proto::Ui = serde_json::from_str(
			&std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/0.10/ui-displays.json"))
				.expect("ui-displays.json"),
		)
		.expect("ui");
		let state = ui.action("display.output.DP-1").and_then(|a| a.param("state")).expect("state");
		assert_eq!(toggle_phrase("DP-1", Some(state), &"off".into()), "DP-1: Off");
		assert_eq!(toggle_phrase("DP-1", Some(state), &"on".into()), "DP-1: On");
		let profile = ui.action("profile.set").and_then(|a| a.param("profile")).expect("profile");
		assert_eq!(toggle_phrase("Power saver", Some(profile), &"power-saver".into()), "Power saver");
		assert_eq!(
			toggle_phrase("Power saver", Some(profile), &"balanced".into()),
			"Power saver: Balanced"
		);
		assert_eq!(toggle_phrase("Mute", None, &true.into()), "Mute");
	}

	#[test]
	fn what_a_command_printed_is_safe_to_draw() {
		assert_eq!(
			output_lines("a\tb\n\u{1b}[1;31mred\u{1b}[0m\r\n10%\r50%\r100%\n\n"),
			vec!["a   b", "red", "100%"]
		);
		assert_eq!(output_lines("  \n"), Vec::<String>::new());
		assert_eq!(clean("title\u{1b}]0;evil\u{7}x\u{202e}y"), "titlex y");
	}
}
