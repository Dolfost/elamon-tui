//! `media`: the players (MPRIS) and the computer's volume, as the page's media card: the track,
//! its artist and album, how far along (moving on between lines while it plays), each player with
//! its status and its own volume, and the computer's volume. Keys run the built-in actions as far
//! as the computer offers them and the player can: Enter or space plays or pauses
//! (`media.play_pause`), `n` and `p` the next and previous track, ←/→ seek ten seconds (a minute
//! with Shift; `media.seek`), `+` and `-` the volume, `m` mute (`volume.set`); ↑/↓ choose among
//! several players. A seek or the volume moved key by key is sent once the keys stop. A player's
//! own volume is shown only: no action sets it. No covers in a terminal.
use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
	buffer::Buffer,
	layout::Rect,
	style::{Modifier, Style},
};
use serde_json::{Map, Value, json};

use super::common::{Frame, LOADING, accent, bar, card_head, compact, frame_note, put, put_right};
use super::{ActionEnd, Answer, Cmd, Cx, Outcome, View};
use crate::actions::settle::{Debounce, Presses, Settle, settle_wait, spinner};
use crate::actions::words;
use crate::format;
use crate::proto::{Player, Widget};

const PLAY_PAUSE: &str = "media.play_pause";
const NEXT: &str = "media.next";
const PREVIOUS: &str = "media.previous";
const SEEK: &str = "media.seek";
const VOLUME: &str = "volume.set";
/// A step of the volume, in %.
const VOLUME_STEP: f64 = 5.0;
/// A seek, in seconds; with Shift, a minute.
const SEEK_STEP: f64 = 10.0;
const SEEK_BIG: f64 = 60.0;

pub struct Media {
	/// The player chosen, by id; the first playing one, else the first, without.
	chosen: Option<String>,
	/// This computer's clock when the last `data` line came: where a playing track moves on from.
	line_at: i64,
	/// A seek moved key by key: the player and where to.
	seek: Debounce<(String, f64)>,
	/// Seeked there; shown until a line comes after the answer.
	seeked: Option<(String, f64, bool)>,
	/// The volume moved key by key.
	volume: Debounce<f64>,
	volume_sent: Settle,
	/// The actions on their way, by id: one of each at a time.
	running: HashSet<String>,
	presses: Presses,
}

/// Where a track is at `now`: its place as read at `line_at`, moved on while it plays, within its
/// length (the app's `playbackPosition`).
pub fn position(p: &Player, line_at: i64, now: i64, moving: bool) -> f64 {
	let end = p.length.unwrap_or(0.0).max(0.0);
	let start = p.position.unwrap_or(0.0).clamp(0.0, end);
	if !moving || p.status != "Playing" {
		return start;
	}
	let elapsed = (now - line_at).max(0) as f64 / 1000.0;
	(start + elapsed).clamp(0.0, end)
}

impl Media {
	pub fn new(_w: &Widget) -> Media {
		Media {
			chosen: None,
			line_at: 0,
			seek: Debounce::default(),
			seeked: None,
			volume: Debounce::default(),
			volume_sent: Settle::default(),
			running: HashSet::new(),
			presses: Presses::default(),
		}
	}

	fn player(&self, players: &[Player]) -> Option<usize> {
		if let Some(i) = self.chosen.as_ref().and_then(|id| players.iter().position(|p| &p.id == id)) {
			return Some(i);
		}
		players
			.iter()
			.position(|p| p.status == "Playing")
			.or((!players.is_empty()).then_some(0))
	}

	/// Why `action` can't run now; none when it can.
	fn blocked(cx: &Cx, action: &str) -> Option<String> {
		if cx.action(action).is_none() {
			Some("The computer doesn't offer that now".into())
		} else if !cx.control_on {
			Some(words::control_off(cx.ui.control.off_reason.as_deref()).into())
		} else {
			None
		}
	}

