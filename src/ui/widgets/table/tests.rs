//! The table: its rows' logic (search, order, bars, parameters, links), how its columns fit, and
//! renders of the fixtures' tables into a buffer.
use std::collections::{BTreeMap, HashMap};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::{Value, json};

use super::rows::{bar_fractions, fill_params, is_web_link, link_url, order_desc, search, search_fields};
use super::*;
use crate::app::page::World;
use crate::proto::{LogFilter, Ui};
use crate::store::Choices;
use crate::theme::{Depth, Theme};

fn fixture(name: &str) -> Value {
	let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
	serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

/// What a view is given, kept here: a `ui`, states by widget, and the app's choices.
struct Env {
	ui: Ui,
	theme: Theme,
	states: HashMap<String, Value>,
	hists: HashMap<String, crate::app::hist::Hist>,
	choices: Choices,
	sort: BTreeMap<String, String>,
	log: BTreeMap<String, LogFilter>,
	viewport: u16,
	control_on: bool,
	/// The clock: each `press` a second after the one before, as a person presses keys.
	now: std::cell::Cell<i64>,
}

impl Env {
	fn new(ui: &str) -> Env {
		Env {
			ui: serde_json::from_value(fixture(ui)).expect("ui"),
			theme: Theme::new(Depth::None, false),
			states: HashMap::new(),
			hists: HashMap::new(),
			choices: Choices::none(),
			sort: BTreeMap::new(),
			log: BTreeMap::new(),
			viewport: 30,
			control_on: true,
			now: std::cell::Cell::new(1_700_000_010_000),
		}
	}

	fn widget(&self, id: &str) -> Widget {
		self.ui
			.dashboards
			.iter()
			.flat_map(|d| d.all_widgets())
			.find(|w| w.id == id)
			.cloned()
			.expect("widget")
	}

	fn world(&self) -> World<'_> {
		World {
			ui: &self.ui,
			theme: &self.theme,
			states: &self.states,
			hists: &self.hists,
			choices: &self.choices,
			sort_asked: &self.sort,
			log_asked: &self.log,
			opts: format::Opts::default(),
			control_on: self.control_on,
			live: true,
			now: self.now.get(),
			t: 1_700_000_010_000,
			viewport: self.viewport,
			layout: crate::arrange::Layout::default(),
		}
	}

	fn rows(&mut self, id: &str, rows: Value) {
		self.states
			.insert(id.into(), json!({ "rows": rows, "total": rows.as_array().map_or(0, Vec::len) }));
	}
}

fn key(code: KeyCode) -> KeyEvent {
	KeyEvent::new(code, KeyModifiers::NONE)
}

/// A `data` line came with the states as they are now (the app tells each view so).
fn line(t: &mut Table, env: &Env, w: &Widget) {
	let world = env.world();
	t.data(&world.cx(w, false));
}

fn press(t: &mut Table, env: &Env, w: &Widget, code: KeyCode) -> Outcome {
	env.now.set(env.now.get() + 1_000);
	let world = env.world();
	t.key(&world.cx(w, false), key(code))
}

/// Draws the table at `width`, as tall as it asks; its text row by row.
fn draw(t: &mut Table, env: &Env, w: &Widget, width: u16, focused: bool) -> Vec<String> {
	let world = env.world();
	let cx = world.cx(w, false);
	let h = t.height(&cx, width).max(1);
	let area = Rect::new(0, 0, width, h);
	let mut buf = Buffer::empty(area);
	t.render(&cx, area, &mut buf, focused);
	text(&buf)
}

