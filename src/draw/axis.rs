//! A chart's axes: round local times under it, round values beside it.
use super::{math, range};
use crate::format::{self, tz::Zone};

/// Columns a time label wants for itself and the room around it: `14:00` and some air.
pub const TICK_SPACING: u16 = 12;
/// The least room between two labels.
const LABEL_GAP: f64 = 2.0;

/// Tick labels for a time axis `width` cells wide: `(column, label)`, never overlapping.
///
/// At round moments of the local clock, the shortest step that leaves each label about
/// `TICK_SPACING` columns: `14:10` every few minutes or hours (a midnight among them as its
/// day, `1 Dec`), `30 Nov` every day or week, `Nov` every month (January as its year), `2026`.
/// `column` is from the axis's left; each label is centred on its moment, kept inside the axis.
pub fn time_ticks(from: i64, to: i64, width: u16) -> Vec<(u16, String)> {
	time_ticks_in(Zone::local(), from, to, width)
}

/// `time_ticks` in a given zone.
pub fn time_ticks_in(zone: &Zone, from: i64, to: i64, width: u16) -> Vec<(u16, String)> {
	if width == 0 || to <= from {
		return Vec::new();
	}
	let most = usize::from((width / TICK_SPACING).max(1));
	let (unit, times) = math::tick_times(zone, from, to, most);
	let texts: Vec<String> = times.iter().map(|&t| label(zone, unit, t)).collect();
	let span = (i128::from(to) - i128::from(from)) as f64;
	let w = f64::from(width);
	let xs: Vec<f64> = times
		.iter()
		.map(|&t| (i128::from(t) - i128::from(from)) as f64 / span * w)
		.collect();
	let widths: Vec<f64> = texts.iter().map(|t| t.chars().count() as f64).collect();
	math::axis_labels(&xs, &widths, w, LABEL_GAP)
		.into_iter()
		.map(|(i, left)| (left.round() as u16, texts[i].clone()))
		.collect()
}

fn label(zone: &Zone, unit: math::TickUnit, t: i64) -> String {
	let l = zone.to_local(t);
	let day = || format!("{} {}", l.day, format::month_name(l.month));
	match unit {
		math::TickUnit::Time if l.hour == 0 && l.minute == 0 => day(),
		math::TickUnit::Time => format!("{:02}:{:02}", l.hour, l.minute),
		math::TickUnit::Day => day(),
		math::TickUnit::Month if l.month == 1 => l.year.to_string(),
		math::TickUnit::Month => format::month_name(l.month).to_string(),
		math::TickUnit::Year => l.year.to_string(),
	}
}

/// The rows of a value axis `height` rows tall beside a chart on the scale `y`, where its labels
/// go: `(row from the top, value)`, the top first. The top and the bottom, then the middle and
/// the quarters (the grid's lines: `grid` draws them) as room allows, a row apart at least;
/// a row is where `lines` draws that value.
pub fn value_ticks(y: (f64, f64), height: u16) -> Vec<(u16, f64)> {
	if height == 0 {
		return Vec::new();
	}
	let (lo, hi) = range(y);
	let rows = u32::from(math::GRID_ROWS);
	let dots = f64::from(height) * 4.0;
	let mut out: Vec<(u16, f64)> = Vec::new();
	// The top, the bottom, the middle, then the quarters.
	for k in [rows, 0, rows / 2, rows / 4, rows * 3 / 4] {
		let f = f64::from(k) / f64::from(rows);
		let row = (((1.0 - f) * (dots - 1.0)).round() / 4.0).floor() as u16;
		if out.iter().all(|&(r, _)| r.abs_diff(row) >= 2) {
			out.push((row, lo * (1.0 - f) + hi * f));
		}
	}
	out.sort_by_key(|&(r, _)| r);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn time_labels_round_and_apart() {
		let utc = Zone::utc();
		// 2026-11-19 10:03 UTC, ten minutes on 60 columns: every 2 minutes.
		let from = 1_795_082_580_000;
		let ticks = time_ticks_in(&utc, from, from + 600_000, 60);
		let labels: Vec<&str> = ticks.iter().map(|(_, s)| s.as_str()).collect();
		assert_eq!(labels, ["10:04", "10:06", "10:08", "10:10", "10:12"]);
		assert_eq!(ticks[0].0, 4);
		for w in ticks.windows(2) {
			assert!(w[1].0 >= w[0].0 + w[0].1.chars().count() as u16 + 2);
		}
		// A day on 80 columns: every 6 hours, midnight as its day.
		let day = time_ticks_in(&utc, from, from + 86_400_000, 80);
		let labels: Vec<&str> = day.iter().map(|(_, s)| s.as_str()).collect();
		assert_eq!(labels, ["12:00", "18:00", "20 Nov", "06:00"]);
		// A month: days; a year: months, January as its year.
		let month = time_ticks_in(&utc, 1_793_491_200_000, 1_795_996_800_000, 60);
		assert!(month.iter().all(|(_, s)| s.ends_with(" Nov")), "{month:?}");
		let year = time_ticks_in(&utc, 1_764_547_200_000, 1_764_547_200_000 + 365 * 86_400_000, 120);
		assert!(
			year.iter().any(|(_, s)| s == "2026") && year.iter().any(|(_, s)| s == "May"),
			"{year:?}"
		);
		// Too narrow for one: none.
		assert!(time_ticks_in(&utc, from, from + 600_000, 4).is_empty());
		assert_eq!(time_ticks_in(&utc, from, from + 600_000, 5).len(), 1);
	}

	#[test]
	fn value_rows() {
		assert_eq!(
			value_ticks((0.0, 100.0), 9),
			[(0, 100.0), (2, 75.0), (4, 50.0), (6, 25.0), (8, 0.0)]
		);
		assert_eq!(value_ticks((0.0, 100.0), 5), [(0, 100.0), (2, 50.0), (4, 0.0)]);
		assert_eq!(value_ticks((0.0, 100.0), 3), [(0, 100.0), (2, 0.0)]);
		assert_eq!(value_ticks((0.0, 100.0), 1), [(0, 100.0)]);
		assert!(value_ticks((0.0, 100.0), 0).is_empty());
	}
}
