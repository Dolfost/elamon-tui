//! Colours: elamon's colour names (config.md "Colours"), levels and `blend`, as terminal colours.
//! The palette is the web page's (style.css), its dark theme first; truecolor where the terminal
//! says so (`COLORTERM`), else the nearest of 256 or 16, and none at all under `NO_COLOR`
//! (attributes only). Text and backgrounds stay the terminal's own (`Color::Reset`), so a light
//! terminal reads too; `COLORFGBG` naming a light background picks the light palette.

use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
	Normal,
	Warning,
	Critical,
}

impl Level {
	pub fn parse(s: Option<&str>) -> Level {
		match s {
			Some("warning") => Level::Warning,
			Some("critical") => Level::Critical,
			_ => Level::Normal,
		}
	}
}

/// How many colours the terminal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
	/// 24-bit colour.
	Truecolor,
	/// The xterm 256: its 6x6x6 cube and grey ramp.
	Ansi256,
	/// The 16 named colours, whatever the terminal's scheme makes of them.
	Ansi16,
	/// `NO_COLOR`: the terminal's own colours, with bold, dim and reverse.
	None,
}

type Rgb = (u8, u8, u8);

/// The web page's palette, by theme (style.css; `primary` the app's, Palette.kt).
#[derive(Clone, Copy, Debug)]
struct Palette {
	muted: Rgb,
	edge: Rgb,
	track: Rgb,
	surface: Rgb,
	text: Rgb,
	primary: Rgb,
	tertiary: Rgb,
	good: Rgb,
	warn: Rgb,
	hot: Rgb,
	cpu: Rgb,
	memory: Rgb,
	swap: Rgb,
	gpu: Rgb,
	rx: Rgb,
	tx: Rgb,
	read: Rgb,
	write: Rgb,
	battery: Rgb,
}

const DARK: Palette = Palette {
	muted: (0x9b, 0x9b, 0x9b),
	edge: (0x5c, 0x5c, 0x5c),
	track: (0x3a, 0x3a, 0x3a),
	surface: (0x30, 0x30, 0x30),
	text: (0xed, 0xed, 0xed),
	primary: (0x8a, 0xb4, 0xff),
	tertiary: (0xc5, 0x8f, 0xb8),
	good: (0x4c, 0xc3, 0x8a),
	warn: (0xf5, 0xb8, 0x3d),
	hot: (0xf2, 0x55, 0x5a),
	cpu: (0x5b, 0x9d, 0xff),
	memory: (0xb3, 0x88, 0xff),
	swap: (0x86, 0x7c, 0xde),
	gpu: (0x2f, 0xd0, 0xa5),
	rx: (0x38, 0xc6, 0xf4),
	tx: (0xff, 0x8a, 0x3d),
	read: (0xc3, 0xd9, 0x4e),
	write: (0xfd, 0x76, 0x9d),
	battery: (0x7b, 0xd6, 0x5a),
};

const LIGHT: Palette = Palette {
	muted: (0x60, 0x60, 0x60),
	edge: (0xa8, 0xa8, 0xa6),
	track: (0xdd, 0xdd, 0xdb),
	surface: (0xe6, 0xe6, 0xe4),
	text: (0x16, 0x16, 0x16),
	primary: (0x3a, 0x5b, 0xa9),
	tertiary: (0x7a, 0x4a, 0x78),
	good: (0x0f, 0x79, 0x45),
	warn: (0x94, 0x5e, 0x0e),
	hot: (0xc5, 0x2f, 0x3a),
	cpu: (0x2f, 0x6f, 0xe0),
	memory: (0x7a, 0x4f, 0xd6),
	swap: (0x50, 0x58, 0xaf),
	gpu: (0x06, 0x98, 0x74),
	rx: (0x0b, 0x8f, 0xc2),
	tx: (0xd2, 0x69, 0x0b),
	read: (0x6b, 0x8e, 0x00),
	write: (0xd7, 0x38, 0x7c),
	battery: (0x3c, 0x98, 0x2b),
};

/// The colour names of config.md, "Colours".
#[cfg(test)]
pub const NAMES: [&str; 15] = [
	"cpu",
	"memory",
	"swap",
	"gpu",
	"rx",
	"tx",
	"read",
	"write",
	"battery",
	"good",
	"warn",
	"hot",
	"primary",
	"secondary",
	"tertiary",
];

/// A cell's height over its width where the terminal doesn't say: about twice as tall as wide.
pub const CELL: f64 = 2.0;

