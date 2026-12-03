//! Where things fall on a chart and how its scale and time axis read: the web page's chartmath.js,
//! the gaps of history.js and the stretches of timeline.js. Pure.
use super::Series;
use crate::format::tz::Zone;

/// Room above the highest point, so a line doesn't run along the top.
pub const HEADROOM: f64 = 1.15;
/// Rows the dashed grid divides a chart into.
pub const GRID_ROWS: u16 = 4;
/// A step this many times the usual one is a gap: no line across it.
pub const GAP_FACTOR: i64 = 3;
/// The usual step is the median of this many steps on either side.
const GAP_AROUND: usize = 5;
/// A graph's scale never goes under 1 unless its `floor` says so (graph.js).
const DEFAULT_FLOOR: f64 = 1.0;

const NICE_STEPS: [f64; 5] = [1.0, 2.0, 2.5, 5.0, 10.0];

/// 1, 2, 2.5, 5, 10…: the round figure at or above `v`, so the scale reads as a round number.
pub fn nice_ceiling(v: f64) -> f64 {
	if v.is_nan() || v <= 0.0 {
		return 1.0;
	}
	if !v.is_finite() {
		return f64::MAX;
	}
	let mut p = 1.0;
	while p * 10.0 <= v {
		p *= 10.0;
	}
	while p > v {
		p /= 10.0;
	}
	if p == 0.0 {
		return v;
	}
	NICE_STEPS.iter().map(|m| p * m).find(|&s| s >= v).unwrap_or(p * 10.0)
}

/// The next power of two at or above `v`: 512 KiB, 1 MiB, 2 MiB…
pub fn nice_binary(v: f64) -> f64 {
	let mut p = 1.0f64;
	while p < v && p.is_finite() {
		p *= 2.0;
	}
	if p.is_finite() { p } else { f64::MAX }
}

/// The value at a chart's top: `max` when the scale is fixed; otherwise the data's `top` with
/// headroom, never under `min_scale`, rounded up (`binary` for bytes).
pub fn chart_scale(top: f64, max: Option<f64>, min_scale: f64, binary: bool) -> f64 {
	if let Some(m) = max.filter(|m| m.is_finite() && *m > 0.0) {
		return m;
	}
	let wanted = (top * HEADROOM).max(min_scale);
	let scale = if binary { nice_binary(wanted) } else { nice_ceiling(wanted) };
	if scale.is_nan() || scale <= 0.0 {
		1.0
	} else {
		// Past what a float holds, the round figure above it is infinite.
		scale.min(f64::MAX)
	}
}

/// The value scale of a graph: the widget's fixed `min`/`max` when given, else grown to fit the
/// data, never below `floor` at the top, on round figures.
#[cfg(test)]
pub fn scale(series: &[Series], min: Option<f64>, max: Option<f64>, floor: Option<f64>) -> (f64, f64) {
	scale_with(series, i64::MIN, min, max, floor, false)
}

