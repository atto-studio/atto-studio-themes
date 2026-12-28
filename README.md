# atto-studio-themes

Community themes for [Atto Studio](https://github.com/atto-studio), a native Rust IDE and model-independent AI coding harness.

## Status

> Status: local hardened scaffold for declarative light/dark themes with strict schema, WCAG contrast and bounded asset validation, plus the `atto-theme` CLI. Nothing is published; Linux CI passed on GitHub Actions; Windows and other non-host platforms are NOT_EXECUTED.

## Implementation status

- Versioned JSON theme schema (schema version 1) covering light/dark mode, typography bounds, UI palette and syntax palette with unknown fields rejected.
- Strict `#RRGGBB` color parsing and WCAG 2.x relative-luminance contrast checks: 15 text/syntax roles at >= 4.5:1 and accent/cursor at >= 3.0:1, with per-role measurements returned.
- Background luminance check enforces consistent light/dark mode classification.
- Bounded preview assets: regular non-symlink `.png/.jpg/.jpeg/.webp` files inside the theme directory, at most 16 assets, 1 MiB each and 4 MiB total, with SHA-256 digests; traversal/symlink/missing/oversized assets fail closed.
- Fixtures: valid `atto-light.json` and `atto-dark.json`, invalid contrast, schema and mode fixtures, and `assets/pixel.png`.
- CLI: `atto-theme validate|preview|contrast` (including `--json` validation output).

## Build and test

Use a current stable Rust toolchain (verified with rustc/cargo 1.98.0):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

Example:

```sh
cargo run --bin atto-theme -- validate fixtures/themes/atto-light.json
```

## Verification record

- Date: 2026-12-20
- Platform: macOS 26.6.2 arm64 (Apple Silicon)
- Toolchain: rustc 1.98.0 (88d9e12ae 2026-08-18), cargo 1.98.0 (797e8a9bc 2026-08-05)
- Implementation revision: `d9f0df756b55b2233bbb6c7ba2d85e4d152afa2e` (this README status update is the following documentation-only commit)
- Source audit: no `LICENSE` file added (licensing pending); `#![forbid(unsafe_code)]`; crate lints deny `clippy::all` and `missing_docs`; shell-interpolation greps clean; `src` has no `unwrap`/`expect` (test code uses `expect` only in tests).
- Evidence labels: `VERIFIED` = command executed locally with the stated outcome; `FAILED` = executed and failed (none at final verification); `NOT_EXECUTED` = not run or not available.

| Check | Outcome |
| --- | --- |
| Formatting: `cargo fmt --all -- --check` | VERIFIED (pass) |
| Lints: `cargo clippy --all-targets --all-features -- -D warnings` | VERIFIED (pass) |
| Tests: `cargo test --all-targets --all-features` | VERIFIED (5 passed, 0 failed) |
| GitHub Actions CI on `ubuntu-latest` | VERIFIED (run 50699921336 passed for revision `7f17c6f328f6c1f5ec0275fa025b54a06d41c6a9`) |
| Windows builds/tests | NOT_EXECUTED (no Windows runner configured) |

## Known limitations and non-claims

- Theme rendering and image preview generation are out of scope; the CLI preview prints measured values only.
- Contrast checks use WCAG 2.x relative luminance, not APCA; no automated third-party theme review workflow exists.
- Linux CI passed on GitHub Actions; Windows execution is NOT_EXECUTED.


## Scope and ownership

Owns declarative theme assets, not renderer code.

## Planned capabilities

- Versioned color and typography schemas
- Accessible contrast and syntax palettes
- Preview fixtures and validation

## Security and correctness requirements

Treat themes as data, not executable code; bound asset sizes and reject path traversal; require accessible contrast fixtures.

## Qualification criteria

Validate light/dark themes, malformed schemas and oversized assets. Record exact revisions, commands and actual outcomes. Unexecuted checks remain NOT_EXECUTED.

## First implementation milestone

Validate sample light and dark themes against the schema.

## Ecosystem

- [Desktop IDE](https://github.com/atto-studio/atto-studio.rs): first-class source, agent chat and terminal tabs.
- [Harness](https://github.com/atto-studio/atto-harness.rs) and [agent runtime](https://github.com/atto-studio/atto-agent.rs): reusable headless execution.
- [Protocol](https://github.com/atto-studio/atto-studio-protocol.rs): versioned internal contracts.
- [Atto language and tooling](https://github.com/atto-lang): canonical syntax, compiler, indexing and developer services.

## Engineering principles

Local-first, model-independent, explicit permissions, bounded resources, recoverable state and reproducible evidence. Keep desktop components in one Rust workspace. Target macOS, Linux and Windows where applicable; platform support must be demonstrated by tests.

## Development roadmap

1. Establish repository documentation (this pass).
2. Define interfaces, architecture, fixtures and minimal buildable scaffolding.
3. Implement and qualify the first milestone with executable positive and negative tests.

## Contributing

Use focused pull requests with tests and documented limitations. Do not claim support without execution evidence. Licensing remains pending; public visibility is not a license grant. Report suspected vulnerabilities privately to maintainers; a dedicated disclosure channel is pending. Never commit credentials or private source.
