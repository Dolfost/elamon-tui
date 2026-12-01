//! `table`: rows from a collection, in a card. Its caption; a search field and the orders it
//! offers (asked of the stream) with how many rows there are; the columns' labels; then its rows,
//! a figure right-aligned and a bar where a column is one, coloured by the row's level. A table
//! that is all of its dashboard (Processes) takes the screen's height, another a part of it; past
//! that its rows scroll inside it.
//!
//! ↑/↓ PgUp/PgDn Home/End choose a row (kept on the same row as the rows move); Enter or → opens it
//! under itself (what `expand` adds, the columns the width left out, its actions), ← or Esc closes
//! it; `a` runs the row's action (a small menu when it has several), `o` opens its link
//! (`row_open`); `/` searches the rows it has, Esc clears that; `s` (`S`) the next (previous) order;
//! space folds one with `collapsed`. A table whose rows do nothing (Overview's storage) is one
//! thing to the focus: Enter opens the dashboard it opens.
pub(super) mod field;
mod fit;
pub(super) mod kept;
mod rows;
#[cfg(test)]
mod tests;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};
use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Map, Value};
use unicode_width::UnicodeWidthStr;

use super::common::{
	DASH, Frame, accent, bar, caption, card_head, compact, fill, frame_note, head_rest, level_color, put, put_right, wrap,
};
use super::{ActionEnd, Answer, Cmd, Cx, Outcome, View};
use crate::actions::settle::Presses;
use crate::format;
use crate::proto::ui::Dashboard;
use crate::proto::{Row, Widget};
use field::{Edit, Field};
use fit::{Fit, Want};

pub use rows::link_url;

/// Opens a row's link (`row_open`) at `host`, the address this client reaches the computer at: a
/// web page with `xdg-open`, in a graphical session that has one; else it is only shown. What the
/// status line says of it.
pub fn open_link(url: &str, host: &str) -> String {
	let url = link_url(url, host);
	// macOS always has a session to open a page in, and its opener is `open`.
	let mac = cfg!(target_os = "macos");
	let graphical = mac
		|| ["WAYLAND_DISPLAY", "DISPLAY"]
			.iter()
			.any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
	if rows::is_web_link(&url) && graphical {
		let child = std::process::Command::new(if mac { "open" } else { "xdg-open" })
			.arg(&url)
			.stdin(std::process::Stdio::null())
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null())
			.spawn();
		if let Ok(mut child) = child {
			// Waited for apart, so it leaves no zombie behind.
			std::thread::spawn(move || child.wait());
			return format!("Opening {url}");
		}
	}
	format!("Link: {url}")
}

/// Rows a table holds to draw at most (a `limit` may be 10 000).
const ROWS_MAX: usize = 2000;
/// A search's length at most.
const SEARCH_MAX: usize = 100;
/// A field of a row's details longer than this is set on lines of its own, like a command line.
const LONG_FIELD: usize = 40;
/// A long field's lines at most.
const LONG_LINES: usize = 8;
/// Cells a long field's text has beside its label at least; else the label goes on a line above it.
const LONG_ROOM_LEAST: u16 = 24;
/// A column of words is never wider than this.
const WORDS_MAX: u16 = 28;
/// Rows a table that isn't all of its dashboard shows before it scrolls: a part of the screen.
const BODY_LEAST: u16 = 6;
const BODY_MOST: u16 = 20;
/// Cells a row's details are set in from the row's.
const SHEET_INDENT: u16 = 2;

/// The page's words (strings.js).
const LOADING: &str = "Loading…";
const EMPTY: &str = "Nothing here right now";
const GONE: &str = "No longer in the list. These are its last readings.";
const OPEN_LINK: &str = "Open the link";
const CONTROL_OFF: &str = "Control is off on this computer";

struct Column {
	field: String,
	label: Option<String>,
	format: Option<String>,
	unit: Option<String>,
	/// `bar.max`: a number, a field of the row, or "top".
	bar: Option<Value>,
	grow: bool,
}

impl Column {
	fn from(v: &Value) -> Column {
		let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
		Column {
			field: s("field").unwrap_or_default(),
			label: s("label").filter(|l| !l.is_empty()),
			format: s("format"),
			unit: s("unit").filter(|u| !u.is_empty()),
			bar: v.get("bar").and_then(|b| b.get("max")).filter(|m| !m.is_null()).cloned(),
			grow: v.get("grow").and_then(Value::as_bool) == Some(true),
		}
	}

	/// Whether it holds figures (right-aligned) rather than words.
	fn figure(&self) -> bool {
		!rows::is_text(self.format.as_deref())
	}

	/// A cell's text by the column's format and unit; none while the row hasn't it.
	fn text(&self, cx: &Cx, row: &Row) -> Option<String> {
		let v = row.f.get(&self.field)?;
		if self.format.as_deref() == Some("time")
			&& let Some(x) = v.as_f64()
		{
			// `time` reads seconds, but the activity's `t` is in milliseconds.
			return Some(format::time(x, self.field == "t" || self.unit.as_deref() == Some("ms")));
		}
		if let Value::Array(items) = v {
			let parts: Vec<String> = items
				.iter()
				.filter_map(|x| format::value(x, self.format.as_deref(), self.unit.as_deref(), cx.opts))
				.collect();
			return (!parts.is_empty()).then(|| parts.join(" · "));
		}
		format::value(v, self.format.as_deref(), self.unit.as_deref(), cx.opts).filter(|t| !t.trim().is_empty())
	}

	/// A cell's text; a dash while the row hasn't it.
	fn cell(&self, cx: &Cx, row: &Row) -> String {
		self.text(cx, row).unwrap_or_else(|| DASH.into())
	}

	/// The widest figure its format writes, so a column doesn't move as its values change.
	fn longest(&self, cx: &Cx) -> Option<String> {
		let (f, u) = (self.format.as_deref(), self.unit.as_deref());
		let n = |v: f64| Some(format::number(v, f, u, cx.opts));
		match f? {
			"percent" | "temp" => n(888.0),
			"bytes" => n(1000.0 * 1024.0 * 1024.0),
			"rate" if u == Some("bit/s") || (u.is_none() && cx.opts.network_bits) => n(888.0e6),
			"rate" => n(1000.0 * 1024.0 * 1024.0),
			"mhz" | "rpm" => n(8880.0),
			"watts" | "wh" => n(888.8),
			"load" => n(88.8),
			"duration" => Some(format::duration(23.0 * 3600.0 + 59.0 * 60.0)),
			"time" => Some(format::time(1_700_000_000.0, false)),
			_ => None,
		}
	}

	fn name(&self) -> &str {
		self.label.as_deref().unwrap_or(&self.field)
	}
}

/// What a row offers of the table's row actions: the dashboard one opens (`<open>.<key>`) while
/// `ui` has it, or the action one runs while `ui` has that.
struct RowButton {
	label: String,
	opens: Option<String>,
	runs: Option<(String, Map<String, Value>)>,
}

/// What a click at a place of the last drawing means.
#[derive(Debug, Clone, PartialEq)]
enum Hit {
	Title,
	Row(String),
	Sort(Option<String>),
	Search,
	/// A row's action, by the row's key and its place among the row's buttons.
	Action(String, usize),
	Link(String),
	MenuItem(usize),
}

/// The small menu of a row's actions, while open.
struct Menu {
	key: String,
	at: usize,
}

/// The rows as listed: searched, in the order asked, and the opened row that left the list.
struct Shown {
	rows: Vec<Row>,
	/// The opened row, no longer in the list: its last readings.
	gone: Option<String>,
	/// Rows the state has.
	received: usize,
	total: Option<u64>,
	loading: bool,
}

/// What a line of an opened row's details holds: text at a cell from its start, and how it reads.
type SheetLine = Vec<(u16, String, Ink)>;

