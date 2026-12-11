#!/usr/bin/env bash
# Every git revision of one of our forks that server/Cargo.lock builds from is the target of a tag on
# that fork. A branch that is rebased or deleted would otherwise orphan the revision, and every release
# that pins it would stop building from a fresh clone (the dbt fork was rebased once already).
#   scripts/check-pins.sh           exit 1 when a pinned revision has no tag, or a fork cannot be reached
#   scripts/check-pins.sh --warn    print the same findings and exit 0 (for CI)
# CARGO_LOCK names another lock file to check, for example one taken from an older release tag.
# To fix a finding, tag the revision on its fork as dbt-s2/v<version>, <version> being the newest release
# that pins it (the line printed for the finding is the command):
#   gh api repos/jimvekemans/<fork>/git/refs -f ref=refs/tags/dbt-s2/v<version> -f sha=<revision>
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOCK="${CARGO_LOCK:-$REPO/server/Cargo.lock}"
usage() { echo "usage: $0 [--warn]" >&2; exit 2; }

WARN=false
[ $# -le 1 ] || usage
case "${1:-}" in
  "") ;;
  --warn) WARN=true ;;
  *) usage ;;
esac

command -v git > /dev/null || { echo "git is needed and is not on PATH" >&2; exit 1; }
[ -r "$LOCK" ] || { echo "Missing: $LOCK" >&2; exit 1; }
export GIT_TERMINAL_PROMPT=0

# One "<owner>/<name> <revision>" line for each revision of one of our forks that the lock file builds from.
pins="$(grep -o -E 'git\+https://github\.com/jimvekemans/[^"?#]+(\?[^"#]*)?#[0-9a-f]{40}' "$LOCK" \
  | sed -E 's|^git\+https://github\.com/([^?#]+)(\?[^#]*)?#([0-9a-f]{40})$|\1 \3|' | sort -u || true)"
[ -n "$pins" ] || { echo "no jimvekemans/* git sources in $LOCK"; exit 0; }

problems=0
while read -r slug rev; do
  if ! tags="$(git ls-remote --tags "https://github.com/$slug" 2> /dev/null)"; then
    echo "CANNOT REACH  $slug (git ls-remote failed)"
    problems=$((problems + 1))
    continue
  fi
  # A lightweight tag lists the revision itself; an annotated tag lists it on its peeled "^{}" line.
  tag="$(awk -v rev="$rev" '$1 == rev { sub("^refs/tags/", "", $2); sub(/\^\{\}$/, "", $2); print $2; exit }' <<< "$tags")"
  if [ -n "$tag" ]; then
    printf 'ok            %s %.8s  tag %s\n' "$slug" "$rev" "$tag"
  else
    printf 'NO TAG        %s %.8s  gh api repos/%s/git/refs -f ref=refs/tags/dbt-s2/v<version> -f sha=%s\n' "$slug" "$rev" "$slug" "$rev"
    problems=$((problems + 1))
  fi
done <<< "$pins"

if [ "$problems" -gt 0 ]; then
  echo "$problems pinned revision(s) without a tag: a rebase of the fork's branch would orphan them" >&2
  "$WARN" || exit 1
fi
