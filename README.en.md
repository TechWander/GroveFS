<div align="right">
  <img src="console/public/favicon.svg" width="84" height="84" alt="GroveFS logo">
</div>

# GroveFS

[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/language-Rust-orange.svg)](https://www.rust-lang.org/)
[![Cargo version](https://img.shields.io/badge/cargo--version-0.1.0-blue.svg)](Cargo.toml)
[![CI](https://github.com/TechWander/GroveFS/actions/workflows/ci.yml/badge.svg)](https://github.com/TechWander/GroveFS/actions/workflows/ci.yml)
[![GitHub release](https://img.shields.io/github/v/release/TechWander/GroveFS)](https://github.com/TechWander/GroveFS/releases)
[![GitHub downloads](https://img.shields.io/github/downloads/TechWander/GroveFS/total.svg)](https://github.com/TechWander/GroveFS/releases)
[![GitHub stars](https://img.shields.io/github/stars/TechWander/GroveFS?style=social)](https://github.com/TechWander/GroveFS/stargazers)
[![Gitee stars](https://img.shields.io/gitee/stars/techwanderer/grovefs?style=social)](https://gitee.com/techwanderer/grovefs/stargazers)

[中文](README.md) · [User Guide](USAGE.en.md) · [Deployment Guide](docs/deploy.html) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Releases](https://github.com/TechWander/GroveFS/releases)

> **A genuinely isolated filesystem for AI agents and multi-tenant applications, mounted like a local directory.**

GroveFS is a user-view distributed filesystem. File bytes are managed by data-servers, while each user or agent mounts an independent directory tree through its own API key. Existing applications keep using familiar POSIX calls, so there is no application rewrite and no dependency on NFS. Metadata can live in embedded SQLite, PostgreSQL, or the experimental treedb backend, and the same binary scales from a single development machine to a multi-node deployment.

```text
$ grovefs mount --view team --mountpoint /mnt/team --manager 10.0.0.5:50055 \
    --deployment prod --roster-key-file /etc/grovefs/roster.key
$ ls /mnt/team
docs  datasets  workspace
$ cat /mnt/team/docs/readme.txt
hello from GroveFS
```

<!-- Release asset pending: assets/grovefs-demo.gif. Once available, show a real mount → ls → cat recording here. The terminal flow above is runnable today and avoids a broken image link. -->

## Why GroveFS

- **One machine to many, without code changes**: manager, meta-server, and data-server can run together on one host or spread across many; clients keep using the same `grovefs mount` command.
- **User-view isolation**: every base view is an independent directory tree, and API keys can be bound to a view, read-only mode, owner, note, and TTL.
- **Transparent FUSE mounting**: shells, Python programs, build tools, and agent runtimes keep using POSIX operations such as `open`, `read`, `rename`, and `flock`.
- **One dataset, many shapes**: derived views provide read-only lenses, aliases hide storage names, forks share bytes while owning their structure, and per-mount layouts reshape what each client sees.
- **Operational building blocks**: a standalone web console, audit logs, cross-client invalidation, distributed locks, SQLite primary/standby HA, multi-meta-server sharding, and elastic PostgreSQL pools.
- **Agent-native governance**: MCP exposes 10 view-management tools over stdio JSON-RPC, letting agents manage views without touching the database.

## Where it fits

- **AI agent sandboxes**: give each task or tenant its own view and revocable key while the agent works with ordinary filesystem calls.
- **Multi-tenant storage**: separate shared bytes, permission boundaries, and directory presentation for team spaces, project storage, and user-isolated cloud drives.
- **Personal cloud and self-hosted storage**: mount existing devices through FUSE and manage keys, grants, and audit trails in the web console.
- **A drop-in backend for existing tools**: let backup, indexing, analytics, and build scripts keep using standard file APIs.

## Architecture at a glance

### Process boundaries and example ports

The ports below are **example ports** used consistently in this README. They are explicitly configured in the commands and are not immutable protocol constants.

| Process | Core responsibility | On the file IO path | Example port |
| --- | --- | --- | --- |
| `manager` | Declare deployment topology, accept node registrations, issue signed rosters | No; mount bootstrap only | `50055` |
| `meta-server` | Authoritative directory trees, inodes, locks, view definitions, keys, audit | Yes; metadata RPC | Mount plane `50110`; optional control plane `50111` |
| `data-server` | File bytes, object chunks, stripe members | Yes; data RPC | `50100` |
| `mount` | FUSE client; resolves a roster and connects directly to meta/data | Yes; client process | No listening port |
| `web` | Standalone HTTP console; forwards governance requests to the meta-server control plane | No | `8787` |
| PostgreSQL | Optional metadata and control-plane backend | Not applicable | `5432` |

A roster is a manager-signed deployment membership document containing meta/data addresses, an epoch, and an expiry; clients use the roster key to verify it.

The diagrams use repository-local SVG files and do not depend on the Mermaid runtime, so they render on GitHub, Gitee, and common IDE previews.

![Mount bootstrap: the client requests a signed roster from manager, then connects directly to meta-server and data-server](assets/mount-bootstrap.svg)

Key point: manager participates only in mount bootstrap and never proxies file reads or writes. A manager restart or outage does not interrupt an established mount, but new mounts fail closed.

<!-- The diagram uses a repository-local SVG; replace the same file directly for branded artwork. -->

### Single-host development topology

The single-host tier still runs four independent processes: manager handles mount bootstrap only, meta-server owns authoritative metadata, data-server owns bytes, and mount presents the directory tree to applications through FUSE.

<!-- The diagram uses a repository-local SVG; replace the same file directly for branded artwork. -->

![Single-host development topology: manager, meta-server, data-server, and mount run as four processes on one Linux host](assets/topology-single-host.svg)

### Metadata deployment shapes

Shapes 1–3 describe where one meta-server keeps its view trees and control plane. Shapes 4–6 are the three backend variants of multi-meta-server sharding. Shapes 5 and 6 are backend variants of Shape 4; all three share “multiple meta-servers + sharding.” All six shapes use the same client protocol and mount command, and differ only in server topology, tree backend, and control-plane location.

| # | Shape | View-tree location | Control-plane location | Evidence / status | Diagram focus |
| --- | --- | --- | --- | --- | --- |
| 1 | SQLite single-host / distributed | Local to each meta-server: `<meta-dir>/meta/<view>/<view>.db` | The same local `<meta-dir>/meta/_control/` trio, beside the view trees | Source banner `one db file per view under <base>/meta/`; quick-start run | One host or a few processes; SQLite files side by side |
| 2 | PostgreSQL, one meta-server | PostgreSQL; one `grovefs_v_<hex>` schema per view | `grovefs_control` in the same PostgreSQL instance (6 base tables) | Source banner `one schema per view in PostgreSQL; <base> holds no trees` | One meta-server connects to one PostgreSQL instance; trees and control plane share the database |
| 3 | treedb, one meta-server | treedb engine; `--meta-store treedb://host:port` | Local SQLite under `<meta-dir>/meta/_control/`; `.layout` definitions also stay local | Experimental; `StoreKind::Treedb.control_uri()` returns `None`; status line `treedb serves trees, not accounts` | Trees in the engine, control plane on local disk |
| 4 | Multi-meta-server sharding, SQLite backend | Local SQLite on each meta-server | Requires shared PostgreSQL `grovefs_control`; `meta_placement` decides the home | ADR-0006 + `tests/shard_routing.rs` e2e; reads `meta_placement` directly | Multiple meta-servers + shared PostgreSQL + placement table |
| 5 | Multi-meta-server sharding, PostgreSQL backend | Different per-view schemas in the same PostgreSQL instance | `grovefs_control` in the same PostgreSQL instance; `meta_placement` decides the home | ADR-0006 + `tests/shard_routing.rs` e2e; `--shard-ring` points to the same URI | Meta-servers serve by home row; trees and control plane share the database |
| 6 | Multi-meta-server sharding, treedb backend | Multiple treedb engines; comma-list `--meta-store treedb://a,b,...` | Requires shared PostgreSQL `grovefs_control`; per-node local SQLite is not supported | Experimental / documentation-derived: ADR-0004 + ADR-0006 combination; no dedicated e2e claimed | Multiple meta-servers + shared PostgreSQL + treedb engine pool |

The six base PostgreSQL control-plane tables are `api_keys`, `mcp_calls`, `view_defs`, `web_accounts`, `web_grants`, and `view_placement`; multi-meta-server sharding adds `meta_placement`. `view_placement` records which PostgreSQL instance holds a view tree, while `meta_placement` records which meta-server process serves that view. They answer different questions.

> **Shape 6 fact boundary.** “Multiple meta-servers + treedb + a separate local SQLite control plane on each node” is not a currently supported shape. `--shard-ring` requires every instance to read the same PostgreSQL placement table, so treedb sharding must also provide `--control-plane postgres://…`. treedb changes only where view trees live; it does not relax the control-plane requirement.

> **`grovefs mcp` coverage across the six shapes.** Shapes 1, 2, 3, 5 and 6 can all use `grovefs mcp` symmetrically (landing in `FileControlStore`/`PgControlStore`/`TreedbControlStore`; shape 6's treedb engine trees plus a shared PG control plane fold into a `TreedbControlStore` given `--control-plane postgres://…` — definitions, keys and audit in the shared `grovefs_control`, trees in the engine, the same semantics as `meta-server --control-plane`). Only shape 4 — trees spread over each node's local SQLite, seen in full only by routing across meta-server processes with `--shard-ring` — has no single store for a stdio MCP process to bind, so it governs through `grovefs mcp --control-server host:port --api-key …`: the session attaches to any one ring member's `meta-server --control-listen`, which sees the whole ring, so nine of the ten tools work over the wire (only `list_view_tree`, which opens a tree on the local machine, falls back to mount/du). Per-shape startup commands, the PG cross-instance union tree read, and the treedb engine-multi-instance vs shard-ring boundary are in `docs/mcp_treedb.md` §6.

#### Shape 1: SQLite single-host / distributed

![Shape 1: one meta-server keeps per-view SQLite tree files beside the local control-plane files](assets/topology-shape1-sqlite.svg)

Trees and the control plane share one local SQLite layout, with no external database.

#### Shape 2: PostgreSQL, one meta-server

![Shape 2: one meta-server keeps per-view schemas and grovefs_control in the same PostgreSQL instance](assets/topology-shape2-postgres.svg)

Each tree gets its own schema, and the control plane lives in the same PostgreSQL instance.

#### Shape 3: treedb, one meta-server

![Shape 3: meta-server writes view trees to a treedb engine and keeps the control plane in local SQLite](assets/topology-shape3-treedb.svg)

Trees in the engine, control plane on local disk—the two halves are physically separate.

#### Shape 4: Multi-meta-server sharding, SQLite backend

![Shape 4: multiple meta-servers keep local SQLite trees and share the PostgreSQL meta_placement control plane](assets/topology-shape4-sqlite-sharded.svg)

Each tree stays on its own node, and ownership comes only from one placement table in shared PostgreSQL.

#### Shape 5: Multi-meta-server sharding, PostgreSQL backend

![Shape 5: multiple meta-servers connect to one PostgreSQL instance and serve different view schemas by meta_placement rows](assets/topology-shape5-postgres-sharded.svg)

Trees and the control plane share one database; sharding changes only which meta-server serves each schema.

#### Shape 6: Multi-meta-server sharding, treedb backend

![Shape 6: multiple meta-servers share a PostgreSQL control plane and distribute view trees across a treedb engine pool](assets/topology-shape6-treedb-sharded.svg)

Trees live in the shared engine pool, while routing and governance stay in shared PostgreSQL—the control plane cannot be split across nodes.

#### treedb governance boundaries and multi-instance placement

- **Offline CLI boundary**: `view`, `refs`, `gc` (and `du`) reject `--meta-store treedb://…` immediately. Governance must go through the meta-server remote control plane; subcommands that support remote governance use `--control-server`, rather than letting the CLI drive the engine directly. The exception: in a `--features treedb` build `grovefs mcp` takes that URI head-on — definitions and keys stay in the local control directory while the tree plane is asked of the engine, the same semantics as the meta-server (see `docs/mcp_treedb.md`).
- **New-tree placement**: a comma-list such as `--meta-store treedb://a,b,...` places each new tree on the “least-loaded writable instance.” The ordered criteria are reachable and writable, fewest trees, fewest nodes, fewest cumulative write operations, then serve-set order. Name hashing is only a fallback when no writable engine can be probed.
- **Existing-tree resolution**: existing trees are not re-placed. The server queries each engine's `ListViews`, and the engine-side listing is authoritative.
- **Evidence boundary**: the single-instance treedb shape and multi-engine placement have source banners and ADR-0004 measurements. Multi-meta-server × treedb sharding is a combination supported by ADR-0004 and ADR-0006, but this README does not present it as a dedicated end-to-end measurement.

## Quick start in 5 minutes

### Requirements

- Linux with working FUSE: `/dev/fuse` must exist, and non-root users normally need `fusermount` or `fusermount3`.
- A stable Rust toolchain. SQLite is bundled, so no database or `libfuse` development package is required.
- Three free ports: manager `50055`, meta-server mount plane `50110`, and data-server `50100`.

> The [Releases](https://github.com/TechWander/GroveFS/releases) page does not provide prebuilt binaries yet, so the steps below build from source. Gitee users can replace the clone URL with `https://gitee.com/techwanderer/grovefs.git`.

### Step 1: build and set paths

```bash
git clone https://github.com/TechWander/GroveFS.git
cd GroveFS
cargo build --release

Y="$PWD/target/release/grovefs"
BASE="$HOME/.grovefs-demo"
MNT="$HOME/grovefs-demo"
mkdir -p "$BASE" "$MNT"
```

Expected: the build ends with ``Finished `release` profile [optimized] target(s)``; `$Y` points to the executable, and `$BASE` and `$MNT` exist.

### Step 2: create the view explicitly and start manager

Mounting never creates a view automatically. Create the base view first, then declare the topology and start manager. The first `manager serve` creates `join.key` and `roster.key`.

```bash
$Y view --meta-dir "$BASE" create --view alice

$Y --home "$BASE" manager define \
  --meta 127.0.0.1:50110 --data 127.0.0.1:50100

$Y --home "$BASE" manager serve --listen 127.0.0.1:50055 \
  >"$BASE/manager.log" 2>&1 &
MGR=$!

# Wait until manager has generated its keys and started listening
for _ in $(seq 1 50); do
  [ -f "$BASE/manager/join.key" ] && grep -q 'manager listening' "$BASE/manager.log" && break
  sleep 0.1
done
grep 'manager listening' "$BASE/manager.log"
```

Expected output:

```text
+ created BASE view 'alice' at .../meta/alice/alice.db
+ deployment 'default' declared in .../manager/deployments.json
```

`manager.log` should contain:

```text
manager listening on 127.0.0.1:50055 (host-readable state .../manager/deployments.json)
manager: deployment 'default' (epoch 1) — meta [127.0.0.1:50110] data [127.0.0.1:50100]
```

### Step 3: start meta-server and data-server

Both services register with manager through `--register-with`. Each `--advertise-addr` must exactly match the address declared by `manager define`.

```bash
$Y meta-server --meta-dir "$BASE" --listen 127.0.0.1:50110 \
  --advertise-addr 127.0.0.1:50110 --register-with 127.0.0.1:50055 \
  --join-key-file "$BASE/manager/join.key" >"$BASE/meta.log" 2>&1 &
META=$!

$Y data-server --data-dir "$BASE" --listen 127.0.0.1:50100 \
  --advertise-addr 127.0.0.1:50100 --member-id 0 \
  --register-with 127.0.0.1:50055 --join-key-file "$BASE/manager/join.key" \
  >"$BASE/data.log" 2>&1 &
DATA=$!
```

`meta.log` and `data.log` should contain:

```text
meta-server listening on 127.0.0.1:50110 (base ..., role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
data-server listening on 127.0.0.1:50100 (host ..., 1 data root, ...)
```

### Step 4: verify registration

```bash
sleep 2
$Y manager status --server 127.0.0.1:50055 \
  --join-key-file "$BASE/manager/join.key"
```

Expected: the JSON shows `"registered": true` for both the meta and data nodes in the `default` deployment. If either is `false`, check the service logs, `--advertise-addr`, and `--deployment` against the declaration.

### Step 5: mount and verify with POSIX commands

```bash
$Y mount --view alice --mountpoint "$MNT" \
  --manager 127.0.0.1:50055 --deployment default \
  --roster-key-file "$BASE/manager/roster.key"

printf 'hello from GroveFS\n' > "$MNT/hello.txt"
ls "$MNT"
cat "$MNT/hello.txt"
mv "$MNT/hello.txt" "$MNT/renamed.txt"
cat "$MNT/renamed.txt"
```

Expected output:

```text
+ manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for 300s more)
+ mounted view 'alice' at .../grovefs-demo
hello.txt
hello from GroveFS
hello from GroveFS
```

### Step 6: unmount and stop the demo services

```bash
$Y umount --mountpoint "$MNT"
kill "$META" "$DATA" "$MGR" 2>/dev/null || true
```

This is an unauthenticated loopback demo. Before exposing the services, enable a server-side token or API key and restrict both the console and data plane to trusted networks.

## Feature map

| Capability | Description |
| --- | --- |
| FUSE mounts | Resolve meta-server and data-server from a manager-signed roster, then use ordinary POSIX file APIs. |
| Four view types | `base` is a writable physical tree; `derived` is a read-only lens; `alias` is a writable public name; `fork` is a byte-sharing tree with writable structure and read-only content. |
| Keys and grants | Mint, list, read, rotate, and revoke keys with view binding, read-only mode, owner, note, TTL, and web-account delegation to base views. |
| Audit and observability | Record key, MCP, and remote-governance calls; support retention policies, call audits, capacity reports, and view-state inspection. |
| Web console | A standalone `grovefs web` process with five core pages: overview, views, keys, accounts and grants, and audit; the current build also has a Storage page. |
| Remote governance | `meta-server --control-listen` exposes the management plane; operators use an admin key without database credentials. |
| Multiple backends | SQLite needs no external database, PostgreSQL uses one schema per view, and treedb is an experimental standalone engine backend. |
| High availability | SQLite supports primary/standby, sync or async replication, and witness arbitration; PostgreSQL handles metadata HA, backups, and PITR, while data-server bytes still need independent backups. |
| Sharding and striping | Multiple meta-servers shard views through a shared control plane and placement table; multiple data-servers stripe bytes in 16 MiB chunks by default. These are orthogonal dimensions. |
| Elastic pools | PostgreSQL per-view read/write pools support warm floors, burst ceilings, and idle reaping; idle view engines can be evicted automatically. |
| Data tooling | Zero-copy import, `du` capacity reports, offline GC, `refs rebuild`, `view stats`, `view export`/`import`, directory pagination, and READDIRPLUS. |
| Consistency and locks | Cross-client invalidation and `flock`/`fcntl` advisory locks by default; use `mount --no-cache` for zero TTL and page-cache bypass. |
| CLI and MCP | The CLI covers services, mounts, views, keys, audit, and data tools; MCP exposes 10 control-plane tools over stdio without mounting a filesystem. |

## Web management console

`grovefs web` is a standalone process and an HTTP gateway in front of the `meta-server --control-listen` control plane. It embeds a single-page application with five core management pages: Overview, Views, Keys, Accounts and Grants, and Audit. The current build also includes a Storage page for engine and capacity status.

The web process does not replace meta-server and does not hold database credentials. It keeps one `admin`-scope control-plane key and translates browser sessions into the `account` / `ip` fields understood by the control plane. meta-server re-reads the account on every request and enforces governance ACLs. web handles sessions, CSRF, routing, and capability subtraction only; it does not duplicate governance ACLs. Operations such as `gc.scan`, `gc.apply`, `refs.rebuild`, `view.rm_base`, and `fork.graft` remain in the CLI.

### Request path

![Web console architecture: a browser reaches the standalone web process over HTTP, web calls the meta-server control-plane API, and meta-server reads or writes SQLite or PostgreSQL](assets/web-architecture.svg)

核心：浏览器只面向 web，治理 ACL 与数据库访问仍由 meta-server 控制。 / Core: browsers face only web; meta-server retains governance ACLs and database access.

### Start and access

Add `--control-listen 127.0.0.1:50111` to meta-server, then prepare an `admin`-scope key file containing `<id>:<secret>`. The control-plane port is `50111`, not the mount-plane port `50110`.

```bash
grovefs web --control-server 127.0.0.1:50111 \
  --api-key-file /etc/grovefs/web-admin.key --listen 127.0.0.1:8787
```

Expected key output:

```text
grovefs web: management console on http://127.0.0.1:8787/
  control plane : 127.0.0.1:50111 (backend sqlite)
  sign-in       : accounts of that server's web store; the first owner comes from its --admin-user flag
  sessions      : 8h idle window, 4 worker threads
```

The default bind address is loopback-only. At startup, web calls the control-plane `info` method to probe the backend and credentials; it does not bind the port if that probe fails. For remote access, use an SSH tunnel or a TLS reverse proxy rather than exposing plain HTTP directly to the Internet.

### Interface examples

![Web console Overview page showing the tree engine, signed-in account, base views, definitions, keys, and mount sessions](assets/screenshots/web-overview.png)

核心：总览把部署、账号、视图与密钥状态集中在一页。 / Core: Overview consolidates deployment, account, view, and key state.

![Web console Audit page showing the retention policy, governance-call filters, and recent audit records](assets/screenshots/web-audit.png)

核心：审计页集中查看保留策略、调用结果与失败记录。 / Core: Audit centralizes retention policy, call results, and failures.

### Common operations

- **Create and inspect views**: create base, derived, alias, and fork views, then inspect definitions and mount state.
- **Mint and rotate keys**: issue keys for accounts or views with read-only mode, owner, note, and TTL; rotate or revoke them when needed.
- **Manage accounts and grants**: create web accounts, grant them access to base views, and adjust roles and permissions.
- **Inspect audit logs**: filter control-plane calls by account, key, operation, view, and result, and configure the retention window.
- **Observe storage**: use the Storage page to inspect the tree engine, capacity, and deployment backend.

### Relationship to the six shapes

The web console does not branch by metadata shape. It connects to one meta-server with `--control-listen` enabled. SQLite single-host, PostgreSQL, treedb, multi-meta-server shards, and shared PG control planes are all read through the same control-plane protocol. For shape 4, point web's `--control-server` at any ring member; that meta-server routes the whole-ring view.

## MCP agent interface

`grovefs mcp` is a stdio child process started on demand by an MCP client, not a resident service, and it does not listen on a port. It uses newline-delimited JSON-RPC 2.0, negotiates MCP `2025-06-18` by default, and accepts `2025-03-26` and `2024-11-05`. Common methods include `initialize`, `ping`, `tools/list`, and `tools/call`, plus resources, prompts, completion, logging, and notifications.

MCP exposes exactly 10 control-plane tools. They operate on view definitions and metadata only: no filesystem is mounted and no object bytes are read or written. The entry point has two binding modes: a local binding opens SQLite, PostgreSQL, or treedb through `--meta-dir`, `--meta-store`, or `--control-plane`; a remote binding sends each tool call to a meta-server control port through `--control-server` and `--api-key`, used for shard rings that one stdio process cannot reach directly.

### Six-shape binding

| # | Shape | MCP startup | Bound store | Tool coverage |
| --- | --- | --- | --- | --- |
| 1 | SQLite single-host / same-host multi-process | `mcp --meta-dir D` | `FileControlStore` | 10/10 |
| 2 | PostgreSQL, one meta-server | `mcp --meta-store postgres://…/db` | `PgControlStore` | 10/10 |
| 3 | treedb, one meta-server | `mcp --meta-dir D --meta-store treedb://a[,b]` | `TreedbControlStore`: definitions and keys in local SQLite, trees in the engine | 10/10 |
| 4 | Multi-meta-server shard, SQLite trees | `mcp --control-server host:port --api-key ID:SECRET` | `RemoteControlStore`: requests travel to a ring member's control port | 9/10; `list_view_tree` falls back to mount/du |
| 5 | Multi-meta-server shard, PostgreSQL backend | `mcp --meta-store postgres://…/db` | `PgControlStore`: same PG schema pool; cross-instance physical trees are unioned | 10/10 |
| 6 | Multi-meta-server shard, treedb + shared PG | `mcp --meta-dir D --meta-store treedb://a,b --control-plane postgres://…/db` | `TreedbControlStore`: definitions and keys in shared PG, trees in the engine | 10/10 |

`--control-plane` is valid only alongside a treedb `--meta-store`; `--control-server` cannot be combined with local `--meta-dir`, `--meta-store`, or `--control-plane`. In remote mode the admin key passed through `--api-key` is the credential, and the server writes the MCP audit itself, so `--require-api-key` must not be added.

### Call path

![MCP architecture: an AI client starts the grovefs mcp child process, exchanges JSON-RPC over stdin/stdout, and the process reads or writes metadata locally or sends governance requests to a remote control port](assets/mcp-flow.svg)

核心：客户端拥有 MCP 子进程，工具调用最终复用 CLI 的库函数与元数据契约。 / Core: the client owns the MCP child process, whose tools reuse the CLI library contract and metadata store.

### Tool list

The names and order below match `tools/list`:

| # | Tool | Purpose | Required arguments |
| --- | --- | --- | --- |
| 1 | `list_views` | List physical views and governed definitions | None |
| 2 | `define_derived_view` | Create or replace a read-only derived view | `name`, `base`, `rules` |
| 3 | `alias_view` | Create or replace a pure alias for a physical view | `name`, `real` |
| 4 | `fork_view` | Create an independent metadata fork from a base view | `name`, `base` |
| 5 | `graft_view` | Graft a curated subtree into a destination view | `name`, `map` |
| 6 | `remove_view` | Remove a derived, alias, or fork definition | `name` |
| 7 | `preview_rules` | Preflight rule syntax | `rules` |
| 8 | `validate_definition` | Run the full pre-publish dry run | `name`, `base`, `rules` |
| 9 | `list_view_tree` | Render the directory listing seen by a mount | None |
| 10 | `get_view` | Read the complete definition of one view | `name` |

### Minimal client configuration

```json
{
  "mcpServers": {
    "grovefs": {
      "command": "grovefs",
      "args": ["mcp", "--meta-dir", "/data/grovefs"]
    }
  }
}
```

Replace `/data/grovefs` with the control-plane metadata directory and make sure the client can find the `grovefs` executable.

### Remote governance configuration

```json
{
  "mcpServers": {
    "grovefs-remote": {
      "command": "grovefs",
      "args": ["mcp", "--control-server", "10.0.0.1:50111", "--api-key", "<id>:<secret>"]
    }
  }
}
```

Replace `10.0.0.1:50111` with the `--control-listen` address of any ring member, and `<id>:<secret>` with an admin key.

### One tool call

Request:

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_views","arguments":{}}}
```

Response against an empty metadata directory:

```json
{
  "jsonrpc": "2.0",
  "id": 3,
  "result": {
    "content": [
      {
        "type": "text",
        "text": "{\n  \"backend\": \"sqlite\",\n  \"defined\": [],\n  \"physical\": [],\n  \"store\": \"/data/grovefs (local files)\"\n}"
      }
    ],
    "structuredContent": {
      "backend": "sqlite",
      "defined": [],
      "physical": [],
      "store": "/data/grovefs (local files)"
    }
  }
}
```

Governance refusals normally appear inside `result.isError` with the CLI's verbatim refusal text; the JSON-RPC `error` layer describes protocol errors only.

### CLI relationship and authentication

**One contract, two entrances**: `grovefs mcp` and the `grovefs view` subcommands share the `grovefs::mcp` library functions, argument validation, and refusal text, so the agent tool surface cannot drift from CLI governance semantics.

Use `grovefs mcp --require-api-key` to enable the optional authentication gate. The client can pass `apiKey: "<id>:<secret>"` in `initialize.params`, or the operator can set `GROVEFS_MCP_API_KEY` in the child-process environment. Without authentication, `initialize` and `ping` remain open, while stateful methods such as `tools/list` and `tools/call` are rejected. Every tool call is audited.

## Deployment guide

All three deployment tiers share the same client protocol and mount command. The differences are in server topology, metadata backend, and operational model. The six metadata shapes above refine where trees and the control plane live; they are orthogonal to the three operational tiers below.

### Choosing a deployment tier

- For single-host feature validation, CI, or local development, choose **Single-host development**.
- For one meta-server plus multiple data-servers with no database operations, choose **Distributed SQLite**.
- For multiple meta-server shards, centralized governance, and database-level HA, choose **PostgreSQL production**.

### Deployment tier comparison

| Dimension | Single-host development | Distributed SQLite | PostgreSQL production |
| --- | --- | --- | --- |
| Typical topology | Four processes on one host | manager + one meta-server + multiple data-servers + multiple clients | manager + multiple meta-server shards + multiple data-server stripe members + PostgreSQL |
| Metadata backend | Embedded SQLite; one DB file per view | Embedded SQLite; one DB file per view | One schema per view; control plane in `grovefs_control` |
| Control plane | Local meta-server files | Local meta-server files; optional `--control-listen` for remote governance | Shared PostgreSQL control plane |
| Example ports | `50055` / `50110` / `50100`; optional control plane `50111` and web `8787` | `50055` / `50110` / `50100`; optional control plane `50111` and web `8787` | `50055` / `50110` / `50100`; PostgreSQL `5432`; optional control plane `50111` and web `8787` |
| HA | None; for development and testing | GroveFS-native primary/standby, `--sync-repl`, `--witness` | PostgreSQL streaming replication, backups, and PITR |
| Multi-meta-server sharding | Not applicable | Not supported by default; requires an additional shared PostgreSQL control plane | `--shard-ring` / `--shard-id`; orthogonal to HA |
| Multi-data-server striping | Optional; multiple processes on one host | Supported; members must be stable and unique | Supported; members must be stable and unique |
| Best fit | Single-host development, feature validation, CI | Small internal networks, team sharing, simple operations | Production multi-tenancy, centralized governance, sharding, and database-grade HA |
| Operational cost | Lowest | Moderate | Highest |

> **Distributed SQLite does not mean sharing one SQLite file across machines.** By default, one meta-server still owns the authoritative tree and multiple clients mount it remotely; multiple data-servers only stripe bytes. Use PostgreSQL as the shared control plane when multiple meta-servers must shard views.

### Single-host development

The quick start above is the shortest path: four processes on one host, loopback addresses, and embedded SQLite with no external database. See the [User Guide](USAGE.en.md) or [docs/deploy.html#s11](docs/deploy.html#s11) for the full walkthrough.

### Docker image

The repository includes a [Dockerfile](Dockerfile) that builds an image with the servers and CLI:

```bash
docker build -t grovefs:local .
docker run grovefs:local --help
```

Expected: `--help` lists subcommands such as `mount`, `manager`, `meta-server`, `data-server`, `view`, and `web`. The image runs as a non-root user by default; FUSE inside a container still requires `/dev/fuse` from the host and the relevant device permissions.

### Distributed production topology

The diagram below uses the PostgreSQL production tier: manager issues rosters centrally; two meta-servers serve different view shards; two data-servers form the stripe member set; clients connect directly to meta/data after receiving a roster.

<!-- The diagram uses a repository-local SVG; replace the same file directly for branded artwork. -->

![Distributed PostgreSQL production topology: central manager bootstrap, multiple meta-server shards, and multiple striped data-servers](assets/topology-distributed.svg)

Sharding and high availability solve different problems: sharding lets different meta-servers serve different views; HA fails one view over between primary and standby. They can be combined, but neither replaces the other.

### Distributed SQLite command example

Example nodes:

- `node0` `10.0.0.4`: manager.
- `node1` `10.0.0.5`: meta-server + data-server `member-id 0`.
- `node2` `10.0.0.8`: second data-server `member-id 1` for striping.
- `node3` / `node4`: clients.

All storage nodes and clients should receive the same `GROVEFS_TOKEN` through a permission-`600` `/etc/grovefs/cluster.env` file or systemd `EnvironmentFile`. The examples omit `--token` so credentials do not appear in argv. Before running the following commands manually in a shell, run `set -a; . /etc/grovefs/cluster.env; set +a`; systemd performs this injection automatically.

Environment-file contents:

```dotenv
GROVEFS_TOKEN=replace-with-a-long-random-value
```

The service commands below use the foreground `ExecStart` form. For a manual walkthrough, run each service command in its own terminal; in production, supervise them with systemd.

#### node0: declare the topology and start manager

```bash
grovefs --home /srv/mgr manager define --name prod \
  --meta 10.0.0.5:50110 \
  --data 10.0.0.5:50100,10.0.0.8:50100

grovefs --home /srv/mgr manager serve --listen 0.0.0.0:50055
```

Expected key output:

```text
+ deployment 'prod' declared in .../manager/deployments.json
manager listening on 0.0.0.0:50055 (host-readable state .../manager/deployments.json)
```

After the first start, securely copy `manager/join.key` to every storage node and `manager/roster.key` to every client. Clients never need the join key.

#### node1: create the view and start meta/data services

```bash
grovefs view --meta-dir /data/cluster create --view team

grovefs meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 \
  --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.4:50055 \
  --join-key-file /etc/grovefs/join.key --deployment prod

grovefs data-server --data-dir /data/cluster --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.5:50100 --member-id 0 \
  --register-with 10.0.0.4:50055 --join-key-file /etc/grovefs/join.key \
  --deployment prod
```

Expected key output:

```text
+ created BASE view 'team' at .../meta/team/team.db
meta-server listening on 0.0.0.0:50110 (base /data/cluster, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
data-server listening on 0.0.0.0:50100 (host ..., 1 data root, /data/cluster)
```

#### node2: start the second stripe member

```bash
grovefs data-server --data-dir /data/cluster-b --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.8:50100 --member-id 1 \
  --register-with 10.0.0.4:50055 --join-key-file /etc/grovefs/join.key \
  --deployment prod
```

Each `member-id` must be unique and stable across the cluster; clients place stripe chunks by identity rather than address order.

#### Verify registration and mount

```bash
# On node0 (manager), verify registration
grovefs manager status --server 10.0.0.4:50055 \
  --join-key-file /srv/mgr/manager/join.key

# On node3/node4 (clients), mount the view
grovefs mount --view team --mountpoint /mnt/team \
  --manager 10.0.0.4:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key
```

`manager status` should show all three nodes registered (JSON excerpt):

```json
{
  "deployments": [
    {
      "name": "prod",
      "data": [
        { "addr": "10.0.0.5:50100", "member_id": 0, "registered": true },
        { "addr": "10.0.0.8:50100", "member_id": 1, "registered": true }
      ],
      "meta": [
        { "addr": "10.0.0.5:50110", "registered": true }
      ]
    }
  ],
  "epoch": 1
}
```

Successful mount marker:

```text
+ manager 10.0.0.4:50055: deployment 'prod' epoch 1 resolved meta [10.0.0.5:50110] data [10.0.0.5:50100,10.0.0.8:50100] (signature verified, valid for 300s more)
+ mounted view 'team' at /mnt/team
```

> A roster carries the **declared set**, not a healthy subset. When using striping, list every data-server in `manager define --data`. If any declared member is down, the mount fails instead of silently skipping it.

### PostgreSQL production command example

The PostgreSQL tier changes only where metadata and the control plane live: one schema per view, with the control plane in `grovefs_control`. The data-server byte path and client mount command stay the same as in the SQLite tier.

#### db1: create the role and database

```bash
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'CHANGE_ME';"
sudo -u postgres createdb -O grove grovefs
sudo -u postgres psql -d grovefs \
  -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"
```

Replace `CHANGE_ME` with a strong password; URL-encode it if it contains URL-reserved characters. GroveFS needs only `CREATE` and `CONNECT`, not superuser, and does not require pre-created business tables.

#### node1: provide the backend and credentials through environment variables

Create `/etc/grovefs/meta.env` with permission `600`:

```dotenv
GROVEFS_META_STORE=postgres://grove:CHANGE_ME@10.0.0.9:5432/grovefs
GROVEFS_TOKEN=replace-with-a-long-random-value
```

Load the environment file in the current shell and create the view:

```bash
set -a
. /etc/grovefs/meta.env
set +a
grovefs view create --view team
```

Then start the services in separate terminals or through systemd:

```bash
grovefs meta-server --listen 0.0.0.0:50110 \
  --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.4:50055 \
  --join-key-file /etc/grovefs/join.key --deployment prod

grovefs data-server --data-dir /data/cluster --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.5:50100 --member-id 0 \
  --register-with 10.0.0.4:50055 --join-key-file /etc/grovefs/join.key \
  --deployment prod
```

Expected key output:

```text
+ created BASE view 'team' (schema grovefs_v_<hex>) on instance 'pg1'
meta-server listening on 0.0.0.0:50110 (base ..., role Primary)
meta-server: metadata backend postgres — one schema per view in PostgreSQL; <base> holds no trees
```

Clients still use the same mount command:

```bash
grovefs mount --view team --mountpoint /mnt/team \
  --manager 10.0.0.4:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key
```

Notes:

- In PostgreSQL mode, view names are limited to 25 bytes.
- PostgreSQL backups cover metadata and the control plane; data-server `blocks/` bytes still need separate backup and recovery.
- GroveFS-native `--role` / `--peer` / `--witness` options are mutually exclusive with the PostgreSQL backend; HA, backups, and PITR belong to PostgreSQL.
- Multi-meta-server sharding uses a shared PostgreSQL control plane plus `--shard-ring` and `--shard-id`; clients need no sharding flags. See [docs/deploy.html#s15](docs/deploy.html#s15) for the full example.
- Never put connection strings or tokens in command lines or commit them to the repository; use restricted environment files or a secret manager.

### Production checklist

- Run the same GroveFS binary version on every node.
- Make every `manager define` address exactly match the corresponding node's `--advertise-addr`.
- List the complete stripe member set in `--data`, with a unique and stable `member-id` for each member.
- Distribute `join.key` only to storage nodes and `roster.key` only to clients; protect both with `0600` or stricter permissions.
- Enable a token or API key; expose the management and data planes only to trusted networks.
- Supervise services with systemd, `Restart=on-failure`, and a reasonable `LimitNOFILE`.
- For SQLite HA, configure third-party arbitration with `--witness`; when using multiple witnesses, choose an odd count so a stable majority is possible. For PostgreSQL HA, use the database's own replication and recovery mechanisms.

### Troubleshooting

| Symptom | Check first |
| --- | --- |
| The architecture diagram reports a rich-display rendering failure | This README now uses repository-local SVG files. If it still fails, confirm that the Markdown preview allows local images, or open `assets/*.svg` directly. |
| mount reports roster signature verification failure | `--roster-key-file` must belong to the manager that issued the roster; securely redistribute `roster.key`. |
| mount reports connection refused or timeout | Use `manager status` to confirm `registered: true`, then verify that every `--advertise-addr` exactly matches `manager define`. |
| A striped mount fails while some data-servers are healthy | A roster is a declared set; start every member listed in `manager define --data`, or remove retired members from the declaration. |
| FUSE reports a permission error | Check `/dev/fuse`, `fusermount`/`fusermount3`, and mountpoint permissions. |
| PostgreSQL view creation fails | Check that the view name is at most 25 bytes, the role has `CREATE`/`CONNECT`, and `GROVEFS_META_STORE` is loaded. |

## Usage examples

### Mount a view

```bash
# Read-write mount
grovefs mount --view team --mountpoint /mnt/team \
  --manager 10.0.0.5:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key

# Read-only mount
grovefs mount --view team --mountpoint /mnt/team-ro \
  --manager 10.0.0.5:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key --ro

# Unmount
grovefs umount --mountpoint /mnt/team
```

Manager participates only during mount bootstrap and is not on the data IO path, so a manager outage does not disturb an established mount.

### Use ordinary file commands

```bash
ls /mnt/team
cat /mnt/team/docs/readme.txt
mkdir -p /mnt/team/workspace/demo
mv /mnt/team/workspace/demo /mnt/team/workspace/renamed
flock -x /mnt/team/workspace.lock -c 'echo locked'
```

GroveFS does not ship a `gfs` file-command wrapper. Once mounted, use the standard `ls`, `cat`, `mv`, `flock`, and other system tools directly.

Default cross-client invalidation makes creates, deletes, renames, and appends visible to other mounts without waiting for a TTL. Add `--no-cache` when you need zero TTL and page-cache bypass.

### Mint, rotate, and revoke API keys

```bash
# Mint a mount-only key for the team view; plaintext is printed once
grovefs apikey --meta-dir /data/cluster create \
  --label team-mount --for mount --view team --ro

# Inspect key metadata without revealing the secret
grovefs apikey --meta-dir /data/cluster list --view team

# Rotate: keep id, label, scope, view binding, and audit history; replace only the secret
read -r -p "Key id: " KEY_ID
grovefs apikey --meta-dir /data/cluster rotate --id "$KEY_ID"

# Revoke: keep audit attribution but reject future authentication
grovefs apikey --meta-dir /data/cluster revoke --id "$KEY_ID"
```

When the servers enable `--require-api-key`, clients pass `<id>:<secret>` through `mount --api-key "$KEY"`. A rotated secret stops working at the next handshake; revoking a key cuts off an established session within the 1-second recheck window.

### Start the web console

Configure the control-plane listener on `meta-server`, then start the standalone HTTP gateway. The control plane uses `50111`, not the mount plane on `50110`.

```bash
# Append to the meta-server command:
#   --control-listen 127.0.0.1:50111

grovefs web --control-server 127.0.0.1:50111 \
  --api-key-file /etc/grovefs/web-admin.key --listen 127.0.0.1:8787
```

Expected:

```text
grovefs web: management console on http://127.0.0.1:8787/
  control plane : 127.0.0.1:50111 (backend sqlite)
```

The default bind is loopback-only. For remote access, use an SSH tunnel or a TLS-enabled reverse proxy; do not expose the plaintext HTTP console directly to the internet.

### Remote operations and observability

These commands bypass FUSE and inspect topology, capacity, orphaned objects, and view state directly. `ADMIN_KEY` is an admin-scope `<id>:<secret>` pair; `gc` only scans by default and does not delete objects.

```bash
# Show registered nodes and roster status
grovefs manager status --server 10.0.0.5:50055 \
  --join-key-file /srv/mgr/manager/join.key

# Measure the view tree and bytes; striped stores need every data-server
grovefs du --meta-server 10.0.0.5:50110 --view team \
  --data-servers 10.0.0.5:50100,10.0.0.8:50100

# Scan orphaned objects through the control plane and print JSON
grovefs gc --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" --data-servers 10.0.0.5:50100,10.0.0.8:50100 \
  --older-than 1h --json

# Rebuild the reference ledger and inspect session/resident state
grovefs refs --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" rebuild
grovefs view --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" \
  stats --view team --json

# Export metadata offline; migrate the actual bytes separately
grovefs view --meta-dir /data/cluster export --view team --out team.jsonl
```

## Current development focus

The current source version is **Cargo 0.1.0**. The master branch focuses on manager-based mount bootstrap, the five-page web console, remote governance, multi-meta-server sharding, elastic PostgreSQL pools, and the experimental treedb backend. Use [Releases](https://github.com/TechWander/GroveFS/releases) and [CHANGELOG.md](CHANGELOG.md) for release history; this README does not duplicate the full changelog.

## Community and contributing

- **Report issues**: [GitHub Issues](https://github.com/TechWander/GroveFS/issues) · [Gitee Issues](https://gitee.com/techwanderer/grovefs/issues)
- **File a useful report**: include your OS, GroveFS version, full command, minimal reproduction steps, and relevant logs; redact secrets and user data first.
- **Develop and test**: read [CONTRIBUTING.md](CONTRIBUTING.md) and the [extension-development section of the User Guide](USAGE.en.md#16-internal-mechanism-overview-and-extension-development-for-readers-who-change-the-code), then run the build, tests, and documentation checks.
- **Code of conduct**: be respectful, specific, and reproducible; report security issues privately according to [SECURITY.md](SECURITY.md), without public keys, tokens, or user data.

GroveFS is licensed under the [Apache License 2.0](LICENSE).

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=TechWander/GroveFS&type=Date)](https://star-history.com/#TechWander/GroveFS&Date)

Star History uses a public SVG API and needs no extra configuration. If it is rate-limited, generate a static SVG with the star-history CLI instead.

**If GroveFS helps you, a Star is the best way to show support.**
