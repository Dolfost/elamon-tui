//! Block-eighth drawings: sparks and bars grow up a cell an eighth at a time, meters and
//! timelines across it.
use super::{clip, math, put, unit};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};

/// ▁ to █: a cell filled from the bottom, by eighths (index 1–8).
const LOWER: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// ▏ to █: a cell filled from the left, by eighths (index 1–8).
const LEFT: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
/// The track where there are no colours to draw it with (the fill and the track alike).
const PLAIN_TRACK: char = '·';

/// The least a timeline's segment is drawn, in eighths of a cell: half a cell, to be seen.
pub const SEGMENT_MIN_EIGHTHS: u32 = 4;

/// A one-row (or taller) small graph of values, scaled to themselves.
///
/// From zero (or their lowest, below it) to their highest; `spark_in` for a fixed scale. Newest
/// at the right; fewer values than columns leave the left empty, more are taken a
/// column's worth at a time by their highest. A value present is at least an eighth tall; a
/// missing one leaves its column empty.
#[cfg(test)]
pub fn spark(area: Rect, buf: &mut Buffer, v: &[Option<f64>], color: Color) {
	let mut lo = 0.0f64;
	let mut hi = 0.0f64;
	let mut any = false;
	for x in v.iter().flatten().filter(|x| x.is_finite()) {
		lo = lo.min(*x);
		hi = hi.max(*x);
		any = true;
	}
	if !any {
		return;
	}
	spark_in(area, buf, v, color, (lo, hi));
}

/// `spark` on a fixed scale `y` (`y.0` empty, `y.1` full): a percent from 0 to 100.
pub fn spark_in(area: Rect, buf: &mut Buffer, v: &[Option<f64>], color: Color, y: (f64, f64)) {
	let area = clip(area, buf);
	if area.is_empty() || v.is_empty() {
		return;
	}
	let (lo, hi) = (if y.0.is_finite() { y.0 } else { 0.0 }, y.1);
	let cols = resample(v, usize::from(area.width));
	let levels = u32::from(area.height) * 8;
	let skip = usize::from(area.width) - cols.len();
	for (i, c) in cols.iter().enumerate() {
		let Some(c) = c else { continue };
		// A scale of nothing (all zeros): each value shows only that it is there.
		let f = if hi.is_finite() && hi > lo { (c - lo) / (hi - lo) } else { 0.0 };
		let level = ((unit(f) * f64::from(levels)).round() as u32).max(1);
		column(buf, area, area.x + (skip + i) as u16, level, color, None);
	}
}

/// `v` as at most `width` columns: one each when they fit, else each column the highest of its share.
fn resample(v: &[Option<f64>], width: usize) -> Vec<Option<f64>> {
	let clean = |x: &Option<f64>| x.filter(|x| x.is_finite());
	if v.len() <= width {
		return v.iter().map(clean).collect();
	}
	(0..width)
		.map(|c| {
			let (a, b) = (c * v.len() / width, ((c + 1) * v.len() / width).max(c * v.len() / width + 1));
			v[a..b].iter().filter_map(clean).reduce(f64::max)
		})
		.collect()
}

/// One column of `area` at `x` filled `level` eighths from the bottom, over a `track` (none: left as is).
fn column(buf: &mut Buffer, area: Rect, x: u16, level: u32, color: Color, track: Option<Color>) {
	for row in 0..area.height {
		let y = area.bottom() - 1 - row;
		let f = level.saturating_sub(u32::from(row) * 8).min(8) as usize;
		match (f, track) {
			(0, None) => {}
			(0, Some(t)) => track_cell(buf, x, y, color, t),
			(8, _) => put(buf, x, y, LOWER[8], Some(color), None),
			(f, t) => put(buf, x, y, LOWER[f], Some(color), t.filter(|&t| t != color)),
		}
	}
}

/// An empty cell of a track: its colour behind, or a dot where it can't be told from the fill.
fn track_cell(buf: &mut Buffer, x: u16, y: u16, color: Color, track: Color) {
	if track == color {
		put(buf, x, y, PLAIN_TRACK, Some(track), None);
	} else {
		put(buf, x, y, ' ', None, Some(track));
	}
}

