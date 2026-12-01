# elamon-tui: plan

A terminal client for [Elamon](https://github.com/Elaizes/elamon): it pairs with an `elamond`,
draws the dashboards the service describes, and runs its actions, as the Android app and the web
page do. A separate repository; nothing of elamond changes.

Reference checkout (read-only, never edit): `~/Projects/elamon`.

- `docs/protocol.md` is the contract. `docs/config.md` (Widgets, Formats, Levels, Colours, Icons)
  says what each widget means.
- `elamond/web/js/` is the model client: 7k lines of plain JS that do everything this does. When in
  doubt about behaviour (reconnecting, long ranges, log paging, confirm flows, wording in
  `strings.js`), do what the page does.
- `fixtures/` here is a copy of `elamond/fixtures` (commit in `fixtures/UPSTREAM`): every shape of
  the protocol. Tests decode them.

## Decisions

- Rust 2024, `ratatui` + `crossterm`, `tokio`, `reqwest` over `rustls` (ring). Hard tabs, as elamon.
- Build and test only through the dev shell: `nix develop -c cargo build` (no cargo outside it).
- The service's certificate is self-signed: the client trusts **only** the SHA-256 fingerprint it
  pinned at pairing (a custom rustls verifier; no CA roots, no hostname check), and accepts a
  computer only with the paired `id`. Never a "skip verification" path.
- It is a client of kind `tui`: `Elamon-Client: tui/<version>`. Today's service takes an unknown
  kind as `android` of an unknown version, which is what we want (Bearer token, the android part of
  the profile ignored). A `tui` kind in elamond is a later, upstream change.
- Widget types it lists in `widgets=`: all seventeen
  (`value,gauge,meter,status,bars,graph,list,table,button,toggle,select,slider,text,group,media,timeline,log`).
- Out of scope for 0.1: the admin API and the dashboard editor, mDNS discovery, media covers,
  unlocking (`unlock` has no meaning in a terminal: ignored), `rekey`.
- State on disk: `$XDG_CONFIG_HOME/elamon-tui/machines.json` (mode 600: tokens), the last `ui` of
  each computer in `$XDG_CACHE_HOME/elamon-tui/`, per-widget choices (collapsed, range) in
  `$XDG_STATE_HOME/elamon-tui/`, and the Layout menu's (the client's own) in its `layout.json`.

## Command line

    elamon-tui                      open the computer opened last (or the only one)
    elamon-tui <name|id>            open that one
    elamon-tui pair <link|host[:port]> [--code 123456] [--name "Laptop terminal"]
    elamon-tui list                 the paired computers
    elamon-tui forget <name|id>     POST /unpair, then drop it
    elamon-tui --dump-ui / --snapshot <dashboard>   JSON to stdout, for scripts and for debugging

`pair` takes an `elamon://pair?...` link (id, fp, code, hosts all in it) or a host: then it reads
`hello`, shows the fingerprint for the person to compare with what `elamond pair` printed, asks
for the code, and waits up to 100 s saying "confirm on the computer".

## Layout of the crate

    src/main.rs            the command line, wiring
    src/proto/             serde types: hello, pair, ui (Widget, Action, Param), stream lines, states, errors
    src/net/tls.rs         the pinned-fingerprint verifier
    src/net/client.rs      Client: get/post JSON, ApiError{status,code,message,body}, endpoints tried in order
    src/net/stream.rs      the NDJSON stream as a task: reconnect with backoff, `POST /stream/{id}` changes
    src/net/pair.rs        pairing link parsing, hello, pair
    src/store.rs           machines.json, ui cache, per-widget choices, the layout's file
    src/arrange.rs         the Layout menu's choices (columns, density), kept only as picked
    src/format.rs          formats (fixtures/formats.json), durations, times           [leaf]
    src/theme.rs           colours: names, levels and blend → terminal colours        [leaf]
    src/draw/              braille line chart, spark, meter, ring, segment bar, bars, axes, chart math  [leaf]
    src/app/               the model and the event loop: tabs, the dashboard stack (`open`), focus, scrolling, dialogs, toasts
    src/ui/shell.rs        frame: title bar with header chips, tabs, status line, help, the Layout menu
    src/ui/grid.rs         the 4-column grid (2 when narrow; 8 when very wide; or as the Layout menu asks), rows shared evenly
    src/ui/widgets/<type>.rs   one file per widget type behind one trait
    src/actions/          running an action: params form, confirm, confirm_text, results, errors in words;
                           what the control widgets share (settling, debounce, held keys: settle.rs)

