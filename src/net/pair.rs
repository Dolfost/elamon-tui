//! Pairing: an `elamon://pair?…` link read, or a computer's address; the certificate a computer
//! presents, noted for the person to compare; `POST /api/v1/pair` over the certificate pinned.
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::client::{Error, base_url, hello_at, normal_host, read_answer, transport, valid_host};
use super::tls;
use crate::proto::{Hello, PairAnswer, PairRequest};

/// The service's port unless a link or an address says another.
pub const DEFAULT_PORT: u16 = 47823;
/// A link holds at most this many addresses and names.
const LINK_HOSTS_MAX: usize = 8;
/// How long the person at `elamond pair` may take to let this client in (the service asks for 90 s).
pub const PAIR_WAIT: Duration = Duration::from_secs(100);

/// What `elamond pair`'s link (its QR code) holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
	pub id: String,
	pub name: String,
	pub port: u16,
	pub fingerprint: String,
	pub code: String,
	pub hosts: Vec<String>,
}

/// What `pair` was given: a link, or the address of a computer (and maybe its port).
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
	Link(Link),
	Host { host: String, port: Option<u16> },
}

fn is_code(s: &str) -> bool {
	s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit())
}

/// A code as typed: digits only, spaces and dashes left out (`elamond pair` prints `123 456`).
pub fn clean_code(s: &str) -> Option<String> {
	let digits: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
	is_code(&digits).then_some(digits)
}

/// Reads an `elamon://pair?v=1&id=…&name=…&port=…&fp=…&code=…&h=…` link; refused whole for
/// anything off (as the app refuses it).
pub fn parse_link(s: &str) -> Result<Link, String> {
	let url = url::Url::parse(s.trim()).map_err(|e| format!("not a link: {e}"))?;
	if url.scheme() != "elamon" || url.host_str() != Some("pair") {
		return Err("not an elamon://pair link".into());
	}
	let q = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
	if q("v").as_deref() != Some("1") {
		return Err("a pairing link of another version: update elamon-tui".into());
	}
	let id = q("id")
		.filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
		.ok_or("the link has no computer id")?;
	let fingerprint = q("fp")
		.filter(|f| tls::is_fingerprint(f))
		.ok_or("the link has no certificate fingerprint")?
		.to_ascii_lowercase();
	let code = q("code").filter(|c| is_code(c)).ok_or("the link has no six-digit code")?;
	let port = match q("port") {
		Some(p) => p.parse::<u16>().ok().filter(|p| *p > 0).ok_or("the link's port isn't one")?,
		None => DEFAULT_PORT,
	};
	let mut hosts = Vec::new();
	for h in q("h").unwrap_or_default().split(',').filter(|h| !h.is_empty()) {
		if !valid_host(h) {
			return Err(format!("the link's address “{h}” isn't an address or a name"));
		}
		hosts.push(normal_host(h));
	}
	if hosts.is_empty() {
		return Err("the link has no address to reach the computer at".into());
	}
	if hosts.len() > LINK_HOSTS_MAX {
		return Err("the link has more addresses than a link holds".into());
	}
	Ok(Link {
		id: id.to_ascii_lowercase(),
		name: q("name").unwrap_or_default(),
		port,
		fingerprint,
		code,
		hosts,
	})
}

/// A link, or `host`, `host:port`, `[v6]:port`, `v6`.
pub fn parse_target(s: &str) -> Result<Target, String> {
	let s = s.trim();
	if s.starts_with("elamon:") {
		return parse_link(s).map(Target::Link);
	}
	let (host, port) = if let Some(rest) = s.strip_prefix('[') {
		let (h, after) = rest.split_once(']').ok_or("an IPv6 address without its closing ]")?;
		match after {
			"" => (h, None),
			p => (h, Some(p.strip_prefix(':').ok_or("a port goes after a colon")?)),
		}
	} else if s.matches(':').count() == 1 {
		let (h, p) = s.split_once(':').unwrap_or((s, ""));
		(h, Some(p))
	} else {
		(s, None)
	};
	let port = match port {
		Some(p) => Some(
			p.parse::<u16>()
				.ok()
				.filter(|p| *p > 0)
				.ok_or_else(|| format!("“{p}” isn't a port"))?,
		),
		None => None,
	};
	if !valid_host(host) {
		return Err(format!("“{host}” isn't an address or a name"));
	}
	Ok(Target::Host {
		host: normal_host(host),
		port,
	})
}

