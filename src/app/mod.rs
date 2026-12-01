//! The model and the event loop: one paired computer, its `ui` (from the service, else as kept
//! last), the dashboard stack (a tab, and what `open` opened over it), the stream's states and
//! graphs' points, the focus and scrolling of each dashboard, the action being run, toasts.
//! Terminal events, the stream's events and the answers of requests all come to `App` one at a
//! time on one task, so nothing here is shared.
pub mod hist;
pub mod page;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::actions::{Effect, Runner};
use crate::arrange::{Arrange, Choice};
use crate::format;
use crate::net::stream::{self, Status, Want};
use crate::net::{Client, Error, client::enc};
use crate::proto::{Data, HistoryAnswer, Line, LogAnswer, LogFilter, Ui, WIDGETS};
use crate::store::{self, Choices, Machine};
use crate::theme::Theme;
use crate::ui::widgets::{ActionEnd, Answer, Cmd, Outcome};
use hist::Hist;
use page::{Dir, Page, World};

/// What comes to the app besides the terminal's events.
pub enum AppEvent {
	Stream(stream::Event),
	/// `GET /api/v1/ui` answered.
	Ui(Result<Value, Error>),
	/// A request a widget asked for (`/history`, `/log`) answered; `fetch` numbers the request.
	Answer {
		dashboard: String,
		widget: String,
		fetch: u64,
		answer: Answer,
	},
	/// An action's request (by the runner's id) was answered.
	Action(u64, Result<Value, Error>),
}

/// A note in the status line for a moment.
pub struct Toast {
	pub text: String,
	pub loud: bool,
	pub until: Instant,
}

/// The Layout menu's rows: a row for each choice, then Reset.
pub const MENU_ROWS: usize = Choice::ALL.len() + 1;

/// What a click in the Layout menu is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuHit {
	/// The menu's row (a choice, or Reset), stepped `by`: a choice's ‹ back, the rest of it on.
	Step(usize, isize),
	/// The menu, between its rows.
	Menu,
}

const TOAST: Duration = Duration::from_secs(4);
const TOAST_LOUD: Duration = Duration::from_secs(8);
/// A link stays this long: long enough to copy it.
const TOAST_LINK: Duration = Duration::from_secs(20);

pub struct App {
	pub machine: Machine,
	client: Client,
	tx: mpsc::UnboundedSender<AppEvent>,
	stream: Option<stream::Handle>,
	pub theme: Theme,
	pub ui: Option<Ui>,
	/// The `ui` came from the service in this run (not only from the cache).
	pub ui_fresh: bool,
	/// Why there is no `ui` to show, when there is none.
	pub ui_error: Option<String>,
	/// The computer's name, as its `hello` said.
	pub hello_name: Option<String>,
	/// The dashboards on screen, the tab first, then those opened over it.
	pub stack: Vec<String>,
	pub pages: HashMap<String, Page>,
	pub states: HashMap<String, Value>,
	pub hists: HashMap<String, Hist>,
	/// The service's time of the last `data` line.
	pub t: i64,
	pub status: Status,
	/// "No connection" shows: from a drop until the stream is live again.
	pub offline: bool,
	/// Why the stream is down, in words.
	pub down_why: Option<String>,
	/// The computer no longer accepts this client.
	pub unauthorized: bool,
	pub sort_asked: BTreeMap<String, String>,
	pub log_asked: BTreeMap<String, LogFilter>,
	pub choices: Choices,
	/// The actions asked for and not answered yet, and their dialogs.
	pub actions: Runner,
	pub toasts: VecDeque<Toast>,
	pub help: bool,
	/// The help's first row on screen.
	pub help_scroll: u16,
	/// The Layout menu's choices (this client's own), and the menu while it is open: its row chosen.
	pub arrange: Arrange,
	pub layout_menu: Option<usize>,
	/// Where the Layout menu's rows were drawn, for clicks: each row's rect, and the menu's.
	pub menu_hits: Vec<(ratatui::layout::Rect, MenuHit)>,
	pub quit: bool,
	fetching: bool,
	fetch_again: bool,
	/// The last `/history` or `/log` request of each widget (by dashboard and widget): an answer to an
	/// earlier one (a range or a filter since left, a page asked again) is dropped, whatever it says.
	fetches: HashMap<(String, String), u64>,
	next_fetch: u64,
	/// Where the tabs were drawn, for clicks: (x from, x to, tab index).
	pub tab_hits: Vec<(u16, u16, u16, usize)>,
	pub dirty: bool,
}

/// This computer's clock, Unix ms.
pub fn now_ms() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_millis() as i64)
		.unwrap_or(0)
}

impl App {
	pub fn new(machine: Machine, tx: mpsc::UnboundedSender<AppEvent>) -> Result<App> {
		let id = machine.id.clone();
		let client = Client::new(&machine.paired(), move |hosts| {
			let _ = store::set_hosts(&id, hosts);
		})?;
		let cached = store::load_ui(&machine.id).and_then(|v| serde_json::from_value::<Ui>(v).ok());
		let choices = Choices::load(&machine.id);
		let mut app = App {
			client,
			tx,
			stream: None,
			theme: Theme::detect(),
			ui: None,
			ui_fresh: false,
			ui_error: None,
			hello_name: None,
			stack: Vec::new(),
			pages: HashMap::new(),
			states: HashMap::new(),
			hists: HashMap::new(),
			t: 0,
			status: Status::Connecting,
			offline: false,
			down_why: None,
			unauthorized: false,
			sort_asked: BTreeMap::new(),
			log_asked: BTreeMap::new(),
			choices,
			actions: Runner::default(),
			toasts: VecDeque::new(),
			help: false,
			help_scroll: 0,
			arrange: Arrange::load(),
			layout_menu: None,
			menu_hits: Vec::new(),
			quit: false,
			fetching: false,
			fetch_again: false,
			fetches: HashMap::new(),
			next_fetch: 0,
			tab_hits: Vec::new(),
			dirty: true,
			machine,
		};
		if let Some(ui) = cached {
			app.take_ui(ui);
		}
		Ok(app)
	}

