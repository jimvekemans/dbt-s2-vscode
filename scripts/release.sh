#!/usr/bin/env bash
# Release v<version> of dbt S2, from this machine:
#   scripts/release.sh <version> [--publish] [--allow-dirty]
# Builds the server and the driver, writes the release assets, creates the GitHub release of the
# public repository with them (a draft unless --publish), checks that every asset downloads with
# the sha256 that binaries.json names, and cuts the thin package. It prints the commands that
# publish; it never publishes to the Marketplace itself.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SLUG="jimvekemans/dbt-s2"
usage() { echo "usage: $0 <version> [--publish] [--allow-dirty]" >&2; exit 2; }

VERSION="${1:-}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
shift
PUBLISH=false
DIRTY=false
for arg in "$@"; do
  case "$arg" in
    --publish) PUBLISH=true ;;
    --allow-dirty) DIRTY=true ;;
    *) usage ;;
  esac
done
TAG="v$VERSION"
OUT="$REPO/dist/release/$TAG"
VSIX="$REPO/extension/dbt-s2-linux-x64-$VERSION.vsix"
cd "$REPO"

echo "==> checks before anything is built"
for tool in gh jq docker node npx git; do
  command -v "$tool" > /dev/null || { echo "$tool is needed and is not on PATH" >&2; exit 1; }
done
gh auth status > /dev/null 2>&1 || { echo "gh is not signed in: gh auth login" >&2; exit 1; }
"$DIRTY" || git diff --quiet HEAD || { echo "tracked files have uncommitted changes; commit them, or pass --allow-dirty" >&2; exit 1; }
extension="$(jq -r .version extension/package.json)"
server="$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' server/Cargo.toml)"
[ "$extension" = "$VERSION" ] && [ "$server" = "$VERSION" ] \
  || { echo "versions differ: asked for $VERSION, extension/package.json says $extension, server/Cargo.toml says $server" >&2; exit 1; }
notes="$(mktemp)"
check="$(mktemp -d)"
trap 'rm -rf "$notes" "$check"' EXIT
awk -v heading="## $VERSION" '$0 == heading { on = 1; next } /^## / { on = 0 } on' CHANGELOG.md > "$notes"
[ -n "$(tr -d '[:space:]' < "$notes")" ] || { echo "CHANGELOG.md has no section \"## $VERSION\"" >&2; exit 1; }
[ -n "$(gh repo view "$SLUG" --json defaultBranchRef --jq .defaultBranchRef.name)" ] \
  || { echo "$SLUG has no commit yet: push docs/releases-repo/README.md to it as README.md first" >&2; exit 1; }
if gh release view "$TAG" --repo "$SLUG" > /dev/null 2>&1; then
  echo "$SLUG already has a release $TAG; delete it first if it is a draft you want to redo: gh release delete $TAG --repo $SLUG" >&2
  exit 1
fi
scripts/third-party-notices.py --check

echo "==> build"
scripts/build-server.sh
scripts/build-driver.sh
scripts/release-assets.sh "$VERSION"

echo "==> GitHub release $TAG in $SLUG ($("$PUBLISH" && echo published || echo draft))"
assets=("$OUT"/*)
flags=(--repo "$SLUG" --title "dbt S2 $VERSION" --notes-file "$notes")
"$PUBLISH" || flags+=(--draft)
url="$(gh release create "$TAG" "${flags[@]}" "${assets[@]}")"
echo "$url"

echo "==> check: every asset downloads with the sha256 it should have"
gh release download "$TAG" --repo "$SLUG" --dir "$check"
[ "$(cd "$check" && ls | sort)" = "$(cd "$OUT" && ls | sort)" ] || { echo "the release holds other files than $OUT" >&2; exit 1; }
(cd "$check" && sha256sum --check --strict SHA256SUMS.txt)
for kind in server driver driverLicenses; do
  read -r file sha256Gz < <(jq -r ".targets[\"linux-x64\"].$kind | [.file, .sha256Gz] | @tsv" extension/binaries.json)
  [ "$(sha256sum "$check/$file" | cut -d' ' -f1)" = "$sha256Gz" ] || { echo "$file: downloaded sha256 is not the one in binaries.json" >&2; exit 1; }
done
if "$PUBLISH"; then
  base="$(jq -r .baseUrl extension/binaries.json)"
  for path in "$OUT"/*; do
    file="$(basename "$path")"
    got="$(curl -fsSL "$base/$TAG/$file" | sha256sum | cut -d' ' -f1)"
    [ "$got" = "$(sha256sum "$OUT/$file" | cut -d' ' -f1)" ] || { echo "$base/$TAG/$file does not download as it was uploaded" >&2; exit 1; }
  done
  echo "the public URLs under $base/$TAG serve the same bytes"
else
  echo "a draft has no public URLs yet; checked through gh"
fi

echo "==> thin package"
scripts/package.sh --mode thin

echo
echo "Done. Nothing is on the Marketplace. To publish:"
step=1
if ! "$PUBLISH"; then
  echo "  $step. gh release edit $TAG --repo $SLUG --draft=false     (the extension downloads from the release, so this comes first)"
  step=2
fi
echo "  $step. (cd $REPO/extension && npx --no-install vsce publish --packagePath $VSIX)"
