//! A one-line text field, for a table's search and a log's: typed into while `typing`, the caret a
//! reversed cell (the terminal's own cursor stays hidden), scrolled sideways to keep the caret in.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::theme::Theme;
use crate::ui::widgets::common::put;

/// What a key did to the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
	/// The text changed.
	Changed,
	/// Only the caret moved.
	Moved,
	/// Enter: typing ends, the text stays.
	Done,
	/// Esc: typing ends.
	Cancelled,
	/// Not a key for the field (↑, ↓, Tab…).
	Ignored,
}

#[derive(Debug, Clone, Default)]
pub struct Field {
	text: String,
	/// The caret, in chars from the start.
	at: usize,
	/// Keys go to it.
	pub typing: bool,
	/// Chars at most.
	max: usize,
}

impl Field {
	pub fn new(max: usize) -> Field {
		Field { max, ..Field::default() }
	}

	pub fn text(&self) -> &str {
		&self.text
	}

	pub fn is_empty(&self) -> bool {
		self.text.is_empty()
	}

	/// Puts `text` in it (cut to its most), the caret at the end.
	pub fn set(&mut self, text: &str) {
		self.text = text.chars().take(self.max).collect();
		self.at = self.text.chars().count();
	}

	/// Starts typing, the caret at the end.
	pub fn start(&mut self) {
		self.typing = true;
		self.at = self.text.chars().count();
	}

	fn byte(&self, at: usize) -> usize {
		self.text.char_indices().nth(at).map_or(self.text.len(), |(i, _)| i)
	}

	/// Pasted text, while typing: its characters at the caret, but line breaks and other controls;
	/// whether the text changed.
	pub fn paste(&mut self, text: &str) -> bool {
		let mut changed = false;
		for c in text.chars().filter(|c| !c.is_control()) {
			changed |= self.key(KeyEvent::from(KeyCode::Char(c))) == Edit::Changed;
		}
		changed
	}

	/// A key while typing.
	pub fn key(&mut self, key: KeyEvent) -> Edit {
		let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
		let alt = key.modifiers.contains(KeyModifiers::ALT);
		let len = self.text.chars().count();
		match key.code {
			KeyCode::Enter => {
				self.typing = false;
				Edit::Done
			}
			KeyCode::Esc => {
				self.typing = false;
				Edit::Cancelled
			}
			KeyCode::Char('u') if ctrl => {
				let cut = self.byte(self.at);
				self.text.drain(..cut);
				self.at = 0;
				Edit::Changed
			}
			KeyCode::Char('w') if ctrl => {
				let chars: Vec<char> = self.text.chars().collect();
				let mut from = self.at;
				while from > 0 && chars[from - 1] == ' ' {
					from -= 1;
				}
				while from > 0 && chars[from - 1] != ' ' {
					from -= 1;
				}
				let (a, b) = (self.byte(from), self.byte(self.at));
				self.text.drain(a..b);
				self.at = from;
				Edit::Changed
			}
			KeyCode::Char('a') if ctrl => {
				self.at = 0;
				Edit::Moved
			}
			KeyCode::Char('e') if ctrl => {
				self.at = len;
				Edit::Moved
			}
			KeyCode::Char(c) if !ctrl && !alt => {
				if len >= self.max || c.is_control() {
					return Edit::Moved;
				}
				let b = self.byte(self.at);
				self.text.insert(b, c);
				self.at += 1;
				Edit::Changed
			}
			KeyCode::Backspace if self.at > 0 => {
				let b = self.byte(self.at - 1);
				self.text.remove(b);
				self.at -= 1;
				Edit::Changed
			}
			KeyCode::Backspace => Edit::Moved,
			KeyCode::Delete if self.at < len => {
				let b = self.byte(self.at);
				self.text.remove(b);
				Edit::Changed
			}
			KeyCode::Delete => Edit::Moved,
			KeyCode::Left => {
				self.at = self.at.saturating_sub(1);
				Edit::Moved
			}
			KeyCode::Right => {
				self.at = (self.at + 1).min(len);
				Edit::Moved
			}
			KeyCode::Home => {
				self.at = 0;
				Edit::Moved
			}
			KeyCode::End => {
				self.at = len;
				Edit::Moved
			}
			_ => Edit::Ignored,
		}
	}