	/// Asks for `ui` and opens the stream: at once, on the cached `ui` or on none (the service sends
	/// its first tab, and the stream's `open` asks for `ui` again), so a computer down at start is
	/// tried again by the stream until it answers.
	pub fn start(&mut self) {
		self.fetch_ui();
		self.open_stream();
	}

	fn open_stream(&mut self) {
		if self.stream.is_some() || self.unauthorized {
			return;
		}
		let tx = self.tx.clone();
		let interval = self.ui.as_ref().map(Ui::interval_ms).unwrap_or(1000);
		self.stream = Some(stream::spawn(self.client.clone(), self.want(), interval, move |e| {
			let _ = tx.send(AppEvent::Stream(e));
		}));
	}

	fn fetch_ui(&mut self) {
		if self.fetching {
			self.fetch_again = true;
			return;
		}
		self.fetching = true;
		let client = self.client.clone();
		let tx = self.tx.clone();
		tokio::spawn(async move {
			let r = client.get_value(&format!("/api/v1/ui?widgets={WIDGETS}")).await;
			let _ = tx.send(AppEvent::Ui(r));
		});
	}

	/// The dashboard on screen.
	pub fn current(&self) -> Option<&str> {
		self.stack.last().map(String::as_str)
	}

	pub fn tabs(&self) -> Vec<String> {
		self.ui.as_ref().map(Ui::tab_ids).unwrap_or_default()
	}

	/// What the stream is to send now.
	fn want(&self) -> Want {
		let dashboard = self.current().unwrap_or_default().to_owned();
		let logs = self
			.ui
			.as_ref()
			.and_then(|u| u.dashboard(&dashboard))
			.map(|d| {
				d.all_widgets()
					.into_iter()
					.filter(|w| w.kind == "log")
					.map(|w| w.id.clone())
					.collect()
			})
			.unwrap_or_default();
		Want {
			dashboard,
			sort: self.sort_asked.clone(),
			log: self.log_asked.clone(),
			logs,
		}
	}

	fn tell_stream(&self) {
		if let Some(s) = &self.stream {
			s.set(self.want());
		}
	}

	/// A new `ui` (fetched, or from the cache at start): the dashboards and their views anew when
	/// its version changed; what was asked of the stream kept as far as it still applies.
	fn take_ui(&mut self, ui: Ui) {
		let changed = self.ui.as_ref().is_none_or(|old| old.version != ui.version);
		if changed {
			// The views anew (a source's value came, a GPU slept: `ui` changes now and then), each
			// page's focus and scroll kept where they are, so a search being typed or a row chosen
			// stays. The old page goes first: a view keeps what it holds for its next one.
			for (id, old) in std::mem::take(&mut self.pages) {
				if ui.dashboard(&id).is_none() {
					continue;
				}
				let (focus, scroll) = (old.focus.clone(), old.scroll);
				drop(old);
				let mut page = Page::new(&ui, &id);
				page.focus = focus;
				page.scroll = scroll;
				self.pages.insert(id, page);
			}
		}
		// Orders of tables still there by fields they still offer; filters of logs still there.
		let mut tables: HashMap<String, Vec<String>> = HashMap::new();
		let mut logs: Vec<String> = Vec::new();
		for d in &ui.dashboards {
			for w in d.all_widgets() {
				if w.kind == "table" {
					let own = w
						.object("sort")
						.and_then(|s| s.get("field"))
						.and_then(Value::as_str)
						.map(str::to_owned);
					tables.insert(w.id.clone(), own.into_iter().chain(w.strings("sorts")).collect());
				} else if w.kind == "log" {
					logs.push(w.id.clone());
				}
			}
		}
		self.sort_asked.retain(|id, f| tables.get(id).is_some_and(|fs| fs.contains(f)));
		self.log_asked.retain(|id, _| logs.contains(id));
		let tabs = ui.tab_ids();
		self.stack.retain(|d| ui.dashboard(d).is_some());
		if self.stack.first().is_none_or(|t| !tabs.contains(t)) {
			let kept = self.choices.get("", "tab").and_then(Value::as_str).map(str::to_owned);
			let tab = kept.filter(|t| tabs.contains(t)).or_else(|| tabs.first().cloned());
			self.stack = tab.into_iter().collect();
		}
		if let Some(s) = &self.stream {
			s.interval(ui.interval_ms());
		}
		self.ui = Some(ui);
		self.ui_error = None;
		self.tell_stream();
		self.dirty = true;
	}

	pub fn toast(&mut self, text: impl Into<String>, loud: bool) {
		let until = Instant::now() + if loud { TOAST_LOUD } else { TOAST };
		self.toasts.push_back(Toast {
			text: text.into(),
			loud,
			until,
		});
		while self.toasts.len() > 3 {
			self.toasts.pop_front();
		}
		self.dirty = true;
	}

	// ---- what comes in --------------------------------------------------------------------------

	pub fn on_event(&mut self, ev: AppEvent) {
		self.dirty = true;
		match ev {
			AppEvent::Stream(e) => self.on_stream(e),
			AppEvent::Ui(r) => self.on_ui(r),
			AppEvent::Answer {
				dashboard,
				widget,
				fetch,
				answer,
			} => {
				let key = (dashboard, widget);
				if self.fetches.get(&key) == Some(&fetch) {
					self.fetches.remove(&key);
					self.deliver(&key.0, &key.1, answer);
				}
			}
			AppEvent::Action(id, r) => {
				let fx = self.actions.answer(id, r, self.ui.as_ref());
				self.effects(fx);
			}
		}
	}

	fn on_ui(&mut self, r: Result<Value, Error>) {
		self.fetching = false;
		match r {
			Ok(v) => match serde_json::from_value::<Ui>(v.clone()) {
				Ok(ui) => {
					if let Err(e) = store::save_ui(&self.machine.id, &v) {
						self.toast(format!("Couldn't keep the dashboards for offline: {e}"), false);
					}
					self.client.adopt_endpoints(&ui.service.endpoints);
					self.ui_fresh = true;
					self.take_ui(ui);
					self.open_stream();
				}
				Err(e) => self.ui_error = Some(format!("The computer's dashboards weren't understood: {e}")),
			},
			Err(e) if e.is_unauthorized() => self.unauthorized_now(),
			Err(e) => {
				if self.ui.is_none() {
					self.ui_error = Some(e.words());
				}
				// Asked again as the stream says what `ui` is, once it is back.
			}
		}
		if std::mem::take(&mut self.fetch_again) {
			self.fetch_ui();
		}
	}