/// `scale` over the points from `from` on (the window drawn: the last point before it counts,
/// as its line enters from the edge), rounding up by powers of two where `binary` (a graph whose
/// first series is `bytes` or `rate`). `floor` defaults to 1, as the page's.
pub fn scale_with(series: &[Series], from: i64, min: Option<f64>, max: Option<f64>, floor: Option<f64>, binary: bool) -> (f64, f64) {
	let (mut top, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
	for s in series {
		let n = s.len();
		for i in first_visible(&s.t[..n], from)..n {
			if let Some(v) = s.at(i) {
				top = top.max(v);
				low = low.min(v);
			}
		}
	}
	if top == f64::NEG_INFINITY {
		(top, low) = (0.0, 0.0);
	}
	let bottom = match min.filter(|m| m.is_finite()) {
		Some(m) => m,
		// Below zero, the least of the data with headroom, round (chartmath.js `chartRange`).
		None if low < 0.0 => -nice_ceiling(-low * HEADROOM).min(f64::MAX),
		None => 0.0,
	};
	if let Some(m) = max.filter(|m| m.is_finite() && *m > bottom) {
		return (bottom, m);
	}
	let floor = floor.filter(|f| f.is_finite()).unwrap_or(DEFAULT_FLOOR);
	let hi = chart_scale(top, None, floor, binary);
	if hi > bottom {
		(bottom, hi)
	} else if bottom > 0.0 {
		// A top not above the bottom (a `min` over all the data): the next round number over it.
		(bottom, nice_ceiling(bottom * HEADROOM).min(f64::MAX))
	} else {
		(bottom, bottom + 1.0)
	}
}

/// The first point to draw from `from` on: the last one at or before it, so the line enters
/// from the edge.
pub fn first_visible(t: &[i64], from: i64) -> usize {
	t.partition_point(|&x| x <= from).saturating_sub(1)
}

/// The index of the time closest to `at` in the growing `t`; `None` when there are none.
pub fn nearest_index(t: &[i64], at: i64) -> Option<usize> {
	if t.is_empty() {
		return None;
	}
	let lo = t.partition_point(|&x| x < at).min(t.len() - 1);
	if lo > 0 && at.abs_diff(t[lo - 1]) <= t[lo].abs_diff(at) {
		Some(lo - 1)
	} else {
		Some(lo)
	}
}

/// For each point, the longest step to it from the one before that is no gap: `GAP_FACTOR` times
/// the usual step around it (the median of the steps on either side), never less than
/// `hint_ms`'s. Around, not over the whole graph: the service's history comes at two steps and
/// the stream's points soon outnumber the older ones (the page's G107). The first: no limit.
pub fn gaps_ms(t: &[i64], hint_ms: i64) -> Vec<i64> {
	if t.is_empty() {
		return Vec::new();
	}
	let steps: Vec<i64> = t.windows(2).map(|w| w[1].saturating_sub(w[0])).collect();
	let mut out = Vec::with_capacity(t.len());
	out.push(i64::MAX);
	let mut around = Vec::with_capacity(2 * GAP_AROUND + 1);
	for k in 0..steps.len() {
		around.clear();
		around.extend_from_slice(&steps[k.saturating_sub(GAP_AROUND)..(k + GAP_AROUND + 1).min(steps.len())]);
		around.sort_unstable();
		out.push(GAP_FACTOR.saturating_mul(around[(around.len() - 1) / 2].max(hint_ms)));
	}
	out
}

/// Where the labels of an axis `width` wide go: each centred on its x, kept inside the axis; one
/// that would come closer than `gap` to the one before is left out, as is one wider than the
/// axis. Each shown label's index and left edge.
pub fn axis_labels(xs: &[f64], widths: &[f64], width: f64, gap: f64) -> Vec<(usize, f64)> {
	let mut out = Vec::new();
	let mut right = f64::NEG_INFINITY;
	for (i, (&x, &w)) in xs.iter().zip(widths).enumerate() {
		if !x.is_finite() || w > width {
			continue;
		}
		let left = (x - w / 2.0).max(0.0).min((width - w).max(0.0));
		if left < right + gap {
			continue;
		}
		out.push((i, left));
		right = left + w;
	}
	out
}

/// A segment of a timeline as drawn, from `x0` to `x1` on the bar; `widened` when drawn wider
/// than its time, to be seen at all. `index` is its place in the segments given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
	pub x0: f64,
	pub x1: f64,
	pub index: usize,
	pub widened: bool,
}

/// `segments` (`from`, `to` in Unix ms) on a bar `width` wide from `start` to `end`: each clipped
/// to it, those outside it left out, each at least `min` wide around its middle and inside the bar.
pub fn stretches(segments: &[(i64, i64)], start: i64, end: i64, width: f64, min: f64) -> Vec<Stretch> {
	if end <= start || width.is_nan() || width <= 0.0 {
		return Vec::new();
	}
	let span = (i128::from(end) - i128::from(start)) as f64;
	let at = |t: i64| (i128::from(t) - i128::from(start)) as f64 / span * width;
	let mut out = Vec::new();
	for (index, &(from, to)) in segments.iter().enumerate() {
		let (from, to) = (from.max(start), to.min(end));
		if to <= from {
			continue;
		}
		let (x0, x1) = (at(from), at(to));
		if x1 - x0 >= min {
			out.push(Stretch {
				x0,
				x1,
				index,
				widened: false,
			});
			continue;
		}
		let w = min.min(width);
		let left = ((x0 + x1) / 2.0 - w / 2.0).max(0.0).min(width - w);
		out.push(Stretch {
			x0: left,
			x1: left + w,
			index,
			widened: true,
		});
	}
	out
}

