#!/usr/bin/env bash
# Windowed smoke test for the native Vulkan renderer (`crates/hivefield-app`).
#
# Launches `hivefield` on a private Xvfb display, types a command, and checks
# that frames actually render (screenshots differ) and the process stays up.
# Uses whatever Vulkan device the machine has; set HF_CPU_ICD to a CPU-only
# Vulkan ICD json (SwiftShader / lavapipe) to exercise the explicit
# `--software-vulkan` path instead. With HF_CPU_ICD set, the test also checks
# that starting WITHOUT the flag is refused.
#
# Requires: xvfb-run, xdotool, ffmpeg. Exits 0 (skipped) if they are missing.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

if ! command -v xvfb-run >/dev/null || ! command -v xdotool >/dev/null || ! command -v ffmpeg >/dev/null; then
    echo "native-smoke: skipping (needs xvfb-run, xdotool and ffmpeg)"
    exit 0
fi

cargo build -p hivefield-app --offline 2>/dev/null || cargo build -p hivefield-app
bin="$root/target/debug/hivefield"
out="${HF_SMOKE_OUT:-$(mktemp -d)}"
mkdir -p "$out"
# Start from a clean config so persisted settings from an earlier run in the
# same output directory don't change the expectations below.
rm -rf "$out/config" "$out/data" "$out/cache" "$out/project" "$out/other"
mkdir -p "$out/project" "$out/other"
printf 'first smoke task\nx 2026-01-01 already done task\n' > "$out/project/todo.txt"
mkdir -p "$out/config/dev.hivefield.terminal"
printf '[{"name":"hello snippet","text":"echo from-snippet"}]\n' > "$out/config/dev.hivefield.terminal/snippets.json"
printf '[{"id":"smoke","label":"Smoke Agent","command":"sh","args":["-c","echo agent-launched"]}]\n' > "$out/config/dev.hivefield.terminal/native-agents.json"
mkdir -p "$out/config/dev.hivefield.terminal/plugins/smoke"
printf '{"id":"smoke-plugin","name":"Smoke Plugin","version":"1.0.0","commands":[{"id":"hello","title":"Hello","command":"echo plugin-ok"}]}\n' > "$out/config/dev.hivefield.terminal/plugins/smoke/plugin.json"

args=()
unset WAYLAND_DISPLAY || true
if [[ -n "${HF_CPU_ICD:-}" ]]; then
    export VK_ICD_FILENAMES="$HF_CPU_ICD"
    export VK_DRIVER_FILES="$HF_CPU_ICD"
    args+=(--software-vulkan)
fi

# 1. CPU-only device without the flag must be refused, naming the flag.
if [[ -n "${HF_CPU_ICD:-}" ]]; then
    if "$bin" --doctor >"$out/refused.log" 2>&1; then
        echo "native-smoke: FAIL — CPU Vulkan device accepted without --software-vulkan" >&2
        exit 1
    fi
    grep -q -- "--software-vulkan" "$out/refused.log" || {
        echo "native-smoke: FAIL — refusal message does not name --software-vulkan" >&2
        cat "$out/refused.log" >&2
        exit 1
    }
fi

# 2. --doctor succeeds and reports the Vulkan backend.
"$bin" --doctor "${args[@]}" >"$out/doctor.log" 2>&1
grep -q "backend: vulkan" "$out/doctor.log"
grep -q "renderer: custom 2D renderer, Vulkan-only backend" "$out/doctor.log"

