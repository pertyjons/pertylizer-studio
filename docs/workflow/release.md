# Creating a new version

1. **Document every commit since the previous version.** The boundary is the
   most recent release commit, not a tag. Enumerate the range with:
   ```bash
   git log "$(git log --grep='^Release v' --format=%H -n 1)"..HEAD --oneline
   ```
   Fold every listed commit into the new history entry; no commit may be omitted.
2. Add the newest entry at the top of `docs/history.md` as
   `## [x.y.z] - YYYY-MM-DD`.
3. Review `plans/TODO.md` and mark completed tasks.
4. Update `crates/pertylizer/Cargo.toml`, then run `cargo build --workspace` so
   `Cargo.lock` is synchronized.
5. If dependencies changed since the last release, regenerate attribution:
   ```bash
   cargo about generate --manifest-path crates/pertylizer/Cargo.toml \
     about.hbs -o THIRD-PARTY-LICENSES.md
   ```
   This requires `cargo-about` (`cargo install cargo-about --locked --features
   cli`). If generation rejects a license, add it to `about.toml` only after
   confirming it is redistributable. Commit the regenerated file.
6. Follow the full commit workflow and commit on `main` as
   `Release vX.Y.Z: <summary>`.
7. Verify that the Cargo version and `docs/history.md` section both equal the tag
   version. Create the tag and atomically push `main` and the tag:
   ```bash
   git tag vX.Y.Z
   git push --atomic origin main vX.Y.Z
   ```

Pushing a `v*` tag is the only release trigger in
`.github/workflows/build.yml`; ordinary commits and manual dispatch do not start
a release. The tag name is the release version's source of truth
(`v0.313.0` becomes `0.313.0`), and the workflow extracts release notes from the
matching `docs/history.md` section. The tag must therefore point at a commit
that already contains both the matching Cargo version and history entry.

## `docs/history.md` style

Keep each fix or change description to one or two sentences: what was broken or
added, followed by the essence of the fix. Do not include multi-paragraph design
rationale or test-list enumerations; the commit and code carry the detail.
