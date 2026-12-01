//! A field of braille dots, 2 wide and 4 tall a cell: about square dots on a terminal's cells.
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

/// The bit of each dot of a braille cell (U+2800 + bits), by column then row.
const BIT: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

/// Dots over `w` by `h` cells: `w * 2` by `h * 4` of them.
pub(super) struct Dots {
	pub w: usize,
	pub h: usize,
	cells: Vec<u8>,
}

impl Dots {
	pub fn new(w: u16, h: u16) -> Dots {
		let (w, h) = (usize::from(w), usize::from(h));
		Dots {
			w,
			h,
			cells: vec![0; w * h],
		}
	}

	/// Width in dots.
	pub fn width(&self) -> usize {
		self.w * 2
	}

	/// Height in dots.
	pub fn height(&self) -> usize {
		self.h * 4
	}

	/// Sets the dot at `(x, y)`; one outside the field is left out.
	pub fn set(&mut self, x: i64, y: i64) {
		if x < 0 || y < 0 {
			return;
		}
		let (x, y) = (x as usize, y as usize);
		if x >= self.width() || y >= self.height() {
			return;
		}
		self.cells[y / 4 * self.w + x / 2] |= BIT[x % 2][y % 4];
	}

	pub fn get(&self, x: usize, y: usize) -> bool {
		x < self.width() && y < self.height() && self.cells[y / 4 * self.w + x / 2] & BIT[x % 2][y % 4] != 0
	}

	/// The dots of cell `(cx, cy)`.
	pub fn cell(&self, cx: usize, cy: usize) -> u8 {
		self.cells[cy * self.w + cx]
	}

	pub fn cell_mut(&mut self, cx: usize, cy: usize) -> &mut u8 {
		&mut self.cells[cy * self.w + cx]
	}

	/// A line between two dots (Bresenham), both ends drawn.
	pub fn line(&mut self, (x0, y0): (i64, i64), (x1, y1): (i64, i64)) {
		let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
		let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
		let (mut x, mut y, mut err) = (x0, y0, dx + dy);
		loop {
			self.set(x, y);
			if x == x1 && y == y1 {
				break;
			}
			let e2 = 2 * err;
			if e2 >= dy {
				err += dy;
				x += sx;
			}
			if e2 <= dx {
				err += dx;
				y += sy;
			}
		}
	}

	/// A line between two points in dot coordinates, the part left of the field or right of it
	/// cut off first (so a point far out costs nothing); `y` is taken as already inside.
	pub fn segment(&mut self, (x0, y0): (f64, f64), (x1, y1): (f64, f64)) {
		let (mut a, mut b) = if x0 <= x1 { ((x0, y0), (x1, y1)) } else { ((x1, y1), (x0, y0)) };
		let (lo, hi) = (-0.5, self.width() as f64 - 0.5);
		if !(b.0 >= lo && a.0 <= hi) {
			return;
		}
		let along = |p: (f64, f64), q: (f64, f64), x: f64| (x, p.1 + (q.1 - p.1) * (x - p.0) / (q.0 - p.0));
		if a.0 < lo {
			a = along(a, b, lo);
		}
		if b.0 > hi {
			b = along(a, b, hi);
		}
		let r = |v: f64| v.round() as i64;
		self.line((r(a.0), r(a.1)), (r(b.0), r(b.1)));
	}

	/// Writes every cell with dots, in the colour `color(cx, cy)` gives it (none: left out).
	pub fn draw_by(&self, area: Rect, buf: &mut Buffer, color: impl Fn(usize, usize) -> Option<Color>) {
		for cy in 0..self.h.min(usize::from(area.height)) {
			for cx in 0..self.w.min(usize::from(area.width)) {
				let bits = self.cell(cx, cy);
				if bits == 0 {
					continue;
				}
				if let Some(c) = color(cx, cy) {
					super::put(buf, area.x + cx as u16, area.y + cy as u16, glyph(bits), Some(c), None);
				}
			}
		}
	}
}

/// The braille character of a cell's dots.
pub(super) fn glyph(bits: u8) -> char {
	char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ')
}

/// The bit of one dot of a cell: column 0–1, row 0–3.
pub(super) fn bit(col: usize, row: usize) -> u8 {
	BIT[col % 2][row % 4]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dots_and_lines() {
		let mut d = Dots::new(2, 1);
		d.line((0, 0), (3, 3));
		assert_eq!(glyph(d.cell(0, 0)), '⠑');
		assert_eq!(glyph(d.cell(1, 0)), '⢄');
		let mut d = Dots::new(3, 1);
		// From far left: flat by the time it reaches the field.
		d.segment((-1e12, 0.0), (5.0, 3.0));
		assert!(d.get(0, 3) && d.get(5, 3) && !d.get(0, 0));
		d.set(-1, 0);
		d.set(6, 0);
		d.set(0, 4);
		let mut far = Dots::new(3, 1);
		far.segment((1e15, 0.0), (2e15, 3.0));
		assert_eq!((0..3).map(|c| far.cell(c, 0)).sum::<u8>(), 0);
	}
}