# 3. Run windowed on a private display.
set +e
xvfb-run -a -s "-screen 0 1100x700x24" bash -c '
    set -u
    bin="$1"; out="$2"; shift 2
    # Keep persisted settings/workspace inside the test output directory so
    # the run is hermetic and never touches the real user config.
    export XDG_CONFIG_HOME="$out/config"
    export XDG_DATA_HOME="$out/data"
    export XDG_CACHE_HOME="$out/cache"
    "$bin" "$@" >"$out/app.log" 2>&1 &
    pid=$!
    sleep 3
    if ! kill -0 "$pid" 2>/dev/null; then
        echo "native-smoke: app exited early" >&2
        cat "$out/app.log" >&2
        exit 1
    fi
    win=$(xdotool search --onlyvisible --name "hiveField" | head -1)
    if [ -z "$win" ]; then
        echo "native-smoke: no visible window found" >&2
        kill "$pid" 2>/dev/null
        exit 1
    fi
    snap() { ffmpeg -loglevel error -f x11grab -video_size 1100x700 -i "$DISPLAY" -frames:v 1 -y "$out/$1"; }
    snap splash.png
    xdotool windowfocus "$win"
    # Dismiss the welcome screen via its Continue button (centred column on
    # the default 1100x700 window): no saved layout yet, so this starts a
    # fresh session in the launch directory.
    xdotool mousemove 550 166 click 1
    sleep 0.8
    snap before.png
    xdotool type --delay 30 "echo smoke-\$\$; seq 1 120"
    xdotool key Return
    sleep 1.0
    snap after.png
    # Split, palette, search, theme: exercise the main chrome paths.
    xdotool key ctrl+shift+d; sleep 0.6
    xdotool type --delay 30 "echo split-ok"; xdotool key Return; sleep 0.5
    snap split.png
    xdotool key ctrl+shift+t; sleep 0.7
    xdotool type --delay 30 "echo tab2-ok"; xdotool key Return; sleep 0.4
    xdotool key ctrl+shift+p; sleep 0.4
    xdotool type --delay 30 "theme"; sleep 0.3
    snap palette.png
    xdotool key Escape; sleep 0.3
    xdotool key ctrl+shift+k; sleep 0.4
    snap theme.png
    xdotool key ctrl+shift+f; sleep 0.3; xdotool type --delay 40 "120"; sleep 0.4
    snap search.png
    xdotool key Escape; sleep 0.2
    xdotool key ctrl+shift+g; sleep 0.8
    snap git.png
    xdotool key Escape; sleep 0.2
    xdotool mousemove 300 300 click 3; sleep 0.5
    snap menu.png
    xdotool key Escape; sleep 0.2
    xdotool key ctrl+shift+comma; sleep 0.5
    # Click the third theme row (Nord), the font-family next button, then the
    # ligature and desktop-notification checkboxes.
    # Coordinates assume 10 themes on an 1100x700 window at scale 1:
    # panel height = 60 + 10*24 + 16 + 10*30 + 30 = 646, top = 27,
    # theme rows start at top+60 with a 24px step (row 3 centre = 146),
    # font-family row = top + 60 + 240 + 16 + 30 = 373 (button centre 385),
    # option checkboxes sit below the font rows: ligatures centre = 565,
    # notifications centre = 595; plus-x = panel.x(320) + 460 - 46 + 15 = 749.
    click() { xdotool mousemove "$1" "$2"; sleep 0.15; xdotool click 1; sleep 0.35; }
    click 550 146
    click 749 385
    click 749 565
    click 749 595
    snap settings.png
    xdotool key Escape; sleep 0.2
    xdotool key ctrl+shift+x; sleep 0.6
    snap files.png
    xdotool key Escape; sleep 0.2
    xdotool key ctrl+shift+b; sleep 0.3
    xdotool type --delay 30 "echo broadcast-ok"; xdotool key Return; sleep 0.4
    snap broadcast.png
    xdotool key ctrl+shift+b; sleep 0.2
    xdotool key ctrl+shift+u; sleep 0.6
    snap todo.png
    xdotool key space; sleep 0.5
    snap todo_toggled.png
    xdotool key Escape; sleep 0.2
    xdotool key ctrl+shift+s; sleep 0.4
    snap special.png
    xdotool key ctrl+shift+s; sleep 0.2
    xdotool key ctrl+shift+p; sleep 0.4
    xdotool type --delay 25 "diagnostics"; sleep 0.4
    xdotool key Return; sleep 0.5
    snap diagnostics.png
    xdotool key ctrl+shift+p; sleep 0.4
    xdotool type --delay 25 "snippet hello"; sleep 0.4
    xdotool key Return; sleep 0.4
    xdotool key Return; sleep 0.5
    snap snippet.png
    xdotool key ctrl+shift+p; sleep 0.4
    xdotool type --delay 25 "plugin hello"; sleep 0.4
    xdotool key Return; sleep 0.6
    snap plugin.png
    xdotool key ctrl+shift+p; sleep 0.4
    xdotool type --delay 25 "agent smoke"; sleep 0.4
    xdotool key Return; sleep 0.8
    snap agent.png
    # Workspace slots: Ctrl+2 opens a fresh slot, Ctrl+1 returns; rename the
    # active tab with Ctrl+Shift+R.
    xdotool key ctrl+2; sleep 0.8
    xdotool type --delay 30 "echo ws2-ok"; xdotool key Return; sleep 0.5
    snap ws2.png
    xdotool key ctrl+1; sleep 0.6
    snap ws1.png
    xdotool key ctrl+shift+r; sleep 0.4
    xdotool type --delay 30 -- "-renamed"; sleep 0.3; xdotool key Return; sleep 0.4
    snap rename.png
    xdotool key ctrl+shift+l; sleep 0.5
    snap sidebar.png
    # Click the first session row (split tab) to focus it.
    xdotool mousemove 60 117 click 1; sleep 0.5
    snap sidebar_focus.png
    xdotool key ctrl+shift+l; sleep 0.3
    # Open Directory picker: Ctrl+Shift+O shows the modal, Ctrl+U clears the
    # path, typing a folder + Enter browses to it, Enter opens it as the
    # project directory.
    xdotool key ctrl+shift+o; sleep 0.5
    snap dirpicker.png
    xdotool key ctrl+u; sleep 0.15
    xdotool type --delay 20 "$out/other"; sleep 0.25
    xdotool key Return; sleep 0.5
    snap dirpicker_browsed.png
    xdotool key Return; sleep 0.8
    xdotool type --delay 30 "echo opened-other-\$PWD"; xdotool key Return; sleep 0.5
    snap opened_dir.png
    kill -0 "$pid" 2>/dev/null || { echo "native-smoke: app died during interaction" >&2; cat "$out/app.log" >&2; exit 1; }
    kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null

    # Second launch in the same directory restores the saved workspace
    # (two tabs, one of them split) and the persisted theme.
    "$bin" "$@" >"$out/app2.log" 2>&1 &
    pid2=$!
    sleep 3
    kill -0 "$pid2" 2>/dev/null || { echo "native-smoke: second launch died" >&2; cat "$out/app2.log" >&2; exit 1; }
    snap relaunch_splash.png
    win2=$(xdotool search --onlyvisible --name "hiveField" | head -1)
    xdotool windowfocus "$win2"
    # Continue from the welcome screen restores the saved workspace.
    xdotool key Return
    sleep 1.0
    snap restored.png
    kill "$pid2" 2>/dev/null
    wait "$pid2" 2>/dev/null
    exit 0
