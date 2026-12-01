//! `log`: the computer's journal, or its events, as they come. The service's note; the least level
//! shown and a search (both filter it on the computer, through the stream); then its lines, oldest
//! first, the newest at the bottom, each its time, where it came from and its text wrapped under
//! itself. It follows the newest while at the bottom and holds still while scrolled up, saying how
//! many are newer; older lines load from `/api/v1/log` as it is scrolled past the oldest. A log
//! that is all of its dashboard (Journal, Events, a unit's) takes the screen's height.
//!
//! ↑/↓ PgUp/PgDn Home/End (and the wheel) scroll, past the top loading older lines (`o` too, and
//! again after a failure); `f`/`F` the next/previous least level; `/` searches, Esc clears it; `x`
//! or Enter one line per entry instead of wrapped.
mod lines;
#[cfg(test)]
mod tests;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Modifier, Style},
};
use unicode_width::UnicodeWidthStr;

use super::common::{card_head, compact, fit, frame_note, icon, icon_at, put, put_right, wrap};
use super::table::field::{Edit, Field};
use super::table::kept;
use super::{Answer, Cmd, Cx, Outcome, View};
use crate::format;
use crate::proto::{LogLine, Widget};
use lines::{Item, Lines, Tone};

/// How long typing has to rest before a search is told to the computer.
const SEARCH_SETTLE_MS: i64 = 400;
/// Empty pages (2000 lines looked at, none matching) asked for one after another on their own.
const EMPTY_PAGES_MAX: u8 = 10;
/// A line's source (its program, or unit) is cut to this.
const SOURCE_MAX: u16 = 20;
/// The text of a line starts on the next row where less room than this is left beside its time.
const TEXT_LEAST: u16 = 12;
/// A log that isn't all of its dashboard: rows of the screen it takes.
const PART_LEAST: u16 = 10;
const PART_MOST: u16 = 20;
/// The anchor of the row that says what of older lines there is, above the oldest.
const OLDER: u64 = u64::MAX;

/// What a click at a place of the last drawing means.
#[derive(Debug, Clone, PartialEq)]
enum Hit {
	Level(&'static str),
	Search,
	Older,
	Newest,
}

pub struct Log {
	lines: Option<Lines>,
	/// At the bottom, following the newest.
	follow: bool,
	/// While not following: the item at the top of the window (`OLDER` for the row above the
	/// oldest), and which of its rows.
	anchor: (u64, usize),
	/// Rows to scroll at the next drawing (keys and the wheel come between drawings).
	pending: i64,
	/// Wrapped under itself, or one line per entry.
	wrap: bool,
	search: Field,
	/// The search was put in the field from the filter standing (once, when first drawn).
	search_set: bool,
	/// When typing last changed the search, until it is told to the computer.
	edited: Option<i64>,
	/// The older page asked for: its `before` and the generation of the lines it was asked for.
	asking: Option<(Option<i64>, u64)>,
	empty_pages: u8,
	/// From the last drawing: the window at the top, its rows, what is where.
	at_top: bool,
	body: u16,
	hits: Vec<(Rect, Hit)>,
	/// Its widget's id, to keep what it holds for the view made after it.
	id: String,
}

/// What a log's next view goes on with (see `kept`): its lines, where it was, the page on its way.
struct Kept {
	lines: Option<Lines>,
	follow: bool,
	anchor: (u64, usize),
	wrap: bool,
	asking: Option<(Option<i64>, u64)>,
	/// The search as typed (maybe still being typed, not yet told).
	search: Field,
	edited: Option<i64>,
}

impl Log {
	pub fn new(w: &Widget) -> Log {
		let mut log = Log {
			lines: None,
			follow: true,
			anchor: (OLDER, 0),
			pending: 0,
			wrap: true,
			search: Field::new(lines::SEARCH_MAX),
			search_set: false,
			edited: None,
			asking: None,
			empty_pages: 0,
			at_top: false,
			body: 0,
			hits: Vec::new(),
			id: w.id.clone(),
		};
		if let Some(k) = kept::take::<Kept>(&log.id) {
			log.lines = k.lines;
			log.follow = k.follow;
			log.anchor = k.anchor;
			log.wrap = k.wrap;
			log.asking = k.asking;
			log.search = k.search;
			log.search_set = true;
			log.edited = k.edited;
		}
		log
	}

	fn events(cx: &Cx) -> bool {
		cx.widget.str("scope") == Some("events")
	}

