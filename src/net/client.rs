//! Talking to one paired computer: its pinned certificate, its token, `Elamon-Client`, and the
//! addresses it can be reached at, tried in order, the one that worked last first. Every time a
//! connection is chosen anew, `hello` is asked first and the computer is taken only with the
//! paired id. Errors come back as `Error`, which says in words what went wrong.
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::tls;
use crate::format::clean;
use crate::proto::{API, ErrorBody, Hello};

/// At most this many addresses are kept for a computer.
pub const HOSTS_MAX: usize = 16;
/// A request (but the stream, and pairing) gives up after this.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// `hello`, when trying an address, gives up sooner: the next one may answer.
const HELLO_TIMEOUT: Duration = Duration::from_secs(6);

/// An answer that isn't 2xx: its status, and the service's `error` code and `message`.
#[derive(Debug, Clone)]
pub struct ApiError {
	pub status: u16,
	pub code: String,
	pub message: Option<String>,
}

impl ApiError {
	fn from_body(status: u16, text: &str) -> ApiError {
		let body: Option<Value> = serde_json::from_str(text).ok();
		let parsed = body
			.as_ref()
			.and_then(|b| serde_json::from_value::<ErrorBody>(b.clone()).ok())
			.filter(|e| !e.error.is_empty());
		match parsed {
			Some(e) => ApiError {
				status,
				code: e.error,
				message: e.message,
			},
			None => {
				let said = text.trim();
				ApiError {
					status,
					code: format!("http_{status}"),
					message: (!said.is_empty()).then(|| said.chars().take(200).collect()),
				}
			}
		}
	}
}

#[derive(Debug, Clone)]
pub enum Error {
	/// The service answered, refusing: its code and message.
	Api(Box<ApiError>),
	/// The computer couldn't be reached (at any of its addresses): why, last.
	Unreachable(String),
	/// Something answered with another certificate than the one pinned.
	Certificate,
	/// A computer with the pinned certificate answered with another id.
	WrongComputer { id: String },
	/// It speaks another API than this client.
	Version { api: u64 },
	/// The answer wasn't what the protocol says.
	Protocol(String),
}

impl Error {
	pub fn code(&self) -> Option<&str> {
		match self {
			Error::Api(e) => Some(&e.code),
			_ => None,
		}
	}

	pub fn is_unauthorized(&self) -> bool {
		matches!(self, Error::Api(e) if e.status == 401)
	}

	/// What to tell the person, in words; what the computer put in them made safe to print.
	pub fn words(&self) -> String {
		clean(&self.said())
	}

	fn said(&self) -> String {
		match self {
			Error::Api(e) => api_words(e),
			Error::Unreachable(why) => format!("Can't reach the computer ({why})"),
			Error::Certificate => {
				"The computer's certificate isn't the one this client paired with. If elamond rotate-cert ran there, forget it here and pair again; otherwise something else answers at its address.".into()
			}
			Error::WrongComputer { id } => format!("Another computer answered there (id {id}): not the one this client paired with"),
			Error::Version { api } => format!("The computer speaks API {api}; this client speaks {API}. Update elamond or elamon-tui."),
			Error::Protocol(why) => format!("The computer's answer wasn't understood: {why}"),
		}
	}
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.words())
	}
}

impl std::error::Error for Error {}