fn text(buf: &Buffer) -> Vec<String> {
	let a = buf.area;
	(a.y..a.bottom())
		.map(|y| (a.x..a.right()).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
		.collect()
}

fn procs(n: usize) -> Value {
	Value::Array(
		(0..n)
			.map(|i| {
				json!({ "key": format!("{}", 100 + i), "level": "normal",
					"f": { "pid": 100 + i, "name": format!("proc{i}"), "cpu": (n - i) as f64, "mem": 1048576 * (i + 1),
						"cmd": format!("/usr/bin/proc{i} --flag"), "start": 1_700_000_000 + i } })
			})
			.collect(),
	)
}

fn row(v: Value) -> Row {
	serde_json::from_value(v).expect("row")
}

// ---- its rows ------------------------------------------------------------------------------------

#[test]
fn search_looks_in_the_fields_the_service_names_whatever_the_case() {
	let env = Env::new("ui.json");
	assert_eq!(search_fields(&env.widget("detail/procs")), ["name", "cmd"]);
	// Without `search_fields`: its text columns.
	assert_eq!(search_fields(&env.widget("home/links")), ["name", "up"]);
	let rows = vec![
		row(json!({ "key": "a", "f": { "name": "Firefox", "cmd": "/usr/bin/firefox" } })),
		row(json!({ "key": "b", "f": { "name": "bash", "cmd": "-bash" } })),
		row(json!({ "key": "c", "f": { "name": "cron", "pid": 42 } })),
		row(json!({ "key": "d", "f": { "name": "Xorg", "cmd": "/usr/bin/Xorg" } })),
	];
	let keys = |rs: Vec<Row>| rs.into_iter().map(|r| r.key).collect::<Vec<_>>();
	let fields = vec!["name".to_owned(), "cmd".to_owned()];
	assert_eq!(keys(search(rows.clone(), &fields, "USR/BIN")), ["a", "d"]);
	assert_eq!(keys(search(rows.clone(), &fields, "  ")), ["a", "b", "c", "d"]);
	// A number is searched as it is written.
	assert_eq!(keys(search(rows, &["pid".to_owned()], "4")), ["c"]);
}

#[test]
fn a_local_order_is_by_numbers_stable_the_missing_last_and_never_of_words() {
	let rows = vec![
		row(json!({ "key": "a", "f": { "name": "Firefox", "cpu": 3.5 } })),
		row(json!({ "key": "b", "f": { "name": "bash", "cpu": 12 } })),
		row(json!({ "key": "c", "f": { "name": "cron" } })),
		row(json!({ "key": "d", "f": { "name": "Xorg", "cpu": 3.5 } })),
	];
	let keys = |rs: &[Row]| rs.iter().map(|r| r.key.clone()).collect::<Vec<_>>();
	let mut by_cpu = rows.clone();
	order_desc(&mut by_cpu, "cpu");
	assert_eq!(keys(&by_cpu), ["b", "a", "d", "c"]);
	// Already in that order: as it was.
	let mut again = by_cpu.clone();
	order_desc(&mut again, "cpu");
	assert_eq!(keys(&again), keys(&by_cpu));
	let mut by_name = rows.clone();
	order_desc(&mut by_name, "name");
	assert_eq!(keys(&by_name), keys(&rows), "words stay in the service's order");
}

#[test]
fn bars_are_full_at_a_number_a_field_or_a_quarter_above_the_largest() {
	let r = |f: Value| row(json!({ "key": "x", "f": f }));
	assert_eq!(bar_fractions(&[r(json!({ "p": 50 }))], "p", &json!(100)), [Some(0.5)]);
	assert_eq!(
		bar_fractions(&[r(json!({ "p": 50, "crit": 200 }))], "p", &json!("crit")),
		[Some(0.25)]
	);
	assert_eq!(
		bar_fractions(&[r(json!({ "p": 50 })), r(json!({ "p": 100 }))], "p", &json!("top")),
		[Some(0.4), Some(0.8)]
	);
	assert_eq!(bar_fractions(&[r(json!({}))], "p", &json!(100)), [None]);
	assert_eq!(bar_fractions(&[r(json!({ "p": 500 }))], "p", &json!(100)), [Some(1.0)]);
	assert_eq!(bar_fractions(&[r(json!({ "p": 5 }))], "p", &json!("crit")), [None], "no such field");
}

#[test]
fn row_action_params_are_filled_from_the_row_as_the_values_they_are() {
	let template = json!({ "pid": "{pid}", "signal": "term", "start": "{start}", "gone": "{nothing}", "text": "{not a field}" });
	let r = json!({ "pid": 4242, "start": 1700000100, "name": "x" });
	let out = fill_params(template.as_object().expect("o"), r.as_object().expect("o"));
	assert_eq!(
		Value::Object(out),
		json!({ "pid": 4242, "signal": "term", "start": 1700000100, "text": "{not a field}" })
	);
}

#[test]
fn a_link_at_the_address_this_client_reaches_the_computer_by() {
	assert_eq!(link_url("http://{host}:8080", "192.0.2.10"), "http://192.0.2.10:8080");
	assert_eq!(
		link_url("localhost:8096/web", "desk.example.net"),
		"http://desk.example.net:8096/web"
	);
	assert_eq!(
		link_url("https://media.example.net/?h={host}", "desk.example.net"),
		"https://media.example.net/?h=desk.example.net"
	);
	assert_eq!(link_url("http://127.0.0.1:9000", "2001:db8::1"), "http://[2001:db8::1]:9000");
	assert_eq!(link_url("http://user@{host}:80", "192.0.2.10"), "http://user@192.0.2.10:80");
	assert!(is_web_link("http://192.0.2.10:8080/x"));
	assert!(!is_web_link("file:///etc/passwd"));
	assert!(!is_web_link("javascript://x"));
	assert!(!is_web_link("http://a b"));
	assert!(!is_web_link("http://:80"));
	assert!(is_web_link("https://[2001:db8::1]:8443/a?b=c&d=%20#e"));
	// Shown, not opened: what a browser would take somewhere else than it reads.
	assert!(!is_web_link("http://evil.example\\@good.example/"));
	assert!(!is_web_link("http://good.example@evil.example/"));
	assert!(!is_web_link("http://good.example\u{202e}/"));
	assert!(!is_web_link("http://gооgle.com/"));
	assert!(!is_web_link("http://x/\u{1b}]52;c;eA==\u{7}"));
}

// ---- drawn ---------------------------------------------------------------------------------------

#[test]
fn a_fixture_table_drawn_figures_right_aligned_with_a_bar() {
	let mut env = Env::new("ui.json");
	let data = fixture("stream-data-detail.json");
	env.states.insert("detail/procs".into(), data["widgets"]["detail/procs"].clone());
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	let end = |l: &str| l.trim_end_matches('│').trim_end().to_owned();
	// Wide: the search, the orders and how many on one line.
	let out = draw(&mut t, &env, &w, 100, false);
	assert!(
		out[1].contains("⌕ Search") && out[1].contains("Order") && out[1].contains(" CPU "),
		"{out:?}"
	);
	assert!(end(&out[1]).ends_with("1 in all"), "{out:?}");
	// Narrower: the orders under the search.
	let out = draw(&mut t, &env, &w, 60, false);
	assert_eq!(
		out,
		[
			"╭ ▣ Processes ─────────────────────────────────────────────╮",
			"│ ⌕ Search                                        1 in all │",
			"│ Order  CPU  Memory  Gpu  Disk                            │",
			"│                                   CPU             Memory │",
			"│ some                               4% █▏······   118 MiB │",
			"╰──────────────────────────────────────────────────────────╯",
		]
	);
}

#[test]
fn the_activity_time_is_in_milliseconds() {
	let env = Env::new("ui-default.json");
	let w = env.widget("activity/log");
	let t = Table::new(&w);
	let c = t.columns.iter().find(|c| c.field == "t").expect("t");
	let world = env.world();
	let cx = world.cx(&w, false);
	let r = row(json!({ "key": "1", "f": { "t": 1_700_000_000_000i64, "what": "power reboot" } }));
	assert_eq!(c.text(&cx, &r), Some(format::time(1_700_000_000.0, false)));
}

#[test]
fn the_choice_stays_on_its_row_as_rows_move_and_goes_to_its_place_when_it_leaves() {
	let mut env = Env::new("ui.json");
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	env.rows("detail/procs", procs(5));
	draw(&mut t, &env, &w, 60, true);
	press(&mut t, &env, &w, KeyCode::Down);
	press(&mut t, &env, &w, KeyCode::Down);
	draw(&mut t, &env, &w, 60, true);
	assert_eq!(t.selected.as_deref(), Some("102"));
	// The rows turn around: still 102.
	let mut turned = procs(5);
	if let Value::Array(a) = &mut turned {
		a.reverse();
	}
	env.rows("detail/procs", turned);
	line(&mut t, &env, &w);
	draw(&mut t, &env, &w, 60, true);
	assert_eq!(t.selected.as_deref(), Some("102"));
	// 102 ends: the row now where it was is chosen.
	let rest: Vec<Value> = procs(5)
		.as_array()
		.cloned()
		.unwrap_or_default()
		.into_iter()
		.filter(|r| r["key"] != "102")
		.collect();
	env.rows("detail/procs", Value::Array(rest));
	line(&mut t, &env, &w);
	draw(&mut t, &env, &w, 60, true);
	assert_eq!(t.selected.as_deref(), Some("103"));
	// ↑ at the first row is the app's (the focus moves up).
	for _ in 0..5 {
		press(&mut t, &env, &w, KeyCode::Up);
	}
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Up), Outcome::Ignored));
}