' _ "$bin" "$out" "${args[@]}" --cwd "$out/project"
status=$?
set -e
if [[ $status -ne 0 ]]; then
    echo "native-smoke: FAIL (status $status)" >&2
    exit 1
fi

# 4. Frames changed after typing, and interactive UI states differ from each other.
if cmp -s "$out/before.png" "$out/after.png"; then
    echo "native-smoke: FAIL — screen did not change after typing" >&2
    exit 1
fi
if cmp -s "$out/after.png" "$out/split.png"; then
    echo "native-smoke: FAIL — splitting did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/before.png" "$out/theme.png"; then
    echo "native-smoke: FAIL — theme change did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/theme.png" "$out/git.png"; then
    echo "native-smoke: FAIL — git changes panel did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/git.png" "$out/menu.png"; then
    echo "native-smoke: FAIL — context menu did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/menu.png" "$out/settings.png"; then
    echo "native-smoke: FAIL — settings overlay did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/settings.png" "$out/files.png"; then
    echo "native-smoke: FAIL — file explorer did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/files.png" "$out/broadcast.png"; then
    echo "native-smoke: FAIL — broadcast input mode did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/broadcast.png" "$out/todo.png"; then
    echo "native-smoke: FAIL — todo panel did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/todo.png" "$out/todo_toggled.png"; then
    echo "native-smoke: FAIL — toggling a todo item did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/todo_toggled.png" "$out/special.png"; then
    echo "native-smoke: FAIL — special-keys bar did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/special.png" "$out/diagnostics.png"; then
    echo "native-smoke: FAIL — copy-diagnostics command did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/diagnostics.png" "$out/snippet.png"; then
    echo "native-smoke: FAIL — snippet insertion did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/snippet.png" "$out/plugin.png"; then
    echo "native-smoke: FAIL — plugin command did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/plugin.png" "$out/agent.png"; then
    echo "native-smoke: FAIL — launching an agent did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/agent.png" "$out/ws2.png"; then
    echo "native-smoke: FAIL — switching workspace did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/ws2.png" "$out/ws1.png"; then
    echo "native-smoke: FAIL — returning to workspace 1 did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/ws1.png" "$out/rename.png"; then
    echo "native-smoke: FAIL — renaming a tab did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/rename.png" "$out/sidebar.png"; then
    echo "native-smoke: FAIL — sidebar did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/sidebar.png" "$out/sidebar_focus.png"; then
    echo "native-smoke: FAIL — clicking a sidebar session did not change the screen" >&2
    exit 1
