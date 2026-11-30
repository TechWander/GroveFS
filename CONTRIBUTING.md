# Contributing to GroveFS

Thanks for helping improve GroveFS. Bug reports, documentation fixes, tests, and implementation changes are all welcome.

## Before you start

- Search existing issues and pull requests before opening a new one.
- For a behavior change, describe the problem and the intended contract first.
- For security vulnerabilities, follow [SECURITY.md](SECURITY.md) instead of opening a public issue.
- Keep changes focused. Do not mix unrelated refactors with a bug fix or feature.

## Development setup

GroveFS is developed in Rust. A stable Rust toolchain is sufficient for the default build.

```bash
git clone https://github.com/TechWander/GroveFS.git
cd GroveFS
cargo build --release --locked
```

The default build includes the Linux FUSE client, cluster servers, SQLite and PostgreSQL metadata backends, and the web console. SQLite is bundled, so no external database is needed for local development.

The optional treedb backend is feature-gated:

```bash
cargo build --release --locked --features treedb
```

## Local checks

Run these before opening a pull request:

```bash
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --locked --features treedb -- -D warnings
cargo test --release --locked
cargo test --release --locked --lib --features treedb
cargo build --release --locked --bin grovefs
cargo check --locked --no-default-features --features remote-only --lib
```

The repository does not currently have a rustfmt-clean baseline. Avoid running a global formatter that rewrites unrelated files; keep newly changed lines consistent with the surrounding style.

FUSE end-to-end tests require Linux, `/dev/fuse`, and permission to mount. They are not part of the default GitHub Actions job because hosted runners do not provide a general-purpose FUSE mount environment.

## Documentation checks

The user guides, README files, and deployment pages share a command-line contract. After changing them, run:

```bash
GROVEFS_BIN="$PWD/target/release/grovefs" \
  python3 skills/grovefs-docs/scripts/flagcheck.py .
GROVEFS_BIN="$PWD/target/release/grovefs" \
  python3 skills/grovefs-docs/scripts/mountcheck.py .
python3 skills/grovefs-docs/scripts/htmlcheck.py docs/docs.html docs/deploy.html
```

Mainers with the full local bench harness can also run:

```bash
GROVEFS_BIN="$PWD/target/release/grovefs" \
  bash skills/grovefs-docs/scripts/doccheck.sh .
```

The full checker expects local, gitignored bench recipes and run logs. A clean checkout may not contain them.

## Commit and pull-request conventions

- Use a focused commit message in the form `type(scope): summary`.
- Common types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, and `chore`.
- Keep both `README.md` and `README.en.md` factually aligned.
- Keep both `USAGE.md` and `USAGE.en.md` factually aligned.
- Never invent commands, flags, ports, performance numbers, or release assets.
- Update `CHANGELOG.md` when a change is user-visible.

A pull-request description should include:

1. The problem or user need.
2. The chosen approach and important trade-offs.
3. The commands you ran and their results.
4. Any compatibility, migration, or operational impact.

## Code style

- Follow the surrounding Rust style and keep modules cohesive.
- Prefer explicit error handling and fail-closed behavior for authentication, topology, and data-integrity paths.
- Add tests for bug fixes and for new failure modes.
- Do not include secrets, tokens, user data, or machine-local paths in commits.

## License

By contributing, you agree that your contributions are licensed under the [Apache License 2.0](LICENSE).