/// The colours everything draws with. `Theme::detect()` picks truecolor or 256 by the terminal.
#[derive(Clone, Debug)]
pub struct Theme {
	/// Plain text: the terminal's own.
	pub text: Color,
	/// Secondary text: labels, units, axes.
	pub dim: Color,
	pub border: Color,
	/// A focused widget's border and title.
	pub focus: Color,
	/// What a widget or series without a colour of its own draws in (`primary`).
	pub accent: Color,
	pub good: Color,
	pub warn: Color,
	pub crit: Color,
	/// The empty part of a meter, a bar or a ring; a timeline's "No data".
	pub track: Color,
	/// A selected row's background, a chip's.
	pub surface: Color,
	pub depth: Depth,
	/// The light palette: the terminal said its background is light.
	pub light: bool,
	/// A cell's height over its width, as the terminal says its cells are (2 where it doesn't): for
	/// what is drawn round in braille.
	pub cell: f64,
	palette: Palette,
}

impl Theme {
	/// By the terminal: `NO_COLOR`, then `COLORTERM` (truecolor, 24bit), then `TERM` (the Linux
	/// console and old terminals: 16; anything else: 256); `COLORFGBG` for a light background.
	pub fn detect() -> Theme {
		let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
		let term = env("TERM").unwrap_or_default();
		let depth = if env("NO_COLOR").is_some() || term == "dumb" {
			Depth::None
		} else if matches!(env("COLORTERM").as_deref(), Some("truecolor" | "24bit")) || term.ends_with("-direct") {
			Depth::Truecolor
		} else if term == "linux" || term.starts_with("vt") || term == "ansi" || term == "cons25" {
			Depth::Ansi16
		} else {
			Depth::Ansi256
		};
		// "15;0" is light text on a dark background; "0;15" (or "0;default;15") the other way.
		let light = env("COLORFGBG")
			.and_then(|v| v.rsplit(';').next().and_then(|b| b.parse::<u8>().ok()))
			.is_some_and(|bg| bg == 7 || bg == 15);
		Theme::new(depth, light)
	}

	pub fn new(depth: Depth, light: bool) -> Theme {
		let palette = if light { LIGHT } else { DARK };
		let mut t = Theme {
			text: Color::Reset,
			dim: Color::Reset,
			border: Color::Reset,
			focus: Color::Reset,
			accent: Color::Reset,
			good: Color::Reset,
			warn: Color::Reset,
			crit: Color::Reset,
			track: Color::Reset,
			surface: Color::Reset,
			depth,
			light,
			cell: CELL,
			palette,
		};
		if depth == Depth::Ansi16 {
			// The named colours: what each terminal scheme makes readable.
			t.dim = Color::DarkGray;
			t.border = Color::DarkGray;
			t.focus = Color::LightBlue;
			t.accent = Color::LightBlue;
			t.good = Color::Green;
			t.warn = Color::Yellow;
			t.crit = Color::Red;
			t.track = Color::DarkGray;
			t.surface = Color::DarkGray;
		} else if depth != Depth::None {
			t.dim = t.rgb(palette.muted);
			t.border = t.rgb(palette.edge);
			t.focus = t.rgb(palette.primary);
			t.accent = t.focus;
			t.good = t.rgb(palette.good);
			t.warn = t.rgb(palette.warn);
			t.crit = t.rgb(palette.hot);
			t.track = t.rgb(palette.track);
			t.surface = t.rgb(palette.surface);
		}
		t
	}

	/// A colour of the palette at this terminal's depth.
	pub fn rgb(&self, (r, g, b): Rgb) -> Color {
		match self.depth {
			Depth::Truecolor => Color::Rgb(r, g, b),
			Depth::Ansi256 => Color::Indexed(xterm256((r, g, b))),
			Depth::Ansi16 => ansi16((r, g, b)),
			Depth::None => Color::Reset,
		}
	}

	/// A widget's or a series' `color` (`cpu`, `memory`, `rx`, … config.md "Colours"); the accent for none or an unknown one.
	pub fn named(&self, name: Option<&str>) -> Color {
		let p = &self.palette;
		let rgb = match name.unwrap_or("") {
			"cpu" => p.cpu,
			"memory" => p.memory,
			"swap" => p.swap,
			"gpu" => p.gpu,
			"rx" => p.rx,
			"tx" => p.tx,
			"read" => p.read,
			"write" => p.write,
			"battery" => p.battery,
			"good" => return self.good,
			"warn" => return self.warn,
			"hot" => return self.crit,
			"secondary" => return self.dim,
			"tertiary" => p.tertiary,
			_ => return self.accent,
		};
		if self.depth == Depth::Ansi16 {
			return match name.unwrap_or("") {
				"cpu" => Color::LightBlue,
				"memory" => Color::LightMagenta,
				"swap" => Color::Magenta,
				"gpu" => Color::LightGreen,
				"rx" => Color::LightCyan,
				"tx" => Color::LightRed,
				"read" => Color::LightYellow,
				"write" => Color::LightMagenta,
				"battery" => Color::Green,
				_ => Color::Magenta,
			};
		}
		self.rgb(rgb)
	}

