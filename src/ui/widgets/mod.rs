//! Every widget type, one file each, behind one trait.
//!
//! # How to write a widget
//!
//! A widget type is a file here (`table.rs`) with a struct that implements [`View`], made by
//! [`make`] from its description in `ui` (a [`Widget`]: `id`, `kind`, `span`, `label`, `icon`,
//! `color`, `open`, and its own keys read from `raw` with `w.str("unit")`, `w.num("max")`,
//! `w.list("columns")`…). The app owns the views of the dashboard on screen and keeps them for as
//! long as that dashboard's `ui` version lasts, so a view keeps its own UI state (scroll,
//! selection, search text) in its struct. It is given nothing at creation but its description:
//! everything else comes through [`Cx`] at each call.
//!
//! - **Size.** `height(cx, width)` says how many rows it wants at that width, its card's borders
//!   included; the grid gives every widget of a row the row's height (the tallest). `0` hides it
//!   (a table with `hide_empty` and no rows): it leaves the grid while it says so.
//! - **Drawing.** `render(cx, area, buf, focused)` draws into `area` of `buf` and nowhere else.
//!   Most widgets start with [`common::card`], which draws the border and title and gives back the
//!   inside. Colours come from `cx.theme` (`theme.named(w.color)`, `theme.level(...)`), numbers are
//!   written with `crate::format`, charts with `crate::draw`. Draw disabled (`theme.dim`) what acts
//!   while `!cx.control_on`, and a dash or "…" while `cx.state` is none (not read yet, or offline).
//! - **Density.** `cx.density` is the Layout menu's. `common::Frame::of(cx)` says what the card's
//!   frame takes, for `height`: a box's 2 rows and 4 columns (its borders and a cell of air inside
//!   them), or compact a title line's 1 row and 2 columns of air. Compact, `card_head` also gives
//!   the room on the title line after the label, where a reading writes its figure (and its spark
//!   or its bar) so that it is one line; a button, a switch, a choice or a slider is a row there
//!   (`common::row_form`), as in a group. Roomy is Normal with taller graphics.
//! - **State.** `cx.state` is its state from the last `data` line (`cx.st()` reads it typed);
//!   `cx.hist` the points the app keeps for a `graph` or a `value` with `spark` (from the line's
//!   `history`, then each line's values). For what must see every line, not just the last (a
//!   log's lines, a graph's own long range), `data(cx)` is called once per `data` line that
//!   carries this widget's dashboard, with that line's state, time (`cx.t`) and `history` entry
//!   (`cx.line_history`).
//! - **Keys.** While it has the focus, every key goes to `key(cx, key)` first: `Consumed` when it
//!   took it, `Ignored` to let the app have it (Tab, arrows past its edge, Esc, digits for tabs,
//!   `q`), or `Cmd(..)` to ask the app for something. A view typing text (a search) takes every
//!   printable key while it types, and what is pasted (`paste`). `focusable(cx)` says whether
//!   focus stops on it at all; a click focuses it and then calls `click(cx, x, y)` with the cell
//!   inside its area, unless the widget moved on screen a moment before (then it only focuses).
//! - **Asking.** [`Cmd`] is how a view asks the app for something: run an action (the app asks
//!   for what the widget leaves open, confirms, sends and says how it went), open a dashboard,
//!   change what the stream sends (a table's order, a log's filter), fetch `/history` or `/log`,
//!   remember a choice across runs, say something in the status line. The answer to a fetch or an
//!   action comes back to `answer(cx, answer)` of the same widget; every `Cmd::Run` gets exactly
//!   one `Answer::Action` (done, failed, or cancelled), so a view may show itself busy meanwhile.
//!   What a table or log asked of the stream is kept by the app, not the view: it stands in
//!   `cx.sort_asked` / `cx.log_asked` until it is put back or the service refuses it, and outlives
//!   the view when a new `ui` makes the views anew.
//! - **Containers.** A `group` draws its own frame and says where its children go with
//!   `inner(cx, area)`; the app lays the children out in there on a grid of the group's span and
//!   moves the focus through them, so a group's file draws only its frame.
//!
//! A widget that can't take a state (a newer service's) must draw what it can and never panic:
//! read the state through `State`'s accessors, which give none or empty for what isn't there.
use crossterm::event::KeyEvent;
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::{Map, Value};

use crate::app::hist::Hist;
use crate::arrange::Density;
use crate::format;
use crate::proto::{Action, ActionResult, HistEntry, HistoryAnswer, LogAnswer, LogFilter, State, Ui, Widget};
use crate::store::Choices;
use crate::theme::Theme;

pub mod common;

mod bars;
mod button;
mod gauge;
mod graph;
mod group;
mod list;
mod log;
mod media;
mod meter;
mod select;
mod slider;
mod status;
mod table;
mod text;
mod timeline;
mod toggle;
mod unknown;
mod value;

/// A row's link (`Cmd::Link`) opened at the address this client reaches the computer at.
pub use table::open_link;

