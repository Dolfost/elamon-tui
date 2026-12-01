//! A gauge's ring: a 270° braille arc open at the bottom, like a dial, filled clockwise from the
//! bottom left (the page's and the app's ring).
//!
//! Braille has 2 dots across a cell and 4 down, and a cell is about twice as tall as wide: `aspect`,
//! its height over its width (2 unless the terminal says what its cells are). The dots are as far
//! apart across as down only where it is exactly 2 (Iosevka's cells are 2.5: the rows of dots are a
//! quarter further apart than the columns), so the ring is worked out in the cell's own units, where
//! it is a circle, and only then laid on the dots: a dot is the ring's where its distance to the
//! ring's middle line, counted in dots along the line's normal, is within half the stroke. The
//! stroke is so as many dots thick all the way round, the same on the sides, at the top and on the
//! diagonals (no lumps where dots plotted along the arc would bunch), and the ring's outer and inner
//! edges at the top and the sides fall between rows and columns of dots, so those are clean.
use super::{
	blocks::meter,
	braille::{Dots, glyph},
	clip, put, unit,
};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// A cell's height over its width where the terminal doesn't say.
pub const ASPECT: f64 = 2.0;
/// Under this, a ring has no room to read round, nor for text inside: a meter instead.
const MIN_W: u16 = 6;
const MIN_H: u16 = 3;
/// The largest area (cells) a ring is worked out over.
const LARGEST: (u16, u16) = (1024, 512);
/// The arc: from the bottom left, clockwise over the top, to the bottom right.
const START: f64 = 0.75 * PI;
const SWEEP: f64 = 1.5 * PI;
/// The stroke, as a share of the ring's width in dots (the page's: 9 on a radius of 42), in dots.
const THICKNESS: f64 = 0.2;
const MIN_THICKNESS: f64 = 2.0;
const MAX_THICKNESS: f64 = 5.0;
/// The room for text keeps to the rows about as wide as the widest (in quarters).
const TEXT_ROWS_QUARTERS: u32 = 3;

/// Where the ring lies in the dots of its area (column and row of a dot from 0, its centre at +0.5).
struct Geo {
	/// The centre, in dots.
	u: f64,
	v: f64,
	/// A dot's step across and down, in cell widths.
	sx: f64,
	sy: f64,
	/// The middle line's radius, in cell widths.
	mid: f64,
	/// The stroke, in dots.
	t: f64,
	/// From the centre to the outer edge on the sides, in dots: the ring is as many cells wide.
	half: u32,
}

/// The stroke for a ring `half` dots across from its centre to its outer edge.
fn thickness(half: f64) -> f64 {
	(half * THICKNESS).round().clamp(MIN_THICKNESS, MAX_THICKNESS)
}

impl Geo {
	/// The ring `half` dots wide (from the centre to its outer edge on the sides), its centre on
	/// row `v` of dots, in an area `width` cells wide.
	fn new(width: u16, half: u32, v: f64, aspect: f64) -> Geo {
		let (sx, sy) = (0.5, aspect / 4.0);
		let half = f64::from(half);
		let t = thickness(half);
		// The sides' edges between columns of dots: the middle line `half - t/2` dots from the centre.
		let mid = (half - t / 2.0) * sx;
		Geo {
			u: f64::from(width),
			v,
			sx,
			sy,
			mid,
			t,
			half: half as u32,
		}
	}

	/// Rows of dots the ring takes over its centre, to its top edge.
	fn above(&self) -> f64 {
		self.mid / self.sy + self.t / 2.0
	}

	/// Rows of dots the ring takes under its centre, to the bottom of its ends.
	fn below(&self) -> f64 {
		// At the ends (45° under the middle), the outer edge's corner is the lowest.
		let n = (FRAC_1_SQRT_2, FRAC_1_SQRT_2);
		(self.mid + self.t / 2.0 * self.step(n)) * FRAC_1_SQRT_2 / self.sy
	}

	/// How far one dot reaches along a direction `n` (a unit vector in cell widths): the length in
	/// cell widths of a step of one dot along the normal there.
	fn step(&self, (nx, ny): (f64, f64)) -> f64 {
		(self.sx * nx).hypot(self.sy * ny)
	}

