#!/usr/bin/env python3
"""Writes THIRD-PARTY-NOTICES.txt: the licence of every Rust crate that the dbt-s2 server links
(normal and build dependencies for x86_64-unknown-linux-gnu, never dev dependencies), with the
licence texts found in the crates' own sources (the cargo registry and git checkouts), each
distinct text once. The crate list comes from `cargo metadata --locked`. Standard library only.

    scripts/third-party-notices.py            write THIRD-PARTY-NOTICES.txt at the repository root
    scripts/third-party-notices.py --check    fail if that file is not what this would write
"""
import hashlib
import json
import os
import re
import subprocess
import sys
import textwrap
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "THIRD-PARTY-NOTICES.txt"
PLATFORM = "x86_64-unknown-linux-gnu"
ROOT_CRATE = "dbt-s2"
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|unlicense|notice)", re.IGNORECASE)
CHECKOUT_ROOT = re.compile(r"^(.*/git/checkouts/[^/]+/[^/]+)/")
# Crates whose manifest declares no licence, with the licence at the root of their repository
# (astral-sh/ruff is MIT; the dbt fork is Apache-2.0). The list says that it is the repository's.
REPOSITORY_LICENCE = {
    "minijinja-typecheck-builtins": "Apache-2.0",
    "ruff_text_size": "MIT",
}

HEADER = """\
THIRD-PARTY NOTICES

dbt S2 (the Visual Studio Code extension and its language server, dbt-s2) is built from its own
code and the Rust crates listed below. Each crate is used under the licence its manifest declares;
where the manifest offers a choice ("OR"), under any one of them, and where it declares none,
under the licence of the crate's repository, as the list says. The text of every distinct licence
file found in those crates follows the list, with the crates it came from.

The source of each crate is at the address given for it in the list. This includes the crates
under the Mozilla Public License 2.0.

The SingleStore ADBC driver is not a Rust crate and is not part of this file. It is downloaded
when it is first needed; the licence texts of everything built into it are in the file
LICENSES.txt next to the library, and in the release asset driver-LICENSES-linux-x64.txt.gz.
"""


def cargo_metadata():
    env = os.environ.copy()
    env.setdefault("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
    try:
        out = subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", PLATFORM],
            cwd=REPO / "server", env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
    except FileNotFoundError:
        sys.exit("cargo is needed and is not on PATH")
    if out.returncode != 0:
        sys.exit(out.stderr)
    return json.loads(out.stdout)


def linked_crates(meta):
    """The packages from a registry or git that the root crate links, as {id: package}."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(i for i, p in packages.items() if p["name"] == ROOT_CRATE)
    seen, stack = {root}, [root]
    while stack:
        for dep in nodes[stack.pop()]["deps"]:
            if all(k["kind"] == "dev" for k in dep["dep_kinds"]) or dep["pkg"] in seen:
                continue
            seen.add(dep["pkg"])
            stack.append(dep["pkg"])
    return {i: packages[i] for i in seen if packages[i]["source"] is not None}


def licence_files(package):
    """Licence files of a crate: its own directory, else (git) the nearest directory above it."""
    crate_dir = Path(package["manifest_path"]).parent
    if not crate_dir.is_dir():
        sys.exit(f"{package['name']} {package['version']}: no source at {crate_dir}")
    stop = None
    if (match := CHECKOUT_ROOT.match(str(crate_dir) + "/")) is not None:
        stop = Path(match.group(1))
    here = crate_dir
    while True:
        found = []
        for entry in sorted(here.iterdir()):
            if entry.is_file() and LICENCE_FILE.match(entry.name):
                found.append(entry)
            elif entry.is_dir() and entry.name.upper() in ("LICENSES", "LICENCES"):
                found.extend(f for f in sorted(entry.iterdir()) if f.is_file())
        if found or stop is None or here == stop:
            return found
        here = here.parent


def read_text(path):
    lines = path.read_bytes().decode("utf-8", errors="replace").replace("\r\n", "\n").split("\n")
    return "\n".join(line.rstrip() for line in lines).strip("\n")


def wrapped(prefix, items):
    return textwrap.fill(", ".join(items), width=100, initial_indent=prefix, subsequent_indent=" " * len(prefix),
                         break_on_hyphens=False, break_long_words=False)


def where(package):
    source = package["source"]
    if source.startswith("registry+"):
        return f"https://crates.io/crates/{package['name']}/{package['version']}"
    url, _, rev = source.removeprefix("git+").partition("#")
    return f"{url.split('?')[0]} at {rev[:12]}"


def render(crates):
    rule = "=" * 100
    ordered = sorted(crates.values(), key=lambda p: (p["name"], p["version"]))
    texts, without = {}, []
    for package in ordered:
        label = f"{package['name']} {package['version']}"
        files = licence_files(package)
        if not files:
            without.append(package)
        for text in sorted({read_text(f) for f in files}):
            texts.setdefault(text, []).append(label)

    out = [HEADER, f"RUST CRATES ({len(ordered)})\n"]
    for p in ordered:
        out.append(f"{p['name']} {p['version']}")
        if p["license"]:
            out.append(f"    licence: {p['license']}")
        elif p["name"] in REPOSITORY_LICENCE:
            out.append(f"    licence: {REPOSITORY_LICENCE[p['name']]} (the manifest declares none; the licence of its repository)")
        else:
            out.append("    licence: (none declared in the manifest)")
        out.append(f"    source:  {where(p)}")
        if p["repository"]:
            out.append(f"    repository: {p['repository']}")
    if without:
        out += ["", rule, "CRATES WHOSE SOURCE CARRIES NO LICENCE FILE", rule, "",
                "Their manifests declare the licences listed above; no text of them was found in the source.", ""]
        out.append(wrapped("", [f"{p['name']} {p['version']}" for p in without]))
    out += ["", rule, f"LICENCE TEXTS ({len(texts)})", rule]
    groups = sorted(texts.items(), key=lambda item: item[1][0])
    for number, (text, labels) in enumerate(groups, 1):
        digest = hashlib.sha256(text.encode()).hexdigest()[:12]
        out += ["", "-" * 100, f"Text {number} (sha256 {digest}), as found in:", wrapped("  ", sorted(set(labels))), "-" * 100, "", text]
    return "\n".join(out) + "\n", len(ordered), len(texts), without


def main():
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] not in ([], ["--check"]):
        sys.exit(__doc__)
    notices, crates, texts, without = render(linked_crates(cargo_metadata()))
    if without:
        print(f"{len(without)} crates carry no licence file in their source; THIRD-PARTY-NOTICES.txt lists them", file=sys.stderr)
    if check:
        if not OUT.is_file() or OUT.read_text(encoding="utf-8") != notices:
            sys.exit(f"{OUT.name} is not current: run scripts/third-party-notices.py")
        print(f"{OUT.name} is current ({crates} crates, {texts} distinct licence texts)")
        return
    OUT.write_text(notices, encoding="utf-8")
    print(f"==> {OUT}: {crates} crates, {texts} distinct licence texts, {len(notices.splitlines())} lines")


if __name__ == "__main__":
    os.chdir(REPO)
    main()