	fn unauthorized_now(&mut self) {
		self.unauthorized = true;
		if let Some(s) = self.stream.take() {
			s.stop();
		}
		self.states.clear();
	}

	fn on_stream(&mut self, e: stream::Event) {
		match e {
			stream::Event::Status(s) => {
				match &s {
					Status::Live => {
						self.offline = false;
						self.down_why = None;
					}
					Status::Down { why, .. } => {
						self.offline = true;
						self.down_why = Some(why.clone());
						// No stale numbers, nor stale lines: what was shown goes with the connection
						// (the next stream's first line brings the graphs' points again).
						self.states.clear();
						self.hists.clear();
						for p in self.pages.values_mut() {
							p.clear();
						}
					}
					_ => {}
				}
				self.status = s;
			}
			stream::Event::Hello(h) => self.hello_name = Some(h.name).filter(|n| !n.is_empty()),
			stream::Event::Line(Line::Open { ui, .. }) => {
				if ui.is_some_and(|v| self.ui.as_ref().is_none_or(|u| u.version != v)) || !self.ui_fresh {
					self.fetch_ui();
				}
			}
			stream::Event::Line(Line::Ui { ui, endpoints }) => {
				self.client.adopt_endpoints(&endpoints);
				if self.ui.as_ref().is_none_or(|u| u.version != ui) {
					self.fetch_ui();
				}
			}
			stream::Event::Line(Line::Data(d)) => self.on_data(d),
			stream::Event::Line(Line::Other) => {}
			stream::Event::Refused { error, body } => {
				if error.code() == Some("no_such_dashboard") {
					self.fetch_ui();
					return;
				}
				self.toast(error.words(), true);
				// What was refused isn't asked again: a table's order (`bad_sort` names the table),
				// the logs' filters of the change (`bad_param` `log`).
				match (error.code(), &error) {
					(Some("bad_sort"), Error::Api(e)) => match &e.message {
						Some(id) => {
							self.sort_asked.remove(id);
						}
						None => self.sort_asked.retain(|k, _| !body.sort.contains_key(k)),
					},
					(Some("bad_param"), Error::Api(e)) if e.message.as_deref() == Some("log") => {
						self.log_asked.retain(|k, _| !body.log.contains_key(k))
					}
					_ => {}
				}
				self.tell_stream();
			}
			stream::Event::Unauthorized => self.unauthorized_now(),
		}
	}

	fn on_data(&mut self, d: Data) {
		self.t = d.t;
		let Some(ui) = &self.ui else { return };
		// The points of each graph and spark of the line's dashboard.
		if let Some(dash) = ui.dashboard(&d.dashboard) {
			let interval = ui.interval_ms() as i64;
			for w in dash.all_widgets() {
				let (series, window) = match w.kind.as_str() {
					"graph" => (
						w.list("series").len().max(1),
						w.num("range")
							.map(|s| (s * 1000.0) as i64)
							.filter(|ms| *ms > 0)
							.unwrap_or(ui.history_ms()),
					),
					"value" if w.bool("spark") == Some(true) => (1, ui.history_ms()),
					_ => continue,
				};
				let state = d.widgets.get(&w.id).map(crate::proto::State);
				let values = match (w.kind.as_str(), state) {
					("graph", Some(s)) => s.values(),
					(_, Some(s)) => vec![s.num()],
					(_, None) => Vec::new(),
				};
				let hist = self
					.hists
					.entry(w.id.clone())
					.or_insert_with(|| Hist::new(series, window, interval));
				if hist.series() != series {
					*hist = Hist::new(series, window, interval);
				}
				hist.set_window(window);
				hist.step_hint_ms = interval;
				let entry = d.history_of(&w.id);
				if entry.is_some() || state.is_some() {
					hist.take(d.t, &values, entry.as_ref());
				}
			}
		}
		for (id, s) in &d.widgets {
			self.states.insert(id.clone(), s.clone());
		}
		// Every view of the line's dashboard sees the line (a log keeps each line's lines).
		let dashboard = d.dashboard.clone();
		let outs = self.with_page(&dashboard, |page, world| page.data(world, &d));
		for (widget, out) in outs.unwrap_or_default() {
			self.outcome(&dashboard, &widget, out);
		}
	}

	/// Runs `f` with the page of `dashboard` and the world its views see.
	fn with_page<T>(&mut self, dashboard: &str, f: impl FnOnce(&mut Page, &World) -> T) -> Option<T> {
		let ui = self.ui.as_ref()?;
		let page = self.pages.get_mut(dashboard)?;
		let world = World {
			ui,
			theme: &self.theme,
			states: &self.states,
			hists: &self.hists,
			choices: &self.choices,
			sort_asked: &self.sort_asked,
			log_asked: &self.log_asked,
			opts: format::Opts {
				fahrenheit: ui.profile.fahrenheit,
				network_bits: ui.profile.network_bits,
			},
			control_on: ui.control_on(),
			live: self.status == Status::Live,
			now: now_ms(),
			t: self.t,
			viewport: page.area.height,
			layout: self.arrange.layout(),
		};
		Some(f(page, &world))
	}

	/// An answer for a widget, and what it asks then.
	fn deliver(&mut self, dashboard: &str, widget: &str, answer: Answer) {
		if let Some(Some(out)) = self.with_page(dashboard, |page, world| page.answer(world, widget, answer)) {
			self.outcome(dashboard, widget, out);
		}
	}