#[test]
fn a_search_narrows_the_rows_as_typed_and_esc_clears_it() {
	let mut env = Env::new("ui.json");
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	env.rows("detail/procs", procs(12));
	draw(&mut t, &env, &w, 60, true);
	press(&mut t, &env, &w, KeyCode::Char('/'));
	for c in "PROC1".chars() {
		press(&mut t, &env, &w, KeyCode::Char(c));
	}
	let out = draw(&mut t, &env, &w, 60, true);
	let names: Vec<&String> = out.iter().filter(|l| l.starts_with("│›proc") || l.starts_with("│ proc")).collect();
	assert_eq!(names.len(), 3, "proc1, proc10, proc11: {out:?}");
	assert!(out[1].contains("3 of 12"), "{out:?}");
	assert_eq!(t.selected.as_deref(), Some("101"), "the first found is chosen");
	// While typing, `q` and digits are the search's.
	press(&mut t, &env, &w, KeyCode::Char('q'));
	assert_eq!(t.search.text(), "PROC1q");
	press(&mut t, &env, &w, KeyCode::Esc);
	assert_eq!(t.search.text(), "");
	let out = draw(&mut t, &env, &w, 60, true);
	assert!(out[1].contains("12 in all"), "{out:?}");
}

#[test]
fn a_narrow_card_drops_the_least_kept_column_and_the_row_tells_it() {
	let mut env = Env::new("ui.json");
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	env.rows("detail/procs", procs(3));
	let out = draw(&mut t, &env, &w, 22, true);
	assert!(!out.iter().any(|l| l.contains("MiB")), "{out:?}");
	assert!(out.iter().any(|l| l.contains("proc0") && l.contains('%')), "the CPU stays: {out:?}");
	press(&mut t, &env, &w, KeyCode::Enter);
	let out = draw(&mut t, &env, &w, 22, true);
	assert!(out.iter().any(|l| l.contains("Memory") && l.contains("MiB")), "{out:?}");
	assert!(out.iter().any(|l| l.contains("Command")), "{out:?}");
	// Wide, all of them fit.
	let out = draw(&mut t, &env, &w, 80, false);
	assert!(out.iter().any(|l| l.contains("Memory")), "{out:?}");
}

