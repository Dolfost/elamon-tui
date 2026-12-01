//! The frame: the computer's name with its role and control state, the header's chips under it
//! (beside it, compact, where they all fit), the tabs, the way back from a page opened over a tab,
//! the dashboard, and the status line (the connection, toasts, keys). Over them, the action's
//! dialog, the help, or the Layout menu.
use std::time::Instant;

use ratatui::{
	Frame,
	buffer::Buffer,
	layout::Rect,
	style::{Color, Modifier, Style},
};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, MENU_ROWS, MenuHit};
use crate::arrange::{Choice, Density};
use crate::format;
use crate::net::stream::Status;
use crate::proto::State;
use crate::theme::{Level, Theme};
use crate::ui::grid;
use crate::ui::widgets::common::{fill, fit, put, put_right, wrap};

pub fn draw(f: &mut Frame, app: &mut App) {
	let area = f.area();
	let buf = f.buffer_mut();
	app.ensure_page();
	app.menu_hits.clear();
	if area.height < 4 || area.width < 10 {
		put(buf, area.x, area.y, "Too small", area.width, Style::default());
		return;
	}
	let mut y = area.y;
	let title_row = Rect::new(area.x, y, area.width, 1);
	let (after, room) = title(app, buf, title_row);
	y += 1;
	if let Some(list) = chip_list(app) {
		// Compact, beside the name where they all fit; else a row of their own.
		let wide: u16 = list.iter().map(|c| chip_width(c) + 3).sum();
		let compact = app.arrange.layout().density == Density::Compact;
		if compact && after + 2 + wide <= room {
			draw_chips(&app.theme, buf, Rect::new(after + 1, title_row.y, room - after - 1, 1), &list);
		} else {
			draw_chips(&app.theme, buf, Rect::new(area.x, y, area.width, 1), &list);
			y += 1;
		}
	}
	tabs(app, buf, Rect::new(area.x, y, area.width, 1));
	y += 1;
	if app.stack.len() > 1 {
		trail(app, buf, Rect::new(area.x, y, area.width, 1));
		y += 1;
	}
	let status_y = area.bottom() - 1;
	let mut body = Rect::new(area.x, y, area.width, status_y.saturating_sub(y));
	if app.unauthorized && body.height > 3 {
		let words = "The computer no longer accepts this client: it was unpaired there. Pair it again: elamon-tui pair <its address>";
		let lines = wrap(words, body.width.saturating_sub(2), 2);
		for (i, l) in lines.iter().enumerate() {
			put(
				buf,
				body.x + 1,
				body.y + i as u16,
				l,
				body.width.saturating_sub(2),
				Style::default().fg(app.theme.crit).add_modifier(Modifier::BOLD),
			);
		}
		let n = lines.len() as u16;
		body = Rect::new(body.x, body.y + n, body.width, body.height.saturating_sub(n));
	}
	// Control off: said on a dashboard whose widgets act, which are drawn disabled.
	let acts = app
		.ui
		.as_ref()
		.zip(app.current())
		.and_then(|(u, d)| u.dashboard(d).map(|d| !u.control_on() && d.widgets.iter().any(|w| w.acts())));
	if acts == Some(true) && body.height > 2 {
		let reason = app.ui.as_ref().and_then(|u| u.control.off_reason.clone());
		let words = format!("Actions are off: {}", control_words(reason.as_deref()));
		put(
			buf,
			body.x + 1,
			body.y,
			&words,
			body.width.saturating_sub(2),
			Style::default().fg(app.theme.warn),
		);
		body = Rect::new(body.x, body.y + 1, body.width, body.height - 1);
	}
	if app.ui.is_some() {
		app.draw_page(body, buf);
	} else {
		let name = app.machine.name.clone();
		let text = match &app.ui_error {
			Some(e) => format!("Can't show {name}: {e}"),
			None => format!("Connecting to {name}…"),
		};
		for (i, l) in wrap(&text, body.width.saturating_sub(4), body.height as usize).iter().enumerate() {
			put(
				buf,
				body.x + 2,
				body.y + 1 + i as u16,
				l,
				body.width.saturating_sub(4),
				Style::default().fg(app.theme.dim),
			);
		}
	}
	status(app, buf, Rect::new(area.x, status_y, area.width, 1));
	if app.actions.modal() {
		app.actions.render(area, buf, &app.theme, crate::app::now_ms());
	} else if app.help {
		help(app, buf, area);
	} else if app.layout_menu.is_some() {
		layout_menu(app, buf, area, body);
	}
}

