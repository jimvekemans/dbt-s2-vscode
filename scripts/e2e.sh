#!/usr/bin/env bash
# The packaged extension in a real VS Code, under xvfb in a bookworm container, never on
# your desktop. Run scripts/build-server.sh and scripts/package.sh first.
#
#   scripts/e2e.sh                 # mini (synthetic project) and packages (missing dbt_packages)
#   scripts/e2e.sh mini            # one scenario
#   scripts/e2e.sh download        # the thin package (the Marketplace's) installed into a fresh profile,
#                                  # its server downloaded from the release folder, served over HTTP
#                                  # from inside the container: a damaged copy refused, then a good one
#                                  # (builds the folder and the package itself; needs extension/server/)
#   scripts/e2e.sh editor          # break-it runs: two projects, saves, renames, target, branch
#   scripts/e2e.sh lint            # the lints in the editor, on a copy of lint_vault
#   scripts/e2e.sh language        # Jinja SQL without files.associations, on a copy of lint_vault
#   scripts/e2e.sh typing          # errors while you type, fixes, scratch SQL, on a copy of lint_vault
#   scripts/e2e.sh completion      # the lists and signatures of completions.md, on a copy of lint_vault
#   scripts/e2e.sh reading         # colours, folds, selection, symbols, links, hints of reading.md
#   scripts/e2e.sh format          # format.md with stand-ins for sqlfmt, on a copy of lint_vault
#   scripts/e2e.sh rename          # F2, the preview, file renames and the light bulb of changes.md,
#                                  # on a copy of rename_vault
#   scripts/e2e.sh style           # the house style: the lens, Refactor File and its preview, the report,
#                                  # the findings and their fixes, dbt_s2.yml, the rules of a project (Show Rules,
#                                  # the places and their order, Create dbt_s2.yml, the light bulb's Turn off),
#                                  # on a copy of style_vault
#   scripts/e2e.sh authoring       # the Documentation tab, sources, Convert to dbt Model and the project commands
#                                  # (Clean Project, Generate and Open dbt Docs, Copy Model Name, the Command Palette), on a
#                                  # copy of style_vault, with a stand-in for dbt that records its arguments and serves a
#                                  # page for docs serve; dialogs in the page, the file dialog as a quick pick
#   E2E_CORPUS=/path/to/project E2E_CORPUS_SCENES=/a.json:/b.json scripts/e2e.sh corpus
#                                  # a real project, mounted read-only, cold then warm start
#   server/scripts/fixture-warehouse.sh run --as ro -- scripts/e2e.sh live
#                                  # live mode on the fixture warehouse: consent, sync, preview,
#                                  # cancel, upstream computed on the fly, check on save, scratch run,
#                                  # explain as an outline and a diagram of cards (also on unsaved
#                                  # changes), offline; then scratch SQL on other targets of the
#                                  # profile (the question, ref per target, per file, offline); then Shift+Enter on
#                                  # a file outside the window, a selection, a file with a refused and a failing
#                                  # statement, and a cancel, in a repository of three projects; a restart that resumes
#                                  # live, Go Offline during a restart, a restart that waits for a run; then queries side by side
#                                  # (a model preview beside a sleeping query, Keep alive past a time limit of 8 s, four queries
#                                  # at once and a fifth refused, the ✕ of a running tab): 46 steps.
#   server/scripts/fixture-warehouse.sh run --as dev -- scripts/e2e.sh running
#                                  # running dbt from the editor on a copy of fixtures/edit/running/shop:
#                                  # a failing build, test problems, Ctrl+C, Show Runs, the question
#                                  # about a workspace's target (running.md).
#                                  # Every relation it builds is l4probe__<model>, dropped afterwards.
#   E2E_NETWORK=none scripts/e2e.sh mini
#                                  # offline scenarios with no network at all (VS Code pinned to the
#                                  # cached version: E2E_VSCODE_VERSION, default the newest cached)
#
# live and running join the network of the database container (SINGLESTORE_CONTAINER, default singlestore), where
# the server listens on E2E_SINGLESTORE_PORT (default 3306) whatever host port the container publishes it on, and
# the workspace's .env and the scenario get that port, not SINGLESTORE_PORT. E2E_DOCKER_NETWORK=<network> joins
# another network instead: SINGLESTORE_HOST and SINGLESTORE_PORT are then used as they are.
# E2E_VSIX=/path/to/package.vsix runs that package instead of extension/dbt-s2-linux-x64-<version>.vsix, for
# example one built with PACKAGE_OUT=/scratch/dbt-s2.vsix scripts/package.sh.
# Screenshots and results.json land in $E2E_REPORT_DIR/<scenario>/ (default ${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2/reports/e2e).
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$REPO/scripts/common.sh"
EXT="$REPO/extension"
CACHE_ROOT="$(dbt_s2_cache_root)"
CACHE="${E2E_CACHE_DIR:-$CACHE_ROOT/e2e}"
REPORTS="${E2E_REPORT_DIR:-${E2E_REPORTS:-$CACHE_ROOT/reports/e2e}}"
IMAGE="dbt-s2-e2e:bookworm"
VERSION="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$EXT/package.json")"
VSIX="${E2E_VSIX:-$EXT/dbt-s2-linux-x64-$VERSION.vsix}"
if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
  sed -n '2,56p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
  exit 0
