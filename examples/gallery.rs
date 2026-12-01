//! Every drawing primitive and a table of formats, drawn with synthetic data into a buffer and
//! printed: `cargo run --example gallery -- [WIDTHxHEIGHT] [--plain]` (120x40 by default;
//! `--plain` for text without colours). The modules are included by path, as the crate is a
//! binary: this also builds and tests them alone (`cargo test --example gallery`).
// The client's toolboxes, of which the gallery draws with a part.
#[allow(dead_code, unused_imports)]
#[path = "../src/draw/mod.rs"]
mod draw;
#[allow(dead_code)]
#[path = "../src/format.rs"]
mod format;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;

use draw::Series;
use format::Opts;
use ratatui::{
	buffer::Buffer,
	layout::{Constraint, Layout, Rect},
	style::{Color, Modifier, Style},
	widgets::{Block, BorderType, Widget},
};
use serde_json::json;
use std::io::Write;
use theme::{Level, Theme};

/// The gallery's "now": 2026-11-30 14:41:32 UTC, so captures compare.
const NOW: i64 = 1_796_049_692_000;

fn main() {
	let mut size = (120u16, 40u16);
	let mut plain = false;
	let mut rings = false;
	let mut aspect = theme::CELL;
	for arg in std::env::args().skip(1) {
		if arg == "--plain" {
			plain = true;
		} else if arg == "rings" {
			rings = true;
		} else if let Some(a) = arg.strip_prefix("--aspect=").and_then(|a| a.parse().ok()) {
			aspect = a;
		} else if let Some((w, h)) = arg.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
			size = (w, h);
		} else {
			eprintln!("usage: gallery [WIDTHxHEIGHT] [--plain]   or: gallery rings [--aspect=2.0] [--plain]");
			std::process::exit(2);
		}
	}
	let theme = Theme::detect();
	if rings {
		ring_sizes(&theme, aspect, plain);
		return;
	}
	let area = Rect::new(0, 0, size.0, size.1);
	let mut buf = Buffer::empty(area);
	render(area, &mut buf, &theme);
	print(&buf, plain);
}

/// The sizes a gauge asks its ring to be drawn at (cells): as many rows as its tile leaves it (4 in
/// a card of its own, more in a row a taller neighbour makes taller), as wide as round at the
/// cells' `aspect`, or a column wider; in a narrow tile, as wide as it has room for (6 to 8 by 3).
fn ring_sizes_for(aspect: f64) -> Vec<(u16, u16)> {
	let mut out = vec![(6, 3), (7, 3), (8, 3)];
	for rows in [3, 4, 5, 6, 7, 8, 10, 14] {
		let w = draw::ring_width(rows, aspect);
		for size in [(w, rows), (w + 1, rows)] {
			if !out.contains(&size) {
				out.push(size);
			}
		}
	}
	out
}

/// `gallery rings`: the ring at every size a gauge asks for, at 0, 3, 25, 50, 75, 97 and 100%,
/// the figure in the room `ring_inner` leaves for it.
fn ring_sizes(theme: &Theme, aspect: f64, plain: bool) {
	let fills = [0.0, 0.03, 0.25, 0.5, 0.75, 0.97, 1.0];
	for (w, h) in ring_sizes_for(aspect) {
		let step = w + 3;
		let area = Rect::new(0, 0, step * fills.len() as u16, h + 1);
		let mut buf = Buffer::empty(area);
		buf.set_string(0, 0, format!("{w}x{h}"), theme.dim_style());
		for (i, f) in fills.iter().enumerate() {
			let r = Rect::new(i as u16 * step, 1, w, h);
			let color = theme.named(Some("battery"));
			draw::ring(r, &mut buf, *f, color, theme.track, aspect);
			let text = format::percent(f * 100.0);
			let inside = draw::ring_inner(r, aspect);
			if text.chars().count() as u16 + 2 <= inside.width {
				centre(&mut buf, inside, &text, Style::new().fg(color).add_modifier(Modifier::BOLD));
			}
		}
		print(&buf, plain);
	}
}