	/// The largest ring that fits `area` (cells), centred; none under 6x3.
	///
	/// Its centre is in the middle of a row of cells where a ring at most a dot narrower allows it
	/// (the ends may then reach half a dot past the bottom): the text in it is then in the middle
	/// of the dial, and has the hole's widest row. Else it is centred down the area, its top edge
	/// between two rows of dots.
	fn of(area: Rect, aspect: f64) -> Option<Geo> {
		if area.width < MIN_W || area.height < MIN_H {
			return None;
		}
		let aspect = if aspect.is_finite() { aspect.clamp(1.0, 4.0) } else { ASPECT };
		let rows = f64::from(area.height) * 4.0;
		// As wide as the area, or as the rows let it be: each column of cells is two dots, so a
		// ring `half` dots from its centre to its sides is `half` cells wide. Its middle line is
		// 1.7 times its radius tall, which bounds it from the start.
		let most = (rows * aspect / 3.0).ceil() as u32 + 3;
		let widest = u32::from(area.width).min(most);
		let probe = |half: u32| Geo::new(area.width, half, 0.0, aspect);
		// The largest that fits centred down the area.
		let full = (2..=widest)
			.rev()
			.find(|&h| {
				let g = probe(h);
				g.above() + g.below() <= rows
			})
			.unwrap_or(2);
		// Its centre in the middle of a row of cells, the nearest to centred.
		let in_row = |half: u32| {
			let g = probe(half);
			let ideal = (rows - g.above() - g.below()) / 2.0 + g.above();
			// The middles of rows of cells (4r + 2) from the top edge's to the ends'.
			let first = ((g.above() - 2.0) / 4.0).ceil().max(0.0);
			let last = ((rows + 0.5 - g.below() - 2.0) / 4.0).floor();
			(first <= last).then(|| ((ideal - 2.0) / 4.0).round().clamp(first, last) * 4.0 + 2.0)
		};
		if let Some((half, v)) = (full.saturating_sub(1).max(2)..=widest)
			.rev()
			.find_map(|h| in_row(h).map(|v| (h, v)))
		{
			return Some(Geo::new(area.width, half, v, aspect));
		}
		let g = probe(full);
		let v = ((rows - g.above() - g.below()) / 2.0).floor().max(0.0) + g.above();
		Some(Geo::new(area.width, full, v, aspect))
	}

	/// The distance of dot (`x`, `y`) to the middle line, in dots along its normal (outward
	/// positive), and where it lies along the arc: 0 at its start to `SWEEP` at its end, more in
	/// the opening; none at the very centre.
	fn at(&self, x: f64, y: f64) -> Option<(f64, f64)> {
		let (dx, dy) = ((x - self.u) * self.sx, (y - self.v) * self.sy);
		let d = dx.hypot(dy);
		if d == 0.0 {
			return None;
		}
		let n = (dx / d, dy / d);
		// Clockwise on screen (y grows down) from the start.
		let along = (dy.atan2(dx) - START).rem_euclid(2.0 * PI);
		Some(((d - self.mid) / self.step(n), along))
	}

	/// Where dot (`x`, `y`) lies along the arc when it is the ring's; none off it.
	fn along(&self, x: f64, y: f64) -> Option<f64> {
		let (dist, along) = self.at(x, y)?;
		(dist.abs() <= self.t / 2.0 && along <= SWEEP).then_some(along)
	}

	/// Whether dot (`x`, `y`) is inside the ring's inner edge.
	fn inside(&self, x: f64, y: f64) -> bool {
		self.at(x, y).is_none_or(|(dist, _)| dist < -self.t / 2.0)
	}
}

/// The narrowest a ring `rows` tall is at its largest, in cells: where a wider area leaves it as
/// it is (the rows hold it back). For a gauge, to size the ring's area round.
pub fn ring_width(rows: u16, aspect: f64) -> u16 {
	if rows < MIN_H {
		return MIN_W;
	}
	// As wide as the rows let it be at most: the ring an unbounded width gives.
	Geo::of(Rect::new(0, 0, u16::MAX, rows), aspect).map_or(MIN_W, |g| g.half.clamp(u32::from(MIN_W), u32::from(u16::MAX)) as u16)
}

