# dbt S2

dbt S2 is a Visual Studio Code extension for dbt v2 projects on SingleStore.

- Column-level lineage inside the editor: jump from a column to where it comes from, list where it is used, and see what a change would reach.
- It works offline. A language server written in Rust compiles the project and parses every model with a SingleStore SQL parser, so errors appear while you type.
- Completion, cards under the mouse, and lints for what a build only tells you later, such as key settings SingleStore refuses.
- *Refactor File* writes a model in your project's house style, every change proven before it is offered, with rules of your own written as SQL patterns, no code; a *Modified* tab lists what changed since a checkpoint and runs it.
- A *Documentation* tab where the descriptions of a model and its columns are written, a *Sources* tab that declares the tables a project reads and never declared, showing the YAML it writes, and a command that writes hand-written table names as `ref()` and `source()`.
- An opt-in, read-only live mode reads the warehouse's real columns, previews rows, and asks SingleStore whether it accepts a model's SQL.
- Linux on x86-64 (glibc 2.34 or newer), also in dev containers, WSL and Remote-SSH from a desktop of any system.

The source is at <https://github.com/jimvekemans/dbt-s2-vscode>, under the Apache License 2.0. This repository holds the release assets that the extension downloads.

## Install

Install it from the Visual Studio Code Marketplace: search for *dbt S2* in the Extensions view, or run

```sh
code --install-extension jimvekemans.dbt-s2
```

If you installed an earlier build as `dbt-s2.dbt-s2`, uninstall that one first.

The extension is small. The language server and the SingleStore driver it needs are not in it: it downloads them from this repository's releases the first time they are needed (the server when it starts, the driver when you first go live, after you agree to it), and keeps them in the extension's own storage. The setting `dbtS2.server.autoDownload` turns the download off, and `dbtS2.server.downloadBaseUrl` points it at a mirror.

## Release assets

Release `v<version>` holds four files:

| File | What it is |
| --- | --- |
| `dbt-s2-linux-x64.gz` | the language server, Linux x86-64 (glibc 2.34+) |
| `libadbc_driver_singlestore-linux-x64.so.gz` | the SingleStore driver, built from [singlestore-labs/singlestore-adbc-connector](https://github.com/singlestore-labs/singlestore-adbc-connector) at a pinned commit with one change (it keeps no idle connections), stated in the licence file |
| `driver-LICENSES-linux-x64.txt.gz` | the licence texts of everything built into that driver, and the text of that change |
| `SHA256SUMS.txt` | the sha256 of the three files above |

The extension does not trust this page for the checksums. The version of the extension you installed carries, in `binaries.json`, the file names, the sha256 of each download and of the file it unpacks to, and its size. The extension checks the download against it, unpacks to a temporary file, checks the result, and only then puts it in place; a file that does not match is discarded. A download is never handed on from https to plain http, and a stream that runs past twice the length of the file is refused.

To check a release by hand:

```sh
sha256sum --check SHA256SUMS.txt
gunzip -k dbt-s2-linux-x64.gz
```

The licence of dbt S2 is the Apache License 2.0 (`LICENSE.txt`), and the notices of the third-party components are in `THIRD-PARTY-NOTICES.txt`; both are inside the extension and in the source repository. dbt S2 is an independent project, not affiliated with or endorsed by dbt Labs or SingleStore.

## Issues

Report a problem or ask for something at <https://github.com/jimvekemans/dbt-s2-vscode/issues>. Say the extension version, what you did and what you saw, and attach the log from the status bar menu when it is about a failure. Leave out passwords and tokens. A security problem goes to the source repository's private vulnerability reporting, not to an issue: see its `SECURITY.md`.