fi
SCENARIOS=("$@")
[ ${#SCENARIOS[@]} -gt 0 ] || SCENARIOS=(mini packages)

usage_corpus() {
  cat >&2 <<'EOF'
corpus requires E2E_CORPUS to point to an existing dbt project directory.
Usage:
  E2E_CORPUS=/path/to/dbt-project scripts/e2e.sh corpus
  E2E_CORPUS=/path/to/dbt-project E2E_CORPUS_SCENES=/path/to/scene.json[:/path/to/other.json] scripts/e2e.sh corpus
EOF
}

for scenario in "${SCENARIOS[@]}"; do
  case "$scenario" in
    mini|packages|download|editor|corpus|live|running|lint|language|typing|completion|reading|format|rename|style|authoring) ;;
    *) echo "unknown scenario $scenario (mini, packages, download, editor, corpus, live, running, lint, language, typing, completion, reading, format, rename, style, authoring)" >&2; exit 2 ;;
  esac
  if [ "$scenario" = corpus ]; then
    if [ -z "${E2E_CORPUS:-}" ] || [ ! -d "$E2E_CORPUS" ]; then
      usage_corpus
      exit 2
    fi
    if [ -n "${E2E_CORPUS_SCENES:-}" ]; then
      IFS=':' read -r -a _corpus_scenes <<< "$E2E_CORPUS_SCENES"
      for _scene in "${_corpus_scenes[@]}"; do
        [ -n "$_scene" ] || continue
        [ -f "$_scene" ] || { echo "corpus scene file not found: $_scene" >&2; exit 2; }
      done
    fi
  fi
done

# Every scenario but download runs the bundled package; download makes its own thin one.
BUNDLED=0
for scenario in "${SCENARIOS[@]}"; do [ "$scenario" = download ] || BUNDLED=1; done
[ "$BUNDLED" = 0 ] || [ -f "$VSIX" ] || { echo "No package at $VSIX. Run scripts/build-server.sh and scripts/package.sh first." >&2; exit 1; }
[ -d "$EXT/node_modules/@vscode/test-electron" ] || { echo "Run npm ci in extension/ first (scripts/package.sh does)." >&2; exit 1; }
mkdir -p "$CACHE" "$REPORTS"
CACHE="$(cd "$CACHE" && pwd)"
REPORTS="$(cd "$REPORTS" && pwd)"

# A node_modules that is a link, as in a worktree that shares one, must be there in the container too.
LINK_ARGS=()
[ ! -L "$EXT/node_modules" ] || LINK_ARGS=(-v "$(readlink -f "$EXT/node_modules"):$(readlink -f "$EXT/node_modules"):ro")

# No network: VS Code cannot ask which version is newest, so use one already downloaded.
NETWORK_ARGS=()
if [ "${E2E_NETWORK:-}" = none ]; then
  NETWORK_ARGS=(--network none)
  if [ -z "${E2E_VSCODE_VERSION:-}" ]; then
    E2E_VSCODE_VERSION="$(ls -d "$CACHE"/vscode/vscode-linux-x64-* 2>/dev/null | sed 's/.*-//' | sort -V | tail -n 1 || true)"
    [ -n "$E2E_VSCODE_VERSION" ] || { echo "E2E_NETWORK=none needs a VS Code in $CACHE/vscode; run once with the network." >&2; exit 1; }
  fi
fi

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

UNDER_TEST=""
if [ "$BUNDLED" = 1 ]; then
  UNPACKED="$CACHE/unpacked/extension"
  echo "==> unpack $(basename "$VSIX")"
  rm -rf "$CACHE/unpacked" && mkdir -p "$CACHE/unpacked"
  unzip -q "$VSIX" -d "$CACHE/unpacked"
  UNDER_TEST="$UNPACKED"
fi

