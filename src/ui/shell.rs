//! The frame: the computer's name with its role and control state, the header's chips under it,
//! the tabs, the way back from a page opened over a tab, the dashboard, and the status line (the
//! connection, toasts, keys). Over them, the action's dialog or the help.
use std::time::Instant;

use ratatui::{
	Frame,
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::format;
use crate::net::stream::Status;
use crate::proto::State;
use crate::theme::Level;
use crate::ui::widgets::common::{fill, put, put_right, wrap};

pub fn draw(f: &mut Frame, app: &mut App) {
	let area = f.area();
	let buf = f.buffer_mut();
	app.ensure_page();
	if area.height < 4 || area.width < 10 {
		put(buf, area.x, area.y, "Too small", area.width, Style::default());
		return;
	}
	let mut y = area.y;
	title(app, buf, Rect::new(area.x, y, area.width, 1));
	y += 1;
	if chips(app, buf, Rect::new(area.x, y, area.width, 1)) {
		y += 1;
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

fn title(app: &App, buf: &mut Buffer, row: Rect) {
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
			put_right(
				buf,
				row.right() - 1,
				row.y,
				words,
				row.right().saturating_sub(x + 2),
				Style::default().fg(t.warn),
			);
		}
	}
}

/// The header's widgets as chips: each its text in its level's colour. False when there are none.
fn chips(app: &App, buf: &mut Buffer, row: Rect) -> bool {
	let Some(ui) = &app.ui else { return false };
	let Some(dash) = ui.header.as_deref().and_then(|h| ui.dashboard(h)) else {
		return false;
	};
	let widgets: Vec<_> = dash.all_widgets().into_iter().filter(|w| w.kind != "group").collect();
	if widgets.is_empty() {
		return false;
	}
	let t = &app.theme;
	let opts = format::Opts {
		fahrenheit: ui.profile.fahrenheit,
		network_bits: ui.profile.network_bits,
	};
	let mut x = row.x + 1;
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
		if x >= row.right() {
			break;
		}
		if level.is_some() {
			x += put(buf, x, row.y, "● ", row.right() - x, Style::default().fg(color));
		}
		x += put(buf, x, row.y, &text, row.right().saturating_sub(x), Style::default().fg(t.text)) + 3;
	}
	true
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

fn status(app: &App, buf: &mut Buffer, row: Rect) {
	let t = &app.theme;
	fill(buf, row, Style::default());
	let keys = "Tab focus · Enter act · Esc back · ? help · q quit";
	let kw = if row.width > 70 {
		keys.width() as u16
	} else {
		"? help".width() as u16
	};
	let right = if row.width > 70 { keys } else { "? help" };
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

const HELP: &[(&str, &str)] = &[
	("1–9  [ ]", "tabs: that one, the one before, the next"),
	("Tab  Shift-Tab", "the next or the one before"),
	("←↑→↓  hjkl", "the nearest that way; past the last, scroll"),
	("PgUp PgDn Space  g G", "scroll a screen; to the top, the bottom"),
	("Enter", "act on it: run, open, choose"),
	("Esc  Backspace", "back from a page opened over a tab"),
	("Space", "fold a group or table that folds"),
	("↑↓ PgUp PgDn g G", "in a table or log: its rows; past its end, the page"),
	("s S", "a table's next order; the one before"),
	("/  Esc", "search a table or log; clear it"),
	("Enter → ←", "a table's row: open, close; a log: wrap"),
	("a  1–9", "a table row's actions; one of them, from its list"),
	("o", "a row's link; older log lines; a command's output"),
	("r  R", "a graph's or timeline's next range; the one before"),
	("← →  Shift  Esc", "a graph or timeline: read a moment; by tenths; stop"),
	("f F  x", "a log's least level, up or down; wrap"),
	("n p ← → + - m", "media: next, previous, seek, volume, mute"),
	("← → + - Home End", "a slider: move it; sent as the keys stop, or Enter"),
	("Ctrl-R", "connect again now"),
	("q  Ctrl-C", "quit"),
];

fn help(app: &App, buf: &mut Buffer, area: Rect) {
	let t = &app.theme;
	let w = area.width.saturating_sub(4).min(78);
	let h = (HELP.len() as u16 + 4).min(area.height);
	let rect = Rect::new(area.x + (area.width - w) / 2, area.y + area.height.saturating_sub(h) / 2, w, h);
	fill(buf, rect, Style::default());
	let block = ratatui::widgets::Block::bordered()
		.border_type(ratatui::widgets::BorderType::Rounded)
		.border_style(Style::default().fg(t.focus))
		.title(" Keys ");
	ratatui::widgets::Widget::render(block, rect, buf);
	// The keys' column as wide as the widest, a third of a narrow one at most.
	let keys_w = HELP.iter().map(|(k, _)| k.width() as u16).max().unwrap_or(0).min(w / 3);
	let rows = rect.height.saturating_sub(3) as usize;
	for (i, (k, what)) in HELP.iter().enumerate().take(rows) {
		let y = rect.y + 2 + i as u16;
		// The last row that fits says there is more, when there is.
		if i + 1 == rows && rows < HELP.len() {
			put(
				buf,
				rect.x + 2,
				y,
				"… (a taller terminal shows them all)",
				w.saturating_sub(4),
				Style::default().fg(t.dim),
			);
			break;
		}
		put(
			buf,
			rect.x + 2,
			y,
			k,
			keys_w,
			Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
		);
		let x = rect.x + 4 + keys_w;
		put(buf, x, y, what, rect.right().saturating_sub(x + 2), Style::default().fg(t.text));
	}
}