	pub fn on_tick(&mut self) {
		let now = Instant::now();
		let before = self.toasts.len();
		self.toasts.retain(|t| t.until > now);
		if self.toasts.len() != before || matches!(self.status, Status::Down { .. }) {
			self.dirty = true;
		}
		// A playing track's place and the like move on between lines.
		self.dirty = true;
		// What views send once keys stop (a slider's value).
		if let Some(d) = self.current().map(str::to_owned)
			&& let Some(outs) = self.with_page(&d, |page, world| page.tick(world))
		{
			for (widget, out) in outs {
				self.outcome(&d, &widget, out);
			}
		}
	}

	// ---- keys and the mouse -----------------------------------------------------------------------

	pub fn on_terminal(&mut self, ev: Event) {
		self.dirty = true;
		match ev {
			Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k),
			Event::Paste(text) => self.paste(&text),
			Event::Mouse(m) => match m.kind {
				MouseEventKind::ScrollDown => self.wheel(m.column, m.row, 3),
				MouseEventKind::ScrollUp => self.wheel(m.column, m.row, -3),
				MouseEventKind::Down(MouseButton::Left) => self.click(m.column, m.row),
				_ => {}
			},
			_ => {}
		}
	}

	fn scroll(&mut self, rows: i32) {
		if let Some(d) = self.current().map(str::to_owned)
			&& let Some(p) = self.pages.get_mut(&d)
		{
			p.scroll_by(rows);
		}
	}

	/// The wheel: the widget under the pointer scrolls inside itself while it can (a table, a
	/// log), else the dashboard does.
	fn wheel(&mut self, x: u16, y: u16, rows: i32) {
		if self.help {
			self.help_scroll = (i32::from(self.help_scroll) + rows).clamp(0, i32::from(u16::MAX)) as u16;
			return;
		}
		if !self.actions.modal()
			&& self.layout_menu.is_none()
			&& let Some(d) = self.current().map(str::to_owned)
			&& let Some(Some((widget, out))) = self.with_page(&d, |page, world| page.wheel(world, x, y, rows))
		{
			self.outcome(&d, &widget, out);
			return;
		}
		self.scroll(rows);
	}

	fn click(&mut self, x: u16, y: u16) {
		if self.actions.modal() || self.help {
			return;
		}
		if self.layout_menu.is_some() {
			self.menu_click(x, y);
			return;
		}
		if let Some(&(_, _, _, i)) = self.tab_hits.iter().find(|(x0, x1, row, _)| y == *row && x >= *x0 && x < *x1) {
			self.go_tab(i);
			return;
		}
		let Some(d) = self.current().map(str::to_owned) else { return };
		if let Some(Some((widget, out))) = self.with_page(&d, |page, world| page.click(world, x, y)) {
			self.outcome(&d, &widget, out);
		}
	}

	/// Pasted text (the terminal's bracketed paste): only into a search being typed. Never as keys,
	/// so a `y` or a line break in it answers no question and presses nothing.
	fn paste(&mut self, text: &str) {
		if !self.actions.modal()
			&& !self.help
			&& self.layout_menu.is_none()
			&& let Some(d) = self.current().map(str::to_owned)
			&& let Some(Some((widget, out))) = self.with_page(&d, |page, world| page.paste(world, text))
		{
			self.outcome(&d, &widget, out);
			return;
		}
		self.toast("Pasting goes only into a search being typed: type it", false);
	}

	/// The stream tried again now rather than after its pause, and `ui` read again.
	fn reconnect(&mut self) {
		if let Some(s) = &self.stream {
			s.now();
		}
		self.fetch_ui();
	}

	fn on_key(&mut self, key: KeyEvent) {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		if ctrl && key.code == KeyCode::Char('c') && !self.actions.modal() {
			self.quit = true;
			return;
		}
		if self.actions.modal() {
			let fx = self.actions.key(key);
			self.effects(fx);
			return;
		}
		if self.layout_menu.is_some() {
			self.menu_key(key);
			return;
		}
		if self.help {
			// The arrows and the page keys scroll it; any other key closes it.
			let by: i32 = match key.code {
				KeyCode::Up | KeyCode::Char('k') => -1,
				KeyCode::Down | KeyCode::Char('j') => 1,
				KeyCode::PageUp => -10,
				KeyCode::PageDown | KeyCode::Char(' ') => 10,
				KeyCode::Home | KeyCode::Char('g') => -i32::from(u16::MAX),
				KeyCode::End | KeyCode::Char('G') => i32::from(u16::MAX),
				_ => {
					self.help = false;
					return;
				}
			};
			self.help_scroll = (i32::from(self.help_scroll) + by).clamp(0, i32::from(u16::MAX)) as u16;
			return;
		}
		// Whatever has the focus (`r` and `R` are a graph's ranges).
		if ctrl && matches!(key.code, KeyCode::Char('r' | 'R')) {
			self.reconnect();
			return;
		}
		// The focused widget first, then the groups it is in.
		if let Some(d) = self.current().map(str::to_owned)
			&& let Some(Some((widget, out))) = self.with_page(&d, |page, world| page.key(world, key))
		{
			self.outcome(&d, &widget, out);
			return;
		}
		let Some(d) = self.current().map(str::to_owned) else {
			if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
				self.quit = true;
			}
			return;
		};
		let page_rows = self.pages.get(&d).map(|p| p.area.height).unwrap_or(10) as i32;
		let page = self.pages.get_mut(&d);
		match key.code {
			KeyCode::Char('q') => self.quit = true,
			KeyCode::Char('?') => {
				self.help = true;
				self.help_scroll = 0;
			}
			KeyCode::Char('L') => self.layout_menu = Some(0),
			KeyCode::Char(c @ '1'..='9') => self.go_tab(c as usize - '1' as usize),
			KeyCode::Char('[') => self.step_tab(-1),
			KeyCode::Char(']') => self.step_tab(1),
			KeyCode::Esc | KeyCode::Backspace => {
				if self.stack.len() > 1 {
					self.back();
				} else if let Some(p) = page {
					p.focus = None;
				}
			}
			KeyCode::Tab => {
				if let Some(p) = page {
					p.focus_step(true);
				}
			}
			KeyCode::BackTab => {
				if let Some(p) = page {
					p.focus_step(false);
				}
			}
			KeyCode::Up | KeyCode::Char('k') => {
				if let Some(p) = page
					&& !p.focus_toward(Dir::Up)
				{
					p.scroll_by(-1);
				}
			}
			KeyCode::Down | KeyCode::Char('j') => {
				if let Some(p) = page
					&& !p.focus_toward(Dir::Down)
				{
					p.scroll_by(1);
				}
			}
			KeyCode::Left | KeyCode::Char('h') => {
				if let Some(p) = page {
					p.focus_toward(Dir::Left);
				}
			}
			KeyCode::Right | KeyCode::Char('l') => {
				if let Some(p) = page {
					p.focus_toward(Dir::Right);
				}
			}
			KeyCode::PageDown | KeyCode::Char(' ') => {
				if let Some(p) = page {
					p.scroll_by(page_rows.max(2) - 1);
				}
			}
			KeyCode::PageUp => {
				if let Some(p) = page {
					p.scroll_by(-(page_rows.max(2) - 1));
				}
			}
			KeyCode::Home | KeyCode::Char('g') => {
				if let Some(p) = page {
					p.scroll = 0;
				}
			}
			KeyCode::End | KeyCode::Char('G') => {
				if let Some(p) = page {
					p.scroll_by(i32::MAX / 2);
				}
			}
			_ => {}
		}
	}

	/// A key while the Layout menu is open: ↑↓ (Tab) its rows, ←→ (Enter, space: on) the choice of
	/// the row, or Reset; Esc (L, q) closes it. Nothing else.
	fn menu_key(&mut self, key: KeyEvent) {
		let Some(row) = self.layout_menu else { return };
		let rows = MENU_ROWS;
		match key.code {
			KeyCode::Esc | KeyCode::Char('L' | 'q') => self.layout_menu = None,
			KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => self.layout_menu = Some((row + rows - 1) % rows),
			KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.layout_menu = Some((row + 1) % rows),
			KeyCode::Left | KeyCode::Char('h') => self.menu_pick(row, -1),
			KeyCode::Right | KeyCode::Char('l' | ' ') | KeyCode::Enter => self.menu_pick(row, 1),
			_ => {}
		}
	}

	/// The choice of the menu's `row` moved `by` (Reset: forward resets), kept; the dashboards laid
	/// out anew at the next drawing, what has the focus kept on screen.
	fn menu_pick(&mut self, row: usize, by: isize) {
		match Choice::ALL.get(row) {
			Some(&c) => self.arrange.step(c, by),
			None if by > 0 => self.arrange.reset(),
			None => return,
		}
		for p in self.pages.values_mut() {
			p.reveal = true;
		}
	}

	/// A click while the Layout menu is open: on a choice (its ‹ back, the rest on) or Reset, that;
	/// elsewhere in it, nothing; outside it, it closes.
	fn menu_click(&mut self, x: u16, y: u16) {
		let hit = self.menu_hits.iter().rev().find(|(r, _)| r.contains((x, y).into())).map(|h| h.1);
		match hit {
			Some(MenuHit::Step(row, by)) => {
				self.layout_menu = Some(row);
				self.menu_pick(row, by);
			}
			Some(MenuHit::Menu) => {}
			None => self.layout_menu = None,
		}
	}

	// ---- moving between dashboards -------------------------------------------------------------------

	/// The dashboard on screen is about to leave it: what its views were to send once keys stopped
	/// goes now (or is dropped), never later when it comes back.
	fn leave(&mut self) {
		let Some(d) = self.current().map(str::to_owned) else { return };
		if let Some(outs) = self.with_page(&d, |page, world| page.leave(world)) {
			for (widget, out) in outs {
				self.outcome(&d, &widget, out);
			}
		}
	}

	fn go_tab(&mut self, i: usize) {
		let tabs = self.tabs();
		let Some(id) = tabs.get(i).cloned() else { return };
		if self.current() != Some(id.as_str()) {
			self.leave();
		}
		self.stack = vec![id.clone()];
		self.choices.set("", "tab", Value::String(id.clone()));
		self.shown();
	}

	fn step_tab(&mut self, by: i32) {
		let tabs = self.tabs();
		if tabs.is_empty() {
			return;
		}
		let now = self.stack.first().and_then(|t| tabs.iter().position(|x| x == t)).unwrap_or(0) as i32;
		let n = tabs.len() as i32;
		self.go_tab(((now + by + n) % n) as usize);
	}

	/// Opens dashboard `id` over the one on screen.
	fn open(&mut self, id: &str) {
		if self.ui.as_ref().is_none_or(|u| u.dashboard(id).is_none()) {
			self.toast("This computer doesn't show that page to this client", true);
			return;
		}
		if self.current() == Some(id) {
			return;
		}
		self.leave();
		self.stack.push(id.to_owned());
		self.shown();
	}

	fn back(&mut self) {
		if self.stack.len() > 1 {
			self.leave();
			self.stack.pop();
			self.shown();
		}
	}

	/// The dashboard on screen changed: its values anew from the stream (its first line has its
	/// history), loading until they come.
	fn shown(&mut self) {
		let Some(id) = self.current().map(str::to_owned) else { return };
		if let Some(d) = self.ui.as_ref().and_then(|u| u.dashboard(&id)) {
			for w in d.all_widgets() {
				self.states.remove(&w.id);
			}
		}
		self.tell_stream();
		self.dirty = true;
	}

	/// Draws the dashboard on screen into `area`.
	pub fn draw_page(&mut self, area: ratatui::layout::Rect, buf: &mut ratatui::buffer::Buffer) {
		let Some(id) = self.current().map(str::to_owned) else {
			put_note(
				buf,
				area,
				"This client's role or profile has no dashboards on this computer.",
				self.theme.dim,
			);
			return;
		};
		if let Some(p) = self.pages.get_mut(&id) {
			p.area = area;
		}
		self.with_page(&id, |page, world| page.render(world, area, buf));
	}

	/// The page of the dashboard on screen, made when first shown.
	pub fn ensure_page(&mut self) {
		let (Some(ui), Some(id)) = (self.ui.as_ref(), self.stack.last()) else {
			return;
		};
		if !self.pages.contains_key(id) {
			self.pages.insert(id.clone(), Page::new(ui, id));
		}
	}

	// ---- what widgets ask --------------------------------------------------------------------------

	fn outcome(&mut self, dashboard: &str, widget: &str, out: Outcome) {
		if let Outcome::Cmd(cmd) = out {
			self.command(dashboard, widget, cmd);
		}
	}

	fn command(&mut self, dashboard: &str, widget: &str, cmd: Cmd) {
		match cmd {
			Cmd::Many(all) => {
				for c in all {
					self.command(dashboard, widget, c);
				}
			}
			Cmd::Run { action, params, phrase } => {
				let fx = match &self.ui {
					Some(ui) => self.actions.run(ui, dashboard, widget, &action, params, phrase),
					None => vec![Effect::Answer {
						dashboard: dashboard.to_owned(),
						widget: widget.to_owned(),
						answer: Answer::Action {
							action,
							end: ActionEnd::Failed("Not connected yet".into()),
						},
					}],
				};
				self.effects(fx);
			}
			Cmd::Output { title, result } => self.actions.show_output(title, result),
			Cmd::Open(id) => self.open(&id),
			Cmd::Sort(field) => {
				match field {
					Some(f) => self.sort_asked.insert(widget.to_owned(), f),
					None => self.sort_asked.remove(widget),
				};
				self.tell_stream();
			}
			Cmd::LogFilter(filter) => {
				match filter {
					Some(f) => self.log_asked.insert(widget.to_owned(), f),
					None => self.log_asked.remove(widget),
				};
				self.tell_stream();
			}
			Cmd::History(range) => {
				let path = format!("/api/v1/history?widget={}&range={}", enc(widget), enc(&range));
				let fetch = self.fetch_for(dashboard, widget);
				let (client, tx, dashboard, widget) = (self.client.clone(), self.tx.clone(), dashboard.to_owned(), widget.to_owned());
				tokio::spawn(async move {
					let result = client.get::<HistoryAnswer>(&path).await.map_err(|e| e.words());
					let _ = tx.send(AppEvent::Answer {
						dashboard,
						widget,
						fetch,
						answer: Answer::History { range, result },
					});
				});
			}
			Cmd::Log { before, level, search } => {
				let mut path = format!("/api/v1/log?widget={}", enc(widget));
				if let Some(b) = before {
					path.push_str(&format!("&before={b}"));
				}
				if let Some(l) = &level {
					path.push_str(&format!("&level={}", enc(l)));
				}
				if let Some(s) = search.as_deref().filter(|s| !s.is_empty()) {
					path.push_str(&format!("&search={}", enc(s)));
				}
				let fetch = self.fetch_for(dashboard, widget);
				let (client, tx, dashboard, widget) = (self.client.clone(), self.tx.clone(), dashboard.to_owned(), widget.to_owned());
				tokio::spawn(async move {
					let result = client.get::<LogAnswer>(&path).await.map_err(|e| e.words());
					let _ = tx.send(AppEvent::Answer {
						dashboard,
						widget,
						fetch,
						answer: Answer::Log { before, result },
					});
				});
			}
			Cmd::Remember(name, value) => self.choices.set(widget, &name, value),
			Cmd::Toast(text) => self.toast(text, false),
			Cmd::Link(url) => {
				// "{host}", "localhost" and the loopback address are the computer itself.
				let host = self.client.current().unwrap_or_else(|| "localhost".into());
				let text = crate::ui::widgets::open_link(&url, &host);
				self.toasts.push_back(Toast {
					text,
					loud: false,
					until: Instant::now() + TOAST_LINK,
				});
			}
		}
	}

	/// A number for a new `/history` or `/log` request of `widget`: the one whose answer counts now.
	fn fetch_for(&mut self, dashboard: &str, widget: &str) -> u64 {
		self.next_fetch += 1;
		self.fetches.insert((dashboard.to_owned(), widget.to_owned()), self.next_fetch);
		self.next_fetch
	}

	/// What the action runner asks: requests sent (each once), widgets told, words said.
	fn effects(&mut self, fx: Vec<Effect>) {
		for e in fx {
			match e {
				Effect::Send { id, action, req } => {
					let path = format!("/api/v1/actions/{}", enc(&action));
					let (client, tx) = (self.client.clone(), self.tx.clone());
					tokio::spawn(async move {
						// Never cut short: a command runs up to its own timeout (an hour at most), a
						// station's up to 25 s; a request cut short might have run all the same.
						let r = client.post(&path, Some(&req), Duration::from_secs(3700)).await;
						let _ = tx.send(AppEvent::Action(id, r));
					});
				}
				Effect::Answer { dashboard, widget, answer } => self.deliver(&dashboard, &widget, answer),
				Effect::Toast { text, loud } => self.toast(text, loud),
				Effect::RefreshUi => self.fetch_ui(),
			}
		}
	}
}