/// A card: a rounded border with a title, its inside.
fn card(area: Rect, buf: &mut Buffer, theme: &Theme, title: &str, focused: bool) -> Rect {
	let block = Block::bordered()
		.border_type(BorderType::Rounded)
		.border_style(theme.border_style(focused))
		.title(format!(" {title} "))
		.title_style(if focused {
			Style::new().fg(theme.focus).add_modifier(Modifier::BOLD)
		} else {
			Style::new().fg(theme.text)
		});
	let inner = block.inner(area);
	block.render(area, buf);
	inner
}

fn render(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let [head, body] = area.layout(&Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]));
	buf.set_stringn(
		head.x,
		head.y,
		format!("elamon-tui gallery · {}x{}", area.width, area.height),
		usize::from(head.width),
		Style::new().add_modifier(Modifier::BOLD),
	);
	// A small terminal: a graph and the rings, one under the other.
	if body.width < 60 || body.height < 20 {
		let [net, rings] = body.layout(&Layout::vertical([Constraint::Fill(1), Constraint::Length(5)]));
		network(net, buf, theme);
		ring_card(rings, buf, theme);
		return;
	}
	let [left, right] = body.layout(&Layout::horizontal([Constraint::Percentage(58), Constraint::Fill(1)]));
	let [net, cpu, sparks] = left.layout(&Layout::vertical([Constraint::Fill(3), Constraint::Fill(3), Constraint::Length(5)]));
	network(net, buf, theme);
	day(cpu, buf, theme);
	spark_card(sparks, buf, theme);
	let [rings, meters, cores, timeline, formats] = right.layout(&Layout::vertical([
		Constraint::Length(10),
		Constraint::Length(6),
		Constraint::Length(7),
		Constraint::Length(5),
		Constraint::Fill(1),
	]));
	ring_card(rings, buf, theme);
	meter_card(meters, buf, theme);
	bars_card(cores, buf, theme);
	timeline_card(timeline, buf, theme);
	format_card(formats, buf, theme);
}

/// A pseudo-random walk, the same every run.
struct Noise(u64);

impl Noise {
	fn next(&mut self) -> f64 {
		self.0 = self
			.0
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1_442_695_040_888_963_407);
		(self.0 >> 11) as f64 / (1u64 << 53) as f64
	}
}

/// A chart with a value axis on the left and a time axis under it.
#[allow(clippy::too_many_arguments)]
fn chart(
	area: Rect,
	buf: &mut Buffer,
	theme: &Theme,
	series: &[Series],
	from: i64,
	to: i64,
	y: (f64, f64),
	label: impl Fn(f64) -> String,
	fill: Option<Color>,
) {
	let axes = draw::Axes {
		lines: draw::LineOpts {
			step_ms: 1000,
			fixed_step: false,
			fill,
		},
		label: Some(&label),
		style: theme.dim_style(),
		grid: Some(theme.track),
		times: true,
	};
	draw::chart(area, buf, series, (from, to), y, &axes);
}

/// Ten minutes of a network's two rates: a point a second, a dropout, a pause of the stream.
fn network(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "graph · rx and tx, 10 min", true);
	let mut n = Noise(7);
	let mut t = Vec::new();
	let (mut rx, mut tx) = (Vec::new(), Vec::new());
	for i in 0..600i64 {
		// The stream paused for 40 s: no points at all.
		if (300..340).contains(&i) {
			continue;
		}
		t.push(NOW - (600 - i) * 1000);
		let base = 600_000.0 + 400_000.0 * ((i as f64) / 60.0).sin();
		let burst = if (420..470).contains(&i) { 2_500_000.0 } else { 0.0 };
		// A value missing for a few seconds: a gap.
		rx.push(if (150..156).contains(&i) {
			None
		} else {
			Some(base + burst + 200_000.0 * n.next())
		});
		tx.push(Some(120_000.0 + 80_000.0 * n.next() + if i % 97 < 5 { 600_000.0 } else { 0.0 }));
	}
	let (cx, ct) = (theme.named(Some("rx")), theme.named(Some("tx")));
	let series = [Series { t: &t, v: &rx, color: cx }, Series { t: &t, v: &tx, color: ct }];
	let from = NOW - 600_000;
	let y = draw::scale_with(&series, from, None, None, None, true);
	let legend = format!(
		"▬ rx {}  ▬ tx {}",
		format::number(
			rx.iter().rev().flatten().next().copied().unwrap_or(0.0),
			Some("rate"),
			Some("B/s"),
			Opts::default()
		),
		format::number(
			tx.last().copied().flatten().unwrap_or(0.0),
			Some("rate"),
			Some("B/s"),
			Opts::default()
		)
	);
	if inner.height > 2 {
		buf.set_stringn(inner.x, inner.y, &legend, usize::from(inner.width), theme.dim_style());
		let rx_at = legend.find("▬ rx").map_or(0, |b| legend[..b].chars().count()) as u16;
		let tx_at = legend.find("▬ tx").map_or(0, |b| legend[..b].chars().count()) as u16;
		for (x, c) in [(rx_at, cx), (tx_at, ct)] {
			if let Some(cell) = buf.cell_mut((inner.x + x, inner.y)).filter(|_| x < inner.width) {
				cell.set_fg(c);
			}
		}
	}
	let rest = Rect {
		y: inner.y + 1,
		height: inner.height.saturating_sub(1),
		..inner
	};
	chart(
		rest,
		buf,
		theme,
		&series,
		from,
		NOW,
		y,
		|v| format::axis(v, Some("rate"), Some("B/s"), Opts::default()),
		None,
	);
}

