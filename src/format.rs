//! How a number is written: the named formats and patterns of elamon's config.md ("Formats"),
//! as the web page writes them (elamond/web/js/format.js), tested against fixtures/formats.json.
//! Also the times a client writes (clock, dates, durations, spans) and compact axis figures.
//! Local time comes from the system's zone files (`TZ`, `/etc/localtime`), read once.

use serde_json::Value;

/// What of the profile changes how values read. The service sends values already in the
/// profile's units (°F, bit/s) with the unit to match: these only fill in a missing unit.
#[derive(Clone, Copy, Debug, Default)]
pub struct Opts {
	pub fahrenheit: bool,
	pub network_bits: bool,
}

/// While a value is missing.
pub const DASH: &str = "—";

const BYTE_UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
const BIT_UNITS: [&str; 5] = ["bit", "kbit", "Mbit", "Gbit", "Tbit"];
const PER_SECOND: &str = "/s";
const BITS_PER_SECOND: &str = "bit/s";
const PERCENT: &str = "%";
const CELSIUS: &str = "°C";
const FAHRENHEIT: &str = "°F";
const MHZ: &str = "MHz";
const GHZ: &str = "GHz";
const WATT: &str = "W";
const WATT_HOUR: &str = "Wh";
const RPM: &str = "RPM";
const YES: &str = "yes";
const NO: &str = "no";
const KILO: f64 = 1000.0;
const KIBI: f64 = 1024.0;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;
/// A `time` value above this is in milliseconds (1e11 s is the year 5138; 1e11 ms is 1973).
const MILLIS_ABOVE: f64 = 1e11;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A state's value (`v`: number, string, bool or null) by the widget's `format` and `unit`.
/// `None` for a missing value (null) or one that isn't one value (a list): the caller shows the
/// widget's `empty` or a dash.
pub fn value(v: &Value, format: Option<&str>, unit: Option<&str>, opts: Opts) -> Option<String> {
	match v {
		Value::String(s) => Some(s.clone()),
		Value::Bool(b) => Some(bool_text(*b).into()),
		Value::Number(n) => n.as_f64().map(|x| number(x, format, unit, opts)),
		_ => None,
	}
}

/// A number alone, as `value` writes it.
pub fn number(v: f64, format: Option<&str>, unit: Option<&str>, opts: Opts) -> String {
	let (n, u) = parts(v, format, unit, opts);
	with_unit(&n, u.as_deref())
}

/// A number by `format` and `unit`, the figure and its unit apart, for layouts that set the unit
/// apart (dimmer). `None` for a unit when there is none, or the figure carries its own (`duration`).
pub fn parts(v: f64, format: Option<&str>, unit: Option<&str>, opts: Opts) -> (String, Option<String>) {
	let u = unit.filter(|u| !u.is_empty());
	let own = |default: &str| Some(u.unwrap_or(default).to_string());
	if let Some(d) = pattern(format) {
		return (round(v, d), u.map(str::to_string));
	}
	match format.unwrap_or("") {
		"integer" => (round(v, 0), u.map(str::to_string)),
		"percent" => (round(v, 0), Some(PERCENT.into())),
		"bytes" => {
			let (n, u) = scaled(v, KIBI, &BYTE_UNITS);
			(n, Some(u.into()))
		}
		"rate" => {
			let bits = u.map_or(opts.network_bits, |u| u == BITS_PER_SECOND);
			let (n, u) = rate_parts(v, bits);
			(n, Some(u))
		}
		"temp" => (round(v, 0), own(if opts.fahrenheit { FAHRENHEIT } else { CELSIUS })),
		"mhz" => {
			if round(v, 0).parse::<f64>().unwrap_or(0.0) >= KILO {
				(round(v / KILO, 2), Some(GHZ.into()))
			} else {
				(round(v, 0), Some(MHZ.into()))
			}
		}
		"watts" => (round(v, 1), own(WATT)),
		"wh" => (round(v, 1), own(WATT_HOUR)),
		"rpm" => (round(v, 0), own(RPM)),
		"load" => (round(v, 2), u.map(str::to_string)),
		"duration" => (duration(v.trunc()), None),
		"time" => (time(v, v.abs() > MILLIS_ABOVE), None),
		"bool" => (bool_text(v != 0.0).into(), None),
		// "number", "text" and any other: up to one decimal.
		_ => (trim_zero(round(v, 1)), u.map(str::to_string)),
	}
}

/// `{:.2}`: that many decimals (one digit).
fn pattern(format: Option<&str>) -> Option<usize> {
	let d = format?.strip_prefix("{:.")?.strip_suffix('}')?;
	let mut chars = d.chars();
	let c = chars.next()?;
	if chars.next().is_some() {
		return None;
	}
	c.to_digit(10).map(|d| d as usize)
}

fn trim_zero(s: String) -> String {
	match s.strip_suffix(".0") {
		Some(t) => t.to_string(),
		None => s,
	}
}

fn bool_text(b: bool) -> &'static str {
	if b { YES } else { NO }
}

/// `number` and its `unit`, with a space unless the unit follows it directly (`%`, `°C`, `°F`).
pub fn with_unit(number: &str, unit: Option<&str>) -> String {
	match unit {
		None | Some("") => number.to_string(),
		Some(u) if attached(u) => format!("{number}{u}"),
		Some(u) => format!("{number} {u}"),
	}
}

/// Whether `unit` follows its figure without a space.
pub fn attached(unit: &str) -> bool {
	matches!(unit, PERCENT | CELSIUS | FAHRENHEIT)
}