	/// The colour of a level, `blend` (0–1) of the way toward the next one. `base` is what `Normal` reads as.
	pub fn level(&self, level: Level, blend: f64, base: Color) -> Color {
		match level {
			Level::Normal => self.mix(base, self.warn, blend),
			Level::Warning => self.mix(self.warn, self.crit, blend),
			Level::Critical => self.crit,
		}
	}

	/// `a` turned toward `b` by `t` (0–1): in RGB with 24-bit colour, to the nearest of the 256
	/// otherwise, and a step at the half with 16 colours.
	pub fn mix(&self, a: Color, b: Color, t: f64) -> Color {
		let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
		if t <= 0.0 || self.depth == Depth::None {
			return a;
		}
		if t >= 1.0 {
			return b;
		}
		if self.depth == Depth::Ansi16 {
			return if t < 0.5 { a } else { b };
		}
		let text = self.palette.text;
		let (x, y) = (rgb_of(a).unwrap_or(text), rgb_of(b).unwrap_or(text));
		let m = |p: u8, q: u8| (f64::from(p) + (f64::from(q) - f64::from(p)) * t).round() as u8;
		self.rgb((m(x.0, y.0), m(x.1, y.1), m(x.2, y.2)))
	}

	/// `c` faded toward the background by `t` (0–1): the area under a line, a track of its colour.
	pub fn fade(&self, c: Color, t: f64) -> Color {
		let bg = if self.light { (0xff, 0xff, 0xff) } else { (0x12, 0x12, 0x12) };
		if self.depth == Depth::Ansi16 || self.depth == Depth::None {
			return c;
		}
		self.mix(c, Color::Rgb(bg.0, bg.1, bg.2), t)
	}

	/// The colour of a timeline's state: `line` good, `battery` warn, anything else (`none`) the track.
	pub fn state(&self, state: &str) -> Color {
		match state {
			"line" => self.good,
			"battery" => self.warn,
			_ => self.track,
		}
	}

	/// A widget's border: the focus colour and bold when focused.
	pub fn border_style(&self, focused: bool) -> Style {
		if focused {
			Style::new().fg(self.focus).add_modifier(Modifier::BOLD)
		} else if self.depth == Depth::None {
			Style::new().add_modifier(Modifier::DIM)
		} else {
			Style::new().fg(self.border)
		}
	}

	/// A compact card's title while it has the focus: reversed in the focus colour, bold.
	pub fn focus_style(&self) -> Style {
		Style::new().fg(self.focus).add_modifier(Modifier::REVERSED | Modifier::BOLD)
	}

	/// Secondary text: dim grey, or the DIM attribute without colours.
	pub fn dim_style(&self) -> Style {
		if self.depth == Depth::None {
			Style::new().add_modifier(Modifier::DIM)
		} else {
			Style::new().fg(self.dim)
		}
	}

	/// A selected row or chip: a surface behind the terminal's text, or reversed without colours.
	pub fn selected_style(&self) -> Style {
		if self.depth == Depth::None {
			Style::new().add_modifier(Modifier::REVERSED)
		} else {
			Style::new().bg(self.surface)
		}
	}
}

/// The red, green and blue of a terminal colour, as xterm shows the indexed ones; none for `Reset`.
pub fn rgb_of(c: Color) -> Option<Rgb> {
	Some(match c {
		Color::Rgb(r, g, b) => (r, g, b),
		Color::Indexed(i) => indexed_rgb(i),
		Color::Black => indexed_rgb(0),
		Color::Red => indexed_rgb(1),
		Color::Green => indexed_rgb(2),
		Color::Yellow => indexed_rgb(3),
		Color::Blue => indexed_rgb(4),
		Color::Magenta => indexed_rgb(5),
		Color::Cyan => indexed_rgb(6),
		Color::Gray => indexed_rgb(7),
		Color::DarkGray => indexed_rgb(8),
		Color::LightRed => indexed_rgb(9),
		Color::LightGreen => indexed_rgb(10),
		Color::LightYellow => indexed_rgb(11),
		Color::LightBlue => indexed_rgb(12),
		Color::LightMagenta => indexed_rgb(13),
		Color::LightCyan => indexed_rgb(14),
		Color::White => indexed_rgb(15),
		Color::Reset => return None,
	})
}

const ANSI16: [Rgb; 16] = [
	(0, 0, 0),
	(205, 0, 0),
	(0, 205, 0),
	(205, 205, 0),
	(0, 0, 238),
	(205, 0, 205),
	(0, 205, 205),
	(229, 229, 229),
	(127, 127, 127),
	(255, 0, 0),
	(0, 255, 0),
	(255, 255, 0),
	(92, 92, 255),
	(255, 0, 255),
	(0, 255, 255),
	(255, 255, 255),
];

