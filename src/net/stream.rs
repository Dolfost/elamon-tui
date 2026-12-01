//! The live stream (`GET /api/v1/stream`) as a task: NDJSON lines read as they come and handed to
//! the app, another dashboard, table order or log filter told by `POST /api/v1/stream/{id}` without
//! reconnecting, and a dropped connection opened again after 1, 2, 5, then every 10 seconds, on
//! the dashboard wanted by then. Each new connection first asks `hello` (the paired id checked) at
//! the machine's addresses in order (`Client::connect`). As the page's stream.js.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::mpsc;

use super::client::{Client, Error, REQUEST_TIMEOUT, enc, transport};
use crate::proto::{Hello, Line, LogFilter, StreamChange, WIDGETS};

/// Pauses before each new try after a drop, the last one repeated.
pub const RETRY: [Duration; 4] = [
	Duration::from_secs(1),
	Duration::from_secs(2),
	Duration::from_secs(5),
	Duration::from_secs(10),
];
/// No line for this long (or 4 intervals, if longer): the connection is taken as gone.
pub const SILENCE: Duration = Duration::from_secs(15);
const MISSED_LINES: u32 = 4;
/// Changes refused in a row before what is wanted is left as it is sent.
const MAX_REFUSALS: u32 = 2;
/// A line longer than this is no line of the protocol: what was buffered is dropped.
const LINE_MAX: usize = 64 << 20;

/// The pause before try `attempt` (from 0).
pub fn retry_delay(attempt: u32) -> Duration {
	RETRY[(attempt as usize).min(RETRY.len() - 1)]
}

/// How long without a line before the connection is taken as gone, at a reading every `interval_ms`.
pub fn silence(interval_ms: u64) -> Duration {
	SILENCE.max(Duration::from_millis(interval_ms.saturating_mul(MISSED_LINES as u64)))
}

/// What the stream is asked to send: the dashboard on screen, tables in another order than their
/// own (field by table id), logs with another filter than their own (by log id). `logs` are the
/// logs of `dashboard`: a filter is told only with its log's dashboard on the stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Want {
	pub dashboard: String,
	pub sort: BTreeMap<String, String>,
	pub log: BTreeMap<String, LogFilter>,
	pub logs: Vec<String>,
}

fn same_filter(a: Option<&LogFilter>, b: Option<&LogFilter>) -> bool {
	match (a, b) {
		(None, None) => true,
		(Some(a), Some(b)) => a.level == b.level && a.search.as_deref().unwrap_or("") == b.search.as_deref().unwrap_or(""),
		_ => false,
	}
}

/// What a stream told `sent` must be told to send `want`, as one change; none when it sends that
/// already. A table goes back to its own order with null; a log's filter is told only with its
/// dashboard on the stream, and again when the stream moves to that dashboard (its lines start anew).
pub fn change_for(sent: &Want, want: &Want) -> Option<StreamChange> {
	let mut body = StreamChange::default();
	let moved = want.dashboard != sent.dashboard;
	if moved {
		body.dashboard = Some(want.dashboard.clone());
	}
	for (k, v) in &want.sort {
		if sent.sort.get(k) != Some(v) {
			body.sort.insert(k.clone(), Some(v.clone()));
		}
	}
	for k in sent.sort.keys() {
		if !want.sort.contains_key(k) {
			body.sort.insert(k.clone(), None);
		}
	}
	for id in &want.logs {
		let w = want.log.get(id);
		if !same_filter(w, sent.log.get(id)) || (moved && w.is_some()) {
			body.log.insert(id.clone(), w.cloned());
		}
	}
	(!body.is_empty()).then_some(body)
}

/// `sent` once the stream took `body`.
pub fn applied(sent: &Want, body: &StreamChange) -> Want {
	let mut out = sent.clone();
	for (k, v) in &body.sort {
		match v {
			Some(f) => out.sort.insert(k.clone(), f.clone()),
			None => out.sort.remove(k),
		};
	}
	for (k, v) in &body.log {
		match v {
			Some(f) => out.log.insert(k.clone(), f.clone()),
			None => out.log.remove(k),
		};
	}
	if let Some(d) = &body.dashboard {
		out.dashboard = d.clone();
	}
	out
}

/// NDJSON as it comes in pieces: whole lines out as JSON, the rest kept for the next piece. Empty
/// lines, and lines that aren't JSON, are skipped.
#[derive(Default)]
pub struct Splitter {
	buf: Vec<u8>,
}

impl Splitter {
	pub fn push(&mut self, chunk: &[u8]) -> Vec<Value> {
		self.buf.extend_from_slice(chunk);
		let mut out = Vec::new();
		while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
			let line: Vec<u8> = self.buf.drain(..=pos).collect();
			if line.iter().all(u8::is_ascii_whitespace) {
				continue;
			}
			if let Ok(v) = serde_json::from_slice::<Value>(&line) {
				out.push(v);
			}
		}
		if self.buf.len() > LINE_MAX {
			self.buf.clear();
		}
		out
	}
}

