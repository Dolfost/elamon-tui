//! A dashboard on screen: its widgets' views (a tree: a group's children under it), laid out on
//! the grid, scrolled, with the focus on one of them. The views live as long as the dashboard's
//! `ui` version; what they are given at each call comes from the app as a `World`.
use std::collections::{BTreeMap, HashMap};

use crossterm::event::KeyEvent;
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::Value;

use super::hist::Hist;
use crate::arrange::{Density, Layout};
use crate::format;
use crate::proto::{Data, LogFilter, Ui, Widget};
use crate::store::Choices;
use crate::theme::Theme;
use crate::ui::grid;
use crate::ui::widgets::{self, Answer, Cx, Outcome, View};

/// What the app lends the views at each call: the shared state a `Cx` is made of.
pub struct World<'a> {
	pub ui: &'a Ui,
	pub theme: &'a Theme,
	pub states: &'a HashMap<String, Value>,
	pub hists: &'a HashMap<String, Hist>,
	pub choices: &'a Choices,
	pub sort_asked: &'a BTreeMap<String, String>,
	pub log_asked: &'a BTreeMap<String, LogFilter>,
	pub opts: format::Opts,
	pub control_on: bool,
	pub live: bool,
	pub now: i64,
	pub t: i64,
	pub viewport: u16,
	/// The Layout menu's choices.
	pub layout: Layout,
}

impl<'a> World<'a> {
	pub fn cx(&self, w: &'a Widget, in_group: bool) -> Cx<'a> {
		Cx {
			widget: w,
			state: self.states.get(&w.id),
			hist: self.hists.get(&w.id),
			line_history: None,
			first_line: false,
			t: self.t,
			now: self.now,
			ui: self.ui,
			theme: self.theme,
			opts: self.opts,
			control_on: self.control_on,
			live: self.live,
			in_group,
			viewport: self.viewport,
			choices: self.choices,
			sort_asked: self.sort_asked.get(&w.id).map(String::as_str),
			log_asked: self.log_asked.get(&w.id),
			density: self.layout.density,
		}
	}
}

/// A widget and its view; a group's children under it.
pub struct Node {
	pub widget: Widget,
	pub view: Box<dyn View>,
	pub children: Vec<Node>,
}

impl Node {
	fn new(w: &Widget) -> Node {
		Node {
			widget: w.clone(),
			view: widgets::make(w),
			children: w.widgets.iter().map(Node::new).collect(),
		}
	}
}

/// Where a widget was drawn last: its rect in the dashboard (y from its top), and how to find it.
#[derive(Debug, Clone)]
pub struct Placed {
	pub id: String,
	pub rect: Rect,
	pub focusable: bool,
	/// Indexes from the top-level list down to it.
	pub path: Vec<usize>,
	/// The row inside it to keep on screen while it has the focus.
	pub cursor: Option<u16>,
	/// The containers it is in, innermost last.
	pub parents: Vec<String>,
}

/// A click this soon (ms) after the widget under it moved on screen (a line made a widget above it
/// taller, a table showed itself, control went off and said so above the dashboard, the page was
/// just opened or scrolled) only focuses it: the pointer was aimed at what was there before.
pub const MOVED_MS: i64 = 700;

/// Where a widget is on screen: x, y (which may be above the screen, scrolled off), width, height.
type OnScreen = (i32, i32, u16, u16);

/// A direction the focus moves in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
	Up,
	Down,
	Left,
	Right,
}

pub struct Page {
	pub nodes: Vec<Node>,
	/// The widget with the focus, by id; none until a key moves it there.
	pub focus: Option<String>,
	/// The first row of the dashboard on screen.
	pub scroll: u16,
	/// Scroll to the focus at the next drawing (it moved, or moved inside its widget).
	pub reveal: bool,
	/// The last layout, in the dashboard's rows.
	pub placed: Vec<Placed>,
	pub height: u16,
	/// Where it was drawn last, on screen.
	pub area: Rect,
	/// Where each widget was on screen at the last drawing, and since when (ms): a click on one
	/// that just moved only focuses it.
	on_screen: HashMap<String, (OnScreen, i64)>,
}

fn node_mut<'n>(nodes: &'n mut [Node], path: &[usize]) -> Option<&'n mut Node> {
	let (first, rest) = path.split_first()?;
	let n = nodes.get_mut(*first)?;
	if rest.is_empty() {
		Some(n)
	} else {
		node_mut(&mut n.children, rest)
	}
}

/// The rows `node` takes at `width` in a grid of `cols`: its own, and its children's for a container.
fn node_height(node: &Node, world: &World, in_group: bool, width: u16, cols: u16) -> u16 {
	let cx = world.cx(&node.widget, in_group);
	let own = node.view.height(&cx, width);
	if own == 0 {
		return 0;
	}
	match node.view.inner(&cx, Rect::new(0, 0, width, own)) {
		Some(inner) => own + grid_height(&node.children, world, inner.width, grid::span(node.widget.span as u16, cols)),
		None => own,
	}
}

fn grid_height(nodes: &[Node], world: &World, width: u16, cols: u16) -> u16 {
	let mut out = Vec::new();
	lay(
		nodes,
		world,
		true,
		Rect::new(0, 0, width, 0),
		cols,
		&mut Vec::new(),
		&mut Vec::new(),
		&mut out,
	)
}