const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn indexed_rgb(i: u8) -> Rgb {
	match i {
		0..=15 => ANSI16[usize::from(i)],
		16..=231 => {
			let n = i - 16;
			(CUBE[usize::from(n / 36)], CUBE[usize::from(n / 6 % 6)], CUBE[usize::from(n % 6)])
		}
		_ => {
			let g = 8 + 10 * (i - 232);
			(g, g, g)
		}
	}
}

fn distance(a: Rgb, b: Rgb) -> u32 {
	// Weighted for the eye: green counts most, blue least.
	let d = |p: u8, q: u8| u32::from(p.abs_diff(q)).pow(2);
	2 * d(a.0, b.0) + 4 * d(a.1, b.1) + 3 * d(a.2, b.2)
}

/// The nearest colour of the xterm 256 that isn't one of the 16 a scheme may change.
pub fn xterm256(c: Rgb) -> u8 {
	let level = |v: u8| {
		CUBE.iter()
			.enumerate()
			.min_by_key(|(_, l)| l.abs_diff(v))
			.map_or(0, |(i, _)| i as u8)
	};
	let cube = 16 + 36 * level(c.0) + 6 * level(c.1) + level(c.2);
	let avg = ((u16::from(c.0) + u16::from(c.1) + u16::from(c.2)) / 3) as u8;
	let grey = 232 + (avg.saturating_sub(3) / 10).min(23);
	if distance(indexed_rgb(grey), c) < distance(indexed_rgb(cube), c) {
		grey
	} else {
		cube
	}
}

fn ansi16(c: Rgb) -> Color {
	const NAMED: [Color; 16] = [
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
	];
	let i = (0..16).min_by_key(|&i| distance(ANSI16[i], c)).unwrap_or(7);
	NAMED[i]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_name_has_its_own_colour() {
		let t = Theme::new(Depth::Truecolor, false);
		for name in NAMES {
			assert_ne!(t.named(Some(name)), Color::Reset, "{name}");
		}
		assert_eq!(t.named(Some("cpu")), Color::Rgb(0x5b, 0x9d, 0xff));
		assert_eq!(t.named(Some("hot")), t.crit);
		assert_eq!(t.named(None), t.accent);
		assert_eq!(t.named(Some("nonsense")), t.accent);
		for depth in [Depth::Ansi256, Depth::Ansi16] {
			let t = Theme::new(depth, true);
			for name in NAMES {
				assert!(!matches!(t.named(Some(name)), Color::Rgb(..) | Color::Reset), "{name}");
			}
		}
		let plain = Theme::new(Depth::None, false);
		assert!(NAMES.iter().all(|n| plain.named(Some(n)) == Color::Reset));
	}

	#[test]
	fn levels_blend_toward_the_next() {
		let t = Theme::new(Depth::Truecolor, false);
		let base = t.named(Some("cpu"));
		assert_eq!(t.level(Level::Normal, 0.0, base), base);
		assert_eq!(t.level(Level::Normal, 1.0, base), t.warn);
		assert_eq!(t.level(Level::Warning, 0.0, base), t.warn);
		assert_eq!(t.level(Level::Warning, 1.0, base), t.crit);
		assert_eq!(t.level(Level::Critical, 0.0, base), t.crit);
		assert_eq!(t.level(Level::Normal, f64::NAN, base), base);
		// Halfway from the cpu blue (5b9dff) to the amber (f5b83d).
		assert_eq!(t.level(Level::Normal, 0.5, base), Color::Rgb(0xa8, 0xab, 0x9e));
		// The terminal's own text colour still turns.
		assert_ne!(t.level(Level::Normal, 0.5, Color::Reset), Color::Reset);
		let t16 = Theme::new(Depth::Ansi16, false);
		assert_eq!(t16.level(Level::Warning, 0.4, Color::Blue), t16.warn);
		assert_eq!(t16.level(Level::Warning, 0.6, Color::Blue), t16.crit);
		let t256 = Theme::new(Depth::Ansi256, false);
		assert!(matches!(t256.level(Level::Normal, 0.5, t256.named(Some("gpu"))), Color::Indexed(_)));
	}

	#[test]
	fn the_xterm_256() {
		assert_eq!(xterm256((0, 0, 0)), 16);
		assert_eq!(xterm256((255, 255, 255)), 231);
		assert_eq!(xterm256((0x3a, 0x3a, 0x3a)), 237);
		assert_eq!(xterm256((0xff, 0x87, 0x00)), 208);
		for i in 16..=255u8 {
			assert_eq!(xterm256(indexed_rgb(i)), i, "{i}");
		}
		assert_eq!(rgb_of(Color::Indexed(196)), Some((255, 0, 0)));
		assert_eq!(rgb_of(Color::Reset), None);
	}
}