fn role_words(role: &str) -> String {
	let mut c = role.chars();
	c.next()
		.map(|f| f.to_uppercase().collect::<String>() + c.as_str())
		.unwrap_or_default()
}

/// Why control is off and how to turn it on, in words; none while it is on.
pub fn control_words(reason: Option<&str>) -> &'static str {
	match reason {
		Some("held_off") => "Control held off at the computer (elamond control on, there)",
		Some("settings_unreadable") => "Control off: its settings don't read (elamond check, there)",
		_ => "Control off (control = true in its settings turns it on)",
	}
}

/// The title row; where the name and role end, and where the room after them ends (the words of
/// control being off, at the right, aside).
fn title(app: &App, buf: &mut Buffer, row: Rect) -> (u16, u16) {
	let t = &app.theme;
	let name = app
		.hello_name
		.clone()
		.or_else(|| app.ui.as_ref().map(|u| u.service.name.clone()).filter(|n| !n.is_empty()))
		.unwrap_or_else(|| app.machine.name.clone());
	let mut x = row.x + 1;
	x += put(
		buf,
		x,
		row.y,
		&name,
		row.width / 2,
		Style::default().fg(t.text).add_modifier(Modifier::BOLD),
	);
	let mut room = row.right();
	if let Some(ui) = &app.ui {
		if !ui.role.is_empty() {
			x += put(
				buf,
				x,
				row.y,
				&format!("  {}", role_words(&ui.role)),
				row.right().saturating_sub(x),
				Style::default().fg(t.dim),
			);
		}
		if !ui.control_on() {
			let words = control_words(ui.control.off_reason.as_deref());
			let w = put_right(
				buf,
				row.right() - 1,
				row.y,
				words,
				row.right().saturating_sub(x + 2),
				Style::default().fg(t.warn),
			);
			room = row.right().saturating_sub(w + 2);
		}
	}
	(x, room)
}

/// A header widget as a chip: its level's colour for its dot (none without a level), its text.
type Chip = (Option<Color>, String);

/// The header's widgets as chips: each its text in its level's colour. None when there is no
/// header, or nothing in it.
fn chip_list(app: &App) -> Option<Vec<Chip>> {
	let ui = app.ui.as_ref()?;
	let dash = ui.header.as_deref().and_then(|h| ui.dashboard(h))?;
	let widgets: Vec<_> = dash.all_widgets().into_iter().filter(|w| w.kind != "group").collect();
	if widgets.is_empty() {
		return None;
	}
	let t = &app.theme;
	let opts = format::Opts {
		fahrenheit: ui.profile.fahrenheit,
		network_bits: ui.profile.network_bits,
	};
	let mut out = Vec::new();
	for w in widgets {
		let s = app.states.get(&w.id).map(State);
		let text = match s {
			Some(s) => s
				.text()
				.map(str::to_owned)
				.or_else(|| format::value(s.v(), w.format(), w.unit(), opts)),
			None => None,
		}
		.or_else(|| w.str("text").filter(|_| !app.states.is_empty()).map(str::to_owned));
		let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
			continue;
		};
		let level = s.and_then(|s| s.level()).or(w.str("level"));
		let color = t.level(Level::parse(level), s.map(|s| s.blend()).unwrap_or(0.0), t.good);
		out.push((level.is_some().then_some(color), text));
	}
	Some(out)
}

/// The cells a chip takes, its dot included.
fn chip_width((dot, text): &Chip) -> u16 {
	text.width() as u16 + if dot.is_some() { 2 } else { 0 }
}

/// The chips along `row`, from a cell in, three cells apart.
fn draw_chips(t: &Theme, buf: &mut Buffer, row: Rect, list: &[Chip]) {
	let mut x = row.x + 1;
	for (dot, text) in list {
		if x >= row.right() {
			break;
		}
		if let Some(color) = dot {
			x += put(buf, x, row.y, "● ", row.right() - x, Style::default().fg(*color));
		}
		x += put(buf, x, row.y, text, row.right().saturating_sub(x), Style::default().fg(t.text)) + 3;
	}
}