/// A horizontal bar filled to `frac` (0–1), with eighth-block precision, over a dim track.
///
/// The track is `track` behind the cells; where `track` is `color` (no colours at all), a dotted
/// line. Every row of `area` alike: give it one row for a thin meter.
pub fn meter(area: Rect, buf: &mut Buffer, frac: f64, color: Color, track: Color) {
	let area = clip(area, buf);
	if area.is_empty() {
		return;
	}
	let filled = (unit(frac) * f64::from(area.width) * 8.0).round() as u32;
	for y in area.y..area.bottom() {
		for col in 0..area.width {
			let x = area.x + col;
			match filled.saturating_sub(u32::from(col) * 8).min(8) {
				0 => track_cell(buf, x, y, color, track),
				8 => put(buf, x, y, LEFT[8], Some(color), None),
				f => put(buf, x, y, LEFT[f as usize], Some(color), (track != color).then_some(track)),
			}
		}
	}
}

/// Vertical bars, one per value (`frac` 0–1), sharing the width, for `bars` (CPU cores).
///
/// Bars share the width evenly, a column apart where each can have two; with more bars than
/// columns, each column is the highest of the bars it stands for, in that bar's colour.
pub fn bars(area: Rect, buf: &mut Buffer, fracs: &[(f64, Color)], track: Color) {
	let area = clip(area, buf);
	let n = fracs.len();
	if area.is_empty() || n == 0 {
		return;
	}
	let w = usize::from(area.width);
	let levels = f64::from(area.height) * 8.0;
	let level = |f: f64| (unit(f) * levels).round() as u32;
	if n > w {
		for c in 0..w {
			let (a, b) = (c * n / w, ((c + 1) * n / w).max(c * n / w + 1));
			let (f, color) = fracs[a..b]
				.iter()
				.map(|&(f, c)| (unit(f), c))
				.fold((-1.0, track), |m, x| if x.0 > m.0 { x } else { m });
			column(buf, area, area.x + c as u16, level(f), color, Some(track));
		}
		return;
	}
	let gap = usize::from(w / n >= 2);
	let room = w - gap * (n - 1);
	for (i, &(f, color)) in fracs.iter().enumerate() {
		let (x0, x1) = (i * room / n + i * gap, (i + 1) * room / n + i * gap);
		for x in x0..x1 {
			column(buf, area, area.x + x as u16, level(f), color, Some(track));
		}
	}
}

/// A bar of coloured segments over time, for `timeline`: each `(from, to, color)` in Unix ms,
/// over the window `from..to`, to the eighth of a cell (two colours a cell at most).
///
/// Each is at least `SEGMENT_MIN_EIGHTHS` wide (half a cell: a minute on battery in a day must
/// show), a short one widened around its middle and drawn over the others; time no segment
/// covers is left empty. Every row alike. `math::stretches` tells where each was drawn.
pub fn segments(area: Rect, buf: &mut Buffer, segs: &[(i64, i64, Color)], from: i64, to: i64) {
	segments_with(area, buf, segs, from, to, SEGMENT_MIN_EIGHTHS);
}

/// `segments`, each at least `min_eighths` eighths of a cell wide (1 the least).
pub fn segments_with(area: Rect, buf: &mut Buffer, segs: &[(i64, i64, Color)], from: i64, to: i64, min_eighths: u32) {
	let area = clip(area, buf);
	if area.is_empty() || to <= from {
		return;
	}
	let eighths = usize::from(area.width) * 8;
	let times: Vec<(i64, i64)> = segs.iter().map(|s| (s.0, s.1)).collect();
	let all = math::stretches(&times, from, to, eighths as f64, f64::from(min_eighths.max(1)));
	// Each eighth's colour, and whether a widened segment holds it.
	let mut fine: Vec<Option<(Color, bool)>> = vec![None; eighths];
	for wide in [false, true] {
		for s in all.iter().filter(|s| s.widened == wide) {
			let a = (s.x0.round().max(0.0) as usize).min(eighths);
			let b = if wide {
				a + (s.x1 - s.x0).round() as usize
			} else {
				s.x1.round() as usize
			};
			for e in fine.iter_mut().take(b.min(eighths)).skip(a) {
				*e = Some((segs[s.index].2, wide));
			}
		}
	}
	for col in 0..area.width {
		let start = usize::from(col) * 8;
		let runs = two_runs(&fine[start..start + 8]);
		let x = area.x + col;
		for y in area.y..area.bottom() {
			match runs {
				[(Some(c), _), (_, 0)] => put(buf, x, y, LEFT[8], Some(c), None),
				[(Some(a), k), (Some(b), _)] => put(buf, x, y, LEFT[k], Some(a), Some(b)),
				// Something on one side only: whole if it is most of the cell, else nothing.
				[(Some(a), k), (None, _)] if k >= 4 => put(buf, x, y, LEFT[8], Some(a), None),
				[(None, k), (Some(b), _)] if k < 4 => put(buf, x, y, LEFT[8], Some(b), None),
				_ => {}
			}
		}
	}
}