#[test]
fn an_opened_row_shows_its_fields_and_its_action_runs_with_the_rows_values() {
	let mut env = Env::new("ui.json");
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	let data = fixture("stream-data-detail.json");
	env.states.insert("detail/procs".into(), data["widgets"]["detail/procs"].clone());
	draw(&mut t, &env, &w, 70, true);
	press(&mut t, &env, &w, KeyCode::Enter);
	let out = draw(&mut t, &env, &w, 70, true);
	assert!(
		out.iter().any(|l| l.contains("Command") && l.contains("/usr/bin/some --flag")),
		"{out:?}"
	);
	assert!(out.iter().any(|l| l.contains("a Quit")), "{out:?}");
	match press(&mut t, &env, &w, KeyCode::Char('a')) {
		Outcome::Cmd(Cmd::Run { action, params, phrase }) => {
			assert_eq!(action, "process.signal");
			assert_eq!(Value::Object(params), json!({ "pid": 4242, "signal": "term", "start": 1700000100 }));
			assert_eq!(phrase.as_deref(), Some("Quit some"));
		}
		o => panic!("{o:?}"),
	}
	// While it runs, another waits.
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Toast(_))));
	t.answer(
		&env.world().cx(&w, false),
		Answer::Action {
			action: "process.signal".into(),
			end: ActionEnd::Cancelled,
		},
	);
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Run { .. })));
	// The process ends: its last readings stay, said to be so; ← closes it.
	t.busy = None;
	env.rows("detail/procs", json!([]));
	line(&mut t, &env, &w);
	let out = draw(&mut t, &env, &w, 70, true);
	assert!(out.iter().any(|l| l.contains("No longer in the list")), "{out:?}");
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Toast(_))));
	press(&mut t, &env, &w, KeyCode::Left);
	let out = draw(&mut t, &env, &w, 70, true);
	assert!(out.iter().any(|l| l.contains("Nothing here right now")), "{out:?}");
	// Control off: said, not run.
	let data = fixture("stream-data-detail.json");
	env.states.insert("detail/procs".into(), data["widgets"]["detail/procs"].clone());
	line(&mut t, &env, &w);
	env.control_on = false;
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Toast(_))));
}