/// Lays `nodes` out from the top of `area` across its width, on `cols` columns; their total height.
#[allow(clippy::too_many_arguments)]
fn lay(
	nodes: &[Node],
	world: &World,
	in_group: bool,
	area: Rect,
	cols: u16,
	path: &mut Vec<usize>,
	parents: &mut Vec<String>,
	out: &mut Vec<Placed>,
) -> u16 {
	let visible: Vec<usize> = (0..nodes.len())
		.filter(|&i| node_height(&nodes[i], world, in_group, area.width, cols) > 0)
		.collect();
	let spans: Vec<u16> = visible.iter().map(|&i| nodes[i].widget.span as u16).collect();
	// Roomy, the dashboard's rows have a row of space between them, its widgets two cells.
	let roomy = !in_group && world.layout.density == Density::Roomy;
	let mut y = area.y;
	for (n, line) in grid::place(&spans, cols).into_iter().enumerate() {
		if roomy && n > 0 {
			y += 1;
		}
		let widths = grid::widths_gap(&line, area.width, if roomy { 2 } else { grid::GAP });
		let row_h = line
			.cells
			.iter()
			.zip(&widths)
			.map(|(&(k, _), &(_, w))| node_height(&nodes[visible[k]], world, in_group, w, cols))
			.max()
			.unwrap_or(0);
		for (&(k, _), &(x, w)) in line.cells.iter().zip(&widths) {
			let i = visible[k];
			let node = &nodes[i];
			let rect = Rect::new(area.x + x, y, w, row_h);
			let cx = world.cx(&node.widget, in_group);
			path.push(i);
			out.push(Placed {
				id: node.widget.id.clone(),
				rect,
				focusable: node.view.focusable(&cx),
				path: path.clone(),
				cursor: node.view.cursor(&cx),
				parents: parents.clone(),
			});
			if let Some(inner) = node.view.inner(&cx, rect) {
				parents.push(node.widget.id.clone());
				lay(
					&node.children,
					world,
					true,
					inner,
					grid::span(node.widget.span as u16, cols),
					path,
					parents,
					out,
				);
				parents.pop();
			}
			path.pop();
		}
		y += row_h;
	}
	y - area.y
}

impl Page {
	pub fn new(ui: &Ui, dashboard: &str) -> Page {
		let nodes = ui
			.dashboard(dashboard)
			.map(|d| d.widgets.iter().map(Node::new).collect())
			.unwrap_or_default();
		Page {
			nodes,
			focus: None,
			scroll: 0,
			reveal: false,
			placed: Vec::new(),
			height: 0,
			area: Rect::default(),
			on_screen: HashMap::new(),
		}
	}

	/// Lays the dashboard out across `width`.
	pub fn layout(&mut self, world: &World, width: u16) {
		let mut out = Vec::new();
		self.height = lay(
			&self.nodes,
			world,
			false,
			Rect::new(0, 0, width, 0),
			grid::columns_for(width, world.layout.columns),
			&mut Vec::new(),
			&mut Vec::new(),
			&mut out,
		);
		let before = self.focused().map(|p| p.parents.clone()).unwrap_or_default();
		self.placed = out;
		if let Some(f) = &self.focus
			&& !self.placed.iter().any(|p| &p.id == f && p.focusable)
		{
			// Gone (a group folded over it, a table hid itself): to the group that holds it, if any.
			self.focus = before
				.iter()
				.rev()
				.find(|g| self.placed.iter().any(|p| &p.id == *g && p.focusable))
				.cloned();
		}
	}

	/// Draws it into `area` of `buf`, scrolled, the focus revealed when asked.
	pub fn render(&mut self, world: &World, area: Rect, buf: &mut Buffer) {
		self.area = area;
		if area.width == 0 || area.height == 0 {
			return;
		}
		self.layout(world, area.width);
		if self.reveal {
			self.reveal = false;
			self.scroll_to_focus(area.height);
		}
		self.scroll = self.scroll.min(self.height.saturating_sub(area.height));
		let mut on_screen = HashMap::with_capacity(self.placed.len());
		for p in &self.placed {
			let at = (
				i32::from(area.x) + i32::from(p.rect.x),
				i32::from(area.y) + i32::from(p.rect.y) - i32::from(self.scroll),
				p.rect.width,
				p.rect.height,
			);
			let since = match self.on_screen.get(&p.id) {
				Some((was, since)) if *was == at => *since,
				_ => world.now,
			};
			on_screen.insert(p.id.clone(), (at, since));
		}
		self.on_screen = on_screen;
		// Drawn whole into a buffer of its own, then the rows on screen copied: no widget has to
		// know it is cut at the edge.
		let full = Rect::new(0, 0, area.width, self.height.max(1));
		let mut off = Buffer::empty(full);
		let placed = self.placed.clone();
		for p in &placed {
			// Only what reaches the rows on screen is drawn.
			if p.rect.bottom() <= self.scroll || p.rect.y >= self.scroll + area.height {
				continue;
			}
			let in_group = !p.parents.is_empty();
			let focused = self.focus.as_deref() == Some(p.id.as_str());
			if let Some(node) = node_mut(&mut self.nodes, &p.path) {
				let Node { widget, view, .. } = node;
				let cx = world.cx(widget, in_group);
				view.render(&cx, p.rect.intersection(full), &mut off, focused);
			}
		}
		for row in 0..area.height {
			let sy = self.scroll + row;
			if sy >= full.height {
				break;
			}
			for col in 0..area.width {
				buf[(area.x + col, area.y + row)] = off[(col, sy)].clone();
			}
		}
	}

	fn scroll_to_focus(&mut self, rows: u16) {
		let Some(p) = self.focused().cloned() else { return };
		let (top, bottom) = (p.rect.y, p.rect.bottom());
		if top < self.scroll {
			self.scroll = top;
		} else if bottom > self.scroll + rows {
			self.scroll = top.max(bottom.saturating_sub(rows));
		}
		// A row inside it (a table's chosen row): on screen too, with a row of what is around it.
		if let Some(c) = p.cursor {
			let at = top + c;
			if at < self.scroll + 1 {
				self.scroll = at.saturating_sub(1);
			} else if at + 2 > self.scroll + rows {
				self.scroll = (at + 2).saturating_sub(rows);
			}
		}
	}

