//! What this client keeps on disk: the paired computers with their tokens
//! (`$XDG_CONFIG_HOME/elamon-tui/machines.json`, mode 600), the last `ui` of each computer, to start
//! at once and to show while offline (`$XDG_CACHE_HOME/elamon-tui/<id>.ui.json`), and per-widget
//! choices — folded, the range shown, the last tab (`$XDG_STATE_HOME/elamon-tui/<id>.json`), and
//! this client's own layout (`layout.json` beside them).
//! Every file is written whole to a temporary one and moved into place.
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const APP: &str = "elamon-tui";

/// Only one write of machines.json at a time (the endpoints of a running client, a pairing).
static WRITING: Mutex<()> = Mutex::new(());

/// A paired computer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Machine {
	/// The service's id, 32 hex characters.
	pub id: String,
	/// The computer's name, as it said at pairing.
	pub name: String,
	/// The SHA-256 of its certificate, pinned.
	pub fingerprint: String,
	pub token: String,
	#[serde(default)]
	pub client_id: String,
	#[serde(default)]
	pub role: String,
	#[serde(default)]
	pub profile: String,
	pub port: u16,
	/// Where it is reached, in the order tried: the one that worked last first.
	#[serde(default)]
	pub hosts: Vec<String>,
	/// What this client is called there.
	#[serde(default)]
	pub device: String,
	/// When it was paired, Unix seconds.
	#[serde(default)]
	pub paired: i64,
}

impl Machine {
	pub fn paired(&self) -> crate::net::Paired {
		crate::net::Paired {
			id: self.id.clone(),
			fingerprint: self.fingerprint.clone(),
			token: self.token.clone(),
			port: self.port,
			hosts: self.hosts.clone(),
		}
	}
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Machines {
	/// The id of the computer opened last.
	#[serde(default)]
	pub last: Option<String>,
	#[serde(default)]
	pub machines: Vec<Machine>,
}

impl Machines {
	/// The computer `query` names: its id (or the start of it), or its name, any case. With none,
	/// the one opened last, or the only one.
	pub fn find(&self, query: Option<&str>) -> Result<&Machine> {
		let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) else {
			if let Some(m) = self.last.as_deref().and_then(|id| self.machines.iter().find(|m| m.id == id)) {
				return Ok(m);
			}
			return match self.machines.as_slice() {
				[] => Err(anyhow!(
					"No computer is paired yet. Run elamond pair on it, then: elamon-tui pair <its address or link>"
				)),
				[only] => Ok(only),
				_ => Err(anyhow!("Several computers are paired: name one (elamon-tui list shows them)")),
			};
		};
		let lower = q.to_lowercase();
		if let Some(m) = self.machines.iter().find(|m| m.id == lower || m.name.to_lowercase() == lower) {
			return Ok(m);
		}
		let by_prefix: Vec<&Machine> = self.machines.iter().filter(|m| q.len() >= 4 && m.id.starts_with(&lower)).collect();
		match by_prefix.as_slice() {
			[one] => Ok(one),
			[] => Err(anyhow!("No paired computer is called “{q}” (elamon-tui list shows them)")),
			_ => Err(anyhow!("Several paired computers' ids start with “{q}”")),
		}
	}

	/// Adds `m`, or puts it in place of the entry of the same computer.
	pub fn put(&mut self, m: Machine) {
		match self.machines.iter_mut().find(|x| x.id == m.id) {
			Some(x) => *x = m,
			None => self.machines.push(m),
		}
	}
}

fn dir_of(base: Option<PathBuf>, what: &str) -> Result<PathBuf> {
	Ok(base
		.ok_or_else(|| anyhow!("no {what} folder: set XDG_{}_HOME or HOME", what.to_uppercase()))?
		.join(APP))
}

fn config_dir() -> Result<PathBuf> {
	dir_of(dirs::config_dir(), "config")
}

fn cache_dir() -> Result<PathBuf> {
	dir_of(dirs::cache_dir(), "cache")
}

fn state_dir() -> Result<PathBuf> {
	dir_of(dirs::state_dir(), "state")
}

