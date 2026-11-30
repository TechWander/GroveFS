# Changelog

All notable changes to GroveFS are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- Public project scaffolding: `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`, GitHub issue templates, a GitHub Actions CI workflow, and a Dockerfile.
- README examples for manager status, remote disk usage, GC scans, reference-ledger rebuilds, per-view statistics, and metadata export.
- Documentation of the default 16 MiB cross-server stripe and the `mount --stripe-bytes` override.

### Fixed

- Corrected the ADR links in both user guides to point at `docs/adr/0001-manager.md`.

## [0.1.0] - Current source baseline

### Added

- User-view FUSE filesystem with manager-signed mount bootstrap and POSIX-compatible client behavior.
- Base, derived, alias, and fork views, plus per-mount layout overlays.
- SQLite, PostgreSQL, and experimental treedb metadata backends.
- API-key minting, rotation, revocation, view binding, read-only grants, TTLs, and audit records.
- Five-page web console and an MCP stdio JSON-RPC governance interface.
- SQLite primary/standby replication, multi-meta-server sharding, cross-data-server striping, and PostgreSQL pool elasticity.
- Cross-client invalidation, advisory locks, remote governance, offline GC, reference-ledger rebuilds, and JSONL metadata export/import.
