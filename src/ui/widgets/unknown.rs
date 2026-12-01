//! A widget of a type this client doesn't draw: an honest notice. The service describes only the
//! types the client lists, so this is a service newer than this client.
use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::common::{Frame, card, put, wrap};
use super::{Cx, View};
use crate::proto::Widget;

pub struct Unknown {
	says: String,
}

impl Unknown {
	pub fn new(w: &Widget) -> Unknown {
		Unknown {
			says: format!("This client can't show a “{}” yet. Update elamon-tui to see it.", w.kind),
		}
	}
}

impl View for Unknown {
	fn height(&self, cx: &Cx, width: u16) -> u16 {
		let f = Frame::of(cx);
		f.rows() + wrap(&self.says, width.saturating_sub(f.cols()), 4).len() as u16
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let inner = card(cx, area, buf, focused, Some(cx.widget.label.as_deref().unwrap_or("Notice")));
		for (i, line) in wrap(&self.says, inner.width.saturating_sub(2), inner.height as usize)
			.iter()
			.enumerate()
		{
			put(
				buf,
				inner.x + 1,
				inner.y + i as u16,
				line,
				inner.width.saturating_sub(2),
				Style::default().fg(cx.theme.warn),
			);
		}
	}

	fn focusable(&self, _cx: &Cx) -> bool {
		false
	}
}
