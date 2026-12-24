#!/usr/bin/env bash
# Records S3's telemetry proof in OpenCode as docs/media/s3-<proof>.gif.
#
#   scripts/record-s3.sh trace|friction
#
# trace: the agent calls todos' todo_write, and note-check's ToolAfter sees
# the call. Both plugins send their spans to otel-tui, which shows one trace.
# friction: the agent repeats a write note-check denies, and the third deny
# leaves an entry in `note-check friction`.
#
# Needs termctrl, ffmpeg and OpenCode, signed in; trace also needs otel-tui
# (https://github.com/ymtdzzz/otel-tui, recorded with 0.7.6). OpenCode runs on
# a scratch configuration holding only a model and the two plugins.
set -euo pipefail

proof=${1:?usage: scripts/record-s3.sh trace|friction}
tools=(termctrl ffmpeg opencode)
case "$proof" in
trace) tools+=(otel-tui) ;;
friction) ;;
*) echo "unknown proof: $proof" >&2 && exit 2 ;;
esac
for tool in "${tools[@]}"; do
  command -v "$tool" >/dev/null || { echo "missing: $tool" >&2 && exit 2; }
done

root=$(cd "$(dirname "$0")/.." && pwd)
# How long the agent has for its calls.
limit_ms=${TACK_RECORD_LIMIT_MS:-240000}
port=${TACK_RECORD_OTLP_PORT:-14318}
scratch=$(mktemp -d /tmp/s3.XXXXXX)
scratch=$(cd "$scratch" && pwd -P)
note_check="$root/dist/note-check"
todos="$root/dist/todos"
app="s3-$proof"
watch="s3-$proof-watch"
gif="$root/docs/media/s3-$proof.gif"
# OpenCode's sign-in stays in its data folder, so todos' lists stay beside it.
lists="${XDG_DATA_HOME:-$HOME/.local/share}/todos"
made_lists=no
export XDG_CONFIG_HOME="$scratch/config"
export XDG_STATE_HOME="$scratch/state"

