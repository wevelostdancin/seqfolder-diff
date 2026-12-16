# Contributing to SeqFolder Diff

Thanks for your interest. This is a small, local-first desktop tool for research data
integrity; focused, well-tested changes are more valuable than large rewrites.

By participating, you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Before you start

- For a bug, open an issue with the version or commit, operating system, steps to reproduce, and
  what you expected.
- For a feature, describe the use case first. The v0.1 scope is in the
  [product brief](docs/product-brief.md); additions outside it need a maintainer's agreement.
- Report security problems privately as described in [SECURITY.md](SECURITY.md).

## Development setup

You need Rust 1.89 or newer; `rust-toolchain.toml` pins the exact toolchain and components.

```sh
git clone https://github.com/wevelostdancin/seqfolder-diff.git
cd seqfolder-diff
make hooks   # optional; installs the repository hooks
make check   # formatting, clippy, tests, build
cargo run --release
```

`make fast` runs the pre-commit checks (formatting and clippy). `make fix` formats the code.
`make bench` runs the release-mode SHA-256 benchmark harness.

The project layout is intentionally small:

- `src/core/` — manifest, scanning, hashing, verification and reports. Plain Rust, no UI
  dependency; unit tested without a display.
- `src/app.rs`, `src/theme.rs` — the CPUI immediate-mode application and its themes.
- `tests/` — core unit tests, black-box acceptance tests, and headless CPUI UI-flow tests.
- `examples/bench.rs` — the hashing benchmark (a development tool, not a product CLI).
- `docs/` — product brief, design, research notes, ADRs, release notes.
- `scripts/` — the verification entry point and repository setup helpers.
- `.github/` — issue and pull-request templates, CI, dependency updates.

## Coding guidelines

- Use `cargo fmt` and keep `cargo clippy --all-targets --all-features --locked -- -D warnings` green.
- Keep filesystem, manifest and comparison logic independent of the UI so it can be tested
  without opening a window.
- Add a failing test before implementing behaviour. Tests must use temporary directories and
  must not depend on network access or real research data.
- Never modify, move, or delete a user's source data. Read files as streams; do not load whole
  data files into memory.
- Keep behaviour cross-platform: use `std::path` rather than hand-built path separators and check
  case-sensitivity assumptions.
- No telemetry, network access, or new data storage in the v0.1 scope.
- Avoid new dependencies where the standard library or an existing dependency is sufficient.
  Explain a new dependency in the pull request.

## Commits and pull requests

- Create a branch from `main`. Keep it focused on one task.
- Commit subjects follow [Conventional Commits](https://www.conventionalcommits.org/):
  `type(scope): #123 summary` (replace `123` with the issue number). One task is one commit.
  The bootstrap commit uses `#init`.
- Stage explicit paths only. Do not use `git add -A` or `git add .`.
- Open a pull request using the template. Fill in the task reference, motivation, what changed,
  and how you tested it. Link an issue with `Closes #123` or `Refs #123`.
- Fill the "How to test" section with commands or steps a reviewer can repeat.
- Keep pull requests to roughly 10 files and 400 changed lines. If a change must be larger, ask
  a maintainer to add the `large-pr-approved` label first.
- Do not add an AI tool as a co-author; the human contributor is responsible for the change.
- Do not force-push or rewrite shared history after review has begun.

## Review and release

A maintainer reviews each pull request, checks that CI is green, and merges it. Changes are
recorded in [CHANGELOG.md](CHANGELOG.md). Release procedures will be documented before the first
release.
