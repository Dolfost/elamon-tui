//! What a table's rows need besides drawing, as the page's tables.js has it: search, an order kept
//! here until the service sends the one asked for, its bars, its row actions' parameters, and the
//! address a row's link opens at. Pure.
use std::cmp::Ordering;

use serde_json::{Map, Value};

use crate::proto::{Row, Widget};

/// "top": a quarter above the column's largest.
const TOP_HEADROOM: f64 = 1.25;
/// What a link's address says about the computer itself: this client reaches it at another.
const LOCAL_HOSTS: [&str; 4] = ["{host}", "localhost", "127.0.0.1", "[::1]"];

/// A value as text, for searching: a string as it is, a number or a bool as JSON writes it.
fn text(v: &Value) -> Option<String> {
	match v {
		Value::String(s) => Some(s.clone()),
		Value::Number(n) => Some(n.to_string()),
		Value::Bool(b) => Some(b.to_string()),
		_ => None,
	}
}

fn num(v: Option<&Value>) -> Option<f64> {
	v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// Whether a column (or an `expand` field) holds words rather than figures.
pub fn is_text(format: Option<&str>) -> bool {
	format.is_none_or(|f| f == "text")
}

/// The fields a table's search looks in: those the service names, or its text columns.
pub fn search_fields(w: &Widget) -> Vec<String> {
	if w.get("search_fields").is_some() {
		return w.strings("search_fields");
	}
	w.list("columns")
		.iter()
		.filter(|c| is_text(c.get("format").and_then(Value::as_str)))
		.filter_map(|c| c.get("field").and_then(Value::as_str).map(str::to_owned))
		.collect()
}

/// Whether one of `fields` of `row`, as text, holds `query` (already lowercase and trimmed).
pub fn matches(row: &Row, fields: &[String], query: &str) -> bool {
	query.is_empty()
		|| fields
			.iter()
			.any(|f| row.f.get(f).and_then(text).is_some_and(|t| t.to_lowercase().contains(query)))
}

/// `rows` where one of `fields` holds `query`, whatever the case; all of them for a blank one.
pub fn search(rows: Vec<Row>, fields: &[String], query: &str) -> Vec<Row> {
	let q = query.trim().to_lowercase();
	if q.is_empty() {
		return rows;
	}
	rows.into_iter().filter(|r| matches(r, fields, &q)).collect()
}

/// `rows` by the number in `field`, largest first, a row without it last; stable, so rows the
/// service sent in that order already stay as they are. Words aren't ordered here: the service's
/// order of them may not be this client's, and the stream sends the order asked for soon enough.
pub fn order_desc(rows: &mut [Row], field: &str) {
	let numbers = rows
		.iter()
		.all(|r| r.f.get(field).is_none_or(|v| v.is_null() || num(Some(v)).is_some()));
	if !numbers {
		return;
	}
	rows.sort_by(|a, b| match (num(a.f.get(field)), num(b.f.get(field))) {
		(Some(x), Some(y)) => y.partial_cmp(&x).unwrap_or(Ordering::Equal),
		(Some(_), None) => Ordering::Less,
		(None, Some(_)) => Ordering::Greater,
		(None, None) => Ordering::Equal,
	});
}

/// How much of the bar of a column is filled in each of `rows`, 0 to 1; none where it can't be
/// told. Full at a number, at a field of the row, or at "top", a quarter above the column's largest.
pub fn bar_fractions(rows: &[Row], field: &str, max: &Value) -> Vec<Option<f64>> {
	let top = || {
		rows.iter()
			.filter_map(|r| num(r.f.get(field)))
			.fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
			.map(|m| m * TOP_HEADROOM)
	};
	let top = if max.as_str() == Some("top") { top() } else { None };
	rows.iter()
		.map(|r| {
			let v = num(r.f.get(field))?;
			let full = match max {
				Value::Number(n) => n.as_f64()?,
				Value::String(s) if s == "top" => top?,
				Value::String(s) => num(r.f.get(s))?,
				_ => return None,
			};
			(full > 0.0).then(|| (v / full).clamp(0.0, 1.0))
		})
		.collect()
}

/// `template`'s values with each that is exactly "{field}" taken from the row as the value it is
/// there (a number stays a number); one whose field the row lacks is left out.
pub fn fill_params(template: &Map<String, Value>, row: &Map<String, Value>) -> Map<String, Value> {
	let mut out = Map::new();
	for (k, v) in template {
		let field = v
			.as_str()
			.and_then(|s| s.strip_prefix('{'))
			.and_then(|s| s.strip_suffix('}'))
			.filter(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
		match field {
			Some(f) => {
				if let Some(x) = row.get(f).filter(|x| !x.is_null()) {
					out.insert(k.clone(), x.clone());
				}
			}
			None => {
				out.insert(k.clone(), v.clone());
			}
		}
	}
	out
}

/// A link's address as this client opens it: "{host}", "localhost" and the loopback address in the
/// host's place become `host`, the address this client reaches the computer at; "{host}" elsewhere
/// becomes it too. A bare host:port gets http://. The rest is left as it is (the page's linkUrl).
pub fn link_url(url: &str, host: &str) -> String {
	let h = if host.contains(':') && !host.starts_with('[') {
		format!("[{host}]")
	} else {
		host.to_owned()
	};
	let url = url.trim();
	let u = if has_scheme(url) { url.to_owned() } else { format!("http://{url}") };
	let start = u.find("://").map_or(0, |i| i + 3);
	let end = u[start..].find(['/', '?', '#']).map_or(u.len(), |i| start + i);
	let authority = &u[start..end];
	let at = authority.rfind('@').map_or(0, |i| i + 1);
	let (user, host_port) = authority.split_at(at);
	let split = if host_port.starts_with('[') {
		host_port.find(']').map_or(host_port.len(), |i| i + 1)
	} else {
		host_port.rfind(':').unwrap_or(host_port.len())
	};
	let (name, port) = host_port.split_at(split);
	let name = if LOCAL_HOSTS.iter().any(|l| l.eq_ignore_ascii_case(name)) {
		h.as_str()
	} else {
		name
	};
	let rest = u[end..].replace("{host}", &h);
	format!("{}{user}{name}{port}{rest}", &u[..start])
}

fn has_scheme(url: &str) -> bool {
	let Some(i) = url.find("://") else { return false };
	let scheme = &url[..i];
	scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
		&& scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// Whether `url` is a web page this client may hand to a browser: http or https, with a host, no
/// user name before it (`http://good.example@elsewhere/` goes elsewhere), and nothing but what
/// RFC 3986 writes a URL with (no space, control, backslash, which a browser reads as a slash, nor
/// a character a browser would turn into another). Anything else a service might give (file:,
/// javascript:, another program's scheme, an odd one) is only shown.
pub fn is_web_link(url: &str) -> bool {
	let allowed = |c: char| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c);
	if !url.chars().all(allowed) {
		return false;
	}
	let Some(i) = url.find("://") else { return false };
	let scheme = url[..i].to_ascii_lowercase();
	let rest = &url[i + 3..];
	let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
	(scheme == "http" || scheme == "https") && !authority.is_empty() && !authority.starts_with(':') && !authority.contains('@')
}