/// `v` with `decimals` decimals, halves away from zero, as the shortest text of the number reads
/// (12.25 → "12.3", which binary arithmetic would round down). No "-0": a figure rounded to
/// nothing has no sign.
pub fn round(v: f64, decimals: usize) -> String {
	if !v.is_finite() {
		return if v.is_nan() {
			"NaN".into()
		} else if v > 0.0 {
			"Infinity".into()
		} else {
			"-Infinity".into()
		};
	}
	let negative = v < 0.0;
	// Rust writes the shortest digits that read back as the number, never with an exponent.
	let text = format!("{}", v.abs());
	let (whole, frac) = text.split_once('.').unwrap_or((&text, ""));
	let digits: Vec<u8> = whole.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
	let mut point = whole.len();
	let keep = point + decimals;
	let mut head: Vec<u8> = (0..keep).map(|i| digits.get(i).copied().unwrap_or(0)).collect();
	if digits.get(keep).is_some_and(|&d| d >= 5) {
		let mut i = head.len();
		loop {
			if i == 0 {
				head.insert(0, 1);
				point += 1;
				break;
			}
			i -= 1;
			if head[i] < 9 {
				head[i] += 1;
				break;
			}
			head[i] = 0;
		}
	}
	let int: String = head[..point].iter().map(|d| char::from(b'0' + d)).collect();
	let int = int.trim_start_matches('0');
	let int = if int.is_empty() { "0" } else { int };
	let mut out = String::with_capacity(keep + 2);
	if negative && head.iter().any(|&d| d != 0) {
		out.push('-');
	}
	out.push_str(int);
	if decimals > 0 {
		out.push('.');
		out.extend(head[point..].iter().map(|d| char::from(b'0' + d)));
	}
	out
}

/// `value` in the largest of `units` (each `base` times the one before) that keeps it at or above
/// 1, with two decimals under 10, one under 100, none above. The rounded figure decides, so
/// 1023.7 KiB reads "1.00 MiB", not "1024 KiB", and 9.996 reads "10.0", not "10.00".
fn scaled<'a>(value: f64, base: f64, units: &[&'a str]) -> (String, &'a str) {
	let decimals = |unit: usize, v: f64| match unit {
		0 => 0,
		_ if v < 10.0 => 2,
		_ if v < 100.0 => 1,
		_ => 0,
	};
	let mut v = value.abs();
	let mut i = 0;
	while v >= base && i < units.len() - 1 {
		v /= base;
		i += 1;
	}
	let mut text = round(v, decimals(i, v));
	let rounded: f64 = text.parse().unwrap_or(v);
	if rounded >= base && i < units.len() - 1 {
		v /= base;
		i += 1;
		text = round(v, decimals(i, v));
	} else if decimals(i, rounded) != decimals(i, v) {
		text = round(v, decimals(i, rounded));
	}
	if value < 0.0 && text.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
		text.insert(0, '-');
	}
	(text, units[i])
}

/// A rate in bytes per second, or in bits (by 1000) where the service sends bits.
pub fn rate_parts(per_second: f64, bits: bool) -> (String, String) {
	let (n, u) = if bits {
		scaled(per_second, KILO, &BIT_UNITS)
	} else {
		scaled(per_second, KIBI, &BYTE_UNITS)
	};
	(n, format!("{u}{PER_SECOND}"))
}

/// `13%`: a percentage, whole.
pub fn percent(p: f64) -> String {
	format!("{}{PERCENT}", round(p, 0))
}

/// A timeline's share of the time something was known, from a percentage: whole, rounded on its
/// own, `<1%` above nothing but under 1% (protocol.md, "Widgets in ui").
pub fn share(percent: f64) -> String {
	if percent > 0.0 && percent < 1.0 {
		format!("<1{PERCENT}")
	} else {
		format!("{}{PERCENT}", round(percent.max(0.0), 0))
	}
}

/// `3 d 4 h`, `4 h 12 min`, `12 min`: the `duration` format, from seconds; a moment over nothing
/// is a minute.
pub fn duration(seconds: f64) -> String {
	if !seconds.is_finite() {
		return "0 min".into();
	}
	let s = seconds.trunc() as i64;
	let d = s / SECONDS_PER_DAY;
	let h = (s % SECONDS_PER_DAY) / SECONDS_PER_HOUR;
	let m = (s % SECONDS_PER_HOUR) / SECONDS_PER_MINUTE;
	if d > 0 {
		format!("{d} d {h} h")
	} else if h > 0 {
		format!("{h} h {m} min")
	} else {
		format!("{} min", m.max(i64::from(seconds > 0.0)))
	}
}

/// How long ago, for "updated …" and a chart's pointer: `now` under 2 s, `12 s`, then as
/// `duration` (`4 min`, `2 h 5 min`). The caller adds "ago" where its sentence wants it.
pub fn ago(seconds: f64) -> String {
	if !seconds.is_finite() || seconds < 2.0 {
		"now".into()
	} else if seconds < 60.0 {
		format!("{} s", seconds.trunc())
	} else {
		duration(seconds)
	}
}

/// A span as a range chip says it: `30 s`, `10 min`, `24 h`, `1 day`, `7 days`.
pub fn span(ms: i64) -> String {
	let r = |unit: i64| (ms as f64 / unit as f64).round() as i64;
	if ms < 60_000 {
		format!("{} s", r(1000))
	} else if ms < 3_600_000 {
		format!("{} min", r(60_000))
	} else if ms < 2 * 86_400_000 {
		format!("{} h", r(3_600_000))
	} else {
		let n = r(86_400_000);
		if n == 1 { "1 day".into() } else { format!("{n} days") }
	}
}