#[derive(Debug, Clone, PartialEq)]
enum Ink {
	Label,
	Value,
	Warn,
	Key,
	Button(Hit, bool),
}

/// The rows laid out at a width: how wide each column is, and where each row's line is.
struct Layout {
	fit: Fit,
	wants: Vec<Want>,
	/// Each row's line among the body's lines.
	starts: Vec<usize>,
	lines: usize,
	/// The opened row, by its place, and its details' lines.
	sheet: Option<(usize, Vec<SheetLine>)>,
	/// Each cell's text at this width, by row and column (figures labelled in a tile).
	cells: Vec<Vec<String>>,
}

pub struct Table {
	columns: Vec<Column>,
	expand: Vec<Column>,
	/// The row chosen, by key, so it stays chosen as rows move; its place, for when it goes.
	selected: Option<String>,
	sel_at: usize,
	/// The row opened, by key, with its last readings, and its place.
	opened: Option<Row>,
	opened_at: usize,
	/// The first of the body's lines on screen.
	scroll: usize,
	/// The chosen row's line on screen, kept there as rows move around it.
	pin: Option<usize>,
	/// Bring the chosen row into view at the next drawing.
	reveal: bool,
	search: Field,
	menu: Option<Menu>,
	/// The row action running ("action/key/button"): the others wait.
	busy: Option<String>,
	/// Tells a deliberate press of a row action or a link from a key held down.
	presses: Presses,
	folded: Option<bool>,
	/// From the last drawing, for keys and the mouse: the body's lines on screen, all of them, and
	/// what is where.
	body: u16,
	lines: usize,
	hits: Vec<(Rect, Hit)>,
	/// Counts the `data` lines: its rows are new with each.
	generation: u64,
	/// The rows listed and laid out, as last worked out: a table of hundreds is asked its height,
	/// row and drawing several times a frame, its rows change once a line.
	shown_kept: RefCell<Option<(ShownKey, Rc<Shown>)>>,
	layout_kept: RefCell<Option<(LayoutKey, Rc<Layout>)>>,
	/// Its widget's id, to keep what it holds for the view made after it.
	id: String,
}

/// What a table's next view goes on with (see `kept`): its search, the rows chosen and opened.
struct Kept {
	/// The search as typed (maybe still being typed).
	search: Field,
	selected: Option<String>,
	sel_at: usize,
	opened: Option<Row>,
	opened_at: usize,
	scroll: usize,
	busy: Option<String>,
}

/// What the rows listed follow from.
#[derive(Debug, Clone, PartialEq)]
struct ShownKey {
	generation: u64,
	state: bool,
	search: String,
	sort: Option<String>,
	opened: Option<String>,
}

/// What their layout follows from besides.
#[derive(Debug, Clone, PartialEq)]
struct LayoutKey {
	shown: ShownKey,
	width: u16,
	busy: Option<String>,
	control_on: bool,
}

impl Table {
	pub fn new(w: &Widget) -> Table {
		let mut t = Table::made(w);
		if let Some(k) = kept::take::<Kept>(&t.id) {
			t.search = k.search;
			t.selected = k.selected;
			t.sel_at = k.sel_at;
			t.opened = k.opened;
			t.opened_at = k.opened_at;
			t.scroll = k.scroll;
			t.busy = k.busy;
		}
		t
	}

	/// Keeps what it holds for the view of its widget made after it.
	fn stash(&mut self) {
		kept::put(
			&self.id,
			Kept {
				search: self.search.clone(),
				selected: self.selected.take(),
				sel_at: self.sel_at,
				opened: self.opened.take(),
				opened_at: self.opened_at,
				scroll: self.scroll,
				busy: self.busy.take(),
			},
		);
	}

	fn made(w: &Widget) -> Table {
		Table {
			id: w.id.clone(),
			columns: w.list("columns").iter().map(Column::from).collect(),
			presses: Presses::default(),
			expand: w.list("expand").iter().map(Column::from).collect(),
			selected: None,
			sel_at: 0,
			opened: None,
			opened_at: 0,
			scroll: 0,
			pin: None,
			reveal: false,
			search: Field::new(SEARCH_MAX),
			menu: None,
			busy: None,
			folded: None,
			body: 0,
			lines: 0,
			hits: Vec::new(),
			generation: 0,
			shown_kept: RefCell::new(None),
			layout_kept: RefCell::new(None),
		}
	}

	fn shown_key(&self, cx: &Cx) -> ShownKey {
		ShownKey {
			generation: self.generation,
			state: cx.state.is_some(),
			search: self.search.text().to_owned(),
			sort: cx.sort_asked.map(str::to_owned),
			opened: self.opened.as_ref().map(|o| o.key.clone()),
		}
	}

	/// The rows listed, as kept while what they follow from stays.
	fn shown(&self, cx: &Cx) -> Rc<Shown> {
		let key = self.shown_key(cx);
		if let Some((k, s)) = self.shown_kept.borrow().as_ref()
			&& *k == key
		{
			return s.clone();
		}
		let s = Rc::new(self.list(cx));
		*self.shown_kept.borrow_mut() = Some((key, s.clone()));
		s
	}

	/// The rows laid out at `width`, as kept while what they follow from stays.
	fn layout(&self, cx: &Cx, shown: &Shown, width: u16) -> Rc<Layout> {
		let key = LayoutKey {
			shown: self.shown_key(cx),
			width,
			busy: self.busy.clone(),
			control_on: cx.control_on,
		};
		if let Some((k, l)) = self.layout_kept.borrow().as_ref()
			&& *k == key
		{
			return l.clone();
		}
		let l = Rc::new(self.lay_out(cx, shown, width));
		*self.layout_kept.borrow_mut() = Some((key, l.clone()));
		l
	}

	// ---- what it is ------------------------------------------------------------------------------

	fn grow(&self) -> usize {
		self.columns.iter().position(|c| c.grow).unwrap_or(0)
	}

	fn foldable(cx: &Cx) -> bool {
		cx.widget.collapsed().is_some()
	}

	fn is_folded(&self, cx: &Cx) -> bool {
		Self::foldable(cx)
			&& self
				.folded
				.or_else(|| cx.choice("folded").and_then(Value::as_bool))
				.or(cx.widget.collapsed())
				.unwrap_or(false)
	}

	fn searchable(cx: &Cx) -> bool {
		cx.widget.bool("search") == Some(true)
	}

