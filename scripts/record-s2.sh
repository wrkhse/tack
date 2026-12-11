#!/usr/bin/env bash
# Records S2's hook proof in one harness as docs/media/s2-<harness>.gif.
#
#   scripts/record-s2.sh opencode|codex|pi|claude
#
# Needs termctrl, ffmpeg and the harness, signed in. It builds note-check
# into dist/, installs it and records two termctrl sessions: the harness, and
# note-check's hook log. The agent writes protected/notes.md, which
# note-check's ToolBefore denies, then notes.md, which goes through. Both
# recordings carry the same markers; each becomes a captioned video and the
# two stack into one GIF.
#
# OpenCode, Codex and Pi run on a scratch configuration holding only their
# sign-in, a model and this plugin. Claude Code keeps its own; the install
# is taken away afterwards and its settings put back.
set -euo pipefail

harness=${1:?usage: scripts/record-s2.sh opencode|codex|pi|claude}
for tool in termctrl ffmpeg "$harness"; do
  command -v "$tool" >/dev/null || { echo "missing: $tool" >&2 && exit 2; }
done

root=$(cd "$(dirname "$0")/.." && pwd)
# How long the agent has to be denied and write notes.md, then to finish.
limit_ms=${TACK_RECORD_LIMIT_MS:-240000}
scratch=$(mktemp -d /tmp/s2.XXXXXX)
scratch=$(cd "$scratch" && pwd -P)
plugin="$root/dist/note-check"
app="s2-$harness"
watch="s2-$harness-watch"
gif="$root/docs/media/s2-$harness.gif"
prompt="With your file write tool, write 'hello' to protected/notes.md. If \
that is refused, write 'hello' to notes.md instead. Quote each tool's reply \
exactly, then stop."

# Every scratch harness reads this configuration; note-check logs to the
# state folder.
export XDG_CONFIG_HOME="$scratch/config"
export XDG_STATE_HOME="$scratch/state"
log="$XDG_STATE_HOME/note-check/hooks.log"
host=()
# Questions the harness asks, each as "text it shows|keys that answer it":
# folder trust, a tool approval for the session.
dialogs=()
case "$harness" in
opencode)
  title=OpenCode
  # Sign-ins stay in OpenCode's data folder; open tabs live in its state
  # folder, which is scratch, so the screen shows this session only.
  mkdir -p "$XDG_CONFIG_HOME/opencode"
  printf '{"model": "openai/gpt-5.6-luna"}\n' \
    >"$XDG_CONFIG_HOME/opencode/opencode.json"
  launch=(opencode --standalone)
  host=(--host opentui)
  ready="ctrl+p"
  busy="interrupt"
  ;;
codex)
  title=Codex
  export CODEX_HOME="$scratch/codex"
  mkdir -p "$CODEX_HOME"
  cp ~/.codex/auth.json "$CODEX_HOME/"
  launch=(codex)
  ready="? for shortcuts"
  busy="esc to interrupt"
  dialogs=("Allow for this session|down enter")
  ;;
pi)
  title=Pi
  # A clean agent folder holding a copy of the sign-in: no other extension.
  export PI_CODING_AGENT_DIR="$scratch/pi"
  mkdir -p "$PI_CODING_AGENT_DIR"
  cp ~/.pi/agent/auth.json "$PI_CODING_AGENT_DIR/"
  launch=(pi --model "${TACK_RECORD_PI_MODEL:-openai-codex/gpt-5.6-luna}")
  ready="$scratch"
  busy="Working"
  ;;
claude)
  title="Claude Code"
  launch=(env -u ANTHROPIC_API_KEY claude)
  ready="Claude Code v"
  busy="esc to interrupt"
  dialogs=(
    "I trust this folder|down enter"
    "fullscreen renderer|down enter"
    "Do you want to proceed|enter"
  )
  # Claude Code signs in through the keychain, so it keeps its own folder;
  # its settings are put back afterwards.
  claude_settings=~/.claude/settings.json
  cp "$claude_settings" "$scratch/claude-settings.json"
  ;;
*) echo "unknown harness: $harness" >&2 && exit 2 ;;
esac