/// How the stream is.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
	/// Opening (or reopening) it.
	Connecting,
	/// Its `open` came: values flow.
	Live,
	/// It dropped (or couldn't open): the next try at `retry_at`, `why` in words.
	Down { attempt: u32, retry_at: Instant, why: String },
	/// Stopped for good (unauthorized, or asked to).
	Stopped,
}

/// What the stream tells the app.
#[derive(Debug, Clone)]
pub enum Event {
	Status(Status),
	/// A new connection was made to the paired computer: its `hello`.
	Hello(Hello),
	Line(Line),
	/// A change was refused whole: none of it applies. The app drops what it asked of it.
	Refused {
		error: Error,
		body: StreamChange,
	},
	/// 401: the computer unpaired this client. The stream stops.
	Unauthorized,
}

enum Cmd {
	Set(Want),
	Interval(u64),
	Now,
	Stop,
}

/// The app's hold on the stream task. Dropping it stops the stream.
pub struct Handle {
	tx: mpsc::UnboundedSender<Cmd>,
}

impl Handle {
	/// What to send from now on, the whole of it.
	pub fn set(&self, want: Want) {
		let _ = self.tx.send(Cmd::Set(want));
	}

	/// The interval of readings, for taking a silent connection as gone.
	pub fn interval(&self, ms: u64) {
		let _ = self.tx.send(Cmd::Interval(ms));
	}

	/// Try again now rather than after the pause.
	pub fn now(&self) {
		let _ = self.tx.send(Cmd::Now);
	}

	pub fn stop(&self) {
		let _ = self.tx.send(Cmd::Stop);
	}
}

/// Starts the stream of `client`'s computer, sending `want`; each event goes to `emit`.
pub fn spawn(client: Client, want: Want, interval_ms: u64, emit: impl Fn(Event) + Send + Sync + 'static) -> Handle {
	let (tx, rx) = mpsc::unbounded_channel();
	tokio::spawn(run(Task {
		client,
		want,
		interval_ms,
		rx,
		emit: Box::new(emit),
		attempt: 0,
		refusals: 0,
	}));
	Handle { tx }
}

struct Task {
	client: Client,
	want: Want,
	interval_ms: u64,
	rx: mpsc::UnboundedReceiver<Cmd>,
	emit: Box<dyn Fn(Event) + Send + Sync>,
	attempt: u32,
	refusals: u32,
}

/// A change's answer, back from the request that told it.
struct Told {
	change: StreamChange,
	logs: Vec<String>,
	result: Result<Value, Error>,
}

/// How one connection ended.
enum End {
	Stop,
	Unauthorized,
	/// Open again at once (the stream ended on the computer's side between changes).
	Again,
	Down(String),
}

async fn run(mut t: Task) {
	loop {
		(t.emit)(Event::Status(Status::Connecting));
		match t.session().await {
			End::Stop => break,
			End::Unauthorized => {
				(t.emit)(Event::Unauthorized);
				break;
			}
			End::Again => t.attempt = 0,
			End::Down(why) => {
				t.client.drop_current();
				let delay = retry_delay(t.attempt);
				t.attempt = t.attempt.saturating_add(1);
				(t.emit)(Event::Status(Status::Down {
					attempt: t.attempt,
					retry_at: Instant::now() + delay,
					why,
				}));
				let sleep = tokio::time::sleep(delay);
				tokio::pin!(sleep);
				loop {
					tokio::select! {
						_ = &mut sleep => break,
						cmd = t.rx.recv() => match cmd {
							None | Some(Cmd::Stop) => {
								(t.emit)(Event::Status(Status::Stopped));
								return;
							}
							Some(Cmd::Set(w)) => t.want = w,
							Some(Cmd::Interval(ms)) => t.interval_ms = ms,
							Some(Cmd::Now) => break,
						},
					}
				}
			}
		}
	}
	(t.emit)(Event::Status(Status::Stopped));
}

impl Task {
	/// Runs `fut` while taking the app's commands; None when asked to stop meanwhile.
	async fn while_taking<F: std::future::Future>(&mut self, fut: F) -> Option<F::Output> {
		tokio::pin!(fut);
		loop {
			tokio::select! {
				out = &mut fut => return Some(out),
				cmd = self.rx.recv() => match cmd {
					None | Some(Cmd::Stop) => return None,
					Some(Cmd::Set(w)) => self.want = w,
					Some(Cmd::Interval(ms)) => self.interval_ms = ms,
					Some(Cmd::Now) => {}
				},
			}
		}
	}