/// A ring (an arc gauge in braille) filled to `frac`, for `gauge`; the caller writes the text inside.
///
/// The fill is `color`, the rest of the arc `track`, to the nearest cell where they meet (a fill
/// above nothing shows at least one). Where `track` is `color` (no colours), the track is every
/// other dot. Thickness grows with the size, 2 to 5 dots. In an area under 6x3 cells, a meter
/// along its bottom row. `aspect` is a cell's height over its width ([`ASPECT`] where unknown);
/// `ring_inner` says where the text goes either way.
pub fn ring(area: Rect, buf: &mut Buffer, frac: f64, color: Color, track: Color, aspect: f64) {
	let area = clip(area, buf);
	if area.is_empty() {
		return;
	}
	let frac = unit(frac);
	let Some(g) = Geo::of(area, aspect) else {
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
pub fn ring_inner(area: Rect, aspect: f64) -> Rect {
	// No terminal is larger: a ring over more is worked out over this much of it.
	let area = Rect {
		width: area.width.min(LARGEST.0),
		height: area.height.min(LARGEST.1),
		..area
	};
	let Some(g) = Geo::of(area, aspect) else {
		return Rect {
			height: area.height.saturating_sub(1),
			..area
		};
	};
	// Each row's run of cells clear of the ring, from the middle out: those whose every dot is
	// inside its inner edge. The hole is round, so a row's run ends where the first cell out isn't
	// clear: found by halves, however wide the area.
	let clear = |cx: u16, cy: u16| {
		(0..8).all(|k| {
			let (x, y) = (
				f64::from(cx) * 2.0 + f64::from(k % 2) + 0.5,
				f64::from(cy) * 4.0 + f64::from(k / 2) + 0.5,
			);
			g.inside(x, y)
		})
	};
	let middle = area.width / 2;
	let mut rows: Vec<(u16, u16, u16)> = Vec::new();
	for row in 0..area.height {
		if !clear(middle, row) {
			continue;
		}
		// The first clear cell left of the middle, and the first not clear right of it.
		let (mut lo, mut hi) = (0, middle);
		while lo < hi {
			let mid = lo + (hi - lo) / 2;
			if clear(mid, row) { hi = mid } else { lo = mid + 1 }
		}
		let left = lo;
		let (mut lo, mut hi) = (middle + 1, area.width);
		while lo < hi {
			let mid = lo + (hi - lo) / 2;
			if clear(mid, row) { lo = mid + 1 } else { hi = mid }
		}
		rows.push((row, left, lo));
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
	let (mut first, mut last) = (wide[0].0, wide[wide.len() - 1].0);
	// As many rows over the centre's as under it: the middle one is then the centre's.
	let centre = (g.v / 4.0).floor() as u16;
	if (first..=last).contains(&centre) {
		let k = (centre - first).min(last - centre);
		(first, last) = (centre - k, centre + k);
	}
	let wide: Vec<&&(u16, u16, u16)> = wide.iter().filter(|r| (first..=last).contains(&r.0)).collect();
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
		ring(area, &mut buf, 0.5, Color::Red, Color::Gray, ASPECT);
		assert_eq!(
			text(&buf),
			["  ⣠⡴⠞⠛⠛⠳⢦⣄  ", " ⣰⠏      ⠹⣆ ", " ⣿        ⣿ ", " ⠹⣆      ⣰⠏ ", "  ⠉      ⠉  "]
		);
		// Half full: the left half red, the right half the track, from the top's middle.
		assert_eq!(
			(buf[(1, 2)].fg, buf[(10, 2)].fg, buf[(5, 0)].fg, buf[(6, 0)].fg),
			(Color::Red, Color::Gray, Color::Red, Color::Gray)
		);
		assert_eq!(ring_inner(area, ASPECT), Rect::new(3, 1, 6, 3));
		// Empty, it is all track; anything above nothing shows.
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.0, Color::Red, Color::Gray, ASPECT);
		assert!(buf.content().iter().all(|c| c.fg != Color::Red));
		ring(area, &mut buf, 0.001, Color::Red, Color::Gray, ASPECT);
		assert_eq!(buf.content().iter().filter(|c| c.fg == Color::Red).count(), 1);
		// Without colours the track is every other dot, the fill every dot.
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.5, Color::Reset, Color::Reset, ASPECT);
		assert_eq!(text(&buf)[2], " ⣿        ⢕ ");
	}

	#[test]
	fn a_gauges_ring_is_round_on_the_terminals_cells() {
		// Four rows, as wide as round: 9 columns where a cell is twice as tall as wide, 11 on
		// Iosevka's cells (2.5), the figure in the middle of the dial on the widest row.
		assert_eq!((ring_width(4, 2.0), ring_width(4, 2.5)), (9, 11));
		let area = Rect::new(0, 0, 9, 4);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.97, Color::Red, Color::Gray, 2.0);
		assert_eq!(text(&buf), [" ⢀⣤⠶⠶⠶⣤⡀ ", "⣰⠟⠁   ⠈⠻⣆", "⣿       ⣿", "⠹⣦     ⣴⠏"]);
		assert_eq!(ring_inner(area, 2.0), Rect::new(1, 2, 7, 1));
		let area = Rect::new(0, 0, 11, 4);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.97, Color::Red, Color::Gray, 2.5);
		assert_eq!(text(&buf), [" ⢀⣠⣴⠶⠶⠶⣦⣄⡀ ", "⣰⡟⠁     ⠈⢻⣆", "⣿         ⣿", "⠹⣧       ⣼⠏"]);
		assert_eq!(ring_inner(area, 2.5), Rect::new(1, 2, 9, 1));
	}

	/// The ring's dots over `area` (each a dot's column and row).
	fn dots(area: Rect, aspect: f64) -> (Geo, Vec<(i64, i64)>) {
		let g = Geo::of(area, aspect).expect("a ring");
		let mut out = Vec::new();
		for y in 0..i64::from(area.height) * 4 {
			for x in 0..i64::from(area.width) * 2 {
				if g.along(x as f64 + 0.5, y as f64 + 0.5).is_some() {
					out.push((x, y));
				}
			}
		}
		(g, out)
	}

	#[test]
	fn the_stroke_is_as_thick_all_the_way_round_and_the_ring_mirrors() {
		for aspect in [2.0, 2.2, 2.5] {
			for rows in 3..=14u16 {
				let w = ring_width(rows, aspect);
				for area in [Rect::new(0, 0, w, rows), Rect::new(0, 0, w + 1, rows)] {
					let (g, on) = dots(area, aspect);
					let t = g.t as usize;
					let width = i64::from(area.width) * 2;
					// Left and right mirror each other.
					for &(x, y) in &on {
						assert!(on.contains(&(width - 1 - x, y)), "{area:?} at {aspect}: {x},{y}");
					}
					// As many dots thick at the top (down the middle) as on the sides (across the
					// row of the centre), and so on the diagonals.
					let middle = width / 2;
					let top = on.iter().filter(|(x, _)| *x == middle).count();
					let row = g.v.floor() as i64;
					let side = on.iter().filter(|&&(x, y)| y == row && x < middle).count();
					assert_eq!((top, side), (t, t), "{area:?} at {aspect}");
					// No lumps: in each eighth of the arc, as many dots for its length (in dots
					// along its middle line) as the stroke is thick, give or take a fifth.
					let sectors = 8;
					let mut count = vec![0usize; sectors];
					for &(x, y) in &on {
						let along = g.along(x as f64 + 0.5, y as f64 + 0.5).unwrap_or(0.0);
						count[((along / SWEEP * sectors as f64) as usize).min(sectors - 1)] += 1;
					}
					for (k, n) in count.iter().enumerate() {
						let steps = 200;
						let length: f64 = (0..steps)
							.map(|i| {
								let a = START + SWEEP * (k as f64 + (i as f64 + 0.5) / steps as f64) / sectors as f64;
								let d = SWEEP / sectors as f64 / steps as f64;
								g.mid * (a.sin() / g.sx).hypot(a.cos() / g.sy) * d
							})
							.sum();
						let density = *n as f64 / length;
						let slack = if rows < 4 { 0.35 } else { 0.2 };
						assert!(
							(density - g.t).abs() <= g.t * slack,
							"{area:?} at {aspect}: eighth {k} has {n} dots over {length:.1}: {density:.2} for {}",
							g.t
						);
					}
				}
			}
		}
	}

	#[test]
	fn a_small_ring_is_round_too() {
		let area = Rect::new(0, 0, 8, 3);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.3, Color::Red, Color::Gray, ASPECT);
		assert_eq!(text(&buf), [" ⢠⡶⠛⠛⢶⡄ ", " ⣿    ⣿ ", " ⠘⠃  ⠘⠃ "]);
		assert_eq!(ring_inner(area, ASPECT), Rect::new(2, 1, 4, 1));
	}

	#[test]
	fn a_tiny_ring_is_a_meter() {
		let area = Rect::new(0, 0, 5, 2);
		let mut buf = Buffer::empty(area);
		ring(area, &mut buf, 0.5, Color::Red, Color::Gray, ASPECT);
		assert_eq!(text(&buf), ["     ", "██▌  "]);
		assert_eq!(ring_inner(area, ASPECT), Rect::new(0, 0, 5, 1));
		assert_eq!(ring_inner(Rect::new(0, 0, 5, 1), ASPECT), Rect::new(0, 0, 5, 0));
	}
}
