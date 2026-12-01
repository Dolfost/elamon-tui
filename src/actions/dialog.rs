//! The flow's dialogs and the output of a command, drawn over everything: centred, bordered,
//! wrapped to their width, with their keys under them, down to 40x12. A dialog clears what is
//! under it (and a column around it) to the terminal's own colours, so its text reads on any
//! background; what has the focus in it is reversed rather than coloured.
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Modifier, Style},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::flow::{Confirm, Flow, Stage, Typed};
use super::form::{Field, Form};
use super::settle::spinner;
use super::words;
use crate::proto::ActionResult;
use crate::theme::Theme;
use crate::ui::widgets::common::{fit, icon, put, wrap};

/// A run of text in one style.
type Span = (String, Style);
/// A line of a dialog: its spans, one after the other.
type Line = Vec<Span>;

fn line(text: impl Into<String>, style: Style) -> Line {
	vec![(text.into(), style)]
}

/// The widest a dialog is.
const WIDEST: u16 = 68;
/// The widest the output of a command is shown.
const OUTPUT_WIDEST: u16 = 110;

/// Clears `rect` (and a column either side) to the terminal's own colours.
fn clear(buf: &mut Buffer, rect: Rect) {
	let wide = Rect::new(rect.x.saturating_sub(1), rect.y, rect.width + 2, rect.height).intersection(buf.area);
	for y in wide.top()..wide.bottom() {
		for x in wide.left()..wide.right() {
			buf[(x, y)].reset();
		}
	}
}

/// A dialog's frame: its border (red when `loud`), its title in it; the inside back.
fn frame(buf: &mut Buffer, rect: Rect, theme: &Theme, title: &str, glyph: Option<&str>, loud: bool) -> Rect {
	clear(buf, rect);
	let border = Style::default()
		.fg(if loud { theme.crit } else { theme.focus })
		.add_modifier(Modifier::BOLD);
	let block = ratatui::widgets::Block::bordered()
		.border_type(ratatui::widgets::BorderType::Rounded)
		.border_style(border);
	ratatui::widgets::Widget::render(block, rect, buf);
	let room = rect.width.saturating_sub(4);
	let head = match glyph {
		Some(g) => format!(" {g} {title} "),
		None => format!(" {title} "),
	};
	put(
		buf,
		rect.x + 1,
		rect.y,
		&head,
		room,
		Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
	);
	Rect::new(rect.x + 2, rect.y + 1, rect.width.saturating_sub(4), rect.height.saturating_sub(2))
}

fn draw_line(buf: &mut Buffer, x: u16, y: u16, width: u16, l: &Line) {
	let mut at = x;
	for (text, style) in l {
		let room = (x + width).saturating_sub(at);
		if room == 0 {
			break;
		}
		at += put(buf, at, y, text, room, *style);
	}
}

fn line_width(l: &Line) -> u16 {
	l.iter().map(|(t, _)| t.width() as u16).sum()
}

/// A dialog of `body` over `footer` (centred), as tall as it needs and `area` allows: the body is
/// cut to fit, keeping its row `keep` on screen (the field with the cursor).
#[allow(clippy::too_many_arguments)]
fn dialog(
	area: Rect,
	buf: &mut Buffer,
	theme: &Theme,
	title: &str,
	glyph: Option<&str>,
	loud: bool,
	body: &[Line],
	keep: usize,
	footer: &[Line],
) {
	let width = dialog_width(area);
	let inner_w = width.saturating_sub(4);
	// A blank row above the body and one above the footer, while there is room for them (and
	// two rows of the body at least).
	let want = body.len() as u16 + footer.len() as u16 + 4;
	let height = want.min(area.height);
	let pad = height == want || height >= footer.len() as u16 + 6;
	let rect = Rect::new(
		area.x + area.width.saturating_sub(width) / 2,
		area.y + area.height.saturating_sub(height) / 2,
		width,
		height,
	);
	let inner = frame(buf, rect, theme, title, glyph, loud);
	let rows = inner.height.saturating_sub(footer.len() as u16 + if pad { 2 } else { 0 }) as usize;
	let first = if body.len() > rows {
		(keep + 1).saturating_sub(rows).min(body.len() - rows)
	} else {
		0
	};
	let top = inner.y + u16::from(pad);
	for (i, l) in body.iter().skip(first).take(rows).enumerate() {
		draw_line(buf, inner.x, top + i as u16, inner_w, l);
	}
	// What is cut off is said at the edge.
	let more = Style::default().fg(theme.dim);
	if first > 0 {
		put(buf, rect.right().saturating_sub(3), rect.y, "▲", 1, more);
	}
	if first + rows < body.len() {
		put(buf, rect.right().saturating_sub(3), rect.bottom() - 1, "▼", 1, more);
	}
	let base = inner.bottom().saturating_sub(footer.len() as u16);
	for (i, l) in footer.iter().enumerate() {
		let w = line_width(l).min(inner_w);
		draw_line(buf, inner.x + (inner_w - w) / 2, base + i as u16, inner_w, l);
	}
}