/// The service's refusals in words, by code (as the page's errors.js and the app's Errors.kt).
fn api_words(e: &ApiError) -> String {
	let said = e.message.as_deref().map(clean).unwrap_or_default();
	match e.code.as_str() {
		"failed" => match said.as_str() {
			"" => "It didn't work".into(),
			"not_applied" => "The monitor didn't change in time. Check it at the computer, or try again.".into(),
			"waiting_for_a_screen" => "It turns on once a screen wakes up: no screen shows a picture now.".into(),
			"timed_out" => "Timed out".into(),
			_ => said,
		},
		"bad_param" => format!(
			"The computer didn't take the value of “{}”",
			if said.is_empty() { "?" } else { &said }
		),
		"confirm_required" if !said.is_empty() => format!("The computer asks for “{said}” to be typed in first. Try again to type it."),
		"confirm_required" => "The computer asks for this to be typed in before it runs".into(),
		"unauthorized" => "The computer no longer accepts this client: it was unpaired there. Pair again (elamon-tui pair).".into(),
		"control_disabled" => "Control is off on this computer".into(),
		"not_permitted" => "The computer didn't allow that".into(),
		"wrong_code" => "Wrong code. Check the digits elamond pair shows; after too many wrong codes it needs a new one.".into(),
		"no_pairing" => {
			"The computer isn't waiting for a client. Run elamond pair on it first, or wait until the one asking now is answered.".into()
		}
		"pair_declined" => "The computer didn't allow this client. Run elamond pair again and answer y.".into(),
		"too_many_phones" => {
			"The computer has as many clients paired as it takes. Revoke one there with elamond revoke, then pair again.".into()
		}
		"not_found" => "It's gone (or the computer's elamond is too old for it)".into(),
		"no_such_process" => "That process has already ended".into(),
		"no_such_action" => "The computer no longer offers that action, or can't do it now".into(),
		"no_such_dashboard" => "That page is no longer in what this computer shows this client".into(),
		"no_such_widget" => "That graph, timeline or log is no longer in what this computer shows this client".into(),
		"no_such_stream" => "The connection to the computer was renewed. Try again.".into(),
		"no_art" => "The player has no cover for this track".into(),
		"unknown_signal" => "The computer doesn't know that signal".into(),
		"bad_sort" => "That table can't be sorted that way".into(),
		"storage" => "The computer couldn't save it".into(),
		"not_allowed" => "This client's role on the computer doesn't allow that".into(),
		"process_changed" => "That process has ended or been replaced, so nothing was sent to it.".into(),
		"rekey_refused" => "The computer didn't take a new key for this client".into(),
		code if code.starts_with("http_") => {
			if said.is_empty() {
				format!("The computer answered HTTP {}", e.status)
			} else {
				format!("The computer answered HTTP {}: {said}", e.status)
			}
		}
		code => format!("The computer said: {code}"),
	}
}

/// Whether `s` is an address or a name a computer may be reached at: an IPv4 or IPv6 address
/// (with or without brackets) or a DNS name. Anything else is never tried.
pub fn valid_host(s: &str) -> bool {
	let s = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(s);
	if s.parse::<IpAddr>().is_ok() {
		return true;
	}
	let name = s.strip_suffix('.').unwrap_or(s);
	!name.is_empty()
		&& name.len() <= 253
		&& name.split('.').all(|l| {
			!l.is_empty()
				&& l.len() <= 63
				&& !l.starts_with('-')
				&& !l.ends_with('-')
				&& l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
		})
}

/// A host as kept: an IPv6 address without brackets, a name in lower case without its final dot.
pub fn normal_host(s: &str) -> String {
	let s = s.trim();
	let s = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(s);
	if s.parse::<IpAddr>().is_ok() {
		s.to_owned()
	} else {
		s.strip_suffix('.').unwrap_or(s).to_ascii_lowercase()
	}
}

/// `https://host:port`, an IPv6 address in brackets.
pub fn base_url(host: &str, port: u16) -> String {
	if host.contains(':') {
		format!("https://[{host}]:{port}")
	} else {
		format!("https://{host}:{port}")
	}
}

/// A reqwest error as this client tells it.
pub(crate) fn transport(e: &reqwest::Error) -> Error {
	if tls::is_certificate_error(e) {
		return Error::Certificate;
	}
	let why = if e.is_timeout() {
		"no answer in time".to_owned()
	} else if e.is_connect() {
		// The innermost cause says it best: "Connection refused", "No route to host".
		let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
		let mut last = String::from("can't connect");
		while let Some(x) = cur {
			last = x.to_string();
			cur = x.source();
		}
		// "Connection refused (os error 111)": the words, without the number.
		let words = match last.find(" (os error") {
			Some(i) => last[..i].to_owned(),
			None => last,
		};
		let mut c = words.chars();
		c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or(words)
	} else {
		e.to_string()
	};
	Error::Unreachable(why)
}

