//! Every fixture of the protocol decodes into the type this client reads it as. The list is
//! exhaustive: a fixture added upstream fails here until it is given its shape (or said to be out
//! of this client's scope), so the two can't drift apart.
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::*;

fn root() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn read(rel: &str) -> Value {
	let text = std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
	serde_json::from_str(&text).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn ui(rel: &str) -> Ui {
	serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn data_line(rel: &str) -> Data {
	match Line::read(read(rel)) {
		Line::Data(d) => d,
		other => panic!("{rel}: not a data line: {other:?}"),
	}
}

/// What each fixture is, by its path under fixtures/.
fn check(rel: &str) {
	let name = rel.rsplit('/').next().unwrap_or(rel);
	match rel {
		// The settings the JSON fixtures are made from, the service's own files, the formats
		// (tested by format.rs), the admin API and the editor (out of this client's scope).
		_ if name.ends_with(".toml") || name == "UPSTREAM" => {}
		"0.9/events.jsonl" | "0.9/ntfy.json" | "formats.json" => {}
		// Read where what they hold is worked out: graph.rs (the names of ranges), draw/math.rs (a
		// chart's scale). The zoom's arithmetic is the page's and the app's: this client doesn't zoom.
		"range-names.json" | "chart-range.json" | "zoom.json" => {
			read(rel);
		}
		_ if name.starts_with("admin-") || name.starts_with("editor") => {
			read(rel);
		}
		_ if name.starts_with("ui") && name.ends_with(".json") => {
			let u = ui(rel);
			assert!(!u.version.is_empty(), "{rel}: version");
			assert!(!u.dashboards.is_empty(), "{rel}: dashboards");
			for d in &u.dashboards {
				for w in d.all_widgets() {
					assert!(!w.id.is_empty() && !w.kind.is_empty(), "{rel}: a widget without id or type");
				}
			}
		}
		_ if name.starts_with("hello") => {
			let h: Hello = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert_eq!(h.api, API, "{rel}");
			assert_eq!(h.id.len(), 32, "{rel}");
		}
		"pair.json" => {
			let p: PairAnswer = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert_eq!(p.token, "token");
			assert_eq!(p.endpoints.len(), 4);
		}
		"pair-request.json" => {
			let p: PairRequest = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert_eq!(p.previous.map(|x| x.client_id).as_deref(), Some("0123abcd"));
		}
		"0.11/pair-web.json" => {
			let v = read(rel);
			let p: PairAnswer = serde_json::from_value(v["response"]["body"].clone()).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert_eq!(p.client_id, "89abcdef");
			let e: ErrorBody = serde_json::from_value(v["bad_origin"]["body"].clone()).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert_eq!(e.error, "bad_origin");
		}
		"errors.json" => {
			let all = read(rel);
			let list = all.as_array().unwrap_or_else(|| panic!("{rel}: not a list"));
			assert!(list.len() > 20);
			for e in list {
				let b: ErrorBody = serde_json::from_value(e.clone()).unwrap_or_else(|x| panic!("{rel}: {x}"));
				assert!(!b.error.is_empty());
			}
		}
		_ if name.starts_with("action-request") || name.starts_with("action-display") => {
			let r: ActionRequest = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert!(!r.params.is_empty(), "{rel}");
		}
		"action-result.json" => {
			let r = ActionResult::from_value(&read(rel));
			assert!(r.ok && r.is_command());
			assert_eq!(r.exit_code, Some(0));
		}
		"0.10/actions-displays.json" => {
			let all = read(rel);
			let cases = all.as_object().unwrap_or_else(|| panic!("{rel}: not an object"));
			for (case, c) in cases {
				let status = c["status"].as_u64().unwrap_or(0);
				if status == 200 {
					assert!(ActionResult::from_value(&c["body"]).ok, "{rel} {case}");
				} else {
					let b: ErrorBody = serde_json::from_value(c["body"].clone()).unwrap_or_else(|e| panic!("{rel} {case}: {e}"));
					assert!(!b.error.is_empty(), "{rel} {case}");
				}
			}
		}
		"stream-open.json" => match Line::read(read(rel)) {
			Line::Open { stream, ui } => {
				assert_eq!(stream, "s1a2b3c4");
				assert_eq!(ui.as_deref(), Some("b822fda4c6e273d8"));
			}
			other => panic!("{rel}: {other:?}"),
		},
		"stream-ui.json" => match Line::read(read(rel)) {
			Line::Ui { ui, endpoints } => {
				assert_eq!(ui, "23f29e9f674fb397");
				assert_eq!(endpoints.len(), 4);
			}
			other => panic!("{rel}: {other:?}"),
		},
		_ if name.starts_with("stream-") => {
			let d = data_line(rel);
			assert!(!d.widgets.is_empty(), "{rel}");
			assert!(d.t > 0, "{rel}");
		}
		"0.10/snapshot-widget.json" => {
			let d = Data::from_value(read(rel)).unwrap_or_else(|| panic!("{rel}: not a snapshot"));
			assert_eq!(d.dashboard, "phone");
		}
		_ if name.starts_with("subscribe") => {
			let c: StreamChange = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert!(!c.is_empty(), "{rel}");
		}
		_ if name.starts_with("history") => {
			let h: HistoryAnswer = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert!(!h.t.is_empty() || !h.segments.is_empty(), "{rel}");
		}
		_ if name.starts_with("log") => {
			let l: LogAnswer = serde_json::from_value(read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
			assert!(!l.lines.is_empty(), "{rel}");
		}
		_ => panic!("fixtures/{rel}: no shape known for it; give it one in proto/tests.rs"),
	}
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
	let mut entries: Vec<_> = std::fs::read_dir(dir)
		.unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
		.flatten()
		.collect();
	entries.sort_by_key(|e| e.path());
	for e in entries {
		let p = e.path();
		if p.is_dir() {
			walk(&p, base, out);
		} else if let Ok(rel) = p.strip_prefix(base) {
			out.push(rel.to_string_lossy().into_owned());
		}
	}
}

#[test]
fn every_fixture_decodes() {
	let base = root();
	let mut all = Vec::new();
	walk(&base, &base, &mut all);
	assert!(all.len() > 40, "fixtures missing: {all:?}");
	for rel in &all {
		check(rel);
	}
}

#[test]
fn ui_reads_its_widgets_and_actions() {
	let u = ui("ui.json");
	assert_eq!(u.tab_ids(), vec!["home".to_string()]);
	assert_eq!(u.header.as_deref(), Some("header"));
	assert!(u.control_on());
	assert!(u.profile.confirm_actions);
	let home = u.dashboard("home").expect("home");
	let power = home.widgets.iter().find(|w| w.id == "home/power").expect("group");
	assert_eq!(power.kind, "group");
	assert_eq!(power.widgets.len(), 2);
	assert_eq!(power.collapsed(), Some(false));
	let cpu = &home.widgets[0];
	assert_eq!((cpu.kind.as_str(), cpu.span, cpu.open.as_deref()), ("gauge", 2, Some("detail")));
	assert!(cpu.has_caption());
	assert_eq!(cpu.num("max"), Some(100.0));
	let backup = home.widgets.iter().find(|w| w.id == "home/backup").expect("button");
	assert_eq!(backup.params().get("verify"), Some(&Value::Bool(true)));
	let signal = u.action("process.signal").expect("signal");
	assert_eq!(signal.params.len(), 3);
	assert!(signal.param("start").is_some_and(|p| p.optional));
	let fan = u.action("fan").and_then(|a| a.param("speed")).expect("fan");
	assert_eq!((fan.min, fan.max, fan.step), (Some(0.0), Some(100.0), Some(5.0)));
}

#[test]
fn a_widget_or_action_it_cannot_read_never_takes_the_ui_down() {
	let mut v = read("ui.json");
	let widgets = v["dashboards"][0]["widgets"].as_array_mut().expect("widgets");
	widgets.push(serde_json::json!({ "id": "home/new", "type": "hologram", "span": 9, "depth": [1, 2] }));
	widgets.push(serde_json::json!("not even an object"));
	v["actions"]
		.as_array_mut()
		.expect("actions")
		.push(serde_json::json!({ "id": 7, "params": "?" }));
	v["actions"][0]["params"] = serde_json::json!([{ "id": "x", "kind": "colour", "palette": true }, 12]);
	v["some_new_key"] = serde_json::json!({ "a": 1 });
	let u: Ui = serde_json::from_value(v).expect("decodes");
	let home = u.dashboard("home").expect("home");
	let new = home.widgets.iter().find(|w| w.id == "home/new").expect("kept");
	assert_eq!((new.kind.as_str(), new.span), ("hologram", 4));
	assert_eq!(u.actions.len(), 17);
	assert_eq!(u.actions[0].params.len(), 1);
	assert_eq!(u.actions[0].params[0].kind, "colour");
}

#[test]
fn data_lines_carry_states_and_history() {
	let d = data_line("stream-data.json");
	assert_eq!(d.dashboard, "home");
	let net = d.history_of("home/net").expect("history");
	assert_eq!(net.t.len(), 2);
	assert_eq!(net.v[1], vec![Some(10.5), Some(20.5)]);
	let temp = d.history_of("home/temp").expect("history");
	assert_eq!(temp.v[0], vec![Some(50.0), None]);
	let s = State(&d.widgets["home/memory"]);
	assert_eq!((s.num(), s.max(), s.level()), (Some(8e9), Some(16e9), Some("normal")));
	assert_eq!(s.caption(), Some("7.45 GiB of 14.9 GiB"));
	let battery = State(&d.widgets["home/battery"]);
	assert_eq!(battery.text(), Some("On battery"));
	let disks = State(&d.widgets["home/disks"]).rows();
	assert_eq!(disks[0].key, "root");
	assert_eq!(disks[0].f["mount"], "/");
	let media = State(&d.widgets["home/media"]);
	assert_eq!(media.players()[0].status, "Playing");
	assert_eq!(media.volume(), Some((75.0, false)));
	assert!(State(&d.widgets["home/mute"]).enabled());
	let facts = State(&d.widgets["home/facts"]).items();
	assert_eq!(facts[2].text(), Some("8 cores · 12 threads"));
	let log = data_line("0.8/stream-log-next.json");
	let s = State(&log.widgets["journal/system"]);
	assert_eq!((s.lines().len(), s.more(), s.reset()), (2, 12, false));
	let ups = data_line("0.7/stream-ups.json");
	assert_eq!(State(&ups.widgets["ups.eco/power"]).segments().len(), 5);
}

#[test]
fn a_stream_change_writes_only_what_it_asks() {
	let mut c = StreamChange {
		dashboard: Some("cpu".into()),
		..Default::default()
	};
	assert_eq!(serde_json::to_value(&c).ok(), Some(serde_json::json!({ "dashboard": "cpu" })));
	c.sort.insert("processes/table".into(), None);
	c.log.insert(
		"journal/system".into(),
		Some(LogFilter {
			level: "error".into(),
			search: None,
		}),
	);
	assert_eq!(
		serde_json::to_value(&c).ok(),
		Some(
			serde_json::json!({ "dashboard": "cpu", "sort": { "processes/table": null }, "log": { "journal/system": { "level": "error" } } })
		)
	);
}