	fn run(&mut self, cx: &Cx, action: &str, params: Map<String, Value>, phrase: &str) -> Outcome {
		if let Some(why) = Self::blocked(cx, action) {
			return Outcome::Cmd(Cmd::Toast(why));
		}
		if !self.running.insert(action.to_owned()) {
			return Outcome::Consumed;
		}
		Outcome::Cmd(Cmd::Run {
			action: action.into(),
			params,
			phrase: Some(phrase.into()),
		})
	}

	/// A press of what runs once a press (play, next, mute): not while the key repeats.
	fn press(&mut self, cx: &Cx, key: &KeyEvent, action: &str) -> bool {
		self.presses.take(cx.now, key.kind == KeyEventKind::Repeat) && !self.running.contains(action)
	}

	fn with_player(p: &Player) -> Map<String, Value> {
		let mut m = Map::new();
		m.insert("player".into(), json!(p.id));
		m
	}

	/// The volume shown: being moved, sent and not said back yet, or the computer's.
	fn volume_shown(&mut self, cx: &Cx) -> Option<(f64, bool, bool)> {
		let (level, muted) = cx.st()?.volume()?;
		if let Some(v) = self.volume.get() {
			return Some((*v, muted, true));
		}
		let now = Value::from(level);
		let wait = settle_wait(cx.ui.interval_ms());
		match self.volume_sent.pending(Some(&now), cx.now, wait).and_then(Value::as_f64) {
			Some(v) => Some((v, muted, true)),
			None => Some((level, muted, false)),
		}
	}

	/// Where player `p` is shown to be: seeked to, else moving on from the last line.
	fn place(&self, cx: &Cx, p: &Player) -> f64 {
		if let Some((id, to)) = self.seek.get()
			&& *id == p.id
		{
			return *to;
		}
		if let Some((id, to, _)) = &self.seeked
			&& *id == p.id
		{
			return *to;
		}
		position(p, self.line_at, cx.now.max(self.line_at), cx.live)
	}

	fn send_seek(&mut self, cx: &Cx) -> Outcome {
		if self.running.contains(SEEK) {
			return Outcome::Ignored;
		}
		let Some((player, to)) = self.seek.take() else {
			return Outcome::Ignored;
		};
		let mut m = Map::new();
		m.insert("player".into(), json!(player));
		// Seconds, to the tenth, as the page sends them.
		m.insert("position".into(), json!((to * 10.0).round() / 10.0));
		self.seeked = Some((player, to, false));
		let out = self.run(cx, SEEK, m, "Position");
		if !matches!(out, Outcome::Cmd(Cmd::Run { .. })) {
			self.seeked = None;
		}
		out
	}

	fn send_volume(&mut self, cx: &Cx) -> Outcome {
		if self.running.contains(VOLUME) {
			return Outcome::Ignored;
		}
		let Some(level) = self.volume.take() else {
			return Outcome::Ignored;
		};
		let mut m = Map::new();
		m.insert("level".into(), json!(level.round() as i64));
		let out = self.run(cx, VOLUME, m, "Volume");
		if matches!(out, Outcome::Cmd(Cmd::Run { .. })) {
			self.volume_sent.start(json!(level.round()));
		}
		out
	}
}

impl View for Media {
	fn height(&self, cx: &Cx, _width: u16) -> u16 {
		// A player takes its track, its artist, its place and the players; the volume a row when
		// it is read. Kept as it is while a track changes.
		// Compact, the track and who by on one row.
		let f = Frame::of(cx);
		let Some(s) = cx.st() else { return f.rows() + 1 };
		let player = match (s.players().is_empty(), compact(cx)) {
			(true, _) => 1,
			(false, true) => 3,
			(false, false) => 4,
		};
		f.rows() + player + u16::from(s.volume().is_some())
	}

	fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool) {
		let (inner, head) = card_head(cx, area, buf, focused, None, 0);
		if inner.height == 0 || inner.width < 4 {
			return;
		}
		let w = inner.width.saturating_sub(2);
		let (x, mut y) = (inner.x + 1, inner.y);
		let dim = Style::default().fg(cx.theme.dim);
		let text = Style::default().fg(cx.theme.text);
		let Some(s) = cx.st() else {
			put(buf, x, y, LOADING, w, dim);
			return;
		};
		let players = s.players();
		match self.player(&players).and_then(|i| players.get(i).map(|p| (i, p))) {
			None => {
				put(buf, x, y, "Nothing playing", w, dim);
				y += 1;
			}
			Some((i, p)) => {
				let mark = match p.status.as_str() {
					"Playing" => "▶",
					"Paused" => "⏸",
					_ => "■",
				};
				let mark = if self.running.contains(PLAY_PAUSE) { spinner(cx.now) } else { mark };
				let title = p.title.as_deref().map(words::clean).unwrap_or_else(|| {
					if p.status == "Stopped" {
						"Nothing playing".into()
					} else {
						"Unknown track".into()
					}
				});
				let used = put(buf, x, y, &format!("{mark} {title}"), w, text.add_modifier(Modifier::BOLD));
				let by: Vec<String> = [p.artist.as_deref(), p.album.as_deref()]
					.into_iter()
					.flatten()
					.map(words::clean)
					.filter(|t| !t.is_empty())
					.collect();
				// Compact, who by after the track, on its row.
				if !compact(cx) {
					y += 1;
					put(buf, x + 2, y, &by.join(" · "), w.saturating_sub(2), dim);
				} else if !by.is_empty() {
					put(buf, x + used, y, &format!(" — {}", by.join(" · ")), w.saturating_sub(used), dim);
				}
				y += 1;
				match p.length.filter(|l| *l > 0.0) {
					Some(len) => {
						let at = format::track(self.place(cx, p));
						let end = format::track(len);
						let used = put(buf, x + 2, y, &at, w.saturating_sub(2), text);
						let ew = put_right(buf, inner.right() - 1, y, &end, w.saturating_sub(used + 4), dim);
						let bar_w = w.saturating_sub(used + ew + 4);
						if bar_w >= 3 {
							let frac = (self.place(cx, p) / len).clamp(0.0, 1.0);
							bar(buf, x + 3 + used, y, bar_w, frac, accent(cx), cx.theme.track);
						}
					}
					None => {
						put(buf, x + 2, y, &p.status, w.saturating_sub(2), dim);
					}
				}
				y += 1;
				// The players: each its status and name, the chosen marked; its own volume.
				let mut at = x;
				let right = inner.right().saturating_sub(1);
				for (k, q) in players.iter().enumerate() {
					let glyph = match q.status.as_str() {
						"Playing" => "▶",
						"Paused" => "⏸",
						_ => "■",
					};
					let name = format!("{glyph} {}", words::clean(&q.name));
					let style = if k == i {
						text.add_modifier(
							Modifier::BOLD
								| if players.len() > 1 {
									Modifier::UNDERLINED
								} else {
									Modifier::empty()
								},
						)
					} else {
						dim
					};
					if at >= right {
						break;
					}
					at += put(buf, at, y, &name, right - at, style);
					if k == i
						&& let Some(v) = q.volume
					{
						at += put(buf, at, y, &format!(" {}", format::percent(v)), right.saturating_sub(at), dim);
					}
					at += 2;
				}
				if players.len() > 1 && at + 6 < right {
					put_right(buf, right, y, &format!("{}/{} ↑↓", i + 1, players.len()), 8, dim);
				}
				y += 1;
			}
		}
		// The computer's volume.
		if let Some((level, muted, moving)) = self.volume_shown(cx)
			&& y < inner.bottom()
		{
			let enabled = Self::blocked(cx, VOLUME).is_none();
			let figure = if muted {
				format!("muted ({})", format::percent(level))
			} else {
				format::percent(level)
			};
			let figure = if moving { format!("{} {figure}", spinner(cx.now)) } else { figure };
			let fw = put_right(
				buf,
				inner.right() - 1,
				y,
				&figure,
				w / 2,
				Style::default().fg(if muted { cx.theme.warn } else { cx.theme.text }),
			);
			let lw = put(buf, x, y, "♪ Volume", w.saturating_sub(fw + 1), if enabled { text } else { dim });
			let bar_w = w.saturating_sub(lw + fw + 2);
			if bar_w >= 3 {
				let color = if muted || !enabled { cx.theme.dim } else { accent(cx) };
				bar(buf, x + lw + 1, y, bar_w, (level / 100.0).clamp(0.0, 1.0), color, cx.theme.track);
			}
		}
		if focused && inner.width > 20 {
			// The keys, in the bottom border (compact, at the right of the title), as far as they fit.
			let keys = if cx.control_on {
				" ⏎ play/pause · n p · ←→ seek · +- vol · m mute "
			} else {
				" control off "
			};
			let room = if compact(cx) { head.width } else { inner.width.saturating_sub(2) };
			frame_note(cx, area, buf, keys, room, Style::default().fg(cx.theme.focus));
		}
	}

	fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome {
		let Some(s) = cx.st() else { return Outcome::Ignored };
		let players = s.players();
		let i = self.player(&players);
		let current = i.and_then(|i| players.get(i));
		let shift = key.modifiers.contains(KeyModifiers::SHIFT);
		match key.code {
			KeyCode::Enter | KeyCode::Char(' ') => {
				let Some(p) = current else { return Outcome::Ignored };
				if !self.press(cx, &key, PLAY_PAUSE) {
					return Outcome::Consumed;
				}
				if let Some(why) = Self::blocked(cx, PLAY_PAUSE) {
					return Outcome::Cmd(Cmd::Toast(why));
				}
				if !(p.can_play || p.can_pause) {
					return Outcome::Cmd(Cmd::Toast(format!("{} can't play or pause now", words::clean(&p.name))));
				}
				let phrase = if p.status == "Playing" { "Pause" } else { "Play" };
				self.run(cx, PLAY_PAUSE, Self::with_player(p), phrase)
			}
			KeyCode::Char(c @ ('n' | 'p')) => {
				let Some(p) = current else { return Outcome::Consumed };
				let (action, can, phrase) = if c == 'n' {
					(NEXT, p.can_next, "Next")
				} else {
					(PREVIOUS, p.can_previous, "Previous")
				};
				if !self.press(cx, &key, action) {
					return Outcome::Consumed;
				}
				if let Some(why) = Self::blocked(cx, action) {
					return Outcome::Cmd(Cmd::Toast(why));
				}
				if !can {
					return Outcome::Cmd(Cmd::Toast(format!(
						"{} has no {} track",
						words::clean(&p.name),
						phrase.to_lowercase()
					)));
				}
				self.run(cx, action, Self::with_player(p), phrase)
			}
			KeyCode::Left | KeyCode::Right => {
				let Some(p) = current else { return Outcome::Ignored };
				if let Some(why) = Self::blocked(cx, SEEK) {
					return Outcome::Cmd(Cmd::Toast(why));
				}
				let Some(len) = p.length.filter(|l| *l > 0.0) else {
					return Outcome::Cmd(Cmd::Toast("Nothing to seek in".into()));
				};
				if !p.can_seek {
					return Outcome::Cmd(Cmd::Toast(format!("{} can't seek", words::clean(&p.name))));
				}
				let by = if shift { SEEK_BIG } else { SEEK_STEP } * if key.code == KeyCode::Left { -1.0 } else { 1.0 };
				let to = (self.place(cx, p) + by).clamp(0.0, len);
				self.seek.set((p.id.clone(), to), cx.now);
				Outcome::Consumed
			}
			KeyCode::Char('+' | '=' | '-') => {
				let Some((level, _, _)) = self.volume_shown(cx) else {
					return Outcome::Cmd(Cmd::Toast("The computer's volume can't be read".into()));
				};
				if let Some(why) = Self::blocked(cx, VOLUME) {
					return Outcome::Cmd(Cmd::Toast(why));
				}
				let by = if key.code == KeyCode::Char('-') {
					-VOLUME_STEP
				} else {
					VOLUME_STEP
				};
				let to = ((level / VOLUME_STEP).round() * VOLUME_STEP + by).clamp(0.0, 100.0);
				self.volume.set(to, cx.now);
				Outcome::Consumed
			}
			KeyCode::Char('m') => {
				let Some((_, muted)) = s.volume() else {
					return Outcome::Cmd(Cmd::Toast("The computer's volume can't be read".into()));
				};
				if !self.press(cx, &key, VOLUME) {
					return Outcome::Consumed;
				}
				let mut m = Map::new();
				m.insert("muted".into(), json!(!muted));
				self.run(cx, VOLUME, m, if muted { "Unmute" } else { "Mute" })
			}
			// Among several players; past the first or the last, the app's (the focus moves on).
			KeyCode::Up | KeyCode::Char('k') if players.len() > 1 && i.is_some_and(|i| i > 0) => {
				self.chosen = i.and_then(|i| players.get(i - 1)).map(|p| p.id.clone());
				Outcome::Consumed
			}
			KeyCode::Down | KeyCode::Char('j') if players.len() > 1 && i.is_some_and(|i| i + 1 < players.len()) => {
				self.chosen = i.and_then(|i| players.get(i + 1)).map(|p| p.id.clone());
				Outcome::Consumed
			}
			KeyCode::Esc if self.seek.get().is_some() || self.volume.get().is_some() => {
				self.seek.clear();
				self.volume.clear();
				Outcome::Consumed
			}
			_ => Outcome::Ignored,
		}
	}

	fn data(&mut self, cx: &Cx) -> Outcome {
		if cx.state.is_some() {
			self.line_at = cx.now;
			// A line after the seek's answer has where it went.
			if self.seeked.as_ref().is_some_and(|(_, _, answered)| *answered) {
				self.seeked = None;
			}
		}
		Outcome::Ignored
	}

	fn tick(&mut self, cx: &Cx) -> Outcome {
		if self.seek.due(cx.now)
			&& let o @ Outcome::Cmd(_) = self.send_seek(cx)
		{
			return o;
		}
		if self.volume.due(cx.now) {
			return self.send_volume(cx);
		}
		Outcome::Ignored
	}

	fn leave(&mut self, cx: &Cx) -> Outcome {
		// A seek or a volume moved and left: sent now, or dropped while the one before still
		// runs; never sent when the page comes back.
		let mut out = Vec::new();
		for o in [self.send_seek(cx), self.send_volume(cx)] {
			if let Outcome::Cmd(c) = o {
				out.push(c);
			}
		}
		self.seek.clear();
		self.volume.clear();
		match out.len() {
			0 => Outcome::Ignored,
			1 => Outcome::Cmd(out.remove(0)),
			_ => Outcome::Cmd(Cmd::Many(out)),
		}
	}

	fn answer(&mut self, cx: &Cx, answer: Answer) -> Outcome {
		let Answer::Action { action, end } = answer else {
			return Outcome::Ignored;
		};
		if !self.running.remove(&action) {
			return Outcome::Ignored;
		}
		match action.as_str() {
			SEEK => match (&end, self.seeked.as_mut()) {
				(ActionEnd::Done(_), Some(s)) => s.2 = true,
				_ => self.seeked = None,
			},
			VOLUME => self.volume_sent.end(&end, cx.now),
			_ => {}
		}
		if !matches!(end, ActionEnd::Done(_)) {
			self.presses.ended(cx.now);
		}
		Outcome::Consumed
	}

	fn clear(&mut self) {
		self.seek.clear();
		self.volume.clear();
		self.volume_sent.clear();
		self.seeked = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::actions::kit::Kit;
	use crate::actions::settle::DEBOUNCE_MS;
	use crate::proto::ActionResult;

	fn players() -> Value {
		json!({
			"players": [
				{"id": "spotify", "name": "Spotify", "status": "Paused", "title": "Song", "artist": "Band", "album": "Record",
				 "length": 200.0, "position": 60.0, "volume": 80.0, "has_art": true,
				 "can_next": true, "can_previous": false, "can_play": true, "can_pause": true, "can_seek": true},
				{"id": "firefox", "name": "Firefox", "status": "Playing", "title": "Video", "length": 600.0, "position": 10.0,
				 "has_art": false, "can_next": false, "can_previous": false, "can_play": true, "can_pause": true, "can_seek": false}
			],
			"volume": {"level": 40.0, "muted": false}
		})
	}

	fn kit() -> (Kit, Widget) {
		let mut kit = Kit::new("ui-default.json");
		kit.ui.control.enabled = true;
		let w = kit.widget(json!({"id": "control/media", "type": "media", "span": 4, "label": "Media", "icon": "music"}));
		kit.state(&w, players());
		(kit, w)
	}

	fn press(m: &mut Media, kit: &Kit, w: &Widget, code: KeyCode) -> Outcome {
		m.key(&kit.cx(w), KeyEvent::from(code))
	}

	#[test]
	fn a_playing_track_moves_on_between_lines() {
		let p: Player = serde_json::from_value(json!({"status": "Playing", "length": 60.0, "position": 10.0})).expect("player");
		assert_eq!(position(&p, 1_000, 1_000, true), 10.0);
		assert_eq!(position(&p, 1_000, 1_500, true), 10.5);
		assert_eq!(position(&p, 0, 30_000, true), 40.0);
		assert_eq!(position(&p, 0, 300_000, true), 60.0);
		// Not live, or not playing: where it was read.
		assert_eq!(position(&p, 0, 30_000, false), 10.0);
		let paused = Player {
			status: "Paused".into(),
			..p.clone()
		};
		assert_eq!(position(&paused, 0, 30_000, true), 10.0);
		// A clock behind the line doesn't move it back.
		assert_eq!(position(&p, 5_000, 1_000, true), 10.0);
		let none = Player {
			position: None,
			..p.clone()
		};
		assert_eq!(position(&none, 0, 0, true), 0.0);

		let (mut kit, w) = kit();
		let mut m = Media::new(&w);
		m.data(&kit.cx(&w));
		// Firefox plays: chosen first; its place moves on with the clock.
		let screen = kit.draw(&mut m, &w, 60, 7, false);
		assert!(
			screen.contains("▶ Video") && screen.contains("0:10") && screen.contains("10:00"),
			"{screen}"
		);
		kit.now += 5_000;
		assert!(kit.draw(&mut m, &w, 60, 7, false).contains("0:15"));
		kit.live = false;
		assert!(kit.draw(&mut m, &w, 60, 7, false).contains("0:10"));
	}

	#[test]
	fn keys_run_what_the_player_can() {
		let (mut kit, w) = kit();
		let mut m = Media::new(&w);
		m.data(&kit.cx(&w));
		// Firefox: pause; it can't seek, nor go to the next.
		match press(&mut m, &kit, &w, KeyCode::Enter) {
			Outcome::Cmd(Cmd::Run { action, params, phrase }) => {
				assert_eq!(action, "media.play_pause");
				assert_eq!(params.get("player"), Some(&json!("firefox")));
				assert_eq!(phrase.as_deref(), Some("Pause"));
			}
			other => panic!("{other:?}"),
		}
		// Not again while it runs, nor while the key repeats.
		kit.now += 1_000;
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Enter), Outcome::Consumed));
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Right), Outcome::Cmd(Cmd::Toast(_))));
		kit.now += 1_000;
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Char('n')), Outcome::Cmd(Cmd::Toast(_))));
		// Up to Spotify: next, and a seek sent once the keys stop.
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Up), Outcome::Consumed));
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Up), Outcome::Ignored));
		kit.now += 1_000;
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Char('n')), Outcome::Cmd(Cmd::Run { ref action, .. }) if action == "media.next"));
		press(&mut m, &kit, &w, KeyCode::Right);
		press(&mut m, &kit, &w, KeyCode::Right);
		assert!(kit.draw(&mut m, &w, 60, 7, true).contains("1:20"));
		assert!(matches!(m.tick(&kit.cx(&w)), Outcome::Ignored));
		kit.now += DEBOUNCE_MS;
		match m.tick(&kit.cx(&w)) {
			Outcome::Cmd(Cmd::Run { action, params, .. }) => {
				assert_eq!(action, "media.seek");
				assert_eq!(params.get("player"), Some(&json!("spotify")));
				assert_eq!(params.get("position"), Some(&json!(80.0)));
			}
			other => panic!("{other:?}"),
		}
		// Where it seeked to, until a line after the answer says where it is.
		m.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "media.seek".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		assert!(kit.draw(&mut m, &w, 60, 7, true).contains("1:20"));
		m.data(&kit.cx(&w));
		assert!(kit.draw(&mut m, &w, 60, 7, true).contains("1:00"));
	}

	#[test]
	fn the_volume_and_mute() {
		let (mut kit, w) = kit();
		let mut m = Media::new(&w);
		for _ in 0..3 {
			press(&mut m, &kit, &w, KeyCode::Char('+'));
		}
		assert!(kit.draw(&mut m, &w, 60, 7, false).contains("55%"));
		kit.now += DEBOUNCE_MS;
		match m.tick(&kit.cx(&w)) {
			Outcome::Cmd(Cmd::Run { action, params, .. }) => {
				assert_eq!(action, "volume.set");
				assert_eq!(params, json!({"level": 55}).as_object().cloned().expect("object"));
			}
			other => panic!("{other:?}"),
		}
		match press(&mut m, &kit, &w, KeyCode::Char('m')) {
			Outcome::Consumed => {}
			other => panic!("mute while the volume is being set: {other:?}"),
		}
		m.answer(
			&kit.cx(&w),
			Answer::Action {
				action: "volume.set".into(),
				end: ActionEnd::Done(ActionResult::default()),
			},
		);
		// Pending until the stream says 55.
		assert!(kit.draw(&mut m, &w, 60, 7, false).contains("55%"));
		kit.now += 1_000;
		match press(&mut m, &kit, &w, KeyCode::Char('m')) {
			Outcome::Cmd(Cmd::Run { params, phrase, .. }) => {
				assert_eq!(params.get("muted"), Some(&json!(true)));
				assert_eq!(phrase.as_deref(), Some("Mute"));
			}
			other => panic!("{other:?}"),
		}
		// Control off: says why, runs nothing.
		kit.ui.control.enabled = false;
		let mut m = Media::new(&w);
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Char('n')), Outcome::Cmd(Cmd::Toast(ref t)) if t.starts_with("Control is off")));
	}

	#[test]
	fn nothing_playing_and_loading() {
		let (mut kit, w) = kit();
		let mut m = Media::new(&w);
		kit.states.clear();
		assert_eq!(m.height(&kit.cx(&w), 60), 3);
		assert!(kit.draw(&mut m, &w, 60, 3, false).contains('…'));
		kit.state(&w, json!({"players": []}));
		assert_eq!(m.height(&kit.cx(&w), 60), 3);
		assert!(kit.draw(&mut m, &w, 60, 3, false).contains("Nothing playing"));
		assert!(matches!(press(&mut m, &kit, &w, KeyCode::Enter), Outcome::Ignored));
		// At 40 columns, all of it still draws.
		kit.state(&w, players());
		let screen = kit.draw(&mut m, &w, 40, 7, true);
		assert!(screen.contains("Video") && screen.contains("♪ Volume"), "{screen}");
	}
}
