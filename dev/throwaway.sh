#!/usr/bin/env bash
# A throwaway elamond to try elamon-tui against: on 127.0.0.1, on a free port, with settings, data
# and a home of its own in a temporary folder (removed at the end), control on, and a few harmless
# actions that only `echo` (or fail on purpose). Modelled on elamon's elamond/web/test/browser.sh:
# nothing of this session reaches it (no D-Bus, a stand-in hyprctl that knows no monitors, a /sys
# and /dev of its own for the monitors); what it reads of this computer is /proc, as any reading.
#
#   dev/throwaway.sh           start it, say how to pair with it, wait; Ctrl-C stops it and cleans up
#   dev/throwaway.sh --pair    and pair elamon-tui with it at once (`elamond pair --yes`); give
#                              elamon-tui's XDG_CONFIG_HOME, XDG_CACHE_HOME, XDG_STATE_HOME in the
#                              environment, or it pairs into your own
#
#   ELAMOND=path               another elamond than target/elamond/bin/elamond (nix build .#elamond)
#   ELAMON_SRC=path            the elamon checkout its starter settings come from (~/Projects/elamon)
#   ELAMON_TUI=path            the elamon-tui --pair runs (target/debug/elamon-tui)
#   THROWAWAY_DIR=path         a folder to use (and keep) instead of a temporary one
#   RANGES='"1h", "36h", "all"'  the settings' own long ranges ([history] ranges; elamond 0.11.6)
#
# In its folder: `./elamond <command>` runs elamond on its settings and data (pair --yes, control
# off, clients, revoke); `./stop` and `./start` stop and start the service again on the same port,
# to see a client reconnect. The service is only ever stopped by its own PID.
set -euo pipefail
cd "$(dirname "$0")/.."

ELAMOND=${ELAMOND:-target/elamond/bin/elamond}
ELAMON_SRC=${ELAMON_SRC:-$HOME/Projects/elamon}
ELAMON_TUI=${ELAMON_TUI:-target/debug/elamon-tui}
[[ -x "$ELAMOND" ]] || { echo "throwaway.sh: no elamond at $ELAMOND (cd $ELAMON_SRC && nix build .#elamond -o $PWD/target/elamond)" >&2; exit 2; }
ELAMOND=$(realpath "$ELAMOND")
starter=$ELAMON_SRC/elamond/src/starter.toml
[[ -r "$starter" ]] || { echo "throwaway.sh: no starter settings at $starter (set ELAMON_SRC)" >&2; exit 2; }
pair=false
[[ "${1:-}" == "--pair" ]] && pair=true

# A port nothing listens on: never the real service's (47823), nor Sunshine's (47984–48010).
port=
for _ in $(seq 50); do
	p=$((40000 + RANDOM % 7000))
	if [[ -z "$(ss -Htln "sport = :$p")" ]]; then
		port=$p
		break
	fi
done
[[ -n "$port" ]] || { echo "throwaway.sh: found no free port" >&2; exit 2; }

if [[ -n "${THROWAWAY_DIR:-}" ]]; then
	work=$(realpath -m "$THROWAWAY_DIR")
	keep=true
	mkdir -p "$work"
else
	work=$(mktemp -d)
	keep=false
fi

