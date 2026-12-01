//! How a table's columns share a card's width: each column but the one that grows as wide as what
//! it holds (a figure as wide as the longest its format writes, so it doesn't move as values
//! change), the one that grows the room left. Where that leaves the names too little, the table
//! gives up, in turn: the wide gaps, half of each bar, the room of words past a few letters, the
//! bars, and then whole columns, the least important first (the last, but never the one ordered
//! by, nor before a bar). A dropped column is told in a row's details instead.

/// One column, as the fitting sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Want {
	/// Cells for its text (the figure of a bar column, without its bar).
	pub text: u16,
	/// It holds words, which may be cut down to `WORDS_LEAST`.
	pub words: bool,
	/// It takes the room left.
	pub grow: bool,
	/// It draws a bar after its figure.
	pub bar: bool,
	/// Kept the longest when room is short: higher is kept longer.
	pub keep: u16,
}

/// What the fitting gave each column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fit {
	/// Cells of each column's text; 0 for one dropped.
	pub widths: Vec<u16>,
	/// Cells of a bar column's bar (after its text and a space); 0 for none.
	pub bar: u16,
	/// Cells between columns.
	pub gap: u16,
}

impl Fit {
	/// Whether column `i` is shown.
	pub fn shown(&self, i: usize) -> bool {
		self.widths.get(i).is_some_and(|w| *w > 0)
	}

	/// Where each column starts, from 0, and how wide it is with its bar; none for one dropped.
	pub fn spans(&self, wants: &[Want]) -> Vec<Option<(u16, u16)>> {
		let mut at = 0;
		let mut out = Vec::new();
		for (i, w) in self.widths.iter().enumerate() {
			if *w == 0 {
				out.push(None);
				continue;
			}
			let bar = if wants.get(i).is_some_and(|c| c.bar) && self.bar > 0 {
				self.bar + 1
			} else {
				0
			};
			out.push(Some((at, w + bar)));
			at += w + bar + self.gap;
		}
		out
	}
}

/// A bar's cells, while there is room.
pub const BAR: u16 = 8;
/// A bar's cells where room is short.
const BAR_SHORT: u16 = 4;
/// The names keep at least this many cells (or all of theirs, when shorter).
const NAME_LEAST: u16 = 14;
/// A column of words cut down no further than this.
const WORDS_LEAST: u16 = 8;

/// The ways of giving room up, the least first: (gap, bar, words cut down).
const LADDER: [(u16, u16, bool); 5] = [
	(2, BAR, false),
	(1, BAR, false),
	(1, BAR_SHORT, false),
	(1, BAR_SHORT, true),
	(1, 0, true),
];

/// The columns' widths in `width` cells.
pub fn fit(wants: &[Want], width: u16) -> Fit {
	let grow = wants.iter().position(|w| w.grow).unwrap_or(0);
	let has_bar = wants.iter().any(|w| w.bar);
	let name_least = wants.get(grow).map_or(0, |w| w.text.clamp(1, NAME_LEAST));
	let used = |widths: &[u16], bar: u16, gap: u16| -> u16 {
		let mut sum = 0u16;
		for (i, w) in widths.iter().enumerate() {
			if i == grow || *w == 0 {
				continue;
			}
			let b = if wants[i].bar && bar > 0 { bar.saturating_add(1) } else { 0 };
			sum = sum.saturating_add(*w).saturating_add(b).saturating_add(gap);
		}
		sum
	};
	// The columns the least kept first, each dropped in turn while the others don't fit however
	// they give room up; once one goes, the others get back what they gave.
	let mut order: Vec<usize> = (0..wants.len()).filter(|&i| i != grow).collect();
	order.sort_by_key(|&i| (wants[i].keep, usize::MAX - i));
	let mut dropped = 0;
	loop {
		for &(gap, bar, cut) in &LADDER {
			let bar = if has_bar { bar } else { 0 };
			let mut widths: Vec<u16> = wants
				.iter()
				.enumerate()
				.map(|(i, w)| match (order[..dropped].contains(&i), cut && w.words && i != grow) {
					(true, _) => 0,
					(false, true) => w.text.clamp(1, WORDS_LEAST),
					(false, false) => w.text.max(1),
				})
				.collect();
			let taken = used(&widths, bar, gap);
			if taken.saturating_add(name_least) <= width || (dropped == order.len() && (gap, bar, cut) == LADDER[4]) {
				if let Some(g) = widths.get_mut(grow) {
					*g = width.saturating_sub(taken).max(1);
				}
				return Fit { widths, bar, gap };
			}
		}
		dropped = (dropped + 1).min(order.len());
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn want(text: u16, keep: u16) -> Want {
		Want {
			text,
			words: false,
			grow: false,
			bar: false,
			keep,
		}
	}

	fn processes() -> Vec<Want> {
		vec![
			Want {
				grow: true,
				words: true,
				..want(20, 1000)
			},
			Want { bar: true, ..want(4, 900) },
			want(8, 50),
		]
	}

	#[test]
	fn the_name_takes_the_room_left() {
		let f = fit(&processes(), 100);
		assert_eq!(f.widths, vec![100 - (4 + 9 + 2) - (8 + 2), 4, 8]);
		assert_eq!(f.bar, BAR);
		assert_eq!(f.gap, 2);
		assert_eq!(f.spans(&processes()), vec![Some((0, 75)), Some((77, 13)), Some((92, 8))]);
	}

	#[test]
	fn short_of_room_it_gives_up_gaps_bars_then_columns() {
		// 14 for the name, 4 + 1 + 8 + 2 and 8 + 2 for the others: 39 fits all.
		assert_eq!(fit(&processes(), 39).widths, vec![14, 4, 8]);
		// One less: the gaps first.
		let f = fit(&processes(), 37);
		assert_eq!((f.gap, f.bar), (1, BAR));
		// Then half of the bar, then the bar.
		assert_eq!(fit(&processes(), 33).bar, BAR_SHORT);
		let f = fit(&processes(), 28);
		assert_eq!((f.bar, f.widths.clone()), (0, vec![14, 4, 8]));
		// Then memory, the least kept, and the bar gets back what room there is; the CPU last.
		let f = fit(&processes(), 26);
		assert_eq!((f.bar, f.widths.clone()), (BAR_SHORT, vec![16, 4, 0]));
		assert_eq!(fit(&processes(), 22).widths, vec![17, 4, 0]);
		assert_eq!(fit(&processes(), 10).widths, vec![10, 0, 0]);
	}

	#[test]
	fn words_are_cut_before_a_column_goes() {
		let wants = vec![
			Want {
				grow: true,
				words: true,
				..want(30, 1000)
			},
			Want {
				words: true,
				..want(20, 50)
			},
			want(4, 40),
		];
		// 14 for the name, the words cut to 8, 4, and two gaps of 1.
		let f = fit(&wants, 14 + 8 + 4 + 2);
		assert_eq!(f.widths, vec![14, 8, 4]);
	}
}
