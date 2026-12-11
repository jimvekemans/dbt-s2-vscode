#!/usr/bin/env bash
# A SingleStore for the live tests, for anyone who has none to point them at: the public dev image in one
# container of its own, dbt-s2-singlestore, with a named volume and a port on 127.0.0.1 that you choose.
# Nothing here touches any other container; a SingleStore of yours keeps its name, its ports and its data.
#
# Usage: server/scripts/singlestore-dev.sh up|down|status
#   up      create the container and the volume (or start them again) and wait until the server answers. It
#           prints the lines to export for server/scripts/fixture-warehouse.sh and scripts/e2e.sh:
#             eval "$(SINGLESTORE_ADMIN_PASSWORD=<pw> server/scripts/singlestore-dev.sh up)"
#   down    remove the container and the volume, when this script created them
#   status  what exists, whether this script created it, whether it answers
#
# The container dbt-s2-singlestore and the volume dbt-s2-singlestore-data carry the label dbt-s2.created-by;
# the script refuses to use, and never removes, one of those names that does not carry it.
# The image needs no licence key: it runs the free edition on up to 8 cores and 64 GB (its README), so on
# a bigger host the container is limited to that (--cpus=8, --memory=64g). Only the SQL port is published; Studio is off.
#
# Env: SINGLESTORE_ADMIN_PASSWORD  the root password of the new server; up needs it, down does not. It is the
#                                  variable fixture-warehouse.sh reads. Never printed. Any value will do.
#      SINGLESTORE_PORT            the host port, published on 127.0.0.1 only (3306). A SingleStore already
#                                  running on this host usually owns 3306 (and 3307): pick another, say 13306.
#      SINGLESTORE_DEV_IMAGE       the image (ghcr.io/singlestore-labs/singlestoredb-dev:0.2.93)
#      DBT_S2_DOCKER_PLATFORM      the platform of the image on a host that is not x86_64 (linux/amd64)
set -euo pipefail

NAME=dbt-s2-singlestore
VOLUME=dbt-s2-singlestore-data
LABEL=dbt-s2.created-by
LABEL_VALUE=singlestore-dev.sh
# Tag 0.2.93 is what `latest` pointed at on 2026-12-11: digest sha256:27089a3b04350ccbcb1fa49bbd7dfc83bddcd8c05a4df3f13b23288a15e53b6e
# (image index; the tags are listed at github.com/singlestore-labs/singlestoredb-dev-image/pkgs/container/singlestoredb-dev).
IMAGE="${SINGLESTORE_DEV_IMAGE:-ghcr.io/singlestore-labs/singlestoredb-dev:0.2.93}"
PORT="${SINGLESTORE_PORT:-3306}"
WAIT_SECONDS=300

die() { echo "singlestore-dev: $*" >&2; exit 2; }

command -v docker > /dev/null || die "docker is needed and is not on PATH"
docker info > /dev/null 2>&1 || die "cannot reach the docker daemon"