/// A track's place, from seconds: `3:07` or `1:02:45`.
pub fn track(seconds: f64) -> String {
	let s = if seconds.is_finite() { seconds.trunc().max(0.0) as i64 } else { 0 };
	let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
	if h > 0 {
		format!("{h}:{m:02}:{sec:02}")
	} else {
		format!("{m}:{sec:02}")
	}
}

/// A clock time for a log line or a pointer, local time, from Unix ms: `14:02:07`; `date` adds
/// the day: `2026-11-30 14:02:07`.
pub fn clock(unix_ms: i64, date: bool) -> String {
	let l = local(unix_ms);
	if date {
		format!(
			"{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
			l.year, l.month, l.day, l.hour, l.minute, l.second
		)
	} else {
		format!("{:02}:{:02}:{:02}", l.hour, l.minute, l.second)
	}
}

/// The `time` format: a moment from Unix seconds, or milliseconds, local: `2026-11-30 14:02`.
pub fn time(v: f64, millis: bool) -> String {
	if !v.is_finite() {
		return DASH.into();
	}
	let ms = if millis { v } else { v * 1000.0 };
	let l = local(ms as i64);
	format!("{:04}-{:02}-{:02} {:02}:{:02}", l.year, l.month, l.day, l.hour, l.minute)
}

/// A day as an axis or a stretch tells it: `30 Nov`.
pub fn day(unix_ms: i64) -> String {
	let l = local(unix_ms);
	format!("{} {}", l.day, month_name(l.month))
}

/// `Jan`…`Dec`, from 1–12.
pub fn month_name(month: u8) -> &'static str {
	MONTHS[usize::from(month.clamp(1, 12)) - 1]
}

/// A short figure for a chart's value axis, in the widget's format and unit: `0`, `50%`, `1.5G`,
/// `256K/s`, `12Mb/s`, `80°`, `3.1GHz`, `12.5k`. At most three significant figures.
pub fn axis(v: f64, format: Option<&str>, unit: Option<&str>, opts: Opts) -> String {
	if !v.is_finite() {
		return String::new();
	}
	if v == 0.0 {
		return "0".into();
	}
	let u = unit.filter(|u| !u.is_empty());
	match format.unwrap_or("") {
		"percent" => format!("{}%", short(v)),
		"bytes" => short_scaled(v, KIBI, &["B", "K", "M", "G", "T"]),
		"rate" => {
			if u.map_or(opts.network_bits, |u| u == BITS_PER_SECOND) {
				format!("{}b/s", short_scaled(v, KILO, &["", "k", "M", "G", "T"]))
			} else {
				format!("{}/s", short_scaled(v, KIBI, &["B", "K", "M", "G", "T"]))
			}
		}
		"temp" => format!("{}°", short(v)),
		"mhz" => {
			if v.abs() >= KILO {
				format!("{}GHz", short(v / KILO))
			} else {
				format!("{}MHz", short(v))
			}
		}
		"duration" => {
			let a = v.abs();
			let (n, u) = if a >= SECONDS_PER_DAY as f64 {
				(v / SECONDS_PER_DAY as f64, "d")
			} else if a >= SECONDS_PER_HOUR as f64 {
				(v / SECONDS_PER_HOUR as f64, "h")
			} else if a >= SECONDS_PER_MINUTE as f64 {
				(v / SECONDS_PER_MINUTE as f64, "m")
			} else {
				(v, "s")
			};
			format!("{}{u}", short(n))
		}
		f => {
			let u = match f {
				"watts" => Some(u.unwrap_or(WATT)),
				"wh" => Some(u.unwrap_or(WATT_HOUR)),
				_ => u,
			};
			// A long unit (`RPM`, `Mbit/s`) is left to the legend: an axis has no room for it.
			match u {
				Some(u) if u.chars().count() <= 2 => format!("{}{u}", short(v)),
				_ => short(v),
			}
		}
	}
}

/// Three significant figures at most, trailing zeros dropped; `k`, `M`, `G` from 10 000 on.
fn short(v: f64) -> String {
	let a = v.abs();
	let (n, suffix) = if a >= 1e9 {
		(v / 1e9, "G")
	} else if a >= 1e6 {
		(v / 1e6, "M")
	} else if a >= 1e4 {
		(v / 1e3, "k")
	} else {
		(v, "")
	};
	format!("{}{suffix}", figures(n))
}

fn figures(v: f64) -> String {
	let a = v.abs();
	let d = if a >= 100.0 {
		0
	} else if a >= 10.0 {
		1
	} else if a >= 1.0 {
		2
	} else {
		3
	};
	let s = round(v, d);
	if s.contains('.') {
		s.trim_end_matches('0').trim_end_matches('.').to_string()
	} else {
		s
	}
}

fn short_scaled(v: f64, base: f64, units: &[&str]) -> String {
	let mut a = v.abs();
	let mut i = 0;
	while a >= base && i < units.len() - 1 {
		a /= base;
		i += 1;
	}
	let mut text = figures(a);
	if text.parse::<f64>().is_ok_and(|r| r >= base) && i < units.len() - 1 {
		i += 1;
		text = figures(a / base);
	}
	let sign = if v < 0.0 { "-" } else { "" };
	format!("{sign}{text}{}", units[i])
}

// ---- local time --------------------------------------------------------------------------------

/// A moment as the local clock and calendar read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
	pub year: i32,
	/// 1–12.
	pub month: u8,
	/// 1–31.
	pub day: u8,
	pub hour: u8,
	pub minute: u8,
	pub second: u8,
	/// 0 Sunday … 6 Saturday.
	pub weekday: u8,
	/// Seconds east of UTC in effect.
	pub offset: i32,
}