/// A cell's eighths as at most two runs, left then right, `(colour, eighths)`: where there are
/// more, the shortest that isn't a widened segment's joins its longer neighbour.
fn two_runs(cell: &[Option<(Color, bool)>]) -> [(Option<Color>, usize); 2] {
	let mut runs: Vec<(Option<Color>, usize, bool)> = Vec::with_capacity(8);
	for e in cell {
		let (c, wide) = e.map_or((None, false), |(c, w)| (Some(c), w));
		match runs.last_mut() {
			Some(last) if last.0 == c => {
				last.1 += 1;
				last.2 |= wide;
			}
			_ => runs.push((c, 1, wide)),
		}
	}
	while runs.len() > 2 {
		let i = (0..runs.len()).min_by_key(|&i| (runs[i].2, runs[i].1)).unwrap_or(0);
		let left = i.checked_sub(1).map(|j| runs[j].1);
		let right = runs.get(i + 1).map(|r| r.1);
		let into = match (left, right) {
			(Some(l), Some(r)) if l >= r => i - 1,
			(Some(_), None) => i - 1,
			_ => i + 1,
		};
		runs[into].1 += runs[i].1;
		runs.remove(i);
		// Neighbours of one colour again: one run.
		let mut k = 1;
		while k < runs.len() {
			if runs[k].0 == runs[k - 1].0 {
				runs[k - 1].1 += runs[k].1;
				runs[k - 1].2 |= runs[k].2;
				runs.remove(k);
			} else {
				k += 1;
			}
		}
	}
	match runs[..] {
		[a] => [(a.0, a.1), (None, 0)],
		[a, b] => [(a.0, a.1), (b.0, b.1)],
		_ => [(None, 8), (None, 0)],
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
	fn meters_by_eighths() {
		let m = |f: f64| render(4, 1, |a, b| meter(a, b, f, Color::Red, Color::Gray))[0].clone();
		assert_eq!(m(0.0), "    ");
		assert_eq!(m(0.5), "██  ");
		assert_eq!(m(0.53), "██▏ ");
		assert_eq!(m(0.97), "███▉");
		assert_eq!(m(1.0), "████");
		assert_eq!(m(f64::NAN), "    ");
		assert_eq!(m(7.0), "████");
		let area = Rect::new(0, 0, 4, 1);
		let mut buf = Buffer::empty(area);
		meter(area, &mut buf, 0.3, Color::Red, Color::Gray);
		assert_eq!(
			(buf[(1, 0)].fg, buf[(1, 0)].bg, buf[(3, 0)].bg),
			(Color::Red, Color::Gray, Color::Gray)
		);
		// Without colours, the track is dots.
		assert_eq!(render(4, 1, |a, b| meter(a, b, 0.3, Color::Reset, Color::Reset)), ["█▎··"]);
	}

	#[test]
	fn sparks_by_eighths() {
		let v = [
			Some(0.0),
			Some(1.0),
			Some(2.0),
			Some(4.0),
			Some(8.0),
			None,
			Some(f64::NAN),
			Some(6.0),
		];
		assert_eq!(render(8, 1, |a, b| spark(a, b, &v, Color::Red)), ["▁▁▂▄█  ▆"]);
		// Two rows: sixteen eighths.
		assert_eq!(render(8, 2, |a, b| spark(a, b, &v, Color::Red)), ["    █  ▄", "▁▂▄██  █"]);
		// Fewer values than columns: the newest at the right.
		assert_eq!(render(5, 1, |a, b| spark(a, b, &[Some(1.0), Some(2.0)], Color::Red)), ["   ▄█"]);
		// More: each column the highest of its share.
		assert_eq!(
			render(2, 1, |a, b| spark(a, b, &[Some(8.0), Some(0.0), Some(0.0), Some(4.0)], Color::Red)),
			["█▄"]
		);
		assert_eq!(
			render(3, 1, |a, b| spark_in(
				a,
				b,
				&[Some(50.0), Some(100.0), Some(150.0)],
				Color::Red,
				(0.0, 100.0)
			)),
			["▄██"]
		);
		assert_eq!(render(3, 1, |a, b| spark(a, b, &[None, None], Color::Red)), ["   "]);
		assert_eq!(render(3, 1, |a, b| spark(a, b, &[Some(0.0), None, Some(0.0)], Color::Red)), ["▁ ▁"]);
	}

	#[test]
	fn bars_share_the_width() {
		let f = [(0.0, Color::Red), (0.5, Color::Red), (1.0, Color::Red)];
		assert_eq!(render(8, 1, |a, b| bars(a, b, &f, Color::Gray)), ["   ▄▄ ██"]);
		assert_eq!(render(8, 2, |a, b| bars(a, b, &f, Color::Gray)), ["      ██", "   ██ ██"]);
		// As many as columns: no room between.
		assert_eq!(render(3, 1, |a, b| bars(a, b, &f, Color::Gray)), [" ▄█"]);
		// More than columns: the highest of each column's.
		let many: Vec<(f64, Color)> = (0..8).map(|i| (f64::from(i) / 8.0, Color::Red)).collect();
		assert_eq!(render(4, 1, |a, b| bars(a, b, &many, Color::Gray)), ["▁▃▅▇"]);
		let area = Rect::new(0, 0, 8, 1);
		let mut buf = Buffer::empty(area);
		bars(area, &mut buf, &f, Color::Gray);
		assert_eq!(
			(buf[(0, 0)].bg, buf[(2, 0)].bg, buf[(3, 0)].bg),
			(Color::Gray, Color::Reset, Color::Gray)
		);
	}

	#[test]
	fn segments_over_time() {
		let (g, w, n) = (Color::Green, Color::Yellow, Color::Gray);
		let segs = [(0, 500, n), (500, 1000, g)];
		assert_eq!(render(4, 1, |a, b| segments(a, b, &segs, 0, 1000)), ["████"]);
		let area = Rect::new(0, 0, 4, 1);
		let mut buf = Buffer::empty(area);
		segments(area, &mut buf, &[(0, 300, n), (300, 1000, g)], 0, 1000);
		// 1.2 cells of grey: a cell of it, then a quarter of the next (to the nearest eighth).
		assert_eq!(text(&buf), ["█▎██"]);
		assert_eq!((buf[(0, 0)].fg, buf[(1, 0)].fg, buf[(1, 0)].bg, buf[(3, 0)].fg), (n, n, g, g));
		// A moment on battery in a long day on line: half a cell, over the line.
		let mut buf = Buffer::empty(area);
		segments(
			area,
			&mut buf,
			&[(0, 600_000, g), (600_000, 600_001, w), (600_001, 1_000_000, g)],
			0,
			1_000_000,
		);
		let cells: Vec<(String, Color, Color)> = (0..4)
			.map(|x| (buf[(x, 0)].symbol().to_string(), buf[(x, 0)].fg, buf[(x, 0)].bg))
			.collect();
		assert_eq!(cells[2], ("▋".into(), w, g));
		assert_eq!(cells[3], ("█".into(), g, Color::Reset));
		// Nothing known before the first segment: left empty.
		assert_eq!(render(4, 1, |a, b| segments(a, b, &[(500, 1000, g)], 0, 1000)), ["  ██"]);
	}

	#[test]
	fn a_cell_of_three_runs_keeps_the_widened_one() {
		let (a, b) = (Color::Green, Color::Yellow);
		let cell = [
			Some((a, false)),
			Some((a, false)),
			Some((b, true)),
			Some((b, true)),
			Some((b, true)),
			Some((b, true)),
			Some((a, false)),
			Some((a, false)),
		];
		assert_eq!(two_runs(&cell), [(Some(b), 6), (Some(a), 2)]);
	}
}