/// A day of CPU use from the long history: a bucket every 2 minutes, filled under; an hour
/// asleep, and one bucket alone between two holes.
fn day(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "graph · cpu, 24 h, filled", false);
	let mut n = Noise(3);
	let step = 120_000;
	let to = NOW - NOW % step;
	let from = to - 720 * step;
	let t: Vec<i64> = (0..720).map(|i| from + i * step).collect();
	let v: Vec<Option<f64>> = (0..720)
		.map(|i| match i {
			300..330 | 333..360 => None,
			_ => Some(
				(18.0 + 14.0 * ((i as f64) / 90.0).sin() + 10.0 * n.next() + if (500..540).contains(&i) { 45.0 } else { 0.0 })
					.clamp(0.0, 100.0),
			),
		})
		.collect();
	let c = theme.named(Some("cpu"));
	let series = [Series { t: &t, v: &v, color: c }];
	let y = draw::scale_with(&series, from, Some(0.0), Some(100.0), None, false);
	chart(
		inner,
		buf,
		theme,
		&series,
		from,
		to,
		y,
		|v| format::axis(v, Some("percent"), Some("%"), Opts::default()),
		Some(theme.fade(c, 0.6)),
	);
}

fn spark_card(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "spark", false);
	let mut n = Noise(11);
	let v: Vec<Option<f64>> = (0..200)
		.map(|i| {
			if (60..64).contains(&i) {
				None
			} else {
				Some(30.0 + 25.0 * ((i as f64) / 13.0).sin() + 20.0 * n.next())
			}
		})
		.collect();
	let rows = inner.height.min(3);
	let [one, gap, three] = inner.layout(&Layout::horizontal([
		Constraint::Fill(1),
		Constraint::Length(2),
		Constraint::Fill(1),
	]));
	let _ = gap;
	let mem = theme.named(Some("memory"));
	if rows > 0 {
		buf.set_stringn(one.x, one.y, "1 row, 200 values:", usize::from(one.width), theme.dim_style());
		draw::spark_in(
			Rect {
				y: one.y + rows - 1,
				height: 1,
				..one
			},
			buf,
			&v,
			mem,
			(0.0, 100.0),
		);
		draw::spark_in(
			Rect {
				y: three.y,
				height: rows,
				..three
			},
			buf,
			&v[150..],
			theme.named(Some("gpu")),
			(0.0, 100.0),
		);
	}
}