	/// The dashboard it is on.
	fn home<'a>(cx: &Cx<'a>) -> Option<&'a Dashboard> {
		cx.ui
			.dashboards
			.iter()
			.find(|d| d.all_widgets().iter().any(|w| w.id == cx.widget.id))
	}

	/// All of its dashboard (Processes, the activity log): it takes the screen's height.
	fn is_main(cx: &Cx) -> bool {
		!cx.in_group && Self::home(cx).is_some_and(|d| d.widgets.len() == 1)
	}

	/// A tile: on a tab, opening a dashboard; its figures named beside them, no heading.
	fn is_tile(cx: &Cx) -> bool {
		cx.opens().is_some() && Self::home(cx).is_some_and(|d| cx.ui.tab_ids().contains(&d.id))
	}

	/// Whether its rows do something (open, act, link): then a row is chosen.
	fn rows_act(&self, cx: &Cx, fit: &Fit) -> bool {
		!self.expand.is_empty()
			|| !cx.widget.list("row_actions").is_empty()
			|| cx.widget.str("row_open").is_some()
			|| (0..self.columns.len()).any(|i| !fit.shown(i))
	}

	/// Its own order and the others it offers.
	fn sorts(cx: &Cx) -> Vec<String> {
		let mut out: Vec<String> = Vec::new();
		for f in Self::own_sort(cx).into_iter().chain(cx.widget.strings("sorts")) {
			if !out.contains(&f) {
				out.push(f);
			}
		}
		out
	}

	fn own_sort(cx: &Cx) -> Option<String> {
		cx.widget
			.object("sort")
			.and_then(|s| s.get("field"))
			.and_then(Value::as_str)
			.map(str::to_owned)
	}

	/// The order it is in now: the one asked, or its own.
	fn sort_now(cx: &Cx) -> Option<String> {
		cx.sort_asked.map(str::to_owned).or_else(|| Self::own_sort(cx))
	}

	fn sort_label(&self, cx: &Cx, field: &str) -> String {
		cx.widget
			.object("sort_labels")
			.and_then(|l| l.get(field))
			.and_then(Value::as_str)
			.map(str::to_owned)
			.or_else(|| {
				self.columns
					.iter()
					.chain(&self.expand)
					.find(|c| c.field == field)
					.and_then(|c| c.label.clone())
			})
			.unwrap_or_else(|| {
				let mut c = field.chars();
				c.next()
					.map(|f| f.to_uppercase().collect::<String>() + c.as_str())
					.unwrap_or_default()
			})
	}

	// ---- its rows ---------------------------------------------------------------------------------

	fn list(&self, cx: &Cx) -> Shown {
		let Some(s) = cx.st() else {
			return Shown {
				rows: Vec::new(),
				gone: None,
				received: 0,
				total: None,
				loading: true,
			};
		};
		let mut all = s.rows();
		all.truncate(ROWS_MAX);
		let received = all.len();
		// In the order asked until the stream sends it so (it agrees with the stream's after).
		if let Some(f) = cx.sort_asked.filter(|f| Self::own_sort(cx).as_deref() != Some(*f)) {
			rows::order_desc(&mut all, f);
		}
		let mut gone = None;
		let opened_left = self.opened.as_ref().filter(|o| !all.iter().any(|r| r.key == o.key)).cloned();
		let mut listed = if Self::searchable(cx) {
			rows::search(all, &rows::search_fields(cx.widget), self.search.text())
		} else {
			all
		};
		if let Some(o) = opened_left {
			gone = Some(o.key.clone());
			let at = self.opened_at.min(listed.len());
			listed.insert(at, o);
		}
		Shown {
			rows: listed,
			gone,
			received,
			total: s.total(),
			loading: false,
		}
	}

	/// The chosen row's place: by its key, else where the last one was.
	fn sel_index(&self, rows: &[Row]) -> Option<usize> {
		if rows.is_empty() {
			return None;
		}
		Some(
			self.selected
				.as_ref()
				.and_then(|k| rows.iter().position(|r| &r.key == k))
				.unwrap_or(self.sel_at.min(rows.len() - 1)),
		)
	}

	fn buttons(cx: &Cx, row: &Row) -> Vec<RowButton> {
		let mut out = Vec::new();
		for ra in cx.widget.list("row_actions") {
			let label = ra.get("label").and_then(Value::as_str).filter(|l| !l.is_empty());
			if let Some(open) = ra.get("open").and_then(Value::as_str) {
				let target = format!("{open}.{}", row.key);
				if cx.can_open(&target) {
					let title = cx.ui.dashboard(&target).map(|d| d.title.clone()).filter(|t| !t.is_empty());
					out.push(RowButton {
						label: label.map(str::to_owned).or(title).unwrap_or_else(|| target.clone()),
						opens: Some(target),
						runs: None,
					});
				}
			} else if let Some(action) = ra.get("action").and_then(Value::as_str).and_then(|a| cx.action(a)) {
				let template = ra.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
				out.push(RowButton {
					label: label.unwrap_or(&action.name).to_owned(),
					opens: None,
					runs: Some((action.id.clone(), rows::fill_params(&template, &row.f))),
				});
			}
		}
		out
	}

	fn link_of(cx: &Cx, row: &Row) -> Option<String> {
		cx.widget
			.str("row_open")
			.and_then(|f| row.f.get(f))
			.and_then(Value::as_str)
			.filter(|u| !u.trim().is_empty())
			.map(str::to_owned)
	}

	fn name_of(&self, cx: &Cx, row: &Row) -> String {
		self.columns
			.get(self.grow())
			.and_then(|c| c.text(cx, row))
			.unwrap_or_else(|| row.key.clone())
	}

	// ---- laying it out ----------------------------------------------------------------------------

	/// What each column wants at its widest, over every row there is (not only a search's).
	fn wants(&self, cx: &Cx, all: &[Row], tile: bool) -> Vec<Want> {
		let grow = self.grow();
		let sort = Self::sort_now(cx);
		self.columns
			.iter()
			.enumerate()
			.map(|(i, c)| {
				let label = if tile {
					0
				} else {
					c.label.as_deref().map_or(0, |l| l.width() as u16)
				};
				let named = |t: String| match (&c.label, tile && c.figure() && i != grow) {
					(Some(l), true) => format!("{t} {l}"),
					_ => t,
				};
				let longest = c.longest(cx).map(named).map_or(0, |t| t.width() as u16);
				let cells = all.iter().map(|r| named(c.cell(cx, r)).width() as u16).max().unwrap_or(1);
				let mut text = label.max(longest).max(cells).max(1);
				if !c.figure() && i != grow {
					text = text.min(WORDS_MAX);
				}
				// The first columns, the one ordered by and a bar's are kept the longest.
				let mut keep = 100u16.saturating_sub(i as u16);
				if sort.as_deref() == Some(c.field.as_str()) {
					keep += 200;
				}
				if c.bar.is_some() {
					keep += 100;
				}
				Want {
					text,
					words: !c.figure(),
					grow: i == grow,
					bar: c.bar.is_some(),
					keep,
				}
			})
			.collect()
	}

	fn lay_out(&self, cx: &Cx, shown: &Shown, width: u16) -> Layout {
		let tile = Self::is_tile(cx);
		let all = cx.st().map(|s| s.rows()).unwrap_or_default();
		let wants = self.wants(cx, &all, tile);
		let fit = fit::fit(&wants, width);
		let grow = self.grow();
		let cells: Vec<Vec<String>> = shown
			.rows
			.iter()
			.map(|r| {
				self.columns
					.iter()
					.enumerate()
					.map(|(i, c)| match (&c.label, tile && c.figure() && i != grow) {
						(Some(l), true) => format!("{} {l}", c.cell(cx, r)),
						_ => c.cell(cx, r),
					})
					.collect()
			})
			.collect();
		let open = self.opened.as_ref().and_then(|o| shown.rows.iter().position(|r| r.key == o.key));
		let sheet = open.map(|i| {
			let row = &shown.rows[i];
			(i, self.sheet(cx, row, &fit, shown.gone.as_deref() == Some(row.key.as_str()), width))
		});
		let mut starts = Vec::with_capacity(shown.rows.len());
		let mut line = 0;
		for i in 0..shown.rows.len() {
			starts.push(line);
			line += 1 + sheet.as_ref().filter(|(at, _)| *at == i).map_or(0, |(_, l)| l.len());
		}
		Layout {
			fit,
			wants,
			starts,
			lines: line,
			sheet,
			cells,
		}
	}

	/// An opened row's details at `width`: that it left the list, its long fields on lines of their
	/// own, the short ones (the columns left out first) flowed, then its actions and link.
	fn sheet(&self, cx: &Cx, row: &Row, fit: &Fit, gone: bool, width: u16) -> Vec<SheetLine> {
		let w = width.saturating_sub(SHEET_INDENT).max(1);
		let mut out: Vec<SheetLine> = Vec::new();
		if gone {
			for l in wrap(GONE, w, 2) {
				out.push(vec![(0, l, Ink::Warn)]);
			}
		}
		let fields: Vec<(&str, String)> = self
			.columns
			.iter()
			.enumerate()
			.filter(|(i, _)| !fit.shown(*i))
			.map(|(_, c)| c)
			.chain(&self.expand)
			.filter_map(|c| c.text(cx, row).map(|t| (c.name(), t)))
			.collect();
		// Long: past a line's worth of words, with line breaks, or more than the width holds beside its label.
		let long = |l: &str, t: &str| t.width() > LONG_FIELD || t.contains('\n') || (l.width() + 1 + t.width()) as u16 > w;
		// The long ones, each its label and its text wrapped under itself; where that leaves the
		// text too little room (a narrow card), the label on a line of its own above it.
		let label_w = fields
			.iter()
			.filter(|(l, t)| long(l, t))
			.map(|(l, _)| l.width() as u16)
			.max()
			.unwrap_or(0);
		let stacked = label_w + 2 + LONG_ROOM_LEAST > w;
		for (label, text) in fields.iter().filter(|(l, t)| long(l, t)) {
			if stacked {
				out.push(vec![(0, (*label).to_owned(), Ink::Label)]);
				for l in wrap(text, w.saturating_sub(2).max(1), LONG_LINES) {
					out.push(vec![(2, l, Ink::Value)]);
				}
				continue;
			}
			for (k, l) in wrap(text, w - label_w - 2, LONG_LINES).into_iter().enumerate() {
				let mut line = Vec::new();
				if k == 0 {
					line.push((0, (*label).to_owned(), Ink::Label));
				}
				line.push((label_w + 2, l, Ink::Value));
				out.push(line);
			}
		}
		// The short ones side by side: "User vladyslav   PID 4242".
		let mut line: SheetLine = Vec::new();
		let mut at = 0u16;
		for (label, text) in fields.iter().filter(|(l, t)| !long(l, t)) {
			let lw = label.width() as u16;
			let tw = text.width() as u16;
			let chunk = lw + 1 + tw;
			if at > 0 && at + 3 + chunk > w {
				out.push(std::mem::take(&mut line));
				at = 0;
			} else if at > 0 {
				at += 3;
			}
			line.push((at, (*label).to_owned(), Ink::Label));
			line.push((at + lw + 1, super::common::fit(text, w.saturating_sub(at + lw + 1)), Ink::Value));
			at += chunk;
		}
		if !line.is_empty() {
			out.push(line);
		}
		// Its actions and its link, each to click; the keys that run them before.
		let buttons = Self::buttons(cx, row);
		let link = Self::link_of(cx, row);
		if !buttons.is_empty() || link.is_some() {
			let mut line: SheetLine = Vec::new();
			let mut at = 0u16;
			if !buttons.is_empty() {
				line.push((at, "a".into(), Ink::Key));
				at += 2;
				for (k, b) in buttons.iter().enumerate() {
					if k > 0 {
						line.push((at, "·".into(), Ink::Key));
						at += 2;
					}
					let busy = self
						.busy
						.as_ref()
						.is_some_and(|x| b.runs.as_ref().is_some_and(|(a, _)| *x == format!("{a}/{}/{k}", row.key)));
					let text = if busy { format!("{}…", b.label) } else { b.label.clone() };
					let on = !gone && (b.runs.is_none() || (cx.control_on && self.busy.is_none()));
					let tw = text.width() as u16;
					line.push((at, text, Ink::Button(Hit::Action(row.key.clone(), k), on)));
					at += tw + 1;
				}
				if !cx.control_on && buttons.iter().any(|b| b.runs.is_some()) {
					let t = "(control is off)".to_owned();
					let tw = t.width() as u16;
					line.push((at, t, Ink::Key));
					at += tw + 1;
				}
				at += 2;
			}
			if link.is_some() {
				line.push((at, "o".into(), Ink::Key));
				line.push((at + 2, OPEN_LINK.into(), Ink::Button(Hit::Link(row.key.clone()), true)));
			}
			out.push(line);
		}
		out
	}

	/// Rows over the body: the caption, the search and orders (one line, two when narrow), the heading.
	fn head_rows(&self, cx: &Cx, width: u16) -> u16 {
		let tile = Self::is_tile(cx);
		u16::from(cx.widget.has_caption())
			+ self.controls_rows(cx, width)
			+ u16::from(!tile && self.columns.iter().any(|c| c.label.is_some()))
	}

	/// The search and orders' lines: none, one, or two where they don't fit side by side.
	fn controls_rows(&self, cx: &Cx, width: u16) -> u16 {
		let search = Self::searchable(cx);
		let sorts = Self::sorts(cx).len() > 1;
		match (search, sorts) {
			(false, false) => 0,
			(true, true) if self.search_w(cx) + 2 + self.order_w(cx) + 2 + 12 > width => 2,
			_ => 1,
		}
	}

	/// The search field's cells at least.
	fn search_w(&self, _cx: &Cx) -> u16 {
		24
	}

	/// The orders' cells: "Order  CPU  Memory  GPU  Disk".
	fn order_w(&self, cx: &Cx) -> u16 {
		5 + Self::sorts(cx)
			.iter()
			.map(|f| self.sort_label(cx, f).width() as u16 + 2)
			.sum::<u16>()
	}

	/// The body's lines on screen, for `lines` of rows; at least `least` (what an opened row or the
	/// menu needs beside its row) as far as the screen goes.
	fn body_rows(&self, cx: &Cx, head: u16, lines: usize, least: usize) -> u16 {
		let lines = (lines.max(1)).min(u16::MAX as usize) as u16;
		let least = least.min(u16::MAX as usize) as u16;
		let screen = cx.viewport.saturating_sub(Frame::of(cx).rows() + head).max(BODY_LEAST);
		if Self::is_main(cx) {
			return screen;
		}
		let part = (cx.viewport / 2).clamp(BODY_LEAST, BODY_MOST).max(least).min(screen);
		lines.max(least).min(part)
	}

	/// The body's lines an opened row of `sheet` lines (with its row and one after), or the menu of
	/// actions (under its row, in a table of a few rows: down to it), need on screen.
	fn least(&self, cx: &Cx, sheet: usize, shown: &Shown, layout: &Layout) -> usize {
		let sheet = if sheet > 0 { sheet + 2 } else { 0 };
		let menu = self.menu.as_ref().map_or(0, |m| {
			let Some(i) = shown.rows.iter().position(|r| r.key == m.key) else {
				return 0;
			};
			let line = layout.starts.get(i).copied().unwrap_or(0);
			let n = Self::buttons(cx, &shown.rows[i]).len();
			// Its row, then the menu's items and borders.
			(line + 1 + n + 2).min(layout.lines.max(1) + n + 2)
		});
		sheet.max(menu)
	}

	/// Where the body's window starts: the chosen row kept where it was on screen as rows move, and
	/// brought into view when asked; never past the end.
	fn window(&self, sel: Option<(usize, usize)>, lines: usize, body: usize) -> usize {
		let mut scroll = self.scroll;
		if let (Some((line, _)), Some(pin)) = (sel, self.pin) {
			scroll = line.saturating_sub(pin);
		}
		if let (Some((line, span)), true) = (sel, self.reveal) {
			let span = span.min(body.max(1));
			if line < scroll {
				scroll = line;
			} else if line + span > scroll + body {
				scroll = (line + span).saturating_sub(body);
			}
		}
		scroll.min(lines.saturating_sub(body))
	}

	// ---- acting -----------------------------------------------------------------------------------

	/// The first row chosen, at the top: a search found other rows.
	fn back_to_the_top(&mut self) {
		self.selected = None;
		self.sel_at = 0;
		self.scroll = 0;
		self.pin = None;
		self.reveal = true;
	}

	fn choose(&mut self, rows: &[Row], i: usize) {
		if let Some(r) = rows.get(i) {
			self.selected = Some(r.key.clone());
			self.sel_at = i;
			self.reveal = true;
		}
	}

	/// Enter on the chosen row: its details opened or closed; else its link, else the dashboard the
	/// table opens.
	fn press(&mut self, cx: &Cx, repeat: bool) -> Outcome {
		let shown = self.shown(cx);
		let layout = self.layout(cx, &shown, self.width_hint(cx));
		if !self.rows_act(cx, &layout.fit) {
			return cx.opens().map(|d| Outcome::Cmd(Cmd::Open(d.to_owned()))).unwrap_or_default();
		}
		let Some(i) = self.sel_index(&shown.rows) else {
			return Outcome::Consumed;
		};
		let row = &shown.rows[i];
		let has_sheet =
			!self.expand.is_empty() || !Self::buttons(cx, row).is_empty() || (0..self.columns.len()).any(|c| !layout.fit.shown(c));
		if !has_sheet {
			return self.link(cx, row, repeat);
		}
		if self.opened.as_ref().is_some_and(|o| o.key == row.key) {
			self.opened = None;
		} else {
			self.opened = Some(row.clone());
			self.opened_at = i;
		}
		self.reveal = true;
		Outcome::Consumed
	}

	fn link(&mut self, cx: &Cx, row: &Row, repeat: bool) -> Outcome {
		// One link opened a press: a key held down doesn't open a browser tab a repeat.
		if !self.presses.take(cx.now, repeat) {
			return Outcome::Consumed;
		}
		match Self::link_of(cx, row) {
			Some(url) => Outcome::Cmd(Cmd::Link(url)),
			None => Outcome::Consumed,
		}
	}

	/// Runs button `k` of `row`: opens its dashboard or asks for its action.
	fn run(&mut self, cx: &Cx, row: &Row, k: usize, gone: bool, repeat: bool) -> Outcome {
		let buttons = Self::buttons(cx, row);
		let Some(b) = buttons.get(k) else {
			return Outcome::Consumed;
		};
		self.menu = None;
		if let Some(d) = &b.opens {
			return Outcome::Cmd(Cmd::Open(d.clone()));
		}
		let Some((action, params)) = &b.runs else {
			return Outcome::Consumed;
		};
		if gone {
			return Outcome::Cmd(Cmd::Toast(format!("{} is no longer in the list", self.name_of(cx, row))));
		}
		if !cx.control_on {
			return Outcome::Cmd(Cmd::Toast(CONTROL_OFF.into()));
		}
		// A key held down runs it once, and not again when its answer comes while still held.
		if !self.presses.take(cx.now, repeat) {
			return Outcome::Consumed;
		}
		if self.busy.is_some() {
			return Outcome::Cmd(Cmd::Toast("Another action of this table is being run".into()));
		}
		self.busy = Some(format!("{action}/{}/{k}", row.key));
		Outcome::Cmd(Cmd::Run {
			action: action.clone(),
			params: params.clone(),
			phrase: Some(format!("{} {}", b.label, self.name_of(cx, row))),
		})
	}

	/// `a`: the chosen row's action run, or the menu of its several.
	fn actions(&mut self, cx: &Cx, repeat: bool) -> Outcome {
		let shown = self.shown(cx);
		let Some(i) = self.sel_index(&shown.rows) else {
			return Outcome::Ignored;
		};
		let row = shown.rows[i].clone();
		let gone = shown.gone.as_deref() == Some(row.key.as_str());
		match Self::buttons(cx, &row).len() {
			0 => Outcome::Ignored,
			1 => self.run(cx, &row, 0, gone, repeat),
			_ => {
				self.menu = Some(Menu { key: row.key, at: 0 });
				self.reveal = true;
				Outcome::Consumed
			}
		}
	}

	fn row_by_key(&self, cx: &Cx, key: &str) -> Option<(Row, bool)> {
		let shown = self.shown(cx);
		let gone = shown.gone.as_deref() == Some(key);
		shown.rows.iter().find(|r| r.key == key).map(|r| (r.clone(), gone))
	}

	fn menu_key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let repeat = key.kind == KeyEventKind::Repeat;
		let Some(menu) = &self.menu else { return Outcome::Ignored };
		let Some((row, gone)) = self.row_by_key(cx, &menu.key) else {
			self.menu = None;
			return Outcome::Consumed;
		};
		let n = Self::buttons(cx, &row).len();
		let at = menu.at;
		match key.code {
			KeyCode::Up | KeyCode::Char('k') => {
				if let Some(m) = &mut self.menu {
					m.at = (at + n.max(1) - 1) % n.max(1);
				}
				Outcome::Consumed
			}
			KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
				if let Some(m) = &mut self.menu {
					m.at = (at + 1) % n.max(1);
				}
				Outcome::Consumed
			}
			// Enter or its number runs it; → only moves through, as it does elsewhere.
			KeyCode::Enter => self.run(cx, &row, at, gone, repeat),
			KeyCode::Char(c @ '1'..='9') => self.run(cx, &row, c as usize - '1' as usize, gone, repeat),
			KeyCode::Esc | KeyCode::Left | KeyCode::Char('a') | KeyCode::Char('q') => {
				self.menu = None;
				Outcome::Consumed
			}
			_ => Outcome::Consumed,
		}
	}

	fn sort_step(&self, cx: &Cx, by: isize) -> Outcome {
		let sorts = Self::sorts(cx);
		if sorts.len() < 2 {
			return Outcome::Ignored;
		}
		let now = Self::sort_now(cx).unwrap_or_else(|| sorts[0].clone());
		let i = sorts.iter().position(|f| *f == now).unwrap_or(0) as isize;
		let n = sorts.len() as isize;
		let next = sorts[((i + by).rem_euclid(n)) as usize].clone();
		self.sort_to(cx, Some(next))
	}

	/// Asks the stream for `field`'s order: none (or its own) back to its own.
	fn sort_to(&self, cx: &Cx, field: Option<String>) -> Outcome {
		let own = Self::own_sort(cx);
		let asked = field.filter(|f| own.as_ref() != Some(f));
		if asked.as_deref() == cx.sort_asked {
			return Outcome::Consumed;
		}
		Outcome::Cmd(Cmd::Sort(asked))
	}

	/// The width its rows were last laid out at, for keys (which come between drawings).
	fn width_hint(&self, cx: &Cx) -> u16 {
		let cols = Frame::of(cx).cols();
		self.hits
			.iter()
			.find_map(|(r, h)| matches!(h, Hit::Title).then_some(r.width.saturating_sub(cols)))
			.unwrap_or(76)
	}

	fn toggle_fold(&mut self, cx: &Cx) -> Outcome {
		let folded = !self.is_folded(cx);
		self.folded = Some(folded);
		self.menu = None;
		self.search.typing = false;
		Outcome::Cmd(Cmd::Remember("folded".into(), Value::Bool(folded)))
	}

	/// Moves the chosen row by `by` (a key's); Ignored at the edge it moves toward, for the app.
	fn step(&mut self, cx: &Cx, by: isize) -> Outcome {
		let shown = self.shown(cx);
		let layout = self.layout(cx, &shown, self.width_hint(cx));
		if !self.rows_act(cx, &layout.fit) {
			// Rows that do nothing: the body scrolls, while it can.
			let most = self.lines.saturating_sub(self.body as usize);
			let to = (self.scroll as isize + by).clamp(0, most as isize) as usize;
			if to == self.scroll {
				return Outcome::Ignored;
			}
			self.scroll = to;
			return Outcome::Consumed;
		}
		let n = shown.rows.len();
		let Some(i) = self.sel_index(&shown.rows) else {
			return Outcome::Ignored;
		};
		let to = (i as isize + by).clamp(0, n.saturating_sub(1) as isize) as usize;
		if to == i {
			return Outcome::Ignored;
		}
		self.choose(&shown.rows, to);
		Outcome::Consumed
	}
}