The widget trait (owned by the foundation; every widget file implements it):

    trait View {
        fn height(&self, cx: &Cx, width: u16) -> u16;            // rows it wants at this width
        fn render(&mut self, cx: &Cx, area: Rect, buf: &mut Buffer, focused: bool);
        fn key(&mut self, cx: &Cx, key: KeyEvent) -> Outcome;      // Ignored | Consumed | Cmd(..)
        fn focusable(&self, cx: &Cx) -> bool;
        // and, each with a default: paste, leave (its page goes), data (every `data` line),
        // tick, answer (to a Cmd it asked), click, wheel, cursor, inner (a group), clear
    }

The whole of it, and how to write a widget, is in `src/ui/widgets/mod.rs`.

`Cx` gives the widget's description, its state from the last `data` line, its history, the profile
(fahrenheit, network_bits), the theme, whether control is on, and the layout's density (compact: a
title line rather than a box, `common::card_head`; `Frame` says what a card's frame takes). `Cmd` is
how a widget asks the app for something: run an action, open a dashboard, change the stream (sort, log filter), fetch
`/history` or `/log`. Views keep their own UI state (scroll, selection, search text) and live as
long as their dashboard's `ui` version.

## Keys

`1`–`9`/`[` `]` tabs · `Tab`/`Shift-Tab`/arrows/`hjkl` focus · `Enter` act/open · `Esc`/`Backspace`
back · `/` search (table, log) · `s` sort · `r` range (graph, timeline) · `f` level (log) ·
`space` fold · `L` layout · `Ctrl-R` connect again now · `?` help · `q` quit (`R`, `S`, `F` step back). Mouse:
click to focus/act (a widget that moved under the pointer a moment before is only focused), wheel
to scroll. A paste (bracketed) goes only into a search being typed, never into a question.
The help overlay (`src/ui/shell.rs`, `HELP`) is the full list.

## Phases

1. **Foundation** (one agent) — proto, net, store, the command line, pairing, the app loop, shell,
   grid, the View trait, and plain first versions of every widget so that all tabs of a real
   service show live values. In parallel, **leaf** (one agent): format, theme, draw.
2. **Widgets** (parallel agents, one family each, own files only):
   a. readings: value/spark, gauge, meter, status, bars, list, text, group, graph with long
      ranges (`/history`), timeline with legend;
   b. table (sort, search, expand, row actions, row_open) and log (filter, search, paging by `/log`);
   c. control: button, toggle, select, slider, media, the action flow and its dialogs.
3. **Review and the real thing** — a reviewer reads the whole against protocol.md; the client is
   paired with the user's elamond on `dtissot` (needs the user at `elamond pair`) and every tab
   is looked at in tmux at several sizes. README and a guide.

## Testing

- `cargo test`: every fixture decodes; `formats.json` cases; chart math; grid; stream line handling.
- `dev/throwaway.sh`: a throwaway elamond on 127.0.0.1 with settings, data and a port of its own
  (modelled on `elamond/web/test/browser.sh` in the reference; binary at `target/elamond/bin/elamond`,
  built from the reference with `nix build .#elamond`), paired with `elamond pair --yes`.
- The TUI itself is driven in `tmux` (`tmux new-session -d -x 120 -y 40 …`, `send-keys`,
  `capture-pane -p`) against the throwaway service: that is how a change is seen working.
- Never act on a real computer in tests: actions are run only against the throwaway service.
