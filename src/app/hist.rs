//! A graph's (or a spark's) points as this client keeps them, from the stream: the first line of a
//! dashboard's `history` replaces them, each line's values are appended at its time, and what
//! falls out of the window (the graph's range) is dropped, keeping one point before it so a line
//! still enters from the edge. As the page's history.js (`Hist`).
use crate::proto::HistEntry;

/// Only a memory guard: two hours at a point a second. The window decides what stays.
pub const MAX_POINTS: usize = 7200;
/// A step this many times the usual one is a gap: no line across it.
pub const GAP_FACTOR: i64 = 3;
const MIN_WINDOW_MS: i64 = 10_000;

#[derive(Debug, Clone)]
pub struct Hist {
	/// Times, Unix ms, oldest first.
	pub t: Vec<i64>,
	/// One array per series, `None` where a value was missing.
	pub v: Vec<Vec<Option<f64>>>,
	/// How far back it reaches, ms.
	pub window_ms: i64,
	/// How often points come (the interval), ms.
	pub step_hint_ms: i64,
}

impl Hist {
	pub fn new(series: usize, window_ms: i64, step_hint_ms: i64) -> Hist {
		Hist {
			t: Vec::new(),
			v: vec![Vec::new(); series.max(1)],
			window_ms: window_ms.max(MIN_WINDOW_MS),
			step_hint_ms,
		}
	}

	pub fn series(&self) -> usize {
		self.v.len()
	}

	pub fn last_time(&self) -> Option<i64> {
		self.t.last().copied()
	}

	pub fn set_window(&mut self, ms: i64) {
		self.window_ms = ms.max(MIN_WINDOW_MS);
		self.prune();
	}

	pub fn clear(&mut self) {
		self.t.clear();
		for s in &mut self.v {
			s.clear();
		}
	}

	/// The service's record replaces this one: it also covers the time nobody was watching.
	pub fn replace(&mut self, entry: &HistEntry) {
		self.clear();
		for (i, &t) in entry.t.iter().enumerate() {
			if self.last_time().is_some_and(|last| t <= last) {
				continue;
			}
			let values: Vec<Option<f64>> = (0..self.series())
				.map(|k| entry.v.get(k).and_then(|s| s.get(i)).copied().flatten())
				.collect();
			self.push(t, &values);
		}
		self.prune();
	}

	/// Adds `values` at `t`, newer than the last point; false for a time already there. A clock
	/// turned back by more than the whole window starts over.
	pub fn append(&mut self, t: i64, values: &[Option<f64>]) -> bool {
		if let Some(last) = self.last_time()
			&& t <= last
		{
			if t >= last.saturating_sub(self.window_ms) {
				return false;
			}
			self.clear();
		}
		self.push(t, values);
		self.prune();
		true
	}

	/// Adds `values` at `t` only once `step_ms` has passed since the newest point: a stream's points
	/// joining a long range's buckets.
	pub fn append_every(&mut self, t: i64, values: &[Option<f64>], step_ms: i64) -> bool {
		if self.last_time().is_some_and(|last| t.saturating_sub(last) < step_ms) {
			return false;
		}
		self.append(t, values)
	}

	/// A data line's points: its `history` when it has one, and its own `values` at `t` where that
	/// doesn't reach so far, so the newest point is never left out.
	pub fn take(&mut self, t: i64, values: &[Option<f64>], history: Option<&HistEntry>) {
		match history {
			None => {
				self.append(t, values);
			}
			Some(h) => {
				self.replace(h);
				if self.last_time().is_none_or(|last| t > last) {
					self.append(t, values);
				}
			}
		}
	}

	/// The values of series `k`, with gaps where the step from the point before is more than
	/// GAP_FACTOR usual steps: what a chart draws (it never draws a line across a gap).
	pub fn gapped(&self, k: usize) -> Vec<Option<f64>> {
		let Some(series) = self.v.get(k) else { return Vec::new() };
		let gaps = self.gaps();
		let mut out = Vec::with_capacity(series.len() + 4);
		for (i, &v) in series.iter().enumerate() {
			if gaps.get(i).copied().unwrap_or(false) {
				out.push(None);
			}
			out.push(v);
		}
		out
	}

	/// The times to go with `gapped` (a gap is a point of its own, between the two it separates).
	pub fn gapped_times(&self) -> Vec<i64> {
		let gaps = self.gaps();
		let mut out = Vec::with_capacity(self.t.len() + 4);
		for (i, &t) in self.t.iter().enumerate() {
			if gaps.get(i).copied().unwrap_or(false) {
				out.push(self.t[i - 1] + t.saturating_sub(self.t[i - 1]) / 2);
			}
			out.push(t);
		}
		out
	}