/// What a view is given at each call: its description, its state, and what of the app it needs.
pub struct Cx<'a> {
	/// Its description in `ui`.
	pub widget: &'a Widget,
	/// Its state from the last `data` line; none until one has it, and while offline.
	pub state: Option<&'a Value>,
	/// The points the app keeps of a `graph` or a `value` with `spark`, from the stream.
	pub hist: Option<&'a Hist>,
	/// In `data` only: the `history` entry of this line for this widget (the first line of a dashboard).
	pub line_history: Option<HistEntry>,
	/// In `data` only: this line is the first of its dashboard (it has `history`): a new stream,
	/// or the dashboard back on screen. A timeline, which has no `history` entry, refetches then.
	pub first_line: bool,
	/// The service's time of the last `data` line (Unix ms); 0 before any.
	pub t: i64,
	/// This computer's clock now (Unix ms).
	pub now: i64,
	pub ui: &'a Ui,
	pub theme: &'a Theme,
	/// The profile's units, for `format`.
	pub opts: format::Opts,
	/// Whether actions may run: control on. While off, what acts is drawn disabled.
	pub control_on: bool,
	/// Whether the stream is live (values are current).
	pub live: bool,
	/// Whether it is drawn inside a group (buttons are rows there rather than cards).
	pub in_group: bool,
	/// The rows the dashboard has on screen, for a widget that fills them (a log, a long table).
	pub viewport: u16,
	/// The order this table asked of the stream (`Cmd::Sort`), while it stands; none for its own.
	pub sort_asked: Option<&'a str>,
	/// The filter this log asked of the stream (`Cmd::LogFilter`), while it stands; none for its own.
	pub log_asked: Option<&'a LogFilter>,
	/// Choices kept across runs (`Cmd::Remember` sets them).
	pub choices: &'a Choices,
	/// How dense the dashboard is laid out (the Layout menu's): its height and its frame by it.
	pub density: Density,
}

impl<'a> Cx<'a> {
	/// Its state, typed; none while loading.
	pub fn st(&self) -> Option<State<'a>> {
		self.state.map(State)
	}

	/// An action of `ui` by id (none when the role may not run it, or the computer can't do it).
	pub fn action(&self, id: &str) -> Option<&'a Action> {
		self.ui.action(id)
	}

	/// The action this widget runs, as `ui` has it.
	pub fn own_action(&self) -> Option<&'a Action> {
		self.widget.action().and_then(|id| self.ui.action(id))
	}

	/// Whether `ui` has the dashboard `id`, for `open`.
	pub fn can_open(&self, id: &str) -> bool {
		self.ui.dashboard(id).is_some()
	}

	/// The dashboard it opens, when `ui` has it.
	pub fn opens(&self) -> Option<&'a str> {
		self.widget.open.as_deref().filter(|d| self.ui.dashboard(d).is_some())
	}

	/// A choice kept for this widget (`folded`, `range`…).
	pub fn choice(&self, name: &str) -> Option<&'a Value> {
		self.choices.get(&self.widget.id, name)
	}
}

/// What a view tells the app it did with a key (or a click, or a data line).
#[derive(Debug, Default)]
pub enum Outcome {
	/// Not its: the app handles it (moves the focus, switches tabs, goes back…).
	#[default]
	Ignored,
	/// Taken; drawn again.
	Consumed,
	/// Taken, and the app is asked for something.
	Cmd(Cmd),
}

/// How a view asks the app for something. Those about "this widget" act on the widget that asked.
#[derive(Debug, Clone)]
pub enum Cmd {
	/// Run action `action` with `params` (those the widget fixes; the app asks for the rest that
	/// must be given, then confirms as the action and profile say). `phrase` is what the question
	/// says it does ("Power profile: Balanced"); the widget's label or the action's name without
	/// one. The outcome comes back as `Answer::Action`.
	Run {
		action: String,
		params: Map<String, Value>,
		phrase: Option<String>,
	},
	/// Open dashboard `id` over this one (Esc comes back).
	Open(String),
	/// This table in another of its `sorts`, asked of the stream; none for its own order.
	Sort(Option<String>),
	/// This log with another filter, asked of the stream; none for its own.
	LogFilter(Option<LogFilter>),
	/// `GET /api/v1/history` of this graph or timeline over `range` (`1h` … `all`): `Answer::History`.
	History(String),
	/// `GET /api/v1/log` of this log: lines older than `before` (µs), at `level`, holding `search`: `Answer::Log`.
	Log {
		before: Option<i64>,
		level: Option<String>,
		search: Option<String>,
	},
	/// Keep a choice of this widget across runs (null forgets it).
	Remember(String, Value),
	/// Say something in the status line for a moment.
	Toast(String),
	/// A link (`row_open`): opened in the browser (`xdg-open`) where this is a graphical session,
	/// else shown for the person to open; "{host}" and the like as this client reaches the computer.
	Link(String),
	/// Show what a command printed (an `Answer::Action`'s result) in a dialog to read through,
	/// `title` the widget's or the action's name.
	Output { title: String, result: ActionResult },
	/// Several of these, in order.
	Many(Vec<Cmd>),
}