pub fn machines_path() -> Result<PathBuf> {
	Ok(config_dir()?.join("machines.json"))
}

/// Writes `bytes` to `path` whole: a temporary file beside it, mode `mode`, then moved into place.
fn write_whole(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
	let dir = path.parent().ok_or_else(|| anyhow!("{} has no folder", path.display()))?;
	fs::DirBuilder::new()
		.recursive(true)
		.mode(0o700)
		.create(dir)
		.with_context(|| format!("can't make {}", dir.display()))?;
	let tmp = path.with_extension(format!("tmp{}", std::process::id()));
	// Made anew, with its mode from the start: one left behind (a run that ended between making it
	// and moving it, under the same PID) would keep its own mode, maybe one others may read.
	match fs::remove_file(&tmp) {
		Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
			return Err(e).with_context(|| format!("can't write {}", tmp.display()));
		}
		_ => {}
	}
	let mut f = fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.mode(mode)
		.open(&tmp)
		.with_context(|| format!("can't write {}", tmp.display()))?;
	f.write_all(bytes)
		.and_then(|_| f.sync_all())
		.with_context(|| format!("can't write {}", tmp.display()))?;
	drop(f);
	fs::rename(&tmp, path).with_context(|| format!("can't write {}", path.display()))?;
	Ok(())
}

pub fn load_machines() -> Result<Machines> {
	let path = machines_path()?;
	match fs::read_to_string(&path) {
		Ok(text) => serde_json::from_str(&text).with_context(|| format!("{} doesn't read as JSON", path.display())),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Machines::default()),
		Err(e) => Err(e).with_context(|| format!("can't read {}", path.display())),
	}
}

/// Changes machines.json: read anew, changed by `f`, written whole with mode 600 (it holds tokens).
pub fn update_machines<T>(f: impl FnOnce(&mut Machines) -> T) -> Result<T> {
	let _lock = WRITING.lock().map_err(|_| anyhow!("machines.json is being written"))?;
	let mut ms = load_machines()?;
	let out = f(&mut ms);
	let text = serde_json::to_vec_pretty(&ms)?;
	write_whole(&machines_path()?, &text, 0o600)?;
	Ok(out)
}

/// Keeps the addresses of computer `id`, in the order to try them.
pub fn set_hosts(id: &str, hosts: Vec<String>) -> Result<()> {
	update_machines(|ms| {
		if let Some(m) = ms.machines.iter_mut().find(|m| m.id == id) {
			m.hosts = hosts;
		}
	})
}

fn ui_path(id: &str) -> Result<PathBuf> {
	Ok(cache_dir()?.join(format!("{}.ui.json", safe(id))))
}

/// An id as a file name: what isn't a letter, a digit, `-` or `_` becomes `_`.
fn safe(id: &str) -> String {
	id.chars()
		.map(|c| {
			if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
				c
			} else {
				'_'
			}
		})
		.collect()
}

/// The last `ui` of computer `id`, as it came.
pub fn load_ui(id: &str) -> Option<Value> {
	let text = fs::read_to_string(ui_path(id).ok()?).ok()?;
	serde_json::from_str(&text).ok()
}

pub fn save_ui(id: &str, ui: &Value) -> Result<()> {
	write_whole(&ui_path(id)?, &serde_json::to_vec(ui)?, 0o600)
}

/// Forgets what was kept of computer `id`: its `ui` and its choices.
pub fn forget(id: &str) {
	if let Ok(p) = ui_path(id) {
		let _ = fs::remove_file(p);
	}
	if let Ok(p) = choices_path(id) {
		let _ = fs::remove_file(p);
	}
}

fn choices_path(id: &str) -> Result<PathBuf> {
	Ok(state_dir()?.join(format!("{}.json", safe(id))))
}

/// Where the Layout menu's choices are kept: this client's own, beside each computer's (whose
/// files are named by their 32-character ids).
pub fn layout_path() -> Result<PathBuf> {
	Ok(state_dir()?.join("layout.json"))
}

/// Writes `bytes` to `path` whole, mode 600.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
	write_whole(path, bytes, 0o600)
}