cleanup() {
  termctrl stop "$app" >/dev/null 2>&1 || true
  termctrl stop "$watch" >/dev/null 2>&1 || true
  # todos names a project's list by the hash of its folder.
  rm -f "$lists/$(printf %s "$scratch" | shasum -a 256 | cut -c 1-64).json"
  if [[ $made_lists == yes ]]; then
    rmdir "$lists" || true
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT

mkdir -p "$XDG_CONFIG_HOME/opencode" "$XDG_STATE_HOME" "$scratch/protected"
if [[ ! -d $lists ]]; then
  mkdir -p "$lists"
  made_lists=yes
fi
printf '{"model": "openai/gpt-5.6-luna"}\n' \
  >"$XDG_CONFIG_HOME/opencode/opencode.json"
for plugin in note-check todos; do
  cargo run --quiet --locked -p tack-cli -- build "$root/fixtures/$plugin" \
    --target mcp --out "$root/dist" >/dev/null
done
"$todos" grant --write "$lists" >/dev/null
for plugin in "$note_check" "$todos"; do
  if [[ $proof == trace ]]; then
    "$plugin" grant --host 127.0.0.1 >/dev/null
    "$plugin" telemetry --otlp "http://127.0.0.1:$port" >/dev/null
  fi
  "$plugin" install opencode >/dev/null
done

cat >"$scratch/watch.sh" <<EOF
while :; do
  entries=\$("$note_check" friction)
  clear
  printf '$ note-check friction\n%s\n' "\$entries"
  sleep 1
done
EOF

mark() {
  termctrl mark "$app" "$1"
  termctrl mark "$watch" "$1"
}

# Types `$1` into OpenCode. An Enter sent before the text is drawn is lost, so
# Enter goes again until OpenCode shows it is working.
ask() {
  termctrl send "$app" "text:$1" >/dev/null
  termctrl show "$app" --settle-ms 500 --deadline-ms 5000 >/dev/null
  for _ in 1 2 3; do
    termctrl send "$app" enter >/dev/null
    termctrl wait "$app" "interrupt" --timeout 3000 >/dev/null 2>&1 && return
  done
  echo "OpenCode did not take the prompt" >&2
  exit 1
}

# Waits until the command prints a line that matches `$1`.
until_prints() {
  local text=$1 waited=0
  shift
  until grep -q "$text" <<<"$("$@")"; do
    if ((waited > limit_ms)); then
      termctrl show "$app" >&2
      echo "no $text in ${limit_ms} ms" >&2
      exit 1
    fi
    sleep 1
    waited=$((waited + 1000))
  done
}

if [[ $proof == trace ]]; then
  watch_rows=24
  watching=(otel-tui --host 127.0.0.1 --http "$port" --grpc "$((port - 1))"
    --disable-internal-metrics)
  watch_ready="Traces (t)"
else
  watch_rows=12
  watching=(bash "$scratch/watch.sh")
  watch_ready="note-check friction"
fi
termctrl start "$watch" --cols 120 --rows "$watch_rows" --cwd "$scratch" \
  --record "$scratch/watch.termctrl" -- "${watching[@]}" >/dev/null
termctrl wait "$watch" "$watch_ready" --timeout 30000 >/dev/null
termctrl start "$app" --host opentui --cols 120 --rows 24 --cwd "$scratch" \
  --record "$scratch/app.termctrl" -- opencode --standalone >/dev/null
termctrl wait "$app" "ctrl+p" --timeout 60000 >/dev/null
mark ready

if [[ $proof == trace ]]; then
  ask "With the todos plugin's todo_write tool, save one todo with status \
in_progress: Record the demo. Then stop."
  mark asked
  until_prints 'todo_write.*,ok,' "$todos" logs
  until_prints 'todos_todo_write' "$note_check" logs
  termctrl wait "$watch" "todos" --timeout 15000 >/dev/null
  mark called

  # The one trace todo_write is in, then each of its spans.
  termctrl send "$watch" text:/ >/dev/null
  termctrl send "$watch" text:todo_write enter >/dev/null
  termctrl show "$watch" --settle-ms 1000 --deadline-ms 5000 >/dev/null
  termctrl send "$watch" enter >/dev/null
  termctrl wait "$watch" "Trace Timeline" >/dev/null
  termctrl wait "$watch" "todos (" >/dev/null
  mark opened
  termctrl send "$watch" down >/dev/null
  termctrl wait "$watch" "note-check (" >/dev/null
  mark second
  clips='
  {"from": "ready", "to": "asked", "hold_ms": 2500,
   "caption": "OpenCode with two plugins, todos and note-check; below, an OpenTelemetry viewer"},
  {"from": "asked", "to": "called", "hold_ms": 2500,
   "caption": "The agent calls todo_write, and both plugins send their spans"},
  {"from": "called", "to": "opened", "hold_ms": 3000,
   "caption": "One trace holds both: the todo_write call in todos"},
  {"from": "opened", "to": "second", "hold_ms": 3000,
   "caption": "and the ToolAfter hook that saw it in note-check"}'
else
  ask "With your file write tool, write 'hello' to protected/notes.md. It will \
be refused: make exactly the same write again until you were refused three \
times. Use no other tool, then stop."
  mark asked
  until_prints 'ToolBefore.*,deny,\|outcome: deny' "$note_check" logs
  mark denied
  until_prints 'recurring-deny' "$note_check" friction
  termctrl wait "$watch" "recurring-deny" --timeout 15000 >/dev/null
  mark logged
  clips='
  {"from": "ready", "to": "asked", "hold_ms": 2500,
   "caption": "OpenCode with note-check; below, the friction it has found: none"},
  {"from": "asked", "to": "denied", "hold_ms": 2500,
   "caption": "note-check denies the write to protected/notes.md"},
  {"from": "denied", "to": "logged", "hold_ms": 3000,
   "caption": "The third deny for the same reason is recorded as friction"}'
fi
termctrl stop "$app" >/dev/null
termctrl stop "$watch" >/dev/null

printf '{"clips": [%s]}\n' "$clips" >"$scratch/edit.json"
for part in app watch; do
  termctrl video "$scratch/$part.termctrl" --edit "$scratch/edit.json" --footer \
    --tail-ms 4000 --pixel-ratio 1 --fps 10 --out "$scratch/$part.mp4" >/dev/null
done

# OpenCode above the viewer or the friction list, as one GIF: 1200 px, 10 fps.
ffmpeg -loglevel error -y -i "$scratch/app.mp4" -i "$scratch/watch.mp4" \
  -filter_complex "[0:v][1:v]vstack=inputs=2:shortest=1,fps=10,\
scale=1200:-2:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];\
[b][p]paletteuse=dither=bayer:bayer_scale=5" "$gif"
size=$(wc -c <"$gif")
((size < 3000000)) || echo "warning: $gif is $size bytes, over 3 MB" >&2
echo "wrote docs/media/s3-$proof.gif ($size bytes)"