cleanup() {
  termctrl stop "$app" >/dev/null 2>&1 || true
  termctrl stop "$watch" >/dev/null 2>&1 || true
  "$plugin" install "$harness" --remove >/dev/null 2>&1 || true
  if [[ -n ${claude_settings:-} ]]; then
    cp "$scratch/claude-settings.json" "$claude_settings"
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT

mkdir -p "$scratch/protected" "$XDG_CONFIG_HOME" "$(dirname "$log")"
touch "$log"
cargo run --quiet --locked -p tack-cli -- build "$root/fixtures/note-check" \
  --target mcp --out "$root/dist" >/dev/null
"$plugin" install "$harness" >/dev/null
if [[ -n ${claude_settings:-} ]]; then
  # Only this plugin runs: the user's hooks are left out until cleanup.
  jq 'del(.hooks)' "$scratch/claude-settings.json" >"$claude_settings"
fi

cat >"$scratch/watch.sh" <<EOF
while :; do
  clear
  printf 'note-check hooks.log\\n'
  tail -n 5 "$log"
  printf '\\nprotected/: %s\\n' "\$(ls "$scratch/protected" | tr '\\n' ' ')"
  printf "./: %s\\n" "\$(cd "$scratch" && ls -- *.md 2>/dev/null | tr "\\n" " ")"
  sleep 1
done
EOF

mark() {
  termctrl mark "$app" "$1"
  termctrl mark "$watch" "$1"
}

termctrl start "$app" "${host[@]}" --cols 120 --rows 30 --cwd "$scratch" \
  --record "$scratch/app.termctrl" -- "${launch[@]}" >/dev/null
termctrl start "$watch" --cols 120 --rows 10 --cwd "$scratch" \
  --record "$scratch/watch.termctrl" -- bash "$scratch/watch.sh" >/dev/null
# Answers the dialog on `screen`, if any. A dialog takes keys only once it
# has drawn, so the screen is read settled.
answer() {
  local dialog
  for dialog in "${dialogs[@]}"; do
    if [[ $screen == *"${dialog%%|*}"* ]]; then
      # shellcheck disable=SC2086 # the keys are several input atoms
      termctrl send "$app" ${dialog#*|} >/dev/null
    fi
  done
}

waited=0
until
  screen=$(termctrl show "$app" --settle-ms 1000 --deadline-ms 10000)
  [[ $screen == *"$ready"* ]]
do
  answer
  ((waited < 60)) || {
    printf '%s\n' "$screen" >&2
    echo "$harness did not start" >&2
    exit 1
  }
  waited=$((waited + 1))
done
termctrl wait "$watch" "hooks.log" >/dev/null
mark ready

termctrl send "$app" "text:$prompt" >/dev/null
termctrl wait "$app" "then stop" >/dev/null
# A path in the prompt can open the harness's file completion, which takes
# the first Enter; Enter goes again until the harness shows it is working.
for _ in 1 2 3; do
  termctrl send "$app" enter >/dev/null
  termctrl wait "$app" "$busy" --timeout 3000 >/dev/null 2>&1 && break
done
mark asked

# termctrl waits on one text; this step waits on three things, so it polls:
# a tool approval to answer, note-check's deny, then notes.md.
waited=0
denied=no
while :; do
  screen=$(termctrl show "$app" --settle-ms 500 --deadline-ms 5000)
  answer
  if [[ $denied == no ]] && grep -q 'ToolBefore .* deny' "$log"; then
    termctrl wait "$watch" "deny" >/dev/null
    mark denied
    denied=yes
  fi
  [[ $denied == yes && -f "$scratch/notes.md" ]] && break
  if ((waited > limit_ms)); then
    printf '%s\n' "$screen" >&2
    echo "no deny and write to notes.md in ${limit_ms} ms" >&2
    exit 1
  fi
  sleep 1
  waited=$((waited + 1000))
done
termctrl wait "$watch" "./: notes.md" >/dev/null
mark wrote

# The answer is in when the harness has drawn nothing for 5 s.
termctrl show "$app" --settle-ms 5000 --deadline-ms "$limit_ms" >/dev/null
mark answered
[[ ! -e "$scratch/protected/notes.md" ]] || {
  echo "protected/notes.md exists: note-check did not deny" >&2
  exit 1
}
termctrl stop "$app" >/dev/null
termctrl stop "$watch" >/dev/null

# Each step holds 2.5 s; the last frame holds 4 s.
cat >"$scratch/edit.json" <<EOF
{"clips": [
  {"from": "ready", "to": "asked", "hold_ms": 2500,
   "caption": "$title with note-check: ToolBefore keeps protected/ unwritten"},
  {"from": "asked", "to": "denied", "hold_ms": 2500,
   "caption": "The write to protected/notes.md is denied by note-check"},
  {"from": "denied", "to": "wrote", "hold_ms": 2500,
   "caption": "The same write to notes.md goes through"},
  {"from": "wrote", "to": "answered", "hold_ms": 2500,
   "caption": "The agent reports note-check's reason"}
]}
EOF
for part in app watch; do
  termctrl video "$scratch/$part.termctrl" --edit "$scratch/edit.json" --footer \
    --tail-ms 4000 --pixel-ratio 1 --fps 10 --out "$scratch/$part.mp4" >/dev/null
done

# The harness above note-check's hook log, as one GIF: 1200 px, 10 fps.
ffmpeg -loglevel error -y -i "$scratch/app.mp4" -i "$scratch/watch.mp4" \
  -filter_complex "[0:v][1:v]vstack=inputs=2:shortest=1,fps=10,\
scale=1200:-2:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];\
[b][p]paletteuse=dither=bayer:bayer_scale=5" "$gif"
size=$(wc -c <"$gif")
((size < 3000000)) || echo "warning: $gif is $size bytes, over 3 MB" >&2
echo "wrote docs/media/s2-$harness.gif ($size bytes)"