	pub fn focused(&self) -> Option<&Placed> {
		let f = self.focus.as_deref()?;
		self.placed.iter().find(|p| p.id == f)
	}

	fn focusables(&self) -> Vec<&Placed> {
		self.placed.iter().filter(|p| p.focusable).collect()
	}

	/// The first focusable widget on screen (else the first there is).
	fn first_visible(&self) -> Option<String> {
		let rows = self.area.height;
		let all = self.focusables();
		all.iter()
			.find(|p| p.rect.y >= self.scroll && p.rect.y < self.scroll + rows)
			.or(all.first())
			.map(|p| p.id.clone())
	}

	pub fn set_focus(&mut self, id: Option<String>) {
		self.focus = id;
		self.reveal = true;
	}

	/// Tab and Shift-Tab: the next or previous focusable widget, in the order they are drawn.
	pub fn focus_step(&mut self, forward: bool) {
		let ids: Vec<String> = self.focusables().iter().map(|p| p.id.clone()).collect();
		if ids.is_empty() {
			return;
		}
		let next = match self.focus.as_ref().and_then(|f| ids.iter().position(|i| i == f)) {
			None => {
				if forward {
					self.first_visible()
				} else {
					ids.last().cloned()
				}
			}
			Some(i) => Some(
				ids[if forward {
					(i + 1) % ids.len()
				} else {
					(i + ids.len() - 1) % ids.len()
				}]
				.clone(),
			),
		};
		self.set_focus(next);
	}

	/// The arrows: the nearest focusable widget that way; false when there is none.
	pub fn focus_toward(&mut self, dir: Dir) -> bool {
		let Some(cur) = self.focused().cloned() else {
			let first = self.first_visible();
			let any = first.is_some();
			self.set_focus(first);
			return any;
		};
		let c = cur.rect;
		let cx = |r: Rect| r.x as i32 * 2 + r.width as i32;
		let cy = |r: Rect| r.y as i32 * 2 + r.height as i32;
		let overlap_y = |r: Rect| r.y < c.bottom() && c.y < r.bottom();
		let mut best: Option<(i32, String)> = None;
		for p in self.focusables() {
			if p.id == cur.id {
				continue;
			}
			let r = p.rect;
			let score = match dir {
				Dir::Down if r.y > c.y => (r.y as i32 - c.y as i32) * 4 + (cx(r) - cx(c)).abs(),
				Dir::Up if r.y < c.y => (c.y as i32 - r.y as i32) * 4 + (cx(r) - cx(c)).abs(),
				Dir::Right if r.x > c.x && overlap_y(r) => (r.x as i32 - c.x as i32) * 2 + (cy(r) - cy(c)).abs(),
				Dir::Left if r.x < c.x && overlap_y(r) => (c.x as i32 - r.x as i32) * 2 + (cy(r) - cy(c)).abs(),
				_ => continue,
			};
			if best.as_ref().is_none_or(|(s, _)| score < *s) {
				best = Some((score, p.id.clone()));
			}
		}
		match best {
			Some((_, id)) => {
				self.set_focus(Some(id));
				true
			}
			None => false,
		}
	}

	pub fn scroll_by(&mut self, rows: i32) {
		let max = self.height.saturating_sub(self.area.height) as i32;
		self.scroll = (self.scroll as i32 + rows).clamp(0, max.max(0)) as u16;
	}

	/// A key for the focused widget, then for the containers it is in, innermost first: the first
	/// that takes it, and what it asked.
	pub fn key(&mut self, world: &World, key: KeyEvent) -> Option<(String, Outcome)> {
		let p = self.focused()?.clone();
		let mut chain: Vec<(String, Vec<usize>, bool)> = vec![(p.id.clone(), p.path.clone(), !p.parents.is_empty())];
		for (depth, parent) in p.parents.iter().enumerate().rev() {
			chain.push((parent.clone(), p.path[..=depth].to_vec(), depth > 0));
		}
		for (k, (id, path, in_group)) in chain.into_iter().enumerate() {
			// Enter acts on what has the focus alone: one in a group that takes nothing of it
			// doesn't fold the group (Space, which a widget doesn't take, does).
			if k > 0 && key.code == crossterm::event::KeyCode::Enter {
				break;
			}
			let Some(node) = node_mut(&mut self.nodes, &path) else { continue };
			let Node { widget, view, .. } = node;
			let cx = world.cx(widget, in_group);
			match view.key(&cx, key) {
				Outcome::Ignored => continue,
				out => {
					self.reveal = true;
					return Some((id, out));
				}
			}
		}
		None
	}

	/// Pasted text, for the focused widget alone (a search being typed); none when it doesn't take it.
	pub fn paste(&mut self, world: &World, text: &str) -> Option<(String, Outcome)> {
		let p = self.focused()?.clone();
		let node = node_mut(&mut self.nodes, &p.path)?;
		let Node { widget, view, .. } = node;
		let cx = world.cx(widget, !p.parents.is_empty());
		match view.paste(&cx, text) {
			Outcome::Ignored => None,
			out => {
				self.reveal = true;
				Some((p.id, out))
			}
		}
	}

	/// The dashboard leaves the screen, to every view: what they send now, by widget.
	pub fn leave(&mut self, world: &World) -> Vec<(String, Outcome)> {
		fn walk(nodes: &mut [Node], world: &World, in_group: bool, out: &mut Vec<(String, Outcome)>) {
			for node in nodes {
				let Node { widget, view, children } = node;
				match view.leave(&world.cx(widget, in_group)) {
					Outcome::Ignored => {}
					o => out.push((widget.id.clone(), o)),
				}
				walk(children, world, true, out);
			}
		}
		let mut out = Vec::new();
		walk(&mut self.nodes, world, false, &mut out);
		out
	}

