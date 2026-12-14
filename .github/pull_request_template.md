## What and why

<!-- One or two sentences. Link the issue, for example "Fixes #123". -->

## Checklist

- [ ] `cd server && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && env -u TMPDIR DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true cargo test --workspace`
- [ ] `server/scripts/quality-gate.sh` passes; a line of `server/quality-baseline.txt` that appears or grows is explained in the description
- [ ] `cd extension && npm run build && npx tsc --noEmit && npm test`, when the extension changed
- [ ] Goldens changed only on purpose, and the description says why
- [ ] `CHANGELOG.md` has a line when users will notice the change
- [ ] Every commit is signed off (`git commit -s`): by that you certify the [Developer Certificate of Origin](https://developercertificate.org/)