fn dialog_width(area: Rect) -> u16 {
	area.width.saturating_sub(2).min(WIDEST).max(area.width.min(20))
}

/// Text wrapped to the dialog's width, each line in `style`.
fn para(text: &str, width: u16, style: Style) -> Vec<Line> {
	wrap(text, width, 12).into_iter().map(|l| line(l, style)).collect()
}

/// Two buttons, Cancel first, the focused one reversed; the confirming one red for `danger`, dim
/// while it can't be pressed.
fn buttons(theme: &Theme, ok: &str, yes: bool, danger: bool, ready: bool) -> Line {
	let plain = Style::default().fg(theme.text);
	let ok_color = if !ready {
		theme.dim
	} else if danger {
		theme.crit
	} else {
		theme.accent
	};
	let mut ok_style = Style::default().fg(ok_color).add_modifier(Modifier::BOLD);
	let mut cancel_style = plain;
	if yes {
		ok_style = ok_style.add_modifier(Modifier::REVERSED);
	} else {
		cancel_style = cancel_style.add_modifier(Modifier::REVERSED);
	}
	vec![
		("[ Cancel ]".into(), cancel_style),
		("   ".into(), plain),
		(format!("[ {ok} ]"), ok_style),
	]
}

fn hint(theme: &Theme, text: &str) -> Line {
	line(text, Style::default().fg(theme.dim))
}

/// The dialog of `flow`, over `area`.
pub fn render_flow(flow: &Flow, area: Rect, buf: &mut Buffer, theme: &Theme, now_ms: i64) {
	let width = dialog_width(area).saturating_sub(4);
	let glyph = Some(icon(flow.action.icon.as_deref()));
	let text = Style::default().fg(theme.text);
	let bold = text.add_modifier(Modifier::BOLD);
	let button = fit(&flow.button, width.saturating_sub(18).max(6));
	match &flow.stage {
		Stage::Confirm(Confirm { title, body, danger, yes }) => {
			let mut lines = para(title, width, bold);
			if let Some(b) = body {
				lines.push(Vec::new());
				lines.extend(para(b, width, text));
			}
			let name = if flow.action.name.is_empty() {
				&flow.said
			} else {
				&flow.action.name
			};
			dialog(
				area,
				buf,
				theme,
				name,
				glyph,
				*danger,
				&lines,
				0,
				&[
					buttons(theme, &button, *yes, *danger, true),
					hint(theme, "y yes · n or Esc no · ←→ choose"),
				],
			);
		}
		Stage::Typed(Typed {
			title,
			body,
			field,
			expect,
			input,
			wrong,
		}) => {
			let mut lines = para(body, width, text);
			lines.push(Vec::new());
			let ok = input == expect;
			let label = format!("{field}: ");
			let room = width.saturating_sub(label.width() as u16 + 1);
			// What is typed, its end in view; drawn safe, compared as typed.
			let shown = words::clean(input);
			let shown = tail(&shown, room);
			lines.push(vec![
				(label, text),
				(
					format!("{shown}▏"),
					Style::default()
						.fg(if ok { theme.good } else { theme.text })
						.add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
				),
			]);
			if *wrong {
				lines.extend(para(
					"That isn’t it: type it exactly as shown.",
					width,
					Style::default().fg(theme.crit),
				));
			}
			dialog(
				area,
				buf,
				theme,
				title,
				glyph,
				true,
				&lines,
				lines.len().saturating_sub(1),
				&[
					buttons(theme, &button, ok, true, ok),
					hint(
						theme,
						if ok {
							"Enter runs it · Esc cancels"
						} else {
							"type it exactly · Esc cancels"
						},
					),
				],
			);
		}
		Stage::Params(form) => {
			let (lines, keep) = form_lines(form, width, theme);
			let ok_style = Style::default().fg(theme.accent).add_modifier(Modifier::BOLD);
			let keys = if form.picker() {
				"↑↓ choose · Enter · Esc cancels"
			} else {
				"↑↓ field · ←→ change · Enter · Esc"
			};
			dialog(
				area,
				buf,
				theme,
				&form.title,
				glyph,
				false,
				&lines,
				keep,
				&[
					vec![("[ Cancel ]".into(), text), ("   ".into(), text), ("[ Continue ]".into(), ok_style)],
					hint(theme, keys),
				],
			);
		}
		Stage::Sending => {
			let secs = flow.running_for();
			let mut lines = vec![vec![
				(format!("{} ", spinner(now_ms)), Style::default().fg(theme.accent)),
				(
					if secs >= 1 {
						format!("Running… {secs} s")
					} else {
						"Running…".to_owned()
					},
					bold,
				),
			]];
			lines.push(Vec::new());
			lines.extend(para(
				"Closing this doesn't stop it: how it ends shows by its widget and below.",
				width,
				Style::default().fg(theme.dim),
			));
			dialog(
				area,
				buf,
				theme,
				&flow.said,
				glyph,
				false,
				&lines,
				0,
				&[hint(theme, "Esc or Enter closes this")],
			);
		}
	}
}

