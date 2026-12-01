//! The log as a view: fixtures decoded and drawn, following and holding, paging older lines by
//! `/log`, the level and the search told to the stream (the search once typing rests).
use std::collections::{BTreeMap, HashMap};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::{Value, json};

use super::*;
use crate::app::page::World;
use crate::proto::{LogAnswer, LogFilter, Ui};
use crate::store::Choices;
use crate::theme::{Depth, Theme};

const NOW: i64 = 1_700_000_010_000;

fn fixture(name: &str) -> Value {
	let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
	serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

struct Env {
	ui: Ui,
	theme: Theme,
	states: HashMap<String, Value>,
	hists: HashMap<String, crate::app::hist::Hist>,
	choices: Choices,
	sort: BTreeMap<String, String>,
	log: BTreeMap<String, LogFilter>,
	viewport: u16,
	now: i64,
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
			viewport: 20,
			now: NOW,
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
			opts: crate::format::Opts::default(),
			control_on: true,
			live: true,
			now: self.now,
			t: self.now,
			viewport: self.viewport,
			layout: crate::arrange::Layout::default(),
		}
	}
}

/// A `data` line for the log `w` with state `s`.
fn feed(l: &mut Log, env: &Env, w: &Widget, s: &Value) -> Outcome {
	let world = env.world();
	let mut cx = world.cx(w, false);
	cx.state = Some(s);
	l.data(&cx)
}

/// The clock's tick (about twice a second), whether a line came or not.
fn tick(l: &mut Log, env: &Env, w: &Widget) -> Outcome {
	let world = env.world();
	l.tick(&world.cx(w, false))
}

fn press(l: &mut Log, env: &Env, w: &Widget, code: KeyCode) -> Outcome {
	let world = env.world();
	l.key(&world.cx(w, false), KeyEvent::new(code, KeyModifiers::NONE))
}

fn answer(l: &mut Log, env: &Env, w: &Widget, before: Option<i64>, result: Result<LogAnswer, String>) -> Outcome {
	let world = env.world();
	l.answer(&world.cx(w, false), Answer::Log { before, result })
}