	async fn session(&mut self) -> End {
		let client = self.client.clone();
		let hello = match self.while_taking(client.connect()).await {
			None => return End::Stop,
			Some(Err(e)) => return End::Down(e.words()),
			Some(Ok(h)) => h,
		};
		(self.emit)(Event::Hello(hello));
		let dashboard = self.want.dashboard.clone();
		// None asked (no `ui` yet): the service sends its first tab.
		let path = if dashboard.is_empty() {
			format!("/api/v1/stream?widgets={WIDGETS}")
		} else {
			format!("/api/v1/stream?dashboard={}&widgets={WIDGETS}", enc(&dashboard))
		};
		let res = match self.while_taking(client.stream(&path)).await {
			None => return End::Stop,
			Some(Err(e)) if e.is_unauthorized() => return End::Unauthorized,
			Some(Err(e)) => return End::Down(e.words()),
			Some(Ok(r)) => r,
		};
		// A new stream sends the widgets' own orders and filters until told otherwise.
		let mut sent = Want {
			dashboard,
			logs: self.want.logs.clone(),
			..Want::default()
		};
		let mut body = res.bytes_stream();
		let mut lines = Splitter::default();
		let mut id: Option<String> = None;
		let (told_tx, mut told_rx) = mpsc::unbounded_channel::<Told>();
		let mut telling = false;
		let mut last_line = Instant::now();
		loop {
			let quiet = silence(self.interval_ms);
			let deadline = tokio::time::Instant::from_std(last_line + quiet);
			tokio::select! {
				chunk = body.next() => match chunk {
					Some(Ok(bytes)) => {
						for v in lines.push(&bytes) {
							last_line = Instant::now();
							let line = Line::read(v);
							match &line {
								Line::Open { stream, .. } => {
									id = Some(stream.clone());
									(self.emit)(Event::Status(Status::Live));
								}
								Line::Data(_) => self.attempt = 0,
								_ => {}
							}
							(self.emit)(Event::Line(line));
						}
						self.tell(&id, &sent, &mut telling, &told_tx);
					}
					Some(Err(e)) => return End::Down(transport(&e).words()),
					None => return End::Down("the computer ended the stream".into()),
				},
				cmd = self.rx.recv() => match cmd {
					None | Some(Cmd::Stop) => return End::Stop,
					Some(Cmd::Set(w)) => {
						self.want = w;
						self.tell(&id, &sent, &mut telling, &told_tx);
					}
					Some(Cmd::Interval(ms)) => self.interval_ms = ms,
					Some(Cmd::Now) => {}
				},
				Some(Told { change, logs, result }) = told_rx.recv() => {
					telling = false;
					match result {
						Ok(_) => {
							sent = applied(&sent, &change);
							if change.dashboard.is_some() {
								sent.logs = logs;
							}
							self.refusals = 0;
						}
						Err(e) if e.is_unauthorized() => return End::Unauthorized,
						// The stream ended meanwhile: a new one is opened with what is wanted.
						Err(e) if e.code() == Some("no_such_stream") => return End::Again,
						Err(e @ Error::Api(_)) => {
							// Refused whole: nothing of it applies, so the orders and filters wanted go
							// back to those sent, and a new dashboard is asked for again on its own.
							self.refusals += 1;
							let keep = e.code() != Some("no_such_dashboard") && self.refusals < MAX_REFUSALS;
							let (dashboard, logs) = if keep { (self.want.dashboard.clone(), self.want.logs.clone()) } else { (sent.dashboard.clone(), sent.logs.clone()) };
							self.want = Want { dashboard, logs, sort: sent.sort.clone(), log: sent.log.clone() };
							(self.emit)(Event::Refused { error: e, body: change });
						}
						// The computer can't be reached: the stream drops and opens again with what
						// is wanted, after its pause (told again at once, it would be asked again and
						// again as fast as it fails).
						Err(e) => return End::Down(e.words()),
					}
					self.tell(&id, &sent, &mut telling, &told_tx);
				},
				_ = tokio::time::sleep_until(deadline) => {
					return End::Down(format!("no word from the computer for {} s", quiet.as_secs()));
				}
			}
		}
	}