/// The stretch under `x`: a widened one first, as it is drawn on top.
pub fn stretch_at(all: &[Stretch], x: f64) -> Option<usize> {
	let under = |s: &Stretch| x >= s.x0 && x <= s.x1;
	all.iter()
		.position(|s| s.widened && under(s))
		.or_else(|| all.iter().position(under))
}

/// How long each state lasts from `start` to `end` (ms), summed by state, in the order they
/// first come: a timeline's legend.
pub fn time_in<'a>(segments: &[(i64, i64, &'a str)], start: i64, end: i64) -> Vec<(&'a str, i64)> {
	let mut out: Vec<(&str, i64)> = Vec::new();
	for &(from, to, state) in segments {
		let d = to.min(end).saturating_sub(from.max(start));
		if d <= 0 {
			continue;
		}
		match out.iter_mut().find(|(s, _)| *s == state) {
			Some(e) => e.1 = e.1.saturating_add(d),
			None => out.push((state, d)),
		}
	}
	out
}

/// Each `known` state's share of the time something was known, in percent (`format::share`
/// writes it, whole or `<1%`); none where nothing was known.
pub fn shares<'a>(totals: &[(&'a str, i64)], known: &[&str]) -> Vec<(&'a str, f64)> {
	let counted: Vec<(&str, i64)> = totals.iter().copied().filter(|(s, ms)| known.contains(s) && *ms > 0).collect();
	let sum: f64 = counted.iter().map(|&(_, ms)| ms as f64).sum();
	if sum <= 0.0 {
		return Vec::new();
	}
	counted.into_iter().map(|(s, ms)| (s, ms as f64 * 100.0 / sum)).collect()
}

// ---- time axes ---------------------------------------------------------------------------------

/// How a time axis's labels read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickUnit {
	/// `14:00`
	Time,
	/// `30 Nov`
	Day,
	/// `Nov`
	Month,
	/// `2026`
	Year,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
	Minute,
	Hour,
	Day,
	Week,
	Month,
	Year,
}

/// Steps between labels: n of a unit, each label at a round local moment of it.
const TICK_STEPS: [(Step, i64, TickUnit); 23] = [
	(Step::Minute, 1, TickUnit::Time),
	(Step::Minute, 2, TickUnit::Time),
	(Step::Minute, 5, TickUnit::Time),
	(Step::Minute, 10, TickUnit::Time),
	(Step::Minute, 15, TickUnit::Time),
	(Step::Minute, 30, TickUnit::Time),
	(Step::Hour, 1, TickUnit::Time),
	(Step::Hour, 2, TickUnit::Time),
	(Step::Hour, 3, TickUnit::Time),
	(Step::Hour, 6, TickUnit::Time),
	(Step::Hour, 12, TickUnit::Time),
	(Step::Day, 1, TickUnit::Day),
	(Step::Day, 2, TickUnit::Day),
	(Step::Week, 1, TickUnit::Day),
	(Step::Week, 2, TickUnit::Day),
	(Step::Month, 1, TickUnit::Month),
	(Step::Month, 2, TickUnit::Month),
	(Step::Month, 3, TickUnit::Month),
	(Step::Month, 6, TickUnit::Month),
	(Step::Year, 1, TickUnit::Year),
	(Step::Year, 2, TickUnit::Year),
	(Step::Year, 5, TickUnit::Year),
	(Step::Year, 10, TickUnit::Year),
];

/// 1970-01-05, the epoch's first Monday, as a day of the epoch.
const FIRST_MONDAY: i64 = 4;

/// The round local moment of a step at or before `ms`.
fn first_tick(zone: &Zone, step: Step, n: i64, ms: i64) -> i64 {
	let l = zone.to_local(ms);
	let (y, mo, d) = (i64::from(l.year), i64::from(l.month), i64::from(l.day));
	let (h, mi) = (i64::from(l.hour), i64::from(l.minute));
	let epoch_day = crate::format::days_from_civil(y, mo, d);
	match step {
		Step::Minute => zone.unix_ms(y, mo, d, h, mi - mi % n),
		Step::Hour => zone.unix_ms(y, mo, d, h - h % n, 0),
		Step::Day => zone.unix_ms(y, mo, d - epoch_day.rem_euclid(n), 0, 0),
		Step::Week => {
			let back = (i64::from(l.weekday) - 1).rem_euclid(7);
			let weeks = (epoch_day - back - FIRST_MONDAY).div_euclid(7);
			zone.unix_ms(y, mo, d - back - 7 * weeks.rem_euclid(n), 0, 0)
		}
		Step::Month => zone.unix_ms(y, mo - (mo - 1) % n, 1, 0, 0),
		Step::Year => zone.unix_ms(y - y.rem_euclid(n), 1, 1, 0, 0),
	}
}