impl View for Table {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let shown = self.shown(cx);
		if cx.widget.bool("hide_empty") == Some(true) && !shown.loading && shown.received == 0 {
			return 0;
		}
		// Folded, what it holds on a row (compact, on its title line).
		let f = Frame::of(cx);
		if self.is_folded(cx) {
			return if compact(cx) { 1 } else { 3 };
		}
		let inner = width.saturating_sub(f.cols());
		let head = self.head_rows(cx, inner);
		let layout = self.layout(cx, &shown, inner);
		let sheet = layout.sheet.as_ref().map_or(0, |(_, l)| l.len());
		f.rows() + head + self.body_rows(cx, head, layout.lines, self.least(cx, sheet, &shown, &layout))
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		if !focused {
			self.search.typing = false;
			self.menu = None;
		}
		self.hits.clear();
		let label = cx.widget.label.clone().unwrap_or_default();
		let folded = self.is_folded(cx);
		let title = if Self::foldable(cx) {
			format!("{} {label}", if folded { "▸" } else { "▾" })
		} else {
			label
		};
		let (inner, head) = card_head(cx, area, buf, focused, Some(&title), 0);
		self.hits.push((Rect::new(0, 0, area.width, 1), Hit::Title));
		if folded && compact(cx) {
			let what = self.shown(cx).total.map(|t| format!("{t} rows · ")).unwrap_or_default();
			let used = put(
				buf,
				head.x,
				head.y,
				&format!("{what}folded: space opens it"),
				head.width,
				cx.theme.dim_style(),
			);
			head_rest(buf, head, used);
			return;
		}
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		let theme = cx.theme;
		let dim = theme.dim_style();
		let text = Style::default().fg(theme.text);
		let (x, w) = (inner.x + 1, inner.width - 2);
		let rel = |r: Rect| Rect::new(r.x.saturating_sub(area.x), r.y.saturating_sub(area.y), r.width, r.height);
		let mut y = inner.y;
		let shown = self.shown(cx);
		if folded {
			let what = shown.total.map(|t| format!("{t} rows · ")).unwrap_or_default();
			put(buf, x, y, &format!("{what}folded: space opens it"), w, dim);
			return;
		}
		// The opened row's last readings, while it is in the list.
		if let Some(o) = &self.opened
			&& shown.gone.as_deref() != Some(o.key.as_str())
			&& let Some((i, r)) = shown.rows.iter().enumerate().find(|(_, r)| r.key == o.key)
		{
			self.opened = Some(r.clone());
			self.opened_at = i;
		}
		if cx.widget.has_caption() {
			if let Some(c) = caption(cx) {
				put(buf, x, y, &c, w, dim);
			}
			y += 1;
		}
		// The search, the orders and how many.
		let controls = self.controls_rows(cx, w);
		if controls > 0 {
			let sorts = Self::sorts(cx);
			let mut order_y = y;
			let mut order_x = x;
			let count = if Self::searchable(cx) {
				let total = shown.total.unwrap_or(shown.received as u64);
				let q = self.search.text().trim();
				let found = shown.rows.len() - usize::from(shown.gone.is_some());
				Some(if q.is_empty() || found as u64 == total {
					format!("{total} in all")
				} else {
					format!("{found} of {total}")
				})
			} else {
				None
			};
			let count_w = count.as_ref().map_or(0, |c| c.width() as u16 + 1);
			if Self::searchable(cx) {
				let room = if controls == 2 || sorts.len() < 2 {
					w.saturating_sub(count_w)
				} else {
					self.search_w(cx).max(w.saturating_sub(count_w + self.order_w(cx) + 2) / 2)
				};
				let placeholder = if focused { "Search (/)" } else { "Search" };
				let used = self.search.draw(buf, x, y, room.saturating_sub(1), placeholder, theme);
				self.hits.push((rel(Rect::new(x, y, room.max(used), 1)), Hit::Search));
				if let Some(c) = &count {
					put_right(buf, x + w, y, c, w, dim);
				}
				if controls == 2 {
					order_y = y + 1;
				} else {
					order_x = x + room + 1;
				}
			}
			if sorts.len() > 1 {
				let now = Self::sort_now(cx);
				let right = if controls == 1 { x + w - count_w } else { x + w };
				let mut at = order_x + put(buf, order_x, order_y, "Order", right.saturating_sub(order_x), dim) + 1;
				for f in &sorts {
					let on = now.as_deref() == Some(f.as_str());
					let style = if on {
						theme.selected_style().fg(accent(cx)).add_modifier(Modifier::BOLD)
					} else {
						dim
					};
					let chip = format!(" {} ", self.sort_label(cx, f));
					let used = put(buf, at, order_y, &chip, right.saturating_sub(at), style);
					if used > 0 {
						let own = Self::own_sort(cx);
						let asked = if own.as_deref() == Some(f.as_str()) {
							None
						} else {
							Some(f.clone())
						};
						self.hits.push((rel(Rect::new(at, order_y, used, 1)), Hit::Sort(asked)));
					}
					at += used;
				}
				if focused && at + 5 <= right {
					put(buf, at + 1, order_y, "(s)", right - at - 1, dim);
				}
			}
			y += controls;
		}
		let layout = self.layout(cx, &shown, w);
		let spans = layout.fit.spans(&layout.wants);
		let tile = Self::is_tile(cx);
		// The columns' labels: words over words at their left, figures' at their right.
		if !tile && self.columns.iter().any(|c| c.label.is_some()) {
			for (c, span) in self.columns.iter().zip(&spans) {
				let (Some((cx0, cw)), Some(l)) = (span, &c.label) else { continue };
				if c.figure() {
					let tw = if c.bar.is_some() && layout.fit.bar > 0 {
						cw - layout.fit.bar - 1
					} else {
						*cw
					};
					put_right(buf, x + cx0 + tw, y, l, tw, dim);
				} else {
					put(buf, x + cx0, y, l, *cw, dim);
				}
			}
			y += 1;
		}
		let body = inner.bottom().saturating_sub(y);
		self.body = body;
		self.lines = layout.lines;
		if shown.rows.is_empty() {
			let what = if shown.loading {
				LOADING.to_owned()
			} else if !self.search.text().trim().is_empty() && shown.received > 0 {
				format!("Nothing holds “{}”", self.search.text().trim())
			} else {
				EMPTY.to_owned()
			};
			put(buf, x, y, &what, w, dim);
			self.scroll = 0;
			return;
		}
		let acts = self.rows_act(cx, &layout.fit);
		let sel = if acts { self.sel_index(&shown.rows) } else { None };
		if let Some(i) = sel {
			self.selected = Some(shown.rows[i].key.clone());
			self.sel_at = i;
		}
		let sel_line = sel.map(|i| {
			let span = 1 + layout.sheet.as_ref().filter(|(at, _)| *at == i).map_or(0, |(_, l)| l.len());
			(layout.starts[i], span)
		});
		self.scroll = self.window(sel_line, layout.lines, body as usize);
		self.reveal = false;
		self.pin = sel_line
			.map(|(l, _)| l)
			.filter(|l| *l >= self.scroll && *l < self.scroll + body as usize)
			.map(|l| l - self.scroll);
		// Bars and figures by the row's level: the bar in the widget's colour turning toward the level's.
		let grow = self.grow();
		let fractions: Vec<Vec<Option<f64>>> = self
			.columns
			.iter()
			.map(|c| match &c.bar {
				Some(max) => rows::bar_fractions(&shown.rows, &c.field, max),
				None => Vec::new(),
			})
			.collect();
		let first = layout.starts.partition_point(|s| *s <= self.scroll).saturating_sub(1);
		let mut line = layout.starts.get(first).copied().unwrap_or(0);
		let mut menu_line = None;
		'rows: for (i, row) in shown.rows.iter().enumerate().skip(first) {
			let gone = shown.gone.as_deref() == Some(row.key.as_str());
			let chosen = focused && sel == Some(i);
			let opened = layout.sheet.as_ref().is_some_and(|(at, _)| *at == i);
			if line >= self.scroll {
				let ly = y + (line - self.scroll) as u16;
				if ly >= inner.bottom() {
					break 'rows;
				}
				let base = if chosen { theme.selected_style() } else { Style::default() };
				if chosen {
					fill(buf, Rect::new(inner.x, ly, inner.width, 1), base);
				}
				let mark = if opened {
					"▾"
				} else if chosen {
					"›"
				} else {
					" "
				};
				put(buf, inner.x, ly, mark, 1, base.fg(if chosen { theme.focus } else { theme.dim }));
				let ink = if gone { theme.dim } else { theme.text };
				let level = level_color(cx, row.level.as_deref(), row.blend.unwrap_or(0.0), ink);
				for (k, (c, span)) in self.columns.iter().zip(&spans).enumerate() {
					let Some((cx0, cw)) = span else { continue };
					let cell = &layout.cells[i][k];
					let at = x + cx0;
					if k == grow {
						let style = if chosen {
							base.fg(ink).add_modifier(Modifier::BOLD)
						} else {
							base.fg(ink)
						};
						put(buf, at, ly, cell, *cw, style);
					} else if c.bar.is_some() {
						let barw = if layout.fit.bar > 0 { layout.fit.bar + 1 } else { 0 };
						let tw = cw - barw;
						put_right(buf, at + tw, ly, cell, tw, base.fg(if gone { ink } else { level }));
						if barw > 0
							&& let Some(frac) = fractions[k].get(i).copied().flatten()
						{
							let fillc = if gone {
								theme.dim
							} else {
								level_color(cx, row.level.as_deref(), row.blend.unwrap_or(0.0), accent(cx))
							};
							bar(buf, at + tw + 1, ly, layout.fit.bar, frac, fillc, theme.track);
						}
					} else if c.figure() {
						put_right(buf, at + cw, ly, cell, *cw, base.fg(ink));
					} else {
						put(buf, at, ly, cell, *cw, base.fg(ink));
					}
				}
				self.hits
					.push((rel(Rect::new(inner.x, ly, inner.width, 1)), Hit::Row(row.key.clone())));
				if self.menu.as_ref().is_some_and(|m| m.key == row.key) {
					menu_line = Some(ly);
				}
			}
			line += 1;
			if let Some((_, sheet)) = layout.sheet.as_ref().filter(|(at, _)| *at == i) {
				for l in sheet {
					if line >= self.scroll {
						let ly = y + (line - self.scroll) as u16;
						if ly >= inner.bottom() {
							break 'rows;
						}
						let sx = x + SHEET_INDENT;
						for (dx, t, ink) in l {
							let at = sx + dx;
							let room = (x + w).saturating_sub(at);
							let style = match ink {
								Ink::Label | Ink::Key => dim,
								Ink::Value => text,
								Ink::Warn => Style::default().fg(theme.warn),
								Ink::Button(_, true) => Style::default().fg(accent(cx)).add_modifier(Modifier::BOLD),
								Ink::Button(_, false) => dim,
							};
							let used = put(buf, at, ly, t, room, style);
							if let Ink::Button(hit, true) = ink
								&& used > 0
							{
								self.hits.push((rel(Rect::new(at, ly, used, 1)), hit.clone()));
							}
						}
					}
					line += 1;
				}
			}
		}
		// Where the window is, in the bottom border; or how many the table has past those sent.
		let n = shown.rows.len() - usize::from(shown.gone.is_some());
		let note = if layout.lines > body as usize {
			let top = shown.rows.len().min(layout.starts.partition_point(|s| *s <= self.scroll));
			let bottom = layout.starts.partition_point(|s| *s < self.scroll + body as usize);
			Some(format!(" {}–{} of {n} ", top.max(1), bottom))
		} else {
			match shown.total {
				Some(t) if !Self::searchable(cx) && t as usize > shown.received => Some(format!(" {} of {t} ", shown.received)),
				_ => None,
			}
		};
		if let Some(note) = note {
			// Compact, on the title line: in the room its label leaves.
			let room = if compact(cx) { head.width.saturating_sub(1) } else { w };
			frame_note(cx, area, buf, &note, room, dim);
		}
		if let (Some(menu), Some(ly)) = (&self.menu, menu_line) {
			let key = menu.key.clone();
			let at = menu.at;
			if let Some(row) = shown.rows.iter().find(|r| r.key == key) {
				self.draw_menu(cx, buf, inner, ly, row, at, area);
			}
		}
	}

	fn paste(&mut self, cx: &Cx, text: &str) -> Outcome {
		if !self.search.typing || self.menu.is_some() || self.is_folded(cx) {
			return Outcome::Ignored;
		}
		if self.search.paste(text) {
			self.back_to_the_top();
		}
		Outcome::Consumed
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let repeat = key.kind == KeyEventKind::Repeat;
		if self.is_folded(cx) {
			return match key.code {
				KeyCode::Char(' ') | KeyCode::Enter => self.toggle_fold(cx),
				_ => Outcome::Ignored,
			};
		}
		if self.menu.is_some() {
			return self.menu_key(cx, key);
		}
		let page = self.body.saturating_sub(1).max(1) as isize;
		if self.search.typing {
			match self.search.key(key) {
				// What is found anew: from its first row.
				Edit::Changed => {
					self.back_to_the_top();
					return Outcome::Consumed;
				}
				Edit::Moved | Edit::Done => return Outcome::Consumed,
				Edit::Cancelled => {
					self.search.set("");
					self.reveal = true;
					return Outcome::Consumed;
				}
				// ↑/↓ choose a row while typing; anything else ends it.
				Edit::Ignored => match key.code {
					KeyCode::Up => return self.step(cx, -1).or_consumed(),
					KeyCode::Down => return self.step(cx, 1).or_consumed(),
					KeyCode::PageUp => return self.step(cx, -page).or_consumed(),
					KeyCode::PageDown => return self.step(cx, page).or_consumed(),
					_ => self.search.typing = false,
				},
			}
		}
		// A letter with Ctrl or Alt is none of the table's (Esc then a, quickly over ssh, is Alt-a).
		if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
			return Outcome::Ignored;
		}
		// A row's action run from its menu by its number: the number held, or pressed twice, is
		// the same press, not a tab.
		if matches!(key.code, KeyCode::Char('1'..='9')) && self.presses.held(cx.now) {
			return Outcome::Consumed;
		}
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);
		let shown = self.shown(cx);
		let sel = self.sel_index(&shown.rows);
		let opened_sel = sel
			.and_then(|i| shown.rows.get(i))
			.is_some_and(|r| self.opened.as_ref().is_some_and(|o| o.key == r.key));
		match key.code {
			KeyCode::Char(' ') if Self::foldable(cx) => self.toggle_fold(cx),
			KeyCode::Up | KeyCode::Char('k') => self.step(cx, -1),
			KeyCode::Down | KeyCode::Char('j') => self.step(cx, 1),
			KeyCode::PageUp => self.step(cx, -page),
			KeyCode::PageDown => self.step(cx, page),
			KeyCode::Home | KeyCode::Char('g') => self.step(cx, -(shown.rows.len() as isize)),
			KeyCode::End | KeyCode::Char('G') => self.step(cx, shown.rows.len() as isize),
			KeyCode::Enter => self.press(cx, repeat),
			KeyCode::Right | KeyCode::Char('l') if !opened_sel => {
				let out = self.press(cx, repeat);
				// Not a row that opens: the focus moves on.
				if self.opened.is_none() { Outcome::Ignored } else { out }
			}
			KeyCode::Left | KeyCode::Char('h') if opened_sel => {
				self.opened = None;
				Outcome::Consumed
			}
			KeyCode::Esc if !self.search.is_empty() => {
				self.search.set("");
				self.reveal = true;
				Outcome::Consumed
			}
			KeyCode::Esc if self.opened.is_some() => {
				self.opened = None;
				Outcome::Consumed
			}
			KeyCode::Char('/') if Self::searchable(cx) => {
				self.search.start();
				Outcome::Consumed
			}
			KeyCode::Char('s') if !shift => self.sort_step(cx, 1),
			KeyCode::Char('S') => self.sort_step(cx, -1),
			KeyCode::Char('a') => self.actions(cx, repeat),
			KeyCode::Char('o') => match sel.and_then(|i| shown.rows.get(i)) {
				Some(r) if Self::link_of(cx, r).is_some() => self.link(cx, r, repeat),
				_ => Outcome::Ignored,
			},
			_ => Outcome::Ignored,
		}
	}

	fn data(&mut self, _cx: &Cx) -> Outcome {
		// New rows: what was worked out of the last ones goes.
		self.generation = self.generation.wrapping_add(1);
		Outcome::Ignored
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		match answer {
			Answer::Action { action, end } => {
				// Its own action's answer frees the table's actions; a key held through it runs
				// nothing until let go.
				if self.busy.as_deref().is_some_and(|b| b.starts_with(&format!("{action}/"))) {
					self.busy = None;
				}
				self.presses.ended(cx.now);
				if let ActionEnd::Done(_) = end {
					self.menu = None;
				}
				Outcome::Consumed
			}
			_ => Outcome::Ignored,
		}
	}

	fn click(&mut self, cx: &Cx, x: u16, y: u16) -> Outcome {
		let hit = self
			.hits
			.iter()
			.rev()
			.find(|(r, _)| r.contains((x, y).into()))
			.map(|(_, h)| h.clone());
		if !matches!(hit, Some(Hit::MenuItem(_))) {
			self.menu = None;
		}
		match hit {
			Some(Hit::Title) if Self::foldable(cx) => self.toggle_fold(cx),
			Some(Hit::Title) => cx
				.opens()
				.map(|d| Outcome::Cmd(Cmd::Open(d.to_owned())))
				.unwrap_or(Outcome::Consumed),
			Some(Hit::Row(key)) => {
				let shown = self.shown(cx);
				let Some(i) = shown.rows.iter().position(|r| r.key == key) else {
					return Outcome::Consumed;
				};
				let layout = self.layout(cx, &shown, self.width_hint(cx));
				if !self.rows_act(cx, &layout.fit) {
					return cx
						.opens()
						.map(|d| Outcome::Cmd(Cmd::Open(d.to_owned())))
						.unwrap_or(Outcome::Consumed);
				}
				let again = self.selected.as_deref() == Some(key.as_str());
				self.choose(&shown.rows, i);
				if again { self.press(cx, false) } else { Outcome::Consumed }
			}
			Some(Hit::Sort(field)) => self.sort_to(cx, field),
			Some(Hit::Search) => {
				self.search.start();
				Outcome::Consumed
			}
			Some(Hit::Action(key, k)) => match self.row_by_key(cx, &key) {
				Some((row, gone)) => self.run(cx, &row, k, gone, false),
				None => Outcome::Consumed,
			},
			Some(Hit::Link(key)) => match self.row_by_key(cx, &key) {
				Some((row, _)) => self.link(cx, &row, false),
				None => Outcome::Consumed,
			},
			Some(Hit::MenuItem(k)) => {
				let key = self.menu.as_ref().map(|m| m.key.clone()).unwrap_or_default();
				match self.row_by_key(cx, &key) {
					Some((row, gone)) => self.run(cx, &row, k, gone, false),
					None => Outcome::Consumed,
				}
			}
			None => Outcome::Consumed,
		}
	}

	fn wheel(&mut self, _cx: &Cx, _x: u16, _y: u16, rows: i32) -> Outcome {
		let most = self.lines.saturating_sub(self.body as usize);
		let to = (self.scroll as i64 + i64::from(rows)).clamp(0, most as i64) as usize;
		if to == self.scroll {
			return Outcome::Ignored;
		}
		self.scroll = to;
		self.pin = None;
		self.menu = None;
		Outcome::Consumed
	}

	fn cursor(&self, cx: &Cx) -> Option<u16> {
		if self.is_folded(cx) {
			return None;
		}
		let shown = self.shown(cx);
		let width = self.width_hint(cx);
		let layout = self.layout(cx, &shown, width);
		if !self.rows_act(cx, &layout.fit) {
			return None;
		}
		let i = self.sel_index(&shown.rows)?;
		let line = *layout.starts.get(i)?;
		let span = 1 + layout.sheet.as_ref().filter(|(at, _)| *at == i).map_or(0, |(_, l)| l.len());
		let head = self.head_rows(cx, width);
		let body = self.body_rows(cx, head, layout.lines, self.least(cx, span - 1, &shown, &layout)) as usize;
		let scroll = self.window(Some((line, span)), layout.lines, body);
		// The row and what it opened (its actions) on screen, as far as the body shows them.
		let end = (line + span).min(scroll + body);
		Some(1 + head + end.saturating_sub(scroll + 1) as u16)
	}

	fn clear(&mut self) {
		// A row action still out keeps the others waiting: its answer comes all the same.
		self.menu = None;
	}
}