fn tabs(app: &mut App, buf: &mut Buffer, row: Rect) {
	app.tab_hits.clear();
	let Some(ui) = &app.ui else { return };
	let t = &app.theme;
	let on = app.stack.first().cloned();
	let ids = ui.tab_ids();
	let labels: Vec<String> = ids
		.iter()
		.enumerate()
		.map(|(i, id)| {
			let title = ui
				.dashboard(id)
				.map(|d| d.title.clone())
				.filter(|t| !t.is_empty())
				.unwrap_or_else(|| id.clone());
			if i < 9 {
				format!(" {} {title} ", i + 1)
			} else {
				format!(" {title} ")
			}
		})
		.collect();
	// The tab on screen always shows: on a narrow terminal the ones before it give way, a ‹ says so.
	let room = usize::from(row.width.saturating_sub(1));
	let chosen = ids.iter().position(|id| on.as_deref() == Some(id.as_str())).unwrap_or(0);
	let mut first = 0;
	while first < chosen {
		let lead = if first > 0 { 2 } else { 0 };
		let wide: usize = labels[first..=chosen].iter().map(|l| l.width() + 1).sum::<usize>() + lead;
		if wide <= room {
			break;
		}
		first += 1;
	}
	let mut x = row.x + 1;
	if first > 0 {
		x += put(buf, x, row.y, "‹ ", row.width.saturating_sub(1), Style::default().fg(t.dim));
	}
	for (i, (id, label)) in ids.iter().zip(&labels).enumerate().skip(first) {
		let selected = on.as_deref() == Some(id.as_str());
		let style = if selected {
			Style::default().fg(t.accent).add_modifier(Modifier::BOLD | Modifier::REVERSED)
		} else {
			Style::default().fg(t.dim)
		};
		if x >= row.right() {
			break;
		}
		let w = put(buf, x, row.y, label, row.right() - x, style);
		app.tab_hits.push((x, x + w, row.y, i));
		x += w + 1;
	}
}

/// The way back from a page opened over a tab: the tab, the pages over it, and Esc.
fn trail(app: &App, buf: &mut Buffer, row: Rect) {
	let Some(ui) = &app.ui else { return };
	let t = &app.theme;
	let titles: Vec<String> = app
		.stack
		.iter()
		.map(|d| {
			ui.dashboard(d)
				.map(|x| x.title.clone())
				.filter(|x| !x.is_empty())
				.unwrap_or_else(|| d.clone())
		})
		.collect();
	let used = put(buf, row.x + 1, row.y, "‹ Esc  ", row.width, Style::default().fg(t.focus));
	let (last, before) = titles.split_last().map(|(l, b)| (l.clone(), b.join(" › "))).unwrap_or_default();
	let x = row.x + 1 + used;
	let w = put(
		buf,
		x,
		row.y,
		&format!("{before} › "),
		row.right().saturating_sub(x),
		Style::default().fg(t.dim),
	);
	put(
		buf,
		x + w,
		row.y,
		&last,
		row.right().saturating_sub(x + w),
		Style::default().fg(t.text).add_modifier(Modifier::BOLD),
	);
}

/// The keys the status line names, by its width: the most a wide one has room for.
fn status_keys(width: u16) -> &'static str {
	if width > 90 {
		"Tab focus · Enter act · Esc back · L layout · ? help · q quit"
	} else if width > 70 {
		"Tab focus · Enter act · Esc back · ? help · q quit"
	} else {
		"? help"
	}
}

