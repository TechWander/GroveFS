# Changelog

All notable changes to GroveFS are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- Cross-instance forks on the multi-instance PostgreSQL tier: `view fork --pg-instance NAME`
  (MCP `fork_view` argument `instance`) copies the tree onto another registry instance while every
  `data_ref` hold stays booked in the base view's instance, so the ledger remains single-instance.
  The placement row records both homes — `view_placement.instance` for the tree, the nullable
  `ledger_instance` for the ledger — and a mount resolves the fork through that row while every
  later unlink/rename/link booking returns to the ledger's instance, so the shard's own ledger
  never holds a row for it. Guards, each refusing by name: such a fork rejects `graft` (grafting
  copies within one database) and `view move` (moving the tree would strand the ledger), its base
  view rejects `view move` too, and `--empty` with `--pg-instance` is rejected because an empty
  fork is filled by `graft`. `refs rebuild` follows the same rule and clears rows it wrote for the
  fork on the tree's instance. Per-view bookings share one pooled session to the ledger instance
  (4 idle, visible as `application_name='grovefs-ledger'`) and a release is never retried: a lost
  reply leaves the hold booked for `refs rebuild` to trim rather than free bytes another tree
  still names. The console's fork dialog grows an instance selector once the store reports more
  than one instance. Version boundary, stated because it is silent: a member that does not know
  the `ledger_instance` column books those holds on the shard's own ledger and the delete path
  then judges them freed, so remove cross-instance forks and run `refs rebuild` before scaling
  down or rolling back. Proven by `tests/fork_shard.rs`, 7 real-database integration tests that
  self-skip when a second database is unreachable.

### Changed
- The two documentation pages are Markdown now, so they render natively on GitHub instead of
  needing a download-and-open step: `docs/docs.html` -> `docs/docs.md` (Chinese) plus
  `docs/docs.en.md` (English), and `docs/deploy.html` -> `docs/deploy.md` plus
  `docs/deploy.en.md`. Every chapter heading, code block, table, list and cross-reference is
  carried over (in-page `#anchor` links became GitHub heading slugs); what the format cannot
  express — the sidebar, the theme toggle, the inline CSS and JS — is gone with it. Repository-wide
  references (both READMEs, both USAGE guides, `CONTRIBUTING.md`, the ADRs, `src/` doc comments,
  the skills and CI) point at the Markdown pages, and the structural check is now
  `skills/grovefs-docs/scripts/mdcheck.py` (fence balance + heading anchors + broken links +
  leftover `.html` references) where `htmlcheck.py` used to balance tags.

## [2.0.1] - 2026-12-13

### Changed
- Engine dependency pin raised `v0.10.0` -> `v2.0.0`. This is not a protocol generation
  step: both tags report `PROTOCOL_VERSION` 9 and `SNAP_VERSION` 4, so an existing
  engine data dir opens under either without `treedb-migrate`. What the move buys is
  the 11 `fix()` commits in between — mirrored audit flush reaching the replica at all
  four break points, key rotation upserting the mirrored auth row, three engine
  accounting corrections, a frame-completeness check that reads the payload, online
  backup trimming its last batch, an un-swallowed snapshot-seal fsync error and RAII
  guards on the epoll fds. The binaries published under tag `v2.0` were built against
  `v0.10.0`, which is why the `[2.0.0]` section below still names that pin.

## [2.0.0] - 2026-12-03

Release point: tag `v2.0`, 204 commits after `v1.0`. Prebuilt Linux binaries for
`x86_64-unknown-linux-gnu`, `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-gnu`
and `armv7-unknown-linux-gnueabihf` are published on the `dist/v2.0` orphan branch
(SHA-256 sums, toolchain coordinates and the glibc floor in `BUILDINFO.txt`).

### Added

