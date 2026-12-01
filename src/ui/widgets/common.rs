//! What the widgets share: their cards, colours and levels, figures, captions, and writing text
//! into a buffer by its width on screen.
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::Cx;
use crate::arrange::Density;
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

/// Whether the dashboard is laid out compact (the Layout menu's density).
pub fn compact(cx: &Cx) -> bool {
	cx.density == Density::Compact
}

/// Whether a control (a button, a switch, a choice, a slider) is a row rather than a card: in a
/// group, and anywhere compact.
pub fn row_form(cx: &Cx) -> bool {
	cx.in_group || compact(cx)
}

/// What a card's frame takes at the layout's density, in rows and in columns: Normal and Roomy a
/// rounded box with a cell of air inside it at each side; Compact a title line over what the card
/// shows and a cell of air at each side, no box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
	/// Rows over what it holds: the box's top, or the title line.
	pub top: u16,
	/// Rows under it: the box's bottom; none compact.
	pub bottom: u16,
	/// Columns at each side to where the widget writes: the box's side and the air inside it.
	pub side: u16,
}

impl Frame {
	pub fn of(cx: &Cx) -> Frame {
		if compact(cx) {
			Frame {
				top: 1,
				bottom: 0,
				side: 1,
			}
		} else {
			Frame {
				top: 1,
				bottom: 1,
				side: 2,
			}
		}
	}

	/// The rows it takes.
	pub fn rows(self) -> u16 {
		self.top + self.bottom
	}

	/// The columns it takes, the air inside included.
	pub fn cols(self) -> u16 {
		self.side * 2
	}
}

/// A card for the widget: a rounded border (the focus colour while focused), its icon and label
/// in the top border, a mark at the right when it opens a dashboard. The inside, given back, is
/// where the widget draws. `title` replaces the label when given; `Some("")` draws a bare border,
/// neither title nor mark: a button or a switch says inside what it is and what it does (a button
/// that opens a page has its own `›`). Compact, a title line instead (`card_head`).
pub fn card(cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool, title: Option<&str>) -> Rect {
	card_head(cx, area, buf, focused, title, 0).0
}

/// A card, and compact the room left on its title line after the label, for what a reading puts
/// there (its figure, its meter); none in a box.
///
/// Compact, a card is a line: its icon and label, then a rule in the border's colour to the right
/// end but a cell of air, the open mark before it. The focus shows as the icon and label
/// reversed in the focus colour, the rule in it. The inside, given back, is the rows under it, as
/// wide as the card (the widget keeps the cell of air at each side as in a box). A label too long
/// for the line is cut to leave `keep` cells after it, for the reading: a reading's figure counts
/// more than the end of its name.
pub fn card_head(cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool, title: Option<&str>, keep: u16) -> (Rect, Rect) {
	if compact(cx) {
		return head_line(cx, area, buf, focused, title, keep);
	}
	(boxed(cx, area, buf, focused, title), Rect::new(area.x, area.y, 0, 0))
}

/// The least of its label a compact card keeps, its icon and its air included, whatever is kept
/// after it for the reading.
const LABEL_LEAST: u16 = 8;

/// Compact: after `used` cells written at the start of a title line's room `head`, a cell of air
/// (the rule cleared there), and the room left after it.
pub fn head_rest(buf: &mut Buffer, head: Rect, used: u16) -> Rect {
	if used == 0 || used >= head.width {
		return Rect::new(head.x + used.min(head.width), head.y, head.width.saturating_sub(used), 1);
	}
	let at = head.x + used;
	put(buf, at, head.y, " ", 1, Style::default());
	Rect::new(at + 1, head.y, head.width - used - 1, 1)
}

/// Compact: the room a card `width` wide leaves on its title line after its label (`title`, else
/// its own), as `card_head` gives it.
pub fn head_room(cx: &Cx, width: u16, title: Option<&str>) -> u16 {
	let label = title.or(cx.widget.label.as_deref()).unwrap_or("");
	let chip = if label.is_empty() { 3 } else { 4 + label.width() as u16 };
	let mark = if cx.opens().is_some() { 2 } else { 0 };
	width.saturating_sub(1 + mark + chip)
}