# run <name> <workspace> <scenes> [xdg cache dir] [extra docker args...]
run() {
  local name="$1" workspace="$2" scenes="$3" xdg="${4:-$CACHE/xdg-$1}"; shift 4 || shift $#
  local out="$REPORTS/$name" state="$CACHE/state-$name"
  rm -rf "$out" "$state" && mkdir -p "$out" "$state" "$xdg" "$CACHE/vscode" "$CACHE/home"
  echo "==> scenario $name ($workspace)"
  local code=0
  docker run --rm --user "$(id -u):$(id -g)" --shm-size=2g --init \
    -v "$REPO:$REPO:ro" -v "$CACHE:$CACHE" -v "$REPORTS:$REPORTS" "${LINK_ARGS[@]}" "$@" \
    ${E2E_VSCODE_VERSION:+-e E2E_VSCODE_VERSION="$E2E_VSCODE_VERSION"} \
    -e HOME="$CACHE/home" -e XDG_CACHE_HOME="$xdg" \
    -e E2E_EXTENSION="$UNDER_TEST" -e E2E_WORKSPACE="$workspace" -e E2E_STATE="$state" \
    -e E2E_VSCODE_CACHE="$CACHE/vscode" -e E2E_OUT="$out" -e E2E_SCENARIO="${name%%-*}" -e E2E_SCENES="$scenes" \
    -w "$EXT" "$IMAGE" \
    bash -c 'xvfb-run -a -s "-screen 0 1440x900x24" node e2e/launch.mjs; code=$?; sleep 3
             echo "[e2e] server processes left after VS Code closed: $(pgrep -fc "bin/dbt-s2 ls[p]")"; exit $code' \
    >"$out/console.log" 2>&1 || code=$?
  grep '^\[e2e\]' "$out/console.log" | tail -n 40 || true
  local left; left="$(sed -n 's/^\[e2e\] server processes left after VS Code closed: //p' "$out/console.log")"
  if [ "$left" != 0 ]; then echo "    FAILED: dbt-s2 server processes left after VS Code closed: ${left:-unknown}"; code=1; fi
  echo "    exit $code; results: $out/results.json"
  return $code
}

fresh_copy() { rm -rf "$2" && mkdir -p "$(dirname "$2")" && cp -r "$1" "$2"; }

# The package the Marketplace gets (thin: no server, no driver), installed into a fresh profile. The
# server comes from the release folder that scripts/release-assets.sh writes, served over HTTP on
# 127.0.0.1 inside the container; each .gz answers after 3 s, so that the download is on screen.
# The first base address holds a copy of the server with one byte changed, in a folder of its own.
download() {
  local work="$CACHE/work/download" served="$CACHE/work/download/served" port=8765 code=0
  rm -rf "$work" && mkdir -p "$served"
  "$REPO/scripts/release-assets.sh" "$VERSION" > "$work/release-assets.log" 2>&1 \
    || { echo "download: scripts/release-assets.sh failed:" >&2; tail -n 5 "$work/release-assets.log" >&2; return 1; }
  PACKAGE_OUT="$work/dbt-s2-linux-x64-$VERSION.vsix" "$REPO/scripts/package.sh" --mode thin > "$work/package.log" 2>&1 \
    || { echo "download: scripts/package.sh --mode thin failed:" >&2; tail -n 5 "$work/package.log" >&2; return 1; }
  echo "    thin package: $(du -h "$work/dbt-s2-linux-x64-$VERSION.vsix" | cut -f1)"
  cp -r "$REPO/dist/release/v$VERSION" "$served/"
  mkdir -p "$served/damaged/v$VERSION"
  cp "$served/v$VERSION/dbt-s2-linux-x64.gz" "$served/damaged/v$VERSION/"
  # Byte 4 is the time field of the gzip header: the file still unzips to the right server, so only
  # its sha256 says that it is not the one the package vouches for.
  node -e 'const fs = require("fs"), fd = fs.openSync(process.argv[1], "r+"), b = Buffer.alloc(1);
           fs.readSync(fd, b, 0, 1, 4); b[0] ^= 0xff; fs.writeSync(fd, b, 0, 1, 4)' \
    "$served/damaged/v$VERSION/dbt-s2-linux-x64.gz"
  fresh_copy "$REPO/server/fixtures/mini_vault" "$work/mini_vault"
  rm -rf "$CACHE/xdg-download"
  run download "$work/mini_vault" "" "$CACHE/xdg-download" "${NETWORK_ARGS[@]}" \
    -e E2E_DRIVER=1 -e E2E_INSTALL_VSIX="$work/dbt-s2-linux-x64-$VERSION.vsix" \
    -e E2E_SERVE="$served" -e E2E_SERVE_PORT="$port" -e E2E_SERVE_DELAY_MS=3000 \
    -e E2E_DOWNLOAD_BASE="http://127.0.0.1:$port" -e E2E_DOWNLOAD_DAMAGED_BASE="http://127.0.0.1:$port/damaged" \
    -e E2E_SETTINGS="{\"dbtS2.server.downloadBaseUrl\":\"http://127.0.0.1:$port/damaged\",\"window.dialogStyle\":\"custom\"}" || code=$?
  return $code
}

