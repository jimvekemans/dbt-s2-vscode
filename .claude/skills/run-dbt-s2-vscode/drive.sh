#!/usr/bin/env bash
# The packaged extension in one real VS Code under xvfb, kept running in a named detached container,
# and driven one step per call (steps: extension/e2e/driver/control.cjs).
#   drive.sh start [fixture]     copy server/fixtures/<fixture> (default style_vault), launch, wait for the model count
#   drive.sh <step> [argument]   command | open | key | type | wait | text | shot | status
#   drive.sh quit                end VS Code and the container this script started
# Output (screenshots in shots/, console.log, control.log): $DRIVE_OUT, default out/ beside this script.
# Needs the package from scripts/package.sh, and the image and a VS Code that scripts/e2e.sh leaves behind.
set -euo pipefail

SKILL="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SKILL/../../.." && pwd)"
EXT="$REPO/extension"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/e2e"
OUT="${DRIVE_OUT:-$SKILL/out}"
NAME_FILE="$OUT/container"
IMAGE="dbt-s2-e2e:bookworm"
PORT=9230

die() { echo "drive.sh: $*" >&2; exit 1; }
running() { [ -f "$NAME_FILE" ] && [ "$(docker inspect -f '{{.State.Running}}' "$(cat "$NAME_FILE")" 2>/dev/null)" = true ]; }
step() { docker exec -e E2E_CONTROL_PORT="$PORT" "$(cat "$NAME_FILE")" node "$EXT/e2e/driver/ctl.cjs" "$@"; }

start() {
  local fixture="${1:-style_vault}" version vsix
  running && die "already running as $(cat "$NAME_FILE"); drive.sh quit first"
  [ -d "$REPO/server/fixtures/$fixture" ] || die "no fixture server/fixtures/$fixture"
  vsix="$EXT/dbt-s2-linux-x64-$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$EXT/package.json").vsix"
  [ -f "$vsix" ] || die "no package $vsix: run scripts/build-server.sh and scripts/package.sh"
  docker image inspect "$IMAGE" >/dev/null 2>&1 || die "no image $IMAGE: run scripts/e2e.sh mini once"
  version="$(ls -d "$CACHE"/vscode/vscode-linux-x64-* 2>/dev/null | sed 's/.*-//' | sort -V | tail -n 1 || true)"
  [ -n "$version" ] || die "no VS Code in $CACHE/vscode: run scripts/e2e.sh mini once"

  local work="$CACHE/drive/work/$fixture" state="$CACHE/drive/state" name="dbt-s2-drive-$(date +%s)"
  rm -rf "$CACHE/drive/unpacked" "$work" "$state" "$OUT/exit-code" "$OUT/driver.log" "$OUT/control.log"
  mkdir -p "$CACHE/drive/unpacked" "$work" "$state" "$OUT" "$CACHE/drive/xdg" "$CACHE/home"
  unzip -q "$vsix" -d "$CACHE/drive/unpacked"
  cp -r "$REPO/server/fixtures/$fixture/." "$work/"

  # A node_modules that is a link, as in a worktree that shares one, must be there in the container too.
  local link=()
  [ ! -L "$EXT/node_modules" ] || link=(-v "$(readlink -f "$EXT/node_modules"):$(readlink -f "$EXT/node_modules"):ro")
  docker run -d --rm --name "$name" --network none --user "$(id -u):$(id -g)" --shm-size=2g --init \
    -v "$REPO:$REPO:ro" -v "$CACHE:$CACHE" -v "$OUT:$OUT" "${link[@]}" \
    -e HOME="$CACHE/home" -e XDG_CACHE_HOME="$CACHE/drive/xdg" \
    -e E2E_VSCODE_VERSION="$version" -e E2E_VSCODE_CACHE="$CACHE/vscode" \
    -e E2E_EXTENSION="$CACHE/drive/unpacked/extension" -e E2E_WORKSPACE="$work" -e E2E_STATE="$state" \
    -e E2E_OUT="$OUT" -e E2E_SCENARIO=drive -e E2E_DRIVER=1 -e E2E_CONTROL_PORT="$PORT" -e E2E_TIMEOUT_S=14400 \
    -e E2E_SETTINGS='{"window.dialogStyle":"custom"}' \
    -w "$EXT" "$IMAGE" \
    bash -c '{ xvfb-run -a -s "-screen 0 1440x900x24" node e2e/launch.mjs; echo "[drive] server processes left after VS Code closed: $(pgrep -fc "bin/dbt-s2 ls[p]")"; } >"$1/console.log" 2>&1' _ "$OUT" \
    >/dev/null
  echo "$name" >"$NAME_FILE"
  echo "container $(cat "$NAME_FILE"); workspace $work; output $OUT"

  local tries=0
  until step ping >/dev/null 2>&1; do
    running || { tail -n 20 "$OUT/console.log" >&2; rm -f "$NAME_FILE"; die "the container ended before VS Code answered"; }
    [ $((++tries)) -lt 120 ] || { quit; die "VS Code did not answer within 2 minutes"; }
    sleep 1
  done
  step wait '/\d+ models?/' 180
}

quit() {
  [ -f "$NAME_FILE" ] || die "nothing started by this script (no $NAME_FILE)"
  local name; name="$(cat "$NAME_FILE")"
  step quit >/dev/null 2>&1 || true
  local tries=0
  while running && [ $((++tries)) -le 30 ]; do sleep 1; done
  if running; then docker stop -t 5 "$name" >/dev/null; fi
  sleep 1
  grep -h 'server processes left' "$OUT/console.log" || true
  rm -f "$NAME_FILE"
  echo "stopped $name"
}

case "${1:-}" in
  start) shift; start "$@" ;;
  quit) quit ;;
  "") sed -n '2,8p' "${BASH_SOURCE[0]}"; exit 2 ;;
  *) running || die "not running: drive.sh start first"; step "$@" ;;
esac