	/// Tells the open stream what it doesn't send yet, one change at a time.
	fn tell(&self, id: &Option<String>, sent: &Want, telling: &mut bool, told: &mpsc::UnboundedSender<Told>) {
		let Some(id) = id else { return };
		if *telling {
			return;
		}
		let Some(change) = change_for(sent, &self.want) else { return };
		*telling = true;
		let client = self.client.clone();
		let told = told.clone();
		let path = format!("/api/v1/stream/{}", enc(id));
		// The logs of the dashboard asked for, kept with what is sent once it is taken.
		let logs = self.want.logs.clone();
		tokio::spawn(async move {
			let result = client.post(&path, Some(&change), REQUEST_TIMEOUT).await;
			let _ = told.send(Told { change, logs, result });
		});
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn want(dashboard: &str, sort: &[(&str, &str)], log: &[(&str, &str, Option<&str>)]) -> Want {
		let logs_of = |d: &str| -> Vec<String> {
			match d {
				"sources" => vec!["sources/journal".into(), "sources/app_log".into()],
				"journal" => vec!["journal/system".into()],
				_ => vec![],
			}
		};
		Want {
			dashboard: dashboard.into(),
			sort: sort.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
			log: log
				.iter()
				.map(|(k, l, s)| {
					(
						k.to_string(),
						LogFilter {
							level: l.to_string(),
							search: s.map(str::to_owned),
						},
					)
				})
				.collect(),
			logs: logs_of(dashboard),
		}
	}

	fn fixture(rel: &str) -> StreamChange {
		let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(rel)).expect("fixture");
		serde_json::from_str(&text).expect("change")
	}

	#[test]
	fn retry_after_a_drop() {
		let secs: Vec<u64> = [0, 1, 2, 3, 4, 9].into_iter().map(|a| retry_delay(a).as_secs()).collect();
		assert_eq!(secs, vec![1, 2, 5, 10, 10, 10]);
		assert_eq!(silence(1000), SILENCE);
		assert_eq!(silence(9000), Duration::from_secs(36));
	}

	#[test]
	fn one_change_the_dashboard_the_orders_and_the_filters_of_its_logs() {
		assert_eq!(change_for(&want("home", &[], &[]), &want("home", &[], &[])), None);
		assert_eq!(
			change_for(&want("home", &[], &[]), &want("detail", &[], &[])),
			Some(StreamChange {
				dashboard: Some("detail".into()),
				..Default::default()
			})
		);
		let mut sub = fixture("subscribe.json");
		sub.interval = None;
		assert_eq!(
			change_for(&want("home", &[], &[]), &want("detail", &[("detail/procs", "mem")], &[])),
			Some(sub)
		);
		// Back to its own order.
		let back = change_for(&want("detail", &[("detail/procs", "mem")], &[]), &want("detail", &[], &[])).expect("change");
		assert_eq!(back.sort.get("detail/procs"), Some(&None));
		// A log's filter, and one back to its own, as subscribe-log.json has them.
		let sent = want("sources", &[], &[("sources/journal", "warning", None)]);
		let asked = want("sources", &[], &[("sources/app_log", "error", Some("timeout"))]);
		assert_eq!(change_for(&sent, &asked), Some(fixture("0.8/subscribe-log.json")));
		// A filter of a log not on the dashboard waits for it; moving there tells it.
		assert_eq!(
			change_for(&want("home", &[], &[]), &want("home", &[], &[("journal/system", "error", None)])),
			None
		);
		let moved = change_for(
			&want("home", &[], &[("journal/system", "error", None)]),
			&want("journal", &[], &[("journal/system", "error", None)]),
		)
		.expect("change");
		assert_eq!(moved.dashboard.as_deref(), Some("journal"));
		assert_eq!(
			moved.log.get("journal/system"),
			Some(&Some(LogFilter {
				level: "error".into(),
				search: None
			}))
		);
	}

	#[test]
	fn what_is_sent_once_a_change_is_taken() {
		let mut change = StreamChange {
			dashboard: Some("d".into()),
			..Default::default()
		};
		change.sort.insert("a".into(), None);
		change.sort.insert("b".into(), Some("y".into()));
		change.log.insert("l".into(), None);
		change.log.insert(
			"m".into(),
			Some(LogFilter {
				level: "info".into(),
				search: Some("q".into()),
			}),
		);
		let sent = applied(&want("home", &[("a", "x")], &[("l", "error", None)]), &change);
		assert_eq!(sent.dashboard, "d");
		assert_eq!(sent.sort, want("d", &[("b", "y")], &[]).sort);
		assert_eq!(sent.log, want("d", &[], &[("m", "info", Some("q"))]).log);
	}

	#[test]
	fn lines_as_they_come_in_pieces() {
		let mut s = Splitter::default();
		assert!(s.push(b"{\"type\":\"open\",\"str").is_empty());
		let out = s.push(b"eam\":\"s1\"}\n\n{\"type\":\"data\"}\nnot json\n{\"a\"");
		assert_eq!(out.len(), 2);
		assert!(matches!(Line::read(out[0].clone()), Line::Open { ref stream, .. } if stream == "s1"));
		assert!(matches!(Line::read(out[1].clone()), Line::Other));
		assert_eq!(s.push(b":1}\n").len(), 1);
	}
}
