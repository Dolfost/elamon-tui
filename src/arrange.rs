//! The Layout menu's choices, as the page's (web/js/arrange.js): how many columns the dashboards
//! have and how dense their cards are. This client's own, not a computer's: kept in
//! `$XDG_STATE_HOME/elamon-tui/layout.json`, only what was picked (`{"density": "compact"}`); a
//! choice not picked is as it is until picked, and Reset forgets them all. A value this client
//! doesn't know (a newer one's, a broken file) counts as nothing picked.
//!
//! The page's other two choices have no meaning here: a terminal is always as wide as the
//! dashboard (its `width`), and the space at its edges (`inset`) is the terminal's own.
use std::path::PathBuf;

use serde_json::{Map, Value};

/// How many columns the dashboards have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Columns {
	/// As the terminal's width gives: 4, 8 on a very wide one, 2 or 1 on a narrow one.
	#[default]
	Auto,
	One,
	Two,
	Four,
	Eight,
}

impl Columns {
	/// In the menu's order.
	pub const ALL: [Columns; 5] = [Columns::Auto, Columns::One, Columns::Two, Columns::Four, Columns::Eight];

	/// As it is kept.
	pub fn key(self) -> &'static str {
		match self {
			Columns::Auto => "auto",
			Columns::One => "1",
			Columns::Two => "2",
			Columns::Four => "4",
			Columns::Eight => "8",
		}
	}

	/// The count asked for; none for Auto.
	pub fn count(self) -> Option<u16> {
		match self {
			Columns::Auto => None,
			Columns::One => Some(1),
			Columns::Two => Some(2),
			Columns::Four => Some(4),
			Columns::Eight => Some(8),
		}
	}

	/// As the menu says it.
	pub fn words(self) -> &'static str {
		match self {
			Columns::Auto => "Auto",
			Columns::One => "1",
			Columns::Two => "2 where they fit",
			Columns::Four => "4 where they fit",
			Columns::Eight => "8 where they fit",
		}
	}
}

/// How much room the cards take: their frames, the space between them, their graphics' rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
	/// A card is a title line over what it shows, no box; readings on one line.
	Compact,
	#[default]
	Normal,
	/// A row of space between rows of cards, taller graphics.
	Roomy,
}

impl Density {
	pub const ALL: [Density; 3] = [Density::Compact, Density::Normal, Density::Roomy];

	pub fn key(self) -> &'static str {
		match self {
			Density::Compact => "compact",
			Density::Normal => "normal",
			Density::Roomy => "roomy",
		}
	}

	pub fn words(self) -> &'static str {
		match self {
			Density::Compact => "Compact",
			Density::Normal => "Normal",
			Density::Roomy => "Roomy",
		}
	}
}

/// The layout shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
	pub columns: Columns,
	pub density: Density,
}

/// What can be picked, in the menu's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
	Columns,
	Density,
}

impl Choice {
	pub const ALL: [Choice; 2] = [Choice::Columns, Choice::Density];

	pub fn key(self) -> &'static str {
		match self {
			Choice::Columns => "columns",
			Choice::Density => "density",
		}
	}

	pub fn words(self) -> &'static str {
		match self {
			Choice::Columns => "Columns",
			Choice::Density => "Density",
		}
	}

	/// Its values' keys, in order.
	fn values(self) -> Vec<&'static str> {
		match self {
			Choice::Columns => Columns::ALL.iter().map(|c| c.key()).collect(),
			Choice::Density => Density::ALL.iter().map(|d| d.key()).collect(),
		}
	}
}

/// The choices picked, and the file they are kept in.
#[derive(Debug, Default)]
pub struct Arrange {
	path: Option<PathBuf>,
	/// Only what was picked, each one of its values.
	picked: Map<String, Value>,
}

impl Arrange {
	/// This client's, from the state folder.
	pub fn load() -> Arrange {
		Arrange::at(crate::store::layout_path().ok())
	}

	/// Kept in the file at `path` (none: in memory only).
	pub fn at(path: Option<PathBuf>) -> Arrange {
		let saved = path
			.as_ref()
			.and_then(|p| std::fs::read_to_string(p).ok())
			.and_then(|t| serde_json::from_str::<Value>(&t).ok())
			.unwrap_or(Value::Null);
		Arrange {
			path,
			picked: picked_of(&saved),
		}
	}

	/// The layout shown: each choice picked, the rest as they are until picked.
	pub fn layout(&self) -> Layout {
		layout_of(&self.picked)
	}

	/// Whether anything is picked (Reset has something to do).
	pub fn any(&self) -> bool {
		!self.picked.is_empty()
	}

