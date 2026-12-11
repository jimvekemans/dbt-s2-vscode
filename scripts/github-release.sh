#!/usr/bin/env bash
# The GitHub release v<version> of the public repository, with the files scripts/release-assets.sh
# wrote to dist/release/v<version>/. gh needs a login (or GH_TOKEN) that may write to that repository.
#   scripts/github-release.sh check <version>               before the build: gh works, the repository can
#                                                           take a release, v<version> is not there yet
#   scripts/github-release.sh create <version> [--publish]  create it (a draft unless --publish), then check
#                                                           that every asset downloads with the right sha256
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SLUG="jimvekemans/dbt-s2"
usage() { echo "usage: $0 check <version> | create <version> [--publish]" >&2; exit 2; }

COMMAND="${1:-}"
VERSION="${2:-}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
shift 2
PUBLISH=false
if [ "$COMMAND" = create ] && [ "${1:-}" = --publish ]; then PUBLISH=true; shift; fi
[ $# -eq 0 ] || usage

for tool in gh jq sha256sum curl; do
  command -v "$tool" > /dev/null || { echo "$tool is needed and is not on PATH" >&2; exit 1; }
done
TAG="v$VERSION"
OUT="$REPO/dist/release/$TAG"

# The CHANGELOG section of the version, the text of the release.
notes="$(mktemp)"
check="$(mktemp -d)"
trap 'rm -rf "$notes" "$check"' EXIT
awk -v heading="## $VERSION" '$0 == heading { on = 1; next } /^## / { on = 0 } on' "$REPO/CHANGELOG.md" > "$notes"
[ -n "$(tr -d '[:space:]' < "$notes")" ] || { echo "CHANGELOG.md has no text under \"## $VERSION\"" >&2; exit 1; }

case "$COMMAND" in
  check)
    gh auth status > /dev/null 2>&1 || { echo "gh is not signed in: gh auth login (or set GH_TOKEN)" >&2; exit 1; }
    [ -n "$(gh repo view "$SLUG" --json defaultBranchRef --jq .defaultBranchRef.name)" ] \
      || { echo "$SLUG has no commit yet: push docs/releases-repo/README.md to it as README.md first" >&2; exit 1; }
    if gh release view "$TAG" --repo "$SLUG" > /dev/null 2>&1; then
      echo "$SLUG already has a release $TAG; if it is a draft you want to redo: gh release delete $TAG --repo $SLUG" >&2
      exit 1
    fi
    echo "$SLUG can take release $TAG"
    ;;
  create)
    [ -d "$OUT" ] || { echo "Missing release assets directory: $OUT. Run scripts/release-assets.sh $VERSION first." >&2; exit 1; }
    [ -s "$REPO/extension/binaries.json" ] || { echo "Missing: $REPO/extension/binaries.json. Run scripts/release-assets.sh $VERSION first." >&2; exit 1; }
    echo "==> GitHub release $TAG in $SLUG ($("$PUBLISH" && echo published || echo draft))"
    flags=(--repo "$SLUG" --title "dbt S2 $VERSION" --notes-file "$notes")
    "$PUBLISH" || flags+=(--draft)
    gh release create "$TAG" "${flags[@]}" "$OUT"/*

    echo "==> check: every asset downloads with the sha256 it should have"
    gh release download "$TAG" --repo "$SLUG" --dir "$check"
    [ "$(cd "$check" && ls -1 | LC_ALL=C sort)" = "$(cd "$OUT" && ls -1 | LC_ALL=C sort)" ] || { echo "the release holds other files than $OUT" >&2; exit 1; }
    (cd "$check" && sha256sum --check --strict SHA256SUMS.txt)
    for kind in server driver driverLicenses; do
      read -r file sha256Gz < <(jq -r ".targets[\"linux-x64\"].$kind | [.file, .sha256Gz] | @tsv" "$REPO/extension/binaries.json")
      [ "$(sha256sum "$check/$file" | cut -d' ' -f1)" = "$sha256Gz" ] || { echo "$file: downloaded sha256 is not the one in binaries.json" >&2; exit 1; }
    done
    if "$PUBLISH"; then
      base="$(jq -r .baseUrl "$REPO/extension/binaries.json")"
      for path in "$OUT"/*; do
        file="$(basename "$path")"
        [ "$(curl -fsSL "$base/$TAG/$file" | sha256sum | cut -d' ' -f1)" = "$(sha256sum "$path" | cut -d' ' -f1)" ] \
          || { echo "$base/$TAG/$file does not download as it was uploaded" >&2; exit 1; }
      done
      echo "the public URLs under $base/$TAG serve the same bytes"
    else
      echo "a draft has no public URLs yet; checked through gh"
    fi
    ;;
  *) usage ;;
esac