	/// For each point, whether the step to it from the one before is a gap: more than GAP_FACTOR
	/// times the usual step around it (the median of GAP_AROUND steps on either side), never less
	/// than the hint's. Around, not over the whole graph: the service's history comes at two steps
	/// (a second for its last minutes, ten before them), and one usual step for all of it made
	/// every step of the older part a gap.
	fn gaps(&self) -> Vec<bool> {
		const GAP_AROUND: usize = 5;
		let steps: Vec<i64> = self.t.windows(2).map(|w| w[1].saturating_sub(w[0])).collect();
		let mut out = vec![false; self.t.len()];
		for (k, &step) in steps.iter().enumerate() {
			let mut around: Vec<i64> = steps[k.saturating_sub(GAP_AROUND)..(k + GAP_AROUND + 1).min(steps.len())].to_vec();
			around.sort_unstable();
			let usual = around[(around.len() - 1) / 2];
			out[k + 1] = step > usual.max(self.step_hint_ms).saturating_mul(GAP_FACTOR);
		}
		out
	}

	fn push(&mut self, t: i64, values: &[Option<f64>]) {
		if self.t.len() >= MAX_POINTS {
			self.t.remove(0);
			for s in &mut self.v {
				if !s.is_empty() {
					s.remove(0);
				}
			}
		}
		self.t.push(t);
		for (k, s) in self.v.iter_mut().enumerate() {
			s.push(values.get(k).copied().flatten().filter(|x| x.is_finite()));
		}
	}

	/// Drops what fell out of the window, keeping one point before it.
	fn prune(&mut self) {
		let Some(last) = self.last_time() else { return };
		let from = last.saturating_sub(self.window_ms);
		let mut drop = 0;
		while self.t.len() - drop > 1 && self.t[drop + 1] <= from {
			drop += 1;
		}
		if drop > 0 {
			self.t.drain(..drop);
			for s in &mut self.v {
				s.drain(..drop.min(s.len()));
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn history_then_each_line() {
		let mut h = Hist::new(2, 60_000, 1000);
		let entry = HistEntry {
			t: vec![1000, 2000],
			v: vec![vec![Some(1.0), None], vec![Some(3.0), Some(4.0)]],
		};
		h.take(2000, &[Some(9.0), Some(9.0)], Some(&entry));
		assert_eq!(h.t, vec![1000, 2000]);
		assert_eq!(h.v[0], vec![Some(1.0), None]);
		h.take(3000, &[Some(5.0), None], None);
		assert_eq!(h.t, vec![1000, 2000, 3000]);
		assert!(!h.append(3000, &[Some(1.0)]));
		// What falls out of the window goes, one point before it kept.
		h.append(70_000, &[Some(1.0), Some(1.0)]);
		assert_eq!(h.t, vec![3000, 70_000]);
		// A clock turned back by more than the window starts over.
		h.append(1, &[Some(2.0), Some(2.0)]);
		assert_eq!(h.t, vec![1]);
	}

	#[test]
	fn a_long_pause_is_a_gap() {
		let mut h = Hist::new(1, 600_000, 1000);
		for t in [1000, 2000, 3000, 4000, 30_000, 31_000] {
			h.append(t, &[Some(t as f64)]);
		}
		assert_eq!(h.gapped(0).len(), 7);
		assert_eq!(h.gapped(0)[4], None);
		assert_eq!(h.gapped_times().len(), 7);
		assert!(h.append_every(32_000, &[Some(1.0)], 500));
		assert!(!h.append_every(32_400, &[Some(1.0)], 500));
	}

	#[test]
	fn times_no_service_sends_break_nothing() {
		let mut h = Hist::new(1, i64::MAX, i64::MAX);
		let entry = HistEntry {
			t: vec![i64::MIN + 1, -9_000_000_000_000_000_000, 0, 9_000_000_000_000_000_000],
			v: vec![vec![Some(1.0); 4]],
		};
		h.take(i64::MAX, &[Some(1.0)], Some(&entry));
		assert_eq!(h.gapped(0).len(), h.gapped_times().len());
		h.append_every(i64::MAX - 1, &[None], i64::MAX);
		h.append(i64::MIN, &[None]);
		h.set_window(1);
		assert_eq!(h.gapped(0).len(), h.gapped_times().len());
	}
}