fn put_note(buf: &mut ratatui::buffer::Buffer, area: ratatui::layout::Rect, text: &str, color: ratatui::style::Color) {
	crate::ui::widgets::common::put(
		buf,
		area.x + 2,
		area.y + 1,
		text,
		area.width.saturating_sub(4),
		ratatui::style::Style::default().fg(color),
	);
}

/// The terminal, raw and on the alternate screen, with the mouse and bracketed paste; put back as
/// it was on every way out: dropping the guard, a panic, a signal.
pub mod term {
	use std::io::{self, IsTerminal, Stdout};

	use crossterm::event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture};
	use crossterm::execute;
	use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
	use ratatui::{Terminal, backend::CrosstermBackend};

	pub type Term = Terminal<CrosstermBackend<Stdout>>;

	/// A cell's height over its width, as the terminal says its size in pixels; none where it says
	/// none (some terminals, and multiplexers, give no pixels), or something no font has.
	pub fn cell_aspect() -> Option<f64> {
		let s = crossterm::terminal::window_size().ok()?;
		if s.width == 0 || s.height == 0 || s.columns == 0 || s.rows == 0 {
			return None;
		}
		let aspect = (f64::from(s.height) / f64::from(s.rows)) / (f64::from(s.width) / f64::from(s.columns));
		(1.2..=3.5).contains(&aspect).then_some(aspect)
	}

	pub fn restore() {
		let _ = disable_raw_mode();
		let _ = execute!(
			io::stdout(),
			DisableBracketedPaste,
			DisableMouseCapture,
			LeaveAlternateScreen,
			crossterm::cursor::Show
		);
	}

	pub struct Guard;

	impl Drop for Guard {
		fn drop(&mut self) {
			restore();
		}
	}

	/// Takes the terminal over. A panic, wherever it happens (a task's too, which would otherwise
	/// leave the app drawing over a terminal given back), restores the terminal, says what
	/// happened, and ends the program. Pasted text comes as one paste, never as keys: a `y` or a
	/// line break in it never answers a question.
	pub fn enter() -> anyhow::Result<(Term, Guard)> {
		if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
			anyhow::bail!("elamon-tui draws in a terminal: run it in one (for JSON, --dump-ui or --snapshot <dashboard>)");
		}
		let hook = std::panic::take_hook();
		std::panic::set_hook(Box::new(move |info| {
			restore();
			hook(info);
			std::process::exit(101);
		}));
		enable_raw_mode()?;
		let guard = Guard;
		execute!(
			io::stdout(),
			EnterAlternateScreen,
			EnableMouseCapture,
			EnableBracketedPaste,
			crossterm::cursor::Hide
		)?;
		let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
		Ok((terminal, guard))
	}
}