#[test]
fn several_actions_are_a_menu_and_one_that_opens_is_offered_where_its_dashboard_is() {
	let mut env = Env::new("0.8/ui-sources.json");
	let w = env.widget("control/links");
	let mut t = Table::new(&w);
	env.rows(
		"control/links",
		json!([
			{ "key": "example", "f": { "id": "example", "name": "Example", "url": "http://{host}:8080", "unit_state": "active" } },
			{ "key": "other", "f": { "id": "other", "name": "Other", "unit_state": "inactive" } }
		]),
	);
	draw(&mut t, &env, &w, 60, true);
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Consumed));
	let out = draw(&mut t, &env, &w, 60, true);
	assert!(
		out.iter().any(|l| l.contains("1 Restart")) && out.iter().any(|l| l.contains("2 Journal")),
		"{out:?}"
	);
	press(&mut t, &env, &w, KeyCode::Down);
	match press(&mut t, &env, &w, KeyCode::Enter) {
		Outcome::Cmd(Cmd::Open(d)) => assert_eq!(d, "unit_log.example"),
		o => panic!("{o:?}"),
	}
	// `o`: the row's link, as the app opens it.
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('o')), Outcome::Cmd(Cmd::Link(u)) if u == "http://{host}:8080"));
	// The other row has no dashboard of its own: its one action runs at once.
	press(&mut t, &env, &w, KeyCode::Down);
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Run { action, .. }) if action == "unit.restart"));
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('o')), Outcome::Ignored), "no link");
}

#[test]
fn a_key_held_down_acts_once_and_letters_with_ctrl_or_alt_never() {
	let mut env = Env::new("0.8/ui-sources.json");
	let w = env.widget("control/links");
	let mut t = Table::new(&w);
	env.rows(
		"control/links",
		json!([
			{ "key": "example", "f": { "id": "example", "name": "Example", "url": "http://{host}:8080", "unit_state": "active" } },
			{ "key": "other", "f": { "id": "other", "name": "Other", "unit_state": "inactive" } }
		]),
	);
	draw(&mut t, &env, &w, 60, true);
	// Held at `o`: one link opened, not one a repeat.
	let held = |t: &mut Table, env: &Env, code: KeyCode, ms: i64| {
		env.now.set(env.now.get() + ms);
		t.key(&env.world().cx(&w, false), key(code))
	};
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('o')), Outcome::Cmd(Cmd::Link(_))));
	for _ in 0..20 {
		assert!(matches!(held(&mut t, &env, KeyCode::Char('o'), 33), Outcome::Consumed));
	}
	// Alt-a (Esc then a, over ssh) and Ctrl-o are not the table's.
	let alt = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT);
	assert!(matches!(t.key(&env.world().cx(&w, false), alt), Outcome::Ignored));
	let ctrl = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
	assert!(matches!(t.key(&env.world().cx(&w, false), ctrl), Outcome::Ignored));
	// The menu: → moves nothing on to running.
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Consumed));
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Right), Outcome::Consumed));
	// Run by its number, the number held: once, and no tab switched by it after.
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('1')), Outcome::Cmd(Cmd::Run { .. })));
	for _ in 0..10 {
		assert!(matches!(held(&mut t, &env, KeyCode::Char('1'), 33), Outcome::Consumed));
	}
	// The connection drops while it runs: the others still wait for its answer, which frees them.
	t.clear();
	press(&mut t, &env, &w, KeyCode::Down);
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Toast(_))));
	t.answer(
		&env.world().cx(&w, false),
		Answer::Action {
			action: "unit.restart".into(),
			end: ActionEnd::Done(Default::default()),
		},
	);
	// Held through the answer: nothing until let go.
	assert!(matches!(held(&mut t, &env, KeyCode::Char('a'), 100), Outcome::Consumed));
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('a')), Outcome::Cmd(Cmd::Run { .. })));
}