/// The certificate the computer at `host` presents, its SHA-256, without trusting it: the
/// handshake is refused once the certificate is seen, and nothing is sent.
pub async fn presented_fingerprint(host: &str, port: u16) -> Result<String, Error> {
	let recorder = Arc::new(tls::Recorder::new());
	let http = tls::http(recorder.clone()).map_err(|e| Error::Protocol(e.to_string()))?;
	let tried = http
		.get(format!("{}/api/v1/hello", base_url(host, port)))
		.timeout(Duration::from_secs(10))
		.send()
		.await;
	match (recorder.seen(), tried) {
		(Some(fp), _) => Ok(fp),
		(None, Err(e)) => Err(transport(&e)),
		(None, Ok(_)) => Err(Error::Protocol("the connection went on without a certificate".into())),
	}
}

/// An HTTP client that trusts only the certificate `fingerprint`.
pub fn pinned(fingerprint: &str) -> Result<reqwest::Client, Error> {
	tls::http(Arc::new(tls::Pinned::new(fingerprint))).map_err(|e| Error::Protocol(e.to_string()))
}

/// `hello` at `host`, over the pinned certificate.
pub async fn hello(http: &reqwest::Client, host: &str, port: u16) -> Result<Hello, Error> {
	hello_at(http, host, port).await
}

/// `POST /api/v1/pair`: answered once the person at `elamond pair` decides (or at once with `--yes`).
pub async fn pair(http: &reqwest::Client, host: &str, port: u16, req: &PairRequest) -> Result<PairAnswer, Error> {
	let res = http
		.post(format!("{}/api/v1/pair", base_url(host, port)))
		.json(req)
		.timeout(PAIR_WAIT)
		.send()
		.await
		.map_err(|e| transport(&e))?;
	let v: Value = read_answer(res).await?;
	let a: PairAnswer = serde_json::from_value(v).map_err(|e| Error::Protocol(e.to_string()))?;
	if a.token.is_empty() {
		return Err(Error::Protocol("no token in the answer".into()));
	}
	Ok(a)
}

#[cfg(test)]
mod tests {
	use super::*;

	const FP: &str = "1f0e8d2c3b4a59687766554433221100ffeeddccbbaa99887766554433221100";
	const ID: &str = "0123456789abcdef0123456789abcdef";

	#[test]
	fn a_link_read_whole_or_refused() {
		let link =
			format!("elamon://pair?v=1&id={ID}&name=Desk%20PC&port=47823&fp={FP}&code=123456&h=192.0.2.10,%5Bfd00::1%5D,desk.example.net");
		let l = parse_link(&link).expect("link");
		assert_eq!(l.id, ID);
		assert_eq!(l.name, "Desk PC");
		assert_eq!(l.code, "123456");
		assert_eq!(l.hosts, vec!["192.0.2.10", "fd00::1", "desk.example.net"]);
		assert!(parse_link(&link.replace("v=1", "v=2")).is_err());
		assert!(parse_link(&link.replace("code=123456", "code=12345")).is_err());
		assert!(parse_link(&link.replace(",desk.example.net", ",desk example")).is_err());
		assert!(parse_link(&link.replace(&format!("fp={FP}"), "fp=abc")).is_err());
		let nine = (1..=9).map(|i| format!("192.0.2.{i}")).collect::<Vec<_>>().join(",");
		assert!(parse_link(&link.replace("192.0.2.10", &nine)).is_err());
		assert!(parse_link(&format!("elamon://pair?v=1&id={ID}&fp={FP}&code=123456&h=")).is_err());
		assert!(matches!(parse_target(&link), Ok(Target::Link(_))));
	}

	#[test]
	fn an_address_with_or_without_its_port() {
		let t = |s: &str| parse_target(s);
		assert_eq!(
			t("192.0.2.10"),
			Ok(Target::Host {
				host: "192.0.2.10".into(),
				port: None
			})
		);
		assert_eq!(
			t("Desk.local:4000"),
			Ok(Target::Host {
				host: "desk.local".into(),
				port: Some(4000)
			})
		);
		assert_eq!(
			t("[fd00::1]:47823"),
			Ok(Target::Host {
				host: "fd00::1".into(),
				port: Some(47823)
			})
		);
		assert_eq!(
			t("fd00::1"),
			Ok(Target::Host {
				host: "fd00::1".into(),
				port: None
			})
		);
		assert!(t("desk:port").is_err());
		assert!(t("https://desk").is_err());
		assert_eq!(clean_code("123 456").as_deref(), Some("123456"));
		assert_eq!(clean_code("12345"), None);
	}
}