fn status(app: &App, buf: &mut Buffer, row: Rect) {
	let t = &app.theme;
	fill(buf, row, Style::default());
	let right = status_keys(row.width);
	let kw = right.width() as u16;
	put_right(buf, row.right() - 1, row.y, right, kw, Style::default().fg(t.dim));
	let room = row.width.saturating_sub(kw + 3);
	if let Some(toast) = app.toasts.back() {
		let style = if toast.loud {
			Style::default().fg(t.crit).add_modifier(Modifier::BOLD)
		} else {
			Style::default().fg(t.text)
		};
		put(buf, row.x + 1, row.y, &toast.text, room, style);
		return;
	}
	let (text, color) = if app.unauthorized {
		("Unpaired: the computer no longer accepts this client".to_owned(), t.crit)
	} else {
		match &app.status {
			Status::Live if app.ui_fresh => ("● Live".to_owned(), t.good),
			Status::Live => ("● Live · dashboards as kept last".to_owned(), t.good),
			Status::Connecting if app.offline => ("No connection to the computer. Trying again…".to_owned(), t.warn),
			Status::Connecting => ("Connecting…".to_owned(), t.dim),
			Status::Down { retry_at, why, .. } => {
				// The countdown first: a narrow line cuts what follows it.
				let secs = retry_at.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64;
				let shown = if app.ui.is_some() && !app.ui_fresh {
					" · the dashboards as kept last"
				} else {
					""
				};
				(format!("No connection · again in {secs} s (Ctrl-R: now){shown} · {why}"), t.warn)
			}
			Status::Stopped => ("Stopped".to_owned(), t.dim),
		}
	};
	put(buf, row.x + 1, row.y, &text, room, Style::default().fg(color));
}