container_exists() { docker container inspect "$NAME" > /dev/null 2>&1; }
volume_exists() { docker volume inspect "$VOLUME" > /dev/null 2>&1; }
container_mine() { [ "$(docker container inspect -f "{{index .Config.Labels \"$LABEL\"}}" "$NAME" 2> /dev/null)" = "$LABEL_VALUE" ]; }
volume_mine() { [ "$(docker volume inspect -f "{{index .Labels \"$LABEL\"}}" "$VOLUME" 2> /dev/null)" = "$LABEL_VALUE" ]; }

refuse_foreign() { # refuse_foreign <container|volume>: it exists and this script did not create it
  if "${1}_exists" && ! "${1}_mine"; then
    die "$1 $([ "$1" = container ] && echo "$NAME" || echo "$VOLUME") already exists and was not created by this script; nothing was changed"
  fi
}

published_port() { # the host port the container publishes 3306 on, whether it runs or not
  docker container inspect -f '{{with index .HostConfig.PortBindings "3306/tcp"}}{{(index . 0).HostPort}}{{end}}' "$NAME" 2> /dev/null || true
}

# What the server says to `select 1` as root; the password travels as MYSQL_PWD, never in an argument.
ask() {
  MYSQL_PWD="$SINGLESTORE_ADMIN_PASSWORD" docker exec -i -e MYSQL_PWD "$NAME" singlestore -uroot -N -e "$1" 2>&1 \
    | grep -v -e getopt -e 'Using a password' || true
}

wait_until_answering() {
  local deadline=$((SECONDS + WAIT_SECONDS)) out
  echo "==> waiting for $NAME to answer select 1 (up to ${WAIT_SECONDS}s)"
  while :; do
    # While the image starts, root answers "Access denied" or not at all: the start script sets the
    # password from ROOT_PASSWORD only after the nodes are up, on every start of the container.
    out="$(ask 'select 1')"
    [ "$out" != 1 ] || return 0
    [ "$(docker container inspect -f '{{.State.Running}}' "$NAME")" = true ] \
      || die "$NAME stopped before it answered; see: docker logs $NAME"
    [ "$SECONDS" -lt "$deadline" ] || die "$NAME did not answer within ${WAIT_SECONDS}s; see: docker logs $NAME"
    sleep 2
  done
}

cmd_up() {
  # stdout carries the export lines and nothing else: eval "$(singlestore-dev.sh up)" works.
  exec 3>&1 1>&2
  [ -n "${SINGLESTORE_ADMIN_PASSWORD:-}" ] || die "set SINGLESTORE_ADMIN_PASSWORD to the root password the new server should have (any value will do)"
  case "$PORT" in
    ''|*[!0-9]*) die "SINGLESTORE_PORT must be a port number, not '$PORT'" ;;
  esac
  [ "$PORT" -ge 1 ] && [ "$PORT" -le 65535 ] || die "SINGLESTORE_PORT must be between 1 and 65535, not $PORT"
  refuse_foreign container
  refuse_foreign volume

  if container_exists; then
    local have; have="$(published_port)"
    [ "$have" = "$PORT" ] \
      || die "$NAME publishes port ${have:-none}, not $PORT: set SINGLESTORE_PORT=${have:-<port>}, or run 'singlestore-dev.sh down' first"
    if [ "$(docker container inspect -f '{{.State.Running}}' "$NAME")" = true ]; then
      echo "==> $NAME is running already"
    else
      echo "==> starting $NAME"
      docker start "$NAME" > /dev/null || die "could not start $NAME (is port $PORT in use? SINGLESTORE_PORT picks another)"
    fi
  else
    local platform=() limits=() made_volume=0 ncpu mem err
    if [ "$(uname -m)" != "x86_64" ]; then
      platform=(--platform "${DBT_S2_DOCKER_PLATFORM:-linux/amd64}")
    elif [ -n "${DBT_S2_DOCKER_PLATFORM:-}" ]; then
      platform=(--platform "$DBT_S2_DOCKER_PLATFORM")
    fi
    ncpu="$(docker info --format '{{.NCPU}}')"
    mem="$(docker info --format '{{.MemTotal}}')"
    [ "$ncpu" -le 8 ] || limits+=(--cpus=8)
    [ "$mem" -le $((64 * 1024 * 1024 * 1024)) ] || limits+=(--memory=64g)
    if ! docker image inspect "$IMAGE" > /dev/null 2>&1; then
      echo "==> docker pull $IMAGE (about 4 GB the first time)"
      docker pull "${platform[@]}" "$IMAGE"
    fi
    if ! volume_exists; then
      docker volume create --label "$LABEL=$LABEL_VALUE" "$VOLUME" > /dev/null
      made_volume=1
    fi
    echo "==> docker run $NAME ($IMAGE) on 127.0.0.1:$PORT, volume $VOLUME"
    err="$(mktemp)"
    # The password goes in through the environment of the docker client, not through its arguments.
    if ! ROOT_PASSWORD="$SINGLESTORE_ADMIN_PASSWORD" docker run -d --name "$NAME" \
        --label "$LABEL=$LABEL_VALUE" \
        -e ROOT_PASSWORD -e ENABLE_STUDIO=0 \
        -p "127.0.0.1:$PORT:3306" \
        -v "$VOLUME:/data" \
        "${platform[@]}" "${limits[@]}" \
        "$IMAGE" > /dev/null 2> "$err"; then
      cat "$err" >&2
      # A container that was created but could not start keeps its name: take it away again.
      docker rm -f "$NAME" > /dev/null 2>&1 || true
      [ "$made_volume" = 0 ] || docker volume rm "$VOLUME" > /dev/null 2>&1 || true
      if grep -qiE 'address already in use|port is already allocated' "$err"; then
        rm -f "$err"
        die "port $PORT on 127.0.0.1 is in use (a SingleStore or MySQL of yours, most likely): set SINGLESTORE_PORT to a free port, say 13306"
      fi
      rm -f "$err"
      die "docker run failed (see above)"
    fi
    rm -f "$err"
  fi

  wait_until_answering
  echo "==> SingleStore $(ask 'select @@memsql_version') answers on 127.0.0.1:$PORT (container $NAME, volume $VOLUME)"
  printf 'export SINGLESTORE_CONTAINER=%s\n' "$NAME" >&3
  [ "$PORT" = 3306 ] || printf 'export SINGLESTORE_PORT=%s\n' "$PORT" >&3
}

cmd_down() {
  refuse_foreign container
  refuse_foreign volume
  local removed=0
  if container_exists; then
    echo "remove container $NAME"
    docker rm -f "$NAME" > /dev/null
    removed=1
  fi
  if volume_exists; then
    echo "remove volume $VOLUME"
    docker volume rm "$VOLUME" > /dev/null
    removed=1
  fi
  [ "$removed" = 1 ] || echo "nothing to remove: no container $NAME, no volume $VOLUME"
}

cmd_status() {
  local here mine detail
  if container_exists; then
    here="$(docker container inspect -f '{{.State.Status}}' "$NAME")"
    container_mine && mine="created by this script" || mine="NOT created by this script"
    detail="$(published_port | sed 's/.\{1,\}/127.0.0.1:&, /')$(docker container inspect -f '{{.Config.Image}}' "$NAME")"
  else
    here=absent mine="" detail=""
  fi
  printf '%-9s %-25s %-8s %s%s\n' container "$NAME" "$here" "$mine" "${detail:+ ($detail)}"
  if volume_exists; then
    volume_mine && mine="created by this script" || mine="NOT created by this script"
    printf '%-9s %-25s %-8s %s\n' volume "$VOLUME" exists "$mine"
  else
    printf '%-9s %-25s %-8s\n' volume "$VOLUME" absent
  fi
  if container_exists && container_mine && [ "$here" = running ]; then
    if [ -z "${SINGLESTORE_ADMIN_PASSWORD:-}" ]; then
      echo "answers: not checked (SINGLESTORE_ADMIN_PASSWORD is not set); docker health: $(docker container inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{end}}' "$NAME")"
    elif [ "$(ask 'select 1')" = 1 ]; then
      echo "answers: yes, SingleStore $(ask 'select @@memsql_version')"
    else
      echo "answers: no"
    fi
  fi
}

case "${1:-}" in
  up) cmd_up ;;
  down) cmd_down ;;
  status) cmd_status ;;
  -h|--help|"") sed -n '2,23p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' ;;
  *) die "unknown command: $1 (see --help)" ;;
esac
