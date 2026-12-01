//! A gauge's ring: a 270° braille arc open at the bottom, like a dial, filled clockwise from the
//! bottom left (the page's and the app's ring), its ends round. Braille dots are about square on
//! a terminal's cells (2x4 dots in a cell of about 1:2), so a circle of dots reads round.
use super::{
	blocks::meter,
	braille::{Dots, glyph},
	clip, put, unit,
};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Under this, a ring has no room to read round, nor for text inside: a meter instead.
const MIN_W: u16 = 6;
const MIN_H: u16 = 3;
/// The arc: from the bottom left, clockwise over the top, to the bottom right.
const START: f64 = 0.75 * PI;
const SWEEP: f64 = 1.5 * PI;
/// The ring's width, as a share of its radius (the page's: a stroke of 9 on a radius of 42), in dots.
const THICKNESS: f64 = 0.2;
const MIN_THICKNESS: f64 = 2.0;
const MAX_THICKNESS: f64 = 5.0;
/// The room for text keeps to the rows about as wide as the widest (in quarters).
const TEXT_ROWS_QUARTERS: u32 = 3;

/// Where the ring lies, in dots of `area`: its centre, outer radius and width.
struct Geo {
	cx: f64,
	cy: f64,
	r: f64,
	t: f64,
}

impl Geo {
	fn of(area: Rect) -> Option<Geo> {
		if area.width < MIN_W || area.height < MIN_H {
			return None;
		}
		let (w, h) = (f64::from(area.width) * 2.0, f64::from(area.height) * 4.0);
		let t = |r: f64| (r * THICKNESS).round().clamp(MIN_THICKNESS, MAX_THICKNESS);
		// The arc is as tall as its radius and the drop to its ends' outer corners
		// (r·sin 45°), their round caps reaching a little further.
		let r = (w / 2.0).min(h / (1.0 + FRAC_1_SQRT_2));
		let r = r.min((h - t(r) / 2.0 * (1.0 - FRAC_1_SQRT_2)) / (1.0 + FRAC_1_SQRT_2));
		let tall = r * (1.0 + FRAC_1_SQRT_2) + t(r) / 2.0 * (1.0 - FRAC_1_SQRT_2);
		Some(Geo {
			cx: w / 2.0,
			cy: ((h - tall) / 2.0 + r).floor(),
			r,
			t: t(r),
		})
	}

	/// Where a dot lies along the arc, 0 at its start to `SWEEP` at its end; `None` off it.
	fn along(&self, x: f64, y: f64) -> Option<f64> {
		let (dx, dy) = (x - self.cx, y - self.cy);
		let d = dx.hypot(dy);
		// Clockwise on screen (y grows down) from the start.
		let a = (dy.atan2(dx) - START).rem_euclid(2.0 * PI);
		if a <= SWEEP {
			return (d <= self.r && d >= self.r - self.t).then_some(a);
		}
		// In the opening: the round caps of the two ends.
		let mid = self.r - self.t / 2.0;
		let cap = |angle: f64| (x - self.cx - mid * angle.cos()).hypot(y - self.cy - mid * angle.sin()) <= self.t / 2.0;
		if cap(START) {
			Some(0.0)
		} else if cap(START + SWEEP) {
			Some(SWEEP)
		} else {
			None
		}
	}
}

/// A ring (an arc gauge in braille) filled to `frac`, for `gauge`; the caller writes the text inside.
///
/// The fill is `color`, the rest of the arc `track`, to the nearest cell where they meet (a fill
/// above nothing shows at least one). Where `track` is `color` (no colours), the track is every
/// other dot. Thickness grows with the size, 2 to 5 dots. In an area under 6x3 cells, a meter
/// along its bottom row:
/// `ring_inner` says where the text goes either way.
pub fn ring(area: Rect, buf: &mut Buffer, frac: f64, color: Color, track: Color) {
	let area = clip(area, buf);
	if area.is_empty() {
		return;
	}
	let frac = unit(frac);
	let Some(g) = Geo::of(area) else {
		let row = Rect {
			y: area.bottom() - 1,
			height: 1,
			..area
		};
		meter(row, buf, frac, color, track);
		return;
	};
	let mut fill = Dots::new(area.width, area.height);
	let mut rest = Dots::new(area.width, area.height);
	let plain = color == track;
	for y in 0..fill.height() {
		for x in 0..fill.width() {
			let Some(along) = g.along(x as f64 + 0.5, y as f64 + 0.5) else {
				continue;
			};
			if frac > 0.0 && along <= frac * SWEEP {
				fill.set(x as i64, y as i64);
			} else if !plain || (x + y) % 2 == 0 {
				rest.set(x as i64, y as i64);
			}
		}
	}
	// A cell holds one colour: where the fill ends, the cell's dots all take the fill's colour if
	// a third of them are the fill's, else the track's; so the ring has no hole where they meet.
	let mut shown = false;
	let mut most: Option<(u32, u16, u16)> = None;
	for cy in 0..fill.h {
		for cx in 0..fill.w {
			let (f, r) = (fill.cell(cx, cy), rest.cell(cx, cy));
			if f | r == 0 {
				continue;
			}
			let (nf, nr) = (f.count_ones(), r.count_ones());
			let is_fill = nf > 0 && nf * 2 >= nr;
			shown |= is_fill;
			let (x, y) = (area.x + cx as u16, area.y + cy as u16);
			if nf > 0 && most.is_none_or(|m| nf > m.0) {
				most = Some((nf, x, y));
			}
			put(buf, x, y, glyph(f | r), Some(if is_fill { color } else { track }), None);
		}
	}
	// Anything above nothing shows.
	if let (false, Some((_, x, y))) = (shown, most)
		&& let Some(c) = buf.cell_mut((x, y))
	{
		c.set_fg(color);
	}
}