/// `ms` a step later: minutes as they pass, hours and longer by the local clock and calendar (so
/// 6-hour steps stay on 00, 06, 12 and 18 across a change of summer time).
fn plus(zone: &Zone, step: Step, n: i64, ms: i64) -> i64 {
	let l = zone.to_local(ms);
	let (y, mo, d) = (i64::from(l.year), i64::from(l.month), i64::from(l.day));
	match step {
		Step::Minute => ms.saturating_add(n * 60_000),
		Step::Hour => zone.unix_ms(y, mo, d, i64::from(l.hour) + n, 0),
		Step::Day => zone.unix_ms(y, mo, d + n, 0, 0),
		Step::Week => zone.unix_ms(y, mo, d + 7 * n, 0, 0),
		Step::Month => zone.unix_ms(y, mo + n, 1, 0, 0),
		Step::Year => zone.unix_ms(y + n, 1, 1, 0, 0),
	}
}

/// The labels of a time axis from `start` to `end` (Unix ms), at most `most` of them: at round
/// moments of the local clock (every 6 hours from midnight, each Monday, each first of a month),
/// the shortest step that keeps to `most`. None when `most` is 0 or the axis spans nothing.
pub fn tick_times(zone: &Zone, start: i64, end: i64, most: usize) -> (TickUnit, Vec<i64>) {
	if most < 1 || end <= start {
		return (TickUnit::Time, Vec::new());
	}
	'steps: for (step, n, unit) in TICK_STEPS {
		let mut at = first_tick(zone, step, n, start);
		let mut times = Vec::new();
		for _ in 0..100_000 {
			if at > end {
				return (unit, times);
			}
			if at >= start {
				if times.len() == most {
					continue 'steps;
				}
				times.push(at);
			}
			let next = plus(zone, step, n, at);
			if next <= at {
				// Past what a clock reads (or a zone gone wrong): no axis rather than a loop.
				break 'steps;
			}
			at = next;
		}
	}
	(TickUnit::Time, Vec::new())
}

#[cfg(test)]
mod tests {
	use super::*;
	use ratatui::style::Color;

	/// The cases the page and the app are tested on (fixtures/chart-range.json).
	#[test]
	fn the_value_scale_as_the_page_and_the_app_work_it_out() {
		let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/chart-range.json");
		let cases: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json");
		for c in cases.as_array().expect("cases") {
			let v: Vec<Option<f64>> = c["data"].as_array().expect("data").iter().map(|x| x.as_f64()).collect();
			let t: Vec<i64> = (0..v.len() as i64).collect();
			let series = [Series {
				t: &t,
				v: &v,
				color: Color::Reset,
			}];
			let got = scale_with(
				&series,
				i64::MIN,
				c["min"].as_f64(),
				c["max"].as_f64(),
				c["floor"].as_f64(),
				c["binary"].as_bool().expect("binary"),
			);
			assert_eq!(
				vec![got.0, got.1],
				c["range"]
					.as_array()
					.expect("range")
					.iter()
					.filter_map(|x| x.as_f64())
					.collect::<Vec<_>>(),
				"{c}"
			);
		}
	}

	#[test]
	fn round_scales() {
		assert_eq!(nice_ceiling(7.0), 10.0);
		assert_eq!(nice_ceiling(1.7), 2.0);
		assert_eq!(nice_ceiling(2.2), 2.5);
		assert_eq!(nice_ceiling(0.0), 1.0);
		assert_eq!(nice_ceiling(f64::NAN), 1.0);
		assert_eq!(nice_ceiling(0.0034), 0.005);
		assert_eq!(nice_binary(700_000.0), 1_048_576.0);
		assert_eq!(chart_scale(50.0, Some(100.0), 1.0, false), 100.0);
		assert_eq!(chart_scale(80.0, None, 1.0, false), 100.0);
		assert_eq!(chart_scale(0.0, None, 65536.0, true), 65536.0);
		assert_eq!(chart_scale(0.0, Some(0.0), 1.0, false), 1.0);
	}