# The network that a scenario talking to the database joins: the database container's own, where the server
# listens on E2E_SINGLESTORE_PORT (3306) whatever host port the container publishes it on. E2E_DOCKER_NETWORK
# names another network; SINGLESTORE_HOST and SINGLESTORE_PORT then hold for it as they are.
db_network() { printf '%s\n' "${E2E_DOCKER_NETWORK:-container:${SINGLESTORE_CONTAINER:-singlestore}}"; }
db_port() {
  case "$(db_network)" in
    container:*) printf '%s\n' "${E2E_SINGLESTORE_PORT:-3306}" ;;
    *) printf '%s\n' "$SINGLESTORE_PORT" ;;
  esac
}

# write_env <file>: the connection of the fixture warehouse as a workspace's .env (mode 600), with the port
# that the scenario's container reaches the server on.
write_env() {
  local name value
  (umask 077
   for name in SINGLESTORE_HOST SINGLESTORE_PORT SINGLESTORE_USER SINGLESTORE_PASS SINGLESTORE_DB; do
     value="${!name}"
     [ "$name" != SINGLESTORE_PORT ] || value="$(db_port)"
     printf '%s=%s\n' "$name" "$value"
   done > "$1")
}

# add_target <profiles.yml> <name> <host> <database> [password variable]: one more output, as the user of the fixture warehouse.
add_target() {
  cat >> "$1" <<YAML
    $2:
      type: singlestore
      host: "$3"
      port: "{{ env_var('SINGLESTORE_PORT', '3306') | as_number }}"
      user: "{{ env_var('SINGLESTORE_USER') }}"
      password: "{{ env_var('${5:-SINGLESTORE_PASS}') }}"
      database: "$4"
      schema: ""
      threads: 2
YAML
}

# Live mode against the fixture warehouse. The workspace reads the connection from its .env,
# as a developer's would; the password is never passed on the command line or printed.
live() {
  local missing=() name
  for name in SINGLESTORE_HOST SINGLESTORE_PORT SINGLESTORE_USER SINGLESTORE_PASS SINGLESTORE_DB; do
    [ -n "${!name:-}" ] || missing+=("$name")
  done
  if [ ${#missing[@]} -gt 0 ]; then
    echo "live needs ${missing[*]}: run it as server/scripts/fixture-warehouse.sh run --as ro -- scripts/e2e.sh live" >&2
    return 1
  fi
  local ws="$CACHE/work/live/live_shop" code=0
  fresh_copy "$REPO/server/fixtures/live_shop" "$ws"
  printf 'select sleep(30) as waited\n' > "$ws/models/marts/slow_orders.sql"
  # Scratch SQL files, and three more targets of the copy's profile for running on another target:
  # elsewhere reads another database; loopback names this host another way, so that the yes for
  # going live does not cover it; locked needs a variable that nothing sets.
  mkdir -p "$ws/queries"
  printf "select order_id, amount\nfrom {{ ref('stg_orders') }}\norder by order_id\n" > "$ws/queries/orders.sql"
  printf "select *\nfrom {{ ref('stg_payments') }}\norder by order_id\n" > "$ws/queries/payments.sql"
  local loopback=localhost scale="${DBT_S2_SCALE_DB:-dbt_s2_scale}"
  [ "${SINGLESTORE_HOST,,}" != localhost ] || loopback=127.0.0.1
  add_target "$ws/profiles.yml" elsewhere "{{ env_var('SINGLESTORE_HOST') }}" "$scale"
  add_target "$ws/profiles.yml" loopback "$loopback" "{{ env_var('SINGLESTORE_DB') }}"
  add_target "$ws/profiles.yml" locked "{{ env_var('SINGLESTORE_HOST') }}" "{{ env_var('SINGLESTORE_DB') }}" E2E_LOCKED_PASS
  write_env "$ws/.env"
  # Run Selection or File: a repository of three projects, which the steps add to the window, and a window
  # that is a workspace (a window of one folder reloads when it gains a second one).
  local extra="$CACHE/work/live/extra" project
  rm -rf "$extra" && mkdir -p "$extra/repo/team" "$extra/elsewhere"
  for project in a team/b team/c; do
    fresh_copy "$REPO/server/fixtures/live_shop" "$extra/repo/$project"
    cp "$ws/.env" "$extra/repo/$project/.env"
  done
  printf '{"folders":[{"path":"live_shop"}]}\n' > "$CACHE/work/live/live.code-workspace"
  rm -rf "$CACHE/xdg-live" "$CACHE/home/.cache/dbt-s2"
  run live "$CACHE/work/live/live.code-workspace" "" "$CACHE/xdg-live" \
    --network "$(db_network)" \
    -e E2E_SETTINGS='{"window.dialogStyle":"custom"}' -e E2E_DRIVER=1 \
    -e E2E_LIVE_HOST="$SINGLESTORE_HOST" -e E2E_LIVE_PORT="$(db_port)" -e E2E_LIVE_USER="$SINGLESTORE_USER" \
    -e E2E_LIVE_DB="$SINGLESTORE_DB" -e E2E_LIVE_ALIAS_HOST="$loopback" -e E2E_LIVE_SCALE_DB="$scale" -e E2E_LIVE_EXTRA="$extra" || code=$?

  # Everything the run wrote, except the .env it was given: the password must be in none of it.
  local hits
  hits="$(grep -rlaF -f <(printf '%s\n' "$SINGLESTORE_PASS") --exclude=.env \
      "$REPORTS/live" "$CACHE/state-live" "$CACHE/xdg-live" "$CACHE/home" "$ws" "$extra" 2>/dev/null | wc -l)"
  local searched
  searched="$(find "$REPORTS/live" "$CACHE/state-live" "$CACHE/xdg-live" "$CACHE/home" "$ws" "$extra" -type f ! -name .env 2>/dev/null | wc -l)"
  echo "    password search: $hits of $searched files written by the run contain it"
  [ "$hits" = 0 ] || code=1
  return $code
}

# The relations the running scenario builds, by their prefix, in the fixture database.
probe_sql() {
  local container="${SINGLESTORE_CONTAINER-singlestore}"
  if [ -n "$container" ]; then
    MYSQL_PWD="$SINGLESTORE_PASS" docker exec -i -e MYSQL_PWD "$container" \
      singlestore -u"$SINGLESTORE_USER" "$@" 2> >(grep -v -e getopt -e 'Using a password' >&2)
  else
    MYSQL_PWD="$SINGLESTORE_PASS" "${SINGLESTORE_CLIENT:-singlestore}" \
      -h"$SINGLESTORE_HOST" -P"$SINGLESTORE_PORT" -u"$SINGLESTORE_USER" "$@" \
      2> >(grep -v -e getopt -e 'Using a password' >&2)
  fi
}
probe_list() {
  echo "select table_name, table_type from information_schema.tables where table_schema = '$SINGLESTORE_DB' and table_name like 'l4probe\\_\\_%' order by 1" | probe_sql -N
}
probe_drop() {
  local pass
  for pass in 1 2 3; do
    probe_list | while read -r name type; do
      [ -n "$name" ] || continue
      case "$type" in VIEW) echo "drop view if exists \`$name\`;" ;; *) echo "drop table if exists \`$name\`;" ;; esac
    done | probe_sql --force "$SINGLESTORE_DB" 2>/dev/null || true
    [ -z "$(probe_list)" ] && return 0
  done
  return 1
}