	/// A click at (`x`, `y`) on screen: the innermost widget there takes the focus, then the click
	/// (unless it moved there a moment ago).
	pub fn click(&mut self, world: &World, x: u16, y: u16) -> Option<(String, Outcome)> {
		let (a, s) = (self.area, self.scroll);
		if x < a.x || x >= a.right() || y < a.y || y >= a.bottom() {
			return None;
		}
		let (px, py) = (x - a.x, y - a.y + s);
		let hit = self.placed.iter().rev().find(|p| p.rect.contains((px, py).into()))?.clone();
		if hit.focusable {
			self.focus = Some(hit.id.clone());
		}
		// It moved under the pointer a moment ago: focused, nothing pressed.
		if self.on_screen.get(&hit.id).is_none_or(|(_, since)| world.now - since < MOVED_MS) {
			return Some((hit.id, Outcome::Consumed));
		}
		let node = node_mut(&mut self.nodes, &hit.path)?;
		let Node { widget, view, .. } = node;
		let cx = world.cx(widget, !hit.parents.is_empty());
		let out = view.click(&cx, px - hit.rect.x, py - hit.rect.y);
		Some((hit.id, out))
	}

	/// The wheel at (`x`, `y`) on screen, `rows` down: the innermost widget there that scrolls
	/// inside itself takes it (the focus stays where it is); none when no widget took it.
	pub fn wheel(&mut self, world: &World, x: u16, y: u16, rows: i32) -> Option<(String, Outcome)> {
		let (a, s) = (self.area, self.scroll);
		if x < a.x || x >= a.right() || y < a.y || y >= a.bottom() {
			return None;
		}
		let (px, py) = (x - a.x, y - a.y + s);
		let hits: Vec<Placed> = self
			.placed
			.iter()
			.rev()
			.filter(|p| p.rect.contains((px, py).into()))
			.cloned()
			.collect();
		for hit in hits {
			let node = node_mut(&mut self.nodes, &hit.path)?;
			let Node { widget, view, .. } = node;
			let cx = world.cx(widget, !hit.parents.is_empty());
			match view.wheel(&cx, px - hit.rect.x, py - hit.rect.y, rows) {
				Outcome::Ignored => continue,
				out => return Some((hit.id, out)),
			}
		}
		None
	}

	/// A `data` line of this dashboard, to every view: what they asked, by widget.
	pub fn data(&mut self, world: &World, data: &Data) -> Vec<(String, Outcome)> {
		fn walk(nodes: &mut [Node], world: &World, data: &Data, in_group: bool, out: &mut Vec<(String, Outcome)>) {
			for node in nodes {
				let Node { widget, view, children } = node;
				let mut cx = world.cx(widget, in_group);
				cx.state = data.widgets.get(&widget.id);
				cx.t = data.t;
				cx.line_history = data.history_of(&widget.id);
				cx.first_line = data.history.is_some();
				match view.data(&cx) {
					Outcome::Ignored => {}
					o => out.push((widget.id.clone(), o)),
				}
				walk(children, world, data, true, out);
			}
		}
		let mut out = Vec::new();
		walk(&mut self.nodes, world, data, false, &mut out);
		out
	}

	/// The clock's tick, to every view: what they asked, by widget.
	pub fn tick(&mut self, world: &World) -> Vec<(String, Outcome)> {
		fn walk(nodes: &mut [Node], world: &World, in_group: bool, out: &mut Vec<(String, Outcome)>) {
			for node in nodes {
				let Node { widget, view, children } = node;
				match view.tick(&world.cx(widget, in_group)) {
					Outcome::Ignored => {}
					o => out.push((widget.id.clone(), o)),
				}
				walk(children, world, true, out);
			}
		}
		let mut out = Vec::new();
		walk(&mut self.nodes, world, false, &mut out);
		out
	}