/// Compact: whether a reading's figure (and `extra` cells with it: a status's dot) has a row of
/// its own under the title line of a card `width` wide: where the whole label and it don't both
/// fit on that line, as on a narrow tile. A name cut to a letter says nothing, nor a figure cut.
pub fn figure_under(cx: &Cx, width: u16, extra: u16) -> bool {
	compact(cx) && head_room(cx, width, None) < figure(cx).width() as u16 + extra
}

/// Compact: where a reading goes and the rows left under it: the title line's room `head`, or
/// `under`, the first row of `inner` between its cells of air.
pub fn reading_line(inner: Rect, head: Rect, under: bool) -> (Rect, Rect) {
	if !under {
		return (head, inner);
	}
	if inner.height == 0 {
		return (Rect::new(inner.x, inner.y, 0, 0), inner);
	}
	(
		Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(2), 1),
		Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1),
	)
}

/// The cell of a card's icon (where a widget may put another).
pub fn icon_at(cx: &Cx, area: Rect) -> (u16, u16) {
	(area.x + if compact(cx) { 1 } else { 2 }, area.y)
}

/// Words in the card's frame at its right, as a box has them in its bottom border (a table's rows
/// shown, a log's newer lines, a widget's keys) and a compact card at the right of its title line,
/// over its rule; at most `max` cells. Where they went, empty when they didn't.
pub fn frame_note(cx: &Cx, area: Rect, buf: &mut Buffer, text: &str, max: u16, style: Style) -> Rect {
	if area.width < 4 || area.height == 0 {
		return Rect::new(area.x, area.y, 0, 0);
	}
	let (right, y) = if compact(cx) {
		let mark = if cx.opens().is_some() { 2 } else { 0 };
		(area.right().saturating_sub(1 + mark), area.y)
	} else {
		(area.right().saturating_sub(2), area.bottom().saturating_sub(1))
	};
	let w = put_right(buf, right, y, text, max, style);
	Rect::new(right.saturating_sub(w), y, w, 1)
}

/// A compact card's title line; the inside under it and the room after the label.
fn head_line(cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool, title: Option<&str>, keep: u16) -> (Rect, Rect) {
	if area.width < 2 || area.height == 0 {
		return (Rect::new(area.x, area.y, 0, 0), Rect::new(area.x, area.y, 0, 0));
	}
	let border = cx.theme.border_style(focused);
	let (l, r, y) = (area.left(), area.right() - 1, area.top());
	for x in l..r {
		buf[(x, y)].set_symbol("─").set_style(border);
	}
	buf[(l, y)].set_symbol(" ").set_style(Style::default());
	buf[(r, y)].set_symbol(" ").set_style(Style::default());
	let label = title.or(cx.widget.label.as_deref()).unwrap_or("");
	let mark = cx.opens().is_some() && title != Some("") && area.width >= 6;
	let end = r.saturating_sub(if mark { 2 } else { 0 });
	let mut after = l + 1;
	if title != Some("") && end > l {
		let head = if label.is_empty() {
			format!(" {} ", icon(cx.widget.icon.as_deref()))
		} else {
			format!(" {} {label} ", icon(cx.widget.icon.as_deref()))
		};
		let style = if focused {
			cx.theme.focus_style()
		} else {
			Style::default().fg(cx.theme.text).add_modifier(Modifier::BOLD)
		};
		// Cut, it ends with an ellipsis and then a cell of air: one more than kept.
		let whole = head.width() as u16 + keep <= end - l;
		let room = if whole {
			end - l
		} else {
			(end - l).saturating_sub(keep + 1).max(LABEL_LEAST.min(end - l))
		};
		let used = put(buf, l, y, &head, room, style);
		// The icon in the widget's accent, unless reversed for the focus.
		if used >= 2 && !focused {
			buf[(l + 1, y)].set_style(Style::default().fg(accent(cx)));
		}
		// Cut, it ends with its ellipsis: a cell of air after it.
		let cut = head.width() as u16 > used;
		if cut && l + used < end {
			put(buf, l + used, y, " ", 1, Style::default());
		}
		after = (l + used + u16::from(cut)).min(end);
	}
	if mark {
		put(buf, r - 2, y, " ›", 2, border);
	}
	let inner = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
	(inner, Rect::new(after, y, end.saturating_sub(after), 1))
}

/// A card's rounded box, its title in the top border; the inside.
fn boxed(cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool, title: Option<&str>) -> Rect {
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