	/// Draws "⌕ text" at (`x`, `y`), `w` cells at most: `placeholder` dim while empty, the caret
	/// while typing. The cells it took.
	pub fn draw(&self, buf: &mut Buffer, x: u16, y: u16, w: u16, placeholder: &str, theme: &Theme) -> u16 {
		if w < 3 {
			return 0;
		}
		let mark = if self.typing {
			Style::default().fg(theme.focus).add_modifier(Modifier::BOLD)
		} else {
			theme.dim_style()
		};
		put(buf, x, y, "⌕", 1, mark);
		let (x, w) = (x + 2, w - 2);
		if self.text.is_empty() && !self.typing {
			return 2 + put(buf, x, y, placeholder, w, theme.dim_style());
		}
		// The caret's cell is the one after the text when at its end.
		let chars: Vec<char> = self.text.chars().collect();
		let width_to = |i: usize| chars[..i].iter().map(|c| c.width().unwrap_or(0)).sum::<usize>();
		let caret = width_to(self.at);
		let room = w as usize - usize::from(self.typing);
		// The first char shown: enough cut off the front to keep the caret in.
		let mut first = 0;
		while caret - width_to(first) > room && first < self.at {
			first += 1;
		}
		let mut at = x;
		let text = Style::default().fg(theme.text);
		for (i, c) in chars.iter().enumerate().skip(first) {
			let cw = c.width().unwrap_or(0) as u16;
			if at + cw > x + w {
				break;
			}
			let style = if self.typing && i == self.at {
				text.add_modifier(Modifier::REVERSED)
			} else {
				text
			};
			put(buf, at, y, &c.to_string(), cw.max(1), style);
			at += cw;
		}
		if self.typing && self.at == chars.len() && at < x + w {
			put(buf, at, y, " ", 1, text.add_modifier(Modifier::REVERSED));
			at += 1;
		}
		if self.text.is_empty() && self.typing {
			put(buf, at + 1, y, placeholder, (x + w).saturating_sub(at + 1), theme.dim_style());
			return w + 2;
		}
		2 + (at - x).max(self.text.width().min(w as usize) as u16)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn k(code: KeyCode) -> KeyEvent {
		KeyEvent::new(code, KeyModifiers::NONE)
	}

	#[test]
	fn typing_edits_at_the_caret_and_keeps_to_its_most() {
		let mut f = Field::new(5);
		f.start();
		for c in "fire".chars() {
			assert_eq!(f.key(k(KeyCode::Char(c))), Edit::Changed);
		}
		f.key(k(KeyCode::Left));
		f.key(k(KeyCode::Left));
		f.key(k(KeyCode::Char('x')));
		assert_eq!(f.text(), "fixre");
		assert_eq!(f.key(k(KeyCode::Char('y'))), Edit::Moved, "full");
		f.key(k(KeyCode::Backspace));
		assert_eq!(f.text(), "fire");
		f.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
		assert_eq!(f.text(), "re");
		f.key(k(KeyCode::End));
		f.key(k(KeyCode::Char(' ')));
		f.key(k(KeyCode::Char('é')));
		f.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
		assert_eq!(f.text(), "re ");
		assert_eq!(f.key(k(KeyCode::Up)), Edit::Ignored);
		assert_eq!(f.key(k(KeyCode::Enter)), Edit::Done);
		assert!(!f.typing);
	}

	#[test]
	fn drawn_with_its_caret_and_scrolled_to_it() {
		let theme = Theme::new(crate::theme::Depth::None, false);
		let mut buf = Buffer::empty(ratatui::layout::Rect::new(0, 0, 8, 1));
		let mut f = Field::new(100);
		f.draw(&mut buf, 0, 0, 8, "Search", &theme);
		assert_eq!(row(&buf), "⌕ Search");
		f.set("firefox-bin");
		f.start();
		let mut buf = Buffer::empty(ratatui::layout::Rect::new(0, 0, 8, 1));
		f.draw(&mut buf, 0, 0, 8, "Search", &theme);
		assert_eq!(row(&buf), "⌕ x-bin ");
		assert!(buf[(7, 0)].modifier.contains(Modifier::REVERSED));
	}

	fn row(buf: &Buffer) -> String {
		(0..buf.area.width).map(|x| buf[(x, 0)].symbol().to_string()).collect()
	}
}