resolve_dbt_drivers() {
  local dbt="$1" dir dbt_dir
  if [ -n "${DBT_DRIVERS:-}" ]; then
    printf '%s\n' "$DBT_DRIVERS"
    return 0
  fi
  dbt_dir="$(dirname "$dbt")"
  for dir in \
    "$dbt_dir/lib/dbt" \
    "$dbt_dir/../lib/dbt" \
    "$dbt_dir/../../lib/dbt" \
    "${DBT_S2_DRIVER:+$(dirname "$DBT_S2_DRIVER")}" \
    "$CACHE_ROOT/driver/$DRIVER_PINNED_SHORT" \
    "$REPO/extension/server/lib/dbt"; do
    [ -n "$dir" ] && [ -d "$dir" ] && { printf '%s\n' "$dir"; return 0; }
  done
  return 1
}

# dbt from the editor against the fixture warehouse, as the dev user. When dbt needs a newer
# glibc than the bookworm image provides, run it through the host's dynamic loader and libraries,
# mounted read-only beside the driver folder it looks for next to its executable.
running() {
  local missing=() name
  for name in SINGLESTORE_HOST SINGLESTORE_PORT SINGLESTORE_USER SINGLESTORE_PASS SINGLESTORE_DB; do
    [ -n "${!name:-}" ] || missing+=("$name")
  done
  if [ ${#missing[@]} -gt 0 ]; then
    echo "running needs ${missing[*]}: run it as server/scripts/fixture-warehouse.sh run --as dev -- scripts/e2e.sh running" >&2
    return 1
  fi
  local dbt drivers
  dbt="$(resolve_dbt)"
  [ -n "$dbt" ] && [ -x "$dbt" ] || { echo "running needs an executable dbt: run scripts/build-dbt.sh (it prints the export DBT=... line) or set DBT=/path/to/dbt" >&2; return 1; }
  dbt="$(readlink -f "$dbt")"
  drivers="$(resolve_dbt_drivers "$dbt" || true)"
  [ -n "$drivers" ] && [ -d "$drivers" ] || { echo "running needs dbt drivers directory (set DBT_DRIVERS=/path/to/lib/dbt)" >&2; return 1; }
  drivers="$(readlink -f "$drivers")"
  local before; before="$(probe_list)"
  if [ -n "$before" ]; then
    echo "relations with the prefix l4probe__ exist already; nothing was run:" >&2
    echo "$before" >&2
    return 1
  fi
  local ws="$CACHE/work/running/shop" bin="$CACHE/work/running/bin" code=0
  fresh_copy "$REPO/server/fixtures/edit/running/shop" "$ws"
  write_env "$ws/.env"
  rm -rf "$bin" && mkdir -p "$bin"
  # Discover the host loader and shared libraries needed by dbt and its drivers.
  local loader="" candidate loader_name libs=() lib real_lib base seen_libs=" "
  loader="$(ldd "$dbt" 2>/dev/null | sed -n 's|^[[:space:]]*\(/[^ ]*ld-linux[^ ]*\) (0x.*$|\1|p' | head -n 1 || true)"
  if [ -z "$loader" ] || [ ! -e "$loader" ]; then
    for candidate in /lib64/ld-linux-x86-64.so.2 /lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 /usr/lib64/ld-linux-x86-64.so.2; do
      [ -e "$candidate" ] && { loader="$candidate"; break; }
    done
  fi
  if [ -n "$loader" ] && [ -e "$loader" ]; then
    loader_name="$(basename "$loader")"
    libs+=(-v "$(readlink -f "$loader"):/opt/hostlib/$loader_name:ro")
    seen_libs+="$loader_name "
    printf '#!/bin/sh\nexec /opt/hostlib/%s --library-path /opt/hostlib /opt/hostlib/dbt "$@"\n' "$loader_name" > "$bin/dbt"
  else
    printf '#!/bin/sh\nexec /opt/hostlib/dbt "$@"\n' > "$bin/dbt"
  fi
  chmod +x "$bin/dbt"
  while read -r lib; do
    [ -n "$lib" ] && [ -e "$lib" ] || continue
    real_lib="$(readlink -f "$lib")"
    base="$(basename "$lib")"
    case "$seen_libs" in
      *" $base "*) continue ;;
    esac
    seen_libs+="$base "
    libs+=(-v "$real_lib:/opt/hostlib/$base:ro")
  done < <(ldd "$dbt" "$drivers"/*.so 2>/dev/null | sed -n 's|^.*=> \(/[^ ]*\) (0x.*$|\1|p' | sort -u)
  # No VS Code download through the warehouse's network: the newest one already cached.
  local version="${E2E_VSCODE_VERSION:-$(ls -d "$CACHE"/vscode/vscode-linux-x64-* 2>/dev/null | sed 's/.*-//' | sort -V | tail -n 1 || true)}"
  [ -n "$version" ] || { echo "running needs a cached VS Code in $CACHE/vscode or E2E_VSCODE_VERSION" >&2; return 1; }
  rm -rf "$CACHE/xdg-running"
  E2E_VSCODE_VERSION="$version" run running "$ws" "" "$CACHE/xdg-running" \
    --network "$(db_network)" \
    -v "$dbt:/opt/hostlib/dbt:ro" -v "$drivers:/opt/hostlib/lib/dbt:ro" "${libs[@]}" \
    -e E2E_SETTINGS="{\"dbtS2.dbt.path\":\"$bin/dbt\",\"window.dialogStyle\":\"custom\"}" -e E2E_DRIVER=1 || code=$?

  echo "    built by the run: $(probe_list | tr '\n' ' ')"
  probe_drop || { echo "    FAILED: relations with the prefix l4probe__ are left"; code=1; }
  echo "    left after dropping: $(probe_list | wc -l)"
  local hits searched
  hits="$(grep -rlaF -f <(printf '%s\n' "$SINGLESTORE_PASS") --exclude=.env \
      "$REPORTS/running" "$CACHE/state-running" "$CACHE/xdg-running" "$ws" 2>/dev/null | wc -l)"
  searched="$(find "$REPORTS/running" "$CACHE/state-running" "$CACHE/xdg-running" "$ws" -type f ! -name .env 2>/dev/null | wc -l)"
  echo "    password search: $hits of $searched files written by the run contain it"
  [ "$hits" = 0 ] || code=1
  return $code
}

corpus_run() {
  local corpus_dir scene scenes_joined=""
  local -a raw_scenes=() resolved_scenes=() mount_args=()
  corpus_dir="$(cd "$E2E_CORPUS" && pwd)"
  mount_args+=(-v "$corpus_dir:$corpus_dir:ro")
  if [ -n "${E2E_CORPUS_SCENES:-}" ]; then
    IFS=':' read -r -a raw_scenes <<< "$E2E_CORPUS_SCENES"
    for scene in "${raw_scenes[@]}"; do
      [ -n "$scene" ] || continue
      scene="$(cd "$(dirname "$scene")" && pwd)/$(basename "$scene")"
      resolved_scenes+=("$scene")
      case "$scene" in
        "$REPO"/*|"$corpus_dir"/*) ;;
        *) mount_args+=(-v "$scene:$scene:ro") ;;
      esac
    done
    local IFS=:
    scenes_joined="${resolved_scenes[*]}"
  fi
  rm -rf "$CACHE/xdg-corpus"
  run corpus-cold "$corpus_dir" "$scenes_joined" "$CACHE/xdg-corpus" "${NETWORK_ARGS[@]}" "${mount_args[@]}" || return 1
  run corpus-warm "$corpus_dir" "$scenes_joined" "$CACHE/xdg-corpus" "${NETWORK_ARGS[@]}" "${mount_args[@]}" || return 1
}

status=0
for scenario in "${SCENARIOS[@]}"; do
  case "$scenario" in
    mini)
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/mini/mini_vault"
      rm -rf "$CACHE/xdg-mini"
      run mini "$CACHE/work/mini/mini_vault" "$EXT/e2e/scenes/mini_vault.json" "$CACHE/xdg-mini" "${NETWORK_ARGS[@]}" || status=1 ;;
    packages)
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/packages/mini_vault"
      printf 'packages:\n  - package: dbt-labs/dbt_utils\n    version: [">=1.0.0", "<2.0.0"]\n' \
        > "$CACHE/work/packages/mini_vault/packages.yml"
      rm -rf "$CACHE/xdg-packages"
      run packages "$CACHE/work/packages/mini_vault" "" "$CACHE/xdg-packages" "${NETWORK_ARGS[@]}" || status=1 ;;
    editor)
      rm -rf "$CACHE/work/editor"
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/editor/ws/one"
      fresh_copy "$REPO/server/fixtures/mini_vault" "$CACHE/work/editor/ws/two"
      # A folder of loose SQL files that exists when the selectors are built.
      mkdir -p "$CACHE/work/editor/ws/notes"
      rm -rf "$CACHE/xdg-editor"
      run editor "$CACHE/work/editor/ws" "" "$CACHE/xdg-editor" "${NETWORK_ARGS[@]}" || status=1 ;;
    download)
      download || status=1 ;;
    live)
      live || status=1 ;;
    running)
      running || status=1 ;;
    lint)
      fresh_copy "$REPO/server/fixtures/lint_vault" "$CACHE/work/lint/lint_vault"
      rm -rf "$CACHE/xdg-lint"
      run lint "$CACHE/work/lint/lint_vault" "" "$CACHE/xdg-lint" "${NETWORK_ARGS[@]}" || status=1 ;;
    language)
      fresh_copy "$REPO/server/fixtures/lint_vault" "$CACHE/work/language/lint_vault"
      mkdir -p "$CACHE/work/language/lint_vault/scripts"
      printf 'select 1 as one\n' > "$CACHE/work/language/lint_vault/scripts/setup.sql"
      printf 'select 1 as one\n' > "$CACHE/work/language/lint_vault/models/marts/language_typing.sql"
      rm -rf "$CACHE/xdg-language"
      # Zoomed out one step, so the 47 lines of customer_orders fit in one screenshot.
      run language "$CACHE/work/language/lint_vault" "" "$CACHE/xdg-language" "${NETWORK_ARGS[@]}" \
        -e E2E_SETTINGS='{"window.zoomLevel":-1}' || status=1 ;;
    typing)
      fresh_copy "$REPO/server/fixtures/lint_vault" "$CACHE/work/typing/lint_vault"
      rm -rf "$CACHE/xdg-typing"
      # No suggestions while keys are typed: a commit character could accept one. Zoomed out one
      # step, so the model and its compiled SQL fit side by side.
      run typing "$CACHE/work/typing/lint_vault" "" "$CACHE/xdg-typing" "${NETWORK_ARGS[@]}" \
        -e E2E_SETTINGS='{"window.zoomLevel":-1,"editor.quickSuggestions":{"other":"off","comments":"off","strings":"off"},"editor.suggestOnTriggerCharacters":false}' || status=1 ;;
    completion|reading)
      fresh_copy "$REPO/server/fixtures/lint_vault" "$CACHE/work/$scenario/lint_vault"
      rm -rf "$CACHE/xdg-$scenario"
      # Zoomed out one step, so the 47 lines of customer_orders fit in one screenshot.
      run "$scenario" "$CACHE/work/$scenario/lint_vault" "" "$CACHE/xdg-$scenario" "${NETWORK_ARGS[@]}" \
        -e E2E_SETTINGS='{"window.zoomLevel":-1}' || status=1 ;;
    format)
      fresh_copy "$REPO/server/fixtures/lint_vault" "$CACHE/work/format/lint_vault"
      FORMAT="$REPO/server/fixtures/edit/format"
      cp "$FORMAT/before.sql" "$CACHE/work/format/lint_vault/models/marts/format_me.sql"
      # Stand-ins for sqlfmt: each reads the text, then answers as sqlfmt would (or would not).
      BIN="$CACHE/work/format/bin" && rm -rf "$BIN" && mkdir -p "$BIN" && cp "$FORMAT/after.sql" "$BIN/after.sql"
      printf '#!/bin/sh\ncat >/dev/null\ncat "%s"\n' "$BIN/after.sql" > "$BIN/sqlfmt-good"
      # Line 25 of after.sql is line 12 of before.sql: `sum(orders.amount)`.
      printf '#!/bin/sh\ncat >/dev/null\nsed "25s/orders.amount/orders.amont/" "%s"\n' "$BIN/after.sql" > "$BIN/sqlfmt-amont"
      printf '#!/bin/sh\ncat >/dev/null\nsleep 2\ncat "%s"\n' "$BIN/after.sql" > "$BIN/sqlfmt-slow2"
      printf '#!/bin/sh\ncat >/dev/null\nsleep 12\ncat "%s"\n' "$BIN/after.sql" > "$BIN/sqlfmt-slow12"
      chmod +x "$BIN"/sqlfmt-*
      rm -rf "$CACHE/xdg-format"
      run format "$CACHE/work/format/lint_vault" "" "$CACHE/xdg-format" "${NETWORK_ARGS[@]}" \
        -e E2E_SETTINGS='{"[jinja-sql]":{"editor.formatOnSave":true}}' || status=1 ;;
    rename)
      fresh_copy "$REPO/server/fixtures/rename_vault" "$CACHE/work/rename/rename_vault"
      rm -rf "$CACHE/xdg-rename"
      run rename "$CACHE/work/rename/rename_vault" "" "$CACHE/xdg-rename" "${NETWORK_ARGS[@]}" || status=1 ;;
    style)
      fresh_copy "$REPO/server/fixtures/style_vault" "$CACHE/work/style/style_vault"
      rm -rf "$CACHE/xdg-style"
      run style "$CACHE/work/style/style_vault" "" "$CACHE/xdg-style" "${NETWORK_ARGS[@]}" || status=1 ;;
    authoring)
      fresh_copy "$REPO/server/fixtures/style_vault" "$CACHE/work/authoring/style_vault"
      # A stand-in for dbt: it records its arguments (calls.log, one line a call), makes the docs folder for `docs generate`,
      # exits 0 for `clean`, and for `docs serve --host H --port P` serves one small page on that address until it is ended.
      # A file serve-exits beside it makes `docs serve` end at once; a file fail-clean or fail-docs-generate makes that command
      # exit 1. The suite reads the log and writes the files.
      BIN="$CACHE/work/authoring/bin" && rm -rf "$BIN" && mkdir -p "$BIN"
      cat > "$BIN/dbt" <<'STANDIN'
#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$*" >> "$here/calls.log"
key="$1${2:+-$2}"
if [ -e "$here/fail-$key" ]; then echo "stand-in: $key fails" >&2; exit 1; fi
case "$1" in
  clean) exit 0 ;;
  docs)
    case "$2" in
      generate) mkdir -p target/info_schema/v1; exit 0 ;;
      serve)
        if [ -e "$here/serve-exits" ]; then echo "stand-in: docs serve ends at once" >&2; exit 3; fi
        host=127.0.0.1; port=8580
        while [ $# -gt 0 ]; do
          case "$1" in --host) host="$2"; shift ;; --port) port="$2"; shift ;; esac
          shift
        done
        exec node -e 'require("http").createServer((q, r) => { r.setHeader("content-type", "text/html"); r.end("<!DOCTYPE html><title>dbt docs stand-in</title><p>stand-in docs"); }).listen(Number(process.argv[2]), process.argv[1])' "$host" "$port" ;;
    esac ;;
esac
echo "stand-in: not expected: $*" >&2
exit 2
STANDIN
      chmod +x "$BIN/dbt"
      rm -rf "$CACHE/xdg-authoring"
      # Dialogs in the page, so that a test can read and click them (which also needs the driver); the file dialog as a quick
      # pick, because a native one cannot be driven under xvfb.
      run authoring "$CACHE/work/authoring/style_vault" "" "$CACHE/xdg-authoring" "${NETWORK_ARGS[@]}" \
        -e E2E_STANDIN_DIR="$BIN" -e E2E_DRIVER=1 \
        -e E2E_SETTINGS="{\"window.dialogStyle\":\"custom\",\"files.simpleDialog.enable\":true,\"dbtS2.dbt.path\":\"$BIN/dbt\"}" || status=1 ;;
    corpus)
      corpus_run || status=1 ;;
    *) echo "unknown scenario $scenario (mini, packages, download, editor, corpus, live, running, lint, language, typing, completion, reading, format, rename, style, authoring)" >&2; exit 2 ;;
  esac
done
exit $status
