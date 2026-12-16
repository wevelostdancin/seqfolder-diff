# AGENTS.md — SeqFolder Diff

Operating contract for coding agents and teammates in this repository.

## Read first

- [docs/product-brief.md](docs/product-brief.md) — problem, MVP scope, non-goals, acceptance criteria.
- [docs/adr/0001-rust-and-cpui.md](docs/adr/0001-rust-and-cpui.md) — stack decisions.
- [CONTRIBUTING.md](CONTRIBUTING.md) — contributor workflow.

The repository is at the bootstrap stage: a minimal CPUI window plus documentation. Do not
build out-of-scope features from the "Not in scope" list without the maintainer's approval.

## Environment

- Rust 1.89+, edition 2024. `rust-toolchain.toml` pins the toolchain and components.
- Dependencies: edit `Cargo.toml`, then `cargo update` / `cargo generate-lockfile`; commit
  `Cargo.lock`. Never upgrade CPUI beyond the pin `=0.3.0` without an ADR and the maintainer's
  approval. Never add a dependency for something the standard library or an existing dependency
  already does.
- Platform target: macOS 13+, Windows 10+, Linux glibc 2.28+. The app must remain cross-platform.
- Runtime: local files only. No network, database, telemetry, or server in the MVP.
- Source data is read-only. Never modify, move, or delete a user's data.

## Checks before "done"

```sh
make fast    # cargo fmt --check + cargo clippy
make check   # fmt, clippy, tests, build; the gate before a commit is proposed
make fix     # cargo fmt
make hooks   # install the repo hooks after cloning
```

`pre-commit` runs `make fast`; `pre-push` runs `make check`. Do not bypass hooks with
`--no-verify`. Report exactly what was run and what failed. A green result means the command
was actually run, not assumed.

## Working rules

- Write a failing test first for behaviour. Use a temporary directory in tests; never commit
  sequencing data, real manifests, or large fixture files.
- Keep UI code separate from manifest/comparison logic so the core can be tested without a window.
- Small changes stay in the worktree. Parallel workers get separate git worktrees
  (`.worktrees/<name>`, ignored). Only the lead integrates and commits.
- Teammates (subagents) never commit, push, or open PRs. They report back; the lead reviews the
  diff and runs the gate.
- Follow the maintainer's gate protocol: analysis and plan approval first, then tests, then
  minimal implementation. No unrequested refactors or new scope.
- Teammates are run on provider `polza`, model `tencent/hy4-flash@provider=tencent/fp8`, with
  reasoning effort `max`. The lead owns the direction and verification.

## Commits and PRs

- Commit subject: `type(scope): #ID summary` (Conventional Commits). One task = one commit.
  `#ID` is a GitHub issue number; for planned work without an issue use `#plan-<N>` only if
  the plan exists in `docs/superpowers/plans/`. Bootstrap uses `#init`.
- Stage explicit paths only. `git add -A` and `git add .` are forbidden.
- A PR uses `.github/pull_request_template.md`: task, motivation (what was, why this, what was
  rejected), what changed, how it was tested. Keep PRs ≤ 10 files / ≤ 400 changed lines; larger
  changes need the `large-pr-approved` label.
- Never add an AI tool as co-author. The human contributor is responsible for the change.
- Do not force-push or rewrite shared history. Never commit secrets or `.env` files.