impl Table {
	/// The menu of a row's actions, over the table under the row (over it, where there's no room).
	#[allow(clippy::too_many_arguments)]
	fn draw_menu(&mut self, cx: &Cx, buf: &mut Buffer, inner: Rect, ly: u16, row: &Row, at: usize, area: Rect) {
		let buttons = Self::buttons(cx, row);
		if buttons.is_empty() {
			return;
		}
		let theme = cx.theme;
		let name = self.name_of(cx, row);
		let items: Vec<String> = buttons.iter().enumerate().map(|(k, b)| format!("{} {}", k + 1, b.label)).collect();
		let iw = items.iter().map(|t| t.width() as u16).max().unwrap_or(4);
		let mw = (iw + 4).max(name.width().min(30) as u16 + 4).min(inner.width);
		let mh = (items.len() as u16 + 2).min(inner.height);
		let mx = inner.right().saturating_sub(mw + 1).max(inner.x);
		let my = if ly + 1 + mh <= inner.bottom() {
			ly + 1
		} else {
			ly.saturating_sub(mh).max(inner.y)
		};
		let rect = Rect::new(mx, my, mw, mh);
		fill(buf, rect, Style::default());
		let border = Style::default().fg(theme.focus);
		let block = ratatui::widgets::Block::bordered()
			.border_type(ratatui::widgets::BorderType::Rounded)
			.border_style(border)
			.title(format!(" {} ", super::common::fit(&name, mw.saturating_sub(4))));
		ratatui::widgets::Widget::render(block, rect, buf);
		let off = !cx.control_on;
		for (k, (t, b)) in items.iter().zip(&buttons).enumerate() {
			let iy = rect.y + 1 + k as u16;
			if iy >= rect.bottom() - 1 {
				break;
			}
			let mut style = if off && b.runs.is_some() {
				theme.dim_style()
			} else {
				Style::default().fg(theme.text)
			};
			if k == at {
				style = style.patch(theme.selected_style()).add_modifier(Modifier::BOLD);
				fill(buf, Rect::new(rect.x + 1, iy, rect.width - 2, 1), style);
			}
			put(buf, rect.x + 2, iy, t, rect.width.saturating_sub(4), style);
			self.hits
				.push((Rect::new(rect.x + 1 - area.x, iy - area.y, rect.width - 2, 1), Hit::MenuItem(k)));
		}
	}
}

// Not in tests: they make views of the fixtures' widgets side by side, and would take each other's.
#[cfg(not(test))]
impl Drop for Table {
	fn drop(&mut self) {
		self.stash();
	}
}

/// An `Ignored` taken as `Consumed`: a key that may do nothing here but must not leave either.
trait OrConsumed {
	fn or_consumed(self) -> Outcome;
}

impl OrConsumed for Outcome {
	fn or_consumed(self) -> Outcome {
		match self {
			Outcome::Ignored => Outcome::Consumed,
			o => o,
		}
	}
}