#[test]
fn s_asks_the_stream_for_the_next_order_and_back_to_its_own_with_none() {
	let mut env = Env::new("ui.json");
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	env.rows("detail/procs", procs(3));
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('s')), Outcome::Cmd(Cmd::Sort(Some(f))) if f == "mem"));
	env.sort.insert("detail/procs".into(), "io".into());
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('s')), Outcome::Cmd(Cmd::Sort(None))));
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char('S')), Outcome::Cmd(Cmd::Sort(Some(f))) if f == "gpu"));
	// The order asked is shown chosen, and bridged here until the stream sends it.
	env.sort.insert("detail/procs".into(), "mem".into());
	let out = draw(&mut t, &env, &w, 60, false);
	let first = out.iter().position(|l| l.contains("proc")).expect("rows");
	assert!(out[first].contains("proc2"), "the most memory first: {out:?}");
}

#[test]
fn hidden_while_empty_loading_until_its_state_and_folded_as_remembered() {
	let mut env = Env::new("ui.json");
	let w = env.widget("home/disks");
	let mut t = Table::new(&w);
	let world = env.world();
	assert!(t.height(&world.cx(&w, false), 60) > 0, "loading");
	env.rows("home/disks", json!([]));
	line(&mut t, &env, &w);
	let world = env.world();
	assert_eq!(t.height(&world.cx(&w, false), 60), 0);
	// `collapsed`: folded at first, space unfolds it and remembers.
	env.rows(
		"home/disks",
		json!([{ "key": "root", "f": { "mount": "/", "available": 1e11, "percent": 80.0 } }]),
	);
	line(&mut t, &env, &w);
	let world = env.world();
	assert_eq!(t.height(&world.cx(&w, false), 60), 3);
	assert!(matches!(press(&mut t, &env, &w, KeyCode::Char(' ')), Outcome::Cmd(Cmd::Remember(n, Value::Bool(false))) if n == "folded"));
	let out = draw(&mut t, &env, &w, 60, false);
	assert!(out[0].contains("▾ Disks"), "{out:?}");
	assert!(out.iter().any(|l| l.contains("80%")), "{out:?}");
}

#[test]
fn a_table_that_is_all_of_its_dashboard_takes_the_screen_another_a_part() {
	let mut env = Env::new("ui-default.json");
	env.viewport = 36;
	let main = env.widget("processes/table");
	let part = env.widget("storage/top");
	env.rows("processes/table", procs(200));
	env.rows("storage/top", procs(200));
	let world = env.world();
	assert_eq!(Table::new(&main).height(&world.cx(&main, false), 100), 36);
	let h = Table::new(&part).height(&world.cx(&part, false), 100);
	assert!((8..=22).contains(&h), "{h}");
	// A few rows: as tall as they are.
	env.rows("storage/top", procs(2));
	let world = env.world();
	assert_eq!(
		Table::new(&part).height(&world.cx(&part, false), 100),
		2 + 2,
		"no heading: none of its columns has a label"
	);
}

#[test]
fn a_click_chooses_a_row_opens_it_the_second_time_and_picks_an_order() {
	let mut env = Env::new("ui.json");
	let w = env.widget("detail/procs");
	let mut t = Table::new(&w);
	env.rows("detail/procs", procs(4));
	let out = draw(&mut t, &env, &w, 100, true);
	let world = env.world();
	let cx = world.cx(&w, false);
	let y = out.iter().position(|l| l.contains("proc2")).expect("row") as u16;
	assert!(matches!(t.click(&cx, 10, y), Outcome::Consumed));
	assert_eq!(t.selected.as_deref(), Some("102"));
	assert!(t.opened.is_none());
	t.click(&cx, 10, y);
	assert_eq!(t.opened.as_ref().map(|r| r.key.as_str()), Some("102"));
	// The "Memory" chip of the orders.
	let x = out[1].find("Memory").map(|b| out[1][..b].chars().count()).expect("chip") as u16;
	assert!(matches!(t.click(&cx, x, 1), Outcome::Cmd(Cmd::Sort(Some(f))) if f == "mem"));
	// The search field: typing.
	t.click(&cx, 3, 1);
	assert!(t.search.typing);
	// An action of the opened row, by its label.
	let out = draw(&mut t, &env, &w, 100, true);
	let y = out.iter().position(|l| l.contains("a Quit")).expect("actions") as u16;
	let x = out[y as usize]
		.find("Quit")
		.map(|b| out[y as usize][..b].chars().count())
		.expect("Quit") as u16;
	let cx = world.cx(&w, false);
	assert!(matches!(t.click(&cx, x, y), Outcome::Cmd(Cmd::Run { action, .. }) if action == "process.signal"));
}

