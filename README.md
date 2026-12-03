# elamon-tui

The dashboards of a computer that runs [Elamon](https://github.com/Elaizes/elamon)'s service, in a
terminal, live.

It is an independent client of `elamond`, beside the Android app and the service's own web page:
a separate project, which only reads what the service already serves to the app (the protocol in
Elamon's [docs/protocol.md](https://github.com/Elaizes/elamon/blob/main/docs/protocol.md)).
Nothing of Elamon changes for it, and it is not part of Elamon.

```
 Throwaway  Admin
 NixOS 26.05 (Yarara)   ● Up 3 d 21 h   ● On AC power
  1 Overview   2 Processes   3 Sensors   4 Control
╭ ▣ CPU ───────────────────────────────────── › ╮ ╭ ▤ Memory ─────────────────────────────────── › ╮
│  ⢀⣤⠶⠶⠶⣤⡀   43°C · 1.40 GHz                    │ │  ⢀⣤⠶⠶⠶⣤⡀   11.0 GiB of 31.0 GiB                │
│ ⣰⠟⠁   ⠈⠻⣆                                     │ │ ⣰⠟⠁   ⠈⠻⣆                                      │
│ ⣿  1%   ⣿                                     │ │ ⣿  35%  ⣿                                      │
│ ⠹⣦     ⣴⠏                                     │ │ ⠹⣦     ⣴⠏                                      │
╰───────────────────────────────────────────────╯ ╰────────────────────────────────────────────────╯
╭ ▦ RTX 5070 Max-Q / ──────────────────────── › ╮ ╭ ▦ Raptor Lake-S UHD Graphics ─────────────── › ╮
│ Asleep                                        │ │ Idle                                           │
│                                               │ │                                                │
│                                               │ │                                                │
│                                               │ │                                                │
╰───────────────────────────────────────────────╯ ╰────────────────────────────────────────────────╯
╭ ℃ Temperature ──────────────────────────────────────────────────────────────────────────────── › ╮
│ 43°C                                                                                             │
│                                                                                                  │
│                               ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇████▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇█▇▇▇ │
│ 26 sensors                                                                                       │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ ◍ Network ──────────────────────────────────────────────────────────────────────────────────── › ╮
│ ● Download 762 B/s  ● Upload 1023 B/s                                                            │
│                                                                                                  │
│                                                                                        ⡰⢣        │
│                               ⢀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀⣰⣁⣀⣣⣀⣀⣀⣄⣀⣀ │
│ enp7s0 · wlan0                                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ● Live                               Tab focus · Enter act · Esc back · L layout · ? help · q quit
```

*A throwaway `elamond`'s Overview at 100x32 (the interface names changed).*

## What it does

- Pairs with a computer the way the app does: by `elamond pair`'s code, the person at the computer
  letting it in, and it trusts only the certificate it pinned then.
- Draws every dashboard the service describes for it (each type of widget there is: values,
  rings, bars, graphs with their long history, timelines, tables, the journal and the events, media,
  buttons, switches, choices, sliders), in the tabs of its profile, at any terminal size.
- Runs the computer's actions as far as its role and the computer's `control` allow: it asks what
  an action leaves open, asks before one that confirms, has a command typed in where the service
  says so, and shows what a command printed.
- Keeps the last dashboards of each computer, to start at once and to show while the computer
  can't be reached; it connects again by itself.

## Install

**Nix.** Try it, or install it from the flake:

    nix run github:Dolfost/elamon-tui

```nix
inputs.elamon-tui.url = "github:Dolfost/elamon-tui/stable";   # the latest release; without /stable, main

# Home Manager (the same option on NixOS, with nixosModules.default):
imports = [ inputs.elamon-tui.homeManagerModules.default ];
programs.elamon-tui.enable = true;
```

The flake also has `packages.<system>.default`, `overlays.default` (`pkgs.elamon-tui`) and a dev
shell, for x86_64 and aarch64, Linux and macOS.

**Homebrew** (macOS and Linux), from this repository as a tap:

    brew tap Dolfost/elamon-tui https://github.com/Dolfost/elamon-tui
    brew install elamon-tui            # before the first release: brew install --HEAD elamon-tui

**A release's binary.** Each [release](https://github.com/Dolfost/elamon-tui/releases) has one for
Linux (x86_64 and aarch64, static) and for macOS (Apple silicon and Intel), with `SHA256SUMS`.

**From source**, with Rust 1.89 or newer:

    cargo install --git https://github.com/Dolfost/elamon-tui     # or, in a checkout: cargo build --release

It runs on Linux and macOS, in any terminal; a link of a table opens in the browser (`xdg-open` in a
graphical session, `open` on macOS).

## Pairing

On the computer, run `elamond pair` (with `--role` to give it another role than the settings'
default). It shows a code and the computer's `Certificate:` line, and waits.

**By address.** In the terminal:

    elamon-tui pair 192.0.2.10            # or a name, or host:port, or [v6]:port

It reaches the computer, and shows the certificate the computer presents:

      Computer:     Desk
      Certificate:  1F0E 8D2C 3B4A 5968 7766 5544 3322 1100

Compare it with the `Certificate:` line `elamond pair` printed. Only when they are the same, answer
`y`, then type the code. (`--fingerprint "1F0E 8D2C …"` and `--code 123456` give both without being
asked, for scripts; the whole `Certificate:` line may be pasted as it is.)

**By link.** The QR code `elamond pair` shows (when the computer listens on an address a phone can
reach) holds an `elamon://pair?…` link: read it with any QR reader and give it whole, in quotes:

    elamon-tui pair 'elamon://pair?v=1&id=…&fp=…&code=…&h=…'

The link carries the certificate and the code, so there is nothing to compare or type.

Then, at `elamond pair` on the computer, answer `y` to

    Phone "<this computer's name> terminal" from <address> asks to pair as admin. Allow? [y/N]

(`--name` gives it another name). `elamon-tui` waits up to 100 seconds for that answer, and says
when it is paired. Open it:

    elamon-tui                  # the computer opened last, or the only one
    elamon-tui desk             # by name or id
    elamon-tui list             # the paired computers
    elamon-tui forget desk      # unpairs it there (when it can be reached), and forgets it here

`elamond clients` shows it as an `android` client of an unknown version: it says it is
`tui/<version>` in the `Elamon-Client` header, a kind the service doesn't know yet and takes as
`android`. Pairing again with the same computer (a new code, another address) takes the place of
its entry there and keeps its profile, as the app does. If `elamond rotate-cert` ran, `forget` it
and pair again.

`--dump-ui` and `--snapshot <dashboard>` print what the computer sends, as JSON, for scripts.

## Keys

`?` shows them all. The ones of every page:

| key | |
|---|---|
| `1`–`9`, `[` `]` | that tab; the one before, the next |
| `Tab`, `Shift-Tab`, arrows, `hjkl` | the next widget, the one before, the nearest that way |
| `PgUp` `PgDn` `Space`, `g` `G` | scroll a screen; to the top, the bottom |
| `Enter` | act on it: run, open, choose |
| `Esc`, `Backspace` | back from a page opened over a tab |
| `L` | the layout: its columns and how dense it is |
| `Ctrl-R` | connect again now |
| `q`, `Ctrl-C` | quit |

And of the widget with the focus:

| key | |
|---|---|
| `Space` | fold a group or a table that folds |
| `↑↓` `PgUp` `PgDn` `g` `G` | a table's rows, a log's lines; past their end, the page |
| `/`, `Esc` | search a table or a log; clear it |
| `s` `S` | a table's next order; the one before |
| `Enter` `→` `←` | a table's row: open, close; a log: wrap (`x` too) |
| `a`, `1`–`9` | a table row's actions; one of them, from its list |
| `o` | a row's link; a log's older lines; what a button's command printed |
| `r` `R` | a graph's or a timeline's next range; the one before. The ranges are the computer's: `1 h` to `All`, or those its settings name (`36 h`, `90 days`; elamond 0.11.6) |
| `←` `→` (`Shift`: by tenths), `Esc` | a graph or a timeline: read a moment; stop |
| `f` `F` | a log's least level, up or down |
| `Enter` `↑↓` `Esc` | a choice: open its list, pick; move in it; close it |
| `Enter` `n` `p` `←` `→` `+` `-` `m` | media: play or pause, next, previous, seek, volume, mute |
| `←` `→` `+` `-` `Home` `End` | a slider: move it; sent once the keys stop, or with `Enter` |

The mouse: a click focuses and acts (a widget that moved under the pointer a moment before is only
focused), the wheel scrolls. A key held down runs an action once. Pasted text goes only into a
search being typed, never into a question.

## Layout

`L` opens the Layout menu, as the page's: `←` `→` change the row's choice, `↑` `↓` the row, `Esc`
closes it, and the dashboard behind is laid out anew as they change.

- **Columns**: Auto (4; 8 from 200 cells wide; 2 under 80, 1 under 40), or 1, 2, 4 or 8. A count
  needs each column 10 cells wide at least (8 from 80 cells); narrower, there are half as many. A
  card's width counts in quarters of 4 columns, so a full-width card is half a row on 8.
- **Density**: Normal; Compact, where a card is a title line over what it shows, without a box,
  and a reading (a value, a ring, a meter, a status) is one line: its label, its figure, its spark
  or its bar, the caption under it; buttons, switches, choices and sliders are rows, as in a
  group; graphs and bars are shorter, a list wide enough has its rows side by side; or Roomy, a
  row between rows of cards and taller graphics.

They are this client's own, not a computer's: kept in `$XDG_STATE_HOME/elamon-tui/layout.json`, only
what was picked. Reset forgets them. The page's width and space at the edges have no meaning in a
terminal, which the dashboard always fills.

## Its files

| | |
|---|---|
| `$XDG_CONFIG_HOME/elamon-tui/machines.json` | the paired computers and their tokens (mode 600) |
| `$XDG_CACHE_HOME/elamon-tui/<id>.ui.json` | each computer's last dashboards |
| `$XDG_STATE_HOME/elamon-tui/<id>.json` | what was chosen: the tab, folded groups, graphs' ranges |
| `$XDG_STATE_HOME/elamon-tui/layout.json` | the Layout menu's choices, for every computer |

(`~/.config`, `~/.cache` and `~/.local/state` without the variables.) `forget` removes all of one
computer's.

## What it doesn't do

The admin panel and the dashboard editor of the page (the `owner` role works as `admin` here),
finding computers on the network (mDNS), media covers, unlocking before an action (the app's
`unlock` has no meaning in a terminal), and a key of its own for a copied token (`rekey`).

## Developing

    nix develop -c cargo build      # and cargo test, cargo clippy --all-targets

`dev/throwaway.sh` starts a throwaway `elamond` on 127.0.0.1, on a free port, with settings, data
and a home of its own and a few harmless actions (read its header): it needs `elamond` built from
an Elamon checkout (`nix build .#elamond -o <here>/target/elamond`), and `--pair` pairs
`elamon-tui` with it (give it `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` of a folder of
its own). The TUI is then driven in `tmux` (`send-keys`, `capture-pane -p`).

`fixtures/` is a copy of `elamond/fixtures` of the Elamon commit in `fixtures/UPSTREAM`: every shape
of the protocol, which the tests decode and draw. `cargo run --example gallery` draws the charts and
formats alone (`-- rings` a gauge's ring at every size it is drawn at). `PLAN.md` is how it is laid out.

A release: set `version` in Cargo.toml, commit, then `git tag v<version> && git push --tags`. The
Release workflow builds the binaries, publishes them, moves the `stable` branch to the tag and points
the Homebrew formula at it.
`nix flake check` builds the package and runs the tests, clippy and the formatting check, as CI does.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