/// The answer to a `Cmd` that a view asked, delivered to `View::answer` of the same widget.
#[derive(Debug, Clone)]
pub enum Answer {
	History {
		range: String,
		result: Result<HistoryAnswer, String>,
	},
	Log {
		before: Option<i64>,
		result: Result<LogAnswer, String>,
	},
	Action {
		action: String,
		end: ActionEnd,
	},
}

/// How an action asked for by `Cmd::Run` ended.
#[derive(Debug, Clone)]
pub enum ActionEnd {
	/// It ran: `ok`, and for a command its exit code, whether it timed out, its output.
	Done(ActionResult),
	/// It was refused or failed: why, in words.
	Failed(String),
	/// The person said no, or closed what asked.
	Cancelled,
}

/// A widget on a dashboard. See the module's documentation.
pub trait View {
	/// Rows it wants at `width` columns, its borders included; 0 hides it.
	fn height(&self, cx: &Cx, width: u16) -> u16;

	/// Draws it into `area`; `focused` while it has the focus.
	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool);

	/// A key while it has the focus.
	fn key(&mut self, _cx: &Cx, _key: KeyEvent) -> Outcome {
		Outcome::Ignored
	}

	/// Text pasted while it has the focus (bracketed paste: never as keys). Only a view typing
	/// text takes it, as text; `Ignored` everywhere else, so a paste never presses anything.
	fn paste(&mut self, _cx: &Cx, _text: &str) -> Outcome {
		Outcome::Ignored
	}

	/// Its dashboard leaves the screen (another tab, a page opened over it, back): what it was to
	/// send once keys stopped is sent now, or dropped, never later when the page comes back.
	fn leave(&mut self, _cx: &Cx) -> Outcome {
		Outcome::Ignored
	}

	/// Whether the focus stops on it.
	fn focusable(&self, _cx: &Cx) -> bool {
		true
	}

	/// A `data` line with its dashboard came: `cx.state` is this line's state, `cx.t` its time,
	/// `cx.line_history` its history. For what keeps every line; most views need nothing here.
	fn data(&mut self, _cx: &Cx) -> Outcome {
		Outcome::Ignored
	}

	/// The clock moved on (about twice a second) while its dashboard is on screen: for what is sent
	/// once keys stop (a slider's value), `cx.now` the time.
	fn tick(&mut self, _cx: &Cx) -> Outcome {
		Outcome::Ignored
	}

	/// The answer to a `Cmd` it asked for; it may ask for more (the next page, a toast).
	fn answer(&mut self, _cx: &Cx, _answer: Answer) -> Outcome {
		Outcome::Ignored
	}

	/// A click at (`x`, `y`) inside its area, after the app gave it the focus.
	fn click(&mut self, _cx: &Cx, _x: u16, _y: u16) -> Outcome {
		Outcome::Ignored
	}

	/// The mouse's wheel at (`x`, `y`) inside its area, `rows` down (up when negative), focus or
	/// not: a view that scrolls inside itself (a table, a log) takes it while it can; `Ignored`
	/// scrolls the dashboard.
	fn wheel(&mut self, _cx: &Cx, _x: u16, _y: u16, _rows: i32) -> Outcome {
		Outcome::Ignored
	}

	/// The row (from the top of its area) to keep on screen while it has the focus: a table's
	/// selected row. The app scrolls the dashboard to it.
	fn cursor(&self, _cx: &Cx) -> Option<u16> {
		None
	}

	/// Containers (`group`) only: the part of `area` its children are laid out in; none while they
	/// are hidden (folded). `height` is then its own rows, the children's added by the app.
	fn inner(&self, _cx: &Cx, _area: Rect) -> Option<Rect> {
		None
	}

	/// The connection went: what is live (a log's lines, a player's position) goes with it.
	fn clear(&mut self) {}
}

/// The view of a widget, by its type; one this client doesn't know is drawn as saying so.
pub fn make(w: &Widget) -> Box<dyn View> {
	match w.kind.as_str() {
		"value" => Box::new(value::Value::new(w)),
		"gauge" => Box::new(gauge::Gauge::new(w)),
		"meter" => Box::new(meter::Meter::new(w)),
		"status" => Box::new(status::Status::new(w)),
		"bars" => Box::new(bars::Bars::new(w)),
		"graph" => Box::new(graph::Graph::new(w)),
		"list" => Box::new(list::List::new(w)),
		"table" => Box::new(table::Table::new(w)),
		"button" => Box::new(button::Button::new(w)),
		"toggle" => Box::new(toggle::Toggle::new(w)),
		"select" => Box::new(select::Select::new(w)),
		"slider" => Box::new(slider::Slider::new(w)),
		"text" => Box::new(text::Text::new(w)),
		"group" => Box::new(group::Group::new(w)),
		"media" => Box::new(media::Media::new(w)),
		"timeline" => Box::new(timeline::Timeline::new(w)),
		"log" => Box::new(log::Log::new(w)),
		_ => Box::new(unknown::Unknown::new(w)),
	}
}