- Public project scaffolding: `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`, GitHub issue templates, a GitHub Actions CI workflow, and a Dockerfile.
- README examples for manager status, remote disk usage, GC scans, reference-ledger rebuilds, per-view statistics, and metadata export.
- Documentation of the default 16 MiB cross-server stripe and the `mount --stripe-bytes` override.
- Manager-based mount bootstrap: `grovefs mount` no longer takes service addresses, it resolves coordinates from the manager roster (`GROVEFS_MANAGER` / `GROVEFS_ROSTER_KEY_FILE` are still honoured as an entry point).
- Web console `grovefs web`: a separate gateway process in front of `meta-server --control-listen` with a Vue 3 + TypeScript + Vite front end, five pages, account/API-key store, bilingual UI and a light default theme.
- MCP governance interface (`grovefs mcp`), covering six deployment shapes including remote governance through `--control-server` and the treedb + shared-PG control plane through `--control-plane`.
- Experimental treedb metadata backend (`--meta-store treedb://host:port`, cargo feature `treedb`, off by default): multi-instance routing with least-load placement, hardlinks through the engine's `Link` op, `ReadDirPlus` readdir, instance registry managed from the web console, and the meta-server-to-engine link encrypted by default at engine pin `v0.10.0`.
- PostgreSQL managed instance registry with view placement and `view move`, plus the `storage.*` governance face.
- Data-Access Capability: the data server now binds object access to the admission decision made by the real meta-server, so a rogue meta-server cannot reuse a legitimate data-server.
- Authentication on the high-availability entry points (`M_PING` / `M_PUSH` / `M_FORWARD` require the pre-shared key before any state is touched).
- `view stats` CLI entry for per-view control-plane answers, and offline governance tooling for sharded layouts (ADR-0012).

### Changed

- Node roles and account roles are reported separately in the console, and HA status is stated as measured rather than inferred.
- Documentation figures are re-nailed from generated suite logs instead of hand-written counts.
- Crate version aligned with the release tag: `0.1.0` -> `2.0.0` (the `v1.0` tag was cut while the crate still read `0.1.0`, so `--version` and the MCP `serverInfo` disagreed with the tag).

### Fixed

- Frame parsing validates declared counts and lengths against what the frame can actually hold; a short-read frame is rejected as malformed instead of being interpreted as `offset 0 / len 0`.
- Handshake version mismatch now names which side is stale and which side should be upgraded.
- Byte-range locks keep the left and right remainder on a partial release; `treedb` `rmdir` reads the reply layer for the `EISDIR` split; a directory cursor advances only on the engine's own `next`, so a dropped page is no longer mistaken for end-of-directory.
- Object keys are normalised to exactly one path component, so out-of-shape names and symlinks cannot escape a view; sharded `fsync`/`truncate` propagate the real shard error instead of swallowing it.
- GC aborts the round when the reference ledger cannot be read, instead of flattening per-row errors into "nothing references this".
- Parallel large reads truncate to the real last byte; no data is fabricated past EOF.
- API-key TTL parsing splits on character boundaries with checked arithmetic, so malformed input refuses rather than wraps; `import` does not advance the incremental watermark when items failed, and subtree pruning no longer treats an ancestor mtime as proof that descendants are unchanged.
- Event-loop start-up failure closes the epoll fd and the duplicated listener; fd exhaustion is refused gracefully with a process-level reserve and an accept-window lock.
- A panicking frame retires only that connection and is counted, instead of taking the loop thread with it.
- `statvfs` is assembled through explicit widths instead of relying on `c_ulong` being 64 bit, so the crate now compiles for 32-bit ARM (`armv7-unknown-linux-gnueabihf`); it was a silent x86_64/aarch64-only assumption in `FsStat` construction.
- Corrected the ADR links in both user guides to point at `docs/adr/0001-manager.md`.

### Performance

- `list_views` collapses its `def.get` N+1 into a single `list_defs` pass; MCP control connections are reused with a concurrency guard.
- Object-handle caches are bounded by an explicit budget split across disks under `RLIMIT`.

## [0.1.0] - Initial source baseline (tag `v1.0`)

### Added

- User-view FUSE filesystem with manager-signed mount bootstrap and POSIX-compatible client behavior.
- Base, derived, alias, and fork views, plus per-mount layout overlays.
- SQLite, PostgreSQL, and experimental treedb metadata backends.
- API-key minting, rotation, revocation, view binding, read-only grants, TTLs, and audit records.
- Five-page web console and an MCP stdio JSON-RPC governance interface.
- SQLite primary/standby replication, multi-meta-server sharding, cross-data-server striping, and PostgreSQL pool elasticity.
- Cross-client invalidation, advisory locks, remote governance, offline GC, reference-ledger rebuilds, and JSONL metadata export/import.

[Unreleased]: https://github.com/TechWander/GroveFS/compare/v2.0...master
[2.0.0]: https://github.com/TechWander/GroveFS/compare/v1.0...v2.0
[0.1.0]: https://github.com/TechWander/GroveFS/commit/1e19dffd2d4ea902a19a8312f39e708b47fb7935