	/// `choice` moved `by` values along (wrapping round), kept.
	pub fn step(&mut self, choice: Choice, by: isize) {
		let values = choice.values();
		let now = match choice {
			Choice::Columns => self.layout().columns.key(),
			Choice::Density => self.layout().density.key(),
		};
		let i = values.iter().position(|v| *v == now).unwrap_or(0) as isize;
		let next = values[(i + by).rem_euclid(values.len() as isize) as usize];
		self.picked.insert(choice.key().to_owned(), Value::String(next.to_owned()));
		self.save();
	}

	/// Back to what is there until picked: nothing kept.
	pub fn reset(&mut self) {
		self.picked.clear();
		if let Some(p) = &self.path {
			let _ = std::fs::remove_file(p);
		}
	}

	fn save(&self) {
		if let Some(p) = &self.path
			&& let Ok(text) = serde_json::to_vec_pretty(&self.picked)
		{
			let _ = crate::store::write_private(p, &text);
		}
	}
}

/// Of what was kept, the choices picked with a value this client knows. Pure.
fn picked_of(saved: &Value) -> Map<String, Value> {
	let Some(o) = saved.as_object() else { return Map::new() };
	Choice::ALL
		.iter()
		.filter_map(|c| {
			let v = o.get(c.key())?.as_str()?;
			c.values().contains(&v).then(|| (c.key().to_owned(), Value::String(v.to_owned())))
		})
		.collect()
}

/// The layout of what was picked. Pure.
fn layout_of(picked: &Map<String, Value>) -> Layout {
	let get = |c: Choice| picked.get(c.key()).and_then(Value::as_str);
	Layout {
		columns: Columns::ALL
			.into_iter()
			.find(|x| Some(x.key()) == get(Choice::Columns))
			.unwrap_or_default(),
		density: Density::ALL
			.into_iter()
			.find(|x| Some(x.key()) == get(Choice::Density))
			.unwrap_or_default(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn until_picked_auto_and_normal() {
		assert_eq!(Arrange::default().layout(), Layout::default());
		assert_eq!(
			Layout::default(),
			Layout {
				columns: Columns::Auto,
				density: Density::Normal
			}
		);
		assert!(!Arrange::default().any());
	}

	#[test]
	fn what_is_kept_is_only_what_was_picked_and_known() {
		// Junk, an older or newer client's values: nothing picked.
		for junk in [
			json!(null),
			json!([1, 2]),
			json!("compact"),
			json!({"density": "tiny", "columns": 3}),
			json!({"columns": "12", "width": "fixed", "inset": "none"}),
		] {
			assert!(picked_of(&junk).is_empty(), "{junk}");
		}
		// What it knows, kept; the rest left out.
		let p = picked_of(&json!({"density": "compact", "columns": "nine", "width": "full"}));
		assert_eq!(Value::Object(p.clone()), json!({"density": "compact"}));
		assert_eq!(
			layout_of(&p),
			Layout {
				columns: Columns::Auto,
				density: Density::Compact
			}
		);
	}

	#[test]
	fn a_pick_is_kept_alone_and_reset_forgets_it() {
		let dir = std::env::temp_dir().join(format!("elamon-tui-arrange-{}", std::process::id()));
		let path = dir.join("layout.json");
		let _ = std::fs::remove_dir_all(&dir);
		let mut a = Arrange::at(Some(path.clone()));
		assert_eq!(a.layout(), Layout::default());
		// Normal, then one step: Roomy; only the density is written.
		a.step(Choice::Density, 1);
		let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("kept")).expect("json");
		assert_eq!(kept, json!({"density": "roomy"}));
		// Read again, as at the next start.
		let mut b = Arrange::at(Some(path.clone()));
		assert_eq!(b.layout().density, Density::Roomy);
		// Round the end: Roomy, then Compact; the columns back from Auto: 8.
		b.step(Choice::Density, 1);
		b.step(Choice::Columns, -1);
		assert_eq!(
			b.layout(),
			Layout {
				columns: Columns::Eight,
				density: Density::Compact
			}
		);
		assert!(b.any());
		b.reset();
		assert!(!b.any() && !path.exists());
		assert_eq!(Arrange::at(Some(path)).layout(), Layout::default());
		// A broken file is nothing picked.
		std::fs::create_dir_all(&dir).expect("dir");
		std::fs::write(dir.join("broken.json"), b"{\"density\": ").expect("write");
		assert_eq!(Arrange::at(Some(dir.join("broken.json"))).layout(), Layout::default());
		let _ = std::fs::remove_dir_all(&dir);
	}
}