#[test]
fn the_wheel_scrolls_the_rows_while_they_go_on() {
	let mut env = Env::new("ui-default.json");
	env.viewport = 20;
	let w = env.widget("processes/table");
	let mut t = Table::new(&w);
	env.rows("processes/table", procs(50));
	let out = draw(&mut t, &env, &w, 60, false);
	assert!(out.iter().any(|l| l.contains("proc0 ")), "{out:?}");
	let world = env.world();
	assert!(matches!(t.wheel(&world.cx(&w, false), 5, 5, -3), Outcome::Ignored), "at the top");
	assert!(matches!(t.wheel(&world.cx(&w, false), 5, 5, 3), Outcome::Consumed));
	let out = draw(&mut t, &env, &w, 60, false);
	assert!(
		!out.iter().any(|l| l.contains("proc0 ")) && out.iter().any(|l| l.contains("proc3 ")),
		"{out:?}"
	);
	assert!(out.last().is_some_and(|l| l.contains("4–") && l.contains("of 50")), "{out:?}");
	for _ in 0..30 {
		t.wheel(&world.cx(&w, false), 5, 5, 3);
	}
	assert!(matches!(t.wheel(&world.cx(&w, false), 5, 5, 3), Outcome::Ignored), "at the end");
}

#[test]
fn a_view_made_anew_by_a_new_ui_keeps_its_search_and_rows_chosen_and_opened() {
	let mut env = Env::new("ui.json");
	// A widget of its own: no other test's view takes what this one keeps.
	let mut raw = env.widget("detail/procs").raw.clone();
	raw["id"] = json!("kept-test/table");
	let w = Widget::from_value(raw);
	env.rows("kept-test/table", procs(12));
	let mut t = Table::new(&w);
	draw(&mut t, &env, &w, 60, true);
	press(&mut t, &env, &w, KeyCode::Char('/'));
	press(&mut t, &env, &w, KeyCode::Char('1'));
	press(&mut t, &env, &w, KeyCode::Down);
	press(&mut t, &env, &w, KeyCode::Enter);
	press(&mut t, &env, &w, KeyCode::Enter);
	let before = draw(&mut t, &env, &w, 60, true);
	t.stash();
	let mut again = Table::new(&w);
	let after = draw(&mut again, &env, &w, 60, true);
	assert_eq!(after, before);
	assert_eq!(again.opened.as_ref().map(|r| r.key.as_str()), Some("110"));
}

#[test]
fn every_fixture_table_draws_at_any_width_without_leaving_its_area() {
	let data = fixture("stream-data.json");
	for name in ["ui.json", "ui-default.json", "0.8/ui-sources.json"] {
		let mut env = Env::new(name);
		for (k, v) in data["widgets"].as_object().cloned().unwrap_or_default() {
			env.states.insert(k, v);
		}
		let tables: Vec<Widget> = env
			.ui
			.dashboards
			.iter()
			.flat_map(|d| d.all_widgets())
			.filter(|w| w.kind == "table")
			.cloned()
			.collect();
		for w in tables {
			if !env.states.contains_key(&w.id) {
				env.rows(&w.id, procs(7));
			}
			for width in [6u16, 20, 40, 70, 120, 200] {
				let mut t = Table::new(&w);
				let world = env.world();
				let cx = world.cx(&w, false);
				let h = t.height(&cx, width);
				// Drawn inside a larger buffer: nothing outside its area.
				let outer = Rect::new(0, 0, width + 4, h + 4);
				let area = Rect::new(2, 2, width, h);
				let mut buf = Buffer::empty(outer);
				t.render(&cx, area, &mut buf, true);
				press(&mut t, &env, &w, KeyCode::Enter);
				t.render(&cx, area, &mut buf, true);
				for y in 0..outer.height {
					for x in 0..outer.width {
						if !area.contains((x, y).into()) {
							assert_eq!(buf[(x, y)].symbol(), " ", "{} at {width}: ({x},{y})", w.id);
						}
					}
				}
			}
		}
	}
}