fn ring_card(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "ring · gauge", false);
	let cells = inner.layout_vec(&Layout::horizontal([
		Constraint::Length(17),
		Constraint::Length(11),
		Constraint::Length(9),
		Constraint::Length(7),
		Constraint::Length(5),
	]));
	let cases = [
		(0.42, "cpu", Level::Normal, 0.0, 8),
		(0.78, "memory", Level::Normal, 0.6, 6),
		(0.93, "gpu", Level::Critical, 0.0, 5),
		(0.15, "battery", Level::Warning, 0.0, 4),
		(0.6, "tx", Level::Normal, 0.0, 2),
	];
	for (cell, (f, name, level, blend, h)) in cells.iter().zip(cases) {
		let r = Rect {
			height: cell.height.min(h),
			width: cell.width.saturating_sub(1),
			..*cell
		};
		let color = theme.level(level, blend, theme.named(Some(name)));
		draw::ring(r, buf, f, color, theme.track, theme.cell);
		let text = format::percent(f * 100.0);
		let inside = draw::ring_inner(r, theme.cell);
		centre(buf, inside, &text, Style::new().fg(color).add_modifier(Modifier::BOLD));
		if inside.height >= 3 {
			centre(
				buf,
				Rect {
					y: inside.y + inside.height / 2 + 1,
					height: 1,
					..inside
				},
				name,
				theme.dim_style(),
			);
		}
	}
}

/// `text` in the middle of `area`, cut to it.
fn centre(buf: &mut Buffer, area: Rect, text: &str, style: Style) {
	if area.is_empty() {
		return;
	}
	let w = (text.chars().count() as u16).min(area.width);
	let x = area.x + (area.width - w) / 2;
	let y = area.y + (area.height - 1) / 2;
	buf.set_stringn(x, y, text, usize::from(w), style);
}

fn meter_card(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "meter", false);
	let rows = [
		("disk /", 0.333, Level::Normal, 0.0, "primary"),
		("swap", 0.71, Level::Normal, 0.8, "swap"),
		("load", 0.861, Level::Warning, 0.5, "cpu"),
		("empty", 0.0, Level::Normal, 0.0, "read"),
	];
	for (i, (label, f, level, blend, name)) in rows.iter().enumerate() {
		let y = inner.y + i as u16;
		if y >= inner.bottom() || inner.width < 16 {
			break;
		}
		let color = theme.level(*level, *blend, theme.named(Some(name)));
		buf.set_stringn(inner.x, y, label, 7, theme.dim_style());
		let pct = format::percent(f * 100.0);
		buf.set_string(inner.right() - 4, y, format!("{pct:>4}"), Style::new().fg(color));
		draw::meter(Rect::new(inner.x + 7, y, inner.width - 12, 1), buf, *f, color, theme.track);
	}
}

fn bars_card(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "bars · 8 cores, then 128", false);
	let [eight, many] = inner.layout(&Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]));
	let mut n = Noise(5);
	let base = theme.named(Some("cpu"));
	let level = |f: f64| {
		if f > 0.9 {
			theme.crit
		} else if f > 0.75 {
			theme.mix(theme.warn, theme.crit, (f - 0.75) / 0.15)
		} else {
			base
		}
	};
	let few: Vec<(f64, Color)> = (0..8)
		.map(|i| [0.05, 0.31, 0.5, 0.77, 0.12, 0.95, 0.63, 0.24][i])
		.map(|f| (f, level(f)))
		.collect();
	draw::bars(
		Rect {
			width: eight.width.saturating_sub(1),
			..eight
		},
		buf,
		&few,
		theme.track,
	);
	let lots: Vec<(f64, Color)> = (0..128).map(|_| n.next().powi(3)).map(|f| (f, level(f))).collect();
	draw::bars(many, buf, &lots, theme.track);
}

fn timeline_card(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "segments · a day of a UPS", false);
	let to = NOW;
	let from = to - 86_400_000;
	let h = 3_600_000;
	let segs = [
		(from - h, from + 2 * h, theme.state("none")),
		(from + 2 * h, from + 9 * h, theme.state("line")),
		(from + 9 * h, from + 9 * h + 60_000, theme.state("battery")),
		(from + 9 * h + 60_000, from + 15 * h, theme.state("line")),
		(from + 15 * h, from + 17 * h + 1_800_000, theme.state("battery")),
		(from + 17 * h + 1_800_000, to, theme.state("line")),
	];
	if inner.height == 0 {
		return;
	}
	draw::segments(Rect { height: 1, ..inner }, buf, &segs, from, to);
	if inner.height > 1 {
		for (x, s) in draw::time_ticks(from, to, inner.width) {
			buf.set_string(inner.x + x, inner.y + 1, s, theme.dim_style());
		}
	}
	if inner.height > 2 {
		let (line, battery, none) = (21.0 * 3600.0 - 60.0, 2.5 * 3600.0 + 60.0, 2.0 * 3600.0);
		let known = line + battery;
		let legend = format!(
			"On line · {} · {}   On battery · {} · {}   No data · {}",
			format::share(line * 100.0 / known),
			format::duration(line),
			format::share(battery * 100.0 / known),
			format::duration(battery),
			format::duration(none)
		);
		buf.set_stringn(inner.x, inner.y + 2, legend, usize::from(inner.width), theme.dim_style());
	}
}

