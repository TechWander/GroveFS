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

GroveFS is a user-view distributed filesystem. File bytes live in a central store, while each user or agent mounts an independent directory tree through its own API key. Existing applications keep using familiar POSIX calls, so there is no application rewrite and no dependency on NFS. Metadata can live in embedded SQLite, PostgreSQL, or the experimental treedb backend, and the same binary scales from a single development machine to a multi-node deployment.

```text
$ grovefs mount --view team -m /mnt/team --manager 10.0.0.5:50055 \
    --deployment prod --roster-key-file /etc/grovefs/roster.key
$ ls /mnt/team
docs  datasets  workspace
$ cat /mnt/team/docs/readme.txt
hello from GroveFS
```

<!-- Release asset: replace this first-screen placeholder with a real assets/grovefs-demo.gif recording (mount → ls → cat) once it is available. The terminal flow above is runnable today and avoids a broken image link. -->

## Why GroveFS

- **One machine to many, without code changes**: manager, meta-server, and data-server can run together on one host or spread across many; clients keep using the same `grovefs mount` command.
- **User-view isolation**: every base view is an independent directory tree, and API keys can be bound to a view, read-only mode, owner, note, and TTL.
- **Transparent FUSE mounting**: shells, Python programs, build tools, and agent runtimes keep using POSIX operations such as `open`, `read`, `rename`, and `flock`.
- **One dataset, many shapes**: derived views provide read-only lenses, aliases hide storage names, forks share bytes while owning their structure, and per-mount layouts reshape what each client sees.
- **Operational building blocks**: a built-in five-page web console, audit logs, cross-client invalidation, distributed locks, SQLite primary/standby HA, multi-meta-server sharding, and elastic PostgreSQL pools.
- **Agent-native governance**: MCP exposes 10 view-management tools over stdio JSON-RPC, letting agents manage views without touching the database.

## Where it fits

- **AI agent sandboxes**: give each task or tenant its own view and revocable key while the agent works with ordinary filesystem calls.
- **Multi-tenant storage**: separate shared bytes, permission boundaries, and directory presentation for team spaces, project storage, and user-isolated cloud drives.
- **Personal cloud and self-hosted storage**: mount existing devices through FUSE and manage keys, grants, and audit trails in the web console.
- **A drop-in backend for existing tools**: let backup, indexing, analytics, and build scripts keep using standard file APIs.

## Quick start in 5 minutes

### Requirements

- Linux with working FUSE: `/dev/fuse` must exist, and non-root users normally need `fusermount` or `fusermount3`.
- A stable Rust toolchain. SQLite is bundled, so no database or `libfuse` development package is required.
- Three free ports: manager `50055`, meta-server `50053`, and data-server `50100`.