/// `unix_ms` in this computer's zone.
pub fn local(unix_ms: i64) -> Local {
	tz::Zone::local().to_local(unix_ms)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
	let y = if m <= 2 { y - 1 } else { y };
	let era = y.div_euclid(400);
	let yoe = y - era * 400;
	let mp = (m + 9) % 12;
	let doy = (153 * mp + 2) / 5 + d - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	era * 146_097 + doe - 719_468
}

/// The date of a day since 1970-01-01: (year, month 1–12, day 1–31).
pub fn civil_from_days(z: i64) -> (i64, u8, u8) {
	let z = z + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z - era * 146_097;
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
	let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
	(yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Time zones without a crate: TZif files (RFC 8536) and POSIX `TZ` rules, as libc reads them.
pub mod tz {
	use super::{Local, civil_from_days, days_from_civil};
	use std::sync::OnceLock;

	const ZONE_DIRS: [&str; 3] = ["/usr/share/zoneinfo", "/etc/zoneinfo", "/usr/lib/zoneinfo"];
	/// What a POSIX rule's change happens at when it doesn't say: 02:00.
	const DEFAULT_CHANGE_S: i32 = 7200;

	/// A zone: its recorded transitions, then a rule for the times after them.
	#[derive(Clone, Debug, Default)]
	pub struct Zone {
		/// Unix seconds of each transition, growing.
		times: Vec<i64>,
		/// The UTC offset from each transition on.
		offsets: Vec<i32>,
		/// The offset before the first transition.
		first: i32,
		/// After the last transition (or always, without any).
		rule: Option<Rule>,
	}

	#[derive(Clone, Copy, Debug)]
	struct Rule {
		std: i32,
		dst: Option<Dst>,
	}

	#[derive(Clone, Copy, Debug)]
	struct Dst {
		offset: i32,
		start: Change,
		end: Change,
	}

	#[derive(Clone, Copy, Debug)]
	struct Change {
		day: Day,
		/// Seconds after the local midnight of that day (may be negative or past a day).
		at: i32,
	}

	#[derive(Clone, Copy, Debug)]
	enum Day {
		/// `Jn`: 1–365, February 29 never counted.
		Julian(u16),
		/// `n`: 0–365, leap days counted.
		Zero(u16),
		/// `Mm.w.d`: day `d` (0 Sunday) of week `w` (5 the last) of month `m`.
		Month(u8, u8, u8),
	}

	impl Zone {
		pub fn utc() -> Zone {
			Zone::fixed(0)
		}

		/// A zone always `offset` seconds east of UTC.
		pub fn fixed(offset: i32) -> Zone {
			Zone {
				rule: Some(Rule { std: offset, dst: None }),
				first: offset,
				..Zone::default()
			}
		}

		/// This computer's zone: `TZ` (a name, a file, or a POSIX rule), else `/etc/localtime`,
		/// else UTC. Read once. In tests, UTC: what they draw is then the same in every zone.
		pub fn local() -> &'static Zone {
			static LOCAL: OnceLock<Zone> = OnceLock::new();
			let tz = if cfg!(test) {
				Some("UTC0".to_owned())
			} else {
				std::env::var("TZ").ok()
			};
			LOCAL.get_or_init(|| Zone::from_env(tz.as_deref()))
		}

		fn from_env(tz: Option<&str>) -> Zone {
			let Some(tz) = tz else {
				return std::fs::read("/etc/localtime")
					.ok()
					.and_then(|b| Zone::tzif(&b))
					.unwrap_or_else(Zone::utc);
			};
			let name = tz.strip_prefix(':').unwrap_or(tz);
			if name.is_empty() {
				return Zone::utc();
			}
			let file = if name.starts_with('/') {
				std::fs::read(name).ok()
			} else if name.split('/').any(|p| p == "..") {
				None
			} else {
				let custom = std::env::var("TZDIR").ok();
				custom
					.iter()
					.map(String::as_str)
					.chain(ZONE_DIRS)
					.find_map(|dir| std::fs::read(format!("{dir}/{name}")).ok())
			};
			file.and_then(|b| Zone::tzif(&b))
				.or_else(|| Zone::posix(name))
				.unwrap_or_else(Zone::utc)
		}

		/// A TZif file's zone (versions 1 to 4).
		pub fn tzif(b: &[u8]) -> Option<Zone> {
			let header = |b: &[u8]| -> Option<[usize; 6]> {
				if b.len() < 44 || &b[..4] != b"TZif" {
					return None;
				}
				let mut n = [0usize; 6];
				for (i, c) in n.iter_mut().enumerate() {
					*c = u32::from_be_bytes(b[20 + 4 * i..24 + 4 * i].try_into().ok()?) as usize;
				}
				Some(n)
			};
			let [isut, isstd, leap, timecnt, typecnt, charcnt] = header(b)?;
			let wide = b[4] >= b'2';
			let (body, counts) = if wide {
				// Version 2 on: the 32-bit block is there for old readers; the 64-bit one follows.
				let v1_len = timecnt * 5 + typecnt * 6 + charcnt + leap * 8 + isstd + isut;
				let rest = b.get(44 + v1_len..)?;
				(rest.get(44..)?, header(rest)?)
			} else {
				(&b[44..], [isut, isstd, leap, timecnt, typecnt, charcnt])
			};
			let [isut, isstd, leap, timecnt, typecnt, charcnt] = counts;
			if typecnt == 0 {
				return None;
			}
			let tlen = if wide { 8 } else { 4 };
			let mut at = 0usize;
			let mut take = |n: usize| -> Option<&[u8]> {
				let s = body.get(at..at.checked_add(n)?)?;
				at += n;
				Some(s)
			};
			let times_raw = take(timecnt * tlen)?;
			let idx = take(timecnt)?;
			let types_raw = take(typecnt * 6)?;
			take(charcnt + leap * (tlen + 4) + isstd + isut)?;
			let footer = if wide { body.get(at..).and_then(footer_rule) } else { None };
			let types: Vec<(i32, bool)> = types_raw
				.as_chunks::<6>()
				.0
				.iter()
				.map(|c| (i32::from_be_bytes([c[0], c[1], c[2], c[3]]), c[4] != 0))
				.collect();
			let times: Vec<i64> = times_raw
				.chunks_exact(tlen)
				.map(|c| match c.try_into() {
					Ok(eight) => i64::from_be_bytes(eight),
					Err(_) => i64::from(i32::from_be_bytes([c[0], c[1], c[2], c[3]])),
				})
				.collect();
			let offsets = idx.iter().map(|&i| types.get(usize::from(i)).map_or(types[0].0, |t| t.0)).collect();
			// Before the first transition: time type 0 (RFC 8536).
			let first = types[0].0;
			let rule = footer.or_else(|| times.is_empty().then_some(Rule { std: first, dst: None }));
			Some(Zone {
				times,
				offsets,
				first,
				rule,
			})
		}

		/// A POSIX `TZ` rule: `EET-2EEST,M3.5.0/3,M10.5.0/4`, `UTC0`, `<+03>-3`.
		pub fn posix(s: &str) -> Option<Zone> {
			let rule = parse_rule(s)?;
			Some(Zone {
				rule: Some(rule),
				first: rule.std,
				..Zone::default()
			})
		}

		/// Seconds east of UTC at `unix_s`.
		pub fn offset(&self, unix_s: i64) -> i32 {
			match self.times.partition_point(|&t| t <= unix_s) {
				0 if !self.times.is_empty() => self.first,
				i if i == self.times.len() => match self.rule {
					Some(r) => r.offset(unix_s),
					None => self.offsets.last().copied().unwrap_or(self.first),
				},
				i => self.offsets[i - 1],
			}
		}

		/// `unix_ms` as this zone's clock and calendar read it.
		pub fn to_local(&self, unix_ms: i64) -> Local {
			let s = unix_ms.div_euclid(1000);
			let offset = self.offset(s);
			let l = s + i64::from(offset);
			let days = l.div_euclid(86_400);
			let secs = l.rem_euclid(86_400);
			let (y, month, day) = civil_from_days(days);
			Local {
				year: y as i32,
				month,
				day,
				hour: (secs / 3600) as u8,
				minute: (secs % 3600 / 60) as u8,
				second: (secs % 60) as u8,
				weekday: (days + 4).rem_euclid(7) as u8,
				offset,
			}
		}

		/// The Unix ms of a local date and time (`month` and `day` may run over: 13 is January
		/// of the next year, day 0 the last of the month before). A time a change skips reads as
		/// after it; one it repeats, as the first.
		pub fn unix_ms(&self, year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
			let m0 = month - 1;
			let y = year + m0.div_euclid(12);
			let m = m0.rem_euclid(12) + 1;
			let l = (days_from_civil(y, m, 1) + day - 1) * 86_400 + hour * 3600 + minute * 60;
			let guess = l - i64::from(self.offset(l));
			let t = l - i64::from(self.offset(guess));
			// A repeated hour: the earlier reading, if it is one.
			let earlier = l - i64::from(self.offset(t - 3600));
			let t = if earlier < t && earlier + i64::from(self.offset(earlier)) == l {
				earlier
			} else {
				t
			};
			t.saturating_mul(1000)
		}
	}

	impl Rule {
		fn offset(self, unix_s: i64) -> i32 {
			let Some(dst) = self.dst else {
				return self.std;
			};
			let year = civil_from_days((unix_s + i64::from(self.std)).div_euclid(86_400)).0;
			// Each change happens at a time of the clock in effect before it.
			let start = dst.start.unix(year, self.std);
			let end = dst.end.unix(year, dst.offset);
			let inside = if start < end {
				unix_s >= start && unix_s < end
			} else {
				!(unix_s >= end && unix_s < start)
			};
			if inside { dst.offset } else { self.std }
		}
	}

	impl Change {
		fn unix(self, year: i64, offset_before: i32) -> i64 {
			let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
			let jan1 = days_from_civil(year, 1, 1);
			let day = match self.day {
				Day::Julian(n) => jan1 + i64::from(n) - 1 + i64::from(leap && n >= 60),
				Day::Zero(n) => jan1 + i64::from(n),
				Day::Month(m, w, d) => {
					let first = days_from_civil(year, i64::from(m), 1);
					let wd = (first + 4).rem_euclid(7);
					let mut day = first + (i64::from(d) - wd).rem_euclid(7) + 7 * (i64::from(w) - 1);
					let next = days_from_civil(year, i64::from(m) + 1, 1);
					while day >= next {
						day -= 7;
					}
					day
				}
			};
			day * 86_400 + i64::from(self.at) - i64::from(offset_before)
		}
	}

	fn footer_rule(b: &[u8]) -> Option<Rule> {
		let s = std::str::from_utf8(b).ok()?.trim_matches('\n');
		if s.is_empty() { None } else { parse_rule(s) }
	}

	fn parse_rule(s: &str) -> Option<Rule> {
		let mut p = Parser { s: s.as_bytes(), at: 0 };
		p.name()?;
		// POSIX offsets are west of Greenwich: UTC+2 is written -2.
		let std = -p.time()?;
		if p.done() {
			return Some(Rule { std, dst: None });
		}
		p.name()?;
		let offset = if p.peek().is_some_and(|c| c != b',') {
			-p.time()?
		} else {
			std + 3600
		};
		let (start, end) = if p.done() {
			// No rule: the US one, as glibc assumes.
			(
				Change {
					day: Day::Month(3, 2, 0),
					at: DEFAULT_CHANGE_S,
				},
				Change {
					day: Day::Month(11, 1, 0),
					at: DEFAULT_CHANGE_S,
				},
			)
		} else {
			p.eat(b',')?;
			let start = p.change()?;
			p.eat(b',')?;
			let end = p.change()?;
			(start, end)
		};
		p.done().then_some(Rule {
			std,
			dst: Some(Dst { offset, start, end }),
		})
	}

	struct Parser<'a> {
		s: &'a [u8],
		at: usize,
	}

	impl Parser<'_> {
		fn peek(&self) -> Option<u8> {
			self.s.get(self.at).copied()
		}

		fn done(&self) -> bool {
			self.at >= self.s.len()
		}

		fn eat(&mut self, c: u8) -> Option<()> {
			(self.peek() == Some(c)).then(|| self.at += 1)
		}

		fn name(&mut self) -> Option<()> {
			let start = self.at;
			if self.eat(b'<').is_some() {
				while self.peek().is_some_and(|c| c != b'>') {
					self.at += 1;
				}
				self.eat(b'>')?;
			} else {
				while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
					self.at += 1;
				}
			}
			(self.at - start >= 3).then_some(())
		}

		fn number(&mut self) -> Option<i32> {
			let start = self.at;
			while self.peek().is_some_and(|c| c.is_ascii_digit()) {
				self.at += 1;
			}
			std::str::from_utf8(&self.s[start..self.at]).ok()?.parse().ok()
		}

		/// `[+-]hh[:mm[:ss]]` in seconds.
		fn time(&mut self) -> Option<i32> {
			let sign = match self.peek() {
				Some(b'-') => {
					self.at += 1;
					-1
				}
				Some(b'+') => {
					self.at += 1;
					1
				}
				_ => 1,
			};
			let hours = self.number()?;
			if hours > 167 {
				return None;
			}
			let mut secs = hours * 3600;
			for unit in [60, 1] {
				if self.eat(b':').is_none() {
					break;
				}
				secs += self.number()?.min(59) * unit;
			}
			Some(sign * secs)
		}

		fn change(&mut self) -> Option<Change> {
			let day = match self.peek()? {
				b'J' => {
					self.at += 1;
					Day::Julian(u16::try_from(self.number()?).ok().filter(|n| (1..=365).contains(n))?)
				}
				b'M' => {
					self.at += 1;
					let m = self.number()?;
					self.eat(b'.')?;
					let w = self.number()?;
					self.eat(b'.')?;
					let d = self.number()?;
					if !(1..=12).contains(&m) || !(1..=5).contains(&w) || !(0..=6).contains(&d) {
						return None;
					}
					Day::Month(m as u8, w as u8, d as u8)
				}
				_ => Day::Zero(u16::try_from(self.number()?).ok().filter(|n| *n <= 365)?),
			};
			let at = if self.eat(b'/').is_some() { self.time()? } else { DEFAULT_CHANGE_S };
			Some(Change { day, at })
		}
	}
}

