//! The dashboards' grid, as the page and the app lay it out (web/js/layout.js): 4 columns, 2 on a
//! narrow terminal, 1 on a very narrow one, 8 on a very wide one. A widget is as wide as its span
//! (from `ui`, in columns of four): as it is on 4 columns and more (on 8, span 4 is half a row),
//! halved rounding up on fewer. One that doesn't fit beside the one before starts a row; a row the
//! widgets fill has the grid's columns, one they leave incomplete is shared evenly by them, so
//! every row runs from edge to edge. The Layout menu may ask for a count of columns: as far as the
//! width gives each its least, else half as many. Pure.

use crate::arrange::Columns;

/// The columns a span counts in (the service's), and the grid's on a terminal that isn't narrow.
pub const COLUMNS: u16 = 4;
/// The most columns a wide grid has.
pub const WIDE_COLUMNS: u16 = 8;
/// Narrower than this (cells), two columns: a quarter of 80 is the least a tile reads well in.
pub const NARROW: u16 = 80;
/// Narrower than this, one: two would leave a tile too narrow for a name and a figure.
pub const ONE_COLUMN: u16 = 40;
/// From this wide on, eight: a span of 1 is then 25 cells.
pub const WIDE: u16 = 200;
/// Cells between two widgets of a row.
pub const GAP: u16 = 1;
/// The least a column is wide (cells) for a count picked in the Layout menu: a quarter of 80, as
/// Auto has it. Narrower, the grid has half as many columns, as Auto would.
pub const COLUMN_MIN: u16 = NARROW / COLUMNS;

/// The columns for a grid `width` cells wide.
pub fn columns(width: u16) -> u16 {
	if width < ONE_COLUMN {
		1
	} else if width < NARROW {
		COLUMNS / 2
	} else if width >= WIDE {
		WIDE_COLUMNS
	} else {
		COLUMNS
	}
}

/// The columns for a grid `width` cells wide as the Layout menu's `pick` asks: Auto as the width
/// gives; a count where each column is at least `COLUMN_MIN` wide, else half as many, and so on.
pub fn columns_for(width: u16, pick: Columns) -> u16 {
	let Some(mut n) = pick.count() else {
		return columns(width);
	};
	while n > 1 && u32::from(width) < u32::from(n) * u32::from(COLUMN_MIN) {
		n /= 2;
	}
	n
}

/// A widget's `span` in a grid of `cols`: as it is where there are 4 or more, halved rounding up where fewer.
pub fn span(span: u16, cols: u16) -> u16 {
	let s = span.clamp(1, COLUMNS);
	if cols >= COLUMNS {
		return s;
	}
	((s * cols).div_ceil(COLUMNS)).clamp(1, cols.max(1))
}

/// A row of widgets: each cell `(index into spans, columns it takes)` of the row's `columns`: the
/// grid's where the widgets fill them, one each where they leave the row incomplete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
	pub cells: Vec<(usize, u16)>,
	pub columns: u16,
}

/// The widgets of `spans`, in order, row by row.
pub fn place(spans: &[u16], cols: u16) -> Vec<Line> {
	let mut rows: Vec<Vec<(usize, u16)>> = Vec::new();
	let mut used = cols;
	for (i, &raw) in spans.iter().enumerate() {
		let s = span(raw, cols);
		if used + s > cols {
			rows.push(Vec::new());
			used = 0;
		}
		if let Some(row) = rows.last_mut() {
			row.push((i, s));
		}
		used += s;
	}
	rows.into_iter()
		.map(|row| {
			if row.iter().map(|c| c.1).sum::<u16>() == cols {
				Line { cells: row, columns: cols }
			} else {
				let n = row.len() as u16;
				Line {
					cells: row.into_iter().map(|(i, _)| (i, 1)).collect(),
					columns: n,
				}
			}
		})
		.collect()
}

/// Where each cell of `line` goes across `width`: `(x, width)`, with GAP between cells. Columns
/// are shared as evenly as cells allow, the rounding spread along the row.
#[cfg(test)]
pub fn widths(line: &Line, width: u16) -> Vec<(u16, u16)> {
	widths_gap(line, width, GAP)
}

