# Development

## Toolchain

The version and components are pinned in `rust-toolchain.toml`, `rustup` installs them on first use.

## Checks

The CI runs these, run them before pushing.

```
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/check-ingest-deps.sh
scripts/check-headers.sh
```

With the tools installed: `cargo deny check` (advisories, licenses, sources), `shellcheck scripts/*.sh`, `actionlint` and
`hadolint Dockerfile`.

On Windows, shutdown listens to Ctrl+C and Ctrl+Break instead of `SIGTERM` and `SIGINT` (`crates/http/src/serve.rs`).
The Hub is deployed on Linux only.

## Lints

Set in the root `Cargo.toml` and inherited by every crate (`[lints] workspace = true`). Among others: `unsafe` is
forbidden, `unwrap`, `expect` and `panic!` are denied outside tests, and so is printing (logs go through `tracing`).
An exception is an `#[allow]` next to the code, with its reason.

## Tests

No test calls a real external service: providers have fakes or are pointed at a local server.

The database tests are skipped unless `TEST_DATABASE_URL` points to a throwaway PostgreSQL database, **whose tables they
empty**.

Ported behaviour is replayed against recorded cases, each [module document](architecture.md#modules) says how.

## File header

Every `.rs`, `.mjs`, `.sh`, `.sql` file and the `Dockerfile` start with it, `scripts/check-headers.sh` checks. In Rust it
comes before the module documentation. Files of `crates/features/tweet-watch/rules/` have none: their content is sent to the LLM.

```
// Osthelia-Hub — <path without crates/, src/ and extension>
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub
```

## Adding things

* A capability: a crate under `crates/features/`, wired into `hub` or `ingest` with its health, and documented in
  `docs/modules/`.
* An external service: a crate under `crates/providers/` with its trait and fake.
* A schema change: a new file in `migrations/`. A migration is never edited once applied anywhere: SQLx refuses to start
  on a changed checksum, and the CI, which starts from an empty database, does not see it.