/// One line of what the computer said, safe to write to a terminal: escape sequences (CSI, OSC and
/// the like) out, control characters (C0, C1, a line break too) and Unicode format characters
/// (bidirectional overrides, zero-width ones) as spaces, a tab as spaces to the next stop of 4.
/// What it sends is drawn through ratatui, which drops control characters, but this is also what
/// the command line prints, and what a status line or a dialog says.
pub fn clean(s: &str) -> String {
	let mut out = String::with_capacity(s.len());
	let mut chars = s.chars().peekable();
	while let Some(c) = chars.next() {
		match c {
			'\u{1b}' => skip_escape(&mut chars),
			'\t' => {
				let n = 4 - out.chars().count() % 4;
				out.extend(std::iter::repeat_n(' ', n));
			}
			c if c.is_control()
				|| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') =>
			{
				out.push(' ')
			}
			c => out.push(c),
		}
	}
	out.trim_end().to_owned()
}

/// Past an escape sequence: CSI (`ESC [ … final`), a string (OSC `ESC ]`, DCS `ESC P`, SOS, PM,
/// APC: up to BEL or `ESC \`), or ESC and the one after it.
fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars>) {
	match chars.next() {
		Some('[') => {
			for c in chars.by_ref() {
				if ('\u{40}'..='\u{7e}').contains(&c) {
					break;
				}
			}
		}
		Some(']' | 'P' | 'X' | '^' | '_') => {
			while let Some(c) = chars.next() {
				if c == '\u{7}' {
					break;
				}
				if c == '\u{1b}' {
					chars.next();
					break;
				}
			}
		}
		_ => {}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn what_the_computer_said_is_safe_to_print() {
		assert_eq!(clean("title\u{1b}]0;evil\u{7}x\u{202e}y"), "titlex y");
		assert_eq!(clean("a\u{1b}[1;31mred\u{1b}[0m b"), "ared b");
		assert_eq!(clean("Desk\n  Certificate:  0000\u{1b}[8m"), "Desk   Certificate:  0000");
		assert_eq!(clean("x\u{1b}]52;c;ZXZpbA==\u{1b}\\y\u{9b}2J\u{7}"), "xy 2J");
		assert_eq!(clean("\u{1b}Pq#0;2;0;0;0\u{1b}\\ok"), "ok");
		assert_eq!(clean("日本語 e\u{301}😀\u{2066}"), "日本語 e\u{301}😀");
	}

	fn fixtures() -> Vec<Value> {
		let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/formats.json")).unwrap();
		serde_json::from_str(&text).unwrap()
	}

	#[test]
	fn every_case_of_formats_json() {
		let cases = fixtures();
		assert!(cases.len() > 40);
		for c in &cases {
			let got = value(&c["value"], c["format"].as_str(), c["unit"].as_str(), Opts::default());
			assert_eq!(got.as_deref(), c["text"].as_str(), "{c}");
		}
	}

	#[test]
	fn halves_round_away_from_zero() {
		assert_eq!(round(12.25, 1), "12.3");
		assert_eq!(round(0.125, 2), "0.13");
		assert_eq!(round(2.5, 0), "3");
		assert_eq!(round(-2.5, 0), "-3");
		assert_eq!(round(9.995, 2), "10.00");
		assert_eq!(round(99.96, 1), "100.0");
		assert_eq!(round(1e21, 0), "1000000000000000000000");
		assert_eq!(round(1.5e-7, 2), "0.00");
		assert_eq!(round(0.00051, 3), "0.001");
		assert_eq!(round(f64::NAN, 1), "NaN");
		assert_eq!(round(f64::NEG_INFINITY, 1), "-Infinity");
	}

	#[test]
	fn no_minus_before_nothing() {
		let o = Opts::default();
		assert_eq!(round(-0.04, 1), "0.0");
		assert_eq!(round(-0.0, 0), "0");
		assert_eq!(number(-0.3, Some("integer"), Some(""), o), "0");
		assert_eq!(number(-0.2, Some("bytes"), None, Opts::default()), "0 B");
		assert_eq!(number(-2048.0, Some("bytes"), None, Opts::default()), "-2.00 KiB");
	}

	#[test]
	fn a_value_that_is_not_one_number() {
		let o = Opts::default();
		assert_eq!(value(&Value::Null, Some("percent"), Some("%"), o), None);
		assert_eq!(value(&serde_json::json!([1, 2]), Some("percent"), Some("%"), o), None);
		assert_eq!(
			value(&serde_json::json!("On battery"), Some("percent"), Some("%"), o).as_deref(),
			Some("On battery")
		);
		assert_eq!(value(&Value::Bool(true), Some("text"), Some(""), o).as_deref(), Some("yes"));
		assert_eq!(number(42.0, None, None, o), "42");
	}

	#[test]
	fn the_figure_and_its_unit_apart() {
		let o = Opts::default();
		assert_eq!(
			parts(16_000_000_000.0, Some("bytes"), Some("B"), o),
			("14.9".into(), Some("GiB".into()))
		);
		assert_eq!(parts(42.4, Some("percent"), Some("%"), o), ("42".into(), Some("%".into())));
		assert_eq!(parts(55.0, Some("temp"), Some(""), o), ("55".into(), Some("°C".into())));
		assert_eq!(
			parts(
				55.0,
				Some("temp"),
				None,
				Opts {
					fahrenheit: true,
					network_bits: false
				}
			)
			.1
			.as_deref(),
			Some("°F")
		);
		assert_eq!(parts(3.0, Some("duration"), Some("s"), o), ("1 min".into(), None));
		assert_eq!(parts(1.0, Some("bool"), Some(""), o), ("yes".into(), None));
	}

	#[test]
	fn units_after_their_figure() {
		assert_eq!(with_unit("12", Some("%")), "12%");
		assert_eq!(with_unit("12", Some("W")), "12 W");
		assert_eq!(with_unit("12", Some("")), "12");
		assert_eq!(with_unit("12", None), "12");
		assert_eq!(percent(12.5), "13%");
	}

	#[test]
	fn durations_shares_and_a_track_clock() {
		assert_eq!(duration(59.0), "1 min");
		assert_eq!(duration(f64::from(86400 * 2 + 3600 * 5 + 60)), "2 d 5 h");
		assert_eq!(duration(0.0), "0 min");
		assert_eq!(duration(f64::NAN), "0 min");
		assert_eq!(share(0.4), "<1%");
		assert_eq!(share(0.0), "0%");
		assert_eq!(share(42.0), "42%");
		assert_eq!(share(99.5), "100%");
		assert_eq!(track(187.0), "3:07");
		assert_eq!(track(3765.0), "1:02:45");
		assert_eq!(track(-5.0), "0:00");
		assert_eq!(ago(1.0), "now");
		assert_eq!(ago(12.7), "12 s");
		assert_eq!(ago(3600.0 * 2.0 + 300.0), "2 h 5 min");
		assert_eq!(span(600_000), "10 min");
		assert_eq!(span(86_400_000), "24 h");
		assert_eq!(span(7 * 86_400_000), "7 days");
		assert_eq!(span(30_000), "30 s");
	}

	#[test]
	fn axis_figures() {
		let o = Opts::default();
		let bits = Opts {
			fahrenheit: false,
			network_bits: true,
		};
		assert_eq!(axis(0.0, Some("bytes"), Some("B"), o), "0");
		assert_eq!(axis(50.0, Some("percent"), Some("%"), o), "50%");
		assert_eq!(axis(1_610_612_736.0, Some("bytes"), Some("B"), o), "1.5G");
		assert_eq!(axis(262_144.0, Some("rate"), Some("B/s"), o), "256K/s");
		assert_eq!(axis(1_048_576.0, Some("rate"), Some("B/s"), o), "1M/s");
		assert_eq!(axis(12_000_000.0, Some("rate"), Some("bit/s"), o), "12Mb/s");
		assert_eq!(axis(12_000_000.0, Some("rate"), None, bits), "12Mb/s");
		assert_eq!(axis(80.0, Some("temp"), Some("°C"), o), "80°");
		assert_eq!(axis(3100.0, Some("mhz"), Some("MHz"), o), "3.1GHz");
		assert_eq!(axis(12_500.0, Some("number"), Some(""), o), "12.5k");
		assert_eq!(axis(2400.0, Some("rpm"), Some("RPM"), o), "2400");
		assert_eq!(axis(25.0, Some("watts"), Some("W"), o), "25W");
		assert_eq!(axis(0.625, None, None, o), "0.625");
		assert_eq!(axis(187.5, None, None, o), "188");
		assert_eq!(axis(7200.0, Some("duration"), Some("s"), o), "2h");
		assert_eq!(axis(f64::NAN, None, None, o), "");
	}

	#[test]
	fn civil_dates() {
		assert_eq!(days_from_civil(1970, 1, 1), 0);
		assert_eq!(civil_from_days(0), (1970, 1, 1));
		assert_eq!(days_from_civil(2026, 11, 30), 20_787);
		assert_eq!(civil_from_days(20_787), (2026, 11, 30));
		assert_eq!(civil_from_days(-1), (1969, 12, 31));
		for d in [-800_000, -1, 0, 59, 11_016, 20_787, 2_000_000] {
			let (y, m, dd) = civil_from_days(d);
			assert_eq!(days_from_civil(y, i64::from(m), i64::from(dd)), d);
		}
	}

	#[test]
	fn posix_zones() {
		let kyiv = tz::Zone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
		// 2026-11-30 14:41:32 UTC is 16:41:32 in Kyiv, a Monday; 2026-07-01 12:00 UTC is 15:00 in summer.
		let l = kyiv.to_local(1_796_049_692_000);
		assert_eq!(
			(l.year, l.month, l.day, l.hour, l.minute, l.second, l.weekday),
			(2026, 11, 30, 16, 41, 32, 1)
		);
		assert_eq!(kyiv.to_local(1_782_907_200_000).hour, 15);
		// Summer time starts 2026-03-29 01:00 UTC and ends 2026-10-25 01:00 UTC.
		assert_eq!(kyiv.offset(1_774_746_000 - 1), 7200);
		assert_eq!(kyiv.offset(1_774_746_000), 10_800);
		assert_eq!(kyiv.offset(1_792_890_000 - 1), 10_800);
		assert_eq!(kyiv.offset(1_792_890_000), 7200);
		assert_eq!(kyiv.unix_ms(2026, 11, 30, 16, 41), 1_796_049_660_000);
		// The hour 03:00–04:00 of 2026-10-25 comes twice: the first, in summer time.
		assert_eq!(kyiv.unix_ms(2026, 10, 25, 3, 30), (1_792_890_000 - 1800) * 1000);
		// Southern hemisphere: summer time across the new year.
		let sydney = tz::Zone::posix("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
		assert_eq!(sydney.offset(1_767_225_600), 39_600);
		assert_eq!(sydney.offset(1_782_907_200), 36_000);
		assert_eq!(tz::Zone::posix("<+03>-3").unwrap().offset(0), 10_800);
		assert_eq!(tz::Zone::posix("UTC0").unwrap().offset(1_000_000_000), 0);
		assert!(tz::Zone::posix("").is_none());
		assert!(tz::Zone::posix("EST5EDT,M3.2.0").is_none());
	}

	#[test]
	fn zone_files_read_as_their_rule() {
		// Whatever this computer's zone, a moment read locally and back is the same moment.
		let Ok(bytes) = std::fs::read("/etc/localtime") else { return };
		let zone = tz::Zone::tzif(&bytes).expect("a TZif file");
		let t = 1_796_049_692;
		let l = zone.to_local(t * 1000);
		let back = zone.unix_ms(
			i64::from(l.year),
			i64::from(l.month),
			i64::from(l.day),
			i64::from(l.hour),
			i64::from(l.minute),
		);
		assert_eq!(back, (t - 32) * 1000);
		assert!(tz::Zone::tzif(b"nope").is_none());
		assert!(tz::Zone::tzif(&bytes[..50]).is_none());
		// Kyiv's file, where it is installed, agrees with its rule.
		for dir in ["/usr/share/zoneinfo", "/etc/zoneinfo"] {
			if let Ok(b) = std::fs::read(format!("{dir}/Europe/Kyiv")) {
				let file = tz::Zone::tzif(&b).unwrap();
				let rule = tz::Zone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
				for t in [1_774_746_000 - 1, 1_774_746_000, 1_792_890_000, 1_796_049_692, 2_500_000_000] {
					assert_eq!(file.offset(t), rule.offset(t), "{t}");
				}
				assert_eq!(file.offset(0), 10_800);
			}
		}
	}

	#[test]
	fn times_read_locally() {
		let t = 1_796_049_692_000;
		assert_eq!(clock(t, false).len(), 8);
		assert!(clock(t, true).starts_with("2026-11-"));
		assert_eq!(time(1_796_049_692.0, false), time(1_796_049_692_000.0, true));
		let o = Opts::default();
		assert_eq!(
			number(1_796_049_692.0, Some("time"), None, o),
			number(1_796_049_692_000.0, Some("time"), None, o)
		);
		assert_eq!(month_name(11), "Nov");
		assert_eq!(month_name(0), "Jan");
	}
}
