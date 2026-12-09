---
name: release
description: >-
  Releases and pre-releases cadx across crates.io, npm, PyPI, and GitHub Releases.
  Use when the user asks to cut, prepare, bump, tag, or publish a release candidate (rc),
  alpha/beta pre-release, or stable release of cadx.
---

# cadx Release & Pre-Release Procedure

Use this skill to cut any `cadx` release (`vX.Y.Z`) or pre-release (`vX.Y.Z-rc.N`, `vX.Y.Z-beta.N`, `vX.Y.Z-alpha.N`) cleanly across **crates.io**, **npm**, **PyPI**, and **GitHub Releases**.

## Versioning Rules

| Channel | Tag (`git tag`) | Rust / npm SemVer | Python PEP 440 | npm dist-tag | GitHub Release |
|---|---|---|---|---|---|
| Alpha | `vX.Y.Z-alpha.N` | `X.Y.Z-alpha.N` | `X.Y.ZaN` | `alpha` | Prerelease |
| Beta | `vX.Y.Z-beta.N` | `X.Y.Z-beta.N` | `X.Y.ZbN` | `beta` | Prerelease |
| RC | `vX.Y.Z-rc.N` | `X.Y.Z-rc.N` | `X.Y.ZrcN` | `rc` | Prerelease |
| Stable | `vX.Y.Z` | `X.Y.Z` | `X.Y.Z` | `latest` | Latest Release |

Crates published to crates.io in topological order:
1. `cadx-core`
2. `cadx-dxf`
3. `cadx-dwg`
4. `cadx-plot`
5. `cadx`
6. `cadx-cli`

(`cadx-wasm`, `cadx-napi`, `cadx-ffi`, and `cadx-py` set `publish = false` for crates.io and ship via npm, GitHub Releases, and PyPI.)

## Steps

### 1. Pre-flight Checks (on clean `main`)
1. Confirm you are on `main`, synced with `origin/main`, and zero `.pdf` files are tracked:
   ```sh
   git status -sb
   git ls-files "*.pdf"
   ```
   Abort immediately if any `.pdf` appears in `git ls-files "*.pdf"` or `.gitignore`.
2. Confirm GitHub Actions publish secrets exist on `owallzz/cadx` (`CARGO_REGISTRY_TOKEN`, `NPM_TOKEN`, `PYPI_API_TOKEN`):
   ```sh
   gh secret list -R owallzz/cadx
   ```
3. Run workspace verification:
   ```sh
   cargo test --workspace --locked
   cargo clippy --workspace --all-targets -- -D warnings
   cargo check -p cadx-plot -p cadx-wasm --target wasm32-unknown-unknown
   ```

### 2. Bump Version Across Manifests & Lockfiles
1. Run [bump-version.mjs](./scripts/bump-version.mjs) with the target SemVer version (without leading `v`):
   ```sh
   bun .agents/skills/release/scripts/bump-version.mjs 0.1.0-rc.1
   ```
2. Refresh both lockfiles so `--locked` succeeds cleanly in CI:
   ```sh
   cargo update --workspace
   cargo metadata --manifest-path crates/cadx-py/Cargo.toml --format-version 1 > NUL   # /dev/null on Unix
   ```
3. Verify `cargo package --list --allow-dirty -p cadx-core` (confirm zero unexpected binaries or `.pdf` files are packaged).

### 3. Update Changelog
Update [CHANGELOG.md](../../../CHANGELOG.md):
- Rename `## [Unreleased]` notes into `## [X.Y.Z-rc.N] - YYYY-MM-DD` (or `## [X.Y.Z] - YYYY-MM-DD`) and keep a fresh empty `## [Unreleased]` header above it.

### 4. Local Validation Before Tagging
Verify TypeScript SDK tests and build cleanly after the version bump:
```sh
cd packages/cadx-ts
bun run build
bun run typecheck
bun test
```

### 5. Commit, Tag, and Trigger Release Workflow
1. Stage only explicit release-related files (never blindly `git add -A` if untracked local scratch/reference files exist):
   ```sh
   git add Cargo.toml Cargo.lock CHANGELOG.md packages/cadx-ts/package.json crates/cadx-py/Cargo.toml crates/cadx-py/Cargo.lock crates/cadx-py/pyproject.toml
   git diff --cached --name-only
   ```
2. Commit and push an annotated tag:
   ```sh
   git commit -m "chore(release): prepare v0.1.0-rc.1"
   git tag -a v0.1.0-rc.1 -m "Release v0.1.0-rc.1"
   git push origin main
   git push origin v0.1.0-rc.1
   ```

### 6. Monitor `.github/workflows/release.yml`
Watch the workflow triggered by the tag:
```sh
gh run list -R owallzz/cadx --workflow release.yml --limit 5
gh run watch <run-id> -R owallzz/cadx
```
Note: On the **first-ever publication** of the 6 `cadx*` crates, crates.io allows a burst of 5 new crates and then enforces a ~10-minute cooldown before crate #6 (`cadx-cli`). The `publish-crates` job automatically sleeps `120s` per HTTP `429` retry (up to 45m timeout) and polls the sparse index before proceeding, so let it finish without cancelling.

If any job fails:
- Inspect logs via `gh run view <run-id> -R owallzz/cadx --log-failed`.
- Fix the issue on `main`. All publish steps check existing versions and skip already-uploaded artifacts idempotently.
- If some registries already published this version, **do not move the tag** (published crates/wheels are immutable and must keep matching the tagged source). Wait for the original run to finish, then re-run from `main` with the same tag via manual dispatch; already-published registries are skipped:
  ```sh
  gh workflow run release.yml -R owallzz/cadx --ref main -f tag=vX.Y.Z-rc.N
  ```
- If the fix changes library code (not just packaging/CI metadata), cut the next rc/patch version instead.

### 7. Verify Live Registry Publication
1. **crates.io**: check `cadx-core`, `cadx-dxf`, `cadx-dwg`, `cadx-plot`, `cadx`, `cadx-cli` via `https://crates.io/api/v1/crates/<name>`.
2. **npm**: `npm view @owallzz/cadx versions --json` and `npm view @owallzz/cadx dist-tags --json` (the npm package is scoped to the `owallzz` org; the unscoped name `cadx` was rejected by npm).
3. **PyPI**: `https://pypi.org/pypi/cadx/json` (verify wheel uploads for Linux, macOS, and Windows).
4. **GitHub Release**: `gh release view v0.1.0-rc.1 -R owallzz/cadx` (confirm `isPrerelease` matches channel and `cadx-*` CLI + `cadx-ffi-*` archives + `SHA256SUMS.txt` are attached).

### 8. Optional Post-First-Release Hardening
Once version `0.1.0-rc.1` (or `0.1.0`) exists on crates.io, npm, and PyPI, you may configure OIDC Trusted Publishing for `.github/workflows/release.yml` (`owallzz/cadx`) on each registry and replace long-lived tokens.
