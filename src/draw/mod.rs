//! Drawing primitives over a ratatui `Buffer`: no knowledge of widgets or the protocol.
//!
//! Every primitive draws only inside `area` (clipped to the buffer too), writes only the cells it
//! has something for (so a caller's background or grid shows between), and takes anything: an
//! empty or 1x1 area, no values, NaN or infinite ones.
//!
//! - `lines`/`lines_with`: braille line charts (2x4 dots a cell); `grid` under them; `scale` for
//!   their value range, `value_ticks` and `time_ticks` for their axes; `chart` all of it at once.
//! - `spark`, `bars`: block-eighth columns; `meter`, `segments`: block-eighth rows.
//! - `ring`: a 270° braille dial for `gauge`, with `ring_inner` the room for its text.
//! - `math`: the chart arithmetic of the web page (chartmath.js, history.js, timeline.js).

mod axis;
mod blocks;
mod braille;
mod chart;
pub mod math;
mod ring;

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

pub use self::{
	axis::time_ticks,
	blocks::{SEGMENT_MIN_EIGHTHS, bars, meter, segments, spark_in},
	chart::{Axes, LineOpts, chart, lines_with},
	math::scale_with,
	ring::{ring, ring_inner, ring_width},
};
/// What the tests (and the gallery) draw with beside the widgets' own.
#[cfg(test)]
use self::{
	axis::value_ticks,
	blocks::{segments_with, spark},
	chart::{grid, lines},
	math::scale,
};

/// One line of a chart: points oldest first, `t` in Unix ms, `None` a gap.
pub struct Series<'a> {
	pub t: &'a [i64],
	pub v: &'a [Option<f64>],
	pub color: Color,
}

impl Series<'_> {
	/// The points both `t` and `v` have.
	fn len(&self) -> usize {
		self.t.len().min(self.v.len())
	}

	/// A point's value, `None` for a gap or one that isn't finite.
	fn at(&self, i: usize) -> Option<f64> {
		self.v.get(i).copied().flatten().filter(|v| v.is_finite())
	}
}

/// `area` as far as it lies in the buffer.
fn clip(area: Rect, buf: &Buffer) -> Rect {
	area.intersection(buf.area)
}

/// 0–1, nothing for NaN.
fn unit(frac: f64) -> f64 {
	if frac.is_nan() { 0.0 } else { frac.clamp(0.0, 1.0) }
}

/// A value range that can be divided by: finite, growing.
fn range((lo, hi): (f64, f64)) -> (f64, f64) {
	let lo = if lo.is_finite() { lo } else { 0.0 };
	let hi = if hi.is_finite() && hi > lo { hi } else { lo + 1.0 };
	(lo, hi)
}