fi
if cmp -s "$out/sidebar_focus.png" "$out/dirpicker.png"; then
    echo "native-smoke: FAIL — Open Directory picker did not open" >&2
    exit 1
fi
if cmp -s "$out/dirpicker.png" "$out/dirpicker_browsed.png"; then
    echo "native-smoke: FAIL — typing a path did not browse to it" >&2
    exit 1
fi
if cmp -s "$out/dirpicker_browsed.png" "$out/opened_dir.png"; then
    echo "native-smoke: FAIL — opening a directory did not change the workspace" >&2
    exit 1
fi
grep -q "opened directory: $out/other" "$out/app.log" || { echo "native-smoke: open directory was not logged" >&2; cat "$out/app.log" >&2; exit 1; }
grep -q '"name": "Smoke Agent-renamed"' "$out"/config/dev.hivefield.terminal/native-workspace-*.json || { echo "native-smoke: renamed tab was not saved" >&2; cat "$out"/config/dev.hivefield.terminal/native-workspace-*.json >&2; exit 1; }
grep -q '"workspaces"' "$out"/config/dev.hivefield.terminal/native-workspace-*.json || { echo "native-smoke: workspace slots were not saved" >&2; exit 1; }
[ -f "$out/config/dev.hivefield.terminal/logs/hivefield.log" ] || { echo "native-smoke: log file was not created" >&2; exit 1; }
grep -q "Vulkan ready" "$out/config/dev.hivefield.terminal/logs/hivefield.log" || { echo "native-smoke: log file has no startup entries" >&2; cat "$out/config/dev.hivefield.terminal/logs/hivefield.log" >&2; exit 1; }
grep -q '^x 20' "$out/project/todo.txt" || { echo "native-smoke: todo.txt was not updated" >&2; cat "$out/project/todo.txt" >&2; exit 1; }
grep -q '"font_family": "' "$out/config/dev.hivefield.terminal/native-settings.json" || { echo "native-smoke: font family choice was not persisted" >&2; cat "$out"/config/dev.hivefield.terminal/native-settings.json >&2; exit 1; }
grep -q '"ligatures": true' "$out/config/dev.hivefield.terminal/native-settings.json" || { echo "native-smoke: ligature toggle was not persisted" >&2; cat "$out"/config/dev.hivefield.terminal/native-settings.json >&2; exit 1; }
grep -q '"desktop": false' "$out/config/dev.hivefield.terminal/native-notifications.json" || { echo "native-smoke: desktop notification toggle was not persisted" >&2; cat "$out"/config/dev.hivefield.terminal/native-notifications.json >&2; exit 1; }
grep -q "Vulkan ready" "$out/app.log" || { echo "native-smoke: missing Vulkan ready log" >&2; cat "$out/app.log" >&2; exit 1; }
grep -q "restored workspace: 3 tab" "$out/app2.log" || { echo "native-smoke: workspace was not restored on relaunch" >&2; cat "$out/app2.log" >&2; exit 1; }
grep -q "Split" "$out"/config/dev.hivefield.terminal/native-workspace-*.json || { echo "native-smoke: saved workspace has no split" >&2; exit 1; }
grep -q '"theme": "Nord"' "$out/config/dev.hivefield.terminal/native-settings.json" || { echo "native-smoke: theme choice from the settings panel was not persisted" >&2; cat "$out"/config/dev.hivefield.terminal/native-settings.json >&2; exit 1; }

echo "native-smoke: OK (screenshots in $out)"
