//! What the widgets share: their cards, colours and levels, figures, captions, and writing text
//! into a buffer by its width on screen.
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::Cx;
use crate::format;
use crate::proto::State;
use crate::theme::Level;

/// Shown for a value that is missing.
pub const DASH: &str = "—";
/// Shown while a widget has no state yet.
pub const LOADING: &str = "…";

/// Writes `text` at (`x`, `y`), at most `max` cells wide (cut with `…` when longer); the cells it
/// took. Nothing outside `buf`'s area is touched.
pub fn put(buf: &mut Buffer, x: u16, y: u16, text: &str, max: u16, style: Style) -> u16 {
	let area = buf.area;
	if max == 0 || y < area.y || y >= area.bottom() || x >= area.right() {
		return 0;
	}
	let max = max.min(area.right() - x);
	let text = fit(text, max);
	let (end, _) = buf.set_stringn(x, y, &text, max as usize, style);
	end.saturating_sub(x)
}

/// `text` cut to `max` cells, with `…` at the end when it was longer.
pub fn fit(text: &str, max: u16) -> String {
	let max = max as usize;
	if text.width() <= max {
		return text.to_owned();
	}
	if max == 0 {
		return String::new();
	}
	let mut out = String::new();
	let mut w = 0;
	for c in text.chars() {
		let cw = c.width().unwrap_or(0);
		if w + cw > max - 1 {
			break;
		}
		out.push(c);
		w += cw;
	}
	out.push('…');
	out
}

/// Writes `text` right-aligned so that it ends at `right` (exclusive), at most `max` cells.
pub fn put_right(buf: &mut Buffer, right: u16, y: u16, text: &str, max: u16, style: Style) -> u16 {
	let text = fit(text, max);
	let w = text.width() as u16;
	put(buf, right.saturating_sub(w), y, &text, w, style)
}

/// Writes `text` centred in `area`'s row `y`.
pub fn put_center(buf: &mut Buffer, area: Rect, y: u16, text: &str, style: Style) {
	let text = fit(text, area.width);
	let w = text.width() as u16;
	put(buf, area.x + (area.width.saturating_sub(w)) / 2, y, &text, w, style);
}

/// Words wrapped to `width` cells, at most `rows` lines (the last cut with `…`).
pub fn wrap(text: &str, width: u16, rows: usize) -> Vec<String> {
	let width = width.max(1) as usize;
	let mut lines: Vec<String> = Vec::new();
	for para in text.split('\n') {
		let mut cur = String::new();
		for word in para.split(' ') {
			let candidate = if cur.is_empty() { word.to_owned() } else { format!("{cur} {word}") };
			if candidate.width() <= width {
				cur = candidate;
				continue;
			}
			if !cur.is_empty() {
				lines.push(std::mem::take(&mut cur));
			}
			// A word longer than the line is cut where it must be.
			let mut rest = word.to_owned();
			while rest.width() > width {
				let mut head = String::new();
				let mut w = 0;
				let mut taken = 0;
				for c in rest.chars() {
					let cw = c.width().unwrap_or(0);
					if w + cw > width {
						break;
					}
					head.push(c);
					w += cw;
					taken += c.len_utf8();
				}
				if taken == 0 {
					break;
				}
				lines.push(head);
				rest = rest[taken..].to_owned();
			}
			cur = rest;
		}
		lines.push(cur);
	}
	if lines.len() > rows {
		lines.truncate(rows);
		if let Some(last) = lines.last_mut() {
			*last = fit(&format!("{last} …"), width as u16);
		}
	}
	lines
}

/// Fills `area` with spaces in `style`.
pub fn fill(buf: &mut Buffer, area: Rect, style: Style) {
	let area = area.intersection(buf.area);
	for y in area.top()..area.bottom() {
		for x in area.left()..area.right() {
			buf[(x, y)].set_symbol(" ").set_style(style);
		}
	}
}

/// A widget's accent: its `color`, or the theme's.
pub fn accent(cx: &Cx) -> Color {
	cx.theme.named(cx.widget.color.as_deref())
}

/// The colour of a level with its blend; `base` for a normal one.
pub fn level_color(cx: &Cx, level: Option<&str>, blend: f64, base: Color) -> Color {
	cx.theme.level(Level::parse(level), blend, base)
}

/// The colour of the widget's own state: its level, blended, over `base`.
pub fn state_color(cx: &Cx, base: Color) -> Color {
	match cx.st() {
		Some(s) => level_color(cx, s.level(), s.blend(), base),
		None => base,
	}
}

/// The figure of a state: the word the service gave, the value by the widget's format and unit,
/// a dash for a missing one; "…" while there is no state yet.
pub fn figure(cx: &Cx) -> String {
	match cx.st() {
		None => LOADING.into(),
		Some(s) => figure_of(cx, s, cx.widget.format(), cx.widget.unit()),
	}
}

/// The figure of any state (a list's item), by `format` and `unit`.
pub fn figure_of(cx: &Cx, s: State, fmt: Option<&str>, unit: Option<&str>) -> String {
	if let Some(t) = s.text() {
		return t.to_owned();
	}
	format::value(s.v(), fmt, unit, cx.opts).unwrap_or_else(|| DASH.into())
}

/// The line under a widget: its own caption, or the state's where it holds values.
pub fn caption(cx: &Cx) -> Option<String> {
	if let Some(c) = cx.widget.caption() {
		return Some(c.to_owned());
	}
	cx.st().and_then(|s| s.caption()).map(str::to_owned)
}