/// The end of `text` that fits `width` cells.
fn tail(text: &str, width: u16) -> String {
	let mut w = 0usize;
	let mut start = text.len();
	for (i, c) in text.char_indices().rev() {
		w += c.width().unwrap_or(0);
		if w > width as usize {
			break;
		}
		start = i;
	}
	text[start..].to_owned()
}

/// The form's lines, and which has the cursor.
fn form_lines(form: &Form, width: u16, theme: &Theme) -> (Vec<Line>, usize) {
	let text = Style::default().fg(theme.text);
	let dim = Style::default().fg(theme.dim);
	let crit = Style::default().fg(theme.crit);
	let mut lines: Vec<Line> = Vec::new();
	let mut keep = 0;
	if form.picker() {
		let f = &form.fields[0];
		let name = f.param.name();
		if !name.trim().eq_ignore_ascii_case(form.title.trim()) {
			lines.push(line(name, dim));
		}
		let now = f.value.as_str().unwrap_or("");
		for c in &f.param.choices {
			let on = c.value == now;
			if on {
				keep = lines.len();
			}
			let style = if on {
				text.add_modifier(Modifier::BOLD | Modifier::REVERSED)
			} else {
				text
			};
			lines.push(vec![
				(if on { "› ".into() } else { "  ".into() }, text),
				(format!("{} {}", if on { "●" } else { "○" }, words::clean(c.name())), style),
			]);
		}
		if let Some(e) = &f.error {
			lines.extend(para(e, width, crit));
		}
		return (lines, keep);
	}
	// Names in a column of their own, as wide as the widest (half the width at most).
	let names: Vec<String> = form
		.fields
		.iter()
		.map(
			|f| match f.param.unit.as_deref().filter(|u| !u.is_empty() && f.param.kind != "range") {
				Some(u) => format!("{} ({u})", f.param.name()),
				None => f.param.name().to_owned(),
			},
		)
		.collect();
	let col = names.iter().map(|n| n.width() as u16).max().unwrap_or(0).min(width / 2) + 1;
	let room = width.saturating_sub(col + 2);
	for (i, (f, name)) in form.fields.iter().zip(&names).enumerate() {
		let here = i == form.cursor;
		if here {
			keep = lines.len();
		}
		let name_style = if here { text.add_modifier(Modifier::BOLD) } else { text };
		let mut l: Line = vec![
			(if here { "› ".into() } else { "  ".into() }, Style::default().fg(theme.accent)),
			(format!("{:<w$}", fit(name, col - 1), w = col as usize), name_style),
		];
		l.extend(field_spans(f, here, room, theme));
		lines.push(l);
		match &f.error {
			Some(e) => lines.push(vec![("  ".into(), text), (fit(e, width.saturating_sub(2)), crit)]),
			None if here => lines.push(vec![(" ".repeat(col as usize + 2), text), (fit(&f.takes(), room), dim)]),
			None => {}
		}
	}
	(lines, keep)
}