	#[test]
	fn a_graphs_scale() {
		let t = [0, 1000, 2000, 3000];
		let v = [Some(10.0), None, Some(40.0), Some(f64::NAN)];
		let w = [Some(80.0), Some(5.0), None, None];
		let s = [
			Series {
				t: &t,
				v: &v,
				color: Color::Red,
			},
			Series {
				t: &t,
				v: &w,
				color: Color::Red,
			},
		];
		assert_eq!(scale(&s, None, None, None), (0.0, 100.0));
		assert_eq!(scale(&s, None, Some(50.0), None), (0.0, 50.0));
		assert_eq!(scale(&s[..1], None, None, None), (0.0, 50.0));
		assert_eq!(scale(&s[..1], None, None, Some(100.0)), (0.0, 100.0));
		assert_eq!(scale(&s, Some(20.0), None, None), (20.0, 100.0));
		// From 1500 on: the point at 1000 enters from the edge, 80 at 0 is out.
		assert_eq!(scale_with(&s, 1500, None, None, None, false), (0.0, 50.0));
		assert_eq!(scale_with(&s[..1], 0, None, None, Some(1.0), true), (0.0, 64.0));
		assert_eq!(scale(&[], None, None, None), (0.0, 1.0));
		let neg = [Some(-30.0), Some(10.0)];
		assert_eq!(
			scale(
				&[Series {
					t: &t[..2],
					v: &neg,
					color: Color::Red
				}],
				None,
				None,
				None
			),
			(-50.0, 20.0)
		);
		// A fixed max at or under the bottom can't be divided by: the data's scale above it.
		assert_eq!(scale(&s, Some(50.0), Some(10.0), None), (50.0, 100.0));
	}

	#[test]
	fn nearest_and_first_visible_points() {
		let t = [0, 10, 20, 30];
		assert_eq!(nearest_index(&t, 14), Some(1));
		assert_eq!(nearest_index(&t, 16), Some(2));
		assert_eq!(nearest_index(&t, 99), Some(3));
		assert_eq!(nearest_index(&[], 5), None);
		assert_eq!(first_visible(&t, 15), 1);
		assert_eq!(first_visible(&t, -5), 0);
		assert_eq!(first_visible(&t, 30), 3);
	}

	#[test]
	fn gaps_by_the_steps_around() {
		let t: Vec<i64> = (0..100).map(|i| i * 1000).collect();
		let g = gaps_ms(&t, 1000);
		assert_eq!(g.len(), t.len());
		assert_eq!(g[0], i64::MAX);
		assert!(g[1..].iter().all(|&g| g == 3000));
		// The page's G107: the history at 10 s with a 2-minute hole, then 1 s, then the stream's.
		let mut t = Vec::new();
		let mut x = 0;
		while x < 300_000 {
			if !(100_000..220_000).contains(&x) {
				t.push(x);
			}
			x += 10_000;
		}
		t.extend((300_000..=600_000).step_by(1000));
		t.extend((601_000..=900_000).step_by(1000));
		let g = gaps_ms(&t, 1000);
		let breaks: Vec<(i64, i64)> = (1..t.len()).filter(|&i| t[i] - t[i - 1] > g[i]).map(|i| (t[i - 1], t[i])).collect();
		assert_eq!(breaks, [(90_000, 220_000)]);
		// A hole among the stream's points, and one point alone between two holes.
		let live = [0, 1000, 2000, 3000, 63_000, 64_000, 65_000, 200_000, 400_000, 401_000, 402_000];
		let g = gaps_ms(&live, 1000);
		let cut: Vec<i64> = (1..live.len()).filter(|&i| live[i] - live[i - 1] > g[i]).map(|i| live[i]).collect();
		assert_eq!(cut, [63_000, 200_000, 400_000]);
		assert!(gaps_ms(&[], 1000).is_empty());
	}

	#[test]
	fn axis_labels_that_would_touch_are_left_out() {
		assert_eq!(
			axis_labels(&[10.0, 20.0, 100.0], &[30.0, 30.0, 30.0], 200.0, 4.0),
			[(0, 0.0), (2, 85.0)]
		);
		assert_eq!(axis_labels(&[10.0], &[30.0], 20.0, 4.0), []);
	}