	fn own_level<'a>(cx: &Cx<'a>) -> &'a str {
		cx.widget.str("level").unwrap_or(lines::LEVEL_DEFAULT)
	}

	/// The least level shown now: the one asked, or its own.
	fn level(cx: &Cx) -> String {
		cx.log_asked
			.map(|f| f.level.clone())
			.unwrap_or_else(|| Self::own_level(cx).to_owned())
	}

	/// The search the stream filters by now.
	fn search_sent(cx: &Cx) -> String {
		cx.log_asked.and_then(|f| f.search.clone()).unwrap_or_default()
	}

	fn searchable(cx: &Cx) -> bool {
		cx.widget.bool("search") != Some(false)
	}

	fn keep(cx: &Cx) -> usize {
		cx.widget.num("lines").map_or(lines::KEEP_DEFAULT, |n| n as usize).clamp(10, 1000)
	}

	/// All of its dashboard: it takes the screen's height.
	fn is_main(cx: &Cx) -> bool {
		!cx.in_group
			&& cx
				.ui
				.dashboards
				.iter()
				.find(|d| d.widgets.iter().any(|w| w.id == cx.widget.id))
				.is_some_and(|d| d.widgets.len() == 1)
	}

	/// Tells the stream the filter (the level and the search as typed), which starts the lines anew.
	fn tell(&mut self, cx: &Cx, level: &str) -> Outcome {
		self.edited = None;
		let filter = lines::filter_for(Self::own_level(cx), level, self.search.text());
		if filter.as_ref() == cx.log_asked {
			return Outcome::Consumed;
		}
		Outcome::Cmd(Cmd::LogFilter(filter))
	}

	fn level_step(&mut self, cx: &Cx, by: isize) -> Outcome {
		let levels = lines::levels(Self::own_level(cx), Self::events(cx));
		let now = Self::level(cx);
		let i = levels.iter().position(|l| *l == now).unwrap_or(0) as isize;
		let next = levels[(i + by).rem_euclid(levels.len() as isize) as usize];
		self.tell(cx, next)
	}

	/// Asks for the page of lines before the oldest held (the newest of the journal without any).
	fn older(&mut self, cx: &Cx) -> Outcome {
		let Some(l) = &mut self.lines else {
			return Outcome::Ignored;
		};
		if l.loading {
			return Outcome::Consumed;
		}
		if !l.can_load_older() || !cx.live {
			return Outcome::Ignored;
		}
		let before = l.before();
		l.asking();
		self.asking = Some((before, l.generation));
		let level = Self::level(cx);
		let search = Self::search_sent(cx);
		Outcome::Cmd(Cmd::Log {
			before,
			level: (level != Self::own_level(cx)).then_some(level),
			search: (!search.is_empty()).then_some(search),
		})
	}

	/// Scrolls `rows` (up when negative): past the top, older lines; at the bottom, nothing.
	fn scroll(&mut self, cx: &Cx, rows: i64) -> Outcome {
		if rows < 0 && self.at_top {
			return self.older(cx);
		}
		if rows > 0 && self.follow {
			return Outcome::Ignored;
		}
		// From the window last drawn (its anchor is kept while following too).
		self.follow = false;
		self.pending += rows;
		Outcome::Consumed
	}

	/// Each item's rows at `width` cells, as drawn; the row above the oldest first.
	fn rows_of(&self, cx: &Cx, l: &Lines, width: u16) -> Vec<(u64, Rows)> {
		let today = format::local(cx.now);
		let mut out = Vec::with_capacity(l.items.len() + 1);
		out.push((OLDER, vec![vec![(0, self.older_words(cx, l), Ink::Older)]]));
		for item in &l.items {
			let rows = match item {
				Item::More { n, .. } => vec![vec![(0, format!("… {n} more"), Ink::Dim)]],
				Item::Line { line, .. } => self.line_rows(line, width, today),
			};
			out.push((item.key(), rows));
		}
		out
	}

	/// What there is of older lines, on the row above the oldest.
	fn older_words(&self, cx: &Cx, l: &Lines) -> String {
		let what = if Self::events(cx) { "events" } else { "journal" };
		if l.loading {
			"Loading older lines…".into()
		} else if let Some(why) = &l.failed {
			format!("Couldn’t load older lines: {why} · o tries again")
		} else if l.at_start {
			format!("Start of the {what}")
		} else if !l.can_load_older() {
			format!("Older lines: {} kept at most", lines::LINES_MAX)
		} else if !cx.live {
			"Older lines load once connected".into()
		} else {
			"↑ Older lines load as you scroll up (o)".into()
		}
	}

	/// A line's rows: its time (with the day when not today), where it came from, and its text,
	/// wrapped under itself after the time; or on one row, cut.
	fn line_rows(&self, line: &LogLine, width: u16, today: format::Local) -> Rows {
		let day = format::local(line.t);
		let time = if (day.year, day.month, day.day) == (today.year, today.month, today.day) {
			format::clock(line.t, false)
		} else {
			format!("{} {}", format::day(line.t), format::clock(line.t, false))
		};
		let tone = Ink::Text(lines::tone(line.level.as_deref()));
		let time_w = time.width() as u16;
		let mut first = vec![(0, time, Ink::Time)];
		let mut at = time_w + 1;
		if let Some(src) = line.id.as_deref().or(line.unit.as_deref()).filter(|s| !s.is_empty()) {
			let src = fit(src, SOURCE_MAX.min(width.saturating_sub(at + 2) / 2).max(4));
			let w = src.width() as u16;
			first.push((at, src, Ink::Source));
			at += w + 1;
		}
		let indent = (time_w + 1).min(width / 3);
		if !self.wrap {
			let text = line.text.replace('\n', " ⏎ ");
			first.push((at, fit(&text, width.saturating_sub(at)), tone));
			return vec![first];
		}
		let first_room = if width.saturating_sub(at) < TEXT_LEAST { 0 } else { width - at };
		let parts = lines::wrap_hanging(&line.text, first_room as usize, width.saturating_sub(indent) as usize);
		let mut rows = Vec::with_capacity(parts.len());
		for (k, p) in parts.into_iter().enumerate() {
			if k == 0 {
				if !p.is_empty() {
					first.push((at, p, tone));
				}
				rows.push(std::mem::take(&mut first));
			} else {
				rows.push(vec![(indent, p, tone)]);
			}
		}
		rows
	}

	/// The level's chips and the search: on one line, or two where they don't fit side by side.
	fn controls_rows(cx: &Cx, width: u16) -> u16 {
		if !Self::searchable(cx) {
			return 1;
		}
		if Self::chips_w(cx) + 3 + 26 > width { 2 } else { 1 }
	}

	fn chips_w(cx: &Cx) -> u16 {
		6 + lines::levels(Self::own_level(cx), Self::events(cx))
			.iter()
			.map(|l| lines::level_word(l).width() as u16 + 2)
			.sum::<u16>()
	}

	fn ink(cx: &Cx, ink: &Ink) -> Style {
		let t = cx.theme;
		match ink {
			Ink::Time | Ink::Dim | Ink::Older => t.dim_style(),
			Ink::Source => t.dim_style().add_modifier(Modifier::BOLD),
			Ink::Text(tone) => Style::default().fg(Self::tone_color(cx, *tone)),
		}
	}

	fn tone_color(cx: &Cx, tone: Tone) -> Color {
		let t = cx.theme;
		match tone {
			Tone::Error => t.crit,
			Tone::Warning => t.warn,
			Tone::Notice => t.accent,
			Tone::Normal => t.text,
			Tone::Dimmed => t.dim,
		}
	}
}