/// A line of the help: a heading, or keys and what they do. The keys are alternatives (or keys
/// that go together), each kept whole: a narrow help puts them one under the other.
enum Help {
	Head(&'static str),
	Keys(&'static [&'static str], &'static str),
}

use Help::{Head, Keys};

/// Every key there is, as the app and the widgets take them. The arrows apart by a space: a
/// terminal that draws an arrow wider than its cell can't run them into each other.
const HELP: &[Help] = &[
	Head("Every page"),
	Keys(&["1–9", "[ ]"], "a tab; the one before, the next"),
	Keys(&["Tab", "Shift-Tab"], "the next widget, the one before"),
	Keys(&["← ↑ → ↓", "h j k l"], "the nearest widget that way; past the last, scroll"),
	Keys(&["PgUp PgDn Space", "g G"], "scroll a screen; to the top, the bottom"),
	Keys(&["Enter"], "act on it: run, open, choose"),
	Keys(&["Esc", "Backspace"], "back from a page opened over a tab"),
	Keys(&["L"], "the layout: columns, density"),
	Keys(&["Ctrl-R"], "connect again now"),
	Keys(&["?"], "these keys"),
	Keys(&["q", "Ctrl-C"], "quit"),
	Head("The widget with the focus"),
	Keys(&["Space"], "fold a group or a table that folds"),
	Keys(&["↑ ↓ PgUp PgDn", "g G"], "a table's rows, a log's lines; past their end, on"),
	Keys(&["/", "Esc"], "search a table or a log; clear it"),
	Keys(&["s S"], "a table's next order; the one before"),
	Keys(&["Enter", "→ ←"], "a table's row: open, close; a log: wrap"),
	Keys(&["a", "1–9"], "a table row's actions; one of them, from its list"),
	Keys(&["o"], "a row's link; a log's older lines; a command's output"),
	Keys(&["r R"], "a graph's or a timeline's next range; the one before"),
	Keys(&["← →", "Shift", "Esc"], "a graph or a timeline: read a moment; by tenths; stop"),
	Keys(&["f F", "x"], "a log's least level, up or down; wrap"),
	Keys(&["Enter", "↑ ↓", "Esc"], "a choice: open its list, pick; move in it; close it"),
	Keys(&["← → + -", "Home End"], "a slider: move it; sent as the keys stop, or Enter"),
	Keys(
		&["Enter", "n p", "← → + - m"],
		"media: play or pause; next, previous; seek, volume, mute",
	),
];

/// The help's widest (cells), and the widest its keys' column is, as a share of its inside.
const HELP_WIDEST: u16 = 86;
const KEYS_SHARE: (u16, u16) = (2, 5);
/// Cells between the keys' column and what they do.
const KEYS_GAP: u16 = 3;

/// A row of the help as laid out: the keys' part, what they do, and whether it is a heading.
type HelpRow = (String, String, bool);

/// The help's rows at `width` cells inside: the keys' column as wide as the widest keys there
/// are (at most a share of the width), keys that don't fit it one group a row, what they do
/// wrapped beside them. A blank row before each heading but the first. The column's width too.
fn help_rows(width: u16) -> (Vec<HelpRow>, u16) {
	let joined = |keys: &[&str]| keys.join("  ");
	let widest = HELP
		.iter()
		.filter_map(|h| match h {
			Keys(k, _) => Some(joined(k).width() as u16),
			Head(_) => None,
		})
		.max()
		.unwrap_or(0);
	let longest_group = HELP
		.iter()
		.filter_map(|h| match h {
			Keys(k, _) => k.iter().map(|g| g.width() as u16).max(),
			Head(_) => None,
		})
		.max()
		.unwrap_or(0);
	let most = (width * KEYS_SHARE.0 / KEYS_SHARE.1).max(longest_group.min(width / 2));
	let keys_w = widest.min(most).max(1);
	let what_w = width.saturating_sub(keys_w + KEYS_GAP).max(1);
	let mut rows = Vec::new();
	for (i, h) in HELP.iter().enumerate() {
		match h {
			Head(words) => {
				if i > 0 {
					rows.push((String::new(), String::new(), false));
				}
				rows.push(((*words).to_owned(), String::new(), true));
			}
			Keys(keys, what) => {
				// The keys on one row where they fit; else as many groups a row as fit.
				let mut parts: Vec<String> = Vec::new();
				for g in keys.iter() {
					match parts.last_mut() {
						Some(last) if (last.width() + 2 + g.width()) as u16 <= keys_w => {
							last.push_str("  ");
							last.push_str(g);
						}
						_ => parts.push(fit(g, keys_w)),
					}
				}
				let said = wrap(what, what_w, 8);
				for k in 0..parts.len().max(said.len()) {
					rows.push((
						parts.get(k).cloned().unwrap_or_default(),
						said.get(k).cloned().unwrap_or_default(),
						false,
					));
				}
			}
		}
	}
	(rows, keys_w)
}

fn help(app: &mut App, buf: &mut Buffer, area: Rect) {
	let t = &app.theme;
	let w = area.width.saturating_sub(4).min(HELP_WIDEST);
	if w < 12 || area.height < 5 {
		return;
	}
	let inside = w - 4;
	let (rows, keys_w) = help_rows(inside);
	// Its rows, a blank one over them, and under them a blank one and its keys.
	let h = (rows.len() as u16 + 5).min(area.height);
	let rect = Rect::new(area.x + (area.width - w) / 2, area.y + area.height.saturating_sub(h) / 2, w, h);
	fill(buf, rect, Style::default());
	let block = ratatui::widgets::Block::bordered()
		.border_type(ratatui::widgets::BorderType::Rounded)
		.border_style(Style::default().fg(t.focus))
		.title(" Keys ");
	ratatui::widgets::Widget::render(block, rect, buf);
	let view = rect.height.saturating_sub(5).max(1) as usize;
	let scrollable = rows.len() > view;
	let most = rows.len().saturating_sub(view);
	let first = usize::from(app.help_scroll).min(most);
	app.help_scroll = first as u16;
	let top = rect.y + 2;
	let x = rect.x + 2;
	for (i, (keys, what, head)) in rows.iter().skip(first).take(view).enumerate() {
		let y = top + i as u16;
		if *head {
			put(buf, x, y, keys, inside, Style::default().fg(t.dim).add_modifier(Modifier::BOLD));
			continue;
		}
		put(buf, x, y, keys, keys_w, Style::default().fg(t.accent).add_modifier(Modifier::BOLD));
		let dx = x + keys_w + KEYS_GAP;
		put(buf, dx, y, what, rect.right().saturating_sub(dx + 2), Style::default().fg(t.text));
	}
	// What is cut off is said at the edge, and how to see it.
	let more = Style::default().fg(t.dim);
	if first > 0 {
		put(buf, rect.right().saturating_sub(3), rect.y, "▲", 1, more);
	}
	if first < most {
		put(buf, rect.right().saturating_sub(3), rect.bottom() - 1, "▼", 1, more);
	}
	let keys = if scrollable {
		"↑↓ PgUp PgDn scroll · any other key closes"
	} else {
		"Any key closes"
	};
	let kw = (keys.width() as u16).min(inside);
	if rect.height >= 4 {
		put(buf, x + (inside - kw) / 2, rect.bottom() - 2, keys, inside, more);
	}
}

/// The Layout menu, at the top right of the dashboard so it shows behind as it is laid out anew:
/// a row for each choice with its value between ‹ ›, Reset, how many columns there are, its keys.
fn layout_menu(app: &mut App, buf: &mut Buffer, area: Rect, body: Rect) {
	let t = &app.theme;
	let layout = app.arrange.layout();
	let chosen = app.layout_menu.unwrap_or(0);
	let label_w = Choice::ALL.iter().map(|c| c.words().width()).max().unwrap_or(0) as u16;
	let value = |c: Choice| match c {
		Choice::Columns => layout.columns.words(),
		Choice::Density => layout.density.words(),
	};
	let widest_value = crate::arrange::Columns::ALL
		.iter()
		.map(|c| c.words().width())
		.chain(Density::ALL.iter().map(|d| d.words().width()))
		.max()
		.unwrap_or(0) as u16;
	let cols = grid::columns_for(body.width, layout.columns);
	// How many there are at this width, and why fewer than asked.
	let here = if cols == 1 {
		"1 column here".to_owned()
	} else {
		format!("{cols} columns here")
	};
	let now = match layout.columns.count() {
		Some(asked) if asked != cols => format!("{here}: {asked} need {} cells", asked * grid::COLUMN_MIN),
		_ => here,
	};
	let keys = "←→ change · ↑↓ row · Esc";
	let inner_w = (label_w + 3 + widest_value + 4).max(now.width() as u16).max(keys.width() as u16) + 2;
	let w = (inner_w + 4).min(area.width);
	// Its rows: a blank one, the choices, Reset, a blank one, the columns here, a blank one, the keys.
	let h = (MENU_ROWS as u16 + 7).min(area.height);
	if w < 16 || h < 5 {
		app.layout_menu = None;
		return;
	}
	let x = area.right().saturating_sub(w + 1).max(area.x);
	let y = body.y.min(area.bottom().saturating_sub(h));
	let rect = Rect::new(x, y, w, h);
	// What is under it cleared to the terminal's colours, and a column either side.
	let wide = Rect::new(rect.x.saturating_sub(1), rect.y, rect.width + 2, rect.height).intersection(buf.area);
	for yy in wide.top()..wide.bottom() {
		for xx in wide.left()..wide.right() {
			buf[(xx, yy)].reset();
		}
	}
	let border = Style::default().fg(t.focus).add_modifier(Modifier::BOLD);
	let block = ratatui::widgets::Block::bordered()
		.border_type(ratatui::widgets::BorderType::Rounded)
		.border_style(border);
	ratatui::widgets::Widget::render(block, rect, buf);
	put(
		buf,
		rect.x + 1,
		rect.y,
		" Layout ",
		rect.width.saturating_sub(2),
		Style::default().fg(t.text).add_modifier(Modifier::BOLD),
	);
	app.menu_hits.push((rect, MenuHit::Menu));
	let (ix, iw) = (rect.x + 2, rect.width.saturating_sub(4));
	let text = Style::default().fg(t.text);
	let dim = Style::default().fg(t.dim);
	// What is chosen reversed, as in the dialogs.
	let on = |row: usize, s: Style| if row == chosen { s.add_modifier(Modifier::REVERSED) } else { s };
	let mut ry = rect.y + 2;
	for (row, c) in Choice::ALL.iter().enumerate() {
		if ry >= rect.bottom() - 1 {
			break;
		}
		let line = Rect::new(ix, ry, iw, 1);
		if row == chosen {
			fill(buf, line, on(row, Style::default()));
		}
		put(buf, ix + 1, ry, c.words(), label_w, on(row, text));
		let vx = ix + 1 + label_w + 2;
		let v = format!("‹ {} ›", value(*c));
		let used = put(buf, vx, ry, &v, ix + iw - vx, on(row, text.add_modifier(Modifier::BOLD)));
		// A click on ‹ steps back; anywhere else on the row, on.
		app.menu_hits.push((line, MenuHit::Step(row, 1)));
		app.menu_hits.push((Rect::new(vx, ry, 2.min(used), 1), MenuHit::Step(row, -1)));
		ry += 1;
	}
	if ry < rect.bottom() - 1 {
		let reset = MENU_ROWS - 1;
		let line = Rect::new(ix, ry, iw, 1);
		if chosen == reset {
			fill(buf, line, on(reset, Style::default()));
		}
		let words = if app.arrange.any() { "Reset" } else { "Reset (as it is)" };
		put(buf, ix + 1, ry, words, iw.saturating_sub(1), on(reset, text));
		app.menu_hits.push((line, MenuHit::Step(reset, 1)));
		ry += 2;
	}
	if ry < rect.bottom() - 1 {
		put(buf, ix + 1, ry, &now, iw.saturating_sub(1), dim);
	}
	if rect.height >= 6 {
		let kw = (keys.width() as u16).min(iw);
		put(buf, ix + (iw - kw) / 2, rect.bottom() - 2, keys, iw, dim);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The help drawn on a terminal `w` wide (as tall as it is, so none of it scrolls), as rows of
	/// cells: each its text, and whether it is a key's (bold, in the accent).
	fn help_cells(w: u16) -> Vec<Vec<(String, bool)>> {
		let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
		let machine = crate::store::Machine {
			id: "elamon-tui-test-no-such-computer".into(),
			fingerprint: "0".repeat(64),
			port: 1,
			..Default::default()
		};
		let mut app = App::new(machine, tx).expect("app");
		app.theme = Theme::new(crate::theme::Depth::Truecolor, false);
		app.help = true;
		let area = Rect::new(0, 0, w, 120);
		let mut buf = Buffer::empty(area);
		help(&mut app, &mut buf, area);
		let accent = Style::default().fg(app.theme.accent).add_modifier(Modifier::BOLD);
		// Inside its border and the cell of air either side.
		let hw = w.saturating_sub(4).min(HELP_WIDEST);
		let left = (w - hw) / 2 + 2;
		(0..area.height)
			.map(|y| {
				(left..left + hw - 4)
					.map(|x| {
						let c = &buf[(x, y)];
						(
							c.symbol().to_owned(),
							c.fg == accent.fg.unwrap_or_default() && c.modifier.contains(Modifier::BOLD),
						)
					})
					.collect()
			})
			.collect()
	}

	#[tokio::test]
	async fn no_key_runs_into_what_it_does_and_none_is_cut() {
		for w in [24, 34, 40, 52, 60, 80, 120, 200] {
			let cells = help_cells(w);
			for row in &cells {
				let last_key = row.iter().rposition(|(s, k)| *k && s != " ");
				let first_said = row.iter().position(|(s, k)| !*k && s != " ");
				if let (Some(k), Some(s)) = (last_key, first_said) {
					assert!(k + 2 < s, "at {w}: {:?}", row.iter().map(|c| c.0.as_str()).collect::<String>());
				}
			}
			// Every group of keys whole (or, narrower than any could be, cut with an ellipsis).
			let text: String = cells
				.iter()
				.map(|r| r.iter().filter(|c| c.1).map(|c| c.0.as_str()).collect::<String>() + "\n")
				.collect();
			for h in HELP {
				if let Keys(keys, _) = h {
					for g in keys.iter() {
						assert!(text.contains(g) || text.contains('…'), "at {w}: {g} in\n{text}");
					}
				}
			}
			// Nothing said is cut but with an ellipsis, wrapped at words.
			let (rows, _) = help_rows(w.saturating_sub(4).min(HELP_WIDEST) - 4);
			for h in HELP {
				if let Keys(_, what) = h {
					let said: String = rows
						.iter()
						.map(|r| r.1.as_str())
						.filter(|s| !s.is_empty())
						.collect::<Vec<_>>()
						.join(" ");
					assert!(said.contains(what) || w < 40, "at {w}: {what}");
				}
			}
		}
	}

	#[test]
	fn the_keys_column_is_as_wide_as_the_widest_keys() {
		let (_, keys_w) = help_rows(82);
		assert_eq!(keys_w, "Enter  n p  ← → + - m".width() as u16);
		// Narrow: a group a row, none cut.
		let (rows, keys_w) = help_rows(32);
		assert!(keys_w < 20);
		assert!(rows.iter().any(|r| r.0 == "PgUp PgDn Space") && rows.iter().any(|r| r.0 == "g G"));
	}
}
