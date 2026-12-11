#!/usr/bin/env bash
# The version of the extension, of the server workspace and of the release must be one, and
# CHANGELOG.md must have its section. Prints the version.
#   scripts/check-versions.sh [<version>]     without an argument, the extension's version is the one
set -euo pipefail

[ $# -le 1 ] || { echo "usage: $0 [<version>]" >&2; exit 2; }
command -v jq >/dev/null || { echo "jq is needed and is not on PATH" >&2; exit 1; }

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
extension="$(jq -r .version "$REPO/extension/package.json")"
server="$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$REPO/server/Cargo.toml")"
version="${1:-$extension}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "\"$version\" is not a version like 0.9.1" >&2; exit 1; }
[ "$extension" = "$version" ] && [ "$server" = "$version" ] \
  || { echo "versions differ: release $version, extension/package.json $extension, server/Cargo.toml $server" >&2; exit 1; }
grep -qx "## $version" "$REPO/CHANGELOG.md" || { echo "CHANGELOG.md has no section \"## $version\"" >&2; exit 1; }
echo "$version"
