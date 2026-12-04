#!/usr/bin/env bash
# The packaged extension in a real VS Code, under xvfb in a bookworm container, never on
# your desktop. Run scripts/build-server.sh and scripts/package.sh first.
#
#   scripts/e2e.sh                 # mini (synthetic project) and packages (missing dbt_packages)
#   scripts/e2e.sh mini            # one scenario
#   scripts/e2e.sh editor          # break-it runs: two projects, saves, renames, target, branch
#   E2E_CORPUS=/path/to/project E2E_CORPUS_SCENES=/a.json:/b.json scripts/e2e.sh corpus
#                                  # a real project, mounted read-only, cold then warm start
#
# Screenshots and results.json land in $E2E_REPORTS/<scenario>/ (default ~/.cache/dbt-s2/reports/e2e).
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT="$REPO/extension"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/e2e"
REPORTS="${E2E_REPORTS:-${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/reports/e2e}"
IMAGE="dbt-s2-e2e:bookworm"
VERSION="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$EXT/package.json")"
VSIX="$EXT/dbt-s2-linux-x64-$VERSION.vsix"
SCENARIOS=("$@")
[ ${#SCENARIOS[@]} -gt 0 ] || SCENARIOS=(mini packages)

[ -f "$VSIX" ] || { echo "No package at $VSIX. Run scripts/build-server.sh and scripts/package.sh first." >&2; exit 1; }
[ -d "$EXT/node_modules/@vscode/test-electron" ] || { echo "Run npm ci in extension/ first (scripts/package.sh does)." >&2; exit 1; }
mkdir -p "$CACHE" "$REPORTS"

echo "==> build image $IMAGE"
docker build -q -t "$IMAGE" - <<'DOCKERFILE' >/dev/null
FROM node:24-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
      xvfb xauth imagemagick procps unzip git ca-certificates fonts-dejavu-core \
      libnss3 libnspr4 libatk1.0-0 libatk-bridge2.0-0 libcups2 libdrm2 libgtk-3-0 libgbm1 \
      libasound2 libxss1 libxkbfile1 libsecret-1-0 libxshmfence1 libxcomposite1 libxdamage1 \
      libxrandr2 libxtst6 libx11-xcb1 libxcb-dri3-0 libdbus-1-3 \
 && rm -rf /var/lib/apt/lists/*
DOCKERFILE

echo "==> unpack $(basename "$VSIX")"
rm -rf "$CACHE/unpacked" && mkdir -p "$CACHE/unpacked"
unzip -q "$VSIX" -d "$CACHE/unpacked"
UNPACKED="$CACHE/unpacked/extension"

# run <name> <workspace> <scenes> [xdg cache dir] [extra docker args...]
run() {
  local name="$1" workspace="$2" scenes="$3" xdg="${4:-$CACHE/xdg-$1}"; shift 4 || shift $#
  local out="$REPORTS/$name" state="$CACHE/state-$name"
  rm -rf "$out" "$state" && mkdir -p "$out" "$state" "$xdg" "$CACHE/vscode" "$CACHE/home"
  echo "==> scenario $name ($workspace)"
  local code=0
  docker run --rm --user "$(id -u):$(id -g)" --shm-size=2g --init \
    -v "$REPO:$REPO:ro" -v "$CACHE:$CACHE" -v "$REPORTS:$REPORTS" "$@" \
    -e HOME="$CACHE/home" -e XDG_CACHE_HOME="$xdg" \
    -e E2E_EXTENSION="$UNPACKED" -e E2E_WORKSPACE="$workspace" -e E2E_STATE="$state" \
    -e E2E_VSCODE_CACHE="$CACHE/vscode" -e E2E_OUT="$out" -e E2E_SCENARIO="${name%%-*}" -e E2E_SCENES="$scenes" \
    -w "$EXT" "$IMAGE" \
    bash -c 'xvfb-run -a -s "-screen 0 1440x900x24" node e2e/launch.mjs; code=$?; sleep 3
             echo "[e2e] server processes left after VS Code closed: $(pgrep -fc "bin/dbt-s2 ls[p]")"; exit $code' \
    >"$out/console.log" 2>&1 || code=$?
  grep '^\[e2e\]' "$out/console.log" | tail -n 40 || true
  echo "    exit $code; results: $out/results.json"
  return $code
}

fresh_copy() { rm -rf "$2" && mkdir -p "$(dirname "$2")" && cp -r "$1" "$2"; }

status=0
for scenario in "${SCENARIOS[@]}"; do
  case "$scenario" in
    mini)
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/mini/mini_vault"
      rm -rf "$CACHE/xdg-mini"
      run mini "$CACHE/work/mini/mini_vault" "$EXT/e2e/scenes/mini_vault.json" || status=1 ;;
    packages)
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/packages/mini_vault"
      printf 'packages:\n  - package: dbt-labs/dbt_utils\n    version: [">=1.0.0", "<2.0.0"]\n' \
        > "$CACHE/work/packages/mini_vault/packages.yml"
      rm -rf "$CACHE/xdg-packages"
      run packages "$CACHE/work/packages/mini_vault" "" || status=1 ;;
    editor)
      rm -rf "$CACHE/work/editor"
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/editor/ws/one"
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/editor/ws/two"
      rm -rf "$CACHE/xdg-editor"
      run editor "$CACHE/work/editor/ws" "" || status=1 ;;
    corpus)
      : "${E2E_CORPUS:?set E2E_CORPUS to a dbt project to mount read-only}"
      rm -rf "$CACHE/xdg-corpus"
      run corpus-cold "$E2E_CORPUS" "${E2E_CORPUS_SCENES:-}" "$CACHE/xdg-corpus" -v "$E2E_CORPUS:$E2E_CORPUS:ro" || status=1
      run corpus-warm "$E2E_CORPUS" "${E2E_CORPUS_SCENES:-}" "$CACHE/xdg-corpus" -v "$E2E_CORPUS:$E2E_CORPUS:ro" || status=1 ;;
    *) echo "unknown scenario $scenario (mini, packages, editor, corpus)" >&2; exit 2 ;;
  esac
done
exit $status