/// A cell's glyph and colours (`None` leaves a colour as it is); nothing outside the buffer.
fn put(buf: &mut Buffer, x: u16, y: u16, ch: char, fg: Option<Color>, bg: Option<Color>) {
	if let Some(c) = buf.cell_mut((x, y)) {
		c.set_char(ch);
		if let Some(fg) = fg {
			c.set_fg(fg);
		}
		if let Some(bg) = bg {
			c.set_bg(bg);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use ratatui::buffer::Cell;

	/// What a buffer reads as, row by row.
	pub(super) fn text(buf: &Buffer) -> Vec<String> {
		let a = buf.area;
		(a.y..a.bottom())
			.map(|y| (a.x..a.right()).map(|x| buf[(x, y)].symbol().to_string()).collect())
			.collect()
	}

	/// Each primitive on areas that are empty, tiny, partly or wholly outside the buffer, with
	/// nothing, NaN and infinities: no panic, nothing written outside `area`.
	#[test]
	fn degenerate_areas_and_values() {
		let t: Vec<i64> = (0..50).map(|i| i * 1000).collect();
		let v: Vec<Option<f64>> = (0..50)
			.map(|i| if i % 7 == 0 { None } else { Some((i as f64).sin() * 10.0) })
			.collect();
		let weird = [
			Some(f64::NAN),
			Some(f64::INFINITY),
			None,
			Some(f64::NEG_INFINITY),
			Some(1e308),
			Some(-1e308),
		];
		let tw: Vec<i64> = vec![i64::MIN, -1, 0, 1, i64::MAX, 5];
		let areas = [
			Rect::new(0, 0, 0, 0),
			Rect::new(3, 3, 1, 1),
			Rect::new(2, 2, 0, 5),
			Rect::new(2, 2, 5, 0),
			Rect::new(7, 7, 10, 10),
			Rect::new(100, 100, 10, 10),
			Rect {
				x: u16::MAX - 1,
				y: u16::MAX - 1,
				width: u16::MAX,
				height: u16::MAX,
			},
			Rect::new(1, 1, 2, 2),
			Rect::new(0, 0, 10, 10),
			Rect::new(1, 2, 7, 3),
		];
		let fracs = [
			(0.5, Color::Red),
			(f64::NAN, Color::Blue),
			(f64::INFINITY, Color::Green),
			(-3.0, Color::Red),
		];
		let segs = [
			(0, 10, Color::Red),
			(10, 10, Color::Blue),
			(i64::MIN, i64::MAX, Color::Green),
			(20, 5, Color::Red),
			(5, 6, Color::Gray),
		];
		for area in areas {
			for (tt, vv) in [(&t[..], &v[..]), (&tw[..], &weird[..]), (&[][..], &[][..]), (&t[..3], &v[..])] {
				let mut buf = Buffer::empty(Rect::new(0, 0, 10, 10));
				let series = [
					Series {
						t: tt,
						v: vv,
						color: Color::Red,
					},
					Series {
						t: tt,
						v: vv,
						color: Color::Blue,
					},
				];
				let y = scale(&series, None, None, None);
				assert!(y.0.is_finite() && y.1.is_finite() && y.1 > y.0, "{y:?}");
				for (from, to) in [(0, 49_000), (5, 5), (10, 0), (i64::MIN, i64::MAX), (-1, 1)] {
					lines(area, &mut buf, &series, from, to, y);
					let opts = LineOpts {
						step_ms: 1000,
						fixed_step: true,
						fill: Some(Color::Gray),
					};
					lines_with(area, &mut buf, &series[..1], from, to, (f64::NAN, f64::INFINITY), &opts);
					segments(area, &mut buf, &segs, from, to);
					segments_with(area, &mut buf, &segs, from, to, 100);
					grid(area, &mut buf, (0.0, 1.0), &[0.0, 0.5, f64::NAN, 2.0], Color::Gray);
					let label = |v: f64| format!("{v}");
					let axes = Axes {
						lines: opts,
						label: Some(&label),
						grid: Some(Color::Gray),
						times: true,
						..Axes::default()
					};
					let plot = chart(area, &mut buf, &series, (from, to), y, &axes);
					assert!(plot.is_empty() || area.intersection(buf.area).contains(plot.as_position()));
				}
				spark(area, &mut buf, vv, Color::Red);
				spark_in(area, &mut buf, vv, Color::Red, (5.0, 1.0));
				let _ = scale_with(&series, i64::MAX, Some(f64::NAN), Some(-1.0), Some(f64::INFINITY), true);
				let _ = scale(&series, Some(10.0), Some(5.0), Some(-1.0));
			}
			for f in [0.0, 0.3, 1.0, f64::NAN, f64::INFINITY, -1.0, 2.0] {
				let mut buf = Buffer::empty(Rect::new(0, 0, 10, 10));
				meter(area, &mut buf, f, Color::Red, Color::Gray);
				ring(area, &mut buf, f, Color::Red, Color::Gray, 2.0);
				ring(area, &mut buf, f, Color::Red, Color::Gray, 2.5);
				ring(area, &mut buf, f, Color::Reset, Color::Reset, f64::NAN);
				let _ = ring_inner(area, 2.0);
				let _ = ring_inner(area, 0.0);
			}
			let mut buf = Buffer::empty(Rect::new(0, 0, 10, 10));
			bars(area, &mut buf, &fracs, Color::Gray);
			bars(area, &mut buf, &[], Color::Gray);
			bars(area, &mut buf, &vec![(0.7, Color::Red); 300], Color::Gray);
			// Nothing outside the area.
			let inside = area.intersection(buf.area);
			let mut all = Buffer::empty(Rect::new(0, 0, 10, 10));
			let series = [Series {
				t: &t,
				v: &v,
				color: Color::Red,
			}];
			lines(area, &mut all, &series, 0, 49_000, (-10.0, 10.0));
			spark(area, &mut all, &v, Color::Red);
			meter(area, &mut all, 0.5, Color::Red, Color::Gray);
			ring(area, &mut all, 0.5, Color::Red, Color::Gray, 2.0);
			bars(area, &mut all, &fracs, Color::Gray);
			segments(area, &mut all, &segs, 0, 20);
			for y in 0..10 {
				for x in 0..10 {
					if !inside.contains((x, y).into()) {
						assert_eq!(all[(x, y)], Cell::default(), "{area:?} wrote at {x},{y}");
					}
				}
			}
		}
		for w in [0, 1, 3, 12, 400, u16::MAX] {
			for (from, to) in [
				(0, 1),
				(0, 600_000),
				(5, 5),
				(10, 0),
				(i64::MIN, i64::MAX),
				(0, i64::MAX),
				(-62_000_000_000_000, 253_000_000_000_000),
			] {
				let ticks = time_ticks(from, to, w);
				assert!(ticks.iter().all(|(x, s)| usize::from(*x) + s.chars().count() <= usize::from(w)));
			}
			for (lo, hi) in [(0.0, 1.0), (f64::NAN, 1.0), (5.0, 5.0), (0.0, f64::INFINITY)] {
				assert!(value_ticks((lo, hi), w).iter().all(|(r, v)| *r < w.max(1) && v.is_finite()));
			}
		}
	}
}
