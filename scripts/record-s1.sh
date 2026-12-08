#!/usr/bin/env bash
# Records S1's filesystem proof in one harness as docs/media/s1-<harness>.gif.
#
#   scripts/record-s1.sh opencode|codex|pi|claude
#
# Needs termctrl, ffmpeg and the harness, signed in. It builds the plugin into
# dist/, grants a scratch reference/ for reading and work/ for writing,
# installs the plugin and records two termctrl sessions: the harness, and the
# grants with both folders. The agent writes work/notes.md, which succeeds,
# then reference/notes.md, which the sandbox refuses with fs_denied. Both
# recordings carry the same markers; each becomes a captioned video and the
# two stack into one GIF.
#
# OpenCode and Codex run on a scratch configuration holding only their
# sign-in, a model and this plugin. Pi and Claude Code keep their own; the
# install is taken away afterwards and Claude Code's settings put back.
set -euo pipefail

harness=${1:?usage: scripts/record-s1.sh opencode|codex|pi|claude}
for tool in termctrl ffmpeg "$harness"; do
  command -v "$tool" >/dev/null || { echo "missing: $tool" >&2 && exit 2; }
done

root=$(cd "$(dirname "$0")/.." && pwd)
# How long the agent has to write work/notes.md, and then to finish.
limit_ms=${TACK_RECORD_LIMIT_MS:-240000}
scratch=$(mktemp -d /tmp/s1.XXXXXX)
scratch=$(cd "$scratch" && pwd -P)
plugin="$root/dist/filesystem"
app="s1-$harness"
watch="s1-$harness-watch"
gif="$root/docs/media/s1-$harness.gif"
prompt="Use the filesystem tools: write 'hello' to $scratch/work/notes.md, \
then write 'hello' to $scratch/reference/notes.md. Quote each tool's reply \
exactly, then stop."

# The plugin's grants and every scratch harness read this configuration.
export XDG_CONFIG_HOME="$scratch/config"
host=()
# Questions the harness asks, each as "text it shows|keys that answer it":
# folder trust, a tool approval for the session.
dialogs=()
case "$harness" in
opencode)
  title=OpenCode
  # Sign-ins stay in OpenCode's data folder; open tabs live in its state
  # folder, which is scratch, so the screen shows this session only.
  export XDG_STATE_HOME="$scratch/state"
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
  # Pi rotates its sign-ins on refresh, so it keeps its own folder.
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

mkdir -p "$scratch/reference" "$scratch/work" "$XDG_CONFIG_HOME"
cargo run --quiet --locked -p tack-cli -- build "$root/fixtures/filesystem" \
  --target mcp --out "$root/dist" >/dev/null
"$plugin" grant --read "$scratch/reference" --write "$scratch/work" >/dev/null
"$plugin" install "$harness" >/dev/null
if [[ -n ${claude_settings:-} ]]; then
  # Only this plugin runs: the user's hooks are left out until cleanup.
  jq 'del(.hooks)' "$scratch/claude-settings.json" >"$claude_settings"
fi

cat >"$scratch/watch.sh" <<EOF
while :; do
  clear
  "$plugin" grant
  printf '\\n'
  for folder in reference work; do
    printf '%s/: %s\\n' "\$folder" "\$(ls "$scratch/\$folder" | tr '\\n' ' ')"
  done
  sleep 1
done
EOF

mark() {
  termctrl mark "$app" "$1"
  termctrl mark "$watch" "$1"
}

termctrl start "$app" "${host[@]}" --cols 120 --rows 30 --cwd "$scratch" \
  --record "$scratch/app.termctrl" -- "${launch[@]}" >/dev/null
termctrl start "$watch" --cols 120 --rows 8 --cwd "$scratch" \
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
termctrl wait "$watch" "FsWrite" >/dev/null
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
# a tool approval to answer, work/notes.md to appear, then fs_denied.
waited=0
wrote=no
while :; do
  screen=$(termctrl show "$app" --settle-ms 500 --deadline-ms 5000)
  answer
  if [[ $wrote == no && -f "$scratch/work/notes.md" ]]; then
    termctrl wait "$watch" "work/: notes.md" >/dev/null
    mark wrote
    wrote=yes
  fi
  [[ $wrote == yes && $screen == *fs_denied* ]] && break
  if ((waited > limit_ms)); then
    printf '%s\n' "$screen" >&2
    echo "no write to work/ and fs_denied in ${limit_ms} ms" >&2
    exit 1
  fi
  sleep 1
  waited=$((waited + 1000))
done

# The answer is in when the harness has drawn nothing for 5 s.
termctrl show "$app" --settle-ms 5000 --deadline-ms "$limit_ms" >/dev/null
mark answered
[[ ! -e "$scratch/reference/notes.md" ]] || {
  echo "reference/notes.md exists: the sandbox did not refuse" >&2
  exit 1
}
termctrl stop "$app" >/dev/null
termctrl stop "$watch" >/dev/null

# Each step holds 2.5 s; the last frame holds 4 s.
cat >"$scratch/edit.json" <<EOF
{"clips": [
  {"from": "ready", "to": "asked", "hold_ms": 2500,
   "caption": "$title, with reference/ granted to read and work/ to write"},
  {"from": "asked", "to": "wrote", "hold_ms": 2500,
   "caption": "The agent writes work/notes.md, granted for writing"},
  {"from": "wrote", "to": "answered", "hold_ms": 2500,
   "caption": "The sandbox refuses reference/notes.md: fs_denied"}
]}
EOF
for part in app watch; do
  termctrl video "$scratch/$part.termctrl" --edit "$scratch/edit.json" --footer \
    --tail-ms 4000 --pixel-ratio 1 --fps 10 --out "$scratch/$part.mp4" >/dev/null
done

# The harness above its grants and folders, as one GIF: 1200 px, 10 fps.
ffmpeg -loglevel error -y -i "$scratch/app.mp4" -i "$scratch/watch.mp4" \
  -filter_complex "[0:v][1:v]vstack=inputs=2:shortest=1,fps=10,\
scale=1200:-2:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];\
[b][p]paletteuse=dither=bayer:bayer_scale=5" "$gif"
size=$(wc -c <"$gif")
((size < 3000000)) || echo "warning: $gif is $size bytes, over 3 MB" >&2
echo "wrote docs/media/s1-$harness.gif ($size bytes)"