/// Opens `machine` in the terminal until the person quits.
pub async fn run(machine: Machine) -> Result<()> {
	use futures_util::StreamExt;
	use tokio::signal::unix::{SignalKind, signal};

	let (tx, mut rx) = mpsc::unbounded_channel();
	let mut app = App::new(machine, tx)?;
	let (mut terminal, _guard) = term::enter()?;
	app.theme.cell = term::cell_aspect().unwrap_or(crate::theme::CELL);
	app.start();
	let mut events = crossterm::event::EventStream::new();
	let mut tick = tokio::time::interval(Duration::from_millis(500));
	let mut term_sig = signal(SignalKind::terminate())?;
	let mut hup = signal(SignalKind::hangup())?;
	let mut int = signal(SignalKind::interrupt())?;
	loop {
		if app.dirty {
			app.dirty = false;
			terminal.draw(|f| crate::ui::shell::draw(f, &mut app))?;
		}
		if app.quit {
			break;
		}
		tokio::select! {
			ev = events.next() => match ev {
				Some(Ok(ev)) => {
					// A font changed with the size: the cells' shape again.
					if matches!(ev, Event::Resize(..)) {
						app.theme.cell = term::cell_aspect().unwrap_or(app.theme.cell);
					}
					app.on_terminal(ev);
				}
				Some(Err(e)) => return Err(e.into()),
				None => break,
			},
			Some(ev) = rx.recv() => {
				app.on_event(ev);
				// What else came meanwhile, before drawing again.
				while let Ok(ev) = rx.try_recv() {
					app.on_event(ev);
				}
			}
			_ = tick.tick() => app.on_tick(),
			_ = term_sig.recv() => break,
			_ = hup.recv() => break,
			_ = int.recv() => break,
		}
	}
	if let Some(s) = app.stream.take() {
		s.stop();
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use ratatui::{Terminal, backend::TestBackend};
	use serde_json::Map;

	fn fixture(rel: &str) -> Value {
		let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(rel)).expect(rel);
		serde_json::from_str(&text).expect(rel)
	}

	/// An app over `ui` (a fixture), its computer unreachable, its choices in memory only.
	fn app(ui: &str) -> (App, mpsc::UnboundedReceiver<AppEvent>) {
		let (tx, rx) = mpsc::unbounded_channel();
		let machine = Machine {
			id: "elamon-tui-test-no-such-computer".into(),
			name: "Desk\u{1b}]0;title\u{7}\u{1b}[2J".into(),
			fingerprint: "0".repeat(64),
			token: "t".into(),
			port: 1,
			..Machine::default()
		};
		let mut app = App::new(machine, tx).expect("app");
		app.choices = Choices::none();
		app.arrange = Arrange::default();
		app.take_ui(serde_json::from_value(fixture(ui)).expect("ui"));
		(app, rx)
	}

	fn screen(app: &mut App, w: u16, h: u16) -> String {
		let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
		term.draw(|f| crate::ui::shell::draw(f, app)).expect("draw");
		let buf = term.backend().buffer().clone();
		(0..h)
			.map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
			.collect::<Vec<_>>()
			.join("\n")
	}

	#[tokio::test]
	async fn the_whole_screen_draws_at_any_size() {
		let (mut app, _rx) = app("ui-default.json");
		if let Some(d) = Data::from_value(fixture("stream-data.json")) {
			app.on_data(d);
		}
		app.toast("A toast\u{1b}[31m with an escape", true);
		let sizes = [(1, 1), (2, 2), (9, 3), (10, 4), (20, 5), (40, 12), (70, 30), (120, 40), (300, 80)];
		for round in 0..4 {
			match round {
				1 => app.help = true,
				2 => {
					app.help = false;
					app.status = Status::Down {
						attempt: 3,
						retry_at: Instant::now(),
						why: "gone\u{7}".into(),
					};
					app.offline = true;
				}
				3 => app.unauthorized = true,
				_ => {}
			}
			for tab in ['1', '2', '3', '4'] {
				app.on_key(KeyEvent::from(KeyCode::Char(tab)));
				for (w, h) in sizes {
					let s = screen(&mut app, w, h);
					assert!(!s.contains('\u{1b}') && !s.contains('\u{7}'), "{s}");
				}
			}
		}
	}

	#[tokio::test]
	async fn the_layout_menu_lays_the_dashboard_out_anew_as_its_choices_change() {
		let (mut app, _rx) = app("ui-default.json");
		if let Some(d) = Data::from_value(fixture("stream-data.json")) {
			app.on_data(d);
		}
		// The overview's rows, drawn at 120x40.
		let rows = |app: &mut App| {
			screen(app, 120, 40);
			app.pages.get("overview").map(|p| p.height).unwrap_or(0)
		};
		let normal = rows(&mut app);
		let key = |app: &mut App, code: KeyCode| app.on_key(KeyEvent::from(code));
		key(&mut app, KeyCode::Char('L'));
		assert_eq!(app.layout_menu, Some(0));
		let s = screen(&mut app, 120, 40);
		assert!(
			s.contains(" Layout ") && s.contains("Columns  ‹ Auto ›") && s.contains("Density  ‹ Normal ›"),
			"{s}"
		);
		// ↓ to the density, ← to Compact: laid out anew behind the menu, shorter; kept.
		key(&mut app, KeyCode::Down);
		key(&mut app, KeyCode::Left);
		assert_eq!(app.arrange.layout().density, crate::arrange::Density::Compact);
		let compact = rows(&mut app);
		assert!(compact * 3 <= normal * 2, "compact {compact}, normal {normal}");
		assert!(screen(&mut app, 120, 40).contains("Density  ‹ Compact ›"));
		// The menu takes every key while open: q closes it, and quits nothing.
		key(&mut app, KeyCode::Char('2'));
		assert_eq!(app.current(), Some("overview"));
		key(&mut app, KeyCode::Char('q'));
		assert!(app.layout_menu.is_none() && !app.quit);
		// Columns: 1 asked, 1 laid out; Reset (the last row, round from the first), as it was.
		key(&mut app, KeyCode::Char('L'));
		key(&mut app, KeyCode::Right);
		assert_eq!(app.arrange.layout().columns, crate::arrange::Columns::One);
		screen(&mut app, 120, 40);
		let page = app.pages.get("overview").expect("page");
		assert!(page.placed.iter().filter(|p| p.parents.is_empty()).all(|p| p.rect.width == 120));
		key(&mut app, KeyCode::Up);
		assert_eq!(app.layout_menu, Some(MENU_ROWS - 1));
		key(&mut app, KeyCode::Enter);
		assert_eq!(app.arrange.layout(), crate::arrange::Layout::default());
		assert_eq!(rows(&mut app), normal);
		// A click on the density's ‹ steps it back; one outside the menu closes it.
		screen(&mut app, 120, 40);
		let back = app
			.menu_hits
			.iter()
			.find(|(_, h)| *h == MenuHit::Step(1, -1))
			.map(|(r, _)| (r.x, r.y))
			.expect("‹ of the density");
		app.on_terminal(Event::Mouse(crossterm::event::MouseEvent {
			kind: MouseEventKind::Down(MouseButton::Left),
			column: back.0,
			row: back.1,
			modifiers: KeyModifiers::NONE,
		}));
		assert_eq!(app.arrange.layout().density, crate::arrange::Density::Compact);
		app.on_terminal(Event::Mouse(crossterm::event::MouseEvent {
			kind: MouseEventKind::Down(MouseButton::Left),
			column: 1,
			row: 30,
			modifiers: KeyModifiers::NONE,
		}));
		assert!(app.layout_menu.is_none());
	}

	#[tokio::test]
	async fn the_help_scrolls_and_any_other_key_closes_it() {
		let (mut app, _rx) = app("ui-default.json");
		app.on_key(KeyEvent::from(KeyCode::Char('?')));
		let top = screen(&mut app, 80, 20);
		assert!(top.contains("Every page") && top.contains("▼"), "{top}");
		app.on_key(KeyEvent::from(KeyCode::End));
		let bottom = screen(&mut app, 80, 20);
		assert!(
			app.help && bottom.contains("media: play or pause") && bottom.contains("▲"),
			"{bottom}"
		);
		app.on_key(KeyEvent::from(KeyCode::Char('x')));
		assert!(!app.help);
	}

	#[tokio::test]
	async fn the_tab_on_screen_shows_however_narrow() {
		let (mut app, _rx) = app("ui-default.json");
		app.on_key(KeyEvent::from(KeyCode::Char('4')));
		let s = screen(&mut app, 40, 12);
		let tabs = s.lines().find(|l| l.contains("4 Control")).unwrap_or_default();
		assert!(tabs.starts_with(" ‹ ") && tabs.contains(" 4 Control "), "{s}");
		app.on_key(KeyEvent::from(KeyCode::Char('1')));
		assert!(screen(&mut app, 40, 12).contains(" 1 Overview "));
	}

	#[tokio::test]
	async fn a_paste_never_answers_a_question() {
		let (mut app, _rx) = app("ui.json");
		app.command(
			"detail",
			"detail/lock",
			Cmd::Run {
				action: "power.lock".into(),
				params: Map::new(),
				phrase: None,
			},
		);
		assert!(app.actions.modal(), "asks first");
		// Pasted, a `y` and a line break are text, not keys: still asking, nothing sent.
		app.on_terminal(Event::Paste("y\ny\r\n".into()));
		assert!(app.actions.modal() && app.actions.running() == 0);
		// Typed, `y` says yes.
		app.on_terminal(Event::Key(KeyEvent::from(KeyCode::Char('y'))));
		assert_eq!(app.actions.running(), 1);
	}

	#[tokio::test]
	async fn only_the_last_fetch_of_a_widget_is_answered() {
		let (mut app, _rx) = app("ui-default.json");
		let (d, w) = ("overview", "overview/cpu");
		app.command(d, w, Cmd::History("1h".into()));
		app.command(d, w, Cmd::History("24h".into()));
		let answer = |fetch: u64| AppEvent::Answer {
			dashboard: d.into(),
			widget: w.into(),
			fetch,
			answer: Answer::History {
				range: "1h".into(),
				result: Err("late".into()),
			},
		};
		// The first one's answer, come late: dropped; the last one's still awaited.
		app.on_event(answer(1));
		assert_eq!(app.fetches.get(&(d.to_owned(), w.to_owned())), Some(&2));
		app.on_event(answer(2));
		assert!(app.fetches.is_empty());
	}
}
