//! Line charts in braille: each series a polyline through its points, broken at gaps; and a
//! chart with its axes around them.
use super::{Series, axis, braille::Dots, clip, math, range};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Color, Style},
};

/// What `chart` draws around the lines.
#[derive(Clone, Copy, Default)]
pub struct Axes<'a> {
	/// How the lines are drawn.
	pub lines: LineOpts,
	/// A value's label for the axis on the left (`format::axis` in the first series' format and
	/// unit); none: no value axis.
	pub label: Option<&'a dyn Fn(f64) -> String>,
	/// The labels' style (the theme's `dim_style`).
	pub style: Style,
	/// A dotted line at each labelled value but the bottom, in this colour (the theme's track).
	pub grid: Option<Color>,
	/// Round local times on the bottom row.
	pub times: bool,
}

/// Lines over `area` with their axes: the values `y` labelled on the left at the top, the bottom
/// and the quarters there is room for, a grid at them, times under it (from `from` to `to`).
/// The rectangle the lines fill, for a pointer to read: empty when there is no room.
pub fn chart(area: Rect, buf: &mut Buffer, series: &[Series], (from, to): (i64, i64), y: (f64, f64), axes: &Axes) -> Rect {
	let area = clip(area, buf);
	let times = axes.times && area.height >= 3;
	let plot_h = area.height.saturating_sub(u16::from(times));
	if area.is_empty() || plot_h == 0 {
		return Rect {
			width: 0,
			height: 0,
			..area
		};
	}
	let ticks = axis::value_ticks(y, plot_h);
	let labels: Vec<(u16, String)> = match axes.label {
		Some(label) => ticks.iter().map(|&(r, v)| (r, label(v))).collect(),
		None => Vec::new(),
	};
	let widest = labels.iter().map(|(_, s)| s.chars().count()).max().unwrap_or(0) as u16;
	// The labels and a column after them, as long as the lines keep two thirds of the width.
	let gutter = if widest > 0 && widest < area.width / 3 { widest + 1 } else { 0 };
	let plot = Rect {
		x: area.x + gutter,
		width: area.width - gutter,
		height: plot_h,
		..area
	};
	if gutter > 0 {
		for (r, s) in &labels {
			let w = s.chars().count() as u16;
			buf.set_stringn(area.x + gutter - 1 - w, area.y + r, s, usize::from(w), axes.style);
		}
	}
	if let Some(color) = axes.grid {
		let (lo, _) = range(y);
		let at: Vec<f64> = ticks.iter().map(|t| t.1).filter(|&v| v > lo).collect();
		grid(plot, buf, y, &at, color);
	}
	lines_with(plot, buf, series, from, to, y, &axes.lines);
	if times {
		for (x, s) in axis::time_ticks(from, to, plot.width) {
			buf.set_stringn(plot.x + x, area.bottom() - 1, &s, usize::from(plot.width - x), axes.style);
		}
	}
	plot
}

/// How `lines_with` draws.
#[derive(Clone, Copy, Debug, Default)]
pub struct LineOpts {
	/// How often points come (the stream's interval; a long range's `step_ms`): a step under
	/// three of these is never a gap. 0: judged by the steps around alone.
	pub step_ms: i64,
	/// A long range's buckets: a gap is a step over three `step_ms`, not judged by the steps around.
	pub fixed_step: bool,
	/// Fill under the line in this colour (a faded one of the series'), for a chart of one series.
	pub fill: Option<Color>,
}

/// Braille lines over `area`, from time `from` to `to` (Unix ms) and `y.0` to `y.1`. Gaps stay gaps.
#[cfg(test)]
pub fn lines(area: Rect, buf: &mut Buffer, series: &[Series], from: i64, to: i64, y: (f64, f64)) {
	lines_with(area, buf, series, from, to, y, &LineOpts::default());
}

/// `lines`, with the points' usual step and a fill under the line.
///
/// A gap is a missing value, or a step much longer than the steps around it (history.js). A
/// point alone between gaps is drawn as two dots. A cell two series cross takes the later
/// series' colour, holding the dots of both.
pub fn lines_with(area: Rect, buf: &mut Buffer, series: &[Series], from: i64, to: i64, y: (f64, f64), opts: &LineOpts) {
	let area = clip(area, buf);
	if area.is_empty() || to <= from {
		return;
	}
	let (lo, hi) = range(y);
	let mut all = Dots::new(area.width, area.height);
	let mut owner: Vec<Option<Color>> = vec![None; all.w * all.h];
	let fill = opts.fill.filter(|_| series.len() == 1);
	for s in series {
		let mut dots = Dots::new(area.width, area.height);
		trace(&mut dots, s, from, to, (lo, hi), opts);
		if let Some(fill) = fill {
			let under = below(&dots);
			under.draw_by(area, buf, |cx, cy| (dots.cell(cx, cy) == 0).then_some(fill));
			// Cells the line is in hold the dots under it too, in the line's colour.
			for cy in 0..dots.h {
				for cx in 0..dots.w {
					if dots.cell(cx, cy) != 0 {
						*dots.cell_mut(cx, cy) |= under.cell(cx, cy);
					}
				}
			}
		}
		for cy in 0..dots.h {
			for cx in 0..dots.w {
				let bits = dots.cell(cx, cy);
				if bits != 0 {
					*all.cell_mut(cx, cy) |= bits;
					owner[cy * all.w + cx] = Some(s.color);
				}
			}
		}
	}
	let w = all.w;
	all.draw_by(area, buf, |cx, cy| owner[cy * w + cx]);
}