/// The choices made in this client for one computer: by widget id, by name (`folded`, `range`),
/// and the client's own (`tab`, under the id ""). Kept as the person leaves them.
#[derive(Debug, Clone, Default)]
pub struct Choices {
	path: Option<PathBuf>,
	map: Map<String, Value>,
}

impl Choices {
	pub fn load(id: &str) -> Choices {
		let path = choices_path(id).ok();
		let map = path
			.as_ref()
			.and_then(|p| fs::read_to_string(p).ok())
			.and_then(|t| serde_json::from_str(&t).ok())
			.unwrap_or_default();
		Choices { path, map }
	}

	/// In memory only (tests, a snapshot).
	#[cfg(test)]
	pub fn none() -> Choices {
		Choices::default()
	}

	pub fn get(&self, widget: &str, name: &str) -> Option<&Value> {
		self.map.get(widget)?.get(name)
	}

	/// Sets a choice (null forgets it) and writes them all.
	pub fn set(&mut self, widget: &str, name: &str, value: Value) {
		let entry = self.map.entry(widget.to_owned()).or_insert_with(|| Value::Object(Map::new()));
		if let Value::Object(o) = entry {
			if value.is_null() {
				o.remove(name);
			} else {
				o.insert(name.to_owned(), value);
			}
		}
		if let Some(p) = &self.path
			&& let Ok(text) = serde_json::to_vec_pretty(&self.map)
		{
			let _ = write_whole(p, &text, 0o600);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn m(id: &str, name: &str) -> Machine {
		Machine {
			id: id.into(),
			name: name.into(),
			..Default::default()
		}
	}

	#[test]
	fn a_computer_by_its_name_its_id_or_alone() {
		let mut ms = Machines::default();
		assert!(ms.find(None).is_err());
		ms.put(m("0123456789abcdef0123456789abcdef", "Desk"));
		assert_eq!(ms.find(None).map(|m| m.name.as_str()).ok(), Some("Desk"));
		ms.put(m("fedcba9876543210fedcba9876543210", "Laptop"));
		assert!(ms.find(None).is_err());
		ms.last = Some("fedcba9876543210fedcba9876543210".into());
		assert_eq!(ms.find(None).map(|m| m.name.as_str()).ok(), Some("Laptop"));
		assert_eq!(ms.find(Some("desk")).map(|m| m.name.as_str()).ok(), Some("Desk"));
		assert_eq!(ms.find(Some("0123")).map(|m| m.name.as_str()).ok(), Some("Desk"));
		assert!(ms.find(Some("01")).is_err());
		assert!(ms.find(Some("nothing")).is_err());
		ms.put(Machine {
			port: 9,
			..m("0123456789abcdef0123456789abcdef", "Desk 2")
		});
		assert_eq!(ms.machines.len(), 2);
		assert_eq!(ms.find(Some("desk 2")).map(|m| m.port).ok(), Some(9));
	}

	#[test]
	fn files_are_written_whole_and_private() {
		let dir = std::env::temp_dir().join(format!("elamon-tui-test-{}", std::process::id()));
		let path = dir.join("sub").join("f.json");
		write_whole(&path, b"{}", 0o600).expect("write");
		let mode = fs::metadata(&path).expect("meta").permissions();
		use std::os::unix::fs::PermissionsExt;
		assert_eq!(mode.mode() & 0o777, 0o600);
		assert_eq!(fs::read_to_string(&path).ok().as_deref(), Some("{}"));
		// A temporary file left behind, open to others, is never the one written into.
		let stale = path.with_extension(format!("tmp{}", std::process::id()));
		fs::write(&stale, b"old").expect("stale");
		fs::set_permissions(&stale, fs::Permissions::from_mode(0o644)).expect("chmod");
		write_whole(&path, b"{\"token\":\"t\"}", 0o600).expect("write");
		assert_eq!(fs::metadata(&path).expect("meta").permissions().mode() & 0o777, 0o600);
		assert!(!stale.exists());
		let _ = fs::remove_dir_all(&dir);
	}
}
