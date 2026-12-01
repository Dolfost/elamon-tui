//! What the tests of the control widgets draw and press with: a `ui` from a fixture, states by
//! widget, the clock, and a `Cx` made as the app makes it (through `World`).
use std::collections::{BTreeMap, HashMap};

use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::Value;

use crate::app::hist::Hist;
use crate::app::page::World;
use crate::format;
use crate::proto::{LogFilter, Ui, Widget};
use crate::store::Choices;
use crate::theme::{Depth, Theme};
use crate::ui::widgets::{Cx, View};

pub struct Kit {
	pub ui: Ui,
	pub theme: Theme,
	pub states: HashMap<String, Value>,
	hists: HashMap<String, Hist>,
	choices: Choices,
	sort: BTreeMap<String, String>,
	log: BTreeMap<String, LogFilter>,
	pub now: i64,
	pub in_group: bool,
	pub live: bool,
}

impl Kit {
	/// Over `fixtures/<path>`'s `ui`, without colours so that a drawing reads as its text.
	pub fn new(path: &str) -> Kit {
		let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(path)).expect(path);
		Kit {
			ui: serde_json::from_str(&text).expect("ui"),
			theme: Theme::new(Depth::None, false),
			states: HashMap::new(),
			hists: HashMap::new(),
			choices: Choices::none(),
			sort: BTreeMap::new(),
			log: BTreeMap::new(),
			now: 1_000_000,
			in_group: false,
			live: true,
		}
	}

	pub fn widget(&self, v: Value) -> Widget {
		Widget::from_value(v)
	}

	pub fn state(&mut self, w: &Widget, v: Value) {
		self.states.insert(w.id.clone(), v);
	}

	pub fn cx<'a>(&'a self, w: &'a Widget) -> Cx<'a> {
		let world = World {
			ui: &self.ui,
			theme: &self.theme,
			states: &self.states,
			hists: &self.hists,
			choices: &self.choices,
			sort_asked: &self.sort,
			log_asked: &self.log,
			opts: format::Opts::default(),
			control_on: self.ui.control_on(),
			live: self.live,
			now: self.now,
			t: self.now,
			viewport: 40,
			layout: crate::arrange::Layout::default(),
		};
		world.cx(w, self.in_group)
	}

	/// `view` drawn at `width` x `height`, its rows as text.
	pub fn draw(&self, view: &mut dyn View, w: &Widget, width: u16, height: u16, focused: bool) -> String {
		let area = Rect::new(0, 0, width, height);
		let mut buf = Buffer::empty(area);
		view.render(&self.cx(w), area, &mut buf, focused);
		(0..height)
			.map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
			.collect::<Vec<_>>()
			.join("\n")
	}
}