/// One series' polyline into `dots`.
fn trace(dots: &mut Dots, s: &Series, from: i64, to: i64, (lo, hi): (f64, f64), opts: &LineOpts) {
	let n = s.len();
	if n == 0 {
		return;
	}
	let (w, h) = (dots.width() as f64, dots.height() as f64);
	let span = (i128::from(to) - i128::from(from)) as f64;
	let x_of = |t: i64| (i128::from(t) - i128::from(from)) as f64 / span * (w - 1.0);
	let y_of = |v: f64| (1.0 - ((v - lo) / (hi - lo)).clamp(0.0, 1.0)) * (h - 1.0);
	let gaps = if opts.fixed_step {
		Vec::new()
	} else {
		math::gaps_ms(&s.t[..n], opts.step_ms)
	};
	let gap_at = |i: usize| {
		if opts.fixed_step {
			math::GAP_FACTOR.saturating_mul(opts.step_ms.max(1))
		} else {
			gaps[i]
		}
	};
	// Points before the window but the one entering it, and after it but the one leaving, are out.
	let first = math::first_visible(&s.t[..n], from);
	let last = s.t[..n].partition_point(|&t| t <= to).min(n - 1);
	let mut prev: Option<(i64, (f64, f64))> = None;
	let mut alone: Option<(f64, f64)> = None;
	for i in first..=last {
		let Some(v) = s.at(i) else {
			if let Some(p) = alone.take() {
				dot(dots, p);
			}
			prev = None;
			continue;
		};
		let t = s.t[i];
		let p = (x_of(t), y_of(v));
		match prev {
			Some((pt, pp)) if t.saturating_sub(pt) <= gap_at(i) => {
				dots.segment(pp, p);
				alone = None;
			}
			_ => {
				if let Some(q) = alone.take() {
					dot(dots, q);
				}
				alone = Some(p);
			}
		}
		prev = Some((t, p));
	}
	if let Some(p) = alone {
		dot(dots, p);
	}
}

/// A point alone: two dots side by side, to be seen.
fn dot(dots: &mut Dots, (x, y): (f64, f64)) {
	if !(x >= -0.5 && x <= dots.width() as f64 - 0.5) {
		return;
	}
	let (x, y) = (x.round() as i64, y.round() as i64);
	let other = if x + 1 < dots.width() as i64 { x + 1 } else { x - 1 };
	dots.set(x, y);
	dots.set(other, y);
}

/// The dots under a line, in each column from below its lowest dot to the bottom.
fn below(line: &Dots) -> Dots {
	let mut out = Dots::new(line.w as u16, line.h as u16);
	for x in 0..line.width() {
		if let Some(lowest) = (0..line.height()).rev().find(|&y| line.get(x, y)) {
			for y in lowest + 1..line.height() {
				out.set(x as i64, y as i64);
			}
		}
	}
	out
}

