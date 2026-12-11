# Security policy

dbt S2 starts programs on your machine (the language server, and dbt when you run a model) and can open
read-only connections to a SingleStore warehouse, so a vulnerability can matter. Please report one
privately, not in a public issue.

## Reporting

Use GitHub's private vulnerability reporting:
<https://github.com/jimvekemans/dbt-s2-vscode/security/advisories/new>.

Say which version of the extension you run (the Extensions view shows it) and, if you know it, which
server version; what you did and what you saw. Leave out passwords, tokens and customer data. This is a
one-person project: I read reports as they come in and will tell you what I can do and when.

## In scope

- the extension and the language server `dbt-s2`;
- how they download, check and start the server and the SingleStore driver (the checksums are in
  `binaries.json`);
- how live mode keeps to read-only statements and keeps credentials out of logs and files.

A problem in a dependency is best reported to that dependency; tell me too when dbt S2 is affected.

## Supported versions

The latest release, on the Marketplace and at <https://github.com/jimvekemans/dbt-s2/releases>.