/// The room inside a ring drawn over `area` for its text: the cells of the hole that hold none
/// of its dots, in the rows about as wide as the widest, centred, as wide as the narrowest of
/// those; with a meter instead of a ring, the rows above it. Empty when there is none.
pub fn ring_inner(area: Rect) -> Rect {
	let Some(g) = Geo::of(area) else {
		return Rect {
			height: area.height.saturating_sub(1),
			..area
		};
	};
	let inner = g.r - g.t;
	// Each row's run of cells clear of the ring: those whose dot farthest from the centre (a
	// corner) is inside the ring's inner edge.
	let mut rows: Vec<(u16, u16, u16)> = Vec::new();
	for row in 0..area.height {
		let top = f64::from(row) * 4.0 + 0.5;
		let dy = (top - g.cy).abs().max((top + 3.0 - g.cy).abs());
		if dy >= inner {
			continue;
		}
		let half = (inner * inner - dy * dy).sqrt();
		// A cell's dot columns are at 2x + 0.5 and 2x + 1.5.
		let left = (((g.cx - half - 0.5) / 2.0).floor() + 1.0).max(0.0);
		let right = ((g.cx + half - 1.5) / 2.0).ceil().min(f64::from(area.width));
		if right > left {
			rows.push((row, left as u16, right as u16));
		}
	}
	let Some(widest) = rows.iter().map(|r| r.2 - r.1).max() else {
		return Rect {
			x: area.x,
			y: area.y,
			width: 0,
			height: 0,
		};
	};
	let wide: Vec<&(u16, u16, u16)> = rows
		.iter()
		.filter(|r| u32::from(r.2 - r.1) * 4 >= u32::from(widest) * TEXT_ROWS_QUARTERS)
		.collect();
	let (first, last) = (wide[0].0, wide[wide.len() - 1].0);
	let left = wide.iter().map(|r| r.1).max().unwrap_or(0);
	let right = wide.iter().map(|r| r.2).min().unwrap_or(0);
	Rect::new(
		area.x.saturating_add(left),
		area.y.saturating_add(first),
		right.saturating_sub(left),
		last - first + 1,
	)
}

#[cfg(test)]
mod tests {
	use super::super::tests::text;
	use super::*;

	#[test]
	fn a_ring_is_round_and_fills_clockwise() {
		let area = Rect::new(0, 0, 12, 5);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.5, Color::Red, Color::Gray);
		assert_eq!(
			text(&buf),
			[" ⢀⣴⠾⠛⠋⠙⠛⠷⣦⡀ ", "⢠⡿⠁      ⠈⢿⡄", "⣼⠃        ⠘⣧", "⢸⣇        ⣸⡇", " ⠻⠦      ⠴⠟ "]
		);
		// Half full: the left half red, the right half the track, from the top's middle.
		assert_eq!(
			(buf[(0, 2)].fg, buf[(11, 2)].fg, buf[(5, 0)].fg, buf[(6, 0)].fg),
			(Color::Red, Color::Gray, Color::Red, Color::Gray)
		);
		assert_eq!(ring_inner(area), Rect::new(3, 1, 6, 3));
		// Empty, it is all track; anything above nothing shows.
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.0, Color::Red, Color::Gray);
		assert!(buf.content().iter().all(|c| c.fg != Color::Red));
		ring(area, &mut buf, 0.001, Color::Red, Color::Gray);
		assert_eq!(buf.content().iter().filter(|c| c.fg == Color::Red).count(), 1);
		// Without colours the track is every other dot, the fill every dot.
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.5, Color::Reset, Color::Reset);
		assert_eq!(text(&buf)[2], "⣼⠃        ⠐⢅");
	}

	#[test]
	fn a_small_ring_has_room_for_three_figures() {
		let area = Rect::new(0, 0, 7, 3);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.3, Color::Red, Color::Gray);
		assert_eq!(text(&buf), ["⢠⡾⠋⠉⠙⢷⡄", "⣿     ⣿", "⠘⠷   ⠾⠃"]);
		assert_eq!(ring_inner(area), Rect::new(1, 1, 5, 1));
	}

	#[test]
	fn a_tiny_ring_is_a_meter() {
		let area = Rect::new(0, 0, 5, 2);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.5, Color::Red, Color::Gray);
		assert_eq!(text(&buf), ["     ", "██▌  "]);
		assert_eq!(ring_inner(area), Rect::new(0, 0, 5, 1));
		assert_eq!(ring_inner(Rect::new(0, 0, 5, 1)), Rect::new(0, 0, 5, 0));
	}
}