/// A dotted line across `area` at each of `values` (on the scale `y`, as `lines` places them),
/// in empty cells only: draw it before the lines.
pub fn grid(area: Rect, buf: &mut Buffer, y: (f64, f64), values: &[f64], color: Color) {
	let area = clip(area, buf);
	if area.is_empty() {
		return;
	}
	let (lo, hi) = range(y);
	let h = f64::from(area.height) * 4.0;
	for &v in values {
		if !v.is_finite() || v < lo || v > hi {
			continue;
		}
		let dy = ((1.0 - (v - lo) / (hi - lo)) * (h - 1.0)).round() as u16;
		let row = area.y + dy / 4;
		let ch = super::braille::glyph(super::braille::bit(0, usize::from(dy % 4)));
		for x in area.x..area.right() {
			if buf.cell((x, row)).is_some_and(|c| c.symbol() == " ") {
				super::put(buf, x, row, ch, Some(color), None);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::super::tests::text;
	use super::*;

	fn render(w: u16, h: u16, f: impl FnOnce(Rect, &mut Buffer)) -> Vec<String> {
		let area = Rect::new(0, 0, w, h);
		let mut buf = Buffer::empty(area);
		f(area, &mut buf);
		text(&buf)
	}

	#[test]
	fn a_line_is_continuous() {
		let t: Vec<i64> = (0..=10).map(|i| i * 1000).collect();
		let v: Vec<Option<f64>> = (0..=10).map(|i| Some(f64::from(i))).collect();
		let s = [Series {
			t: &t,
			v: &v,
			color: Color::Red,
		}];
		let out = render(5, 2, |a, b| lines(a, b, &s, 0, 10_000, (0.0, 10.0)));
		// A rising diagonal from the bottom left to the top right, every column lit.
		assert_eq!(out, ["  ⢀⠔⠊", "⡠⠔⠉  "]);
	}

	#[test]
	fn gaps_stay_gaps_and_a_lone_point_shows() {
		let t: Vec<i64> = (0..10).map(|i| i * 1000).collect();
		let v = [
			Some(5.0),
			Some(5.0),
			Some(5.0),
			None,
			None,
			Some(5.0),
			None,
			None,
			Some(5.0),
			Some(5.0),
		];
		let s = [Series {
			t: &t,
			v: &v,
			color: Color::Red,
		}];
		let out = render(5, 1, |a, b| lines(a, b, &s, 0, 9000, (0.0, 10.0)));
		// Dots 0–2 joined; a gap; dot 5 alone (drawn with its neighbour); a gap; 8–9 joined.
		assert_eq!(out, ["⠤⠄⠠⠄⠤"]);
		// A step far longer than those around it is a gap too.
		let t = [0, 1000, 2000, 3000, 9000, 10_000];
		let v = [Some(5.0); 6];
		let s = [Series {
			t: &t,
			v: &v,
			color: Color::Red,
		}];
		let out = render(6, 1, |a, b| lines(a, b, &s, 0, 11_000, (0.0, 10.0)));
		assert_eq!(out, ["⠤⠤  ⠠⠄"]);
	}

	#[test]
	fn two_series_in_a_cell_take_the_later_colour() {
		let t = [0, 1000];
		let a = [Some(0.0), Some(0.0)];
		let b = [Some(10.0), Some(10.0)];
		let s = [
			Series {
				t: &t,
				v: &a,
				color: Color::Red,
			},
			Series {
				t: &t,
				v: &b,
				color: Color::Blue,
			},
		];
		let area = Rect::new(0, 0, 2, 1);
		let mut buf = Buffer::empty(area);
		lines(area, &mut buf, &s, 0, 1000, (0.0, 10.0));
		assert_eq!(text(&buf), ["⣉⣉"]);
		assert_eq!(buf[(0, 0)].fg, Color::Blue);
	}

	#[test]
	fn fill_under_one_series() {
		let t = [0, 1000];
		let v = [Some(5.0), Some(5.0)];
		let s = [Series {
			t: &t,
			v: &v,
			color: Color::Red,
		}];
		let area = Rect::new(0, 0, 2, 2);
		let mut buf = Buffer::empty(area);
		lines_with(
			area,
			&mut buf,
			&s,
			0,
			1000,
			(0.0, 10.0),
			&LineOpts {
				fill: Some(Color::Gray),
				..LineOpts::default()
			},
		);
		assert_eq!(text(&buf), ["  ", "⣿⣿"]);
		assert_eq!(buf[(0, 1)].fg, Color::Red);
	}

	#[test]
	fn a_dotted_grid_in_empty_cells() {
		let area = Rect::new(0, 0, 3, 2);
		let mut buf = Buffer::empty(area);
		buf[(1, 0)].set_char('x');
		grid(area, &mut buf, (0.0, 10.0), &[10.0, 0.0, 20.0], Color::Gray);
		assert_eq!(text(&buf), ["⠁x⠁", "⡀⡀⡀"]);
	}

	#[test]
	fn a_chart_with_its_axes() {
		let t: Vec<i64> = (0..=600).map(|i| i * 1000).collect();
		let v: Vec<Option<f64>> = t.iter().map(|_| Some(50.0)).collect();
		let s = [Series {
			t: &t,
			v: &v,
			color: Color::Red,
		}];
		let area = Rect::new(0, 0, 30, 6);
		let mut buf = Buffer::empty(area);
		let label = |v: f64| format!("{v}");
		let axes = Axes {
			label: Some(&label),
			grid: Some(Color::Gray),
			times: true,
			..Axes::default()
		};
		let plot = chart(area, &mut buf, &s, (0, 600_000), (0.0, 100.0), &axes);
		assert_eq!(plot, Rect::new(4, 0, 26, 5));
		let out = text(&buf);
		let row = |head: &str, c: &str| format!("{head}{}", c.repeat(26));
		assert_eq!(
			out[..5],
			[
				row("100 ", "⠁"),
				row("    ", " "),
				row(" 50 ", "⠤"),
				row("    ", " "),
				row("  0 ", " ")
			]
		);
		assert_eq!((buf[(4, 0)].fg, buf[(4, 2)].fg), (Color::Gray, Color::Red));
		// Times under the lines, in the local zone: `HH:MM` past the gutter.
		assert!(out[5].starts_with("    ") && out[5].contains(':'), "{out:?}");
		// No room: nothing.
		assert!(chart(Rect::new(0, 0, 30, 0), &mut buf, &s, (0, 600_000), (0.0, 100.0), &axes).is_empty());
	}
}