/// A field's value as it is drawn: a choice between arrows, a switch, a range's bar, or what is typed.
fn field_spans(f: &Field, here: bool, room: u16, theme: &Theme) -> Line {
	let text = Style::default().fg(theme.text);
	let focused = if here { text.add_modifier(Modifier::REVERSED) } else { text };
	match f.param.kind.as_str() {
		"choice" => {
			let name = f
				.value
				.as_str()
				.map(|v| f.param.choice(v).map(|c| c.name().to_owned()).unwrap_or_else(|| v.to_owned()))
				.unwrap_or_else(|| "—".into());
			let name = words::clean(&name);
			if here {
				vec![
					("‹ ".into(), text),
					(fit(&name, room.saturating_sub(4)), focused),
					(" ›".into(), text),
				]
			} else {
				vec![(fit(&name, room), text)]
			}
		}
		"bool" => {
			let on = f.value.as_bool().unwrap_or(false);
			vec![(if on { "[x] yes".into() } else { "[ ] no".into() }, focused)]
		}
		"range" => {
			let words = f
				.value
				.as_f64()
				.map(|n| words::number(n, f.param.unit.as_deref()))
				.unwrap_or_else(|| if f.text.is_empty() { "—".into() } else { f.text.clone() });
			let (min, max) = (f.param.min.unwrap_or(0.0), f.param.max.unwrap_or(100.0));
			let frac = f
				.value
				.as_f64()
				.filter(|_| max > min)
				.map(|v| ((v - min) / (max - min)).clamp(0.0, 1.0))
				.unwrap_or(0.0);
			let bar_w = room.saturating_sub(words.width() as u16 + 1).min(24) as usize;
			let full = (frac * bar_w as f64).round() as usize;
			let mut l = Vec::new();
			if bar_w >= 4 {
				l.push(("━".repeat(full), Style::default().fg(theme.accent)));
				l.push(("─".repeat(bar_w - full), Style::default().fg(theme.track)));
				l.push((" ".into(), text));
			}
			l.push((words, focused));
			l
		}
		_ => {
			let shown = words::clean(&f.text);
			let shown = if here {
				tail(&shown, room.saturating_sub(1))
			} else {
				fit(&shown, room)
			};
			let mut l = vec![(shown, text.add_modifier(Modifier::UNDERLINED))];
			if here {
				l.push(("▏".into(), Style::default().fg(theme.accent)));
			}
			l
		}
	}
}

/// What a command printed, open in a dialog of its own to read through.
pub struct Output {
	pub title: String,
	pub result: ActionResult,
	lines: Vec<String>,
	/// The first row shown, of the lines as wrapped at the last drawing.
	scroll: usize,
	/// The rows shown and the rows there are, at the last drawing: for paging.
	shown: usize,
	total: usize,
}

impl Output {
	pub fn new(title: String, result: ActionResult) -> Output {
		let lines = words::output_lines(result.output.as_deref().unwrap_or(""));
		Output {
			title: words::clean(&title),
			result,
			lines,
			scroll: 0,
			shown: 1,
			total: 0,
		}
	}

	/// A key: false when it closes.
	pub fn key(&mut self, code: crossterm::event::KeyCode) -> bool {
		use crossterm::event::KeyCode::*;
		let page = self.shown.saturating_sub(1).max(1);
		let last = self.total.saturating_sub(self.shown);
		match code {
			Esc | Enter | Char('q' | 'o') => return false,
			Up | Char('k') => self.scroll = self.scroll.saturating_sub(1),
			Down | Char('j') => self.scroll = (self.scroll + 1).min(last),
			PageUp => self.scroll = self.scroll.saturating_sub(page),
			PageDown | Char(' ') => self.scroll = (self.scroll + page).min(last),
			Home | Char('g') => self.scroll = 0,
			End | Char('G') => self.scroll = last,
			_ => {}
		}
		true
	}