/// Reads an answer: its JSON (null for an empty body), or the service's refusal.
pub(crate) async fn read_answer(res: reqwest::Response) -> Result<Value, Error> {
	let status = res.status();
	let text = res.text().await.map_err(|e| transport(&e))?;
	if !status.is_success() {
		return Err(Error::Api(Box::new(ApiError::from_body(status.as_u16(), &text))));
	}
	if text.trim().is_empty() {
		return Ok(Value::Null);
	}
	serde_json::from_str(&text).map_err(|e| Error::Protocol(e.to_string()))
}

/// `GET /api/v1/hello` at one address, over `http` (pinned, or not to be used for more).
pub async fn hello_at(http: &reqwest::Client, host: &str, port: u16) -> Result<Hello, Error> {
	let res = http
		.get(format!("{}/api/v1/hello", base_url(host, port)))
		.timeout(HELLO_TIMEOUT)
		.send()
		.await
		.map_err(|e| transport(&e))?;
	let v = read_answer(res).await?;
	serde_json::from_value(v).map_err(|e| Error::Protocol(e.to_string()))
}

/// What a client of one computer needs of its pairing.
#[derive(Debug, Clone)]
pub struct Paired {
	pub id: String,
	pub fingerprint: String,
	pub token: String,
	pub port: u16,
	pub hosts: Vec<String>,
}

/// A paired computer, as requests reach it. Cheap to clone: the clones share their addresses.
#[derive(Clone)]
pub struct Client {
	inner: Arc<Inner>,
}

struct Inner {
	http: reqwest::Client,
	id: String,
	token: String,
	port: u16,
	/// The addresses to try, in order: the one that worked last first.
	hosts: Mutex<Vec<String>>,
	/// The address requests go to now; none until one answered with the right id.
	current: Mutex<Option<String>>,
	/// Told the addresses whenever their order or list changes, to keep them.
	on_hosts: Box<dyn Fn(Vec<String>) + Send + Sync>,
}

impl Client {
	pub fn new(p: &Paired, on_hosts: impl Fn(Vec<String>) + Send + Sync + 'static) -> anyhow::Result<Client> {
		let http = tls::http(Arc::new(tls::Pinned::new(&p.fingerprint)))?;
		let mut hosts: Vec<String> = Vec::new();
		for h in &p.hosts {
			let h = normal_host(h);
			if valid_host(&h) && !hosts.contains(&h) {
				hosts.push(h);
			}
		}
		hosts.truncate(HOSTS_MAX);
		Ok(Client {
			inner: Arc::new(Inner {
				http,
				id: p.id.clone(),
				token: p.token.clone(),
				port: p.port,
				hosts: Mutex::new(hosts),
				current: Mutex::new(None),
				on_hosts: Box::new(on_hosts),
			}),
		})
	}

	pub fn hosts(&self) -> Vec<String> {
		self.inner.hosts.lock().map(|h| h.clone()).unwrap_or_default()
	}

	pub fn current(&self) -> Option<String> {
		self.inner.current.lock().ok().and_then(|c| c.clone())
	}

	fn set_current(&self, host: Option<String>) {
		if let Ok(mut c) = self.inner.current.lock() {
			*c = host;
		}
	}

	/// Chooses the address to use: each in order, `hello` asked and the paired id checked. The one
	/// that answers becomes the first to try from then on.
	pub async fn connect(&self) -> Result<Hello, Error> {
		let hosts = self.hosts();
		let mut worst = Error::Unreachable("no address to reach it at".into());
		for host in hosts {
			match hello_at(&self.inner.http, &host, self.inner.port).await {
				Ok(h) if h.id != self.inner.id => worst = Error::WrongComputer { id: h.id },
				Ok(h) if h.api != API => return Err(Error::Version { api: h.api }),
				Ok(h) => {
					self.set_current(Some(host.clone()));
					self.promote(&host);
					return Ok(h);
				}
				// What says most of why: a certificate or another computer, before "can't reach".
				Err(e) => {
					if matches!(worst, Error::Unreachable(_)) {
						worst = e;
					}
				}
			}
		}
		self.set_current(None);
		Err(worst)
	}