/// Where each cell of `line` goes across `width`: `(x, width)`, with `gap` cells between cells (GAP
/// but roomy). Columns are shared as evenly as cells allow, the rounding spread along the row.
pub fn widths_gap(line: &Line, width: u16, gap: u16) -> Vec<(u16, u16)> {
	let n = line.cells.len() as u32;
	let gaps = gap as u32 * n.saturating_sub(1);
	let room = (width as u32).saturating_sub(gaps);
	let cols = line.columns.max(1) as u32;
	let mut out = Vec::with_capacity(line.cells.len());
	let mut used_cols = 0u32;
	let mut x = 0u32;
	for (k, &(_, s)) in line.cells.iter().enumerate() {
		let start = room * used_cols / cols;
		used_cols += s as u32;
		let end = room * used_cols / cols;
		out.push((x as u16, (end - start) as u16));
		x += end - start;
		if (k as u32) + 1 < n {
			x += gap as u32;
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn line(columns: u16, cells: &[(usize, u16)]) -> Line {
		Line {
			cells: cells.to_vec(),
			columns,
		}
	}

	#[test]
	fn columns_by_width() {
		assert_eq!(columns(120), 4);
		assert_eq!(columns(80), 4);
		assert_eq!(columns(79), 2);
		assert_eq!(columns(40), 2);
		assert_eq!(columns(39), 1);
		assert_eq!(columns(200), 8);
	}

	#[test]
	fn columns_as_picked_where_they_fit_else_fewer() {
		// Auto: as the width gives.
		for w in [10, 39, 40, 79, 80, 120, 199, 200, 300] {
			assert_eq!(columns_for(w, Columns::Auto), columns(w), "{w}");
		}
		// A count where each column is 20 cells at least; narrower, half as many, as Auto would.
		assert_eq!(columns_for(300, Columns::One), 1);
		assert_eq!(columns_for(10, Columns::One), 1);
		assert_eq!(columns_for(120, Columns::Two), 2);
		assert_eq!(columns_for(40, Columns::Two), 2);
		assert_eq!(columns_for(39, Columns::Two), 1);
		assert_eq!(columns_for(250, Columns::Four), 4, "never more than picked");
		assert_eq!(columns_for(80, Columns::Four), 4);
		assert_eq!(columns_for(79, Columns::Four), 2);
		assert_eq!(columns_for(39, Columns::Four), 1);
		assert_eq!(columns_for(160, Columns::Eight), 8, "8 before Auto's 200");
		assert_eq!(columns_for(159, Columns::Eight), 4);
		assert_eq!(columns_for(120, Columns::Eight), 4);
		assert_eq!(columns_for(70, Columns::Eight), 2);
		assert_eq!(columns_for(20, Columns::Eight), 1);
		assert_eq!(columns_for(0, Columns::Eight), 1);
		// Every pick at every width: a count of the grid's, each at least its least where more than one.
		for pick in Columns::ALL {
			for w in 0..400u16 {
				let n = columns_for(w, pick);
				assert!([1, 2, 4, 8].contains(&n), "{pick:?} {w}");
				assert!(n == 1 || w >= n * COLUMN_MIN, "{pick:?} {w}");
				if let Some(asked) = pick.count() {
					assert!(n <= asked && (n == asked || w < asked * COLUMN_MIN), "{pick:?} {w}");
				}
			}
		}
	}

	#[test]
	fn a_wider_gap() {
		assert_eq!(widths_gap(&line(4, &[(0, 2), (1, 2)]), 82, 2), vec![(0, 40), (42, 40)]);
		assert_eq!(widths_gap(&line(1, &[(0, 1)]), 50, 2), vec![(0, 50)]);
	}

	#[test]
	fn a_span_as_it_is_on_four_halved_rounding_up_on_fewer() {
		assert_eq!(span(1, 4), 1);
		assert_eq!(span(3, 4), 3);
		assert_eq!(span(1, 2), 1);
		assert_eq!(span(2, 2), 1);
		assert_eq!(span(3, 2), 2);
		assert_eq!(span(4, 2), 2);
		assert_eq!(span(4, 1), 1);
		assert_eq!(span(9, 4), 4);
		assert_eq!(span(0, 4), 1);
		assert_eq!(span(1, 8), 1);
		assert_eq!(span(4, 8), 4);
		assert_eq!(span(9, 8), 4);
	}

	#[test]
	fn a_row_that_does_not_fit_starts_a_row() {
		assert_eq!(
			place(&[2, 2, 4, 1, 1, 2, 3, 1, 4], 4),
			vec![
				line(4, &[(0, 2), (1, 2)]),
				line(4, &[(2, 4)]),
				line(4, &[(3, 1), (4, 1), (5, 2)]),
				line(4, &[(6, 3), (7, 1)]),
				line(4, &[(8, 4)])
			]
		);
		assert_eq!(place(&[], 4), vec![]);
	}

	#[test]
	fn a_row_left_incomplete_is_shared_evenly() {
		assert_eq!(place(&[3, 2], 4), vec![line(1, &[(0, 1)]), line(1, &[(1, 1)])]);
		assert_eq!(place(&[1, 1], 4), vec![line(2, &[(0, 1), (1, 1)])]);
		assert_eq!(place(&[1, 2], 4), vec![line(2, &[(0, 1), (1, 1)])]);
		assert_eq!(place(&[1, 1, 1], 4), vec![line(3, &[(0, 1), (1, 1), (2, 1)])]);
		assert_eq!(place(&[2, 4], 4), vec![line(1, &[(0, 1)]), line(4, &[(1, 4)])]);
		assert_eq!(place(&[1, 4], 2), vec![line(1, &[(0, 1)]), line(2, &[(1, 2)])]);
		assert_eq!(
			place(&[2, 2, 2, 2, 4, 4], 8),
			vec![line(8, &[(0, 2), (1, 2), (2, 2), (3, 2)]), line(8, &[(4, 4), (5, 4)])]
		);
		assert_eq!(
			place(&[4, 2, 4, 4], 8),
			vec![line(2, &[(0, 1), (1, 1)]), line(8, &[(2, 4), (3, 4)])]
		);
	}

	#[test]
	fn every_list_of_spans_each_widget_once_every_row_edge_to_edge() {
		fn lists(n: usize) -> Vec<Vec<u16>> {
			if n == 0 {
				return vec![vec![]];
			}
			lists(n - 1)
				.into_iter()
				.flat_map(|l| (1..=4).map(move |s| [l.clone(), vec![s]].concat()))
				.collect()
		}
		for cols in [1, 2, 4, 8] {
			for n in 0..=5 {
				for spans in lists(n) {
					let rows = place(&spans, cols);
					let order: Vec<usize> = rows.iter().flat_map(|r| r.cells.iter().map(|c| c.0)).collect();
					assert_eq!(order, (0..spans.len()).collect::<Vec<_>>(), "{spans:?} in {cols}");
					for (k, row) in rows.iter().enumerate() {
						assert_eq!(row.cells.iter().map(|c| c.1).sum::<u16>(), row.columns, "{spans:?} in {cols}");
						let asked: Vec<u16> = row.cells.iter().map(|c| span(spans[c.0], cols)).collect();
						if asked.iter().sum::<u16>() == cols {
							assert_eq!(row.columns, cols);
						} else if let Some(next) = rows.get(k + 1) {
							assert!(
								asked.iter().sum::<u16>() + span(spans[next.cells[0].0], cols) > cols,
								"{spans:?} in {cols}"
							);
						}
					}
					for row in &rows {
						for w in [10u16, 37, 80, 121] {
							let ws = widths(row, w);
							let last = ws.last().map(|(x, cw)| x + cw).unwrap_or(0);
							if w as usize >= row.cells.len() * 2 {
								assert_eq!(last, w, "{spans:?} in {cols} at {w}");
							}
						}
					}
				}
			}
		}
	}

	#[test]
	fn the_fixture_home_dashboard_fills_its_rows() {
		let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/ui.json")).expect("ui.json");
		let ui: crate::proto::Ui = serde_json::from_str(&text).expect("ui");
		let home = ui.dashboard("home").expect("home");
		let spans: Vec<u16> = home.widgets.iter().map(|w| w.span as u16).collect();
		for cols in [8, 4, 2, 1] {
			let rows = place(&spans, cols);
			assert_eq!(rows.iter().map(|r| r.cells.len()).sum::<usize>(), spans.len());
		}
		assert_eq!(
			&place(&spans, 4)[..3],
			&[line(4, &[(0, 2), (1, 2)]), line(4, &[(2, 2), (3, 2)]), line(4, &[(4, 2), (5, 2)])]
		);
	}

	#[test]
	fn widths_share_the_row() {
		assert_eq!(widths(&line(4, &[(0, 2), (1, 2)]), 81), vec![(0, 40), (41, 40)]);
		assert_eq!(widths(&line(4, &[(0, 1), (1, 1), (2, 2)]), 100), vec![(0, 24), (25, 25), (51, 49)]);
		assert_eq!(widths(&line(1, &[(0, 1)]), 50), vec![(0, 50)]);
	}
}