/// How full a gauge or meter is: its value between its `min` and its `max` (the state's, where it
/// changes; 100 for a percentage without one).
pub fn fraction(cx: &Cx) -> f64 {
	let Some(s) = cx.st() else { return 0.0 };
	let Some(v) = s.num() else { return 0.0 };
	let w = cx.widget;
	let min = w.num("min").unwrap_or(0.0);
	let max = s.max().or(w.num("max")).or((w.format() == Some("percent")).then_some(100.0));
	match max {
		Some(max) if max > min => ((v - min) / (max - min)).clamp(0.0, 1.0),
		_ => 0.0,
	}
}

/// The icon of a name (config.md "Icons") as one cell; an unknown one as `overview`'s.
pub fn icon(name: Option<&str>) -> &'static str {
	match name.unwrap_or("") {
		"battery" => "▮",
		"bolt" => "ϟ",
		"chip" | "processes" => "▣",
		"clock" => "◷",
		"control" => "⚙",
		"eye" => "◉",
		"fan" => "✣",
		"gauge" => "◔",
		"globe" | "network" => "◍",
		"gpu" => "▦",
		"help" => "?",
		"laptop" | "monitor" => "▭",
		"leaf" => "❦",
		"lock" => "⚿",
		"memory" => "▤",
		"moon" => "☾",
		"music" => "♫",
		"next" => "⏭",
		"pause" => "⏸",
		"play" => "▶",
		"power" => "⏻",
		"previous" => "⏮",
		"restart" => "↻",
		"rocket" => "➚",
		"storage" => "▥",
		"terminal" => "❯",
		"thermometer" => "℃",
		"volume" => "♪",
		_ => "◇",
	}
}

/// A card for the widget: a rounded border (the focus colour while focused), its icon and label
/// in the top border, a mark at the right when it opens a dashboard. The inside, given back, is
/// where the widget draws. `title` replaces the label when given; `Some("")` draws a bare border,
/// neither title nor mark: a button or a switch says inside what it is and what it does (a button
/// that opens a page has its own `›`).
pub fn card(cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool, title: Option<&str>) -> Rect {
	if area.width < 2 || area.height < 2 {
		return Rect::new(area.x, area.y, 0, 0);
	}
	let border = cx.theme.border_style(focused);
	let (l, r, t, b) = (area.left(), area.right() - 1, area.top(), area.bottom() - 1);
	for x in l..=r {
		let top = if x == l {
			"╭"
		} else if x == r {
			"╮"
		} else {
			"─"
		};
		let bottom = if x == l {
			"╰"
		} else if x == r {
			"╯"
		} else {
			"─"
		};
		buf[(x, t)].set_symbol(top).set_style(border);
		buf[(x, b)].set_symbol(bottom).set_style(border);
	}
	for y in t + 1..b {
		buf[(l, y)].set_symbol("│").set_style(border);
		buf[(r, y)].set_symbol("│").set_style(border);
	}
	let label = title.or(cx.widget.label.as_deref()).unwrap_or("");
	let mark = cx.opens().map(|_| " ›").unwrap_or("");
	let room = area.width.saturating_sub(4);
	if title != Some("") && room > 0 {
		let accent = accent(cx);
		let head = if label.is_empty() {
			format!(" {} ", icon(cx.widget.icon.as_deref()))
		} else {
			format!(" {} {label} ", icon(cx.widget.icon.as_deref()))
		};
		let mark_w = if mark.is_empty() { 0 } else { 3 };
		let used = put(
			buf,
			l + 1,
			t,
			&head,
			room.saturating_sub(mark_w),
			Style::default().fg(cx.theme.text).add_modifier(Modifier::BOLD),
		);
		// The icon in the widget's accent.
		if used >= 2 {
			buf[(l + 2, t)].set_style(Style::default().fg(accent));
		}
		if !mark.is_empty() {
			put(buf, r.saturating_sub(3), t, &format!("{mark} "), 3, border);
		}
	}
	Rect::new(area.x + 1, area.y + 1, area.width - 2, area.height - 2)
}

/// A small one-row bar: `frac` of `width` filled, the rest a dim track.
pub fn bar(buf: &mut Buffer, x: u16, y: u16, width: u16, frac: f64, color: Color, track: Color) {
	crate::draw::meter(Rect::new(x, y, width, 1).intersection(buf.area), buf, frac, color, track);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn text_cut_and_wrapped_by_its_width() {
		assert_eq!(fit("hello", 5), "hello");
		assert_eq!(fit("hello world", 6), "hello…");
		assert_eq!(fit("日本語", 4), "日…");
		assert_eq!(wrap("a bb ccc dddd", 6, 9), vec!["a bb", "ccc", "dddd"]);
		assert_eq!(wrap("abcdefgh", 3, 9), vec!["abc", "def", "gh"]);
		assert_eq!(wrap("one two three four", 7, 2), vec!["one two", "three …"]);
	}

	#[test]
	fn put_stays_inside_the_buffer() {
		let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
		assert_eq!(put(&mut buf, 2, 0, "abcdef", 10, Style::default()), 3);
		assert_eq!(put(&mut buf, 0, 3, "x", 10, Style::default()), 0);
		assert_eq!(buf[(4, 0)].symbol(), "…");
	}
}