fn format_card(area: Rect, buf: &mut Buffer, theme: &Theme) {
	let inner = card(area, buf, theme, "formats", false);
	let cases = [
		(json!(1536), "bytes", "B"),
		(json!(12_000_000), "rate", "bit/s"),
		(json!(1500.5), "rate", "B/s"),
		(json!(55.5), "temp", "°C"),
		(json!(3100), "mhz", "MHz"),
		(json!(15120), "duration", "s"),
		(json!(12.25), "number", "W"),
		(json!(41.25), "{:.1}", "°C"),
		(json!(NOW), "time", ""),
		(json!(true), "bool", ""),
	];
	let col = 28u16;
	for (i, (v, f, u)) in cases.iter().enumerate() {
		let (row, c) = (i as u16 % inner.height.max(1), i as u16 / inner.height.max(1));
		let x = inner.x + c * col;
		if inner.height == 0 || x + col > inner.right() + 1 {
			break;
		}
		let text = format::value(v, Some(f), Some(u), Opts::default()).unwrap_or_else(|| format::DASH.into());
		buf.set_stringn(x, inner.y + row, format!("{f:>8} "), 9, theme.dim_style());
		buf.set_stringn(x + 9, inner.y + row, text, usize::from(col - 10), Style::new());
	}
}

/// The buffer as lines of text, with ANSI colours unless `plain`.
fn print(buf: &Buffer, plain: bool) {
	let mut out = String::new();
	let a = buf.area;
	for y in a.y..a.bottom() {
		let (mut fg, mut bg, mut md) = (Color::Reset, Color::Reset, Modifier::empty());
		for x in a.x..a.right() {
			let c = &buf[(x, y)];
			if !plain && (c.fg != fg || c.bg != bg || c.modifier != md) {
				out.push_str("\x1b[0");
				if c.modifier.contains(Modifier::BOLD) {
					out.push_str(";1");
				}
				if c.modifier.contains(Modifier::DIM) {
					out.push_str(";2");
				}
				if c.modifier.contains(Modifier::REVERSED) {
					out.push_str(";7");
				}
				out.push_str(&sgr(c.fg, false));
				out.push_str(&sgr(c.bg, true));
				out.push('m');
				(fg, bg, md) = (c.fg, c.bg, c.modifier);
			}
			out.push_str(c.symbol());
		}
		if !plain {
			out.push_str("\x1b[0m");
		}
		out.push('\n');
	}
	let _ = std::io::stdout().write_all(out.as_bytes());
}

fn sgr(c: Color, bg: bool) -> String {
	let base = if bg { 40 } else { 30 };
	match c {
		Color::Reset => String::new(),
		Color::Rgb(r, g, b) => format!(";{};2;{r};{g};{b}", base + 8),
		Color::Indexed(i) => format!(";{};5;{i}", base + 8),
		named => {
			let i = [
				Color::Black,
				Color::Red,
				Color::Green,
				Color::Yellow,
				Color::Blue,
				Color::Magenta,
				Color::Cyan,
				Color::Gray,
				Color::DarkGray,
				Color::LightRed,
				Color::LightGreen,
				Color::LightYellow,
				Color::LightBlue,
				Color::LightMagenta,
				Color::LightCyan,
				Color::White,
			]
			.iter()
			.position(|&n| n == named)
			.unwrap_or(7) as u16;
			if i < 8 {
				format!(";{}", base + i)
			} else {
				format!(";{}", base + 60 + i - 8)
			}
		}
	}
}