	/// An answer for widget `id`.
	pub fn answer(&mut self, world: &World, id: &str, answer: Answer) -> Option<Outcome> {
		fn find<'n>(nodes: &'n mut [Node], id: &str, in_group: bool) -> Option<(&'n mut Node, bool)> {
			for n in nodes {
				if n.widget.id == id {
					return Some((n, in_group));
				}
				if let Some(found) = find(&mut n.children, id, true) {
					return Some(found);
				}
			}
			None
		}
		let (node, in_group) = find(&mut self.nodes, id, false)?;
		let Node { widget, view, .. } = node;
		let cx = world.cx(widget, in_group);
		Some(view.answer(&cx, answer))
	}

	/// The connection went: what is live in the views goes.
	pub fn clear(&mut self) {
		fn walk(nodes: &mut [Node]) {
			for n in nodes {
				n.view.clear();
				walk(&mut n.children);
			}
		}
		walk(&mut self.nodes);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fixture_ui() -> Ui {
		let text =
			std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/ui-default.json")).expect("fixture");
		serde_json::from_str(&text).expect("ui")
	}

	fn world<'a>(
		ui: &'a Ui,
		theme: &'a Theme,
		states: &'a HashMap<String, Value>,
		hists: &'a HashMap<String, Hist>,
		choices: &'a Choices,
		sort: &'a BTreeMap<String, String>,
		log: &'a BTreeMap<String, LogFilter>,
	) -> World<'a> {
		World {
			ui,
			theme,
			states,
			hists,
			choices,
			sort_asked: sort,
			log_asked: log,
			opts: format::Opts::default(),
			control_on: true,
			live: true,
			now: 0,
			t: 0,
			viewport: 30,
			layout: Layout::default(),
		}
	}

	#[test]
	fn every_dashboard_lays_out_and_draws_at_any_width() {
		let ui = fixture_ui();
		let theme = Theme::detect();
		let (states, hists, choices, sort, log) = (HashMap::new(), HashMap::new(), Choices::none(), BTreeMap::new(), BTreeMap::new());
		let mut w = world(&ui, &theme, &states, &hists, &choices, &sort, &log);
		for (d, density) in ui.dashboards.iter().flat_map(|d| Density::ALL.map(|x| (d, x))) {
			w.layout.density = density;
			for width in [20u16, 70, 120, 220] {
				let mut page = Page::new(&ui, &d.id);
				let area = Rect::new(0, 0, width, 30);
				let mut buf = Buffer::empty(area);
				page.render(&w, area, &mut buf);
				for p in &page.placed {
					assert!(p.rect.right() <= width, "{} {} at {width}", d.id, p.id);
				}
				// Every widget once, the focus moves through them all.
				page.focus_step(true);
				let n = page.placed.iter().filter(|p| p.focusable).count();
				for _ in 0..n {
					page.focus_step(true);
				}
			}
		}
	}

	fn fixture(rel: &str) -> Value {
		let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(rel)).expect(rel);
		serde_json::from_str(&text).expect(rel)
	}

	/// States no service sends: wrong types, huge and negative numbers, empty and odd lists, text
	/// with escapes, wide and combining characters. A widget draws what it can of them.
	fn odd_states() -> Vec<Value> {
		let evil = "a\u{1b}[31mred\u{1b}]0;title\u{7}\u{9b}2J 日本語😀e\u{301}\u{202e}x\u{7}";
		vec![
			Value::Null,
			serde_json::json!(5),
			serde_json::json!("text"),
			serde_json::json!([]),
			serde_json::json!({"v": "text", "text": 5, "level": 7, "max": "x", "caption": ["a"], "enabled": "no"}),
			serde_json::json!({"v": 0, "max": 0, "blend": 9}),
			serde_json::json!({"v": -5, "max": -10, "level": "critical", "blend": -1}),
			serde_json::json!({
				"v": [1e308, -1e308, null, "a"], "labels": [1, null, evil], "levels": "x",
				"items": [{"v": 1e300, "text": evil}, 5, null],
				"rows": [{"key": 5, "f": "x"}, {"key": "a", "level": 3, "f": {"name": evil, "cpu": -1e308, "mem": 1e308, "pid": "x", "url": evil}}, null],
				"total": -1, "text": evil, "caption": evil
			}),
			serde_json::json!({
				"segments": [{"from": 10, "to": 0, "state": "battery"}, {"from": -5, "to": 1e18, "state": "zzz"}, {"from": "x"}],
				"lines": [{"c": "x", "t": -1, "level": "boom", "text": evil}, {"text": "x".repeat(5000)}, {"c": 1, "t": 1e18, "unit": evil, "id": evil}],
				"reset": "yes", "more": -3, "note": 5
			}),
			serde_json::json!({
				"players": [{"id": 1, "length": -5, "position": 1e18, "status": "Playing", "title": evil}, {}, {"id": "b", "name": evil, "status": "Paused", "length": 1e308, "position": -1e308, "can_seek": true}],
				"volume": {"level": 1e9, "muted": "no"}
			}),
		]
	}

	fn keys() -> Vec<KeyEvent> {
		use crossterm::event::{KeyCode as K, KeyModifiers as M};
		let mut out: Vec<KeyEvent> = [
			K::Char('/'),
			K::Char('x'),
			K::Char('日'),
			K::Backspace,
			K::Enter,
			K::Esc,
			K::Char('r'),
			K::Char('R'),
			K::Char('s'),
			K::Char('S'),
			K::Char('f'),
			K::Char('F'),
			K::Char('a'),
			K::Down,
			K::Down,
			K::Enter,
			K::Esc,
			K::Char('o'),
			K::Char('x'),
			K::Char(' '),
			K::Char('n'),
			K::Char('p'),
			K::Char('+'),
			K::Char('-'),
			K::Char('m'),
			K::Left,
			K::Left,
			K::Right,
			K::Up,
			K::Home,
			K::End,
			K::PageUp,
			K::PageDown,
			K::Enter,
			K::Char('1'),
			K::Esc,
		]
		.into_iter()
		.map(KeyEvent::from)
		.collect();
		out.push(KeyEvent::new(K::Left, M::SHIFT));
		out.push(KeyEvent::new(K::Char('u'), M::CONTROL));
		out
	}

	#[test]
	fn every_dashboard_survives_tiny_sizes_odd_states_and_keys() {
		for density in Density::ALL {
			survives(Layout {
				density,
				..Layout::default()
			});
		}
	}

	/// Every fixture dashboard at `layout`, at tiny sizes and usual ones, with odd states, every key
	/// on every widget, clicks and the wheel all over: nothing panics.
	fn survives(layout: Layout) {
		let uis = [
			"ui-default.json",
			"ui.json",
			"0.7/ui-ups.json",
			"0.8/ui-sources.json",
			"0.8.1/ui-legend.json",
			"0.9/ui-events.json",
			"0.10/ui-displays.json",
			"0.11/ui-owner.json",
		];
		let lines = [
			"stream-data.json",
			"stream-data-detail.json",
			"0.7/stream-ups.json",
			"0.8/stream-sources.json",
			"0.8/stream-log-next.json",
			"0.9/stream-events.json",
			"0.10/stream-displays.json",
		];
		let data: Vec<Data> = lines.iter().filter_map(|l| Data::from_value(fixture(l))).collect();
		let theme = Theme::detect();
		let sizes = [
			(1u16, 1u16),
			(2, 1),
			(3, 2),
			(5, 3),
			(10, 3),
			(13, 5),
			(20, 5),
			(39, 12),
			(40, 12),
			(70, 30),
			(120, 40),
			(230, 8),
		];
		let odd = odd_states();
		for path in uis {
			let ui: Ui = serde_json::from_value(fixture(path)).expect(path);
			// The fixtures' states, then each odd one given to every widget.
			let mut variants: Vec<HashMap<String, Value>> = vec![HashMap::new()];
			variants.push(data.iter().flat_map(|d| d.widgets.clone()).collect());
			for o in &odd {
				variants.push(
					ui.dashboards
						.iter()
						.flat_map(|d| d.all_widgets())
						.map(|w| (w.id.clone(), o.clone()))
						.collect(),
				);
			}
			for (n, states) in variants.iter().enumerate() {
				// Points for every graph and spark: the fixtures' history, then odd values.
				let mut hists: HashMap<String, Hist> = HashMap::new();
				for d in &ui.dashboards {
					for w in d.all_widgets() {
						let mut h = Hist::new(w.list("series").len().max(1), 600_000, 1000);
						for line in &data {
							if let Some(e) = line.history_of(&w.id) {
								h.take(line.t, &[], Some(&e));
							}
						}
						h.append(h.last_time().unwrap_or(0) + 1000, &[Some(f64::MAX), Some(-1e300), None]);
						hists.insert(w.id.clone(), h);
					}
				}
				let (choices, sort, log) = (Choices::none(), BTreeMap::new(), BTreeMap::new());
				for d in &ui.dashboards {
					let mut page = Page::new(&ui, &d.id);
					for (w, h) in sizes {
						let mut world = world(&ui, &theme, states, &hists, &choices, &sort, &log);
						world.layout = layout;
						world.viewport = h;
						world.now = 1_700_000_000_000;
						world.control_on = n % 2 == 0;
						for line in data.iter().filter(|l| l.dashboard == d.id) {
							page.data(&world, line);
						}
						let area = Rect::new(0, 0, w, h);
						let mut buf = Buffer::empty(area);
						page.render(&world, area, &mut buf);
						page.focus_step(true);
						// Every key on every widget at a small size and a usual one; the rest only drawn.
						let pressed = if matches!((w, h), (10, 3) | (70, 30)) && matches!(n, 1 | 8 | 9 | 10) {
							6
						} else {
							0
						};
						let focusable = page.placed.iter().filter(|p| p.focusable).count().min(pressed);
						for _ in 0..focusable {
							for k in keys() {
								page.key(&world, k);
								page.render(&world, area, &mut buf);
								world.now += 400;
								page.tick(&world);
							}
							page.focus_step(true);
						}
						page.paste(&world, "pasted\ny\r\n日本");
						page.leave(&world);
						world.now += MOVED_MS;
						for x in (0..w.min(40)).step_by(3) {
							for y in (0..h.min(12)).step_by(2) {
								page.click(&world, x, y);
								page.wheel(&world, x, y, 3);
								page.wheel(&world, x, y, -30);
							}
						}
						page.render(&world, area, &mut buf);
						page.clear();
					}
				}
			}
		}
	}

	#[test]
	fn a_click_on_what_just_moved_only_focuses_it() {
		let ui = fixture_ui();
		let theme = Theme::detect();
		let (states, hists, choices, sort, log) = (HashMap::new(), HashMap::new(), Choices::none(), BTreeMap::new(), BTreeMap::new());
		let mut w = world(&ui, &theme, &states, &hists, &choices, &sort, &log);
		w.now = 1_000_000;
		let mut page = Page::new(&ui, "control");
		let mut buf = Buffer::empty(Rect::new(0, 0, 120, 40));
		page.render(&w, Rect::new(0, 2, 120, 38), &mut buf);
		let lock = page.placed.iter().find(|p| p.id == "control/power/0").expect("button").clone();
		let (x, y) = (lock.rect.x + 1, lock.rect.y + 2);
		let runs = |o: &Option<(String, Outcome)>| matches!(o, Some((_, Outcome::Cmd(crate::ui::widgets::Cmd::Run { .. }))));
		// Just drawn there: focused, not pressed.
		w.now += 100;
		let first = page.click(&w, x, y);
		assert!(!runs(&first) && page.focus.as_deref() == Some("control/power/0"), "{first:?}");
		// Where it has been for a while: pressed.
		w.now += MOVED_MS;
		page.render(&w, Rect::new(0, 2, 120, 38), &mut buf);
		assert!(runs(&page.click(&w, x, y)));
		let done = crate::ui::widgets::Answer::Action {
			action: "power.lock".into(),
			end: crate::ui::widgets::ActionEnd::Cancelled,
		};
		page.answer(&w, "control/power/0", done);
		// The dashboard moved down a row (a line said control went off): a click there a moment
		// after hits the button that moved under it, and only focuses it.
		w.now += MOVED_MS;
		page.render(&w, Rect::new(0, 3, 120, 37), &mut buf);
		w.now += 200;
		assert!(!runs(&page.click(&w, x, y + 1)));
		w.now += MOVED_MS;
		page.render(&w, Rect::new(0, 3, 120, 37), &mut buf);
		assert!(runs(&page.click(&w, x, y + 1)));
	}

	#[test]
	fn compact_a_card_shows_its_focus_on_its_title_and_takes_clicks_where_it_is_drawn() {
		let ui: Ui = serde_json::from_value(fixture("ui.json")).expect("ui");
		let theme = Theme::new(crate::theme::Depth::None, false);
		let (states, hists, choices, sort, log) = (HashMap::new(), HashMap::new(), Choices::none(), BTreeMap::new(), BTreeMap::new());
		let mut w = world(&ui, &theme, &states, &hists, &choices, &sort, &log);
		w.layout.density = Density::Compact;
		w.now = 1_000_000;
		let mut page = Page::new(&ui, "home");
		let area = Rect::new(0, 2, 120, 38);
		let mut buf = Buffer::empty(Rect::new(0, 0, 120, 40));
		page.render(&w, area, &mut buf);
		// The focus: the title's icon and label reversed (no colours here: reversed is all there is).
		page.set_focus(Some("home/cpu".into()));
		page.render(&w, area, &mut buf);
		let cpu = page.placed.iter().find(|p| p.id == "home/cpu").expect("cpu").rect;
		let at = |x: u16| buf[(area.x + cpu.x + x, area.y + cpu.y)].modifier;
		assert!(at(1).contains(ratatui::style::Modifier::REVERSED) && at(3).contains(ratatui::style::Modifier::REVERSED));
		// A button alone is a row: a click on it, where it has been a while, presses it.
		let backup = page.placed.iter().find(|p| p.id == "home/backup").expect("button").clone();
		assert_eq!(backup.rect.height, 1);
		w.now += MOVED_MS;
		page.render(&w, area, &mut buf);
		let out = page.click(&w, area.x + backup.rect.x + 2, area.y + backup.rect.y - page.scroll);
		assert!(
			matches!(out, Some((_, Outcome::Cmd(crate::ui::widgets::Cmd::Run { .. })))),
			"{out:?}"
		);
		// So does one in a group, as a box's would.
		let off = page.placed.iter().find(|p| p.id == "home/power/off").expect("button").clone();
		assert!(
			page.placed
				.iter()
				.any(|p| p.id == "home/power" && p.rect.contains((off.rect.x, off.rect.y).into()))
		);
	}

	#[test]
	fn a_group_lays_its_children_inside_it() {
		let ui = fixture_ui();
		let theme = Theme::detect();
		let (states, hists, choices, sort, log) = (HashMap::new(), HashMap::new(), Choices::none(), BTreeMap::new(), BTreeMap::new());
		let w = world(&ui, &theme, &states, &hists, &choices, &sort, &log);
		let mut page = Page::new(&ui, "control");
		page.layout(&w, 120);
		let group = page.placed.iter().find(|p| p.id == "control/power").expect("group").clone();
		let lock = page.placed.iter().find(|p| p.id == "control/power/0").expect("button").clone();
		assert_eq!(lock.parents, vec!["control/power".to_string()]);
		assert!(group.rect.contains((lock.rect.x, lock.rect.y).into()));
		let off = page.placed.iter().find(|p| p.id == "control/power/3").expect("button");
		assert_eq!(off.rect.y, lock.rect.y, "four tiles in a row");
		// The arrows move along the row and out of it.
		page.set_focus(Some(lock.id.clone()));
		assert!(page.focus_toward(Dir::Right));
		assert_eq!(page.focus.as_deref(), Some("control/power/1"));
		assert!(page.focus_toward(Dir::Down));
		assert_ne!(page.focus.as_deref(), Some("control/power/2"));
	}

	/// The fixtures' dashboards and their lines, for the screens below.
	const SCREEN_UIS: [&str; 8] = [
		"ui-default.json",
		"ui.json",
		"0.7/ui-ups.json",
		"0.8/ui-sources.json",
		"0.8.1/ui-legend.json",
		"0.9/ui-events.json",
		"0.10/ui-displays.json",
		"0.11/ui-owner.json",
	];
	const SCREEN_LINES: [&str; 7] = [
		"stream-data.json",
		"stream-data-detail.json",
		"0.7/stream-ups.json",
		"0.8/stream-sources.json",
		"0.8/stream-log-next.json",
		"0.9/stream-events.json",
		"0.10/stream-displays.json",
	];

	/// Every dashboard of the fixtures with their states and points, drawn whole (as tall as it
	/// is) at `layout` and terminals 40, 70, 120 and 200 wide: the screens as text, each under a
	/// line naming it. A gauge's ring (braille in a gauge) is left out: it is drawn rounder since.
	fn screens(layout: Layout) -> String {
		let data: Vec<Data> = SCREEN_LINES.iter().filter_map(|l| Data::from_value(fixture(l))).collect();
		let theme = Theme::new(crate::theme::Depth::None, false);
		let mut out = String::new();
		for path in SCREEN_UIS {
			let ui: Ui = serde_json::from_value(fixture(path)).expect(path);
			let states: HashMap<String, Value> = data.iter().flat_map(|d| d.widgets.clone()).collect();
			let mut hists: HashMap<String, Hist> = HashMap::new();
			for d in &ui.dashboards {
				for w in d.all_widgets() {
					let mut h = Hist::new(w.list("series").len().max(1), 600_000, 1000);
					for line in &data {
						if let Some(e) = line.history_of(&w.id) {
							h.take(line.t, &[], Some(&e));
						}
					}
					hists.insert(w.id.clone(), h);
				}
			}
			let (choices, sort, log) = (Choices::none(), BTreeMap::new(), BTreeMap::new());
			for d in &ui.dashboards {
				for (w, h) in [(40u16, 20u16), (70, 30), (120, 40), (200, 50)] {
					let mut page = Page::new(&ui, &d.id);
					let mut world = world(&ui, &theme, &states, &hists, &choices, &sort, &log);
					world.viewport = h;
					world.now = 1_700_000_000_000;
					world.t = 1_700_000_000_000;
					world.layout = layout;
					for line in data.iter().filter(|l| l.dashboard == d.id) {
						page.data(&world, line);
					}
					page.layout(&world, w);
					let area = Rect::new(0, 0, w, page.height.max(1));
					let mut buf = Buffer::empty(area);
					page.render(&world, area, &mut buf);
					let gauges: Vec<Rect> = page
						.placed
						.iter()
						.filter(|p| {
							ui.dashboard(&d.id)
								.is_some_and(|dd| dd.all_widgets().iter().any(|x| x.id == p.id && x.kind == "gauge"))
						})
						.map(|p| p.rect)
						.collect();
					out.push_str(&format!("== {path} {} {w}x{h}\n", d.id));
					for y in 0..area.height {
						let row: String = (0..w)
							.map(|x| {
								let inside = |r: &Rect| x > r.x && x + 1 < r.right() && y > r.y && y + 1 < r.bottom();
								if gauges.iter().any(inside) { " " } else { buf[(x, y)].symbol() }
							})
							.collect();
						out.push_str(row.trim_end());
						out.push('\n');
					}
				}
			}
		}
		out
	}

	#[test]
	fn normal_is_as_it_was() {
		let now = screens(Layout::default());
		// GOLDEN_OUT=<file> writes them out, to make the file anew from a build known to be right.
		if let Ok(path) = std::env::var("GOLDEN_OUT") {
			std::fs::write(path, &now).expect("golden");
		}
		let was = include_str!("golden/normal.txt");
		for (k, (a, b)) in was.lines().zip(now.lines()).enumerate() {
			assert_eq!(a, b, "line {} of golden/normal.txt", k + 1);
		}
		assert_eq!(was.lines().count(), now.lines().count());
	}

	/// At every density and column pick, at 40, 70, 120 and 200 cells, every fixture dashboard with
	/// its states: no two widgets share a cell (a group's are inside it), each draws only inside its
	/// own, the focused one too, and none is wider than the screen.
	#[test]
	fn each_widget_draws_in_its_own_cells_at_every_layout() {
		use crate::arrange::Columns;
		let data: Vec<Data> = SCREEN_LINES.iter().filter_map(|l| Data::from_value(fixture(l))).collect();
		let theme = Theme::new(crate::theme::Depth::None, false);
		let states: HashMap<String, Value> = data.iter().flat_map(|d| d.widgets.clone()).collect();
		let (hists, choices, sort, log) = (HashMap::new(), Choices::none(), BTreeMap::new(), BTreeMap::new());
		for path in SCREEN_UIS {
			let ui: Ui = serde_json::from_value(fixture(path)).expect(path);
			for d in &ui.dashboards {
				for density in Density::ALL {
					for columns in Columns::ALL {
						for (w, h) in [(40u16, 20u16), (70, 30), (120, 40), (200, 50)] {
							let mut world = world(&ui, &theme, &states, &hists, &choices, &sort, &log);
							world.layout = Layout { columns, density };
							world.viewport = h;
							let mut page = Page::new(&ui, &d.id);
							page.layout(&world, w);
							let at = format!("{path} {} {density:?} {columns:?} {w}x{h}", d.id);
							for (i, a) in page.placed.iter().enumerate() {
								assert!(a.rect.right() <= w, "{at}: {} past the edge", a.id);
								for b in &page.placed[i + 1..] {
									let nested = b.parents.contains(&a.id) || a.parents.contains(&b.id);
									assert!(nested || !a.rect.intersects(b.rect), "{at}: {} over {}", a.id, b.id);
								}
							}
							let full = Rect::new(0, 0, w, page.height.max(1));
							for p in page.placed.clone() {
								for focused in [false, true] {
									let mut buf = Buffer::empty(full);
									let node = node_mut(&mut page.nodes, &p.path).expect("node");
									let cx = world.cx(&node.widget, !p.parents.is_empty());
									node.view.render(&cx, p.rect, &mut buf, focused);
									for y in 0..full.height {
										for x in 0..w {
											if !p.rect.contains((x, y).into()) {
												assert_eq!(buf[(x, y)], ratatui::buffer::Cell::default(), "{at}: {} drew at {x},{y}", p.id);
											}
										}
									}
								}
							}
						}
					}
				}
			}
		}
	}

	/// The dashboards whose compact screens are kept as they were designed: every kind of widget,
	/// with readings.
	const COMPACT_KEPT: [&str; 4] = [
		"ui.json home ",
		"0.7/ui-ups.json ups.eco ",
		"0.8/ui-sources.json sources ",
		"0.10/ui-displays.json control ",
	];

	/// Compact, a card is a title line over what it shows, a reading one line: as designed, at 40,
	/// 70, 120 and 200 cells.
	#[test]
	fn compact_is_as_designed() {
		let all = screens(Layout {
			density: Density::Compact,
			..Layout::default()
		});
		let now: String = all
			.split_inclusive('\n')
			.scan(false, |keep, line| {
				if let Some(name) = line.strip_prefix("== ") {
					*keep = COMPACT_KEPT.iter().any(|k| name.starts_with(k));
				}
				Some(if *keep { line } else { "" })
			})
			.collect();
		if let Ok(path) = std::env::var("GOLDEN_COMPACT_OUT") {
			std::fs::write(path, &now).expect("golden");
		}
		let was = include_str!("golden/compact.txt");
		for (k, (a, b)) in was.lines().zip(now.lines()).enumerate() {
			assert_eq!(a, b, "line {} of golden/compact.txt", k + 1);
		}
		assert_eq!(was.lines().count(), now.lines().count());
	}

	#[test]
	fn compact_is_shorter_and_roomy_taller() {
		let short = |layout: Layout, at: &str| {
			screens(layout)
				.split("\n== ")
				.find(|s| s.starts_with(at))
				.map(|s| s.lines().count())
				.unwrap_or(0)
		};
		let (compact, normal, roomy) = (
			Layout {
				density: Density::Compact,
				..Layout::default()
			},
			Layout::default(),
			Layout {
				density: Density::Roomy,
				..Layout::default()
			},
		);
		for at in [
			"ui-default.json overview 120x40",
			"ui-default.json overview 70x30",
			"ui.json home 120x40",
			"0.7/ui-ups.json ups.eco 120x40",
		] {
			let (c, n, r) = (short(compact, at), short(normal, at), short(roomy, at));
			assert!(c > 0 && c * 3 <= n * 2 && n < r, "{at}: compact {c}, normal {n}, roomy {r}");
		}
	}
}
