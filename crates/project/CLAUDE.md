# V2 project

Start at [Core V2](../../docs/architecture/README.md) and follow the current slice
in [the roadmap](../../plans/ROADMAP.md) to the applicable specification.

Check the root serialized contract and format policy (ADR-0121) before editing
readers or writers. When a schema change breaks older `.ptz.zip` files, bump the
archive version and update bundled songs, fixtures, `perty-render`, `perty-files`
and Studio in the same change. Run the tests of those crates that cover the change.