	pub fn render(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
		let width = area.width.saturating_sub(2).min(OUTPUT_WIDEST).max(area.width.min(20));
		// As tall as what it printed (wrapped to the width), up to the screen less a row each side.
		let wrapped_rows = self
			.lines
			.iter()
			.map(|l| hard_wrap(l, width.saturating_sub(4)).len() as u16)
			.sum::<u16>()
			.max(1);
		let most = area.height.saturating_sub(2).max(area.height.min(6));
		let height = (wrapped_rows + 4).clamp(7.min(most), most);
		let rect = Rect::new(
			area.x + area.width.saturating_sub(width) / 2,
			area.y + area.height.saturating_sub(height) / 2,
			width,
			height,
		);
		let (head, good) = words::outcome(&self.result);
		let color = match good {
			Some(true) => theme.good,
			Some(false) => theme.crit,
			None => theme.warn,
		};
		let loud = good == Some(false);
		let inner = frame(buf, rect, theme, &self.title, None, loud);
		// How it ended, after the title in the border.
		let used = (self.title.width() as u16 + 3).min(rect.width.saturating_sub(4));
		put(
			buf,
			rect.x + 1 + used,
			rect.y,
			&format!("● {head} "),
			rect.width.saturating_sub(used + 3),
			Style::default().fg(color).add_modifier(Modifier::BOLD),
		);
		let rows = inner.height.saturating_sub(2) as usize;
		let wrapped: Vec<&str> = self.lines.iter().flat_map(|l| hard_wrap(l, inner.width)).collect();
		self.total = wrapped.len();
		self.shown = rows.max(1);
		self.scroll = self.scroll.min(self.total.saturating_sub(self.shown));
		if wrapped.is_empty() {
			put(buf, inner.x, inner.y, "(no output)", inner.width, Style::default().fg(theme.dim));
		}
		for (i, l) in wrapped.iter().skip(self.scroll).take(rows).enumerate() {
			put(buf, inner.x, inner.y + i as u16, l, inner.width, Style::default().fg(theme.text));
		}
		let dim = Style::default().fg(theme.dim);
		let at = if self.total > rows {
			format!("{}–{} of {} · ", self.scroll + 1, (self.scroll + rows).min(self.total), self.total)
		} else {
			String::new()
		};
		// As much as fits: where it is and the keys to move, while it scrolls; always how to close it.
		let scrolls = self.total > rows;
		let keys = [
			if scrolls {
				format!("{at}↑↓ PgUp PgDn · Esc closes")
			} else {
				"Esc closes".to_owned()
			},
			format!("{at}Esc closes"),
			"Esc closes".to_owned(),
		]
		.into_iter()
		.find(|k| k.width() as u16 <= inner.width)
		.unwrap_or_else(|| fit("Esc closes", inner.width));
		let x = inner.x + inner.width.saturating_sub(keys.width() as u16) / 2;
		put(buf, x, inner.bottom().saturating_sub(1), &keys, inner.width, dim);
	}
}

/// `line` cut into pieces of `width` cells, its spaces kept (a command's columns).
fn hard_wrap(line: &str, width: u16) -> Vec<&str> {
	let width = width.max(1) as usize;
	if line.width() <= width {
		return vec![line];
	}
	let mut out = Vec::new();
	let (mut start, mut w) = (0, 0);
	for (i, c) in line.char_indices() {
		let cw = c.width().unwrap_or(0);
		if w + cw > width {
			out.push(&line[start..i]);
			start = i;
			w = 0;
		}
		w += cw;
	}
	out.push(&line[start..]);
	out
}

/// The colour a widget says how an action ended in.
pub fn outcome_color(theme: &Theme, good: Option<bool>) -> Color {
	match good {
		Some(true) => theme.good,
		Some(false) => theme.crit,
		None => theme.warn,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn long_lines_cut_keeping_their_spaces() {
		assert_eq!(hard_wrap("abcdef", 4), vec!["abcd", "ef"]);
		assert_eq!(hard_wrap("  a  b", 3), vec!["  a", "  b"]);
		assert_eq!(hard_wrap("日本語", 4), vec!["日本", "語"]);
		assert_eq!(tail("abcdef", 3), "def");
	}
}