/// An item's rows, each its pieces: text at a cell from the row's start, and how it reads.
type Rows = Vec<Vec<(u16, String, Ink)>>;

/// How a piece of a row reads.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ink {
	Time,
	Source,
	Text(Tone),
	Dim,
	Older,
}

impl View for Log {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		if Self::is_main(cx) {
			cx.viewport.max(8)
		} else {
			(cx.viewport / 2).clamp(PART_LEAST, PART_MOST)
		}
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		if !self.search_set {
			self.search_set = true;
			self.search.set(&Self::search_sent(cx));
		}
		if !focused && self.search.typing {
			self.search.typing = false;
		}
		self.hits.clear();
		let (inner, head) = card_head(cx, area, buf, focused, None, 0);
		if inner.height == 0 || inner.width < 3 {
			return;
		}
		// A log the settings give no icon: the journal's terminal, or the events' clock (the page's).
		if cx.widget.icon.is_none() && area.width > 4 {
			let mark = icon(Some(if Self::events(cx) { "clock" } else { "terminal" }));
			buf[icon_at(cx, area)].set_symbol(mark);
		}
		let theme = cx.theme;
		let dim = theme.dim_style();
		let rel = |r: Rect| Rect::new(r.x.saturating_sub(area.x), r.y.saturating_sub(area.y), r.width, r.height);
		let (x, w) = (inner.x + 1, inner.width - 2);
		let mut y = inner.y;
		if let Some(note) = self.lines.as_ref().and_then(|l| l.note.clone()) {
			for line in wrap(&note, w, 2) {
				put(buf, x, y, &line, w, Style::default().fg(theme.warn));
				y += 1;
			}
		}
		// The least level, and the search.
		let level = Self::level(cx);
		let two = Self::controls_rows(cx, w) == 2;
		let chosen = theme.selected_style().fg(theme.accent).add_modifier(Modifier::BOLD);
		let mut at = x + put(buf, x, y, "Level", w, dim) + 1;
		if Self::chips_w(cx) <= w {
			for l in lines::levels(Self::own_level(cx), Self::events(cx)) {
				let style = if l == level { chosen } else { dim };
				let used = put(
					buf,
					at,
					y,
					&format!(" {} ", lines::level_word(l)),
					(x + w).saturating_sub(at),
					style,
				);
				if used > 0 {
					self.hits.push((rel(Rect::new(at, y, used, 1)), Hit::Level(l)));
				}
				at += used;
			}
		} else {
			// Too narrow for them all: the one chosen, `f` and `F` step through them.
			at += put(
				buf,
				at,
				y,
				&format!(" {} ", lines::level_word(&level)),
				(x + w).saturating_sub(at),
				chosen,
			);
			at += put(buf, at, y, " and worse", (x + w).saturating_sub(at), dim);
		}
		if focused && at + 5 <= x + w && (!two || !Self::searchable(cx) || Self::chips_w(cx) > w) {
			at += 1 + put(buf, at + 1, y, "(f)", 3, dim);
		}
		if Self::searchable(cx) {
			let (sx, sy) = if two { (x, y + 1) } else { (at + 2, y) };
			let room = (x + w).saturating_sub(sx);
			let placeholder = match (Self::events(cx), focused) {
				(true, true) => "Search the events (/)",
				(true, false) => "Search the events",
				(false, true) => "Search the journal (/)",
				(false, false) => "Search the journal",
			};
			self.search.draw(buf, sx, sy, room, placeholder, theme);
			self.hits.push((rel(Rect::new(sx, sy, room, 1)), Hit::Search));
			// Typed, not yet told.
			if self.edited.is_some() || self.search.text().trim() != Self::search_sent(cx) {
				put_right(buf, x + w, sy, " …", 2, dim);
			}
		}
		y += if two { 2 } else { 1 };
		let body = inner.bottom().saturating_sub(y);
		self.body = body;
		let Some(l) = self.lines.as_ref() else {
			let what = if cx.live { "Loading…" } else { "Waiting for the connection…" };
			put(buf, x, y, what, w, dim);
			self.at_top = false;
			return;
		};
		let laid = self.rows_of(cx, l, w);
		let total: usize = laid.iter().map(|(_, r)| r.len()).sum();
		let body_n = body as usize;
		let bottom = total.saturating_sub(body_n);
		// Where the window starts: at the bottom while following, else at its anchor, moved as asked.
		let mut top = if self.follow {
			bottom
		} else {
			let mut row = 0;
			let mut found = None;
			for (key, rows) in &laid {
				if *key == self.anchor.0 {
					found = Some(row + self.anchor.1.min(rows.len() - 1));
					break;
				}
				row += rows.len();
			}
			// Gone (trimmed away): the oldest there is.
			found.unwrap_or(0)
		};
		let moved = self.pending != 0;
		top = (top as i64 + self.pending).clamp(0, bottom as i64) as usize;
		self.pending = 0;
		if moved && top == bottom {
			self.follow = true;
		}
		// The window's top, kept as its anchor: scrolling up from following starts from here.
		let mut row = 0;
		for (key, rows) in &laid {
			if top < row + rows.len() {
				self.anchor = (*key, top - row);
				break;
			}
			row += rows.len();
		}
		self.at_top = top == 0;
		// The rows on screen.
		let mut row = 0;
		let mut ly = y;
		let mut last_item = 0;
		'items: for (i, (key, rows)) in laid.iter().enumerate() {
			if row + rows.len() <= top {
				row += rows.len();
				continue;
			}
			let line = if *key == OLDER {
				None
			} else {
				l.items.get(i - 1).and_then(|it| match it {
					Item::Line { line, .. } => Some(line),
					Item::More { .. } => None,
				})
			};
			for (k, r) in rows.iter().enumerate() {
				if row + k < top {
					continue;
				}
				if ly >= inner.bottom() {
					break 'items;
				}
				last_item = i;
				// The level's mark beside a line's first row.
				if k == 0
					&& let Some(line) = line
				{
					let tone = lines::tone(line.level.as_deref());
					let mark = match tone {
						Tone::Error => "●",
						Tone::Warning => "▲",
						Tone::Notice => "•",
						_ => " ",
					};
					put(buf, inner.x, ly, mark, 1, Style::default().fg(Self::tone_color(cx, tone)));
				}
				for (dx, text, ink) in r {
					let style = match (ink, &l.failed) {
						(Ink::Older, Some(_)) => Style::default().fg(theme.warn),
						_ => Self::ink(cx, ink),
					};
					put(buf, x + dx, ly, text, w.saturating_sub(*dx), style);
				}
				if *key == OLDER {
					self.hits.push((rel(Rect::new(x, ly, w, 1)), Hit::Older));
				}
				ly += 1;
			}
			row += rows.len();
		}
		if l.items.is_empty() && !l.loading && ly < inner.bottom() {
			put(buf, x, ly, "No lines yet", w, dim);
		}
		// Scrolled up: how many lines are newer, in the bottom border.
		if !self.follow {
			let newer = l.items.iter().skip(last_item).filter(|i| matches!(i, Item::Line { .. })).count();
			let tag = if newer > 0 {
				format!(" ↓ {newer} newer · End ")
			} else {
				" ↓ End ".to_owned()
			};
			// Compact, on the title line: in the room its label leaves.
			let room = if compact(cx) { head.width.saturating_sub(1) } else { w };
			let at = frame_note(
				cx,
				area,
				buf,
				&tag,
				room,
				Style::default().fg(theme.focus).add_modifier(Modifier::BOLD),
			);
			self.hits.push((rel(at), Hit::Newest));
		}
	}

	fn paste(&mut self, cx: &Cx, text: &str) -> Outcome {
		if !self.search.typing {
			return Outcome::Ignored;
		}
		if self.search.paste(text) {
			self.edited = Some(cx.now);
		}
		Outcome::Consumed
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let page = i64::from(self.body.saturating_sub(1).max(1));
		if self.search.typing {
			match self.search.key(key) {
				Edit::Changed => {
					self.edited = Some(cx.now);
					return Outcome::Consumed;
				}
				Edit::Moved => return Outcome::Consumed,
				Edit::Done => return self.tell(cx, &Self::level(cx)),
				Edit::Cancelled => {
					self.search.set("");
					return self.tell(cx, &Self::level(cx));
				}
				// ↑/↓ scroll while typing; anything else ends it.
				Edit::Ignored => match key.code {
					KeyCode::Up => return self.scroll(cx, -1).or_consumed(),
					KeyCode::Down => return self.scroll(cx, 1).or_consumed(),
					KeyCode::PageUp => return self.scroll(cx, -page).or_consumed(),
					KeyCode::PageDown => return self.scroll(cx, page).or_consumed(),
					_ => self.search.typing = false,
				},
			}
		}
		// A letter with Ctrl or Alt is none of the log's.
		if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
			return Outcome::Ignored;
		}
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);
		match key.code {
			KeyCode::Up | KeyCode::Char('k') => self.scroll(cx, -1),
			KeyCode::Down | KeyCode::Char('j') => self.scroll(cx, 1),
			KeyCode::PageUp => self.scroll(cx, -page),
			KeyCode::PageDown => self.scroll(cx, page),
			KeyCode::Home | KeyCode::Char('g') => {
				if self.at_top {
					return self.older(cx);
				}
				self.follow = false;
				self.anchor = (OLDER, 0);
				self.pending = 0;
				Outcome::Consumed
			}
			KeyCode::End | KeyCode::Char('G') => {
				if self.follow {
					return Outcome::Ignored;
				}
				self.follow = true;
				self.pending = 0;
				Outcome::Consumed
			}
			KeyCode::Char('f') if !shift => self.level_step(cx, 1),
			KeyCode::Char('F') => self.level_step(cx, -1),
			KeyCode::Char('/') if Self::searchable(cx) => {
				self.search.start();
				Outcome::Consumed
			}
			KeyCode::Char('x') | KeyCode::Enter => {
				self.wrap = !self.wrap;
				// The item at the top stays; its rows are others now.
				self.anchor.1 = 0;
				Outcome::Cmd(Cmd::Toast(if self.wrap { "Lines wrapped" } else { "One line per entry" }.into()))
			}
			KeyCode::Char('o') => match self.older(cx) {
				Outcome::Ignored => Outcome::Consumed,
				out => out,
			},
			KeyCode::Esc if !self.search.is_empty() || !Self::search_sent(cx).is_empty() => {
				self.search.set("");
				self.tell(cx, &Self::level(cx))
			}
			_ => Outcome::Ignored,
		}
	}

	fn data(&mut self, cx: &Cx) -> Outcome {
		if let Some(s) = cx.st() {
			let keep = Self::keep(cx);
			let l = self.lines.get_or_insert_with(|| Lines::new(keep));
			let generation = l.generation;
			// Scrolled up, the lines being read are held; following, only the newest `keep`.
			l.take(s, keep, !self.follow);
			if l.generation != generation {
				// Lines anew (another filter, the stream back): from their newest, the page asked
				// for before them late.
				self.follow = true;
				self.asking = None;
				self.empty_pages = 0;
			}
			if self.follow {
				l.drop_older();
			}
		}
		Outcome::Ignored
	}

	fn tick(&mut self, cx: &Cx) -> Outcome {
		// The search told once typing rests (not at the next line, which may be a minute away).
		match self.edited {
			Some(t) if cx.now - t >= SEARCH_SETTLE_MS => self.tell(cx, &Self::level(cx)),
			_ => Outcome::Ignored,
		}
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::Log { before, result } = answer else {
			return Outcome::Ignored;
		};
		let Some(l) = &mut self.lines else {
			return Outcome::Ignored;
		};
		if self.asking != Some((before, l.generation)) {
			return Outcome::Ignored;
		}
		self.asking = None;
		match result {
			Ok(page) => {
				let first = l.items.iter().find(|i| matches!(i, Item::Line { .. })).map(Item::key);
				let added = l.older(page);
				// Older lines are there to be read: the window stays on the lines it shows (the
				// newest no longer pull it down, nor push these out); at the top, a few of the new
				// ones come into it.
				if added > 0 {
					self.follow = false;
					if self.anchor.0 == OLDER {
						self.anchor = (first.unwrap_or(OLDER), 0);
						self.pending -= i64::from(self.body / 3).max(1);
					}
				}
				let more = l.can_load_older();
				// Nothing matched in what the service looked at: it looks on, while still at the top.
				if added == 0 && more && self.at_top && self.empty_pages < EMPTY_PAGES_MAX {
					self.empty_pages += 1;
					return self.older(cx);
				}
				self.empty_pages = 0;
				Outcome::Consumed
			}
			Err(why) => {
				l.fail(why);
				self.empty_pages = 0;
				Outcome::Consumed
			}
		}
	}

	fn click(&mut self, cx: &Cx, x: u16, y: u16) -> Outcome {
		let hit = self
			.hits
			.iter()
			.rev()
			.find(|(r, _)| r.contains((x, y).into()))
			.map(|(_, h)| h.clone());
		match hit {
			Some(Hit::Level(l)) => self.tell(cx, l),
			Some(Hit::Search) => {
				self.search.start();
				Outcome::Consumed
			}
			Some(Hit::Older) => match self.older(cx) {
				Outcome::Ignored => Outcome::Consumed,
				out => out,
			},
			Some(Hit::Newest) => {
				self.follow = true;
				Outcome::Consumed
			}
			None => Outcome::Consumed,
		}
	}

	fn wheel(&mut self, cx: &Cx, _x: u16, _y: u16, rows: i32) -> Outcome {
		self.scroll(cx, i64::from(rows))
	}

	fn clear(&mut self) {
		self.lines = None;
		self.follow = true;
		self.asking = None;
		self.pending = 0;
		self.empty_pages = 0;
	}
}

impl Log {
	/// Keeps what it holds for the view of its widget made after it.
	fn stash(&mut self) {
		kept::put(
			&self.id,
			Kept {
				lines: self.lines.take(),
				follow: self.follow,
				anchor: self.anchor,
				wrap: self.wrap,
				asking: self.asking,
				search: self.search.clone(),
				edited: self.edited,
			},
		);
	}
}

// Not in tests: they make views of the fixtures' widgets side by side, and would take each other's.
#[cfg(not(test))]
impl Drop for Log {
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