	#[test]
	fn stretches_clipped_and_widened() {
		let segs = [(0, 1000), (1000, 1001), (1001, 2000), (3000, 4000)];
		let all = stretches(&segs, 0, 2000, 200.0, 4.0);
		assert_eq!(all.len(), 3);
		assert!(all[1].widened);
		assert_eq!(all[1].x1 - all[1].x0, 4.0);
		assert_eq!(all[1].index, 1);
		assert_eq!(stretch_at(&all, 100.0), Some(1));
		assert_eq!(stretch_at(&all, 10.0), Some(0));
		assert_eq!(stretch_at(&all, 500.0), None);
		assert!(stretches(&segs, 5, 5, 200.0, 4.0).is_empty());
		assert!(stretches(&segs, 0, 2000, 0.0, 4.0).is_empty());
	}

	#[test]
	fn time_in_each_state_and_shares_of_the_known() {
		let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/0.7/stream-ups.json")).unwrap();
		let data: serde_json::Value = serde_json::from_str(&text).unwrap();
		let segs: Vec<(i64, i64, &str)> = data["widgets"]["ups.eco/power"]["segments"]
			.as_array()
			.unwrap()
			.iter()
			.map(|s| (s["from"].as_i64().unwrap(), s["to"].as_i64().unwrap(), s["state"].as_str().unwrap()))
			.collect();
		let end = data["t"].as_i64().unwrap();
		let totals = time_in(&segs, end - 86_400_000, end);
		assert_eq!(totals.iter().map(|t| t.1).sum::<i64>(), 86_400_000);
		assert_eq!(
			totals.iter().find(|t| t.0 == "battery").map(|t| t.1),
			Some(1_700_000_000_123 - 1_699_999_280_000)
		);
		let known = ["line", "battery"];
		let min = 60_000;
		let s = shares(&[("line", 96 * min), ("battery", 4 * min), ("none", 20 * min)], &known);
		assert_eq!(
			s.iter().map(|&(k, p)| (k, crate::format::share(p))).collect::<Vec<_>>(),
			[("line", "96%".into()), ("battery", "4%".into())]
		);
		let s = shares(&[("line", 999_000), ("battery", 1_000)], &known);
		assert_eq!(s.iter().map(|&(_, p)| crate::format::share(p)).collect::<Vec<_>>(), ["100%", "<1%"]);
		let s = shares(&[("line", 1), ("battery", 2)], &known);
		assert_eq!(s.iter().map(|&(_, p)| crate::format::share(p)).collect::<Vec<_>>(), ["33%", "67%"]);
		assert!(shares(&[("none", 5)], &known).is_empty());
	}

	#[test]
	fn time_ticks_at_round_moments_no_more_than_asked() {
		let utc = Zone::utc();
		let start = 1_795_082_580_000; // 2026-11-19 10:03 UTC
		let (unit, times) = tick_times(&utc, start, start + 3_600_000, 6);
		assert_eq!(unit, TickUnit::Time);
		let minutes: Vec<u8> = times.iter().map(|&t| utc.to_local(t).minute).collect();
		assert_eq!(minutes, [10, 20, 30, 40, 50, 0]);
		let (unit, week) = tick_times(&utc, 1_793_491_200_000, 1_795_996_800_000, 5); // November 2026
		assert_eq!(unit, TickUnit::Day);
		assert!(!week.is_empty() && week.iter().all(|&t| utc.to_local(t).weekday == 1));
		assert!(tick_times(&utc, 5, 5, 4).1.is_empty());
		assert!(tick_times(&utc, 0, 10, 0).1.is_empty());
		// Local midnights and 6-hour steps in a zone with summer time, across its change.
		let kyiv = Zone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
		let (unit, times) = tick_times(&kyiv, 1_792_800_000_000, 1_792_800_000_000 + 2 * 86_400_000, 8);
		assert_eq!(unit, TickUnit::Time);
		assert!(
			times
				.iter()
				.all(|&t| kyiv.to_local(t).hour.is_multiple_of(6) && kyiv.to_local(t).minute == 0),
			"{times:?}"
		);
		let (unit, months) = tick_times(&kyiv, 1_767_225_600_000, 1_767_225_600_000 + 365 * 86_400_000, 12);
		assert_eq!(unit, TickUnit::Month);
		assert!(months.iter().all(|&t| kyiv.to_local(t).day == 1 && kyiv.to_local(t).hour == 0));
	}
}