fn draw(l: &mut Log, env: &Env, w: &Widget, width: u16, height: u16) -> Vec<String> {
	let world = env.world();
	let cx = world.cx(w, false);
	let area = Rect::new(0, 0, width, height);
	let mut buf = Buffer::empty(area);
	l.render(&cx, area, &mut buf, true);
	(0..height)
		.map(|y| (0..width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
		.collect()
}

/// `n` lines, `c` and `t` growing from `from`.
fn lines(from: i64, n: i64) -> Value {
	Value::Array(
		(from..from + n)
			.map(|i| json!({ "c": i * 1000, "t": NOW - 100_000 + i, "level": "info", "id": "app", "text": format!("line {i}") }))
			.collect(),
	)
}

#[test]
fn loading_until_its_first_state_then_its_lines_as_the_fixtures_have_them() {
	let mut env = Env::new("0.8/ui-sources.json");
	// Two days after the fixtures' lines: each says its day.
	env.now = NOW + 2 * 86_400_000;
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	let out = draw(&mut l, &env, &w, 80, 12);
	assert!(out.iter().any(|r| r.contains("Loading…")), "{out:?}");
	let first = fixture("0.8/stream-sources.json")["widgets"]["sources/app_log"].clone();
	feed(&mut l, &env, &w, &first);
	let next = fixture("0.8/stream-log-next.json")["widgets"]["journal/system"].clone();
	feed(&mut l, &env, &w, &next);
	let out = draw(&mut l, &env, &w, 80, 12);
	let at = |t: &str| out.iter().position(|r| r.contains(t)).unwrap_or_else(|| panic!("{t} in {out:?}"));
	assert!(
		out[1].contains("Level") && out[1].contains(" Info ") && out[1].contains("Search the journal"),
		"{out:?}"
	);
	let listening = at("Listening on port 8080");
	assert!(out[listening].contains("example"), "its program");
	assert!(out[listening].contains(&format::day(1699999990123)), "not today: its day too");
	assert!(at("… 12 more") > at("Request served in 12 ms"));
	assert!(at("Lost the connection") > at("… 12 more"));
	// Its level's mark beside an error.
	assert!(out[at("Lost the connection")].starts_with("│●"), "{out:?}");
}

#[test]
fn a_long_line_wraps_under_itself_and_x_puts_each_on_one_line() {
	let env = Env::new("0.8/ui-sources.json");
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	let long = "word ".repeat(30);
	feed(
		&mut l,
		&env,
		&w,
		&json!({ "lines": [{ "c": 1, "t": NOW, "id": "app", "text": format!("{long}\nsecond paragraph") }], "reset": true }),
	);
	let out = draw(&mut l, &env, &w, 50, 14);
	let first = out.iter().position(|r| r.contains("app word")).expect("first row");
	let clock = format::clock(NOW, false);
	assert!(out[first].contains(&clock), "today: the time alone");
	// The rows after it start under the text, after the time.
	let indent = 2 + clock.width() + 1;
	assert!(out[first + 1].chars().nth(indent).is_some_and(|c| c == 'w'), "{out:?}");
	assert!(out.iter().any(|r| r.contains("second paragraph")), "{out:?}");
	press(&mut l, &env, &w, KeyCode::Char('x'));
	let out = draw(&mut l, &env, &w, 50, 14);
	let rows: Vec<&String> = out.iter().filter(|r| r.contains("word")).collect();
	assert_eq!(rows.len(), 1, "{out:?}");
	assert!(rows[0].contains('…'), "{out:?}");
}

#[test]
fn it_follows_the_newest_and_holds_still_while_scrolled_up() {
	let env = Env::new("0.8/ui-sources.json");
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	feed(&mut l, &env, &w, &json!({ "lines": lines(0, 50), "reset": true }));
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(out.iter().any(|r| r.contains("line 49")), "the newest at the bottom: {out:?}");
	assert!(!out.iter().any(|r| r.contains("line 30")));
	press(&mut l, &env, &w, KeyCode::PageUp);
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(!out.iter().any(|r| r.contains("line 49")), "{out:?}");
	let shown: Vec<String> = out.clone();
	// New lines come: the window stays, and says how many are below.
	feed(&mut l, &env, &w, &json!({ "lines": lines(50, 5) }));
	let out = draw(&mut l, &env, &w, 60, 12);
	assert_eq!(out[2..10], shown[2..10]);
	assert!(out.last().is_some_and(|r| r.contains("↓ 12 newer")), "7 below and 5 new: {out:?}");
	// End: following again.
	press(&mut l, &env, &w, KeyCode::End);
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(out.iter().any(|r| r.contains("line 54")), "{out:?}");
	assert!(matches!(press(&mut l, &env, &w, KeyCode::Down), Outcome::Ignored), "at the bottom");
}

#[test]
fn scrolled_past_the_oldest_it_pages_back_until_the_start() {
	let env = Env::new("0.8/ui-sources.json");
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	feed(&mut l, &env, &w, &json!({ "lines": lines(100, 5), "reset": true }));
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(out.iter().any(|r| r.contains("Older lines load")), "{out:?}");
	// At the top already (the lines fit): ↑ asks for the page before the oldest.
	let ask = press(&mut l, &env, &w, KeyCode::Up);
	assert!(
		matches!(
			&ask,
			Outcome::Cmd(Cmd::Log {
				before: Some(100_000),
				level: None,
				search: None
			})
		),
		"{ask:?}"
	);
	assert!(draw(&mut l, &env, &w, 60, 12).iter().any(|r| r.contains("Loading older lines")));
	// Asked again meanwhile: nothing more.
	assert!(matches!(press(&mut l, &env, &w, KeyCode::Char('o')), Outcome::Consumed));
	let page: LogAnswer = serde_json::from_value(json!({ "lines": lines(90, 10), "before": 89_000 })).expect("page");
	answer(&mut l, &env, &w, Some(100_000), Ok(page));
	draw(&mut l, &env, &w, 60, 12);
	press(&mut l, &env, &w, KeyCode::Home);
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(out.iter().any(|r| r.contains("line 90")), "{out:?}");
	// The next page from where that one ended; an empty one looks on by itself while at the top.
	let ask = press(&mut l, &env, &w, KeyCode::Up);
	assert!(matches!(&ask, Outcome::Cmd(Cmd::Log { before: Some(89_000), .. })), "{ask:?}");
	let empty: LogAnswer = serde_json::from_value(json!({ "lines": [], "before": 50_000 })).expect("page");
	let again = answer(&mut l, &env, &w, Some(89_000), Ok(empty));
	assert!(matches!(&again, Outcome::Cmd(Cmd::Log { before: Some(50_000), .. })), "{again:?}");
	// A failure says why, and `o` tries again.
	answer(&mut l, &env, &w, Some(50_000), Err("Timed out".into()));
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(out.iter().any(|r| r.contains("Couldn’t load older lines: Timed out")), "{out:?}");
	assert!(matches!(
		press(&mut l, &env, &w, KeyCode::Char('o')),
		Outcome::Cmd(Cmd::Log { before: Some(50_000), .. })
	));
	let last: LogAnswer = serde_json::from_value(fixture("0.9/log-events.json")).expect("page");
	answer(&mut l, &env, &w, Some(50_000), Ok(last));
	draw(&mut l, &env, &w, 60, 12);
	press(&mut l, &env, &w, KeyCode::Home);
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(out.iter().any(|r| r.contains("Start of the journal")), "{out:?}");
	assert!(matches!(press(&mut l, &env, &w, KeyCode::Up), Outcome::Ignored), "nothing older");
}

#[test]
fn a_page_asked_before_the_lines_started_anew_is_late() {
	let env = Env::new("0.8/ui-sources.json");
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	feed(&mut l, &env, &w, &json!({ "lines": lines(100, 3), "reset": true }));
	draw(&mut l, &env, &w, 60, 12);
	assert!(matches!(press(&mut l, &env, &w, KeyCode::Up), Outcome::Cmd(Cmd::Log { .. })));
	feed(&mut l, &env, &w, &json!({ "lines": lines(200, 3), "reset": true }));
	let page: LogAnswer = serde_json::from_value(json!({ "lines": lines(90, 3), "before": 1 })).expect("page");
	assert!(matches!(answer(&mut l, &env, &w, Some(100_000), Ok(page)), Outcome::Ignored));
	let out = draw(&mut l, &env, &w, 60, 12);
	assert!(!out.iter().any(|r| r.contains("line 90")), "{out:?}");
}

#[test]
fn f_tells_the_stream_the_next_level_events_have_their_three() {
	let mut env = Env::new("0.8/ui-sources.json");
	let w = env.widget("journal/system");
	let mut l = Log::new(&w);
	let f = press(&mut l, &env, &w, KeyCode::Char('f'));
	assert!(
		matches!(&f, Outcome::Cmd(Cmd::LogFilter(Some(LogFilter { level, search: None }))) if level == "error"),
		"{f:?}"
	);
	// Back to its own: none.
	env.log.insert(
		"journal/system".into(),
		LogFilter {
			level: "notice".into(),
			search: None,
		},
	);
	assert!(matches!(
		press(&mut l, &env, &w, KeyCode::Char('f')),
		Outcome::Cmd(Cmd::LogFilter(None))
	));
	let env = Env::new("0.9/ui-events.json");
	let w = env.widget("events/events");
	let mut l = Log::new(&w);
	let f = press(&mut l, &env, &w, KeyCode::Char('f'));
	assert!(
		matches!(&f, Outcome::Cmd(Cmd::LogFilter(Some(LogFilter { level, .. }))) if level == "warning"),
		"{f:?}"
	);
	let out = draw(&mut l, &env, &w, 80, 10);
	assert!(out[1].contains(" Critical ") && !out[1].contains("Debug"), "{out:?}");
}

#[test]
fn the_search_is_told_once_typing_rests_and_at_once_on_enter() {
	let mut env = Env::new("0.8/ui-sources.json");
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	let state = json!({ "lines": lines(0, 3), "reset": true });
	feed(&mut l, &env, &w, &state);
	press(&mut l, &env, &w, KeyCode::Char('/'));
	for c in "time".chars() {
		assert!(matches!(press(&mut l, &env, &w, KeyCode::Char(c)), Outcome::Consumed));
	}
	let next = json!({ "lines": [] });
	env.now += 200;
	assert!(matches!(tick(&mut l, &env, &w), Outcome::Ignored), "still typing");
	env.now += 300;
	// Told by the clock, no line needed (one may be a minute away).
	let told = tick(&mut l, &env, &w);
	assert!(
		matches!(&told, Outcome::Cmd(Cmd::LogFilter(Some(LogFilter { level, search: Some(s) }))) if level == "info" && s == "time"),
		"{told:?}"
	);
	env.log.insert(
		"sources/app_log".into(),
		LogFilter {
			level: "info".into(),
			search: Some("time".into()),
		},
	);
	assert!(matches!(feed(&mut l, &env, &w, &next), Outcome::Ignored), "told once");
	assert!(matches!(tick(&mut l, &env, &w), Outcome::Ignored), "told once");
	// Enter tells at once; Esc clears it back to the log's own.
	press(&mut l, &env, &w, KeyCode::Char('o'));
	let told = press(&mut l, &env, &w, KeyCode::Enter);
	assert!(
		matches!(&told, Outcome::Cmd(Cmd::LogFilter(Some(LogFilter { search: Some(s), .. }))) if s == "timeo"),
		"{told:?}"
	);
	assert!(matches!(press(&mut l, &env, &w, KeyCode::Esc), Outcome::Cmd(Cmd::LogFilter(None))));
	// 100 characters at most.
	press(&mut l, &env, &w, KeyCode::Char('/'));
	for _ in 0..150 {
		press(&mut l, &env, &w, KeyCode::Char('x'));
	}
	assert_eq!(l.search.text().chars().count(), 100);
}

#[test]
fn the_events_fixture_drawn_with_their_rules_and_levels() {
	let mut env = Env::new("0.9/ui-events.json");
	env.now = 1_699_999_990_000;
	let w = env.widget("events/events");
	let mut l = Log::new(&w);
	let state = fixture("0.9/stream-events.json")["widgets"]["events/events"].clone();
	feed(&mut l, &env, &w, &state);
	let out = draw(&mut l, &env, &w, 72, 14);
	assert!(out[0].starts_with("╭ ◷ Events "), "the events' clock: {out:?}");
	assert!(out[1].contains(" Info  Warning  Critical "), "{out:?}");
	assert!(out[1].contains("Search the events"), "wide: on the same line: {out:?}");
	let at = |t: &str| out.iter().position(|r| r.contains(t)).unwrap_or_else(|| panic!("{t} in {out:?}"));
	assert!(out[at("The unit of web failed")].starts_with("│●") && out[at("The unit of web failed")].contains(" unit "));
	assert!(out[at("eco is on battery")].starts_with("│▲"));
	assert!(out[at("The backup is done")].starts_with("│ ") && out[at("The backup is done")].contains(" notify "));
	assert!(
		at("Disk data is 93% full") < at("eco: the power is back after 2 min"),
		"oldest first"
	);
}

#[test]
fn a_log_that_is_all_of_its_dashboard_takes_the_screen() {
	let mut env = Env::new("0.8/ui-sources.json");
	env.viewport = 33;
	let main = env.widget("journal/system");
	let part = env.widget("sources/app_log");
	let world = env.world();
	assert_eq!(Log::new(&main).height(&world.cx(&main, false), 80), 33);
	assert!(Log::new(&part).height(&world.cx(&part, false), 80) < 33);
}

#[test]
fn a_view_made_anew_by_a_new_ui_goes_on_with_the_lines_and_the_place() {
	let env = Env::new("0.8/ui-sources.json");
	// A widget of its own: no other test's view takes what this one keeps.
	let mut raw = env.widget("sources/app_log").raw.clone();
	raw["id"] = json!("kept-test/log");
	let w = Widget::from_value(raw);
	let mut l = Log::new(&w);
	feed(&mut l, &env, &w, &json!({ "lines": lines(0, 50), "reset": true }));
	draw(&mut l, &env, &w, 60, 12);
	press(&mut l, &env, &w, KeyCode::PageUp);
	let before = draw(&mut l, &env, &w, 60, 12);
	l.stash();
	let mut again = Log::new(&w);
	// The stream sends what came since, no reset: the lines held go on.
	feed(&mut again, &env, &w, &json!({ "lines": lines(50, 1) }));
	let after = draw(&mut again, &env, &w, 60, 12);
	assert_eq!(after[3..10], before[3..10], "{after:?}");
	assert!(after.last().is_some_and(|r| r.contains("newer")), "{after:?}");
}

#[test]
fn drawn_at_any_size_without_leaving_its_area() {
	let env = Env::new("0.8/ui-sources.json");
	let w = env.widget("sources/app_log");
	let mut l = Log::new(&w);
	feed(
		&mut l,
		&env,
		&w,
		&json!({ "lines": lines(0, 30), "reset": true, "note": "Only this user's journal: add the user to systemd-journal to read the system's." }),
	);
	for (width, height) in [(4u16, 3u16), (10, 5), (30, 8), (80, 20), (200, 50)] {
		let outer = Rect::new(0, 0, width + 4, height + 4);
		let area = Rect::new(2, 2, width, height);
		let mut buf = Buffer::empty(outer);
		let world = env.world();
		l.render(&world.cx(&w, false), area, &mut buf, true);
		press(&mut l, &env, &w, KeyCode::PageUp);
		l.render(&world.cx(&w, false), area, &mut buf, true);
		for y in 0..outer.height {
			for x in 0..outer.width {
				if !area.contains((x, y).into()) {
					assert_eq!(buf[(x, y)].symbol(), " ", "at {width}x{height}: ({x},{y})");
				}
			}
		}
	}
}