> The [Releases](https://github.com/TechWander/GroveFS/releases) page does not provide prebuilt binaries yet, so the steps below build from source. Gitee users can replace the clone URL with `https://gitee.com/techwanderer/grovefs.git`.

### Build, start, mount, and verify

```bash
git clone https://github.com/TechWander/GroveFS.git
cd GroveFS
cargo build --release

Y="$PWD/target/release/grovefs"
BASE="$HOME/.grovefs-demo"
MNT="$HOME/grovefs-demo"
mkdir -p "$BASE" "$MNT"

# 1) manager: declare the topology; the first serve creates join.key and roster.key
$Y --home "$BASE" manager define \
  --meta 127.0.0.1:50053 --data 127.0.0.1:50100
$Y --home "$BASE" manager serve --listen 127.0.0.1:50055 \
  >"$BASE/manager.log" 2>&1 &
MGR=$!
sleep 1

# 2) start the metadata and data services, then register them with manager
$Y meta-server --meta-dir "$BASE" --listen 127.0.0.1:50053 \
  --advertise-addr 127.0.0.1:50053 --register-with 127.0.0.1:50055 \
  --join-key-file "$BASE/manager/join.key" >"$BASE/meta.log" 2>&1 &
META=$!

$Y data-server --data-dir "$BASE" --listen 127.0.0.1:50100 \
  --advertise-addr 127.0.0.1:50100 --member-id 0 \
  --register-with 127.0.0.1:50055 --join-key-file "$BASE/manager/join.key" \
  >"$BASE/data.log" 2>&1 &
DATA=$!
sleep 1

# 3) create the view explicitly, then mount it; mount detaches by default
$Y view --meta-dir "$BASE" create --view alice
$Y mount --view alice --mountpoint "$MNT" \
  --manager 127.0.0.1:50055 \
  --roster-key-file "$BASE/manager/roster.key"

# 4) verify with standard POSIX tools
printf 'hello from GroveFS\n' > "$MNT/hello.txt"
ls "$MNT"
cat "$MNT/hello.txt"
mv "$MNT/hello.txt" "$MNT/renamed.txt"
cat "$MNT/renamed.txt"

# 5) unmount and stop the demo services
$Y umount -m "$MNT"
kill "$META" "$DATA" "$MGR" 2>/dev/null || true
```

The final commands print:

```text
hello.txt
hello from GroveFS
hello from GroveFS
```

This is an unauthenticated loopback demo. Before exposing the services, enable a server-side token or API key and restrict both the console and data plane to trusted networks.

## Feature map

| Capability | What it does |
| --- | --- |
| FUSE mounts | Resolve meta-server and data-server from a manager-signed roster, then use ordinary POSIX file APIs. |
| Four view types | base is a writable physical tree, derived is a read-only lens, alias is a writable public name, and fork is a byte-sharing tree with writable structure and read-only content. |
| Key management | Mint, list, read, rotate, and revoke keys with view binding, read-only switching, owner, note, and TTL. |
| Audit logs | Record key, MCP, and remote-governance calls, with configurable retention and purging. |
| Web console | Five pages: overview, views, keys, accounts and grants, and audit. |
| Remote governance | Use `meta-server --control-listen` and an admin key to operate a remote deployment without database credentials. |
| Multiple backends | SQLite needs no external database, PostgreSQL uses one schema per view, and treedb is an experimental standalone engine backend. |
| High availability | SQLite supports primary/standby, sync or async replication, and witness arbitration; PostgreSQL HA is delegated to PostgreSQL itself. |
| Sharding and scale | Multiple meta-servers shard views through a placement table; multiple data-servers stripe bytes in 16 MiB chunks by default, with `mount --stripe-bytes` for new objects; PG pools support warm floors, burst growth, and idle reaping. |
| Data tooling | Zero-copy import, `du` capacity reports, offline GC, `refs rebuild`, `view stats`, `view export`/`import`, directory pagination, and READDIRPLUS. |
| Consistency and locks | Cross-client invalidation and `flock`/`fcntl` advisory locks by default; use `mount --no-cache` for zero TTL and page-cache bypass. |
| CLI | `manager`, `meta-server`, `data-server`, `mount`, `umount`, `view`, `apikey`, `web`, `mcp`, `import`, `gc`, `du`, `refs`, and more. |
| MCP | Expose 10 view-governance tools over stdio; the control plane only, with no filesystem mount. |

## Deployment guide

All three deployment tiers share the same client protocol and mount command. The differences are in server topology and metadata backend.

### Single-machine development

The quick start above is the shortest path: four processes on one host, loopback addresses, and embedded SQLite with no external database. See the [User Guide](USAGE.en.md) or [docs/deploy.html#s11](docs/deploy.html#s11) for the full walkthrough.

### Docker image

The repository includes a [Dockerfile](Dockerfile) that builds an image with the servers and CLI:

```bash
docker build -t grovefs:local .
docker run grovefs:local --help
```

The image runs as a non-root user by default. FUSE inside a container still requires `/dev/fuse` from the host and the relevant device permissions; for production, use one of the deployment topologies below.

### Distributed SQLite

```bash
grovefs --home /srv/mgr manager define --name prod \
  --meta 10.0.0.5:50110 --data 10.0.0.5:50100
grovefs --home /srv/mgr manager serve --listen 0.0.0.0:50055
grovefs view --meta-dir /data/cluster create --view team
grovefs meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 \
  --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.5:50055 \
  --join-key-file /srv/mgr/manager/join.key --deployment prod
grovefs data-server --data-dir /data/cluster --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.5:50100 --register-with 10.0.0.5:50055 \
  --join-key-file /srv/mgr/manager/join.key --deployment prod
```

For production, also configure a token or API key, systemd units, and primary/standby HA. See [Distributed SQLite deployment](docs/deploy.html#s12).

### PostgreSQL production

```bash
grovefs --home /srv/mgr manager define --name prod \
  --meta 10.0.0.5:50110 --data 10.0.0.5:50100
grovefs --home /srv/mgr manager serve --listen 0.0.0.0:50055
grovefs view --meta-store postgres://grove:CHANGE_ME@10.0.0.9:5432/grovefs \
  create --view team
grovefs meta-server --meta-store postgres://grove:CHANGE_ME@10.0.0.9:5432/grovefs \
  --listen 0.0.0.0:50110 --advertise-addr 10.0.0.5:50110 \
  --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key \
  --deployment prod
grovefs data-server --data-dir /data/cluster --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.5:50100 --register-with 10.0.0.5:50055 \
  --join-key-file /srv/mgr/manager/join.key --deployment prod
```

In PostgreSQL mode, view names are limited to 25 bytes. GroveFS-native `--role`/`--peer`/`--witness` options are mutually exclusive with the PG backend; high availability, backups, and PITR belong to PostgreSQL. See [PostgreSQL deployment](docs/deploy.html#s13).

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
grovefs umount -m /mnt/team
```

The manager participates only during mount bootstrap and is not on the data IO path, so a manager outage does not disturb an established mount.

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

Configure `--control-listen` on `meta-server`, then start the standalone HTTP gateway:

```bash
grovefs web --control-server 127.0.0.1:50054 \
  --api-key-file /etc/grovefs/web-admin.key --listen 127.0.0.1:8787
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
  --data-servers 10.0.0.5:50100

# Scan orphaned objects through the control plane and print JSON
grovefs gc --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" --data-servers 10.0.0.5:50100 \
  --older-than 1h --json

# Rebuild the reference ledger and inspect session/resident state
grovefs refs --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" rebuild
grovefs view --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" \
  stats --view team --json

# Export metadata offline; migrate the actual bytes separately
grovefs view --meta-dir /data/cluster export --view team --out team.jsonl
```

## Architecture at a glance

```text
 AI Agent / CLI / POSIX application
              |
         POSIX system calls
              |
       mount process (FUSE)
         |            |
   Metadata RPC    Data RPC
         |            |
    meta-server   data-server
         |            |
  SQLite / PG /    blocks/
  treedb engine    local or striped storage
         ^
         | signed roster (mount bootstrap only)
      manager
```

- **meta-server** owns directory trees, inodes, locks, view definitions, keys, and audit records.
- **data-server** owns the bytes; the manager can declare multiple data-servers as stripe members.
- **manager** issues and verifies deployment topology only; it does not proxy file reads or writes.
- **Clients** keep no authoritative metadata or bytes locally; caches are disposable accelerators.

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