# Whether $1 is still the service this run started, and not another process given its PID since.
ours() { [[ -r /proc/$1/cmdline ]] && tr '\0' ' ' < "/proc/$1/cmdline" | grep -qF "$ELAMOND serve"; }
cleanup() {
	# The service writes its history as it stops: waited for, or it writes $work/data again once gone.
	if [[ -f "$work/pid" ]]; then
		local pid
		pid=$(cat "$work/pid")
		if ours "$pid"; then
			kill "$pid" 2>/dev/null || true
			while ours "$pid"; do sleep 0.1; done
		fi
	fi
	[[ -n "${pairing:-}" ]] && kill "$pairing" 2>/dev/null || true
	$keep || rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

mkdir -p "$work/bin" "$work/cfg/elamond.d" "$work/data" "$work/home" "$work/sys" "$work/dev"
# A Hyprland without monitors, first on the service's PATH.
printf '#!/bin/sh\necho "[]"\n' > "$work/bin/hyprctl"
chmod 755 "$work/bin/hyprctl"

# The starter with this run's own keys, and the standard dashboards and rules beside it.
main=$work/cfg/elamond.toml
sed -e 's/^control = false$/control = true/' \
	-e 's/^listen = \["::"\]$/listen = ["127.0.0.1"]/' \
	-e "s/^port = 47823\$/port = $port/" \
	-e 's/^mdns = true$/mdns = false/' \
	-e 's/^# name = "Desk"$/name = "Throwaway"/' \
	"$starter" > "$main"
for line in 'control = true' 'listen = ["127.0.0.1"]' "port = $port" 'mdns = false' 'name = "Throwaway"'; do
	grep -qxF "$line" "$main" || { echo "throwaway.sh: the starter has no line to make into: $line" >&2; exit 2; }
done
cat >> "$main" <<'TOML'

# The throwaway's own actions: harmless, each only echoes (or fails on purpose).
[actions.greet]
name = "Greet"
command = ["echo", "hello from the throwaway"]
confirm = true

[actions.quiet]
name = "Quiet"
command = ["echo", "quietly"]
confirm = false

[actions.mode]
name = "Mode"
command = ["echo", "mode", "{mode}"]
params.mode = { choices = ["server", "desktop"], labels = { server = "Server", desktop = "Desktop" } }

[actions.level]
name = "Level"
command = ["echo", "level", "{level}"]
params.level = { range = [0, 100], step = 5, unit = "%" }
confirm = false

[actions.fail]
name = "Fail"
command = ["false"]
confirm = false

# A link without a unit: a row of the Links table, and nothing to act on.
[links.web]
name = "Web"
url = "http://{host}:8080"
TOML
# Ranges of the settings' own for every graph and timeline (elamond 0.11.6 and later).
if [[ -n "${RANGES:-}" ]]; then
	printf '\n[history]\nranges = [%s]\n' "$RANGES" >> "$main"
fi
for f in dashboards events; do
	cp "$ELAMON_SRC/elamond/src/$f.toml" "$work/cfg/elamond.d/$f.toml"
	chmod 600 "$work/cfg/elamond.d/$f.toml"
done

# elamond with this run's settings and data, and nothing of this session's: no buses, no Hyprland.
run=$work/elamond
{
	echo '#!/bin/sh'
	printf 'exec env -i PATH=%q HOME=%q ELAMON_CONFIG_DIR=%q ELAMON_DATA_DIR=%q ELAMON_SYSFS=%q ELAMON_DEV=%q ' \
		"$work/bin:$PATH" "$work/home" "$work/cfg" "$work/data" "$work/sys" "$work/dev"
	printf 'DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent '
	printf '%q "$@"\n' "$ELAMOND"
} > "$run"
chmod 755 "$run"
"$run" check > "$work/check.log" 2>&1 || { cat "$work/check.log" >&2; echo "throwaway.sh: the settings don't check" >&2; exit 1; }

# Starting and stopping it, by its own PID, from the folder.
cat > "$work/start" <<SH
#!/usr/bin/env bash
# Starts the throwaway service (again), on port $port.
cd "\$(dirname "\$0")"
if [[ -f pid ]] && [[ -r /proc/\$(cat pid)/cmdline ]] && tr '\\0' ' ' < /proc/\$(cat pid)/cmdline | grep -qF "$ELAMOND serve"; then
	echo "already running (\$(cat pid))"
	exit 0
fi
./elamond serve >> elamond.log 2>&1 &
echo \$! > pid
for _ in \$(seq 100); do
	[[ -z "\$(ss -Htln "sport = :$port")" ]] || { echo "elamond listens on 127.0.0.1:$port (pid \$(cat pid))"; exit 0; }
	sleep 0.2
done
echo "elamond isn't listening on $port; its log:" >&2
tail -n 20 elamond.log >&2
exit 1
SH
cat > "$work/stop" <<SH
#!/usr/bin/env bash
# Stops the throwaway service (by its own PID); ./start starts it again.
cd "\$(dirname "\$0")"
[[ -f pid ]] || exit 0
pid=\$(cat pid)
if [[ -r /proc/\$pid/cmdline ]] && tr '\\0' ' ' < /proc/\$pid/cmdline | grep -qF "$ELAMOND serve"; then
	kill "\$pid"
	while [[ -r /proc/\$pid/cmdline ]]; do sleep 0.1; done
	echo "stopped"
fi
SH
chmod 755 "$work/start" "$work/stop"
"$work/start"

echo
echo "throwaway elamond: https://127.0.0.1:$port   folder: $work"
echo "  run elamond there:  $work/elamond <command>   (pair --yes, control off, clients, revoke ID)"
echo "  restart it:         $work/stop; $work/start"

if $pair; then
	[[ -x "$ELAMON_TUI" ]] || { echo "throwaway.sh: no elamon-tui at $ELAMON_TUI (cargo build)" >&2; exit 2; }
	"$run" pair --yes > "$work/pair.log" 2>&1 &
	pairing=$!
	code=
	for _ in $(seq 100); do
		code=$(grep -oE '^ +[0-9]{3} [0-9]{3}$' "$work/pair.log" | tr -d ' ' || true)
		[[ -n "$code" ]] && break
		sleep 0.1
	done
	[[ -n "$code" ]] || { cat "$work/pair.log" >&2; echo "throwaway.sh: elamond pair showed no code" >&2; exit 1; }
	printed=$(sed -nE 's/^ +Certificate: +([0-9A-F ]+)$/\1/p' "$work/pair.log" | head -n 1)
	"$ELAMON_TUI" pair "127.0.0.1:$port" --code "$code" --fingerprint "$printed" --name "throwaway test"
	wait "$pairing" || true
	pairing=
fi

echo "  pair elamon-tui:    $work/elamond pair --yes   (shows a code and the Certificate line), then"
echo "                      elamon-tui pair 127.0.0.1:$port"
echo "Ctrl-C stops it$($keep || echo ' and removes the folder')."
while true; do sleep 3600; done