	/// `host` first among the addresses.
	fn promote(&self, host: &str) {
		let changed = {
			let Ok(mut hosts) = self.inner.hosts.lock() else { return };
			if hosts.first().map(String::as_str) == Some(host) {
				None
			} else {
				hosts.retain(|h| h != host);
				hosts.insert(0, host.to_owned());
				hosts.truncate(HOSTS_MAX);
				Some(hosts.clone())
			}
		};
		if let Some(h) = changed {
			(self.inner.on_hosts)(h);
		}
	}

	/// Where the computer says it is now (`endpoints`, from an answer over the pinned certificate
	/// and to this token): added to the addresses tried, after the one in use.
	pub fn adopt_endpoints(&self, endpoints: &[String]) {
		let current = self.current();
		let changed = {
			let Ok(mut hosts) = self.inner.hosts.lock() else { return };
			let mut next: Vec<String> = Vec::new();
			// The one in use, else the one that worked last, stays first.
			let first = current.or_else(|| hosts.first().cloned());
			let candidates = first
				.into_iter()
				.chain(endpoints.iter().map(|e| normal_host(e)))
				.chain(hosts.iter().cloned());
			for h in candidates {
				if valid_host(&h) && !next.contains(&h) {
					next.push(h);
				}
			}
			next.truncate(HOSTS_MAX);
			if next == *hosts {
				None
			} else {
				*hosts = next.clone();
				Some(next)
			}
		};
		if let Some(h) = changed {
			(self.inner.on_hosts)(h);
		}
	}

	/// The address to send to, choosing one first when there is none.
	async fn host(&self) -> Result<String, Error> {
		if let Some(h) = self.current() {
			return Ok(h);
		}
		self.connect().await?;
		self.current().ok_or_else(|| Error::Unreachable("no address answered".into()))
	}

	fn request(&self, method: reqwest::Method, host: &str, path: &str) -> reqwest::RequestBuilder {
		self.inner
			.http
			.request(method, format!("{}{}", base_url(host, self.inner.port), path))
			.bearer_auth(&self.inner.token)
	}

	/// Sends a request; once more at another address when this one can't be reached (a request that
	/// never left: always; a GET that got no answer: too).
	async fn send(
		&self,
		method: reqwest::Method,
		path: &str,
		body: Option<&Value>,
		timeout: Option<Duration>,
	) -> Result<reqwest::Response, Error> {
		let mut tried_again = false;
		loop {
			let host = self.host().await?;
			let mut req = self.request(method.clone(), &host, path);
			if let Some(b) = body {
				req = req.json(b);
			}
			if let Some(t) = timeout {
				req = req.timeout(t);
			}
			match req.send().await {
				Ok(res) => return Ok(res),
				Err(e) => {
					let again = e.is_connect() || (method == reqwest::Method::GET && e.is_timeout());
					let err = transport(&e);
					if !again || tried_again || matches!(err, Error::Certificate) {
						if again {
							self.set_current(None);
						}
						return Err(err);
					}
					tried_again = true;
					self.set_current(None);
				}
			}
		}
	}

	/// `GET path` (with its query), its JSON.
	pub async fn get_value(&self, path: &str) -> Result<Value, Error> {
		let res = self.send(reqwest::Method::GET, path, None, Some(REQUEST_TIMEOUT)).await?;
		read_answer(res).await
	}

	pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
		let v = self.get_value(path).await?;
		serde_json::from_value(v).map_err(|e| Error::Protocol(e.to_string()))
	}

	/// `POST path` with `body` as JSON (none: no body), its JSON.
	pub async fn post<B: Serialize>(&self, path: &str, body: Option<&B>, timeout: Duration) -> Result<Value, Error> {
		let body = match body {
			Some(b) => Some(serde_json::to_value(b).map_err(|e| Error::Protocol(e.to_string()))?),
			None => None,
		};
		let res = self.send(reqwest::Method::POST, path, body.as_ref(), Some(timeout)).await?;
		read_answer(res).await
	}

	/// Opens the stream: the answer whose body is read as it comes, once its headers say 2xx.
	pub async fn stream(&self, path: &str) -> Result<reqwest::Response, Error> {
		let host = self.host().await?;
		let res = self
			.request(reqwest::Method::GET, &host, path)
			.header("Accept", "application/x-ndjson")
			.send()
			.await
			.map_err(|e| {
				self.set_current(None);
				transport(&e)
			})?;
		if res.status().is_success() {
			return Ok(res);
		}
		let status = res.status().as_u16();
		let text = res.text().await.unwrap_or_default();
		Err(Error::Api(Box::new(ApiError::from_body(status, &text))))
	}

	/// The address in use is gone (its stream dropped): the next request chooses again.
	pub fn drop_current(&self) {
		self.set_current(None);
	}
}

/// `s` as it goes in a query.
pub fn enc(s: &str) -> String {
	url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hosts_are_addresses_or_names() {
		for ok in [
			"192.0.2.10",
			"100.64.0.7",
			"desk.example.net",
			"desk.tail0000.ts.net",
			"fd00::1",
			"[fd00::1]",
			"desk",
			"desk.local.",
		] {
			assert!(valid_host(ok), "{ok}");
		}
		for bad in [
			"",
			"desk example",
			"-desk",
			"a..b",
			"http://desk",
			"desk:47823",
			"[fd00::1",
			"😀.net",
		] {
			assert!(!valid_host(bad), "{bad}");
		}
		assert_eq!(normal_host("[FD00::1]"), "FD00::1");
		assert_eq!(normal_host("Desk.Example.NET."), "desk.example.net");
		assert_eq!(base_url("fd00::1", 47823), "https://[fd00::1]:47823");
		assert_eq!(base_url("192.0.2.10", 1), "https://192.0.2.10:1");
	}

	#[test]
	fn refusals_in_words() {
		let e = |status: u16, body: &str| Error::Api(Box::new(ApiError::from_body(status, body))).words();
		assert!(e(401, r#"{"error":"unauthorized"}"#).contains("Pair again"));
		assert_eq!(e(502, r#"{"error":"failed","message":"exit\u0007 3"}"#), "exit  3");
		assert_eq!(
			e(400, r#"{"error":"bad_param","message":"speed"}"#),
			"The computer didn't take the value of “speed”"
		);
		assert!(e(403, r#"{"error":"confirm_required","message":"DP-1"}"#).contains("“DP-1”"));
		assert_eq!(e(413, "too large"), "The computer answered HTTP 413: too large");
		assert_eq!(e(418, r#"{"error":"teapot"}"#), "The computer said: teapot");
	}

	#[test]
	fn endpoints_join_the_addresses_after_the_one_in_use() {
		let p = Paired {
			id: "x".into(),
			fingerprint: "0".repeat(64),
			token: "t".into(),
			port: 1,
			hosts: vec!["192.0.2.1".into(), "bad host".into()],
		};
		let seen = Arc::new(Mutex::new(Vec::new()));
		let s = seen.clone();
		let c = Client::new(&p, move |h| s.lock().expect("lock").push(h)).expect("client");
		assert_eq!(c.hosts(), vec!["192.0.2.1".to_string()]);
		c.adopt_endpoints(&[
			"192.0.2.10".into(),
			"desk.example.net".into(),
			"nope nope".into(),
			"192.0.2.1".into(),
		]);
		assert_eq!(c.hosts(), vec!["192.0.2.1", "192.0.2.10", "desk.example.net"]);
		c.set_current(Some("desk.example.net".into()));
		c.adopt_endpoints(&["192.0.2.10".into()]);
		assert_eq!(c.hosts(), vec!["desk.example.net", "192.0.2.10", "192.0.2.1"]);
		assert_eq!(seen.lock().expect("lock").len(), 2);
	}
}
