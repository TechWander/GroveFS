GroveFS · User-view FUSE filesystem

# From zero to expert handbook

Data is stored once; each user mounts and sees their own directory tree: the tree shape is customizable, the bytes are stored once. The handbook has 24 chapters, arranged linearly as "quick start → working with views & config → how it works → operations → deep water → appendix → PostgreSQL special". Get it running first, then understand the design, then operate it; numbering is continuous. No need to read cover to cover — just pick your lane below.

[中文](docs.md)

- [**① First contact**](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) *Never touched FUSE / object storage: build the mental model first, get it running locally in 5 minutes, and see how the four view kinds are created.* (route: §1 → §2 → §7 → §8)
- [**② Heading to production**](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) *Topology planning → deployment checklist → three-VM hands-on → copy-paste scenarios → inspection & backup: one go-live path you can accept item by item.* (route: §4 → §5 → §7 → §6 → §15 → §16)
- [**③ Managing views & permissions**](#8-·-creating-and-using-views-·-beginner) *Create base views, mount, derive / alias / fork, shared permissions, display lenses, config precedence.* (route: §8 → §9 → §11 → §14)
- [**④ Hacking the code / tuning**](#17-·-architecture-and-principles-·-expert) *Three-layer traits, the wire protocol, HA fencing, performance methodology and measured floors.* (route: §17 → §18 → §20 → §21)

- Language **Rust**
- FUSE **fuser 0.18** multi-threaded
- Metadata **SQLite** (rusqlite bundled) or **PostgreSQL** (`--meta-store postgres://…`, multi-instance registry + placement + `view move`)
- Transport **custom TCP frames** (not NFS/gRPC)
- Whole board **47 gated stages** (build + unit + 45 suites; each stage judged by `SUMMARY: pass=N fail=0`; **bench** only reports throughput, never gates)

## Feature map · full feature index · for lookup

Find the entry point by "what I want to do": left column is the task, middle is the **CLI command** and its equivalent **MCP tool**, right column jumps to the detailed chapter. Every chapter follows the same pattern — **what problem it solves → full command and flags → real terminal output → boundaries and pitfalls**.

| What I want to do | Entry (CLI · MCP) | Details |
| --- | --- | --- |
| **Get it running first** |  |  |
| See it work locally in 5 minutes (two services + one mount) | `grovefs view create` → start `data-server`/`meta-server` → `mount` → `umount` | [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) |
| Pre-build a custom directory skeleton | `view --meta-dir D create --view V --manifest M` | [§3](#3-·-pre-build-directory-hierarchies-with-a-manifest-·-beginner) |
| Bring an existing on-disk directory under management (**zero-byte copy**) | `grovefs import --view V --source DIR` | [§14.1.1](#1411-bringing-in-large-existing-datasets-zero-copy-·-grovefs-import-is-the-first-choice) / [§14.7](#147-zero-copy-intake-of-existing-data-·-grovefs-import-·--the-directory-stays-where-it-is) |
| Slim down long commands (env vars + config file) | `GROVEFS_*` / `~/.config/grovefs/grovefs.conf` | [§9](#9-·-slim-commands--configuration-·-readable-from-zero) (syntax and examples in [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner)) |
| **Going to production** |  |  |
| Multiple machines sharing the same view tree | `data-server` + `meta-server` | [§4](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner) / [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) |
| Clients that don't want to copy two cluster coordinates (mount bootstrap) | `manager define/serve/status` + `mount --manager` | [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address) |
| systemd residency, firewall, item-by-item acceptance | unit templates + `ufw/firewalld` + acceptance checklist | [§5.4–§5.7](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) |
| Switch metadata to a PostgreSQL backend | `--meta-store postgres://…` everywhere | [§11.2](#11-·-shared-views-and-the-permission-model-·-advanced) / [§5.9](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) / [§6.4](#6-·-six-scenarios-copy-them-verbatim-·-beginner) |
| Capping PG connections: multi-instance scale-up / moving an existing view to another instance | `--meta-store file:registry` + `--pg-instance` / `view move` | [§24](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced) |
| A mounted-but-idle view still holds 12 PG connections | `meta-server --pg-*-pool[-max]` + `--pg-pool-idle-secs`; per-view `view pool` | [§24.1](#241-connection-economics-the-warm-floor-and-the-retain-ceiling-and-the-three-solutions) |
| **How to pick a backend**, the same task written for each | five hard metrics + a 17-row command table | [§4.1](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner) / [§22.1](#22-·-command-quick-reference-·-everyones-cheat-sheet) |
| Primary/standby HA with real fencing | `meta-server --role/--peer/--sync-repl/--witness` | [§18](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert) / [§5.8](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) |
| One meta-server can't keep up: split views across several meta-server processes | `meta-server --control-plane --shard-ring/--shard-id` · `view move --to-meta` | [§5.10](#510-multi-meta-server-sharding-one-pg-control-plane-n-meta-server-processes) |
| Copy a full scenario end to end (with real terminal transcripts) | Scenarios A–F: minimal local cluster / sharing / permissions / PG / HA / ops | [§6](#6-·-six-scenarios-copy-them-verbatim-·-beginner) |
| Only one database, wanting one complete deploy-to-acceptance path | One path per backend: deploy → use → operate → accept | [§6.9](#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance) |
| **View governance** |  |  |
| Show the same view in different shapes to A/B (per-mount only) | `mount --layout rules` | [§14.5](#145-display-lens-·-mount---layout-rulestxt) |
| Define a read-only shape server-side (consistent for all clients, hot-reloadable) | `view define` · MCP `define_derived_view` | [§14.6](#146-server-side-derived-views-·-grovefs-view-define-·--·-mount---view-derived-name) |
| A different outward name, whole tree still writable (**name governance**) | `view alias` (`--retire` rotates with no gap) | [§14.8](#148-pure-aliases-name-governance-·-grovefs-view-alias) |
| An independent tree: restructure freely, content read-only (**structure governance**) | `view fork` · MCP `fork_view` | [§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork) |
| Mount just a small slice of a base view, renaming along the way | `view graft` · MCP `graft_view` | [§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork) |
| See which views exist / what a tree actually looks like | `view list` · MCP `list_views` / `get_view` / `list_view_tree` | [§14.9](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp) |
| Migrate a single view to another machine or OS | `view export` + `view import` | [§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import) |
| Delete one definition / delete a whole base view and reclaim bytes | `view rm --name F` / `view rm --name F --base` | [§14.8.3](#1483-deleting-a-whole-base-view-bytes-included-·-grovefs-view-rm---base) |
| Let agents curate their own data listings | `grovefs mcp` (stdio JSON-RPC, **10 tools**) | [§14.9](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp) |
| **Permissions & audit** |  |  |
| Lock down interfaces and mounts, revoke per caller | `apikey create/list/secret/revoke/rotate/set-ro/calls/update` | [§14.9.1](#1491-putting-a-lock-on-the-interface-and-on-the-mounts-api-key-authentication-scope-partitioning-and-call-auditing--·-grovefs-apikey-·-) / [§11](#11-·-shared-views-and-the-permission-model-·-advanced) |
| Govern the same metadata from any machine (account key instead of DB password) | `meta-server --control-listen` + `view`/`apikey`/`refs --control-server --api-key` | [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-) |
| Manage views and keys in a browser, granting accounts a slice of base views | `grovefs web` + `web account`/`web grant` | [§14.9.3](#1493-managing-views-and-keys-in-the-browser-and-parceling-base-views-out-to-accounts-the-web-console--·-grovefs-web-·-) |
| Read-only mount / zero-cache strong consistency | `mount --ro` / `mount --no-cache` | [§12](#12-·-cross-client-consistency-·-advanced) |
| **Data plane** |  |  |
| Multi data-server striping (aggregated capacity / bandwidth) | multi-address data set declared in manager (`manager define --data A,B`), mounts resolve it from the roster | [§13.2](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) |
| Reconcile a broken ref ledger / objects nobody released | `refs rebuild` (same name on both backends: plain run on SQLite; PG adds `--meta-store postgres://…` (recomputes `grovefs_refs.holders`)) | [§13.3](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) |
| Diagnose/reclaim orphan objects (offline) | `gc --meta-dir D [--data-dir R] [--apply]` | [§13.3](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) / [§16.8](#168-honest-words-on-capacity-and-reclamation--post-change-regressions) |
| See exactly what is stored in metadata (tables / columns / indexes / ledger) | `sqlite3 meta/<view>/<view>.db`; the 13 keys written by `view export` | [§13.1.1](#1311-what-the-metadata-database-actually-stores-three-tables--one-shared-ledger) |
| Backup, restore, migrate | five-step cold copy / `pg_dump` / `view export` | [§13.4](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) / [§16.2–§16.3](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced) |
| After moving machines, verify bytes are complete / replace one data-server's IP | `gc` compares `refs` vs `matched`; in-place replace that entry in the `-o data=` list | [§13.1](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) / [§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import) / [§16.7](#167-troubleshooting-quick-reference) |
| Fast disk-usage counts (**500–1000× faster than `du -sh`**) | `grovefs du --view V (--meta-dir D \| --meta-server A --data-servers A \| --meta-store U --data-servers A) [--total]` | [§13.5](#135-fast-disk-usage-accounting--·-grovefs-du-·-) |
| **Operations & troubleshooting** |  |  |
| Where the logs are, how to read them, where to look when things break | four log classes + symptom routing table | [§15](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced) / [§16.7](#167-troubleshooting-quick-reference) |
| Performance observation and rate limiting | `--stats*` / `--bw-read` `--bw-write` / `--cache-ttl` | [§19](#19-·-authentication--read-only--performance-mechanisms-·-expert) / [§21](#21-·-performance-tuning-methodology-·-expert) |
| Inspection, upgrades, credential rotation, adding a view | five daily chores + rotation and rollback flows | [§16](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced) |
| How to verify after a change | `bash .build-bin/run_all.sh` full-board regression | [§15.5](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced) / [§16.8](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced) |
| **Expert** |  |  |
| Reading the code: trait extension points and the wire protocol | `src/meta.rs` / `src/store.rs` / frame-format table | [§20](#20-·-internals-and-extension-development-·-expert) |
| Adding a new backend | contract tests + trade-off checklist | [§20.3](#20-·-internals-and-extension-development-·-expert) |
| Making tuning decisions with data | five-step loop + knob checklist + measured floors | [§21](#21-·-performance-tuning-methodology-·-expert) |

> **Don't conflate the two `import`s**: the top-level `grovefs import` is the data entry point for "**bringing an on-disk directory under management**" ([§14.1.1](#1411-bringing-in-large-existing-datasets-zero-copy-·-grovefs-import-is-the-first-choice) / [§14.7](#147-zero-copy-intake-of-existing-data-·-grovefs-import-·--the-directory-stays-where-it-is)); `grovefs view import` is the migration entry point for "**loading back the metadata JSONL produced by `view export`**" ([§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import)).

> **CLI and MCP share one implementation**: `view define / alias / fork / graft / rm` and their same-named MCP tools share flag semantics and rejection wording (**byte for byte**) — only the entry differs: humans type CLI in a terminal, agents go through MCP ([§14.9](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp)).

## PART I · Quick start · run it and deploy it

First get it running locally in 5 minutes, then go to production by shape: minimal local cluster → one storage server → multiple storage servers (striping) → HA; authenticate with a shared token or revocable API keys; both SQLite and PostgreSQL backends have their own recipes. Finally, string the commands together on a three-VM lab (gfs1 / gfs2 / gfs-client) for a complete walkthrough.

## 1 · Ground-up primer · absolute beginner

> **Chapter goal**In five minutes, explain in plain words what a view, an object, a mount, and metadata each are.**Prerequisites**none (start from zero).**Skippable**Readers familiar with the Linux storage stack can jump straight to §10.

Never touched FUSE, object storage, or cluster operations? Spend five minutes on this section before starting — the rest of the handbook assumes you have the six mental models below. Readers already familiar with the Linux storage stack can jump straight to [§10](#10-·-what-it-is-core-concepts-and-the-four-view-kinds-·-readable-from-zero).

### Six keywords, one sentence each

| Term | One-sentence explanation | Its counterpart in GroveFS |
| --- | --- | --- |
| **Filesystem** | A set of rules that organizes disk bytes into "directories + files + permissions". | The directory you `mount` and access with `ls/cat` is its entry point. |
| **Mount** | "Attach" a filesystem onto an empty directory; from then on all reads/writes through that directory are handled by it. | `grovefs mount --view alice -m /mnt/alice --manager H:50055 --roster-key-file F` (the two service coordinates resolve only from the manager's signed roster, §4.2/§8.2): every operation under `/mnt/alice` is then intercepted by the GroveFS client. |
| **FUSE** | The "userspace filesystem" mechanism: no kernel module needed — an ordinary process can implement a filesystem (the kernel forwards requests to it). | The GroveFS mount process is exactly such a FUSE server (built on Rust's `fuser` library), so installation is a single binary with no kernel module. |
| **Object storage** | No "directory tree" is stored — only whole blobs (objects) each with a unique key, read and written by key. | `blocks/<bucket>/<UUID>`: a file's bytes become one object, and the tree only records that key (`data_ref`). |
| **Metadata** | "Data about data": file names, hierarchy, sizes, permissions, timestamps — but not the file contents themselves. | Each view is an independent directory tree, stored in `meta/<view>/<view>.db` (SQLite) or one PG schema. |
| **View** | GroveFS's core invention: an independent directory tree + its permission gate. The name is arbitrary and unrelated to Linux user names. | `--view alice`: whichever view you mount is the only tree you can see; different views are mutually invisible. |

### What problem does GroveFS actually solve? (one concrete example)

The pain of the traditional approach: to share one body of observation data between groups A and B, you either copy the whole tree for each (double space, changes out of sync) or share one tree (each side sees the other's files, deletions hurt both). GroveFS's answer: **bytes are stored once, one directory tree per user** — A and B each `mount --view` their own tree, and the same file can be referenced by both trees at once; if A removes its name while B still references it, the bytes are not reclaimed (cross-view reference ledger, see §13.3). Add a "display lens" (§14.5) and you get: one tree, reviewers see only docs/, admins see everything.

### What you do (and don't) need to know

#### Needed

Comfort with a Linux terminal, `cd/ls/mkdir/cp`, and copy-pasting commands. A bit of `sudo` and systemd helps but isn't required — §5 spells out every unit file so you can copy it verbatim.

#### Not needed

No kernel-module programming, no NFS/Lustre installation, no PostgreSQL experience (the SQLite default has zero external dependencies), and no Rust knowledge (as long as you only use it, not modify it).

#### Minimum hardware

A single ordinary Linux machine (kernel ≥ 4.5, the default on nearly every distro) runs the minimal cluster — both services and the mount on one host; multi-machine deployment only needs a few identical machines on a LAN, no special hardware.

### Glossary (beginner quick reference)

| Term used in this handbook | Meaning |
| --- | --- |
| `--home` | The default storage root for node-side verbs (`view create`/`gc`/`import`/`apikey`/`du`) and for the two services themselves. Mounting **never reads it** — a mount's two service addresses resolve only from the `--manager`'s signed roster ([§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)); hand-typed `--meta-server`/`--data-servers` have been removed from `mount`. |
| `data-server` / `meta-server` | The two central service processes: the former owns bytes (object storage), the latter owns directory trees (metadata). Clients **do not point at these addresses** when mounting — point `mount --manager` at the bootstrap service only, and it resolves the pair. |
| base view / derived view / alias / fork | The four view shapes: an independent storage tree (writable) / a read-only display lens / a renamed entry point with the whole tree writable / a reorganizable copy that copies directories but not bytes (one by one in §14). |
| token / API key | The two server-side admission gates: a shared passphrase (coarse) / per-caller credentials that are revocable, auditable, and bindable to views (fine). See §19. |
| `EROFS` / `EACCES` … | Shorthand for Linux error codes: "read-only filesystem", "permission denied", etc. Every appearance in this handbook comes with a plain-language gloss; the full action table is in [§16.7](#167-troubleshooting-quick-reference). |

> **Next step:** once the concepts click, read [§10](#10-·-what-it-is-core-concepts-and-the-four-view-kinds-·-readable-from-zero) for the full design picture, or jump straight to [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) to get your first view running in five minutes — circling back to concepts afterwards is perfectly fine.

[← back to the **feature map**](#feature-map-·-full-feature-index-·-for-lookup) · [next chapter →**§2 Five-minute start**](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner)

## 2 · Five-minute start (three services + one mount) · absolute beginner

> **Chapter goal**Get your first view running locally within 10 minutes: create a view → start manager and the two services → mount → read/write → umount.**Prerequisites**the six keywords from §1.**Skippable**Readers with an environment who just need the command syntax can go straight to the "daily operations quick reference".

Four processes on one machine — the bootstrap service manager, data-server, meta-server, plus the mount process — with a single storage-root directory is the fastest shape to get started: `--meta-dir` holds directory trees, `--data-dir` holds bytes, and they may even be the same directory; the topology is declared once by the manager, and clients never copy addresses.

```bash
Y=./target/release/grovefs
D=/data/myfs                          # 存储根：blocks/(字节) 与 meta/(目录树) 都在这个目录下

# 1) 建两个用户的视图(直连元数据后端,不经 meta-server 转发)
$Y view --meta-dir $D create --view alice
$Y view --meta-dir $D create --view bob

# 2) 起引导服务 manager:先声明这台集群的拓扑,再 serve(首个 serve 会铸 join.key/roster.key 于 $D/manager/)
$Y --home $D manager define --meta 127.0.0.1:50053 --data 127.0.0.1:50100
$Y --home $D manager serve --listen 127.0.0.1:50055 &

# 3) 起两个服务(同一台机器即可;各自向 manager 注册;生产用 systemd 托管,见 §5)
$Y data-server --listen 127.0.0.1:50100 --data-dir $D --register-with 127.0.0.1:50055 --join-key-file $D/manager/join.key &
$Y meta-server --meta-dir $D --listen 127.0.0.1:50053 --register-with 127.0.0.1:50055 --join-key-file $D/manager/join.key &

# 4) 挂载(默认转后台:挂载点就绪即返回,只打一行摘要;前台附着用 --foreground)。坐标只从 manager 解析,客户机不抄地址
$Y mount --view alice -m /mnt/alice --manager 127.0.0.1:50055 --roster-key-file $D/manager/roster.key
$Y mount --view bob   -m /mnt/bob   --manager 127.0.0.1:50055 --roster-key-file $D/manager/roster.key

# 5) 像普通目录一样读写、建自定义层级
mkdir -p /mnt/alice/projects/2026
echo "年度报告" > /mnt/alice/projects/2026/报告.txt
ls /mnt/bob                                      # bob 看不到 alice 的文件

# 6) 卸载
$Y umount --mountpoint /mnt/alice
```

> **No mount without manager bootstrap**: a `mount`'s two cluster coordinates resolve only from the deployment's manager — `--manager HOST:PORT --roster-key-file F` (or env `GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE`) fetches the signed roster and resolves, in one step, the metadata service (an ordered failover list) and the data service (the full stripe member set) ([§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)). Hand-typed `--meta-server`/`--data-servers` have been removed from `mount`; no authoritative data ever lands on the client, which is why this command has no `--home`.

> **View isolation**: /mnt/alice and /mnt/bob are two independent trees, mutually invisible; the hierarchy (nested mkdir) is entirely yours to define.

### Daily operations quick reference (one-liners once the config file exists)

Assume `~/.config/grovefs/grovefs.conf` already carries `GROVEFS_MANAGER` / `GROVEFS_ROSTER_KEY_FILE` (mount bootstrap) plus `GROVEFS_META_SERVER` / `GROVEFS_DATA_SERVERS` (node-side verbs like du/gc) / `GROVEFS_API_KEY` / `GROVEFS_META_STORE`; none of the commands below carry addresses or credentials. Written in full, that file looks exactly like this (`chmod 600` if it holds secrets; all values are illustrative coordinates):

```bash
# ~/.config/grovefs/grovefs.conf —— 本节速查命令都指向这一份坐标
GROVEFS_MANAGER=10.3.10.170:20055              # mount 的唯一坐标来源：从它解析出下面两个服务（§4.2）
GROVEFS_ROSTER_KEY_FILE=/etc/grovefs/roster.key # 验 roster 签名的 key（64 hex）；缺它 mount --manager 拒挂
GROVEFS_META_SERVER=10.3.10.170:20053        # 元数据服务地址：仅供 du/gc 等节点侧动词使用（已不再驱动 mount）
GROVEFS_DATA_SERVERS=10.3.10.170:20100        # data-server 地址：仅供 du/gc 使用（已不再驱动 mount；多节点用逗号列表）
GROVEFS_API_KEY=9f2c4a7e1b3d5f802468ace0:2468ace013579bdf0f135792468ace013579bdf0  # grovefs apikey create 出的 id:secret 原文（库里存了可逆副本，apikey secret 可读回）
GROVEFS_META_STORE=postgres://grovefs:pw@10.3.10.170:5432/grovefs  # 仅 PostgreSQL 后端写；用 SQLite 就删掉此行，控制面改走 --meta-dir
```

```bash
── 挂载 / 卸载 ──
grovefs mount --view alice -m /mnt/alice           # 普通读写
grovefs mount --view alice -m /mnt/alice --ro      # 只读
grovefs umount --mountpoint /mnt/alice

── 磁盘用量（比 du -sh 快 500–1000×） ──
grovefs du --view alice --total                      # 一行总量
grovefs du --view alice --depth 1                    # 一级子目录展开
grovefs du --view alice --bytes | sort -rn | head    # 前 10 大文件/目录
grovefs du --view alice --path /data/sets --depth 2  # 看某个子树

── 视图管理 ──
# 本块与元数据后端无关（配置文件已给坐标）；直连时 SQLite 加 --meta-dir D、
# PG 加 --meta-store postgres://…，其余参数原样（两档全表见 §22.1）
grovefs view list
grovefs view define --name lens_docs --base team --rules l.rules
grovefs view fork --name lab --base team
grovefs view alias --name bias_public --real team
grovefs view rm --name lens_docs

── 服务启动（服务端机，一般 systemd 托管） ──
grovefs data-server --data-dir /data/gfs --listen 0.0.0.0:20100 --token mysecret
grovefs meta-server --meta-dir /data/gfs --listen 0.0.0.0:20053 --token mysecret
# PG 后端把此句的 --meta-dir 换成 --meta-store postgres://user:pw@localhost:5432/grovefs（PG 下服务端本地不落权威数据，--meta-dir 可省，见 §6.9/§7.3）

── 直读 SQLite 的 du （运维机不连服务时） ──
grovefs du --view alice --meta-dir /data/myfs --total   # 字节默认取同一根下的 blocks/

── 查看 PG 后端 du（运维机直连 PG） ──
grovefs du --view main --meta-store postgres://grovefs:pw@10.3.10.170:5432/grovefs \
    --data-servers 10.3.10.170:20100 --depth 1
```

> **Without a config file**: **mounting** points only at the bootstrap service, `--manager HOST:PORT --roster-key-file F` (or env `GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE`, see [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)); only **node-side verbs** (`du`/`gc`/`view` etc.) take per-command `--meta-server HOST:PORT --data-servers HOST:PORT --api-key ID:SECRET` (or the matching env vars). `du` also accepts `--meta-token` (metadata side) / `--data-token` (data side).

### Which route should I follow? (deployment-shape locator table)

| My situation | Pick this shape | Steps to run | Pass criterion (see this and you're done) |
| --- | --- | --- | --- |
| One person, one machine, just trying it | Minimal local cluster (four processes on one host: manager + two services + mount) | This section §2: view create → start manager and both services → mount → read/write | `ls /mnt/alice` shows the files you created; `/mnt/bob` does not |
| A team's machines sharing one data set | Central cluster (SQLite backend, zero external deps) | §5 hands-on deployment, or copy §6 scenarios A–C | Check off §5.7's acceptance list line by line; a write on machine A is instantly visible on B |
| You need database-grade HA / backup / PITR, or parallel metadata writes | Central cluster (PostgreSQL backend) | §6.4 switch steps (mutually exclusive with the built-in HA — leave that to PG) | `psql` can count rows in the `grovefs_v_<hex>` schema |
| The central services must not go down | HA primary/standby meta-server | §5.8 / §6.5 failover drill | Kill the primary: client mounts stay up, switch to the standby, reads/writes continue |
| An existing directory tree (TB scale) to bring under management | `grovefs import` zero-copy registration | §14.7 (hardlink fast path on the same disk, automatic copy fallback across disks) | `ls` shows every file and no duplicates appeared under `blocks/` |
| Agents / automation reshaping data listings | The MCP governance interface | wire-up in [§14.9](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp) + frame-level examples in [§14.12](#1412-hands-on-recipes-and-best-practices-complete-frames-and-command-sequences-you-can-paste) | `tools/list` shows the ten tools; after publishing a lens, a mount shows the new shape |

> **Common beginner snags (all with clear exits):** ① `/mnt/alice` need not be empty to mount (an empty dir is recommended; on a non-empty one the old content is "covered", not lost); ② `Permission denied` on mount → confirm read/write access to `/dev/fuse`, or use `sudo`; ③ commands getting longer and longer → slim them with a config file / env (see the note below).

> **Slim commands**: precedence is always **CLI > env > config file > default**; `~/.config/grovefs/grovefs.conf` (`KEY=VALUE` format) is read automatically at startup. The full key table, default locations, and systemd recipes are in [§9 Slim commands & config](#9-·-slim-commands--configuration-·-readable-from-zero).

### Four real-world styles (bare flags / env / config file / shell function)

| Scenario | Key point | Minimal copy-paste form |
| --- | --- | --- |
| Remote mount (SQLite + API key) | Addresses and key can be picked up by env/config; once they are in `~/.config/grovefs/grovefs.conf` all that remains is `mount --view main -m /mnt/main` | `export GROVEFS_META_SERVER=10.3.10.170:20053 GROVEFS_DATA_SERVERS=… GROVEFS_API_KEY=…:…` |
| Remote mount (PostgreSQL backend) | Control-plane commands (`view define`/`apikey`/`mcp`) must also be pointed at the same URI, otherwise they edit local files and appear to "have no effect"; one `GROVEFS_META_STORE` line catches all of it | `export GROVEFS_META_STORE='postgres://user:pw@host:5432/db'` |
| Server startup (systemd) | `EnvironmentFile=/etc/default/grovefs` shared by both units; secrets stay out of unit text and `ps`; `LimitNOFILE=65535` is mandatory (see §5.4) | `ExecStart=… meta-server --meta-store "$GROVEFS_META_STORE"` (data-server never reads PG, so no `--meta-store`) |
| shell function wrapper | On boxes with many views, wrap the high-frequency commands | `gfs-mount() { grovefs mount --view "$1" -m "/mnt/$1"; }` |

#### Precedence and pitfalls

| Layer | When to use | Caveat |
| --- | --- | --- |
| CLI `--xxx` | ad-hoc overrides; scripts pointing at different views one-off | highest precedence, beats env and config file |
| `export GROVEFS_XXX` | pin an address and key for one shell session | visible only to children of the current shell; a new tty must re-export |
| `~/.config/grovefs/grovefs.conf` | your personal machine's fixed service address and key | loaded automatically; `chmod 600` is a hard contract once the file holds a password |
| systemd `EnvironmentFile=` on `/etc/default/grovefs` | resident service deployments (same config across machines) | not mutually exclusive with `~/.config`; systemd does not read it automatically — the unit must declare it |

> **Backend-specific syntax differences (one locator table)**: the two data columns below are the two backends; the "how to write" column lists only what each backend needs *extra* — common parts are not repeated.

| Item | SQLite backend | PostgreSQL backend |
| --- | --- | --- |
| Server startup | `meta-server --meta-dir /data/gfs` | `meta-server --meta-store postgres://…` (heart swap: `--meta-dir` becomes `--meta-store`; on PG the server keeps no authoritative data locally, §5.9/§6.9/§7.3) |
| Control-plane commands | by default write local `.layout` definitions (nested lands in the base-view directory, flat in `meta/views/`), no extra flags | must carry `--meta-store URI` or `GROVEFS_META_STORE=URI`, otherwise they write to local files and the server never sees them |
| API-key storage | `meta/_control/api_keys.db` (sibling of `--meta-dir`) | shared table `grovefs_control.api_keys`; `data-server --meta-dir` can be ignored |
| Base-view deletion | `view rm --base` works (deletes `meta/<V>/<V>.db`, rebuilds `refs.db` from the surviving trees, reclaims bytes nobody holds) | `view rm --base` works — in **one transaction** it first settles the ledger (decrement `grovefs_refs.holders` per key, delete rows at zero) then `DROP SCHEMA grovefs_v_<hex> CASCADE`; after commit it reclaims `blocks/` bytes using the `data_ref` list read before deletion. PG DDL is transactional, so there is no "tree gone, ledger still there" intermediate state; a bare `DROP SCHEMA` is the opposite: the ledger forever over-counts, and that view's ref list vanishes with the schema (§13.3) |
| Backup | stop and copy `meta/<V>/<V>.db`; hot copy via `.backup`/`VACUUM INTO` | `pg_dump` / streaming replication / PITR; `backup_to_bytes` deliberately errors out |
| HA primary/standby | `--role standby --peer --sync-repl --witness` available | mutually exclusive with the built-in HA (PG already has its own HA story) |
| du command | `--meta-dir D --data-dir D` (local) or `--meta-server HOST:20053 --data-servers HOST:20100` (remote) | `--meta-server HOST:20053 --data-servers HOST:20100` (backend-agnostic) or an ops box connecting directly: `--meta-store URI --data-servers HOST:20100` |
| View-name limit | no 25-byte limit (the name goes straight into a file name) | 25-byte limit (schema names must be hex) |

> **When to write env vars directly instead of a config file**: a throwaway box mounted once, or a CI environment torn down right after writing — a shell line is more direct than one more file; or declare each line with `Environment=` inside a systemd unit — no `EnvironmentFile=`, the unit stays self-contained and readable.

[← previous**§1 Primer**](#1-·-ground-up-primer-·-absolute-beginner) · [next chapter →**§3 Pre-built hierarchies**](#3-·-pre-build-directory-hierarchies-with-a-manifest-·-beginner)

## 3 · Pre-build directory hierarchies with a manifest · beginner

> **Chapter goal**Lay down the directory skeleton in one shot at view-creation time (two directives: mkdir / touch).**Prerequisites**§2 ran one view successfully.**Skippable**If you don't need a skeleton, go straight to §4.

`view create --manifest` lays down the directory skeleton in one shot at view creation. Each line is exactly one of two directives: `mkdir <path>` or `touch <path>`; a leading `#` marks a comment.

```bash
# seed.txt
mkdir projects
mkdir projects/2026
touch projects/2026/README.txt
```

```bash
$Y view --meta-dir $BASE create --view alice --manifest ./seed.txt
# 输出:applied seed manifest ./seed.txt
```

After mounting the pre-built hierarchy is immediately visible; repeated mkdir/touch is idempotent and never errors.

[← previous**§2 Five-minute start**](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) · [next chapter →**§4 Production topology**](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner)

## 4 · Production topology: central storage + multi-client LAN mounts · beginner

> **Chapter goal**Understand the two-service split and the multi-client remote-mount topology.**Prerequisites**§2's minimal cluster runs.**Skippable**Skip if you are only experimenting on one machine; to deploy, go straight to §5.

The real-world setting: data lives on a central cluster, many clients mount over the LAN, and the same user sees the same authoritative view across machines. It splits into two services:

```text
# ===== 中心节点 =====
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110
# 视图名必须先显式建树，否则挂载会在 M_OPEN 处被拒（无开关）
$Y view --meta-dir /data/cluster create --view alice

# ===== 每台客户机(远程挂载不需要 --home,本地什么都不落) =====
$Y mount --view alice \
     --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

| Option | What it does |
| --- | --- |
| `--manager host:port` + `--roster-key-file F` | the **only** coordinates a mount ever types by hand: both service addresses resolve from the manager's signed roster ([§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)); hand-typed `--meta-server`/`--data-servers` have been removed from `mount`. |
| data address from the roster | file IO crosses the network to data-server and never touches client-local disk (this is not NFS); a multi-address list → deterministic cross-server striping (see §13.2), declared by `manager define --data`. |
| meta address from the roster | views are served by the central meta-server → many clients mounting the same user = sharing one authoritative tree; the list may be an ordered failover list (primary dies, clients switch to the standby, see §18), declared by `manager define --meta`. |

Clients keep **no view copy and write nothing to local disk**: the mount's two coordinates resolve only from the manager's signed roster, so a remote mount **needs no `--home`** (passing it writes nothing) — bytes go straight to data-server, the view tree straight to meta-server, and all access control lives server-side.

> **A nonexistent view name is rejected outright**: the name must already have a tree or a governance definition (derived/alias/fork all count); otherwise the handshake is refused immediately and **the server writes nothing at all**; the refusal carries readable text (printed by the client, the same line in the server log), and with `--require-api-key` it also lands in the `apikey calls` audit. Creating a new view means **create first, mount later**: on SQLite use `view create` / `view import`; on PG use `view --meta-store postgres://… create` to build the schema (or restore from a dump). This rule has no switch. Details and measured output in USAGE §2.

### 4.1 SQLite or PG: five hard metrics first

A common misjudgment is "SQLite only lacks parallel writes", and the gap tends to be overstated: **SQLite's concurrent write throughput is about 4–6× lower than PG's** (a single serial writer caps it at that level; the earlier "two orders of magnitude" was caused by one fsync per op on the cross-view ledger `refs.db` — corrected in §4.1.1), while PG's write parallelism is likewise limited to disjoint rows within one cluster. The real dividing lines are **availability shape** and **scale ceilings**.

| Metric | SQLite (default) | PostgreSQL |
| --- | --- | --- |
| Write model | single writer (`BEGIN IMMEDIATE` mutual exclusion); reads run in parallel via WAL | 8 write + 4 read connections per view, parallel commits on disjoint rows, conflicts transparently retried by SSI |
| Write throughput (measured in this repo) | **767–1,109 ops/s** (N=1 1,109 / N=4 811 / N=8 767; concurrent writes still serialize on one writer) | **~4.6k ops/s** (N=4 peaks at 5,202; N≥8 dips slightly from retries; with prepared statements cached on write connections, N=1/4/8 give 3,048–3,118 / 4,784–5,202 / 4,518–4,680; `GROVEFS_PG_SYNC_COMMIT=off` reaches 6.3k again, at the cost described in §11) |
| Single-transaction ceiling | no hard gate | no hard gate |
| Availability | native HA: `--role/--peer/--witness` primary/standby + snapshot forwarding; single writer, switchover has a window | delegated to PG (streaming replication / PITR) |
| View scale | one view = one `.db` = one engine, roughly 10 + (read-pool−1)×~1.3 fds per view (engine read-pool warm floor = `READ_POOL_SIZE = 1`, burst retention cap `READ_POOL_RETAIN = 8`; `GROVEFS_SQLITE_READ_POOL` raises the warm floor); about four thousand views under 65535 | 12 connections per view by default (warm floor 8 write + 4 read; after `--pg-*-pool`/`--pg-*-pool-max` separate the floor from the burst cap, an idle view holds only the floor, and `grovefs view pool` overrides per view); `--pg-pool-idle-secs` reclaims above the floor and `--engine-idle-secs` evicts whole engines, then count by active views; if the active set still exceeds `max_connections`, move to the multi-instance registry + placement ([§24.4](#244-multi-instance-the-instance-registry--view-placement)) — capacity grows linearly with instances |

#### SQLite: the default

One storage box / a single center, a few hundred active views, metadata within a few GB. Zero-dependency single binary, the largest single transactions, native HA on demand.

#### PostgreSQL: when you need parallel writes

You want 8-way parallel writes (~4.6k vs ~0.8–1.1k), or you'd like to outsource HA / PITR / backup to the database. The connection wall is dissolved by two levers — `--engine-idle-secs` eviction and `--pg-*-pool[-max]` (floor/cap separation, §24.1); when the active set still exceeds it, move to the multi-instance registry + placement ([§24](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)).

> **On features, SQLite is the superset**: of the 20 governance capabilities, all work on SQLite — `fork`/`graft`, `export`/`import --as-fork`, `refs rebuild`, `rm --base`, remote `gc`, `du`, `apikey`/audit all run, and even **native HA exists only on SQLite** (both PG and treedb refuse it). What it cannot replace are four *shape* properties: availability delegated to PG itself, view scale via connection pooling, idle eviction and multi-instance placement ([§24](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)), shared writes across machines, and independent metadata scaling. The item-by-item measured alignment is in [§15](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced), command syntax in [§22.1's big table](#22-·-command-quick-reference-·-everyones-cheat-sheet), and one complete adoption path per backend in [§6.9](#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance).

### 4.2 Mount bootstrap: coordinates declared once server-side, clients point at one address

Both coordinates a mount resolves are **provisioning facts** — the metadata coordinate is an **ordered failover list**, the data coordinate is the **full stripe member set** (an object missing one address cannot be read, so it is not a candidate pool). Since these are operator-set constants, there is no need to copy them onto every client: `manager` declares them server-side once and signs them out, and clients point at the manager alone. The manager is a **bootstrap service, never on the IO path** — one lookup per mount, and once the two address lists resolve, the client talks straight to meta-/data-server and never contacts it again.

```text
# ===== ① 服务端：声明拓扑（写进 <state-dir>/manager/deployments.json），再起 daemon =====
$Y manager --state-dir /srv/mgr define --name prod \
     --meta 10.0.0.5:50110 --data 10.0.0.5:50100,10.0.0.6:50100
deployment 'prod' declared in /srv/mgr/manager/deployments.json
  meta (failover order): 10.0.0.5:50110
  data (complete member set): 10.0.0.5:50100, 10.0.0.6:50100
  declaration epoch 1
  next: every address above must be a RUNNING server started with
--register-with — a roster ships the full declared set (a stripe's
members are not a candidate pool), so one declared-but-down
data-server fails mounts instead of being skipped. `manager status`
shows who has actually registered.
$Y manager --state-dir /srv/mgr serve --listen 0.0.0.0:50055
manager: join key   /srv/mgr/manager/join.key — copy to every node started with --register-with (authorizes a registration; a client never holds it)
manager: roster key /srv/mgr/manager/roster.key — copy to every client as `mount --roster-key-file` (signs the answer; symmetric, so keep the manager's copy secret)
manager listening on 0.0.0.0:50055 (host-readable state /srv/mgr/manager/deployments.json)
manager: deployment 'prod' (epoch 1) — meta [10.0.0.5:50110] data [10.0.0.5:50100, 10.0.0.6:50100]
manager: rosters valid 300s after issue; registrations lapse after 90s of silence; lookups answer from the declaration, live or not
manager: neither key leaves this process — a node proves itself with the JOIN key, a client checks the ROSTER key; heartbeat is ~30s, and a node that cannot reach this service keeps serving its own mounts

# ===== ② 节点侧：起服务时顺手注册（连不上 manager 也照常服务，退避重试） =====
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --member-id 0 \
     --register-with 10.0.0.9:50055 --advertise-addr 10.0.0.5:50100 \
     --join-key-file /etc/grovefs/join.key --deployment prod
manager: registered data 10.0.0.5:50100 of deployment 'prod', member-id 0 — live 90s

# ===== ③ 每台客户机：只指 manager =====
$Y mount --view alice --manager 10.0.0.9:50055 --deployment prod \
     --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
manager 10.0.0.9:50055: deployment 'prod' epoch 1 resolved meta [10.0.0.5:50110] data [10.0.0.5:50100,10.0.0.6:50100] (signature verified, valid for 300s more)
using remote metadata service at 10.0.0.5:50110
using sharded remote data service across 2 servers (stripe 16777216 bytes): 10.0.0.5:50100,10.0.0.6:50100
mounting view 'alice' at /mnt/alice (fully remote: no local store)
```

| Point | Behavior |
| --- | --- |
| roster content | exactly **what the operator declared**, not "whoever is alive right now". Heartbeats affect only two things: one column in `manager status`, and whether `serve --require-registered` refuses the whole lookup — it is a **pre-flight gate, not a filter**; enabling it never shrinks the roster (handing out half a stripe member set means handing a client a corpus it cannot read its own data from). Off by default: let a half-started cluster fail mounts loudly rather than let clients discover the gap by timeout. |
| two keys | `--join-key-file` (64 hex, `0600`) authorizes **registration**, held only by meta-/data-server, never by clients; `--roster-key-file` signs **answers**, signed by the manager and verified by clients. **Registration is not admission**: a node that cannot reach the manager still starts its services normally and reconnects with backoff (logs on state changes, not per attempt). |
| anti-forgery | a registration is accepted only for addresses already **declared via `define` for that role + deployment**, so leaking a join key still **cannot steer a client to an attacker's machine** — the measured refusal, verbatim: `data address 10.0.0.7:50100 is not declared for deployment 'prod'; a registration can never ADD an address to a roster — correct --advertise-addr or declare it`. |
| verify fails → mount refuses | with `mount --manager`, a missing `--roster-key-file`, a bad signature, an expired roster, or an unknown version all exit non-zero and leave no mount point; there is no "mount first, warn later". |
| relation to hand-copied coordinates | **replacement, not addition**: hand-typed `--meta-server`/`--data-servers` have been removed from `mount` entirely, `--manager` is the sole coordinate source (no "mutual exclusion" even — there is only one road); the two address lists resolved from the roster feed the same pair of values as before — failover and striping semantics unchanged, backend construction takes the identical path. |
| failure boundary & cost | kill the manager and existing mounts read/write untouched (the data plane never passes through it); what is affected are **new** mounts, which fail closed. Topologically you gain one listener that "every node + every client" must reach (a separate port from the meta/data planes, so cross-host rules must allow it explicitly); traffic is one request/response per node every ~30s plus one per mount; the latency cost = +1 TCP round trip + one local HMAC-SHA256 verify per mount, **zero added cost on the IO path**. |

> **Read this topology back without mounting**: `manager status --server H:PORT --deployment N --join-key-file F` reports per address `registered` / `seen_secs_ago` (time since last heartbeat) / `member_for_secs` (how long this address has been in the cluster) / `live_secs_left` / `member_id` — this is a **diagnostic view, not routing input**. Declarations live in `<state-dir>/manager/deployments.json`; `serve` stats its mtime before every request and re-reads only on change, so `define` is a standalone short command (no daemon-side credentials, no restart), and a manager restart needs no re-define. HMAC is symmetric — a client that can verify can also sign; that strength ceiling, all rejected alternatives and residual risks are in `docs/adr/0001-manager.md`; end-to-end assertions in `.build-bin/test_manager.sh` (§0–§10). Per-flag syntax in [USAGE.md §4.2](../USAGE.en.md).

[← previous**§3 Manifest hierarchies**](#3-·-pre-build-directory-hierarchies-with-a-manifest-·-beginner) · [next chapter →**§5 Hands-on deployment**](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner)

## 5 · Hands-on deployment (production, from zero to acceptance) · beginner

> **Chapter goal**Deploy from zero to acceptance following the checklist, ticking every item.**Prerequisites**§4's topology.**Skippable**Already have a running environment and just want a scenario to copy → pick one from the §6 scenario table.

Pre-flight → build & install → plan → token → systemd residency → client mounts → firewall → acceptance; HA and PG variants follow. Kept in sync with [USAGE.md §13](../USAGE.en.md); replace the example IPs/paths with your own.

> **Where to start?** This chapter is the **ordered, tick-off standard checklist** (for readers with Linux basics who want a list); if you would rather follow a terminal step by step and see every expected output, jump straight to [§6 Full worked cases](#6-·-six-scenarios-copy-them-verbatim-·-beginner) (six scenarios + complete transcripts).

### 5.0 Pre-deployment pre-flight (every node)

```text
uname -r                                 # >= 4.5 才能多线程 clone_fd；低于则挂载自动退回单工作线程
ls -l /dev/fuse                            # 存在且可读写
which fusermount fusermount3 || true       # 非 root 的挂载与卸载走这个 setuid 助手；有 CAP_SYS_ADMIN 则直连 mount(2)，不需它
```

Data-disk requirement: the filesystem holding `--home` (or the `blocks/` root) must have real capacity — every byte lands on disk as an object, so **do not** build the data root on tmpfs.

### 5.1 Build and install

```bash
cargo build --release
sudo install -m 755 target/release/grovefs /usr/local/bin/grovefs
grovefs --version
```

Center and clients install **the same binary**; the subcommand decides the role. Building needs only the Rust toolchain — **no pkg-config, no libfuse dev package** (measured: `PKG_CONFIG=/nonexistent cargo build --release` passes in full and the artifact's `DT_NEEDED` lists no fuse libraries); nothing in the current dependency graph queries pkg-config, and the repo's `.build-bin/pkg-config` shim may stay or go.

### 5.2 Plan: nodes, directories, ports

| Node | Role | Directories/ports |
| --- | --- | --- |
| center `10.0.0.5` | `data-server` | data root `/data/cluster/blocks`, listening on `0.0.0.0:50100` |
| center `10.0.0.5` | `meta-server` | `--meta-dir /data/cluster` (authoritative views under its `meta/`), listening on `0.0.0.0:50110` |
| client `10.0.0.21…` | `mount` | a remote mount **needs no `--home`** (nothing lands locally), mount point `/mnt/<view>` |
| bootstrap node `10.0.0.9` (**required**, may share the center) | `manager serve` | state root `--state-dir /srv/mgr` (two keys + `deployments.json` under `manager/`), listening on `0.0.0.0:50055`; mount coordinates resolve only from the roster it signs — clients no longer copy two addresses by hand ([§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)) |

> **Both `--listen` defaults are 127.0.0.1** (data 50052 / meta 50053): in production you must pass `0.0.0.0:<port>` explicitly, or clients cannot connect.

### 5.3 Generate a shared token (strongly recommended)

```bash
sudo mkdir -p /etc/grovefs
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
sudo chmod 600 /etc/grovefs/grovefs.env
```

The same `grovefs.env` is distributed to every node (root-owned 0600); all three sides (both servers + all clients) share one token. An empty token = LAN-trusted with no authentication, for fully trusted intranets only; the frame protocol is unencrypted, and TLS/tunnels are unimplemented.

### 5.4 Center node: three resident services under systemd

Both servers are foreground-blocking and exit cleanly on SIGTERM, so `Type=simple` hosts them directly; the manager has the same shape and is never on the IO path, so its unit file takes the same form:

```bash
# /etc/systemd/system/grove-data-server.service
[Unit]
Description=GroveFS data-server
After=local-fs.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token ${GROVE_TOKEN}
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target

# /etc/systemd/system/grove-meta-server.service —— --meta-dir 指元数据根
[Unit]
Description=GroveFS meta-server
After=local-fs.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
# PG 档：下行 ExecStart 把 --meta-dir 换成 --meta-store postgres://user:pw@host:5432/grovefs（PG 下本地不落权威数据，--meta-dir 可省）；
# 三档后端下客户端 unit 与挂载命令都无需任何改动
ExecStart=/usr/local/bin/grovefs meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token ${GROVE_TOKEN}
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target

# /etc/systemd/system/grove-manager.service —— 挂载引导(§4.2):必需，只在挂载那一刻被问一次，不在 IO 路径上；宕机不动活挂载，只让新挂载 fail-closed
[Unit]
Description=GroveFS manager (mount bootstrap)
After=local-fs.target
[Service]
ExecStart=/usr/local/bin/grovefs manager --state-dir /srv/mgr serve --listen 0.0.0.0:50055
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target

# 拓扑只声明一次（写入 /srv/mgr/manager/deployments.json，serve 按 mtime 热重载）：
sudo grovefs manager --state-dir /srv/mgr define --meta 10.0.0.5:50110 --data 10.0.0.5:50100
# 推荐再让两个 server 向 manager 注册（各自 ExecStart 行尾补）——注册只影响 manager status 能否报出谁真的活着，不改变 roster 内容：
#   --member-id N --register-with 10.0.0.9:50055 --advertise-addr <本机对外 IP:端口> --join-key-file /etc/grovefs/join.key

# 拉起并确认
sudo systemctl daemon-reload
sudo systemctl enable --now grove-manager grove-data-server grove-meta-server
ss -lntp | grep -E '50055|50100|50110'
```

> **Why `LimitNOFILE=65535` is mandatory:** systemd's `DefaultLimitNOFILE` is **1024** (confirmed by the comment in `/etc/systemd/system.conf`). When a client `cp -r`s tens of thousands of small files onto a mount, FUSE multi-threading (default `--threads 4`) dispatches writes concurrently → data-server opens many block files at once + maintains TCP connections → hitting 1024 returns **EMFILE (Too many open files)**. Same for meta-server (PG TCP connections + concurrent RPC threads). **The fix is this one line**: add `LimitNOFILE=65535` to both units' `[Service]` section, then `daemon-reload + restart`. No need to touch the global `system.conf` (blast radius too large). Verify: `cat /proc/<pid>/limits | grep open` should show 65535. Same for mount processes — if you run `grovefs mount` by hand instead of systemd, `ulimit -n 65535` first. **Measured concurrent-mount capacity** (the other side of the same fd budget): under the default 1024, meta-server hits the wall at about **180** concurrent mounts (≈5 fds per mount: event subscription + worker connection + thread-related handles), data-server at about **470**. **The failure shape at the wall**: a thread that cannot spawn or a read connection that cannot open is never thrown upward — epoll takeover failure falls back to one-thread-per-connection, and the read path degrades to an empty result with one line `meta engine: cannot open a read connection`. The route where a panic inside one frame amplifies into a plane-wide outage has its own gate: dispatch runs through `guarded()` (one `catch_unwind`, a panic kills only that connection), locking through `locked()` (a poisoned lock still passes), and caught counts surface as `framePanics` in `store.info`; derivation and measurements in `docs/adr/0009-epoll-frame-isolation.md`. **The loop threads' own steps are gated too**, in four layers by blast radius: a step scoped to one fd (reading a frame, flushing the write queue) blows up → that single connection is taken down, logging `loop step … connection dropped`; a step with no single fd owner (`accept`, timeout adjudication) → just record it and abandon this round, the next level-triggered round retries; a dirty-queue step puts the unfinished numbers back on the queue so no reply is lost; the outermost layer protects the thread itself, leaving one line `loop stopped for this port` on exit. Caught counts go to `loopPanics` in `store.info`, a separate counter from `framePanics`, because the two panics damage different scopes (one connection's replies vs every connection held by that loop). The net cost of this gate is a median **Δ+0.002 ns/event** (same build, 2 million interleaved samples, both arms at the same rate); the three A/B tiers of connection setup and steady-state queries cannot tell it apart. Layering rationale, ordering contract and rejected alternatives in `docs/adr/0011-epoll-loop-panic-isolation.md`. **When the fd budget is spent, new connections are accepted and then explicitly refused**: spend one reserved fd (`/dev/null`) to earn one `accept` chance, set `SO_LINGER{1,0}` on the socket and close immediately → the client gets `ECONNRESET` instead of hanging on "connected but nobody will ever answer"; established connections keep being served normally, and accepting resumes as soon as an fd frees. Each refusal logs one line `fd limit reached, connection reset (refused #<n>; raise LimitNOFILE)`, and the running count goes to `fdRefusals` in `store.info` (a thread that cannot spawn is a separate diagnostic line and a separate counter, `spawnRefusals`); both planes (default epoll and `GROVEFS_META_THREADS=1`) must fail in the same shape. Measured at `RLIMIT_NOFILE=128`: the epoll plane resets at refusal **#85**, the thread plane at **#46**, each plane leaving 6 refusal diagnostic lines (the numbering and the counts cross-confirm), and accepting resumes after a release. When even the reserved fd cannot be conjured (budget so tight no fd can be freed) it degrades to a single `accept failed ... (fd limit; raise LimitNOFILE)` line — seeing it means the real fix is still `LimitNOFILE`. Technique, the three history failures and rejected alternatives in `docs/adr/0010-fd-ceiling-refusal.md`. With `LimitNOFILE=65535`, a four-machine measurement shows **1000 concurrent mounts all green** (meta RSS 131 MB, load 0.43, invalidation pushes normal); extrapolating at 5 fds per mount the next wall is around **13k** mounts; client memory per mount ≈ 6.5 MB.

### 5.5 Clients: a templated mount unit (one instance per view)

The mount unit carries `--foreground` so the process stays attached (`Type=exec` must watch the service process itself), with SIGTERM handling built in: `systemctl stop` runs `fusermount -u` for a clean unmount and leaves no dead mount.

```bash
# /etc/systemd/system/grove-mount@.service —— %i = 视图名,挂载点 /mnt/%i
[Unit]
Description=GroveFS mount view %i
After=network-online.target
Wants=network-online.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStartPre=-/usr/bin/fusermount -u /mnt/%i   # 清掉上次异常退出的死挂载(- = 失败也继续)
# 客户机不抄任何服务地址：--manager 指向引导节点，--roster-key-file 是它首次 serve 铸的那份验签 key（只读下发）。
# ExecStart=/usr/local/bin/grovefs mount --view %i --foreground --manager 10.0.0.9:50055 --roster-key-file /etc/grovefs/roster.key --token ${GROVE_TOKEN} -m /mnt/%i
ExecStart=/usr/local/bin/grovefs mount --view %i --foreground --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token ${GROVE_TOKEN} -m /mnt/%i
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target

# 拉起
sudo systemctl start grove-mount@alice          # 视图名已先在中心 `view create --view alice` 建好;名字不存在会被拒
findmnt -T /mnt/alice                           # 期望:grovefs:alice,FUSE
```

> **Create the view where the clients can reach it**: `grovefs mount --view alice` only accepts views that **already exist** — mounting never creates one (a nonexistent name is refused outright). So before each `grove-mount@alice` starts, `alice` must already exist in the metadata backend — on an SQLite deployment run `grovefs view --meta-dir /data/cluster create --view alice` on the center node (that command writes `/data/cluster/meta/alice/alice.db` directly and must run on a machine that can touch that filesystem — it is **not** a request for meta-server to create it on your behalf); on PG replace `--meta-dir` with `--meta-store postgres://…` and you may create it from any machine that can reach PG. The mount unit itself is written identically for both backends (the client only faces meta-server's TCP coordinates and is unaware of the backend). See [§14.0.1](#1401-which-operations-produce-a-base-view-four-entry-points-of-the-canonical-copy-and-three-illusions).

> **Two uid facts** (see [§11.1](#11-·-shared-views-and-the-permission-model-·-advanced)): systemd starts mounts as root by default, reporting uid=**0** — without a whitelist constraint, root passes and can access everything; to let other users reach the mount point too, add `-o allow_other` and enable `user_allow_other` in `/etc/fuse.conf`.

> **Two "looks like POSIX but isn't" boundaries (confirmed by measurement)**: ① **Permission bits are stored and displayed, never enforced** — `chmod`/`ls -l` faithfully record `node.mode`, but mount admission ignores the in-tree mode: the same uid appending to a `chmod 444` file still returns `rc=0` and the bytes land. The real access control is token/API key, `--ro` mounts, `allow_other` visibility, and the local OS's own permissions — do not treat `chmod` as an isolation mechanism inside a view. ② **Sparse holes save no disk** — the backend stores bytes as complete objects; after `truncate -s 1M`, `st_blocks*512 == st_size` (`size=1048576 blocks=2048`, no hole); sparse image files do not occupy less network/disk. Both are design trade-offs, see USAGE.md §5.1.

> **Switch to per-machine revocable credentials (API keys)**: evicting one machine from a shared token means rotating the passphrase and disconnecting everyone; an API key belongs to a single mount process and `grovefs apikey revoke` kicks exactly one machine. **Three edits in total**: ① add `--require-api-key` to both servers' `ExecStart` (if a data-server's metadata root differs from its first `--data-dir`, also add `--meta-dir` pointing at the metadata root — it needs to know where to look up the key registry); ② in each client mount unit replace `--token ${GROVE_TOKEN}` with `--api-key ${GROVE_API_KEY}`; ③ mint one key per machine on the center node: `grovefs apikey --meta-dir /data/cluster create --label <hostname> --for mount`, and write the printed `id:secret` into the same root-owned 0600 `grovefs.env` the servers use — the secret then never enters `ps`-visible unit text. **The measured behavior once kicked**: after a key is revoked, the mount prints the server's refusal on the first server round trip, then **cleanly unmounts itself and exits with code 0** — this is a deliberate stop, not a crash, so `Restart=on-failure` does **not** respawn it and the unit lands in `inactive (dead)`; to notice "being kicked", watch that refusal line in the journal, or wire `OnFailure=`/`ExecStopPost=` alerts on the unit. Re-mounting with the revoked key fails fast. If you want the machine to rejoin automatically once ops mint a fresh key, use `Restart=always`. **Blast radius**: only the revoked mount is affected; the server consults the same key registry on every call, so mounts on other hosts are never touched.

#### Mount threading and the server-side concurrency model

| Component | Concurrency mechanism | Tunable | Notes |
| --- | --- | --- | --- |
| **Client FUSE mount** | fuser 0.18 `n_threads`: each thread holds an independent `/dev/fuse` fd (`clone_fd`, kernel 4.5+), dispatching requests concurrently instead of serially | `mount --threads N` (default 4, 0 = single-threaded) | for dense small-file writes (`cp -r` at 10k scale) or distributed-lock waits, try 8–16; marginal returns diminish — use `bench_threads.sh` to find the knee |
| **data-server (data plane)** | **thread-per-connection**: clients multiplex concurrent requests to the same service via a connection pool, and every new TCP connection spawns a handler thread | no separate `--threads` flag | concurrency is set by the **client connection-pool size** (= concurrent requests produced by mount `--threads`). The **server fd budget** (`LimitNOFILE`) serves TCP connections and the object-handle cache together: the handle cache caps at about **3/4** of the soft limit (split across multiple `--data-dir`s, evicting coldest when full), so **growth in object count no longer accumulates held fds**; the real bottleneck is disk IO and network bandwidth |
| **meta-server (mount plane + governance plane)** | **event loop + bounded worker pool**: per port, `LOOPS = 2` epoll loop threads only do accept / read / frame splitting / write-queue flush and connection lifecycle, assembling a full request frame before handing it to one of `GROVEFS_META_WORKERS` workers (default 8) to run backend calls; a connection carries at most one in-flight request at a time (the frame protocol is strictly FIFO per connection with no request id — while `busy` is set, new frames only queue) | `GROVEFS_META_WORKERS` (1–1024, default 8); `GROVEFS_META_THREADS=1` or non-Linux builds fall back to thread-per-connection | the worker count **is the number of concurrent in-flight backend calls, independent of connection count**: a mounted-but-idle mount, a lease renewal not yet due, a subscription connection all go from "one OS thread + 8 MiB stack" to "one buffer"; concurrency is still set by the **client connection-pool size** (= concurrent requests from mount `--threads`). The mount plane and governance plane are different trust boundaries, so each **runs its own loop set** — one slow governance call cannot stall mounts; `serve_runtime`'s startup banner reports the real shape per port (`meta-server: mount plane on epoll (2 loops, 8 backend workers; …)`). The server's **fd budget** (`LimitNOFILE`) still serves TCP connections and backend handles together; every frame's dispatch passes a layer of **panic isolation** (`guarded()`) — a panic on one connection kills only that connection and the worker moves to the next item, and catch counts are `framePanics` in `store.info`. The measured net cost of this gate is **4.70 ns/frame** (range 4.10–5.20; within one build `guarded` 12.43 vs direct 7.73, n=2,000,000 per run); the end-to-end A/B (8 connections × 200k attribute queries) cannot tell them apart: median 8.214 µs/op vs 8.143 µs/op (+0.87%), while single-run jitter alone has sd 0.659 µs; 4.70 ns is **0.06%** of one epoll round trip; derivation and rejected alternatives in `docs/adr/0009-epoll-frame-isolation.md` §4. The loop threads themselves (accept, frame read, frame splitting, write-queue flush, timeout adjudication) carry another **loop-level panic isolation** in four layers by blast radius: an fd-scoped step blowing up `retire`s that one connection, a step with no single fd owner records and abandons the round (next round retries), and the outermost layer protects the thread; catch counts are `loopPanics` in `store.info`, median net cost **Δ+0.002 ns/event** (same build, 2M interleaved samples), the three-tier end-to-end A/B cannot distinguish — see `docs/adr/0011-epoll-loop-panic-isolation.md`. When the same **fd budget is spent** it fails differently: it happens before `accept`, so new connections are **taken out and explicitly refused** (spend one process-level reserved fd for one `accept`, set `SO_LINGER{1,0}` for an immediate RST), each leaving one `refused #<n>` diagnostic line, counted in `store.info`'s `fdRefusals`; the three-tier A/B reference columns for connection-setup cost and the three-round measurements that invalidated the failed technique are in `docs/adr/0010-fd-ceiling-refusal.md` |
| **PG connection pool** (meta-server → PG) | meta-server keeps PG connections per view schema internally; reads use a read-only pool (default warm floor 4 connections); writes go through a SERIALIZABLE pool + SSI retries | PG-side `max_connections` (default 100); tunable via compose; floors `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_READ_POOL` (0–64 each) and retention caps `GROVEFS_PG_*_POOL_MAX` (or `meta-server --pg-*-pool[-max]`) shape each view's pool, `--pg-pool-idle-secs` (default 60s) reclaims above the floor, `--engine-idle-secs` (default 300s) recycles a whole engine's pool | one mount creates far fewer than 100 PG connections; with many views in parallel confirm against PG's `pg_stat_activity` — after unmount and quiescence connections must fall back on their own; if they don't, eviction is disabled (`0`). Note **burst peaks may exceed the cap** (the cap only fixes "how many to retain"; the pool still opens on demand when empty), so size by "floor + burst concurrency" |

**In practice**: `Too many open files` during bulk copies → first confirm `LimitNOFILE` (or `ulimit -n`) ≥65535 for all three of data-server + meta-server + the mount process; if throughput still falls short, raise `--threads` from 4 to 8. The data plane (`data-server`) needs no special config — it spawns per connection; the mount/governance plane (`meta-server`) does not grow threads with connection count — 2 epoll loops per port plus 8 workers by default; to change the concurrency ceiling set `GROVEFS_META_WORKERS` (the startup banner prints the actual shape). **Bigger is not better**: when concurrency lands on one body of storage, the default 8 measured ~7× faster than 32 (same view, 128 connections: 8.845 vs 64.505 µs/request) — extra workers just queue longer on the same storage's locks. Conversely, the "thread-per-connection" side is faster (1.5–2.8×) only at low concurrency where connections share no storage; once concurrency fans out onto one body of storage it degrades to 10.6–18.2× the epoll plane's cost (same view, 128 connections: 160.871 vs 8.845 µs/request), and the mount side shows the same shape (one tree of 12,288 entries, 48 concurrent hot scans: 0.032 s vs 2.552 s; second pass 0.033 vs 2.668). Both measurement columns and the derivation are in `docs/adr/0009-epoll-frame-isolation.md` §4 ④⑤.

### 5.6 Firewall: open only two ports to the intranet

```bash
sudo ufw allow from 10.0.0.0/24 to any port 50100 proto tcp
sudo ufw allow from 10.0.0.0/24 to any port 50110 proto tcp
# 用了挂载引导（§4.2）就多一个：节点与客户端都要能达它，meta/data 面本身不依赖
sudo ufw allow from 10.0.0.0/24 to any port 50055 proto tcp
```

### 5.7 Acceptance checklist (tick each line)

- ① `systemctl is-active grove-manager grove-data-server grove-meta-server` shows all three active; `ss -lntp` shows all three ports (50055/50100/50110) listening.
- ② `findmnt -T /mnt/alice` shows `grovefs:alice` (FUSE).
- ③ A new view works out of the box: first on the center `grovefs view --meta-dir /data/cluster create --view carol` (views are only created explicitly; mounting directly is refused at `M_OPEN`), then `systemctl start grove-mount@carol`; the library lands at `/data/cluster/meta/carol/carol.db`.
- ④ Real-time cross-client visibility: on client A `echo hi > /mnt/alice/from_a.txt` → client B `cat`s the same content immediately, no polling.
- ⑤ Distributed locks across machines: A runs `flock -x /mnt/alice/lk -c 'sleep 30' &` → B's `flock` blocks until A exits.
- ⑥ Bytes live at the center and never touch client disks: `find /data/cluster/blocks -type f | head` shows UUID objects growing with writes (`ls blocks` lists the 256 bucket directories).
- ⑦ A data-service restart is transparent: after `systemctl restart grove-data-server` client IO reconnects automatically (resilience proof).
- ⑨ Mount bootstrap (§4.2, required): `grovefs manager status --server <mgr>:50055 --join-key-file /srv/mgr/manager/join.key` lists **all** members declared by define (the roster is the declared set, not a health subset); killing `grove-manager` only makes **new** mounts fail closed, existing ones carry on.
- ⑧ Clean unmount: after `systemctl stop grove-mount@alice`, `findmnt` no longer shows grovefs.

### 5.8 HA primary/standby topology deployment

Key point: the two meta-servers use **their own separate `--meta-dir`s** (snapshot replication, not a shared disk! Only `blocks/` is shared — the data address resolved from the roster never changes during failover, always pointing at the same data-server set):

```text
# nodeA(10.0.0.5):primary;nodeB(10.0.0.6):standby —— 同样写成 systemd unit,只改 --meta-dir/--listen/--role/--peer
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111 --token $TOK
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110 --token $TOK
# 客户端故障转移列表;
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token $TOK -m /mnt/alice
```

> **Why `--witness`**: with only a primary and a standby, a network split lets both halves each believe they are primary and double-write to the same content disks (a CAP hard boundary — no third party, no split-brain defense). `--witness` names an **odd number (3 recommended) of `data-server`s reachable by both primary and standby as independent arbiters**: each arbiter persistently holds a monotonically increasing fence token (`.fence_token` at the disk root, survives reboot); a meta-server claiming primary must acquire bounded leases from a strict majority `N/2+1` of arbiters (default 3s, during which it bumps their tokens) before it can write; an old lease cannot be seized before expiry, so at most one live lease exists at any instant — that closes the double-write window. The fenced-out stale side (and its old clients) has write frames gated to `EROFS`, and framing re-fetches the epoch from the authority and retries once automatically. **Losing a minority** of arbiters still forms a majority to renew — writes are not frozen; only losing the majority triggers the fail-safe freeze (stop writes rather than double-write). **Why arbiters must co-reside with content disks**: besides the metadata-plane fence, data write frames carry the epoch for `data-server` to gate by token — but tokens are only bumped by majority votes **among the `--witness` list**; disks outside the list stay at 0 forever and the data-plane gate never applies to them, leaving only the metadata-plane line of defense. So the rule is one sentence: **every `data-server` clients actually write to must be in the `--witness` list**; if you cannot reach an odd count, add pure arbiter instances on other machines.

```text
# 接本节拓扑配成“带仲裁”的主备：nodeA/nodeB 上各跑 data-server(:50100)，
# nodeC(10.0.0.7) 再加一个纯仲裁用 data-server；primary 与 standby 的启动行都加同一份 --witness
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111 \
  --witness 10.0.0.5:50100,10.0.0.6:50100,10.0.0.7:50100 --token $TOK
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110 \
  --witness 10.0.0.5:50100,10.0.0.6:50100,10.0.0.7:50100 --token $TOK
# 客户机内容盘 10.0.0.5:50100 在列表内 → 数据面门控生效；多数派=2/3，nodeC 宕掉不冻写
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token $TOK -m /mnt/alice
```

> **Acceptance walkthrough (beat by beat)**: ① kill the primary: `ssh nodeA systemctl stop grove-meta-server`; ② within seconds (seizure only after the old lease ≤3s expires) check the standby's log: `ssh nodeB journalctl -u grove-meta-server -n5` shows `meta HA: promoted to primary at epoch N`; ③ clients feel nothing: the roster-resolved `meta` list fails over to 10.0.0.6:50111 automatically, `echo ok > /mnt/alice/probe.txt` lands as usual; ④ the old primary returns: `ssh nodeA systemctl start grove-meta-server` — the arbiters' tokens are already ≥ its epoch, its claim is fenced, and it auto-demotes to standby; exactly one primary throughout. Mechanism derivation and regression proof (`test_ha.sh` segments 9–11) in [§18](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert).

### 5.9 PostgreSQL backend (only one line changes: meta-server; step-by-step drill in · [§6.4](#6-·-six-scenarios-copy-them-verbatim-·-beginner) · )

```bash
# 1) 建库并给连接角色建 schema 的权限(视图 schema 由 view --meta-store … create 显式建,无需预迁移)
createdb grovefs
psql -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grovefs;"
# 2) --meta-store 与 --role standby/--peer/--witness 互斥,同时给会启动即 fail-fast
$Y meta-server --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs --listen 0.0.0.0:50110 --token $TOK
```

PG is a **server-side heart swap**: the whole deployment changes only meta-server's startup line, and clients are entirely unaware. For one complete PG-only path from scratch (deploy → use → operate → accept) see [§6.9.2](#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance); what changed and what did not:

| Thing | SQLite (default) | PostgreSQL (`--meta-store`) |
| --- | --- | --- |
| Client mount command | **not one character changes** ([§11.1/§11.2](#11-·-shared-views-and-the-permission-model-·-advanced)) — clients install no PG and hold no connection string; the credential exists only on the machine running meta-server |  |
| Where the view tree lives | one `<meta-dir>/meta/<V>/<V>.db` file per view | one `grovefs_v_<hex(view)>` schema per view (e.g. `alice` → `grovefs_v_616c696365`), created explicitly by `view --meta-store … create` |
| Content bytes | unchanged — still in data-server's `blocks/`, entirely independent of which metadata backend you picked |  |
| Control plane (keys / view defs / audit) | local `api_keys.db` + each view's `.layout` definitions (nested in the base-view dir, flat in `meta/views/`) | shared schema `grovefs_control.api_keys`/`view_defs`/`mcp_calls`, **no control-plane file ever lands locally** (proven by the `control` suite) |
| High availability | grovefs' own snapshot primary/standby (`--role`/`--peer`/`--witness`, §5.8) | left to PG itself: streaming replication / `pg_basebackup` / PITR (§16.3). The two are **either/or**: passing `--meta-store` together with `--role standby`/`--peer`/`--witness` fails fast at startup |
| PG connection usage | no such concept (each view is just a local file handle) | a mounted view holds 8 write + 4 read connections by default (warm floor); after unmount + quiescence `meta-server --engine-idle-secs` (default 300s) reclaims them, reopening on next access — **resident connections scale only with "recently active views", not total views**, so `max_connections/12` no longer caps the view count (measured by the `evict` suite: 6 views 76 connections → 4 after reclamation); a mounted-but-idle view still occupies even the floor — lower it with `--pg-*-pool`, and silence beyond `--pg-pool-idle-secs` reclaims it automatically (measured: idle 12→3 connections, create-heavy throughput unchanged); when the active set still exceeds the wall, move to the multi-instance registry + placement ([§24.4](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)). **The control plane is per process, not per table**: one meta-server keeps 1 resident connection to the control library (view defs / keys / web accounts share one pool); sharded placement takes at most `SHARD_POOL_MAX = 2` on demand and only while mounts exist — measured: one instance with a shard ring and no mounts shows 1 idle backend on that library, and under bursts the pool retains at most `CONTROL_POOL_SIZE = 4`; this constant is reconciled against the docs by the accounting gate in `pg_store::pool_tests` (`tests/control_pool.rs` pins all three consumers + a fourth to the same number) |
| Backup | cold-copy `<V>.db` or `VACUUM INTO`, plus a separate `blocks/` backup | one `pg_dump` per instance covers view trees + locks + control plane; multi-instance takes one per instance (the control-plane instance's copy covers the placement table and the control plane; a cross-DB fork's tree travels with its shard's copy); `blocks/` is still backed up separately (§16.2) |
| Reference-count ledger | local `meta/_control/refs.db` (one per node) | shared schema `grovefs_refs` (`grovefs_refs.holders`) |
| Single-view metadata transfer (`view export` / `view import`) | available: the tree is just a `<V>.db` file, export reads it | **available**: a REPEATABLE READ read-only snapshot exports the schema into host-agnostic JSONL row-for-row identical to the SQLite flavor; import rebuilds in a single transaction (failure rolls back entirely, including the freshly created schema), and `--as-fork` writes a `fork <base>` definition (proven on PG by the `xfer` suite). Whole-database backup remains `pg_dump` / logical replication (§16.2) |
| Operations not yet offered | — (every command in this section works) | `gc --apply` (in-place form) and native HA both answer with named refusals rather than degradation. Zero-copy `import` is not refused: it writes nodes into PG's `node` table and still hardlinks bytes into the executing machine's `--data-dir/blocks/`. **Available**: `view fork`/`view graft` (tree-wide `INSERT … SELECT` copy across schemas / subset re-issue of ids, ledger subscribed in the same transaction; on multi-instance, `--pg-instance S` switches to source-DB snapshot → row-by-row write into the target, holdings recorded back on the base view's instance), `view export`/`view import` (REPEATABLE READ read-only snapshot into host-agnostic JSONL; import is a single-transaction DELETE→INSERT→verify→bump sequences→fix ledger, `--as-fork` writes a `fork <base>` def), `view rm --base` (transactional ledger settle + `DROP SCHEMA` + byte reclamation), `refs rebuild` (recomputes `grovefs_refs.holders` from surviving trees, summed per instance on multi-instance), `view define/alias/rm --name`, `apikey`, `mcp` (§13.3; proven on PG by the `forksrv`/`xfer` suites); under the multi-instance registry there is also `view create --pg-instance` pinning and `view move` relocation ([§24.4/§24.5](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)) |

> **The two most common traps**: ① **the control plane must point at the same URI** — running `view`/`apikey`/`mcp` on a PG deployment without `--meta-store postgres://…` (or env `GROVEFS_META_STORE`, see [§9.4](#94-which-keys-can-be-configured-one-lookup-table)) writes governance actions into local files the server never reads: minted keys are not recognized by Mount, published lenses never take shape. ② **mounting will not create your schema** — on PG a base view must be created explicitly with `grovefs view --meta-store <the same URI> create --view V`; when the schema is missing, `M_OPEN` refuses outright and names that command. Migrate existing SQLite-tree data via the one-way move steps in [§6.4](#6-·-six-scenarios-copy-them-verbatim-·-beginner).

### 5.10 Multi meta-server sharding (one PG control plane, N meta-server processes)

§5.8 gives **one** meta-server a primary and a standby; §5.9 lets **one** meta-server spread schemas across several PG libraries; this section addresses the third axis — when **a single meta-server process** itself cannot carry the load: the per-view resident tree engines and their pools, mount handshakes and per-op metadata service, plus its own on-disk `meta/`. The method: record "which view is served by which process" in a row of `grovefs_control.meta_placement` on the control-plane PG (reads and writes serialized under that library's advisory lock); N processes each hold a subset of the view trees while clients still connect to a single entry point: if the process you reached does not serve that view, it answers `E_SHARD` plus the home address at `M_OPEN`, and the client redials that one. **Placement is recorded, not computed**.

> **First tell apart three things all called "sharding"**: this page's **view sharding** splits "who serves this tree" (multiple meta-server processes); [§24](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)'s **PG multi-instance placement** splits "which PG library holds this tree's schema" (several libraries inside one process); [§13](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced)'s **data striping** (`ShardedBackend`, multiple `--data-dir` members) splits the **content bytes**. None replaces another; they compose.

```text
# 两台各持本地 SQLite 树、共享同一台 PG 控制面。--control-plane 放视图定义 / 两张放置表 /
# api key / 账号 / 审计;树落哪儿仍由 --meta-store 决定(这里不给 = 各自 --meta-dir 下的 SQLite)。
$Y meta-server --meta-dir /srv/gfsA --listen 10.0.0.1:50053 --control-listen 10.0.0.1:50054 \
  --control-plane postgres://gfs:pw@10.0.0.9:5432/grovefs \
  --shard-ring m1=10.0.0.1:50053,m2=10.0.0.2:50053 --shard-id m1 --token $TOK
meta-server listening on 10.0.0.1:50053 (base /srv/gfsA, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: control plane is PostgreSQL (grovefs_control) — view definitions, api keys, accounts, audit and both placement tables live there; trees stay on sqlite
meta-server: sharded across 2 meta-servers — this instance is 'm1' (10.0.0.1:50053), placement in grovefs_control.meta_placement (`M_OPEN` redirects a view it does not serve)
# 第二台:同一份 --shard-ring 文本,只有 --meta-dir 与 --shard-id 不同
$Y meta-server --meta-dir /srv/gfsB --listen 10.0.0.2:50053 --control-listen 10.0.0.2:50054 \
  --control-plane postgres://gfs:pw@10.0.0.9:5432/grovefs \
  --shard-ring m1=10.0.0.1:50053,m2=10.0.0.2:50053 --shard-id m2 --token $TOK

# 环里每台都写进 manager 的 meta 列表;客户端挂载命令没有任何分片参数
$Y manager define --name prod --meta 10.0.0.1:50053,10.0.0.2:50053 --data 10.0.0.3:50100,10.0.0.4:50100
$Y mount --view alice --manager 10.0.0.10:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- **The ring text is the sharding identity**: each entry of `--shard-ring` is another `meta-server` process; the tables store its **name**, and the address is only where it currently points — reordering the ring or changing ports moves not a single byte. A single-node ring (`--shard-ring m1=x`) consults no table at all and behaves exactly as if the flag were absent, so you can write it into the unit file first and add nodes later. `--shard-id` says which entry this process is (name, index, or the address it carries); if absent it is found via `--advertise-addr`; matching nothing means **startup failure**, not guessing.
- **A ring entry may also be an HA pair** (`m1=10.0.0.1:50053+10.0.0.2:50053`): that is the shape composing §5.8 with this section — `E_SHARD` hands the whole `a+b` string to the client, the mount's existing failover logic takes over, and sharding needs no new failover code.
- **The shard key is the physical base-view name after alias resolution**: lenses / forks / aliases spun off one base always travel with the same tree and never become a second placement of it.
- **There is no `--shard-total` consistent hashing, deliberately**: if adding a node re-assigned existing views, the named instance would not hold that tree — on SQLite that is a mount that cannot open; on a shared backend an empty schema gets created as if it were the view. Scaling out is therefore an operator action, applied only to views a human names.
- **Governance verbs across instances refuse, never proxy**: `--control-plane` makes **definitions** visible from every node, so `view_exists` is also true remotely — without a guard you would create a second tree under one name, and no verb downstream can repair that. Hence `view create` / `view rm --name V --base` on a non-home instance are refused outright, naming the machine to go to.
- **`view move --to-meta` executes on the TARGET's control port**: only the process that must answer for the new home may declare "I can open this tree"; it probes first, then writes the row. On shared backends (PG / treedb) this is a **row rewrite, zero copy**; SQLite trees cannot be moved and are refused on the spot with a pointer to `view export` / `view import`. After the row is rewritten, the old instance drops the tree within its next sweep, and **established mounts follow**: the next op hits `E_SHARD` → adopts the new home, clears pools, re-handshakes and **replays that op** — no remount needed.
- **treedb as the tree backend requires a separate `--control-plane`**: the engine is not a control plane, so the placement table must live in PG. The instance holding a view naturally holds that engine's connections — a ring entry is a process, and a process is the connection holder.

> **Acceptance checklist (item by item)**: ① both startup banners show `sharded across 2 meta-servers`, with distinct `--shard-id`s; ② `psql -c "SELECT * FROM grovefs_control.meta_placement"` has one row per base view and the `meta` column holds ring names (measured echo `va|m1|sqlite (local)` / `vb|m2|sqlite (local)`); ③ creating the same name on the **wrong** instance is refused (`view 'va' is placed on meta-server 'm1' (mount address 10.0.0.1:50053)`), and the refusal also lands in the audit; ④ clients mount views owned by others without any sharding flags (`E_SHARD` hop-following, max 3 hops, loop-detected); ⑤ after a move, old mounts' next op still sees data (measured: post-move `readdir` lists directories from both before and after the move); ⑥ `store.info`'s `shard` block reports `self`/`addr`/`ring`/`backend`/`controlPlane`/`sweepMs`/`placementRows`/`orphanViews`/`homeMismatch`/`evictedTotal`/`lastEvictedAt`/`warmSessions`/`warmSessionCap`/`coldOpens`/`warmHits`/`shedSessions` plus per-node `{name, addr, views, rows, here, lastUpdatedAt}` — `views` counts deduplicated physical base trees (a lens and its base are one tree), while `rows` stays raw (derived rows are themselves the evidence of breakage and must not be folded), rows pointing outside the ring go to `orphanViews` rather than any node's count, `lastUpdatedAt` compares as an instant and emits the table's original text; `homeMismatch` names the views where "the table already points elsewhere but this process still holds the engine open" — exactly one such row is normal between a move and the next sweep; `evictedTotal`/`lastEvictedAt` report what sweeps **have already done** (trees released by this instance and the last moment it happened; `0`/`null` if never), the same fact also printed on the eviction line naming view and target instance. The five counters `warmSessions`/`warmSessionCap`/`coldOpens`/`warmHits`/`shedSessions` tell a different story: placement-table reads go through a pool of **two warm sessions per process**; a concurrent mount beyond those two is **dialed fresh and closed on return** (`shedSessions`) instead of leaving a connection behind, so this path's connection count is the deployment's shape, not traffic's curve; `warmSessions` may never exceed `warmSessionCap` at any moment. Pooled sessions self-report `application_name = grovefs-shard` on the server — `pg_stat_activity` is the only place that can answer "which lane is holding my slot", and nameless sessions look exactly like everyone else's. Measured: six concurrent mounts against a two-session cap all succeed, and the server-side backend count for that name returns within the two instances' budget (`tests/shard_routing.rs::a_burst_above_the_warm_cap_is_served_without_growing_the_lane`; for this run's specific draws `warm=2/2 cold=4 hits=28 shed=2` — these four numbers change every run; what is pinned is the invariant in the previous sentence); the policy itself is pinned by three unit tests in `remote::meta::shard::tests`, because "which draw lands on which half" is a scheduling decision and cannot be asserted. ⑦ two concurrent `view move`s of the same view (two threads each hitting their own instance's control port) leave **exactly one row** in the table, whose `(meta, store)` belongs to one process; the loser's `residentEngines` zeroes within the next sweep and mounts on it are still redirected to the winner; ⑧ rewriting `meta_placement`'s `store` column to a backend this process does not serve makes every ring entry refuse mounts (the refusal names the backend and the `--meta-store` fix, and is not rewritten across redirections), the row untouched, and mounts recover as soon as it is reverted. ⑨ governance replies are **one logical line**: no second wrap exists outside a terminal (`cli_style::width()` returns `usize::MAX` off a tty and `ui::wrap` passes text through), so `M_OPEN` refusals, the advice of the three `view` verbs, `store.info` and audit details are all written single-line — pinned source-side by `msg_shape_tests::server_replies_are_single_line`, end-to-end by `tests/shard_routing.rs`'s `one_line` assertions; CLI's own flag refusals are pinned by `tests/cli_msg_shape.rs` launching the binary and reading stderr — it measures the compiled-in strings, so manual folding in either cell is caught. A non-home instance's `residentEngines` never grows from someone else's mounts. Measured costs (loopback, two meta-servers + one local PostgreSQL, three consecutive runs, printed by `tests/shard_routing.rs`): mounts of own-view **4.86 / 5.92 / 4.86 ms**, views needing one redirect **8.17 / 8.86 / 7.71 ms** — one extra primary-key read + one extra handshake, paid once per mount; after a row rewrite the old instance releases within **4.800 / 4.785 / 4.794 s** (hugging the default `--shard-sweep-secs 5` = 5000ms bound; the same action with `--shard-sweep-secs 1` measures **0.783 / 0.810 / 0.799 s** — that window is configured, not a constant; `0` is refused at startup, because never re-reading the placement table means double writes), and established mounts follow the hop in **60.8–63.5 ms**.

> **Three pitfalls**: ① **the control port is not the mount port** — the ring stores `--listen` (mount) addresses, but the refusal points at that instance's **own `--control-listen` port**; do not copy the mount port from the banner into `--control-server`. ② **The control-plane PG is the failure domain of "can new mounts be created", not of "is data readable"** — while PG is unreachable every new `M_OPEN` is refused ("which server hosts this view is undecided; we refuse to guess"), **established mounts keep serving**, and sweeps leave the scene untouched when they cannot read the table. ③ **A name missing from the ring is not auto-covered** — rows pointing at a retired instance are simply wrong: either a human moves them, or that machine returns to the ring.

Why routing is "redirection" rather than "proxy", why ownership must land in PG rather than a hash ring, the eight-row combination matrix (sharding × single instance / × HA / × PG multi-instance / × shared PG / × SQLite trees / × treedb / × no PG control plane) and the failure-domain derivation: see `docs/adr/0006-view-sharding.md`.

[← previous**§4 Production topology**](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner) · [next chapter →**§6 Six scenarios**](#6-·-six-scenarios-copy-them-verbatim-·-beginner)

## 6 · Six scenarios: copy them verbatim · beginner

> **Chapter goal**Pick a row from the 8.0 scenario table, copy it verbatim, and accept it.**Prerequisites**§2's minimal cluster runs (or §5 deployed).**Skippable**Already deployed and checking one variant → jump from the 8.0 table to its section.

This chapter is an operations manual, not a design essay: every command pastes directly, every step gives its acceptance method and failure causes. The default topology is three machines (1 storage + 2 clients); fully-local scenarios (both services and the client on one box) are explicitly marked as needing only 1.

```text
              存储服务器 192.168.1.10
   data-server :50100 → 字节存 /data/blocks/
   meta-server :50110 → 权威树存 /data/meta/share/share.db (默认 embedded SQLite,无需装数据库)
        ▲ 读写(客户端A)                    ▲ 只读(客户端B)
 客户端A 192.168.1.11 → /mnt/da     客户端B 192.168.1.12 → /mnt/db
        两台同 --view share → 同一棵树,A 写 B 秒可见
```

### 6.0 Pick the scenario first, then act

| Scenario | What you want to do | Machines | Go to |
| --- | --- | --- | --- |
| A minimal local cluster | two services + a mount on one machine, read/write working in 10 minutes | 1 | [§2 Quick start](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) |
| B central sharing | storage box + one read-write and one read-only client (incl. install, systemd) | 3 | 8.1 → 8.2 |
| C permission management | token / view-bound keys / read-only keys / revocation & audit | 3 | 8.3 |
| D database swap | SQLite → PostgreSQL (incl. the control plane) | 3 + 1 PG | 8.4 |
| E high availability | primary/standby failover drill | 4 | 8.5 (mechanism in §18) |
| F operations | inspection / backup / restore / upgrade | any | 8.6 (full table in §16) |
| G one full path per backend | SQLite-only or PG-only, copy the whole deploy→use→operate→accept line | 1–3 (PG adds 1 server) | [§6.9](#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance) |

One convention across the chapter — replace only IPs and paths when copying:

| Symbol | Value in this case | Notes |
| --- | --- | --- |
| storage box | `192.168.1.10` | runs `data-server` and `meta-server` |
| clients A / B | `192.168.1.11` / `.12` | A reads and writes, B is read-only |
| `/data` | the storage box's data root | first service start auto-creates `blocks/` and `meta/` |
| `$TOK` | `GROVE_TOKEN` in `/etc/grovefs/grovefs.env` | identical on all three; unset = unauthenticated LAN |
| ports | data `50100` / meta `50110` | by default only `127.0.0.1:50052/50053` listen; cross-machine must write `0.0.0.0` explicitly |

**"The database is sqlite3" — what does that actually mean? (install no database at all)**

GroveFS's default metadata engine *is* SQLite: `rusqlite bundled` compiles the SQLite sources into the grovefs binary — an in-process engine, not a database service to install, start, stop, or tune. The authoritative tree is just an ordinary file, `/data/meta/share/share.db` (plus WAL companions).

**Do not** pass `--meta-store` to `meta-server` (only then does it switch to PostgreSQL); **do not open that file with the sqlite3 CLI or raw-copy it while writes are active** — back it up with the five-step cold copy of §16.2 (restore in §16.3).

### 6.1 Scenario B baseline: three-machine sharing (install → start services → make resident)

```bash
# ① 装二进制并分发(同版!混版未经验证;单二进制多角色,客户机除 fusermount 外零依赖)
cargo build --release
for H in 192.168.1.10 192.168.1.11 192.168.1.12; do
  scp target/release/grovefs $H:/tmp/ && ssh $H 'sudo install -m 755 /tmp/grovefs /usr/local/bin/grovefs'
done
# ② 存储机：目录 + token（blocks/ 与 meta/ 首次启动自动建）
sudo mkdir -p /data /etc/grovefs
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
# ③ 先手工起服务验证（两窗口；--listen 缺省 127.0.0.1 必须显式 0.0.0.0）
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$TOK"
grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --token "$TOK"
# PG 档：上一行把 --meta-dir /data 换成 --meta-store postgres://…；本场景后续步骤一字不变（§5.9）
ss -lntp | grep -E '50100|50110'      # 两行都在即成功
grovefs view --meta-dir /data create --view share   # 视图只能显式建：不建就挂被 M_OPEN 拒
# PG 档把 --meta-dir /data 换为 --meta-store <同一个 URI>，在任何连得上的机器上建皆可
# ④ 验完 Ctrl-C，落 systemd 常驻 + 防火墙（unit 全文见 §5.4，只换 IP/路径）
sudo systemctl daemon-reload && sudo systemctl enable --now grove-data-server grove-meta-server
sudo ufw allow from 192.168.1.0/24 to any port 50100 proto tcp
sudo ufw allow from 192.168.1.0/24 to any port 50110 proto tcp
```

Layout: `/data/blocks/` holds bytes (UUID objects, 256 buckets), `/data/meta/share/share.db` holds the directory tree (+ WAL companions), `api_keys.db` appears only once you use `apikey create`; directory entries link bytes through `data_ref` pointers. The env file is scp'd to both clients (`chmod 600`), with the token identical in three places. No `--meta-store` = embedded SQLite (one view per .db); `--meta-store postgres://…` = PG backend (scenario D, see §6.4); no `--role/--peer/--witness` = a single authoritative node (down = metadata plane paused, on-disk data intact; for HA see §5.8/§6.5).

> **The three most mistyped flags**: ① a wrong `data-server --data-dir` = data "cannot be found" (it decides where `blocks/` lands); ② the default `--listen` `127.0.0.1:50052/50053` accepts only the local host — cross-machine must be `0.0.0.0:<port>`; ③ the two `--token`s guard the `OP_OPEN`/`M_OPEN` handshakes respectively; a mismatch = `PermissionDenied` on connect, no retry. Full per-flag table in §5.2.

### 6.2 Client A reads/writes + B read-only, with acceptance (scenario B ⑤⑥)

```bash
# A（192.168.1.11）读写挂载；远程挂载不需 --home，本地零落盘；本段命令三档后端一字不变（客户端不感知后端）
sudo mkdir -p /mnt/da
sudo grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK" -m /mnt/da
# B（192.168.1.12）只读挂载，只多一个 --ro（内核 MS_RDONLY + 文件系统侧守卫，写意图 op 一律 EROFS）
sudo grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK" --ro -m /mnt/db
# 验收：A 写 B 秒读（§12 实时失效推送，不等轮询）
echo hi-$(date +%s) | sudo tee /mnt/da/from_a.txt
sudo cat /mnt/db/from_a.txt        # 期望：即时同内容
sudo touch /mnt/db/x               # 期望：Read-only file system (EROFS)
```

For residency use §5.5's template unit (`grove-mount@.service`, `%i` = view name); B's ExecStart adds one `--ro`; `ExecStartPre=-/usr/bin/fusermount -u` clears dead mounts (on boxes with `fusermount3`, rename the command). To let other users reach the mount point: `--o allow_other` + enable `user_allow_other` in `/etc/fuse.conf`.

> **Three mount traps**: ① `-m` is a flag, not a positional argument — a bare path at line end reports `unexpected argument` in measurement; ② the `--view` name must be created before mounting; ③ `--ro` is a **client-side declaration** — a person on B holding the token can remount without `--ro` and write (the token only governs admission, `--view` only selects the tree). For server-side **hard read-only**, see the next section.

### 6.3 Three permission tiers + revocation drill (scenario C)

The tiers go weak → strong; **picking one is enough**; the order is always **open the server-side gate first → mint keys → then switch clients** (reversed, existing mounts fail on restart for lack of a key). The commands here are the SQLite flavor; on PG replace every `--meta-dir /data` with `--meta-store <the same URI>` (or export `GROVEFS_META_STORE` once), all other flags unchanged — the key store then moves into `grovefs_control.api_keys` (row "API key / call audit" in §22.1).

| Tier | Server-side switch | Client side | What it stops |
| --- | --- | --- | --- |
| 1 · shared token | both services add `--token $TOK` | `--token $TOK` | hosts without the passphrase; **indistinguishable who is who** — evicting means rotating and disconnecting everyone |
| 2 · API key | both services add `--require-api-key` (data side also `--meta-dir /data`) | `--api-key ID:SECRET` | per-caller revocation and audit; any view can still be opened |
| 3 · bound + read-only | tier 2 + `--view share` / `--ro` when minting | same as tier 2 | opening another view fails at handshake; write ops on a read-only key are refused op by op |

```bash
# ① 服务端开门（存储机）：meta 卡 M_OPEN，data 卡 OP_OPEN；--meta-dir 指向元数据根
ExecStart=/usr/local/bin/grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --require-api-key
ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --require-api-key --meta-dir /data
sudo systemctl daemon-reload && sudo systemctl restart grove-meta-server grove-data-server
# ② 铸两把 key（回显一次，库里另存可逆副本：apikey created …）
sudo grovefs apikey --meta-dir /data create --label A-rw --for mount --view share
sudo grovefs apikey --meta-dir /data create --label B-ro --for mount --view share --ro
# ③ 写进 env（GROVE_A_KEY/GROVE_B_KEY）并切客户端：ExecStart 把 --token ${GROVE_TOKEN} 换成 --api-key ${GROVE_A_KEY}（B 加 --ro 留双保险）
# ④ 验证三件事
sudo sh -c 'echo ok > /mnt/da/a.txt' && sudo cat /mnt/db/a.txt   # ① rw key 写成功
grovefs mount --view other -m /mnt/x --api-key "$GROVE_A_KEY" …   # ② 绑定 key 开别的视图 → E_AUTH：bound to view 'share', not 'other'
sudo touch /mnt/db/y                                              # ③ 只读 key 写 → Permission denied（EPERM，非磁盘故障）
# ⑤ 撤销闭环：撤销后 A 机再写 → EACCES；随后挂载干净自卸载（退出码 0，Restart=on-failure 不会重拉）；拿它重挂 fail-fast
sudo grovefs apikey --meta-dir /data revoke --id <A-rw 的 id>
sudo grovefs apikey --meta-dir /data calls --limit 8   # 审计：每次连接（含被拒）都有一行
```

**The four most common traps at this step**

- **All mounts suddenly refused**: `data-server --meta-dir` points at an empty or wrong directory → fail-closed (this is by design). Confirm it is the same root as `meta-server --meta-dir`.
- **systemd does not respawn after revocation**: expected behavior (a clean stop, exit code 0). For automatic retries switch to `Restart=always`; for alerts wire `OnFailure=`.
- **Read-only roles cannot use flock**: lock-class ops count as write intent and read-only keys are always refused; if you need shared locks for read coordination, use a read-write key.
- **Revocation is not "instant"**: re-verification is op-driven, the boundary being "the first server round trip after revocation"; reads served purely from kernel cache are not interrupted.

> **An orthogonal hard one: data-plane admission bound to a Data-Access Capability (against rogue meta-servers)**. All three tiers above only answer "may this caller in" and **never bind "the meta plane and the data plane are the same trusted server"**. Because `data-server` is a flat KV that only trusts the shared token, an attacker holding a legitimate token can stand up a **rogue `meta-server`** anywhere (faking its own authoritative tree/ACL) while pointing clients at the **honest `data-server`**, driving it to read/write bytes that caller should never touch. The closure: configure both services with the same shared HMAC key `K` (`openssl rand -hex 32`); clients need no configuration — the real meta signs a capability with K into every `M_OPEN` reply, the client replays it on the data plane's `OP_OPEN`, and a data-server started with `--data-access-key` verifies with the same K; a rogue meta cannot sign one, and its mounts are refused even with a correct token. `meta-server … --data-access-key "$K" [--data-access-ttl 0]`; `data-server … --data-access-key "$K"`. **Off by default = no capability fields in frames** (opt-in); TTL defaults to `0` = never expires (to survive reconnects), nonzero tightens the replay window. **Honest boundary**: it is "proof of admission through the real meta" (channel binding), **not a per-view ACL** — the capability encodes no view; "this caller may only touch view X" still relies on tier-3 `--view`-bound keys. Details in USAGE §6.1.1.

### 6.4 Switching to PostgreSQL (scenario D)

Goal: client commands **not one character changes**, while the metadata trees and control plane move from local SQLite to PG. **This is either/or, not additive** — one authoritative tree lives in exactly one backend.

```bash
# ① PG 主机：建库 + 角色（不用预建表，首挂时幂等建 schema）
sudo -u postgres createdb grovefs
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'pw';"
sudo -u postgres psql -c "GRANT CREATE, CONNECT ON DATABASE grovefs TO grove;"
# ② 只改 meta-server 启动行（--role/--peer/--witness 不能同时给，否则启动即退）
sudo systemctl stop grove-meta-server
ExecStart=/usr/local/bin/grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 \
     --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs --require-api-key
sudo systemctl daemon-reload && sudo systemctl start grove-meta-server
# ③ 控制面接同一 URI（漏加会“改了不生效”——它们还在改本地文件）；统一 GROVEFS_META_STORE 最稳
export GROVEFS_META_STORE='postgres://grove:pw@192.168.1.20:5432/grovefs'
sudo -E grovefs apikey --meta-dir /data create --label A-rw --for mount --view share
# data-server 的 key 门也跟走：加 --meta-store 后 --meta-dir 不再使用
ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /data \
     --require-api-key --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs
# ④ 验证：一 view 一 schema（grovefs_v_7368617265…）；控制面三张表 api_keys/mcp_calls/view_defs；客户端命令未变
psql "postgres://…" -c '\dn grovefs_v_*'
# ⑤ 备份口径：单实例一次 pg_dump 覆盖树+锁+控制面，多实例逐实例各一份；blocks/ 仍在文件系统单独 rsync；HA 交给 PG 流复制/PITR
pg_dump --format=custom "postgres://…" > grovefs.dump
rsync -a -H /data/blocks/ /backup/blocks/
```

**Four things to know when swapping databases**

- **Old SQLite views do not migrate into PG automatically**: after the switch you must explicitly `view --meta-store postgres://… create --view V` to build the PG schema; to keep the old tree, mount the old store and rsync into the PG view, or rebuild.
- **fork / graft work on PG**: `view fork` copies a whole tree between two schemas with one `INSERT … SELECT` (ledger subscribed in the same transaction); on multi-instance with `--pg-instance S` it switches to "source-DB snapshot → single-transaction row-by-row write into the target", holdings recorded back on the base view's instance and the placement row writing `ledger_instance`; `view graft` picks a subset and re-issues ids — the same contract as SQLite (proven on PG by the `forksrv` suite); derived / alias / MCP governance work likewise.
- **`view export/import` work on both flavors**: one host-agnostic JSONL is portable between SQLite file trees and PG schemas; both cross-backend transfer and rollback go through this pair ([§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import), proven on both by the `xfer` suite); whole-database backup/migration may additionally use `pg_dump` / logical replication (PG).
- **Control-plane commands missing `--meta-store` "write to two places"**: they edit the local `.layout` definitions (nested in the base-view dir, flat in `meta/views/`) and `api_keys.db`, while the server reads PG — manifesting as "changes that never take effect". Exporting `GROVEFS_META_STORE` once is the safest habit.

### 6.5 Primary/standby failover drill (scenario E, optional)

```bash
# 两台 meta-server 各自独立 --meta-dir（快照复制，不共享盘）；客户端写故障转移列表
grovefs meta-server --meta-dir /data/nodeA --listen 192.168.1.10:50110 --role primary --peer 192.168.1.13:50110 --token "$TOK"
grovefs meta-server --meta-dir /data/nodeB --listen 192.168.1.13:50110 --role standby --peer 192.168.1.10:50110 --token "$TOK"
grovefs mount --view share -m /mnt/da --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK"
# 故障转移列表（两个 meta 地址）由 manager define --meta 声明，客户机只指 manager（§4.2）
# 演练：nodeA systemctl stop grove-meta-server → nodeB 日志 "meta HA: promoted to primary at epoch N"
# 客户端自动切备继续写；nodeA 修好后以 standby 起自动降级。RPO=0 加 --sync-repl；防脑裂配 3 个奇数 --witness
```

> **Honest labeling**: with async (the default) RPO ≈ 500ms; a strict two-node setup without `--witness` cannot prevent split-brain (a CAP hard boundary). Add witnesses and it becomes fail-safe: writes freeze when the arbiter majority is unreachable, unfreezing automatically on recovery. Mechanism derivation and regression proof (`test_ha.sh` segments 9–11) in [§18](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert). **This section's shape is SQLite-only**: the native primary/standby serves only embedded SQLite; on PG, HA belongs to streaming replication / `pg_basebackup` / PITR (mutually exclusive with `--role/--peer/--witness` — passing both fails at startup; the "High availability" row of the §5.9 table).

### 6.6 Three daily operations chores (scenario F)

```bash
# 巡检（每天 1 分钟）：进程 + 挂载 + 端口 + 磁盘 + HA 日志
systemctl is-active grove-data-server grove-meta-server; findmnt -t fuse | grep grovefs
ss -lntp | grep -E '50100|50110'; du -sh /data/blocks; df -h /data
journalctl -u grove-meta-server --since yesterday | grep -E 'promoted|demoted|fenced|fail-safe'
# 备份（每周；绝不在写活动时裸拷 share.db）：停机拷或用 .backup/VACUUM INTO；import 过的块必带 -H
sudo systemctl stop grove-meta-server; sudo cp -a /data/meta /backup/meta-$(date +%F); rsync -a -H /data/blocks/ /backup/blocks/
# 恢复（每季度演练）：拷回 → 起服务 → 抽查读写；升级逐台停挂载换二进制（不要 kill，会留死挂载）
```

A PG deployment backs up only two things: `pg_dump` + `blocks/` (multi-instance: one copy per instance, see 8.4); on the SQLite flavor, the HA standby automatically chases the primary's snapshots. Full acceptance criteria and commands for restore/upgrade/credential rotation/failure lookup: see [§16](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced).

### 6.7 Case acceptance checklist + rollback

- ① Both storage-box services are green on `is-enabled`/`is-active` (auto-start at boot OK).
- ② A writes → B reads instantly; B writes → `EROFS` (with a `--ro` key it is `EPERM` even if B remounts without the client-side `--ro`).
- ③ Bytes at the center: `find /data/blocks -type f | head` shows UUID objects growing with writes (`ls /data/blocks` lists the 256 bucket directories); `meta/share/share.db` exists and grows (do not open it directly).
- ④ After the center's `systemctl restart grove-data-server`, client IO reconnects automatically (resilience).
- ⑤ After `systemctl stop grove-mount`, `findmnt` shows no residue; rollback = stop on clients → `disable --now` on the storage box, and as long as /data is not deleted it is a complete backup ([§16.2/14.3](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced)).

All of [§16](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced) applies to daily maintenance; IP mapping: storage box = 192.168.1.10, writer = 192.168.1.11, read-only = 192.168.1.12.

### 6.8 Full terminal transcript (real measured output, verbatim)

**Expand for five transcript segments (equivalent single-host four-process topology: manager 15055 + meta-server 15110 + data-server 15100 + two client mounts, all on one machine; corresponding to the three-machine 192.168.1.10:50055/50110/50100. Re-running .build-bin/run_case_demo.sh reproduces the output verbatim — only the token, key id/secret and timestamps differ per run)**

Capture conditions: grovefs 0.1.0 @ Ubuntu 20.04, **single-host equivalent four-process topology** — manager, both services and two client mounts all on one machine, over `127.0.0.1` only. The ports `15055/15100/15110` in the transcript are the sandbox's real ports, corresponding to your three-machine `50055/50100/50110`; `/tmp/grove_case/…` corresponds to the storage box's `/data` and the clients' `/mnt/da|/mnt/db`. Every segment below is real terminal output (including Chinese-language errors); the token and apikey were one-time random values, since revoked, and key plaintext appears as `<id>:<secret>` in the transcript.

#### ① Storage box: declare the topology, start manager, start both services, create views explicitly

```text
$ grep -o '=.*' /etc/grovefs/grovefs.env | cut -d= -f2
ed68c256d28e807312f77515aee6699b
$ grovefs --home /tmp/grove_case/gm manager define --meta 127.0.0.1:15110 --data 127.0.0.1:15100   # 拓扑只在这里声明一次
deployment 'default' declared in /tmp/grove_case/gm/manager/deployments.json
  meta (failover order): 127.0.0.1:15110
  data (complete member set): 127.0.0.1:15100
  declaration epoch 1
  next: every address above must be a RUNNING server started with --register-with — a roster ships the full declared set (a stripe's members are not a candidate pool), so one declared-but-down data-server fails mounts instead of being skipped. `manager status` shows who has actually registered.
$ grovefs --home /tmp/grove_case/gm manager serve --listen 127.0.0.1:15055   # 前台
manager: join key   /tmp/grove_case/gm/manager/join.key — copy to every node started with --register-with (authorizes a registration; a client never holds it)
manager: roster key /tmp/grove_case/gm/manager/roster.key — copy to every client as `mount --roster-key-file` (signs the answer; symmetric, so keep the manager's copy secret)
manager listening on 127.0.0.1:15055 (host-readable state /tmp/grove_case/gm/manager/deployments.json)
manager: deployment 'default' (epoch 1) — meta [127.0.0.1:15110] data [127.0.0.1:15100]
manager: rosters valid 300s after issue; registrations lapse after 90s of silence; lookups answer from the declaration, live or not
manager: neither key leaves this process — a node proves itself with the JOIN key, a client checks the ROSTER key; heartbeat is ~30s, and a node that cannot reach this service keeps serving its own mounts
$ grovefs data-server --listen 127.0.0.1:15100 --data-dir /tmp/grove_case/data --token "$TOK"   # 前台
data-server listening on 127.0.0.1:15100 (host <本机主机名>, 1 data root(s): /tmp/grove_case/data)   # 三机上用 0.0.0.0:50100,这行还会回显主机名与根列表——各节点根路径常同名,先认 host 再认路径
$ grovefs meta-server --meta-dir /tmp/grove_case/data --listen 127.0.0.1:15110 --token "$TOK"   # 前台
meta-server listening on 127.0.0.1:15110 (base /tmp/grove_case/data, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition (`grovefs view --meta-dir <dir> create --view <name>`); no empty tree is ever auto-created
$ ss -lntp | grep -E "15100|15110|15055"
LISTEN    0         128              127.0.0.1:15100            0.0.0.0:*        users:(("grovefs",pid=3573218,fd=3))
LISTEN    0         128              127.0.0.1:15110            0.0.0.0:*        users:(("grovefs",pid=3573234,fd=3))
LISTEN    0         128              127.0.0.1:15055            0.0.0.0:*        users:(("grovefs",pid=3573207,fd=3))
$ ls /tmp/grove_case/data   # 两个服务启动时自动把骨架建好了
blocks
meta
$ ls /tmp/grove_case/data/blocks | wc -l   # 256 个桶是服务启动时预建的,不等第一个文件
256
$ ls /tmp/grove_case/data/blocks | head -3 ; find /tmp/grove_case/data/blocks -type f | wc -l
00
01
02
0                              # 还没写文件,桶里一个对象都没有是对的
$ grovefs view --meta-dir /tmp/grove_case/data create --view share   # 视图是显式创建的:M_OPEN 拒绝没有树的名字
created BASE view 'share' at /tmp/grove_case/data/meta/share/share.db
  deletes in a base view free the underlying object once no other view references it;
  reshape it with `view define` or publish it under a name with `view alias`.
```

#### ② Client A: read-write mount + writing files

```text
$ grovefs mount --view share --manager 127.0.0.1:15055 --roster-key-file /tmp/grove_case/gm/manager/roster.key --token "$TOK" -m /tmp/grove_case/mnt_da   # 远程挂载不需要 --home
manager 127.0.0.1:15055: deployment 'default' epoch 1 resolved meta [127.0.0.1:15110] data [127.0.0.1:15100] (signature verified, valid for 300s more)
using remote metadata service at 127.0.0.1:15110
using remote data service at 127.0.0.1:15100
mounting view 'share' at /tmp/grove_case/mnt_da (fully remote: no local store)
grovefs FUSE caps granted: ASYNC_READ=true BIG_WRITES=true PARALLEL_DIROPS=true POSIX_LOCKS=true FLOCK=true WRITEBACK=true ATOMIC_O_TRUNC=true AUTO_INVAL_DATA=true READDIRPLUS=true MAX_PAGES=true; max_write req 4 MiB   # 命令行里一个坐标都没给:manager 回答的是签过名的 roster,验不过签就不挂载
$ findmnt -T /tmp/grove_case/mnt_da
TARGET                 SOURCE        FSTYPE OPTIONS
/tmp/grove_case/mnt_da grovefs:share fuse   rw,nosuid,nodev,relatime,user_id=1005,group_id=1005
$ echo hi-1700000000 > /tmp/grove_case/mnt_da/from_a.txt
$ cat /tmp/grove_case/mnt_da/from_a.txt
hi-1700000000
$ mkdir /tmp/grove_case/mnt_da/docs && echo ok > /tmp/grove_case/mnt_da/docs/n1.md
$ ls -lR /tmp/grove_case/mnt_da
/tmp/grove_case/mnt_da:
总用量 5
drwx------ 2 fs fs 4096 11月 22 11:02 docs
-rw------- 1 fs fs   14 11月 22 11:02 from_a.txt

/tmp/grove_case/mnt_da/docs:
总用量 1
-rw------- 1 fs fs 3 11月 22 11:02 n1.md
```

After writing, go back to the **storage box** to see the side effects — two files mean exactly two objects (each object lands in one of the 256 bucket directories by the FNV-1a hash of its key, bucket names two hex digits), and metadata lives in `meta/<view>/<view>.db` (one directory per physical tree, see [§13.1.1](#1311-what-the-metadata-database-actually-stores-three-tables--one-shared-ledger)):

```text
$ find /tmp/grove_case/data/blocks -type f
/tmp/grove_case/data/blocks/40/9ee71f59-bf58-489a-b957-387f7ac04201
/tmp/grove_case/data/blocks/53/06c14bea-56c7-4f27-a64f-a00fea4ed0f7
$ ls /tmp/grove_case/data/meta
_control
share   # share/share.db(+WAL 伴生文件)是这棵树的元数据;_control/ 存钥匙/定义/账本等控制面库
```

#### ③ Client B: read-only mount — can read, cannot write

```bash
$ grovefs mount --view share --manager 127.0.0.1:15055 --roster-key-file /tmp/grove_case/gm/manager/roster.key --token "$TOK" --ro -m /tmp/grove_case/mnt_db
manager 127.0.0.1:15055: deployment 'default' epoch 1 resolved meta [127.0.0.1:15110] data [127.0.0.1:15100] (signature verified, valid for 300s more)
using remote metadata service at 127.0.0.1:15110
using remote data service at 127.0.0.1:15100
mounting view 'share' at /tmp/grove_case/mnt_db (fully remote: no local store, read-only)
grovefs FUSE caps granted: ASYNC_READ=true BIG_WRITES=true PARALLEL_DIROPS=true POSIX_LOCKS=true FLOCK=true WRITEBACK=true ATOMIC_O_TRUNC=true AUTO_INVAL_DATA=true READDIRPLUS=true MAX_PAGES=true; max_write req 4 MiB
$ findmnt -T /tmp/grove_case/mnt_db   # 注意 OPTIONS 里是 ro
TARGET                 SOURCE        FSTYPE OPTIONS
/tmp/grove_case/mnt_db grovefs:share fuse   ro,nosuid,nodev,relatime,user_id=1005,group_id=1005
$ cat /tmp/grove_case/mnt_db/from_a.txt   # A 刚写的,这边直接能读
hi-1700000000
$ ls /tmp/grove_case/mnt_db
docs
from_a.txt
$ touch /tmp/grove_case/mnt_db/x
touch: 无法创建 '/tmp/grove_case/mnt_db/x': 只读文件系统
$ echo bad > /tmp/grove_case/mnt_db/new.txt
bash: /tmp/grove_case/mnt_db/new.txt: 只读文件系统
$ mkdir /tmp/grove_case/mnt_db/zz
mkdir: 无法创建目录 “/tmp/grove_case/mnt_db/zz”: 只读文件系统
```

#### ④ Instant cross-client visibility (real-time invalidation push, not polling)

```bash
# 客户端 A 上：
$ echo "round2-$(date +%s)" > /tmp/grove_case/mnt_da/round2.txt
# 客户端 B 上立即 cat，没刷任何东西：
$ cat /tmp/grove_case/mnt_db/round2.txt
round2-1795345375
```

#### ⑤ Storage box: view-bound / read-only key hardening + clean teardown

```text
$ grovefs apikey --meta-dir /tmp/grove_case/data create --label reader --for mount --view share --ro   # --meta-dir 与 meta-server 同名,指同一个元数据根
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id <id>` reads it back):
  id:    <id>
  owner: <none>
  label: reader
  scope: mount
  view:  share
  rw:    ro (read-only)
  expires: never (set one with --ttl, or `apikey update --ttl`)
  key:   <id>:<secret>

Present it to a `--require-api-key` server as
  grovefs mount --manager ... --roster-key-file ... --api-key '<id>:<secret>' -m /mnt/x
(or export GROVEFS_API_KEY='<id>:<secret>' so it stays out of the command line).
Revoke later with: grovefs apikey --meta-dir /tmp/grove_case/data revoke --id <id>
$ grovefs apikey --meta-dir /tmp/grove_case/data create --label writer --for mount --view share
…  label: writer  scope: mount  view: share  rw: rw (read-write)  key: <id>:<secret>
$ grovefs apikey --meta-dir /tmp/grove_case/data list
#   id                 key          owner            label            scope   view         rw   created                   last_used                 expires / revoked / note
1   <id>               1be1…25bb    -                writer           mount   share        rw   2026-11-22T11:02:55.400045375+00:00 -                         never
2   <id>               49bf…91db    -                reader           mount   share        ro   2026-11-22T11:02:55.394175699+00:00 -                         never
# 本文注(非命令回显):绑定到某一视图的 key 只能开那一个视图；--ro 在服务端带
#  --require-api-key 时逐 op 强制——凭据才是逐调用方的门。key 列印的是入库的头尾
#  指纹，不是 secret（明文不落盘，见 §19）
$ grovefs umount -m /tmp/grove_case/mnt_da; grovefs umount -m /tmp/grove_case/mnt_db   # 收尾:卸两处,再停 manager 与两个服务
unmounted /tmp/grove_case/mnt_da
A umount ok
unmounted /tmp/grove_case/mnt_db
B umount ok
```

Three systemd-related facts not filmed in the transcript (auto-start after `enable --now`, respawn after crash, token re-injected from env after reboot) are standard systemd behavior; this sandbox has no systemd and they were not measured — the acceptance commands are checklist items ①④⑤ in §6.7; run them once on your real machines to verify.

### 6.9 One complete hands-on path per backend (SQLite / PG / treedb, each copied start to finish through acceptance)

A different cut: §6.1–§6.3 above slice by **scenario**, and §6.4 only demos the swap step. This section gives **people who will use exactly one database one complete path** — deploy → use → operate → accept, copyable top to bottom without hopping between the selection/deployment/switch/operations chapters. The examples reuse §6's three-machine topology: storage box `192.168.1.10` (running both meta-server and data-server), client A `.11` read-write, B `.12` read-only, data root `/data`; the PG host is `192.168.1.20`. Replace IPs/paths/passwords with your own.

> **Where the three flavors differ**: between SQLite and PG there are only **2 landing differences** — native HA and in-place `gc --data-dir` belong to SQLite alone; the directory zero-copy intake `grovefs import` works on all three, only writing nodes into their respective backends while bytes still hardlink into the executing machine's own `--data-dir/blocks/`, so it must run on the machine holding the data root; every other command has **the same name and flags, with the addressing knob `--meta-dir` swapped for `--meta-store <URI>`** (the client mount command is **verbatim identical** across all three). The experimental treedb flavor differs in two shapes: **its landing spots are mixed** — trees in the engine, control plane in the server's local SQLite; and passing `--meta-store treedb://…` to `view`/`refs`/`gc` is refused on the spot (only `meta-server` drives the engine), whereas `grovefs mcp` accepts that URI in a `--features treedb` build — definitions stay local, trees are asked of the engine (`docs/mcp_treedb.md`) — so its governance always goes through the server, i.e. the remote governance plane below. The per-command table is in [§22.1's big table](#22-·-command-quick-reference-·-everyones-cheat-sheet), why to pick a flavor in [§4.1](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner), and the per-flavor storage layout in [§8.3](#83-other-view-shapes-derived--alias--fork--graft).

#### 6.9.1 SQLite (the default flavor: the central storage box uses local · <meta-dir>/meta/<view>/<view>.db · , and no database service is installed)

```bash
── 部署（存储机 192.168.1.10）──
cargo build --release                          # 只需 Rust 工具链：不需 libfuse 开发包、不需 pkg-config
sudo install -m 755 target/release/grovefs /usr/local/bin/grovefs
sudo mkdir -p /etc/grovefs /data
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
# 起两个服务（生产写成 systemd 常驻 unit，模板见 §5.4/§5.5；缺省 --listen 是 127.0.0.1，跨机必须显式 0.0.0.0）
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$GROVE_TOKEN"          # 字节落 /data/blocks（首次自动建）
grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --token "$GROVE_TOKEN"         # SQLite：不给 --meta-store；权威树落 /data/meta/<view>/<view>.db
grovefs view --meta-dir /data create --view share                                          # 视图只能显式建：不建就挂被 M_OPEN 拒
sudo ufw allow from 192.168.1.0/24 to any port 50100 proto tcp
sudo ufw allow from 192.168.1.0/24 to any port 50110 proto tcp
── 使用（客户端 A 读写 / B 只读；远程挂载不需 --home，本地零落盘）──
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$GROVE_TOKEN" -m /mnt/da
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$GROVE_TOKEN" --ro -m /mnt/db
echo hi | sudo tee /mnt/da/from_a.txt ; sudo cat /mnt/db/from_a.txt                        # A 写 B 秒读（实时失效推送）
sudo grovefs view --meta-dir /data apikey 2>/dev/null || true   # 要逐调用方撤销/审计：见 §6.3 权限三档
── 运维 ──
systemctl is-active grove-data-server grove-meta-server ; findmnt -t fuse | grep grovefs   # 巡检：进程 + 挂载 + 端口
grovefs du --view share --meta-dir /data --total                                           # 用量：子树字节汇总（本机有 blocks/ 直连）
grovefs refs --meta-dir /data rebuild                                                      # 库被外部 rm 后重算跨视图账本（静止时跑）
grovefs gc --meta-dir /data --data-dir /data --older-than 24h --apply                      # 就地回收孤儿对象（仅 SQLite；须先无活挂载）
sudo systemctl stop grove-meta-server ; sudo cp -a /data/meta /backup/meta-$(date +%F)     # 备份：停机冷拷 .db(+WAL)；绝不在写活动时裸拷（§16.2）
rsync -a -H /data/blocks/ /backup/blocks/                                                  # 内容字节单独备；-H 保硬链接
# 原生主备 HA（SQLite 独有形态）：加 --role/--peer/--sync-repl/--witness，部署与切换演练见 §5.8/§6.5
── 验收（逐条打勾）──
ss -lntp | grep -E '50100|50110'        # ① 两端口 LISTEN
findmnt -T /mnt/da                       # ② grovefs:share,FUSE rw；/mnt/db 为 ro
sudo touch /mnt/db/x                      # ③ 只读端写 → Read-only file system (EROFS)
sudo systemctl restart grove-data-server  # ④ 重启数据服务后客户端 IO 自动重连
```

#### 6.9.2 PostgreSQL flavor (metadata into shared schemas; HA/backup delegated to PG; clients install no PG and hold no connection string)

```bash
── 部署 ──
# 0) PG 主机(192.168.1.20)：建库 + 角色（无需预建表，首挂时服务端幂等建 schema）
sudo -u postgres createdb grovefs
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'pw';"
sudo -u postgres psql -c "GRANT CREATE, CONNECT ON DATABASE grovefs TO grove;"
# 1) 存储机(192.168.1.10)：data-server 与 SQLite 一字不变（字节仍在 /data/blocks，与后端无关）
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$GROVE_TOKEN"
# 2) meta-server 换芯：PG 下把 --meta-dir 整个换成 --meta-store，服务端本地不再落任何权威数据（甚至刻意不建 meta/ 目录，见 §7.3）；不要同给 --role/--peer/--witness，同给启动即退
grovefs meta-server --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs --listen 0.0.0.0:50110 --token "$GROVE_TOKEN"
# 3) 显式建视图（PG：schema 由此命令建出，如 share → grovefs_v_7368617265…；挂载不会替你建）
grovefs view --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs create --view share
sudo ufw allow from 192.168.1.0/24 to any port 50100 proto tcp
sudo ufw allow from 192.168.1.0/24 to any port 50110 proto tcp
── 使用（客户端命令与 SQLite 逐字相同；治理命令把 --meta-dir 换 --meta-store，或统一 GROVEFS_META_STORE env，见 §9.4）──
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$GROVE_TOKEN" -m /mnt/da
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$GROVE_TOKEN" --ro -m /mnt/db
grovefs view --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs define --name lens_docsview --base share --rules /etc/grovefs/docs.rules   # 派生/别名/key/审计都落 grovefs_control
── 运维（PG 无就地 gc、无原生 HA；连接预算 (写地板+读地板)×活跃视图数 + burst ≤ PG max_connections，默认档地板=上限即 12；空闲收回 --pg-pool-idle-secs 默认 60s，引擎驱逐 --engine-idle-secs 默认 300s）──
psql "postgres://grove:pw@192.168.1.20:5432/grovefs" -c '\dn grovefs_v_*'                  # 巡检：一 view 一 schema
psql "postgres://grove:pw@192.168.1.20:5432/grovefs" -c "SELECT count(*) FROM pg_stat_activity WHERE usename='grove';"   # 看连接；卸载静默后应自行回落
grovefs du --view share --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs --data-servers 192.168.1.10:50100 --total   # 用量：树问 PG、字节问 data-server
grovefs refs --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs rebuild           # 重算 grovefs_refs.holders（静止时跑）
grovefs gc --control-server 192.168.1.10:50112 --api-key <id:secret> --data-servers 192.168.1.10:50100 --older-than 24h --apply   # 回收孤儿：PG 无就地形态，走远程 gc（治理口与 admin key 铸造见 §14.9.2/§13.3）
pg_dump --format=custom "postgres://grove:pw@192.168.1.20:5432/grovefs" > grovefs.dump     # 备份：单实例一次覆盖树+锁+控制面，多实例逐实例各一份；blocks/ 仍单独 rsync；HA/PITR 交给 PG 流复制/pg_basebackup
rsync -a -H /data/blocks/ /backup/blocks/
── 验收（逐条打勾）──
findmnt -T /mnt/da                       # ① grovefs:share,FUSE——客户端不知后端是 PG
psql "postgres://…" -c '\dn grovefs_v_*'  # ② 出现 share 的 hex schema
sudo touch /mnt/db/x                      # ③ 只读端写 → EROFS；换库前后客户端命令未变
```

> **Two easiest traps (PG flavor)**: ① **The control plane must point at the same URI** — running `view`/`apikey`/`refs`/`du` without `--meta-store postgres://…` (or `GROVEFS_META_STORE`) writes governance into local files the server never reads, manifesting as "minted keys unrecognized, defined lenses never form, changes with no effect". ② **Mounting will not create your PG schema** — base views must be created explicitly with `grovefs view --meta-store <the same URI> create --view V`; if the schema is missing, `M_OPEN` refuses outright and names that command. The SQLite counterpart: omitting `--meta-store` *is* SQLite, and **while writes are active, do not open or raw-copy** `<view>.db` **with the sqlite3 CLI**.

#### 6.9.3 treedb flavor (experimental: requires a · --features treedb · build; trees in the engine, control plane stays server-local)

```bash
── 部署 ──
# 0) 引擎主机(192.168.1.30)：一台 treedb-server 持自己的 --dir（一份快照 + 一条 WAL）；这一档在本仓没有 per-instance 用户名/密码可填——URI 就是全部身份（docs/adr/0003-treedb-address-identity.md）
# 1) 存储机(192.168.1.10)：data-server 与另两档一字不变（字节仍在 /data/blocks，与元数据后端无关）
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$GROVE_TOKEN"
# 2) meta-server 换芯：--meta-dir 仍给（它住定义与密钥），再加 --meta-store treedb://；逗号列表把新建的树落在最闲的可写实例上（判据与只读副本的硬规矩见 docs/adr/0004-treedb-load-aware-placement.md）
grovefs meta-server --meta-dir /data --meta-store treedb://192.168.1.30:50120 --listen 0.0.0.0:50110 --token "$GROVE_TOKEN" \
    --control-listen 0.0.0.0:50111
# 3) 在持盘主机上铸第一把 admin 账号密钥（控制面就在本地）
grovefs apikey --meta-dir /data create --label ops --for admin --owner root
── 使用（治理必须经服务端：离线命令带 treedb:// 会被拒）──
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' create --view share   # 树建在引擎里，本地不落 <view>.db
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' define --name lens_docs --base share --rules /etc/grovefs/docs.rules   # 定义落服务端本地 meta/share/lens_docs.layout，不进引擎
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' fork --name lab --base share   # fork 的新树种在基所在那个实例上
# 客户端挂载命令三档逐字相同
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$GROVE_TOKEN" -m /mnt/da
── 运维（要拷两样：引擎目录（开归档则连归档目录）+ 服务端那个 --meta-dir；只拷一半会丢另一半）──
# 在线切面 / 冷拷 / 按时间点三种形状逐条命令见 USAGE §12.3
── 验收 ──
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' list   # ① “有哪些视图”的权威是引擎清单（Op::ListViews）
findmnt -T /mnt/da                       # ② 挂载正常，客户端不知后端是引擎
```

> **Two easiest traps (treedb flavor)**: ① **You cannot drive offline commands with `--meta-store treedb://…`** — `view`/`refs`/`gc` refuse outright and name this: ``grovefs view does not drive --meta-store treedb://…: only `grovefs meta-server --meta-store treedb://host:port` (an EXPERIMENTAL `--features treedb` build) serves that engine``; the path is the `--control-server` + admin account key above (§14.9.2). ② **Engine rollback does not roll back the control plane** — after PITR to some seq, views created after that watermark vanish with the engine, but keys minted and definitions created before the watermark remain in the local library; both halves must retreat to the same point together (§12.3).

[← previous**§5 Hands-on deployment**](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) · [next chapter →**§7 VM walkthrough**](#7-·-three-vm-deployment-walkthrough-gfs1--gfs2--gfs-client-·-beginner)

## 7 · Three-VM deployment walkthrough (gfs1 / gfs2 / gfs-client) · beginner

Land the previous four chapters' deployment knowledge on **one fixed topology**, from scratch: two storage nodes `gfs1`/`gfs2` provide data-server, and one `gfs-client` runs meta-server plus the mount. All hostnames, IPs, ports, directories and unit names come from this project's real deployment scripts under `.build-bin/` — copy them to reproduce. Read the tour table first to locate the shape you want, then land it line by line.

### 7.0 Unified deployment-shape tour (start with this table)

| The shape you want | Minimal command skeleton | Metadata-backend syntax differences | Details |
| --- | --- | --- | --- |
| ① Minimal local cluster (four processes on one host) | `grovefs view --meta-dir D create --view V` → locally start `data-server` + `meta-server` + `manager` (`define`/`serve`, both services with `--register-with`) → `mount --view V -m MP --manager H:50055 --roster-key-file F` → `umount MP` | verbatim the same as ②, only the processes sit on one machine: SQLite uses `--meta-dir`, PG uses `--meta-store postgres://…` | [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) |
| ② One storage server | center node runs `data-server` + `meta-server`; clients `mount --manager H:50055 --roster-key-file F` | SQLite: meta-server uses `--meta-dir`; PG: `--meta-store postgres://…` | [§4](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner) / [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) |
| ③ Several storage servers (striping) | each storage node runs a `data-server`; `manager define --data gfs1:50100,gfs2:50100` declares the stripe member set, clients `mount --manager H:50055 --roster-key-file F` | same as ②; striping affects only the data side, the metadata backend is chosen independently | [§13.2](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) / this §7 |
| ④ High availability primary/standby | meta-server adds `--role/--peer/--witness`; `manager define --meta primary,standby` declares the ordered failover list, clients `mount --manager H:50055 --roster-key-file F` | the built-in SQLite HA and PG are **mutually exclusive** (PG relies on streaming replication) | [§18](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert) / [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) |
| ⑤ Auth: shared token | `--token T` in three places (data/meta/mount identical) | backend-independent | [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) / this §7.4 |
| ⑥ Auth: API key | servers add `--require-api-key`, clients `--api-key ID:SECRET` | the key registry lands in `api_keys.db` on SQLite, in `grovefs_control.api_keys` on PG | [§11](#11-·-shared-views-and-the-permission-model-·-advanced) / [§19](#19-·-authentication--read-only--performance-mechanisms-·-expert) |

> **How to read**: if you only want to try one machine, stay at [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) (row ① below is its four-process version); to go to production, land §7.1→§7.6 line by line, each step given in both SQLite and PG forms.

### 7.1 Topology and roles (real values)

| Host | IP | Role | Listening | Directories | systemd units |
| --- | --- | --- | --- | --- | --- |
| `gfs1` | 192.168.122.124 | data-server (storage node) | `0.0.0.0:50100` | `--data-dir /data/gfs1/grove,/data/gfs2/grove` | `grovefs-data-server.service` |
| `gfs2` | 192.168.122.193 | data-server (storage node) | `0.0.0.0:50100` | same as gfs1 (both nodes share the same stripe-root list) | `grovefs-data-server.service` |
| `gfs-client` | 192.168.122.137 | meta-server + manager (mount bootstrap) + client mounts | `0.0.0.0:50053` + `0.0.0.0:50055` | `--meta-dir ~/meta` (view libraries at `~/meta/meta/<view>/<view>.db`), manager state root `--home ~/meta` | `grovefs-meta-server.service` + `grovefs-manager.service` + `grovefs-mount-<view>.service` |

> **Once the stripe-root list exists it must stay fixed**: the count and order of `--data-dir` roots decide which root each object key lands on; adding, removing or reordering **remaps every key** and historical objects become unlocatable. To change machines/IPs, replace that one entry in place — never change the count (see [§13](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced)).

### 7.2 The two storage nodes: start data-server

```bash
# gfs1 与 gfs2 上各跑一份，命令完全相同（同一条带根列表）
grovefs data-server --listen 0.0.0.0:50100 \
  --data-dir /data/gfs1/grove,/data/gfs2/grove --token ${GROVEFS_TOKEN}
```

For systemd residency see [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner); here are the key lines for this topology (the token is injected via `EnvironmentFile`, never into `argv`):

```bash
# /etc/grovefs/cluster.env （root:root 0600，只存密钥，不写进可被 ps 看到的单元文本）
GROVEFS_TOKEN=（openssl rand -hex 16 生成）

# grovefs-data-server.service 的 ExecStart
ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 \
  --data-dir /data/gfs1/grove,/data/gfs2/grove --token ${GROVEFS_TOKEN}
```

### 7.3 gfs-client: start meta-server (two metadata backends)

```bash
# A) SQLite 后端（默认）：元数据落 ~/meta/meta/<view>/<view>.db
grovefs meta-server --meta-dir ~/meta --listen 0.0.0.0:50053 --token ${GROVEFS_TOKEN}

# B) PostgreSQL 后端：元数据落 PG，各视图是 grovefs_v_<hex> schema
grovefs meta-server --meta-store postgres://grovefs:pw@127.0.0.1:5432/grovefs \
  --listen 0.0.0.0:50053 --token ${GROVEFS_TOKEN}
```

> **Backend differences show up only in meta-server and governance commands**: the client mount command and the data-server command are **written identically** across all three backends — a mount points only at the one bootstrap address `--manager` (metadata addresses resolve from the roster), and the PG connection string and the treedb engine address appear only in the server-side `--meta-store`; clients need no backend coordinates at all. The control plane (`view`/`apikey` with `--meta-dir` or `--meta-store`) must point at the **same backend as the server**.

#### 7.3.1 The mount-bootstrap manager (required, also on gfs-client)

Clients resolve their two coordinates only from the manager-signed roster, so this topology must run it too (the command shape is exactly [§5.4](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner)'s, with this topology's addresses):

```bash
# gfs-client 上：先声明拓扑（条带 = data 列表写两个地址，顺序就是槽位），再 serve
grovefs --home ~/meta manager define --meta 127.0.0.1:50053 --data 192.168.122.124:50100,192.168.122.193:50100
grovefs --home ~/meta manager serve --listen 0.0.0.0:50055
# 首次 serve 在 ~/meta/manager/ 下铸 join.key 与 roster.key（都是 0600）：join.key 发给每个带 --register-with 的节点，roster.key 只读下发给每台要挂载的客户机
# 注册只影响 manager status 能否报出谁真的活着，不改变 roster 内容；声明里的 data 列表是完整成员集，宕一个就会把挂载拖失败
```

### 7.4 Create views, then pick an auth mode

**Create the `alice` base view** (run on gfs-client — it can see the `~/meta` filesystem; on the PG backend any machine that can reach the `--meta-store` URI works, see [§8](#8-·-creating-and-using-views-·-beginner)):

```bash
# SQLite 后端
grovefs view --meta-dir ~/meta create --view alice
# 期望回显：created BASE view 'alice' at ~/meta/meta/alice/alice.db

# PG 后端
grovefs view --meta-store postgres://grovefs:pw@127.0.0.1:5432/grovefs create --view alice
# 期望回显：created BASE view 'alice' in postgres://… (schema grovefs_v_<hex>)
```

| Auth | What servers add (gfs1/gfs2/gfs-client) | How the client mount reads | When to use |
| --- | --- | --- | --- |
| shared token | `--token ${GROVEFS_TOKEN}` on both data and meta | `mount … --token ${GROVEFS_TOKEN}` | one passphrase per cluster, simple; rotation requires restarting all mounts |
| API key (revocable per caller) | `--require-api-key` on data and meta (data side also points `--meta-dir` at the metadata root) | `mount … --api-key ID:SECRET` | when you must kick one machine without touching others; keys travel via env, never argv |

```bash
# 铸造一把挂载用 key（gfs-client 上，指向与服务端一致的后端）
grovefs apikey --meta-dir ~/meta create --label gfs-client --for mount
# PG 后端把 --meta-dir ~/meta 换为 --meta-store <与服务端同一个 URI>（key 随之落 grovefs_control.api_keys）
# 之后挂载用 --api-key ID:SECRET 取代 --token；撤销：apikey revoke ID
```

### 7.5 Client mount (striping across gfs1+gfs2)

```text
grovefs mount --view alice -m ~/mnt \
  --manager 192.168.122.137:50055 \
  --roster-key-file /etc/grovefs/roster.key \
  --token ${GROVEFS_TOKEN}     # 或 --api-key ID:SECRET；gfs1+gfs2 的条带成员集与元数据地址由 manager 声明、roster 解析
```

An interactive box can put the mount bootstrap into `~/.config/grovefs/grovefs.conf` (`GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE`/`GROVEFS_TOKEN`), leaving only `grovefs mount --view alice -m ~/mnt` on the command line; precedence and timing in [§9](#9-·-slim-commands--configuration-·-readable-from-zero).

### 7.6 Acceptance (item by item)

```bash
ss -lntp | grep -E '50055|50100|50053'      # 三端口都在 LISTEN（引导/数据/元数据）
findmnt -T ~/mnt                      # 期望 grovefs:alice,FUSE
echo hi > ~/mnt/probe.txt && cat ~/mnt/probe.txt   # 写读通
```

> **Correspondence with the rest of the handbook**: full unit files in [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner), an end-to-end transcript in [§6](#6-·-six-scenarios-copy-them-verbatim-·-beginner), striping/GC mechanics in [§13](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced), HA in [§18](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert), the permission model in [§11](#11-·-shared-views-and-the-permission-model-·-advanced). This §7 only strings commands together on a real topology until they run.

[← previous**§6 Six scenarios**](#6-·-six-scenarios-copy-them-verbatim-·-beginner) · [next chapter →**§8 Creating & using views**](#8-·-creating-and-using-views-·-beginner)

## PART II · Working with views and configuration

Deploying only stands the services up; views do the real work. This part teaches you to create base views, mount them (local / remote), produce derived views / aliases / forks, and how configuration precedence and activation timing actually work.

## 8 · Creating and using views · beginner

Deploying only stands the services up; views do the real work. This chapter walks every daily action through four steps — **create → mount → reshape → debug**; commands and outputs match the current version. Deep details of each shape link back to their chapters by anchor; this section only guarantees "it runs if you copy it, and you know why".

### 8.1 Creating a base view (the canonical copy) — only three commands build one

A base view is the only physical tree **whose content you can write and whose bytes are truly reclaimed when the name is deleted**. The test is whether stdout contains the three letters `BASE`: **present means the canonical copy was created, absent means it was not**.

| Entry | Command | Key output (verbatim) |
| --- | --- | --- |
| cluster / explicit first-class action | `grovefs view --meta-dir D create --view team`; on PG swap in `--meta-store postgres://…`, every other flag unchanged (§22.1) | `created BASE view 'team' at …` |
| zero-copy intake of an on-disk directory (creates the view if absent) | `grovefs … import --view team --source DIR` (runs on all three flavors, provided it sits with the bytes — nodes go into the backend named by `--meta-dir`/`--meta-store`, bytes hardlink into the executing machine's own `--data-dir/blocks/`; remote shape in [§14.7](#147-zero-copy-intake-of-existing-data-·-grovefs-import-·--the-directory-stays-where-it-is)) | first line `created BASE view 'team' (target was absent); imported N object(s)` |
| loading back `view export`'s JSONL | `grovefs view --meta-dir D import --view team --in F` (the same JSONL works on both flavors; switch to `--meta-store` for cross-backend transfer, [§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import)) | `imported BASE view 'team' from F: N node(s), …` |

> **On which machine to create**: these commands talk to the metadata backend directly, **never proxied through meta-server**. On SQLite they must run on the machine whose filesystem `--meta-dir` (or its `--home` fallback) points at; on PG, any machine that can reach the `--meta-store` URI. Details in [§14.0.1](#1401-which-operations-produce-a-base-view-four-entry-points-of-the-canonical-copy-and-three-illusions).

### 8.2 Mounting a view (point at one bootstrap address only)

| Shape | Syntax | Key point |
| --- | --- | --- |
| mount (the only shape) | `grovefs mount --view team -m /mnt/team --manager HOST:50055 --roster-key-file F [--deployment NAME] [--token T \| --api-key ID:SEC]` | both service addresses resolve in one step from the manager's signed roster — metadata is an ordered failover list, data the full stripe member set, neither typed by the client any more. Clients hold no authoritative data locally, so **there is no** bootstrap-less mount; the bootstrap address can fall back to env / config file (see [§9](#9-·-slim-commands--configuration-·-readable-from-zero)). **Whichever metadata backend runs behind the server, this line is written identically** |
| missing bootstrap / failed verification | `grovefs mount --view team -m /mnt/team` (no `--manager`/`--roster-key-file`) | exits non-zero printing the refusal: `--meta-server`/`--data-servers` were removed from `mount` entirely, coordinates have a single source; a roster that fails verification (missing key, bad signature, expired, unknown version) likewise refuses the mount and leaves no mount point — no "mount first, warn later" ([§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)) |
| read-only / zero-cache | add `--ro` / `--no-cache` | details in [§12](#12-·-cross-client-consistency-·-advanced) |

Unmount: `grovefs umount /mnt/team`.

### 8.3 Other view shapes: derived / alias / fork / graft

Four view kinds = four verbs; `grovefs view --help` ends with a legend. The four verbs are **literally identical** across the three backends (SQLite / PostgreSQL / treedb), only the addressing knob changes (`--meta-dir` / `--meta-store postgres://…` / `--meta-store treedb://…`); the "produces" column below gives the SQLite placement under the v3 `nested` default (new family members nest inside the base-view directory; `flat` instead uses top-level `meta/views/*.layout` + `meta/F/F.db`), and the PG counterparts are: definitions into `grovefs_control.view_defs`, fork trees into a `grovefs_v_<hex>` schema (full table in §22.1). The table gives "create → what you get → the fundamental difference from a base view":

| Kind | Verb | Produces | Difference from a base view |
| --- | --- | --- | --- |
| derived (lens) | `view define --base B --name lens_D --rules F` | one `meta/B/lens_D.layout` rule file (nested; `meta/views/lens_D.layout` under flat; the name must carry the `lens_` prefix) | the mount is **read-only**, writes go back to base `B`; it has no physical tree of its own, deleting the definition frees no bytes |
| alias | `view alias --real R --name bias_A` | one `alias R` mapping line (the name must carry the `bias_` prefix) | just a public rename of the writable `R`; `R` can no longer be mounted directly afterwards |
| fork | `view fork --base B --name F [--empty]` | an independent `meta/B/F/F.db` (nested default; flat `meta/F/F.db`; structure writable) | content is `EROFS`; byte ownership stays under the base view's name; deleting the name reclaims no bytes |
| graft | `view graft --name F --src B --map plan.tsv` | moves existing entries into a fork/base view zero-copy | creates no view; it only relocates/renames according to a plan |

> **Which shapes have an "entity", and where each flavor stores it**: base views and forks each own a physical tree (a `node` table in the engine); derived lenses and aliases **have no entity** — a lens is just "base view + rule text", an alias just "name → real view"; all the storage they occupy is one definition row in the control plane. Where definitions and the control plane land follows the server's backend flavor, and the three shapes differ:

| Shape | Has an entity | SQLite (default, `--meta-dir D`) | PostgreSQL (`--meta-store <spec>`) | treedb (experimental, `--meta-store treedb://…`) |
| --- | --- | --- | --- | --- |
| base view | a physical tree | `D/meta/V/V.db` | schema `grovefs_v_<hex(V)>` | a tree inside `treedb-server --dir` |
| fork | a physical tree (entries copied from the base) | `D/meta/<base>/F/F.db` + `F.layout` alongside | another `grovefs_v_<hex(F)>` schema, the definition one row in `view_defs` | a new tree in the engine, planted **on the base's instance**; the definition stays local at `D/meta/<base>/F/F.layout`. On this flavor a fork **can be created, listed, deleted, and mounted**: `M_OPEN` on this flavor hands the fork name to the engine and asks instance by instance (the treedb branch of `physical_tree_exists` goes through `find_tree_home`); once mounted it still allows structure writes and answers content writes with `EROFS` (§14.9.2) |
| derived lens | none — rule text | `D/meta/<base>/lens_D.layout` | one row in `grovefs_control.view_defs` | local `D/meta/<base>/lens_D.layout`, **never enters the engine** |
| pure alias | none — name mapping | `D/meta/<real>/bias_A.layout` | one row in `grovefs_control.view_defs` | local `D/meta/<real>/bias_A.layout`, **never enters the engine** |

> The same distribution covers apikeys, web accounts and grants, and call audits: the SQLite and treedb flavors land them server-local at `<meta-dir>/meta/_control/{api_keys,web_accounts}.db`, the PG flavor in `grovefs_control.{api_keys,web_accounts,web_grants,mcp_calls}` (nothing local at all). **The cross-view ledger is the one row that differs per flavor**: SQLite keeps it in `<meta-dir>/meta/_control/refs.db`, PG in the shared table `grovefs_refs.holders`, and the treedb flavor has no local ledger — holdings are maintained op by op by the engine, so `refs.db` never even appears under that flavor's `_control/` (`refs rebuild` is refused on the spot there, [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)). Per-flavor details in [§6.9](#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance) and [§22.1](#22-·-command-quick-reference-·-everyones-cheat-sheet).

Deep practice: [§14.5](#145-display-lens-·-mount---layout-rulestxt) display lenses / [§14.6](#146-server-side-derived-views-·-grovefs-view-define-·--·-mount---view-derived-name) derived / [§14.8](#148-pure-aliases-name-governance-·-grovefs-view-alias) alias / [§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork) fork+graft / [§14.9](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp) the MCP tool plane.

### 8.4 Common wrong turns (explained fully here)

| Mistake | What actually happens |
| --- | --- |
| `mount --view ghost` while `ghost` does not exist | refused outright: `views are created explicitly; run … create/init first` — **mounting never creates a view for you** |
| deleting a fork expecting byte reclamation | deleting a fork only severs structure; bytes stay on the base view's ledger; reclaiming needs `view rm --name B --base` ([§14.8.3](#1483-deleting-a-whole-base-view-bytes-included-·-grovefs-view-rm---base)) |
| running `view create --meta-dir D` on a client to "create remotely" | on SQLite `--meta-dir` is a local path and never contacts a remote meta-server — run it on the machine that can touch that filesystem ([§14.0.1](#1401-which-operations-produce-a-base-view-four-entry-points-of-the-canonical-copy-and-three-illusions)) |
| treating `fork`/`alias` as a security boundary to hide data | governance only changes presentation: visible means readable, readable means writable back (except fork content); real access control is token / API key / `--ro` ([§11](#11-·-shared-views-and-the-permission-model-·-advanced)) |

[← previous**§7 VM walkthrough**](#7-·-three-vm-deployment-walkthrough-gfs1--gfs2--gfs-client-·-beginner) · [next chapter →**§9 Slim commands & config**](#9-·-slim-commands--configuration-·-readable-from-zero)

## 9 · Slim commands & configuration · readable from zero

Repetitive long commands (center address, ports, token, API key) can move wholesale into one **configuration file**, leaving `grovefs mount --view alice -m /mnt/alice` as the daily one-liner. This section states the full contract: **where it lives, whether you can name it, what format, what precedence, which keys are accepted, and which are deliberately excluded** — each item maps to the `load_config_file()` implementation.

### 9.1 The value chain: one invariant precedence

Every knob's precedence is **always**:

> **CLI flag > currently exported environment variable > configuration file > built-in default**

Mechanically there are only two steps: **①** on the very first line of `main()`, *before* clap parses arguments, the config file is read line by line into the environment — filling **only keys not already set** (existing env values are never overwritten; this is where "env beats file" comes from). **②** each command then consumes those values through its existing "fall back to env when the flag is absent" logic. The config file never talks to commands directly; it merely **pre-seeds the environment**.

> **Background mounts don't lose it either**: `mount` re-execs a child when it daemonizes (the default), and the child **inherits the parent's environment**, so values seeded from the file carry over — changing processes loses nothing.

### 9.2 Where it lives, can you name it (lookup order)

| Order | Location | Notes |
| --- | --- | --- |
| ① (priority) | the path in `$GROVEFS_CONFIG` | explicit, must be **non-empty**. Set but **unreadable** → prints `warning: GROVEFS_CONFIG=… not readable; continuing with env/defaults` and carries on with env/defaults (**non-fatal**). |
| ② (default) | `$HOME/.config/grovefs/grovefs.conf` | the default when `$GROVEFS_CONFIG` is unset. **Missing → silently skipped** (normal, no warning). `$HOME` unset → the whole load is skipped. |

> **Exactly one file, never merged**: ①② are "whichever exists wins", a pick-one relation — user-level and project-level copies are **never** combined. To use different configs per environment, repoint `$GROVEFS_CONFIG`.

To use a non-default location, name it ad hoc (one-off):

```bash
GROVEFS_CONFIG=/etc/grovefs/prod.conf grovefs mount --view alice -m /mnt/alice
```

### 9.3 File format and parsing rules (line by line)

`KEY=VALUE`, one per line; every rule is pinned by the `config` regression suite:

| Syntax | Parse result |
| --- | --- |
| blank lines, lines starting with `#` | skipped (trailing whitespace trimmed first, too) |
| `export KEY=VALUE` | the `export` prefix is stripped — **the same file can also be `source`d into a shell**, shared with scripts |
| `KEY="va lue"` / `KEY='va lue'` | matched quotes (length ≥2) are stripped, so values **may contain spaces** (paths, rule text); single or double quotes both accepted |
| keys without the `GROVEFS_` prefix | a `warning: … is not a GROVEFS_* knob; ignored` **with file:line**, then skipped (other lines continue) |
| malformed lines without `=` | a `warning: …: not a KEY=VALUE line; ignored` **with file:line**, then skipped |

```bash
# ~/.config/grovefs/grovefs.conf —— 一份可 source、可当配置双用的例子
GROVEFS_META_SERVER=10.3.10.170:20053
GROVEFS_DATA_SERVERS=10.3.10.170:20100
GROVEFS_TOKEN=mysecret
GROVEFS_META_STORE=postgres://grovefs:pw@10.3.10.170:5432/grovefs
export GROVEFS_API_KEY=05b4b85d:fa2fe75     # id:secret，密钥不进 argv（ps/shell 历史看不到）
# GROVEFS_HOME 是节点侧动词与两个服务的默认存储根；挂载不读它
```

### 9.4 Which keys can be configured (one lookup table)

Every row below is "environment variable ↔ equivalent flag ↔ who consumes it", all taken from actual fallback sites in the source:

| Environment variable | Equivalent flag | Consumed by (activation scope) |
| --- | --- | --- |
| `GROVEFS_HOME` | `--home` | **the global default storage root**: node-side verbs (`view create`/`gc`/`import`/`apikey`/`du`) and the two services' own fallback (`base_dir()`); `mount` **never reads it** |
| `GROVEFS_META_SERVER` | `--meta-server` | `du` (node-side metadata fetch); **no longer drives `mount`** — a mount's metadata address now resolves from the roster |
| `GROVEFS_DATA_SERVERS` | `--data-servers` | `du` / `gc` (node-side byte fetch); **no longer drives `mount`** — a mount's data address now resolves from the roster |
| `GROVEFS_STRIPE_BYTES` | `--stripe-bytes` | `mount` (cross-server stripe chunk size, default 16MiB, meaningful only when the roster-resolved data list has multiple addresses; **invalid values refuse the mount, never silently ignored**) |
| `GROVEFS_MEMBER_ID` | `data-server --member-id` | `data-server` (this node's stable identity id within the stripe cluster; **invalid values refuse startup**, see §13.2) |
| `GROVEFS_MANAGER` | `mount --manager` | `mount` (the **only** coordinate source for a mount: the bootstrap service address; metadata/data coordinates all resolve from its signed roster, see [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)) |
| `GROVEFS_ROSTER_KEY_FILE` | `mount --roster-key-file` | `mount` (the key file that verifies roster signatures; a manager without it refuses the mount) |
| `GROVEFS_DEPLOYMENT` | `--deployment` | `mount` / `meta-server` / `data-server` (which deployment you belong to, i.e. the name declared by `manager define --name`; default `default`) |
| `GROVEFS_REGISTER_WITH` | `meta-server/data-server --register-with` | `meta-server` / `data-server` (which manager to register with) |
| `GROVEFS_JOIN_KEY_FILE` | `--join-key-file` | `meta-server` / `data-server` (the join-key file authorizing registration; clients never hold it) |
| `GROVEFS_TOKEN` | `--token` / `--data-token` / `--meta-token` | `mount` / `data-server` / `meta-server` / `du` (the shared admission passphrase) |
| `GROVEFS_API_KEY` | `--api-key` / `--data-api-key` / `--meta-api-key` | `mount` / `du` (revocable per-caller credentials) |
| `GROVEFS_STORE_KEY` | — (no flag, env only) | `apikey` / `meta-server` / `web` (the wrap material that decrypts the reversible secret copies stored in the DB, 64 hex; unset falls back to `<meta-dir>/meta/_control/store.key`; on SQLite, if neither exists a key is minted on first use; on PG there is **backend isolation** — the SQLite `store.key` path is neither read nor written, the wrap material comes only from env `GROVEFS_STORE_KEY` (a shared table, so every deployment must share one value), and without this env the secret is show-once, see `test_pg.sh` section 10) |
| `GROVEFS_META_DIR` | `--meta-dir` | `meta-server` (the metadata root); `view` / `apikey` / `mcp` do not read it — when the control plane gives no explicit `--meta-dir`, the anchor is `--home` (which itself falls back to `GROVEFS_HOME`) |
| `GROVEFS_META_STORE` | `--meta-store` | `view` / `apikey` / `mcp` / `meta-server` / `data-server` / `du` (PG control-plane addressing; when no flag is given this env is the fallback, see `resolve_store()`) |
| `GROVEFS_MCP_API_KEY` | —— (no same-named flag) | the dedicated variable for `grovefs mcp`'s key gate |
| `GROVEFS_STATS` | `--stats` | `mount` (`=1`/`true` enables per-stage latency telemetry) |
| `GROVEFS_BW_READ` / `GROVEFS_BW_WRITE` | `--bw-read` / `--bw-write` | `mount` (bandwidth shaping; **invalid values refuse the mount, never silently ignored**) |

Beyond the keys in the table, for any `GROVEFS_`-prefixed key `load_config_file()` only "sets it in the environment if not conflicting", but **only those actually read back by commands ever take effect** — a key nobody consumes raises no error, yet does nothing either.

### 9.5 What is deliberately excluded

- **`--view` / `-m` (mount point) / `--source` have no env fallback** — they differ per mount; writing them into the file (say `GROVEFS_VIEW=alice`) raises no error, but no code ever reads them. These arguments **must stay on the command line**.
- **Key files need `chmod 600`**: if the file carries a token / API key, lock the permissions — the same contract as putting `GROVEFS_API_KEY` in env; a world-readable key file equals a leak.

> **Do not confuse the other two kinds of files**: this section's `grovefs.conf` (feeds environment variables), a view's **rule file** `*.layout` (display lenses, see [§14.6](#146-server-side-derived-views-·-grovefs-view-define-·--·-mount---view-derived-name)), and `view define --rules FILE` (the rule content) are three different things with entirely different jobs.

### 9.6 How it is written in resident service deployments

**systemd does not automatically read `~/.config/grovefs/grovefs.conf`** (that fallback is for interactive users). Resident deployments use a unit's `EnvironmentFile=` pointing at one central file, shared by both units:

```bash
# /etc/default/grovefs（属 root:root、权限 0600）
GROVEFS_META_STORE=postgres://grovefs:pw@localhost:5432/grovefs
GROVEFS_TOKEN=mysecret

# /etc/systemd/system/grovefs-meta-server.service
[Service]
EnvironmentFile=/etc/default/grovefs
ExecStart=/usr/local/bin/grovefs meta-server --listen 0.0.0.0:20053 --require-api-key
LimitNOFILE=65535
# 地址由 --meta-dir 或 GROVEFS_META_DIR 定；--token 缺失时从 GROVEFS_TOKEN 回退
# LimitNOFILE 不是可选件：systemd 的 DefaultLimitNOFILE 是 1024，服务端会在批量写入上打 EMFILE（为什么见 §5.4）；data-server 与 web 两条 unit 同样加这一行，改完 systemctl daemon-reload 再 restart
```

> **Interactive boxes and resident boxes each use their own**: personal machines write `~/.config/grovefs/grovefs.conf`; servers write `/etc/default/grovefs` and declare it via `EnvironmentFile=` in the unit. The two are not mutually exclusive, but systemd **must explicitly declare the latter before reading it**.

### 9.7 Activation timing: when it is read, when it is re-parsed every time

The config file is read exactly once, **in the first instant of process startup**: `main()`'s first line `load_config_file()` runs *before* clap parses arguments, seeding the file's `GROVEFS_*` lines into the environment (filling only unset keys). Every grovefs command is a new process, so file edits take effect on the **next command**; but running daemons **do not hot-reload**.

| Configuration item | Read / parse timing | When a change takes effect |
| --- | --- | --- |
| config file `grovefs.conf` / `$GROVEFS_CONFIG` | read once at the start of each command process | edit the file → the next command picks it up; **does not affect** already-running service processes |
| an exported environment variable | the process inherits it from the parent environment | changing it requires restarting that process / opening a new shell; backgrounded mounts keep the values present at launch |
| `meta-server` / `data-server` server-side coordinates | the server binds `--listen/--token/--require-api-key/--meta-store` **at startup** | changing server config requires **restarting the service process** (systemd restart) |
| `token` / `api-key` | the client handshake validates against the current value; the key registry is looked up **per call** on the server | after `apikey revoke`, live mounts are locked out within ≤1s (no restart needed); token rotation requires restarting the involved processes |

By command plane: `token`/`api-key` are re-resolved on every **mount** run; `--meta-server`/`--data-servers` are re-resolved on every **du / gc** run (falling back to env when the flag is absent; the two mount coordinates are now resolved from `--manager`'s roster, see [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)); in the **view / apikey / mcp** control plane `--meta-dir` has **no** env fallback and must be given explicitly (when omitted the anchor falls to `--home`, which itself falls back to `GROVEFS_HOME`), while `--meta-store` does have the fallback key `GROVEFS_META_STORE` (source `resolve_store()`, see the §9.4 table) — in multi-cluster deployments it is the global key to watch most carefully (see [9.8](#98-one-client-machine-against-many-clusters--views--credentials)); server-side coordinates are read exactly once when the service process starts. Precedence is invariant: `flag > env > config file > default` (see [9.1](#91-the-value-chain-one-invariant-precedence)).

> **Regression source**: the behavior above is pinned end-to-end by `.build-bin/test_config.sh` (the `config` suite, 37 assertions): the precedence chain, comments/`export`/quoted values/non-`GROVEFS_*` key ignoring/bad-line located warnings/a non-readable explicit `$GROVEFS_CONFIG` being non-fatal, plus a real FUSE mount driven purely by the file with no coordinates at all.

### 9.8 One client machine against many clusters / views / credentials

The config file and environment variables feed commands **one process-global set of coordinates**: a single grovefs command reads exactly one file (the either/or of §9.2), every `GROVEFS_*` key has exactly one value, and there is **no mechanism that auto-matches by mount point, view name or credential**. The correct shape for coexisting clusters = making the command see **exactly that one cluster's one set of values** on each execution.

| Shape | Syntax | Where it fits |
| --- | --- | --- |
| one conf per cluster, `$GROVEFS_CONFIG` per call | `GROVEFS_CONFIG=~/grovefs-gfs.conf grovefs mount --view alice -m ~/mnt/alice` | the workhorse shape on interactive machines; two commands each read their own file, addresses and credentials stay invisible to each other, so cross-wiring is impossible by construction |
| shell function wrapper | `gmnt_gfs() { GROVEFS_CONFIG=~/grovefs-gfs.conf grovefs mount --view "$1" -m "$2"; }` | same as above without the per-call env prefix; the function name is the cluster name |
| systemd per-view instances, each with `EnvironmentFile=` | in the template unit (`grove-mount@.service` from [§5.4](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner)) use `EnvironmentFile=/etc/grovefs/%i.env`, one 0600 coordinate file per instance | long-lived multi-cluster mounts; credentials isolated per instance, journal auditable per instance |
| `export` inside a session | `export GROVEFS_MANAGER=…` | **single-cluster sessions only** — under multiple clusters it is the direct source of the value-crossing trap below |

> **The value-crossing trap (measured behavior, not hypothetical)**: the config file **only fills keys not already set** (§9.1), so a leftover `export` from cluster A in your shell **silently beats** cluster B's config file: export `GROVEFS_MANAGER=<A address>` first, then run mount with `GROVEFS_CONFIG=<B's file>`, and the resolution banner still prints the `<A address>` cluster. Avoidance: for the long run use **per-cluster conf + function wrappers** instead of exports; `unset` before switching clusters, or start commands with `env -u GROVEFS_MANAGER -u GROVEFS_TOKEN grovefs …`; the mount banner's `manager … resolved meta […] data […]` and `using remote metadata service at …` lines are a free way to verify coordinates.

An example of two files (the gfs three-machine cluster and §9.3's 10.3.10.170 cluster coexisting on one client, both `chmod 600`):

```bash
# ~/grovefs-gfs.conf —— gfs1/gfs2 存储 + gfs-client 元数据（挂视图 alice）
GROVEFS_MANAGER=192.168.122.137:50055
GROVEFS_ROSTER_KEY_FILE=~/roster.key
GROVEFS_TOKEN=…          # 或 GROVEFS_API_KEY=id:secret

# ~/grovefs-lab.conf —— 另一套集群
GROVEFS_MANAGER=10.3.10.170:20055
GROVEFS_ROSTER_KEY_FILE=~/roster.key
GROVEFS_API_KEY=id:secret

# 各自挂载，互不干涉；视图名与挂载点仍留在命令行（§9.5）
GROVEFS_CONFIG=~/grovefs-gfs.conf grovefs mount --view alice -m ~/mnt/alice
GROVEFS_CONFIG=~/grovefs-lab.conf grovefs mount --view bob -m ~/mnt/bob
```

> **Control-plane isolation under multiple clusters**: `--meta-dir` for `view`/`apikey`/`mcp` has **no env fallback** (§9.4), so giving it explicitly per cluster (on gfs-client that's `--meta-dir ~/meta`) is the first gate against accidental edits; `--meta-store` however falls back to the global `GROVEFS_META_STORE` — a leftover export points governance commands at **a different PG set**, so always unset or use a function wrapper before switching clusters; `GROVEFS_HOME` can indirectly move the control-plane anchor through the `--home` fallback, so don't keep it set long-term on a multi-cluster machine.

[← previous**§8 Creating & using views**](#8-·-creating-and-using-views-·-beginner) · [next chapter →**§10 Core concepts**](#10-·-what-it-is-core-concepts-and-the-four-view-kinds-·-readable-from-zero)

## PART III · Understanding the mechanics

Once you can use it, look at the mechanisms: the four-view model, where bytes and metadata live, the two-layer permission stack, cross-client consistency.

## 10 · What it is: core concepts and the four view kinds · readable from zero

> **Chapter goal** tell the four view shapes apart (the copy / the filter / the door plate / the photo album) and memorize three hard rules. **Prerequisites**: §1's six keywords; comfortable with `ls/cat/mkdir`. **Skippable** readers who just want a quick run can stop after "four views in one table" and go to §2.

In one sentence: it separates "what whom you can see (the view)" from "where bytes actually live (the object)". Each user gets an independent directory tree, mutually invisible; bytes all land in the physical block directory, stored exactly once.

#### view

Each user gets an independent directory tree (hierarchy is yours, mutually invisible). On SQLite that is `<meta-dir>/meta/<view>/<view>.db`; on PG it is a `grovefs_v_<hex>` schema.

#### object

A file's real bytes: one UUID-named object under `blocks/` (large files may be striped across several). Directory entries store only the object key, never the bytes.

#### storage root · --home

The default root for `blocks/` + `meta/`: a fallback for node-side verbs and the two services (a storage machine normally names its own `--meta-dir` / `--data-dir`). **Mounting never reads it** — clients write nothing locally; bytes and the tree live only in those two server-side directories.

> **Remember in three sentences:**

- A view = a directory tree + pointers, **bytes always live in `blocks/`**; deleting a name does not delete bytes (only the last reference reclaims).
- `--view` is **an arbitrary label**, not a Linux user; two machines mounting the same `--view alice` = seeing the same tree.
- Permissions come from **token / API key**, not the system uid; the isolation granularity is **a whole view tree**, not a single path.

>

**What exactly is --view? (nothing to do with Linux usernames)**

It never calls `getpwnam`, never validates a uid, never requires `useradd`. `alice`, `team-a`, `u42`, or even a CJK name are all fine, and the name serves exactly two places: ① the library/schema name; ② the `grovefs:<view>` label shown on the mount point.

Inside the tree you may `mkdir`/`touch` any number of files and directories at any depth, no different from your own home; `--manifest` is only an entry point for pre-building a skeleton, not a cap on path count.

Authorization does not come from a Linux identity but from **being able to reach the storage root** + **server-side admission** (optional `--token`, or revocable `--require-api-key` + `mount --api-key`).

### Four views: first tell apart "the copy / the filter / the door plate / the photo album"

Writing data does **not** create a base view — writes only add nodes to a tree that already exists. Base views are created explicitly by `view create --view` (`import` also builds a tree when the target is missing); **an unknown view name is refused outright**, `meta-server`'s `M_OPEN` and the node-side commands talking to the backend directly use the same test, and there is **no** switch to fall back to lazy creation. The four shapes' on-disk table:

> **Explicit creation (must read)**: every mount goes through `meta-server`, and its `M_OPEN` test is: when `meta/<name>/<name>.db` (on PG the `grovefs_v_<hex>` schema) does not exist it refuses outright, with a readable reason, and **never** creates an empty library at mount time. This rule has no switch.

#### base view = the copy

A real physical tree `meta/<V>/<V>.db`; the authoritative owner of the data, you can write content and deleting the name truly reclaims bytes.

#### derived = a read-only filter

Builds no tree, only writes `meta/<base>/<D>.layout` (nested default, inside the base-view directory; `meta/views/<D>.layout` under flat) plus (`base B` + rules); the mount is read-only and writes go back to the base view.

#### alias = a door plate

Builds no tree, only one `alias R` line; mounting yields R, the whole tree writable, while R's real name cannot be mounted directly meanwhile.

#### fork = a photo album

Directory entries copied into `meta/<base>/<F>/<F>.db` (nested default, nested inside the base-view directory; flat `meta/<F>/<F>.db`); structure modifiable, content read-only, bytes shared with the base view.

#### The four shapes in one table

|  | base view | derived view | pure alias | fork |
| --- | --- | --- | --- | --- |
| **essence** | a real physical tree | base tree + rules (no tree built) | name → real view (no tree built) | an independent physical tree (entries copied from the base tree) |
| **create command** | `view create --view V` | `view define --name lens_D --base B --rules F` | `view alias --name bias_A --real R` | `view fork --name X --base B` |
| **files added** (nested default) | `meta/V/V.db` | `meta/B/lens_D.layout` | `meta/R/bias_A.layout` | `meta/B/F/F.db` + `meta/B/F/F.layout` (definition lives with the tree) |
| **modify directories** | writable | read-only | writable | writable |
| **write content** | writable | `EROFS` | writable | `EROFS` |
| **delete one name** | removes the base tree's name; bytes freed only when the ledger hits zero | not deletable (goes through the base) | equivalent to deleting on the real view | removes only the fork's own name; the base tree untouched |
| **delete the whole view** | `view rm --base`: delete the tree + reclaim bytes nobody holds | `view rm --name`: deletes only the definition | `view rm --name`: deletes only the definition, the real name is restored | `view rm --name`: deletes definition + its own tree + recomputes the ledger |

#### Choosing: which one fits my scenario

| Scenario | Use | Concrete effect | One command |
| --- | --- | --- | --- |
| a team shares one tree, everyone reads and writes | **base view** | Alice writes a file → Bob sees it on the next access (same tree) | `grovefs view --meta-dir D create --view team` |
| give an auditor a read-only view, hiding `/tmp` and internal docs | **derived view** | one rule `hide /tmp`, they can't see it, you keep writing as usual | `view define --name lens_audit --base team --rules hide.txt` |
| republish a dataset under a memorable name without exposing the internal one | **alias** | outsiders mount `bias_public`, internally `raw-data-2024` is unmountable meanwhile | `view alias --name bias_public --real raw-data-2024` |
| reshape a messy ingested directory into something human without uploading new files | **fork** | copy the tree → rename/move freely → content bytes shared, never copied | `view fork --name lab --base team` |
| put a slice of the base view into a new structure with new names | **fork + graft** | create an empty fork (base given via `--base`) → load the listed files per plan, renaming one by one (`graft` inherits that base when `--src` is omitted) | `view fork --base team --empty --name lab` `view graft --name lab --map plan.tsv` |

> **Three hard rules:** ① derived mounts are read-only, `write`/`truncate` return `EROFS`; fork structure operations are allowed, content writes return `EROFS`. ② an object is truly reclaimed only when the global ledger `refs.db` hits zero. ③ derived / alias / fork are all **not security boundaries** — anyone who can mount the base name still sees the whole tree; hard isolation means separate views + token / API key.

#### Three frequent follow-ups (don't mistake the "filter" for a "copy")

| Question | Answer | Where you can see it |
| --- | --- | --- |
| does a derived view **copy** the base view? | **No.** It writes one `.layout` text file, copying neither directory entries nor bytes. Directory reads compute the shape live from the base tree per the rules. Having no tree of its own is exactly why it can't be modified. | after `view define` there is only `meta/B/lens_D.layout` (nested; `meta/views/lens_D.layout` under flat), no tree library for `D`; `view list` prints `view 'D' -> base 'B': …(read-only)`. |
| is an alias just the base view renamed? | **Yes.** The same tree, the same bytes. The only difference is name governance: while the alias exists, the real name `R` is refused. | it takes exactly one line `meta/R/bias_A.layout` (nested; `meta/views/bias_A.layout` under flat) containing `alias R`; files written under `A/` appear instantly under `R/` (the same inode). |
| is a fork full metadata — can I restructure but not delete the underlying data? | **First half is right.** A fork has its own modifiable directory tree; content writes give `EROFS`. Deleting a name only removes the fork side, the base tree is untouched; byte reclamation depends on the ledger hitting zero. | `view fork` creates `meta/B/F/F.db` (nested default, inside the base directory; flat `meta/F/F.db`) and records it in `refs.db`; `view rm` deletes the fork's tree, the base tree untouched. |

**Do you really need derived views? Can "alias + read-only API key" replace them? (deep selection, skippable)**

**Only when you want "the whole tree read-only" can it be replaced; the moment you need to change the shape, it cannot.** The two control **two orthogonal dimensions**: the key controls "may you write", the derived view controls "what you see and at which path".

| Dimension | alias `A -> R` + read-only key | derived view `D over B` |
| --- | --- | --- |
| the tree you see after mounting | **the whole tree** | **the shape the rules leave** (excluded names `ls` with `ENOENT`) |
| can paths be reorganized | no (shape identical to `R`) | yes (`map`/`link`) |
| key granularity | only "bound view + ro/rw" | the rules themselves are **path-level** |
| quantity and names | one real view **can have only one alias**, and the real name is unmountable meanwhile | unlimited count, the base view stays mountable as before |
| the nature of read-only | **a permission**: `set-ro` hot-switches in place (the server gate takes effect bidirectionally hot, each with a ≤1s re-check window; for mounts whose key was already ro at handshake and the kernel has set them read-only, releasing requires remounting) | **a contract**: mounting with an rw key still gives `EROFS` |

**Conclusion:** if it's only "don't let people write" → a read-only key suffices (you don't even need the alias); if you also need "don't let people see everything" or "hand it over at a different path" → you must use a derived view (or a separate view); the two can be combined. The security boundary is always the key/view; `.layout` is only a presentation rule.

**fork's four-step ledger, measured: deleting a name ≠ deleting bytes (full table and timing semantics in §14.8.1)**

**Essentials:** a fork copies no bytes, it only records one more holder. Base view writes → `holders=1`; `view fork` → `holders=2`; `rm` inside the fork → `holders=1` (**bytes still there**, the base view can still read); `rm` on the base view too → the ledger hits zero and the object is truly reclaimed. "fork + delete rows" can materialize the same visible shape, but you get snapshot semantics (base-tree changes are not followed; measured on 20,201 entries: fork 0.61s/3.5MB vs define 0.00s/47 bytes). Selection: **freeze a copy, decoupled from the base tree → fork; several read-only lenses on one live tree → derived**.

#### What each command writes to disk (one-line version; full table in · [§22](#22-·-command-quick-reference-·-everyones-cheat-sheet) · )

Where the four main commands land (nested default): `view create`/`init` build `meta/V/V.db` (mounting a missing library **refuses outright**); `view define`/`alias` write just one line inside the base-view directory, `meta/B/lens_D.layout` (under flat they concentrate into `meta/views/X.layout`); `view fork` builds `meta/B/F/F.db` + `meta/B/F/F.layout` in the same directory + ledger entries; `view rm` deletes definitions/trees and recomputes the ledger. Bytes always live only in `blocks/<2hex>/<key>` (the bucket name = the two lowercase hex digits of `FNV-1a(key) % 256`, not a prefix of the key), and every view stores only a `data_ref`. The full per-command table is in [§22](#22-·-command-quick-reference-·-everyones-cheat-sheet).

The `view` family's parameters (`--name/--base/--real/--retire/--rules/--manifest/--data-dir` etc.) are tabulated in [§22](#22-·-command-quick-reference-·-everyones-cheat-sheet)'s command cheat sheet.

The rule file's four verbs (`hide/only/map/link`) and the resolution order of `mount --view X` are in [§14.11](#1411-the-four-instructions-of-a-derived-view-·-hide-·--·-only-·--·-map-·--·-link-·-in-detail) and [§14.10](#1410-the-rule-sheet-for-building-views-four-forms-names-definition-files-and-the-resolution-order); to run all four shapes end to end first, go straight to [§14.12 recipes](#1412-hands-on-recipes-and-best-practices-complete-frames-and-command-sequences-you-can-paste).

**The 8 easiest traps (expand)**

1. **Writing data does not create a base view.** New trees come only from `init`/`view create`/`import`; mounting a missing library refuses and creates no empty tree.
2. **Derived views are read-only and are not a permission boundary.** Anyone able to mount the base name still sees the whole tree; for isolation use separate views + token/API key.
3. **An alias locks the real name.** While it exists `mount --view R` is refused; deleting the alias restores the real name (for new mounts only). One real view can have only one alias at a time; rotate with a single `--retire` command.
4. **A fork copies only directories, never bytes.** Content writes give `EROFS`; deleting the fork leaves the base tree alone; files added to the base tree later do not automatically appear in the fork; the semantics are identical across the three backends (SQLite copies the `.db` rows, PG does a cross-schema `INSERT … SELECT` (with `--pg-instance` it instead goes source-snapshot → row-by-row into the target), treedb plants the new tree on the base's instance); on treedb the fork tree lives in the engine and `M_OPEN` also decides fork names from the engine inventory (`find_tree_home`), so all three flavors behave the same once mounted; only `view graft` is refused on that flavor (§14.9.2).
5. **`--layout` and a published `.layout` definition file are two different things.** The former affects only this mount and is writable; the latter is a server-side named definition and is read-only (nested lands in the base-view directory, flat in `meta/views/`). Giving both `--view derivedname --layout F` locally means the explicit `--layout` wins and the published definition is bypassed; if the target view was never created, you get an error outright. Pick one.
6. **Bytes are truly reclaimed only when the ledger hits zero.** Deleting a derived view or alias removes only the definition; deleting a fork removes only its own tree; deleting a name in any view still waits for `refs.db` to have no other holder before the object is freed.
7. **`view define` may run before the base tree exists.** It warns base tree missing and only enforces at mount time; `view create` first, then define, saves one debugging round.
8. **A misspelled view name errors immediately; you never get an empty tree.** Both locally and server-side, uncreated view names are refused — that is the only behavior, there is no switch.

**Error reference:** `EROFS` = read-only filesystem (derived mounts, fork content writes); `EPERM` = operation not permitted (creating inside a synthetic directory, the server-side derived write gate).

#### Where each of the four write intents fails (open / write / fsync timing)

The same "the write won't go through" fails at **different steps** depending on the shape. A content-read-only mount no longer asks the kernel to write back page cache (writeback), so the `EROFS` for append/normal writes **returns on the first `write(2)`**, in the same tier as the open-time refusal of truncates; the shell's `>>` errors out on the spot instead of faking success. The one remaining exception is **a live view mounted through the server (`meta-server`/`data-server`) being switched in place by `apikey set-ro`** (kernel mount flags cannot change mid-flight): the failure only becomes visible when the server gate is reached during the fsync round trip; a local `--home` mount has no server credential gate (admission is enforced by filesystem permissions), so `set-ro` does not affect existing mounts. The table below marks the failure step per shape; per-`open` probe output follows in the code block.

| Shape | Structure writes mkdir / rename / unlink | Content writes · truncate-class open (`O_RDWR\|O_TRUNC`), `truncate` | Content writes · append/normal write: `write()` on `O_WRONLY` / `O_APPEND` / `O_RDWR` | What a shell `>>` append looks like |
| --- | --- | --- | --- | --- |
| **base view** (writable key) | allowed | allowed | allowed | rc=0, bytes really land |
| **pure alias** A→R (underlying writable) | allowed (same tree) | allowed | allowed | rc=0; a write to A is a write to R (same inode) |
| **derived lens** D over B | `EROFS` (the whole mount is read-only, `mkdir` errors on the spot) | `EROFS` | `EROFS` | the write never gets through; `>>` errors too, no fake success |
| **fork** (structure writable / content read-only) | allowed (reorganize directories freely) | `EROFS` **refused at open** (`shell >` truncate rc=1) | `EROFS` **returned on the first `write(2)`** (no page-cache buffering; the first write after creating an empty file is likewise refused on the spot) | rc=1 reporting read-only filesystem, no fake success |
| **read-only API key** | on **remount** it takes the same path as a derived lens (`client_ro` → kernel RO): every open refused; **when a server-mediated mount is switched in place by `set-ro`**: the write gate is on the server and there is no local kernel flag to change (a local `--home` mount has no credential gate, `set-ro` does not affect existing mounts) | remount: refused at open; set-ro switch: the server refuses, the failure surfaces on the fsync round trip | same two branches as the left | after remount no fake success; at the moment of a `set-ro` switch an existing `>>` inside a live mount may still return rc=0 (≤ re-check window + dirty pages unflushed); activating and releasing ro each carry a ≤1s re-check window (no reconnect inside a mount) |

```text
# 逐 open 形态单独看 errno（fork 挂载，当前版本实测；shell 重定向另跑一次对照）
O_WRONLY         : open+write(1B) -> errno=30 (Read-only file system)   # 首次 write 即拒
O_WRONLY|O_APPEND: open+write(1B) -> errno=30 (Read-only file system)
O_RDWR|O_TRUNC   : open 即被拒 errno=30 (Read-only file system)
os.truncate      : errno=30 (Read-only file system)
shell 追加 >>    : rc=1，bash 报“写错误: 只读文件系统”
shell 截断 >     : rc=1（open 阶段即 EROFS）
# 结构写不受影响：touch（空建）、mkdir、rename、unlink、chmod 均放行；
# 新建文件后的写同样在首次 write 即拒，新文件保持 0 字节
```

> **Why the truncate class refuses at open and the append class at the first write:** truncation on `O_TRUNC` is part of open semantics, so the metadata layer can decide content-read-only at open and answer `EROFS` directly; append/normal writes are data operations, and a content-read-only mount **never requests `WRITEBACK_CACHE`** from the kernel — every `write(2)` is a synchronous FUSE write request, so the filesystem-layer read-only gate can refuse it back to user space on the very first write (a fork mount has no write throughput to lose: every write would be refused anyway). Writable base-view mounts still enable writeback merging, so sequential write throughput is unaffected.

Full command walkthroughs of the four shapes (build tree → derived → fork → alias → cleanup) in [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) and the case sections [§14.5](#145-display-lens-·-mount---layout-rulestxt)–[§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork).

### Frequently used flags at a glance

One line per item: "what it does + how you write it"; full semantics in the respective chapters.

| Flag | What it does | How to write it | See |
| --- | --- | --- | --- |
| `--home DIR` | default storage root (`blocks/` + `meta/`) for node-side verbs and the two services; **mounting never reads it** | `grovefs --home /data/myfs view create --view team` | §2 / [§8.2](#82-mounting-a-view-point-at-one-bootstrap-address-only) |
| `--meta-dir DIR` | the server-side metadata root (where `meta/` lives) | `meta-server --meta-dir /data/cluster` | §5 |
| `--data-dir DIR` | the directory where data-server actually writes bytes | `data-server --data-dir /data/gfs` | §5 |
| `--view V` | view name (an arbitrary label, unrelated to Linux users) | `mount --view alice` | §10 |
| `-m DIR` | the local mount point | `mount --view alice -m /mnt/alice` | §2 |
| `--meta-server` / `--data-servers` (removed from mount) | once used to type the two service addresses by hand; **now removed from `mount` entirely**, only node-side verbs like `du`/`gc` still read them | node-side: `du --view X --meta-server H:20053 --data-servers H:20100 --total` | [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address) / §13.5 |
| `--stripe-bytes SIZE` | striping chunk size (default 16MiB; only meaningful for a multi-address data list resolved from the roster) | `mount --stripe-bytes 8M` | §13.2 |
| `--manager HOST:PORT` / `--roster-key-file F` | the **only** coordinates typed by hand at mount time: point at this single bootstrap address, and the metadata/data coordinates resolve in one step from the roster signed by the manager (no key → mount refused) | `mount --view alice --manager 10.0.0.9:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice` | [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address) |
| `--register-with HOST:PORT` / `--join-key-file F` | a node registers itself with the manager; `--advertise-addr` reports the outward address, `--deployment` says which declaration it belongs to | `data-server … --register-with 10.0.0.9:50055 --join-key-file /etc/grovefs/join.key` | [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address) |
| `--token STR` | shared admission passphrase (same value on server and client) | `data-server --token xyz`; client `mount --token xyz` | §5.3 |
| `--api-key ID:SECRET` | revocable per-caller credential | `mount --api-key 05b4:fa2f` (env `GROVEFS_API_KEY`) | §11.1 / §14.9.1 |
| `--meta-store URI` | direct PG connection (control plane + metadata all on PG) | `view --meta-store postgres://user:pw@host/db list` | §6.4 / §11.2 |
| `--ro` / `--no-cache` | read-only mount / disable all client caching | `mount --view X -m /mnt/x --ro` | §12 |
| `--layout F` | local rules at mount time (this mount only, writable) | `mount --view X -m /mnt --layout my.rules` | §14.5 |
| `--stats` | per-phase latency telemetry (p50/p90/p99) | `mount --view X -m /mnt --stats` | §19 |
| `--cache-ttl SEC` | enlarge the kernel attr/dentry cache TTL (default 2s) | `mount --cache-ttl 30` | §21 |
| `--bw-read / --bw-write RATE` | client bandwidth shaping (e.g. `50M`; `0` = unlimited) | `mount --bw-write 100M` | §19 |
| `--no-readdirplus` | disable the READDIRPLUS speed fallback (for troubleshooting) | `mount --no-readdirplus` | §21 |

[← previous**§9 Slim commands & config**](#9-·-slim-commands--configuration-·-readable-from-zero) · [next chapter →**§11 Shared views & permissions**](#11-·-shared-views-and-the-permission-model-·-advanced)

## 11 · Shared views and the permission model · advanced

> **Chapter goal** understand the two-layer permission stack (token admission + api-key gate), mint "view-bound / read-only" keys, hot-switch them in place, rotate secrets, revoke. **Prerequisites**: §6 scenario B ran one remote mount. **Skippable** for a local trial you may leave both gates off (both are server-side options) — reading the "one picture" suffices; the key-minting cheat sheet is §14.9.1.

GroveFS's permission stack has exactly two layers — **the token = cluster admission, the view name = tree selection**. The `--view` string itself is not an identity: any uid that mounts the same `--manager` deployment (the roster resolving to the same meta-server) + `--view alice` lands on alice's single authoritative tree, sees each other's writes, so multi-user sharing of one view works out of the box.

### One picture: client (viewer) → gate → view → storage

```text
隔离单位是 view 名，不是客户端——N 个客户端 ↔ M 个 view（多对多），
隔离单位是 api key 的视图绑定 (--view) / 只读 (--ro)(<meta-dir>/meta/_control/api_keys.db；PG 后端为 grovefs_control.api_keys) 决定「哪个调用方能开哪棵 view、读写还是只读」（铸造见 §19/§14.9.1）

客户端 A · uid=1000   mount --view alice ─┐
客户端 B · uid=2000   mount --view alice ─┤ 同一个 --view → 落进同一棵树；一个客户端也可
客户端 C · uid=1000   mount --view bob    ─┘ 同时挂多个 view（多对多）
        │
        ▼  TCP 帧 M_OPEN(view, token, uid, api_key)   客户端从不开 db 文件 / 不持 PG 连接串
┌─ meta-server（单一权威写者）—— 按序过门，再路由
│   ① token 校验   不匹配 → E_AUTH（集群准入，唯一确定性门；uid 自报属 advisory）
│   ② api-key 门 服务端 --require-api-key 时：scope 非 mount/any、缺失/无效/已撤销 → E_AUTH（带拒因原文）；key 若 --view 绑定，开其它视图同样握手即拒
│                  活连接每秒复证一次（有流量才查），撤销即断开该挂载并使其自卸载
│   ③ ro 写门 key 若 --ro：每个写意图 op 直接 E_NOTPERM（data 面内容写 EROFS），M_OPEN 回包告知只读挂载
│   ④ view 名 → 引擎缓存  首次 M_OPEN 打开已存在的树，之后同 view 命中同一实例
└──┬──────────────────────────────────────────
   ▼ view=alice                        ▼ view=bob
  alice 权威树（A、B 共享，写串行化）    bob 权威树（仅 C，与 alice 互不可见）
   ├── SQLite（默认）： 一 view = 一棵独立树目录  <meta-dir>/meta/alice/alice.db · bob/bob.db
   └── PostgreSQL（--meta-store）：一 view = 一个独立 schema grovefs_v_616c696365 · grovefs_v_626f62

结论：数据库里独立存储的单位是「视图」而非「每个客户端」；alice 的树不管被几台机器挂都只有这一份。
数据面与视图树解耦：文件字节走 data-server → 存进其 --data-dir 下的 blocks/<key>，树里只存 data_ref 引用。
```

> **Does multi-machine LAN sharing of one tree require PG? — No.** Sharing comes from "the same `meta-server` + the same `--view`", **unrelated** to whether the substrate is SQLite or PG. The default embedded SQLite (zero external dependencies) already supports multi-client mounts, write serialization and real-time invalidation push, proven by the `metasrv`/`freshness`/`locks` suites on pure SQLite. **PG lives only on the server**: `--meta-store` is an option unique to `meta-server`; clients neither have nor see it.

**So when should you move to PG? (either/or, not additive)**

- **A replacement relation**: one authoritative tree lands on exactly one of the two backends. With SQLite you install no PG; after moving to PG the view tree no longer lands in `.db` files, and the control plane (view definitions / keys / audits) moves into PG's `grovefs_control` schema as well, leaving no control-plane file locally.
- **PG's incremental value**: persistence / HA / backup / PITR delegated to a mature database, plus metadata **write parallelism**.
- **Write parallelism (PG only, opt-in)**: on the SQLite backend a view has a **single writer** (one authoritative connection + a mutex, writes serialized); with `--meta-store postgres://…` the write path relaxes to a **SERIALIZABLE write pool** of up to 8 connections (the HopsFS route, the transaction substrate handed to PostgreSQL's own SSI), so concurrent writes on disjoint rows commit truly in parallel and the conflicting side retries transparently (details in §11.2).
- **The write side also caches prepared statements**: the read pool already cached them (≤16 per connection), and write connections are now the equal (≤32 per connection); `postgres` 0.19 has no `prepare_cached`, so this is a hand-built per-connection statement table with zero SQL changes inside the transaction body. Single-connection one transaction 577–670µs → 316–330µs; bench write throughput N∈{1,4,8} at 3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s (the PG write-throughput row in §6.2 is exactly these three tiers).

### 11.1 Many people sharing one view (per-caller differentiated permissions = view-bound / read-only keys)

Several machines, different OS users, all running `mount --view alice --manager … --roster-key-file …`, land in the same tree: metadata centralized via `meta-server` (one SQLite/PG tree, writes serialized), content centralized via `data-server` (one `blocks/`); `ls` or `cat` is instantly visible across machines, and real-time invalidation push guarantees convergence.

To separate roles inside one shared tree (a read-only reviewer, or restricting a caller to certain views), mint each role a **view-bound / read-only API key** — minted at the central metadata root (`--meta-dir` identical to the meta-server's):

```text
# rw 协作者：只能开 alice、可读写
$Y apikey --meta-dir /data/cluster create --label coworker --for mount --view alice
# 只读订阅者：只能开 alice、且写一律被服务端拒
$Y apikey --meta-dir /data/cluster create --label reader   --for mount --view alice --ro
$Y apikey --meta-dir /data/cluster list                                          # 查看 view / rw 列
$Y apikey --meta-dir /data/cluster set-ro --id <ID> --rw                         # 只读→读写，原地热切换（不带 --rw / 带 --ro 则切回只读）
$Y apikey --meta-dir /data/cluster revoke --id <ID>                              # 撤销（支持唯一前缀）
```

#### Two dimensions: which tree it opens / whether it may write

- **View binding `--view V`**: the key opens only V; opening another view gives `E_AUTH` at `M_OPEN` (with the refusal reason verbatim); omitting `--view` yields a system-level key that can open any view.
- **Read-only `--ro`**: every write-intent op is **re-checked dynamically per op** on the server and answers `E_NOTPERM` (the client's FUSE side surfaces `EPERM`, data-plane content writes `EROFS`, distinct from the HA standby's `E_ROFS` failover signal); reads proceed as usual, and the `M_OPEN` reply also tells the client to mount read-only. **Switchable in place**: `apikey set-ro --id <ID> --rw` goes back to read-write, without `--rw` (or with `--ro`) back to read-only — on its per-second re-verification tick for sessions with traffic the server re-reads the credential row's current `ro` value (the same path as revoke), so established mounts **need no re-minting and no reconnect** and start allowing/refusing per the new value within ≤1s; the single exception: a mount that already took kernel-level read-only at handshake still needs a remount to lift the OS-layer cap (the server gate has flipped, but the kernel refuses writes before they reach the server).

#### Where credentials live and how you take them back

- **Storage**: on SQLite it is the control-plane library `<meta-dir>/meta/_control/api_keys.db` (table `api_keys(id, label, secret_hash, scope, view, ro, revoked_at, owner, note, expires_at, created_by, secret_hint, secret_enc)`); on PG it is `grovefs_control.api_keys` with no local file (the control plane follows the metadata backend, see §11.2). Authentication only checks `secret_hash` (a SHA-256 digest); `secret_enc` is a **reversible ciphertext copy** of the same `<id>:<secret>` credential (`sbx1.<nonce>.<ct>.<mac>`, unlockable only with the store key, and what `apikey secret` reads), so plaintext never enters the database in a readable form — obtaining just `api_keys.db` still yields no usable credential; `secret_hint` stores a **first-4 + last-4** fingerprint (not invertible), so "seeing a key in the list" and "holding a usable credential" are two different things; `note`/`expires_at`/`created_by` are three ledger fields, and the expiry is compared by the server on every authentication (an expired key is refused exactly like a revoked one, and the row is still listed).
- **Revocation**: `revoke` only marks the row revoked (past calls keep their attribution); the server re-proves each connection with traffic once per second, and a locked-out mount prints the server's refusal reason then **unmounts cleanly** (leaving no `Transport endpoint is not connected`), while mounts with other keys are unaffected.
- **uid is only used for attribution**: the client reports uid defaulting to `geteuid()`, overridable with `mount --run-as-uid N`, recorded only into lock arbitration and audits — **never an access-control gate**.

#### Two behavior boundaries you must know

- **Lock-class ops count as write intent**: `flock`/`F_SETLK` (including lock renewal) must write the central `locks` table, so a read-only key always gets `E_NOTPERM`→`EPERM` on them; a read-only role needing shared locks for read coordination must use an rw key instead.
- **Revocation is op-driven**: the enforcement boundary is "the first server round trip after the revoke" — reads answered entirely by the kernel cache need no round trip and are not interrupted (they are blocked from the next round trip on).

> **Honest boundary**: the uid a TCP client self-reports is **advisory** (clients can forge it); real cluster admission is held by `--token` / `--require-api-key`, and "who may touch which tree, read-write or read-only" is hard-enforced server-side through the key's `--view`/`--ro` binding. Proven by the `mountkey` suite's 76 assertions (view-bound keys refusing cross-view mounts plus audit attribution / read-only keys having writes refused server-side / `set-ro` hot-switching rw↔ro in place on live mounts with no reconnect).

### 11.2 Swappable metadata backend: SQLite ↔ PostgreSQL

This concerns only `meta-server`'s authoritative storage; the **wire protocol** clients see is unchanged. Default embedded SQLite (one view = one `<home>/meta/<view>/<view>.db`), or the whole thing on PostgreSQL (full swap procedure in [§5.9](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner)):

- **Either/or, no coexistence or layering**: once you pass `--meta-store postgres://…`, view trees go only to that backend and no view `.db` is created or opened; any `.db` left in `db-path` is just the pre-switch copy, which the server no longer reads or writes.
- **The control plane follows the backend**: view definitions / keys / audits all enter the shared schema `grovefs_control` (`view_defs` / `api_keys` / `mcp_calls`), and `grovefs view` / `apikey` / `mcp` / `data-server` reach the same URI via `--meta-store` (or env `GROVEFS_META_STORE`), writing no control-plane file locally.

```text
# 默认（SQLite）
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110

# PostgreSQL：一 view 一个 schema grovefs_v_<hex(view)>，事务化 rename/unlink/lock
$Y meta-server --meta-store postgres://user:pw@10.0.0.9:5432/grovefs --listen 0.0.0.0:50110   # PG 下 --meta-dir 可省，服务端本地不落权威数据

# 客户端命令完全一致（仍 --manager host:port --view alice）
$Y mount --view alice \\
     --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- **Switching mid-flight is a one-way move**: single-view metadata via `view export/import` (one host-agnostic JSONL that works on both flavors, evidenced on both by the `xfer` suite, [§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import)); whole-database moves go via `pg_dump` (PG) / a cold copy of `.db` (SQLite). Dual writes are not supported; the switch procedure is in [§6.4](#6-·-six-scenarios-copy-them-verbatim-·-beginner).
- **Non-SQLite flavors are mutually exclusive with the built-in HA**: `--meta-store postgres://…` or `--meta-store treedb://…` plus any `--role standby / --peer / --witness` fails fast at startup, the error naming that scheme (`VACUUM INTO` snapshot replication is a SQLite feature); on PG, hand HA to PostgreSQL's own **streaming replication / logical replication / PITR** — inherently stronger than file-level snapshots anyway; the treedb flavor recovers via **the engine's own WAL and snapshots**, native snapshot forwarding is unimplemented there, and `meta-server` runs as a single instance.
- **The control plane travels with the metadata backend**: on SQLite, keys/audits land in `api_keys.db` and view definitions in `<name>.layout` (the v3 `nested` default nests them inside each base-view directory `meta/<base>/`; only `flat` puts them in top-level `meta/views/*.layout`); on PG both go entirely into the `grovefs_control` schema — one `pg_dump` covers trees + locks + control plane, with no locally tracked control-plane file to cold-copy separately (proven by the `control` suite; see §16.2).
- Table creation is done idempotently by the server on a view's first `M_OPEN` with `CREATE SCHEMA IF NOT EXISTS` + `CREATE TABLE IF NOT EXISTS`, so no pre-migration script is needed; the root node is fixed at id=1, `setval(pg_get_serial_sequence(...), MAX(id))` aligns the sequence, and the `ROOT_INO` semantics are exactly the same as SQLite.
- **Write parallelism (PG only, opt-in)**: the default SQLite backend is a **single writer** per view (one authoritative connection + a mutex); with `--meta-store postgres://…` the write path becomes a **SERIALIZABLE write connection pool** of up to `PG_WRITE_POOL_SIZE = 8` connections (the HopsFS route, the transaction substrate handed to PostgreSQL's own SSI): concurrent writes on disjoint `(parent_id, name)` rows commit truly in parallel, and the one case of overlapping read/write is aborted by SSI and retried transparently (200µs–25ms exponential backoff, `SERIALIZATION_MAX_ATTEMPTS = 12`), with `SQLSTATE 40001/40P01` never leaking to POSIX callers; the cycle-check read of `rename` and the refcount GC read of `unlink` fold back into the same transaction. This relaxes "one authoritative writer" into "one authoritative scheduler (serially equivalent)", and invariants I1–I4 hold clause by clause under any schedule SSI accepts.
- **Several PG instances: an instance registry + view placement** (storage layout, schema shape, routing and switching in [§24.2–§24.5](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)): `--meta-store` accepts an inline comma list (auto-named `pg1..pgN`) or a `file:` instance registry (each line `name = postgres://…` or field lines `name | host[:port] | user | password | dbname`, the first entry = the control plane; bad lines fail fast with a line number and refuse to start), and each view's `grovefs_v_<hex>` schema lands on **exactly one** instance, decided by the placement table `grovefs_control.view_placement` (stores only instance names, never credentials): `view create` auto-picks the least-loaded instance, `--pg-instance` pins it explicitly (the web console's create-base-view form turns the same decision into a dropdown: the list comes dynamically from `store.info`'s `pgInstances`, defaulting to "auto" = least load while naming the current landing spot and appending each instance's placed-view count, hidden for single-instance/non-PG flavors; the overview page separately lists the same ledger's **instance view distribution** — the create dropdown, the overview ledger and the server-side placer all read the one `view_placement` table), fork follows the base view by default (`view fork --pg-instance` pins the tree to a shard, [§24.4](#244-multi-instance-the-instance-registry--view-placement)), `view import` places automatically, `view move` relocates afterwards ([§24.5](#245-the-switch-mechanism-moving-an-existing-view-to-another-instance--·-view-move-·-)'s four-step switch snapshot→build→flip→retire), and `view rm` forgets the placement row. Clients never see instances — meta-server routes at `M_OPEN` by the resolution order (single instance pass-through → placement row → self-healing on scale-out → legacy hash-shard fallback) and **refuses rather than guesses** when the control plane is unreachable ([§24.4](#244-multi-instance-the-instance-registry--view-placement)). `view list` merges across instances, `refs rebuild` recomputes per instance and sums, and server-side `gc` scans the cross-instance union. Boundaries: ① one instance = one independent "metadata + content" domain (`grovefs_refs.holders` is one ledger per instance, SQL transactions cannot span databases), so **each instance must have its own data-server**; ② fork may cross instances (the tree lands on the shard, the ledger holding is recorded on the base view's instance, routing writes the placement row), but `graft`'s source and target must be on the same instance (it names the two landing spots in the error rather than connecting to the wrong server); ③ adding machines to the instance set **does not** move the landing spot of already-placed views (the placement row decides), and creating a second database in the same cluster does not raise capacity (`max_connections` is per cluster process). Evidence: `test_pg.sh` section 8's 55 assertions (including a measured four-step move) + `.build-bin/probe_pg_shard.sh` (hash-routing compatibility layer: two databases' 8 view schemas land "in one and only one", one meta-server serving both sides, no ledger cross-wiring between shards) + 15 resolution/placement unit tests (`shard_tests`).
- **Why no Redis**: Redis's K/V+TTL model is not isomorphic to a view tree (rename/unlink/hardlink/refcount GC need transactions, locks need row-level arbitration) — forcing relational semantics into Redis means rebuilding a PG in the application layer, at negative return. **GroveFS adds PG only, never Redis**.

> Proven by `test_pg.sh`'s 19 assertions (rejecting the PG+HA combination, single-client CRUD/rename/hardlink/symlink, counting `grovefs_v_<hex>` rows directly via `docker exec psql`, cross-client mount A/B convergence, hardlink unlink visible across machines); **write parallelism** separately by the `pg_ssi` Rust suite (5 items: distinct-parents parallelism, same-name race with exactly one winner, concurrent rename, hardlink dual-name concurrent unlink with exactly one GC, mixed create+rename convergence) and the `pg_parallel` bash suite (three mounts, 45 concurrent creates with wall clock far below the serial equivalent, concurrent same-name mkdir succeeding exactly once with exactly one `node` row, no serialization errors leaking) end to end; on hosts without PG everything auto-SKIPs and never drags GREEN down.

[← previous**§10 Core concepts**](#10-·-what-it-is-core-concepts-and-the-four-view-kinds-·-readable-from-zero) · [next chapter →**§12 Cross-client consistency**](#12-·-cross-client-consistency-·-advanced)

## 12 · Cross-client consistency · advanced

> **Chapter goal** know that "fresh by default" is the norm and when `--no-cache` is actually needed; use cross-machine `flock`. **Prerequisites**: §11's multi-client sharing. **Skippable** with only one client in play you need no locks; the table alone covers semantics and reclamation.

| Mode | Command | Behavior |
| --- | --- | --- |
| **real-time invalidation push** (default, recommended) | a remote mount (the roster resolves a meta-server) | after one client's write succeeds, meta-server broadcasts invalidation over the event bus to that user's other subscribers (`inval_entry`+`inval_inode`), so the peer sees it **instantly** on the next access, no polling. |
| `--no-cache` strong-consistency fallback | add `--no-cache` | disables kernel attribute/dentry caching and reads through `FOPEN_DIRECT_IO`, writes visible immediately. Cost: zero client caching, more round trips. |

> **Invalidation must be pushed in pairs**: `inval_entry` (directory entry) and `inval_inode` (inode) have to go out together, otherwise the peer may hold stale attributes.

> **Growing big files converge via "an authoritative invalidation re-issued on last close"**: a writable base-view mount enables the kernel's `WRITEBACK_CACHE`, and the peer's cached `i_size` **refreshes only on an `inval_inode` push, not on attr TTL expiry**. Streaming writes push `mtime` rate-limited to roughly once per second per inode (suppressing the metadata amplification of pushing on every write), and the final `SETATTR(size)` is short-circuited because "the backend length already equals the target" — so the last few bytes of the tail land after the last intermediate length that was pushed. GroveFS therefore **unconditionally re-issues** a `touch_mtime` at `release` (the kernel's final close) for inodes **this mount actually wrote**, broadcasting `Event::Inode` to publish the committed final length, and the peer converges to the full size from it. Read-only opens never enter the dirty set and cost zero extra RPCs; dirty-set lookup/insert uses a **shared-read-lock guard** (upgrading to exclusive only on a hit), so streaming writes are not additionally serialized across mount threads for this. Measured: during a 48 MiB `dd conv=fsync`, a peer polling tightly every 50 ms converges stably to `50331648` with a matching md5.

> **Known boundary (asynchronous writeback flush)**: under `WRITEBACK_CACHE` the kernel **may** write back remaining dirty pages only after `close` returns; such "flush after close" never passes through the mount layer's `release`, so its final-length change waits for the peer's **next access** or the strong-consistency fallback. Synchronous write models (`dd conv=fsync`, ordinary applications that `read` right after writing) are unaffected. If you need instant strong consistency against arbitrary asynchronous writeback, use `--no-cache` (takes `FOPEN_DIRECT_IO`, no dirty-page cache, writes visible immediately).

> **Fresh by default**: without `--no-cache`, A's successful write → B sees it on the next access instantly, no polling (measured <500 ms in the `freshness` suite). `--no-cache` is a more conservative fallback against the interleaving race between writeback dirty pages and invalidation, not the only channel for freshness.

> **Distributed advisory locks**: `flock`/`fcntl F_SETLK` are arbitrated centrally through meta-server's `locks` table, **across processes and across machines**; after a primary/standby switch locks survive with the snapshot. Lock reclamation: process crash → FUSE release deletes immediately; whole-machine daemon crash → the lease (default 15 s) expires and is swept; holders renew via heartbeat and never time out spuriously. Advisory semantics match NFS/SMB (non-cooperating applications are not blocked). **Scaling boundary**: waiting for a lock occupies a FUSE worker thread, so when several processes wait on the same mount point other requests queue — raise `--threads` where lock waiting is common.

[← previous**§11 Shared views & permissions**](#11-·-shared-views-and-the-permission-model-·-advanced) · [next chapter →**§13 Data handling & GC**](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced)

## 13 · Data handling: layout / striping / GC / backup & migration · advanced

> **Chapter goal** understand how bytes land (`blocks/` 256 buckets), stripe encoding, the difference between deletion and real reclamation (the ledger), and the backup/migration boundaries. **Prerequisites**: §17 architecture and mechanics. **Skippable** readers who only care about view shape can jump to §14; the backup checklist is §13.4 directly.

This chapter covers only the byte half: where objects land, striping across several servers, the difference between deleting and truly reclaiming, and backup/migration limits. View shape lives in [§17](#17-·-architecture-and-principles-·-expert) and [§14](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced).

### 13.1 Physical layout

- **Single object**: `blocks/<2hex>/<key>`, one file = one object file; objects fan out by key hash into 256 bucket subdirectories, one level deep — entries per directory never grow with total volume, so backup/walk tools don't degrade at tens of millions of objects; the bucket name is a pure function of the key, all 256 are pre-created at startup and the hot path never mkdirs.
- **Key naming**: a UUID is generated at write time as the object key and stored in the view's `data_ref` field.
- **Stripe encoding**: `data_ref` = `s<N>:<stripe>[:<fp>]:<uuid>` (`<fp>` is a fingerprint of the member-id set, present only in identity mode; position mode keeps three fields), block i's key = `{uuid}#{i}`, landing on `servers[i % N]` — with `--member-id` enabled the slot is determined by the **identity** after sorting member ids (list order irrelevant), otherwise it is **the list index, not the address**. The key encodes `N`, the stripe size and (in identity mode) the member-set fingerprint, so when a member changes IP, port or machine, **replacing that one entry in place** in the `-o data=` list is enough: metadata needs no change and already-written objects need no rebalance (reads are fully self-describing; the round-robin placement `i % N` only decides where newly written objects land). In identity mode, listing the same machines in any order reads and writes correctly, while swapping the membership itself is detected by the fingerprint and the mount refused. Without `--member-id`, the three kinds of mismatch have different consequences: **a count mismatch is refused explicitly** (`laid out across N servers but this mount has M; refusing to remap`); **an order mismatch is caught by stat** — every non-empty striped object's `{uuid}#0` must be on member 0, and if it is on another member it is reported as "right server, wrong order" and yields no numbers (otherwise the whole tree would read back as a pile of 0-byte empty files). The `read` path itself still locates by chunk only, without this back-check. **No `s` prefix = single object** (a storage shape without striping, landing on member 0 for a list of any length).
- **Metadata layout v3: one tree one directory + family ownership**: every physical base-view tree owns a directory `meta/<view>/<view>.db`, the control plane is centralized in `meta/_control/` (ledger/keys/accounts libraries), and `.xfer/` is the server-side staging area for export/import — **the directory name is the type**, and directories starting with a dot or with `_` are never enumerated as views. On top of this v2 shape, the layout reported by this version is **v3**: **newly created** family members of a base view (a fork's tree, a derived/alias `.layout`) land **inside the base view's own directory** by default (`nested`: the fork at `meta/<base>/<fork>/<fork>.db`, the definition at `meta/<base>/<name>.layout`), so the directory structure itself shows "who it belongs to"; `grouped` collects them into `meta/<base>/forks/` and `meta/<base>/views/` subdirectories for separation; `flat` returns to v2's top-level tiling (`meta/views/*.layout`). The policy is recorded in `meta/.family` (`flat`|`nested`|`grouped`, default `nested`) and **only decides where new things land — reads always scan** (old layouts keep being read, mixed placements coexist). Set it at service start with `meta-server --family-layout …`, or change it any time with `grovefs layout --meta-dir D set-family …` (no restart). The legacy **v1 flat** shape (`team.db`/`refs.db` tiled directly under `meta/`) **has no command that reads it**: inspect the form with `grovefs layout --meta-dir D show` (reports v1 or v3 plus the `family mode`), migrate with `grovefs layout --meta-dir D migrate` (offline, run `--dry-run` first to see the plan, see [§16.4](#164-upgrades-and-rolling-changes)). Why the **kind must be written into the name** rather than only into the path (one name has five landing spots, reads always scan), and the contract of the **single shared refusal message across the three write entry points** CLI / MCP / console `def.put` plus the rejected alternatives, are in `docs/adr/0007-def-name-prefix.md`.

#### 13.1.1 What the metadata database actually stores: three tables + one shared ledger

Each physical view is an independent SQLite library `meta/<V>/<V>.db` (on PG a schema `grovefs_v_<hex>`, same table and column names, integers widened to BIGINT/BIGSERIAL). Three business tables: `node` (the directory tree), `ctrl` (the HA epoch), `locks` (lock leases); cross-view reference counts live in the sibling `meta/_control/refs.db`. **One-line mnemonic: names in node, bytes in blocks/, ownership counts in refs.db, identity is ino.** Every field below states "what it is · who writes it · when it changes"; the `view export` JSONL is exactly: a header line first, then one line per node.

**① `node`: one row = one name inside a parent directory, not "one file".** A hardlink = two rows with different `name`, the same `ino`, the same `data_ref`; a directory = `is_dir=1` with an empty `data_ref`; a symlink = non-empty `link_target` with an empty `data_ref`.

| Field | Type / constraint | Meaning | Who writes it · when it changes |
| --- | --- | --- | --- |
| `id` | INTEGER PRIMARY KEY (PG `BIGSERIAL`) | the row number: this row's identity inside the library, **the root is fixed at `1`**; other rows point at it through `parent_id` | assigned on INSERT; rename and attribute changes never touch it |
| `ino` | INTEGER, nullable (old libraries backfill `ino=id` on open) | **GroveFS's own inode number, i.e. the `st_ino` the kernel sees**; **hardlinks share one ino**. A new name starts with ino equal to its own `id`; `view fork` and `view export+import` copy numbers verbatim, so hardlinks in the base tree are still hardlinks in the fork; `view graft` reallocates numbers, but **several names sharing one ino in the source still share one new ino after grafting** (the hardlink relation survives). `getattr`/`setattr` look rows up by it, and **rename does not change it**; **`st_ino` travels with the library and survives a machine move, but `st_dev` is freshly allocated by FUSE on every mount** — backup/sync tools that dedupe on the `(dev, ino)` pair must rebuild their mapping after a remount or a library move, while lookups by ino alone (`find -inum`, `stat -c %i`) are unaffected | create does `UPDATE node SET ino=id` in the same transaction; `ln` reuses the source ino. Never changes afterwards |
| `parent_id` | INTEGER, nullable | the `id` of the parent directory; **the root is NULL** | changed by `rename`/`mv` when the directory changes (also refreshing `ctime`) |
| `name` | TEXT NOT NULL | this entry's name inside its parent directory, **a single segment with no `/`**; **the root's name is a single `/`** | create / rename; forms the unique key together with `parent_id` |
| `is_dir` | INTEGER NOT NULL | `0` = not a directory, `1` = directory. FUSE's `FileType` is reconstructed from it and `link_target` — **there is no separate "type" column** | decided at creation, read-only afterwards |
| `data_ref` | TEXT, nullable | **the content object's key**: the object file lands at `blocks/<2hex>/<key>` (bucket name = the two lowercase hex digits of `FNV-1a(key) % 256`, unrelated to any key prefix); a striped large file is written as `s<N>:<stripe_bytes>:<uuid>` with block i = `{uuid}#{i}`. **Empty for directories and symlinks**; an ordinary file gets its key assigned at creation/import (a 0-byte file still has a key, pointing at an empty object) | generated at write/import time. Multiple rows (hardlinks) and multiple views (fork/graft) may share one key, and whether bytes may be deleted is decided by `refs.db` (§13.3) |
| `link_target` | TEXT, nullable | **symlinks only**: the original string the link points at, which may be relative, absolute, or dangling; a symlink's `mode` is always `0777` with an empty `data_ref`, and `st_size` is the length of the target string | written by FUSE `symlink()`; target renames are not tracked (POSIX semantics) |
| `mode` | INTEGER NOT NULL | **permission bits only, no file-type bits**: `0755`=493, `0664`=436. The type comes from `is_dir`/`link_target` | `chmod` (also refreshing `ctime`) |
| `uid` / `gid` | INTEGER NOT NULL | numeric owner / group; **usernames are not stored**, so cross-machine moves must keep the uid/gid mapping consistent | `chown` (also refreshing `ctime`) |
| `mtime` / `atime` / `ctime` | INTEGER NOT NULL | **Unix seconds** (not nanoseconds, not milliseconds): content modification / access / metadata change. All three update by `ino`, so **writing one hardlink changes the timestamps of all its names together**. **`atime` is not refreshed automatically by reads** (reads write nothing to the library, avoiding a disk write per read); only `touch -a`/`utimensat` set it explicitly | writes refresh `mtime+ctime`; `touch -a` refreshes `atime+ctime`; rename/chmod/chown refresh `ctime` only |
| `UNIQUE(parent_id, name)` | unique constraint | no duplicate names within one directory; concurrent `create` of the same name has exactly one winner, the other gets `EEXIST` | enforced by the database, not by an application-level check-then-write |

How each field is used is also visible from the indexes — **the index list is the read-path list**:

| Index | Key | Why it exists |
| --- | --- | --- |
| `idx_node_ino` | `(ino)` | **the hottest read path**: `getattr`/`setattr`/`open` all find rows by `ino`; without it every one of them is a full scan |
| `idx_node_parent` | `(parent_id)` | `readdir` listing children |
| `idx_node_parent_kind` | `(parent_id, is_dir)` | a directory's `nlink = 2 + number of subdirectories`, essentially a `COUNT` filtered on `is_dir`; putting `is_dir` in the key makes it index-only (100k children: 9.6 ms → 0.02 ms), and `ls -l` runs it every screen |
| `idx_node_dataref` | `(data_ref)` | the reverse lookup "which names still hold this object": deciding whether an unlink removes the last name in the view, hardlink counts, `refs` bookkeeping |

**② `ctrl`: a `(k, v)` key-value table with exactly one key today.**

| k | v | Meaning |
| --- | --- | --- |
| `epoch` | integer, the HA epoch | incremented once per takeover between primary and standby; data-server uses it for fencing, refusing write-intent frames from an old primary. A missing row or a value of `0` = this view never enabled HA. **`view fork` and `view export/import` deliberately do not copy `ctrl`** (a new view is a new epoch); cold-copying the whole directory carries the epoch along, which is why the old primary must be stopped after a migration (§13.4) |

> **Don't read it as an inode counter**: new inodes are not allocated from a cursor, they are simply the row's own `id` (hardlinks reuse the source ino). `ctrl` holds no inode cursor, and deleting this row would not affect creation.

**③ `locks`: one row = one lock lease over one byte range** (both POSIX `fcntl` locks and BSD `flock` land here).

| Field | Meaning |
| --- | --- |
| `id` | auto-increment row number (PG `BIGSERIAL`) |
| `ino` | which inode is locked (= `node.ino`). **Locking is per inode, not per name**: lock one hardlink and the other name sees the same lock |
| `owner` | the lock owner handed out by the kernel (the identity of the open descriptor). **Overlapping ranges with the same owner count as a "conversion"; only overlap between different owners is a conflict**; `release` removes entries precisely by it |
| `sid` | mount session id: **generated by each daemon itself** (clock+pid+counter mixed, non-zero), stamped on every lock it grants; the background heartbeat renews in batches by it; `0` = a legacy row that does not participate in renewal and disappears when it expires |
| `l_start` / `l_end` | the two ends of the byte range (**closed interval**): the kernel's `l_start`/`l_len` are already `start`/`end` by this point (a "to end of file" `l_len=0` becomes `u64::MAX`, clamped to `i64::MAX` on insert) |
| `pid` | the holding process's pid, **used only for diagnostics and for answering `F_GETLK` to the client** — liveness is not judged by it |
| `ltype` | `0` = read lock `F_RDLCK`, `1` = write lock `F_WRLCK`, `2` = unlock `F_UNLCK` (matching the wire codes, stable across versions) |
| `expires_at` | **lease expiry (Unix seconds)**, default 15 s (tunable via `GROVEFS_LOCK_LEASE_SECS`). Every lock/unlock transaction first sweeps expired rows, and the daemon renews per `sid` every `lease/3` (default 5 s). **Normal exit and `SIGKILL` are both handled by the kernel's `release` removing the row; only a daemon crash itself falls back to lease expiry reclamation** — so a lock sticks for at most one lease and can never wedge permanently |

**④ `meta/_control/refs.db`: the cross-view object-holding ledger**, with a single table `holders(data_ref TEXT PRIMARY KEY, holders INTEGER NOT NULL)`.

| Field | Meaning |
| --- | --- |
| `data_ref` | the object key, the same value as `node.data_ref` |
| `holders` | **how many views still carry this name** (not "how many names"): +1 when the key's first name appears in a view, −1 when its last name is removed, and **bytes are deleted only at zero**. The ledger lives outside the view library, so deleting a node and updating the ledger must commit in the same `IMMEDIATE` transaction (§13.3) |

> **The ledger over-counts rather than under-counts**: `rm`-ing `meta/x/x.db` or switching `--home` makes the names inside the view disappear while the ledger still records them — the only consequence is objects living longer (never wrongly deleted). `grovefs refs --meta-dir D rebuild` recomputes from the existing view trees and puts it right.

**The three tables' `.schema` output verbatim (real, comparable against your own library)**

```text
$ sqlite3 /tmp/gvschema2/meta/team/team.db ".schema node"
CREATE TABLE node (
                 id           INTEGER PRIMARY KEY,
                 parent_id    INTEGER,
                 name         TEXT NOT NULL,
                 is_dir       INTEGER NOT NULL,
                 data_ref     TEXT,
                 link_target  TEXT,
                 mode         INTEGER NOT NULL,
                 uid          INTEGER NOT NULL,
                 gid          INTEGER NOT NULL,
                 mtime        INTEGER NOT NULL,
                 atime        INTEGER NOT NULL,
                 ctime        INTEGER NOT NULL, ino INTEGER,
                 UNIQUE(parent_id, name)
             );
CREATE INDEX idx_node_parent ON node(parent_id);
CREATE INDEX idx_node_parent_kind ON node(parent_id, is_dir);
CREATE INDEX idx_node_dataref ON node(data_ref);
CREATE INDEX idx_node_ino ON node(ino);

$ sqlite3 /tmp/gvschema2/meta/team/team.db ".schema ctrl"
CREATE TABLE ctrl (k TEXT PRIMARY KEY, v INTEGER NOT NULL);

$ sqlite3 /tmp/gvschema2/meta/team/team.db ".schema locks"
CREATE TABLE locks (
                 id          INTEGER PRIMARY KEY AUTOINCREMENT,
                 ino         INTEGER NOT NULL,
                 owner       INTEGER NOT NULL,
                 sid         INTEGER NOT NULL DEFAULT 0,
                 l_start     INTEGER NOT NULL,
                 l_end       INTEGER NOT NULL,
                 pid         INTEGER NOT NULL,
                 ltype       INTEGER NOT NULL,
                 expires_at  INTEGER NOT NULL
             );
CREATE INDEX idx_locks_ino    ON locks(ino, l_start, l_end);
CREATE INDEX idx_locks_owner  ON locks(owner);
CREATE INDEX idx_locks_sid    ON locks(sid);
CREATE INDEX idx_locks_expire ON locks(expires_at);
```

`ino` is an explicit column of the `node` table (the CREATE TABLE DDL includes it; there is no migration adding it). **When writing SQL, never depend on column position — always name the columns**.

**The other two local libraries (optional control plane, not part of a view tree)**: in `meta/_control/api_keys.db`, the table `api_keys` (`id`= a random id rather than the plaintext key, `label`, `owner`= the owning account, `secret_hash`= the digest, `created_at`, `last_used_at`, `revoked_at`, `scope`=`any|mcp|mount|admin`, `view`= the bound real view name, `ro`= the read-only bit, `note`= a remark, `expires_at`= validity (NULL means never expires), `created_by`= the account that minted it, `secret_hint`= a `first4…last4` fingerprint) and `mcp_calls` (`ts`, `key_id`, `key_label`, `method`, `tool`, `ok`, `detail`); on the PG backend these two tables live in `grovefs_control` (column names differ in only two places: the bound view is called `view_name`, and `ro` is a `BOOLEAN`, plus a `seq` identity column used to order audits), and view definitions are stored separately in `view_defs(name, definition, updated_at)` (`name`= the definition slot name, i.e. the `.layout` file name, `definition`= the whole `.layout` body, `updated_at`= when the definition changed); the change ticket used by hot reload comes from the PG row version (`SELECT xmin::text`, which changes on every UPDATE yet stays put when an identical row is merely re-read), so an edit takes effect on the very next probe round (§11.1).

**⑤ Query a screen yourself (real output)**. The metadata database is ordinary SQLite, and **read-only queries are safe at any time** (WAL permits concurrent readers); **do not hand-write statements** — the write path carries unique keys, ledger transactions and timestamp rules, so bypassing them is manufacturing inconsistency. First intake two files under a test root:

```text
$ mkdir -p /tmp/gvschema2/src/docs && printf 'hello\n' > /tmp/gvschema2/src/b.txt \
    && printf 'alpha\n' > /tmp/gvschema2/src/docs/a.md
$ grovefs import --meta-dir /tmp/gvschema2 --view team --source /tmp/gvschema2/src
created BASE view 'team' (target was absent); imported 2 object(s)
imported into view 'team' under /src: 1 dir(s), 2 object(s) (2 hardlinked zero-copy, 0 copied), 0 skipped, 0 failed
```

```text
$ sqlite3 -header -column /tmp/gvschema2/meta/team/team.db \
    "SELECT id,ino,parent_id,name,is_dir,mode,substr(data_ref,1,8) AS ref FROM node ORDER BY id;"
id          ino         parent_id   name        is_dir      mode        ref
----------  ----------  ----------  ----------  ----------  ----------  ----------
1           1                       /           1           493
2           2           1           src         1           493
3           3           2           b.txt       0           436         b97be2d6
4           4           2           docs        1           493
5           5           4           a.md        0           436         79439423
```

How to read it: the root is `id=ino=1` with an empty `parent_id`, its name is `/`, mode `0755` (493); `docs` is a directory so its `ref` is empty, and `a.md`'s `parent_id=4` points at `docs`; both files' `mode` is `0664` (436) under this machine's `umask 002`, and `ref` shows the first 8 characters of the object key. `id` is the row's identity and `ino` is the inode the kernel sees: they are equal here precisely because a new name's ino is taken from its own row number. **Column by column this is reproducible**: `id/ino/parent_id/name/is_dir/mode` and the three counts reproduce exactly; `ref` and the keys in the ledger are random UUIDs generated at write time, so your run yields a different hex string (same length, same position).

```text
$ sqlite3 /tmp/gvschema2/meta/team/team.db \
    "SELECT 'node',COUNT(*) FROM node UNION ALL SELECT 'ctrl',COUNT(*) FROM ctrl
     UNION ALL SELECT 'locks',COUNT(*) FROM locks;"
node|5
ctrl|0
locks|0

$ sqlite3 -header -column /tmp/gvschema2/meta/_control/refs.db \
    "SELECT substr(data_ref,1,8) AS ref, holders FROM holders ORDER BY ref;"
ref         holders
----------  ----------
79439423    1
b97be2d6    1
```

An empty `ctrl` = HA not enabled; an empty `locks` = no process currently holds a lock (locks are leases created on demand, not a resident table). In the ledger each of the two keys is held by **1 view**, which is `team` itself — at this point nobody can delete bytes by removing those two files unless `team` drops the names first.

### 13.2 Striping across several data-servers (aggregate capacity/bandwidth)

```text
# 条带成员集 10.0.0.5:50100,10.0.0.6:50100 与元数据 10.0.0.5:50110 由 manager define --data/--meta 声明
$Y mount --view alice \
     --manager 10.0.0.9:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- A file is chunked only when it is ≥ the chunk size; the chunk size comes from `--stripe-bytes` (env `GROVEFS_STRIPE_BYTES`), default **16 MiB** — it is recorded per object in `data_ref`, so changing the setting affects only objects created afterwards, old objects stay readable at their own recorded size, and one cluster may mix different values. Small files naturally land only in chunk0 (a single node).
- Stripe read/write internally reuses the chunked parallel IO primitive.
- A roster resolving to a **single-address** data list means striping is off: the whole object goes to that one server and the key carries no `s` prefix (passing `--stripe-bytes` then honestly reports it as ineffective).
- **Member identity `--member-id` (removes the ordering hazard)**: once each data-server starts with a unique `--member-id N` (or `GROVEFS_MEMBER_ID`), stripe placement follows **sorted member identity** rather than the list order declared by `manager define --data` — listing the same machines in any order reads and writes correctly, and replacing a machine or IP in place suffices; each member must keep a unique id and the set must stay the same, and a change of set (even with the same count) is detected by the fingerprint and refuses the mount instead of silently reading the wrong chunk. Mixing identity and position modes within one key space is refused at mount. Without ids the historical position mode (by list index) is kept, and reordering the declared list silently misroutes existing objects (§13.1).

> **Honest:** the value of striping is spreading large files over several nodes' **aggregate capacity**. On a single saturated link (loopback/one NIC) measurements show **no throughput gain**, and real independent links are required to observe a benefit — no measured numbers, no claim of gain.

### 13.3 Deletion / GC

After `unlink` the view drops its reference, and the backend best-effort deletes all chunks by key; a striped `remove` expands to delete every chunk and is **idempotent** (leftover chunks can be cleaned by GC).

**The cross-view reference ledger `refs` for shared objects**: one `data_ref` names exactly one underlying object, yet several physical views may hold names for it at once (`view fork` and `view export/import --as-fork` copy the same batch of `data_ref`s, derived views/aliases share the base view's bytes; whereas `grovefs import` of the same source file into two views gives each an **independent key** — both `blocks/` entries are hardlinks to the source file, so the bytes are still one inode with zero extra usage, but the ledger counts the keys separately). A view's internal reference count cannot see other views, and acting on it alone would delete objects other views still reference. Hence the ledger lives at `<base>/meta/_control/refs.db` (on PG the shared table `grovefs_refs.holders`): every view ATTACHes that ledger, and holder counting plus node insert/delete go into **the same IMMEDIATE transaction** (`BEGIN IMMEDIATE` takes the write locks of `refs.db` and the view db at transaction start, so no intermediate state is visible to another writer; `refs.db` itself runs `journal_mode=WAL` just like the view db, see the two entries below on performance and the crash window). The exact rule for physical deletion is "**the last name for this key inside that view is removed, and the global ledger has no other view holding it**" — only then is `backend.remove` called. Out-of-band removal of a view db (`rm meta/x/x.db`, a new `--home`) can only make the ledger **over-count**, keeping objects rather than wrongly deleting them; `grovefs refs --meta-dir D rebuild` recomputes holders from the existing view trees (on SQLite this rewrites `meta/_control/refs.db`); on PG it is **the same single command** (`refs --meta-store postgres://… rebuild`): enumerate `grovefs_v_*` schemas instance by instance (with a multi-instance registry each instance's ledger is recomputed separately — a same-database fork is recorded in that database, while a cross-database fork's holding is recorded back on the base view's instance (the placement row's `ledger_instance`), so during recomputation a cross-database fork's row counts only in the ledger's instance and the row written on its behalf in the tree's database is cleared; the global figure is still a per-instance sum), take `SELECT DISTINCT data_ref` tree by tree, rewrite `grovefs_refs.holders` per "how many trees still name it", and delete rows no tree claims; both flavors' semantics in §22.1). A single tree failing to read aborts the whole rebuild, so the direction is always "keep extra bytes", never under-count. **Only deleting a base view (a physical tree explicitly created by `grovefs view create`) actually reclaims underlying bytes**; derived views and aliases are read-only mounts whose deletion never triggers physical GC. A key with no ledger row is private to that view (an empty ledger needs no initialization step). For leftover pages created by ledger over-counts (no tree names them and the ledger no longer records them), audit and reclaim offline with `grovefs gc` (§16.8).

> **Why `LEDGER_SERIAL` is not a throughput wall (measured)**: ledger writes are inherently serialized — `BEGIN IMMEDIATE` takes the write locks of all ATTACHed databases (including the shared `refs.db`) in one go, so whether there are many views, many engines or many processes, the real queue forms inside SQLite; the in-process `LEDGER_SERIAL` only fixes the lock order (deadlock prevention + fair queuing) and is **not an additional bottleneck**. Measured (release, concurrent views on one machine, re-runnable with `cargo test --release --test meta_ledger -- --ignored --nocapture`): 1/2/4/8 concurrent views give create **1416 / 1397 / 1274 / 1264 ops/s**, rename **9.5–12.1k**, unlink **1.2–1.5k** — **hardly decreasing with view count** (8 views only 11% below one); temporarily **removing** `LEDGER_SERIAL` makes it worse (8-view create **1264 → 1018 ops/s**, rename **11.3k → 6.3k**, because SQLite's busy-backoff polling replaces fair queuing); temporarily turning the three ledger functions into no-ops lifts unlink to **~10k/s** — showing the cost sits in "the shared ledger file's own commits", not in the process lock. Therefore: **neither split the lock nor shard it** (with sharding, a transaction touching several ledgers returns to a full lock anyway, and dynamic ATTACH would widen the crash window and complicate rebuilds); instead the ledger was moved to the same tier as the view db: `refs.db` runs WAL too, and 8-view create/unlink rose from **1264 / 1213** to **~2.5k / ~1.7k ops/s** (three runs: 2513–2585 / 1686–1717), with counting semantics unchanged (still one row per view, still committed in the same transaction as the node row).

> **The crash window (an honest boundary)**: both the view db and `refs.db` are in WAL mode, and SQLite states explicitly — while the main database is in WAL, a transaction across ATTACHed databases guarantees **per-database atomicity only**, **not atomicity of the set** (WAL cannot participate in the master journal; `strace` shows the two-database commit of one transaction has no master journal file, only each database's own log/frames). So if the process is killed exactly between the two commits (or power loss drops the WAL tail), the state "node row committed, holder row not" is theoretically reachable: the ledger under-counts by 1, and when that view later removes its last name it may deem a blob still referenced by other views releasable. The opposite direction (over-count only) is safe: objects persist and `grovefs gc` can reclaim them. No lock closes this window; only a layout change would (ledger in the same database as the tree: the PG backend is exactly the shared `grovefs_refs` table inside one schema, atomic per database by construction); the repair entry point is `grovefs refs rebuild` (recomputes holders from existing trees; it fixes counts but cannot restore bytes already deleted). Everyday `SIGKILL`/restart paths do not hit it (a commit is one `sqlite3_step`, there is no interruptible application-level point), so this release treats it as a documented limitation without an architectural change.

### 13.4 Backup and migration

- **Data objects**: `blocks/` is an ordinary directory of files, backupable directly with `rsync -a -H` or a filesystem snapshot.
- **View libraries**: SQLite — `meta-server` and the node-side verbs share the same landing point `<meta-dir>/meta/<view>/<view>.db` (`--meta-dir` falls back to `--home`). **Do not raw-copy the DB file while writes are active**; if you cannot stop the service, take a consistent snapshot with `sqlite3 <db> ".backup"` / `VACUUM INTO`; in HA mode meta-server replicates using the backup API (see §18). On the PG backend `backup_to_bytes` deliberately returns an error, leaving it to PG's own streaming replication/PITR.
- **Metadata is not bound to hardware**: `node` rows store only `data_ref` (the object key), and the object path `blocks/<two hex of FNV1a(key)%256>/<key>` is a pure function of the key; there are no absolute paths, device numbers, hostnames or host inodes. Moving machines or operating systems only requires carrying `blocks/` + `meta/` together (details in §14.8.2). Measured scale for per-view migration: a 5052-node view exports in 0.19s/1.16 MB and imports in 0.56s (including ledger rebuild), independent of data volume.
- **Topology boundaries** (data distribution, not hardware binding): with several disks the count and order of `--data-dir` must stay consistent (an equal-size clone replacing a disk in place does not affect placement; only adding/removing or reordering remaps; or merge into a single root); a stripe `s<N>:` needs its N members kept — with `--member-id` configured order is irrelevant but the set is immutable, without it order is also part of the layout; cold-copying a whole directory carries the HA `epoch` along, so the old primary must be stopped first; on PG use `pg_dump`/logical replication.

### 13.5 Fast disk-usage accounting ( · grovefs du · )

**The problem**: system `du -sh` issues one `getattr` per entry on a FUSE directory, serially with no batching — 15k files take 20–30s. `grovefs du` bypasses FUSE, taking the tree structure in one SQL statement and the sizes in one `OP_BATCH_LEN` batch, measured at **50–100 ms** for 15k files (500–1000× faster).

#### Three entry points for fetching metadata

| Entry | Syntax | Fits |
| --- | --- | --- |
| **metadata service RPC** (recommended) | `--meta-server HOST:20053` + `--data-servers HOST:20100` | the client machine cannot reach PG directly (firewall / security); du uses the same api-key as server-side admission for both (`--api-key`). **Whichever backend runs behind the server, this line is written identically** |
| **direct PG** | `--meta-store postgres://…` + `--data-servers HOST:20100` | the ops machine shares a network with PG, runs without an API key too |
| **direct local SQLite read** | `--meta-dir D` (the fallback spelling for the same storage root is `--home D`) | the ops machine sits at the metadata host itself: `meta/<view>/<view>.db` and `blocks/` are both local, numbers come out without starting a service |

> **How the byte source is decided**: first `--data-servers` (including `GROVEFS_DATA_SERVERS`), then `--data-dir`, finally the **store root where the tree lives** — in a local SQLite deployment `meta/` and `blocks/` share one root, so a single `--meta-dir`/`--home` argument suffices. When the tree comes via `--meta-server`/`--meta-store` there are no matching bytes locally, and with neither address given the measurement is refused outright: `no data source to measure: pass --data-servers <host:port> … or --data-dir <dir holding blocks/>`. When some objects are absent from the selected root (multi-disk placement, a disk moved later) numbers still come out, but stderr reports `warning: N of M object(s) are not in the data source and count as 0 bytes` — how much was missed must be visible. That warning is emitted only for objects the server explicitly answered `ENOENT` about: timeouts, refused connections, read failures and `EIO` all mean "nobody answered", not "the bytes are absent", and are reported as errors with no numbers. A mismatch between the address list's count and the objects' `s<N>` layout (including one tree mixing pre- and post-expansion layouts) is refused directionally before any probing: too few prompts "hand over the whole list at once", too many prompts "give only the N addresses used at write time, in that order", and a layout mismatch is never reported as object loss. But a **genuinely lost middle chunk** of a striped object differs from a whole-object loss: du's diagnostic scan uses strict lengths and binary-searches to the first missing chunk then probes one further — if a present chunk follows it, the object is **damaged** rather than truncated, reported separately as `warning: N of M object(s) are damaged striped objects and are excluded from the total (their true size is unknown)`, and unverifiable bytes are excluded from the total; a missing first chunk with later chunks present is likewise judged damage, instead of emitting a misleadingly tiny total; a lost tail chunk still reports silently short at EOF (that ends at the end, it is not a hole). On the mount side `len` keeps its ordinary path: reading a lost object still makes `stat size` come out short or 0 without `EIO` (a known gap, a different path from du, see the "does it speak up" table below). `du` is a read-only command and will never create `blocks/` in order to measure it.

#### Whether each command speaks up when objects are missing / the data source is wrong (an ops lookup matrix)

"Bytes are gone" is not a single event, and different commands react differently. The table below marks "speaks / stays silent" case by case so operators know which command to probe with. A silent mount-side read of a lost object is a **known gap of the current version (unimplemented, labeled honestly)**.

| Case | Command / path | Does it speak up | What exactly appears (verbatim output keywords) |
| --- | --- | --- | --- |
| the whole object is absent from the selected root (multi-disk placement, a disk moved later) | `du --data-dir R` / `du --data-servers A` | **yes** | stderr: `warning: N of M object(s) are not in the data source and count as 0 bytes (…)`; the total runs low but visibly |
| no data source given at all (tree fetched via `--meta-server`/`--meta-store`, no local bytes) | `du` | **yes (refuses to measure)** | `no data source to measure: pass --data-servers <host:port> … or --data-dir <dir holding blocks/>`, no numbers |
| the address list's count disagrees with the objects' `s<N>` layout (too few / reversed / two generations mixed) | `du --data-servers` | **yes (refuses to measure)** | refused directionally before probing (e.g. `this tree was written across N data-servers but --data-servers names M …`); a layout mismatch is never reported as object loss |
| a **middle chunk** of a striped object genuinely lost | `du` | **yes (judged damage)** | stderr: `warning: N of M object(s) are damaged striped objects and are excluded from the total (their true size is unknown); first: … has a gap at chunk #K …`; damaged bytes excluded from the total, no more silent short reports |
| the **first chunk** of a striped object genuinely lost (later chunks present) | `du` | **yes (judged damage)** | same path into the `damaged` warning (`missing its leading chunk #0 but a later chunk is present`), instead of a misplaced tiny total like `55B` |
| a **middle chunk** of a striped object genuinely lost, read through a mount | `read` / `stat` inside a mount | **no (current gap)** | `stat size` truncated to the offset of the first missing chunk (a 40 MiB object reports 16 MiB), a full-file read returns rc=0 with content that is purely the pre-gap prefix (matching the surviving first chunk's bytes), chunks after the gap are invisible and no `EIO` is raised; only `du` judges it damage |
| reading a file whose object is gone (fd cache cleared / after remount) | `read` / `stat` inside a mount | **no (current gap)** | `stat size=0`, a full-file read gives rc=0 with empty content, no `EIO`; discovery needs `du`'s warning or offline `gc` |
| the object was `mv`/`rm`'d externally but the mount process is already established | an old fd inside the mount | **no (and unobservable)** | data-server caches the raw fd per key long-term, so the old inode stays readable and writable; the statistic showing "no change" is an artifact, measurable only after clearing the cache or restarting |
| `view rm --base` while the data root cannot be opened | `view rm --base` | **yes (after refusing)** | when the metadata tree is deleted but bytes unreclaimed: `error: cannot open data root <path> …` plus a hint to reclaim with offline `gc` (stating "tree deleted" and "bytes unreclaimed" separately) |
| all chunks of a striped object are remote, no local `blocks/` | `gc --meta-dir D` (audit) | **yes (no false "empty")** | ``objects: 0 local block(s) — N striped layout(s) … which gc does not audit (use \`grovefs du\` for their bytes)``; it never invites re-running `--apply` over 0 bytes |

> **Selection in one line:** to "notice bytes are gone" use `du` (whole objects missing from the data source, list mismatches and stripe chunk damage all speak up; but mount reads of lost objects stay silent — an unimplemented item); to "reclaim pages nobody references" use offline `gc`; to "put the ledger right" use `refs rebuild`. The mount read path itself is not an integrity checker.

#### Command examples (with real output)

```bash
# 1. 直读本机 SQLite 存储根：直接报目录树各级字节数
grovefs du --view alice --meta-dir /data/myfs
#  1.1M   /                          ← 根，含全部子孙
#  1.1M   /src
#  64.0K  /src/datasets
#  4.0K   /src/sub
# 字节在别的盘上时点名：--data-dir /disk2（多根部署逐根统计）

# 2. 远程 meta-server（token 门控 + data-server api-key）
grovefs du --view main \
    --meta-server 10.3.10.170:20053 --meta-token mysecret \
    --data-servers 10.3.10.170:20100 --api-key xxxx:yyyy --total
#  1.2G  /                            ← 一行总结

# 3. PG 后端直连（运维机与 PG 同网段，不需要 meta-server RPC）
grovefs du --view main \
    --meta-store postgres://grovefs:pw@10.3.10.170:5432/grovefs \
    --data-servers 10.3.10.170:20100 --depth 1
#  1.2G  /
#  820M  /mesa_cplus
#  400M  /test

# 4. 字节模式（可直接管道给 sort）
grovefs du --view main --meta-server … --data-servers … --bytes | sort -rn | head

# 5. 只看某个子树
grovefs du --view main --meta-server … --data-servers … --path /mesa_cplus/src --depth 2

# 6. 配了配置文件后的一行写法（所有地址从 ~/.config/grovefs/grovefs.conf 自动填充）
grovefs du --view main --total                # 地址、key、token 全从配置文件来
grovefs du --view main --depth 1
```

> **What the config file means for du**: `GROVEFS_META_SERVER` → `--meta-server`, `GROVEFS_DATA_SERVERS` → `--data-servers`, `GROVEFS_TOKEN` → `--meta-token`/`--data-token`, `GROVEFS_API_KEY` → `--data-api-key`/`--meta-api-key`. With the config file written, the everyday command becomes `grovefs du --view X --total`.

#### Parameter table

| Flag | Default | Purpose |
| --- | --- | --- |
| `--view V` | —— (required) | the view to measure (a base-view name or an alias both work) |
| `--meta-server HOST:PORT` | `GROVEFS_META_SERVER` | metadata service address; uses the `M_TREE_DUMP` RPC, no direct PG connection needed |
| `--meta-store URI` | `GROVEFS_META_STORE` | direct PG URI (`postgres://user:pw@host/db`) |
| `--meta-dir DIR` | the `--home` store root (`du` does not read `GROVEFS_META_DIR`, see §9.4) | the local SQLite metadata root (`meta/<view>/<view>.db` under it) |
| `--data-servers HOST:PORT` | `GROVEFS_DATA_SERVERS` | data-server addresses; sizes come from one batched RPC `OP_BATCH_LEN` |
| `--data-dir DIR` | the `--meta-dir`/`--home` store root | the direct-read shape: the directory holding `blocks/`, `stat()` per object; byte-source priority is `--data-servers` > `--data-dir` > store root |
| `--meta-token STR` | `GROVEFS_TOKEN` | the meta-server shared token (required when `--token` is on) |
| `--meta-api-key K` | `GROVEFS_API_KEY` | the meta-server API key (`id:secret`, required when `--require-api-key` is on) |
| `--api-key K` | `GROVEFS_API_KEY` | the data-server API key (`id:secret`) |
| `--token STR` | `GROVEFS_TOKEN` | the data-server shared token |
| `--path P` | `/` | measure only this subtree inside the view (`P` starts with `/`) |
| `--depth N` | infinite | expand N levels; `0` = just the current root; `1` = plus first-level children |
| `--total` | off | one line with the grand total (equivalent to `--depth 0`) |
| `-b` / `--bytes` | off | print raw byte counts (not for human reading, good for machine sorting) |

> **Why it connects to the backend instead of going through FUSE**: on FUSE every `stat` traverses the whole "kernel ↔ user ↔ TCP ↔ PG" path, 1.5 ms per round trip; 15k of them take 22 s. `grovefs du` fetches the "directory tree structure" (one SQL statement) and the "content byte counts" (one batch RPC) separately, each a single round trip, then reassembles and accumulates the subtree in client memory. **When the same `data_ref` is shared by several views, this command only accumulates within the current view**, with no cross-view dedup (consistent with `du` semantics).

> **Field alignment with `du -sh`**: the output is "bytes TAB path", feeding straight into `sort`/`awk`/`columns` and compatible with existing `du` scripts. Without `--bytes` it auto-promotes to human units (`B/K/M/G/T`).

[← previous**§12 Cross-client consistency**](#12-·-cross-client-consistency-·-advanced) · [next chapter →**§14 Customization & display**](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)

## 14 · Customization and display: lens / derived / alias / fork / MCP · advanced

> **Chapter goal** pick the right instrument by "what you want to do": reshape (lens / derived), rename (alias), reorganize directories (fork), hand it to an agent (MCP), bring existing data in (import). **Prerequisites**: §10's four-view concepts + one working scenario from §6. **Skippable** to look up parameters jump to §14.10 / §14.11 / §14.12; the end-to-end fork walkthrough is §14.8.1.

The four instruments each have their lane: the client lens (temporary, writable), the server derived view (centralized, read-only), the pure alias (renaming), the fork (independent reorganization). Read the [12.0 three-question overview](#140-views-in-three-questions-how-to-customize--where-metadata-lives--how-permissions-work) first, then jump by intent.

[**① just change the displayed shape** client `--layout` lens (temporary, writable) vs server `view define` derived (centralized, read-only)](#145-display-lens-·-mount---layout-rulestxt) [**② just rename** pure alias + `--retire` atomic rotation; the locked real name's behavior and limits](#148-pure-aliases-name-governance-·-grovefs-view-alias) [**③ reorganize directories** a fork copies no bytes; one plan text turns a messy structure into a human-readable tree (end-to-end walkthrough + three import styles)](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork) [**④ hand it to an agent** MCP's 10 tools share one implementation with the CLI; API key gating and call audits](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp) [**⑤ bring existing data in** zero-copy `import`, `view export/import` migration, `view rm --base` reclamation](#1411-bringing-in-large-existing-datasets-zero-copy-·-grovefs-import-is-the-first-choice) [**⑥ look up the hard rules** where the four shapes land, name validation, definition files, resolution order, and the full semantics of the four verbs](#1410-the-rule-sheet-for-building-views-four-forms-names-definition-files-and-the-resolution-order)

### 14.0 Views in three questions: how to customize / where metadata lives / how permissions work

One screen of map per theme, each pointing at its detail chapter — read this screen before deploying as a newcomer; from zero, read [§10](#four-views-first-tell-apart-the-copy--the-filter--the-door-plate--the-photo-album) first.

#### ① How to customize a view: rule lenses change presentation, never move bytes

The only raw material of customization is **the base view's real display paths** (look before you write: `find` inside a mount, or MCP `list_view_tree`; don't guess from the source directory structure). One verb per rule line (`#` starts a comment): `hide <src>` prunes a subtree, `only <src>` is a whitelist, `map <src> <dst>` **moves** an entry to a virtual display path (parents are synthesized automatically), `link <src> <dst>` **adds** another name for the same entries. All four entry points share the one `LayoutMeta` lens and differ only in where the rules come from:

| Entry | Rule source | Scope | Write semantics |
| --- | --- | --- | --- |
| `mount --layout F` | a client-side local file | affects this mount only | the whole tree writable, writes land on real entries |
| `grovefs view define` | the server definition `meta/B/lens_D.layout` (nested; `meta/views/lens_D.layout` under flat) | every client mounting `--view D` | the derived mount is read-only, writes go back to the base view |
| `grovefs view fork` | an independent metadata tree `meta/B/X/X.db` (nested default, inside the base directory; `meta/X/X.db` under flat) | a separate tree you may organize | structure writable, content `EROFS`, bytes shared |
| `grovefs view alias` | one `alias <R>` line | 1:1 governance of a public name | the whole tree writable, the real name refused at mount |

The customized shape **may look nothing like the base view**: the `<src>` side is pinned by the base tree, the `<dst>` side is yours to invent; to make a custom tree the view's entire face, add one `only <new tree root>` rule. What a lens cannot do is conjure content — every rendered entry is a rename/mirror/prune of a base-tree entry plus synthesized directories, bytes are never copied. Hot activation: mounts going through `meta-server` reshape automatically within ≤2s, a bare local `--home` mount resolves once at mount time. Detail chapters §14.5–§14.8.1, the MCP plane §14.9 and `skills/grovefs-mcp/`; the rule master table in [§14.10](#1410-the-rule-sheet-for-building-views-four-forms-names-definition-files-and-the-resolution-order), the four verbs one by one in [§14.11](#1411-the-four-instructions-of-a-derived-view-·-hide-·--·-only-·--·-map-·--·-link-·-in-detail).

#### ② How view metadata is stored: one engine per view, the control plane follows the backend

```text
<meta-dir>/
├─ blocks/<2hex>/<key>   内容字节:key=UUID,按哈希自动扇出 256 桶,单目录条目不随总量增长
└─ meta/
   ├─ <view>/             每物理视图一棵权威树,自成一个目录(ls meta/ 列出的就是树)
   │   └─ <view>.db      树本体(SQLite WAL;-wal/-shm 同目录,随 checkpoint 出没)
   │       node(id/ino, parent_id, name, is_dir, data_ref, link_target,
   │       mode/uid/gid, mtime/atime/ctime, UNIQUE(parent_id,name)) + ctrl + locks(锁租约)
   ├─ _control/           控制面:不是树(目录名是保留视图名,永不被当视图枚举)
   │   ├─ refs.db         跨视图共享对象持有者账本(GC 判「最后一个名字」的唯一依据)
   │   ├─ api_keys.db     API key SHA-256 摘要 + 调用审计(SQLite 后端的控制面;PG 后端进 grovefs_control)
   │   └─ store.key       开 api_keys.db 里那份密文副本的密钥(0600,首次使用时原子创建)
   ├─ views/*.layout      派生/别名/fork 定义(派生=首行 base <B>+规则行;别名=单行 alias <R>;fork=单行 fork <B>)
   └─ .xfer/              export/import 的服务端暂存区(点开头,永不是树)
```

Name resolution chain: `mount --view X` → `M_OPEN(X)` → the server looks up `meta/views/X.layout` — a first line `base` (derived) opens its base physical tree with the lens applied and mounts read-only; a first line `alias` lands directly on the real tree's same entry, the whole tree writable while the real name is refused at mount; a first line `fork` opens its own `meta/X/X.db`; with no definition, X simply is a physical view. Tree and bytes each travel half the way: `data_ref` is their only connection point (a striped object encodes `s<N>:<stripe>:<uuid>`). SQLite and PG (`grovefs_v_<hex(view)>`, one schema per view plus the shared table `grovefs_refs.holders`) are an **either/or** replacement; the control plane follows the backend the same way — under `--meta-store postgres://…` view definitions/keys/audits all enter the `grovefs_control` schema (`view_defs`/`api_keys`/`mcp_calls`) with no control-plane file written locally. Detail chapters §13.1 physical layout / §13.3 deletion and the ledger / §13.4 backup checklist / §11.2 backend selection; USAGE §3.0 one-screen anatomy.

#### ③ How permissions are managed: a two-layer stack + one revocable key

| Layer | Mechanism | Enforced by | Granularity and semantics |
| --- | --- | --- | --- |
| 1 | token (shared passphrase) | the server handshake | cluster admission, mismatch gives `E_AUTH`; a client's self-reported uid is advisory and plays no part in admission |
| 2 | the `--view` name | server-side routing | tree selection, **not an identity**: any uid mounting the same view name lands on the same tree |
| 3 | API key (`--require-api-key`) | the server, per op | per caller: `scope` splits planes (`mcp\|mount\|any\|admin`), `--view V` binding refuses other trees, `--ro` refuses writes (meta plane `E_NOTPERM` / data plane `EROFS` / locks `EPERM`), revocable (live mounts locked out ≤1s), full auditing |
| ✗ | presentation governance (derived/alias/fork) | —— | **not a security boundary**: it only changes presentation, visible means readable and readable means writable back (except fork content) |

M_OPEN/OP_OPEN pass the gates in order: ① token → ② key gate (scope/revocation/binding) → ③ ro write gate → ④ view name → engine cache. The governance plane `grovefs mcp --require-api-key` shares the very same registry (SQLite: `api_keys.db`; PG: `grovefs_control.api_keys`; MCP reaches PG by adding `--meta-store`, the treedb flavor in `docs/mcp_treedb.md`), and every `tools/call`/`resources/read` is audited. Detail chapters §11 shared views and the permission model / §19 authentication / §14.9.1 key gates and audits; USAGE §17.5.1 a ten-step drill, §4.1 binding/read-only measurements.

### 14.0.1 Which operations produce a "base view": four entry points of the canonical copy and three illusions

The base view (the canonical copy) is the only physical tree `meta/<V>/<V>.db` **whose content you can write and whose bytes are truly reclaimed when the last name is deleted**. The most common newcomer confusion is which command actually stands up a base view — especially since `fork` also produces `meta/<F>/<F>.db`, yet it **is not** a base view. One test decides it: **who owns the deletion semantics**.

| Command | What it produces | Is it a base view? |
| --- | --- | --- |
| `grovefs view --meta-dir D create --view V` | an empty base tree `D/meta/V/V.db` (on PG swap in `--meta-store`, landing in a `grovefs_v_<hex>` schema) | **✅ yes** — the explicit first-class action for building the canonical copy, and the only routine entry point |
| `view create --view V --manifest M` | a base tree with a directory skeleton | **✅ yes** — `--manifest` only decides the initial hierarchy, not the nature ([§3](#3-·-pre-build-directory-hierarchies-with-a-manifest-·-beginner)) |
| `grovefs import --view V --source DIR` | **builds** a base tree when the view does not exist, then takes the on-disk directory under management zero-copy | **✅ yes** — the tree-building test is the same one as `view create` (`` its meta DB is created if absent, like `view create` ``); refused if the target is a derived name ([§14.7](#147-zero-copy-intake-of-existing-data-·-grovefs-import-·--the-directory-stays-where-it-is)) |
| `grovefs view --meta-dir D import --view V --in F` | loads `view export`'s JSONL into a **new base tree** (keeping id/inode/hardlinks) — `D/meta/V/V.db` on SQLite | **✅ yes** (by default) — but with `--as-fork B` it is installed as a fork, which is **not** a base view ([§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import)) |
| **the following are easily mistaken for "created a base view" but do not** |  |  |
| `grovefs view --meta-dir D fork --base B --name F` | does produce `meta/B/F/F.db` (nested default, inside the base directory; flat `meta/F/F.db`), an **independent metadata tree** | **❌ not a base view** — structure writable, content `EROFS`, bytes shared with `B`, deletion owns no physical GC, and a base `B` must exist first ([§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork)) |
| `grovefs view --meta-dir D define --base B --name lens_D --rules F` | builds no tree, writes only `meta/B/lens_D.layout` (nested; `meta/views/lens_D.layout` under flat) | **❌ a derived filter** — the mount is read-only, writes go back to `B` ([§14.6](#146-server-side-derived-views-·-grovefs-view-define-·--·-mount---view-derived-name)) |
| `grovefs view --meta-dir D alias --real R --name bias_A` | builds no tree, one `alias R` line | **❌ an alias** — only a public rename of the writable `R` ([§14.8](#148-pure-aliases-name-governance-·-grovefs-view-alias)) |
| `grovefs mount --view V -m MP --manager H:PORT --roster-key-file F` | builds nothing | **❌** — a missing `V` errors outright: `views are created explicitly, so unknown names are refused instead of becoming an empty tree`; mounting never stands up a view for you |

#### Three questions pick the command: where is the data / which metadata backend / do you want a skeleton

Which entry to use is decided by three questions you can answer on the spot; together they cover every boundary of the four entries, and there is no second procedure.

| Q1 · where the starting data is | Q2 · which metadata backend | Q3 · initial shape | The command |
| --- | --- | --- | --- |
| nothing yet, stand up an empty tree | SQLite (metadata is `meta/V/V.db` on that machine) | empty root / with a directory skeleton | `grovefs view --meta-dir D create --view V [--manifest M]` (skeleton syntax in [§3](#3-·-pre-build-directory-hierarchies-with-a-manifest-·-beginner); the same storage root may also be written `--home D`) |
| nothing yet, stand up an empty tree | PostgreSQL | empty root / skeleton | `grovefs view --meta-store postgres://… create --view V [--manifest M]` — the schema lands on PG with it, and any machine reaching that URI can run it |
| a directory tree already on disk you want under management zero-copy | any of the three flavors (`--meta-dir`, `--meta-store postgres://…`, `--meta-store treedb://…`), but it must run on **the machine holding the data root** | keep the on-disk shape | `grovefs … import --view V --source DIR` — builds the view if absent; if it exists it only appends, never rebuilds ([§14.7](#147-zero-copy-intake-of-existing-data-·-grovefs-import-·--the-directory-stays-where-it-is)) |
| a JSONL exported by `view export` on another machine you want loaded back | the destination storage root (a local metadata root, or a PG connection string) | keep the exported shape | `grovefs view --meta-dir D import --view V --in F` — preserves id/inode/hardlinks ([§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import)); `--as-fork B` installs it as a fork instead of a base |

> **Cases outside these three questions** — `fork`/`define`/`alias` are none of them "create a base view" actions; they require an existing base view as `--base B`/`--real R`; `graft` merely moves entries into an existing fork/base. The combination "no starting data + I want a fork/alias/derived view" has no cell in these three questions, because such a thing cannot be built at all.

#### The output is the evidence: all four entries print · BASE · verbatim, so truth is visible at a glance

Rather than memorizing which command builds the canonical copy, run it once and check whether stdout contains the three letters `BASE`. **Present → a base view was stood up; absent → what you touched is not a base view**. The table below lists the four entries that do build one plus **two negative controls** (`--as-fork` deliberately omits `BASE`) verbatim, all taken from this version's real output, not illustrative pseudocode.

| Command (illustrative) | Key output (verbatim; containing `BASE` marks the canonical copy) |
| --- | --- |
| `grovefs view --meta-dir D create --view team` (local SQLite) | `created BASE view 'team' at D/meta/team/team.db` |
| `grovefs view --meta-store postgres://… create --view team`(PG) | `created BASE view 'team' in postgres://… (schema grovefs_v_<hex>)` |
| `grovefs --home H import --view team --source /data/x` (the view did not exist) | first line: `created BASE view 'team' (target was absent); imported N object(s)`, second line: the usual summary `imported into view 'team' under …: … object(s) …` — if the target already exists the first line never appears, so nothing is misreported |
| `grovefs view --meta-dir D import --view b2 --in team.exp` | `imported BASE view 'b2' from team.exp: N node(s), M blob reference(s); cross-view ledger adjusted` |
| **negative control: the two cases that do not create a base view have no `BASE` in their output** |  |
| `grovefs view --meta-dir D import --view lab --in team.exp --as-fork team` | `imported view 'lab' from team.exp: N node(s), …` (no `BASE`), immediately followed by ``note: recorded `fork team` — mounts of 'lab' are structure-writable, content read-only (EROFS)`` — stating plainly this is a fork, not the canonical copy |
| `grovefs view --meta-dir D fork --base team --name lab --empty` | `forked view 'lab' from base 'team' as an EMPTY tree: root only, nothing copied` — the kind word `forked` is built in, no `BASE` |

> **The output tells you directly**: every command that builds a base view says so explicitly with `BASE` — `view create` prints `created BASE view`, `view import` prints `imported BASE view`, and the top-level `import` prints `created BASE view … (target was absent)` first when it builds the library along the way; conversely the output of `forked / defined derived / defined pure alias / --as-fork` **simply lacks** `BASE`. And `grovefs view --help` ends with a "four view kinds → verbs" legend. One test covers all of it: **run once — output contains BASE, the canonical copy was stood up; otherwise you did not touch a base view**.

> **The one-sentence test**: only deleting a name from a **base view** actually reclaims the object once the cross-view ledger `refs.db` hits zero. A fork does own a tree of its own `meta/B/F/F.db` (nested, inside the base directory; flat `meta/F/F.db`), but byte ownership stays recorded under the base view's name — it reshapes / copies directory entries, it does not own physical reclamation. So "is there a `.db`" ≠ "is it a base view"; look at whether a deletion frees bytes.

> **MCP never builds base views**: the governance tools only reshape (`define / alias / fork / graft / remove`); standing up a base view requires filesystem writes and is an action exclusive to the `view create` / `import` CLI.

#### On which machine to run it: commands talk to the metadata backend directly, never proxied by meta-server

Creating a base view is not a remote RPC "sent to the `meta-server` process to build on your behalf" — `meta-server` only serves mount/FUSE reads and writes, and the MCP governance tools also only `define/alias/fork/graft/rm`, none building the canonical copy. `view create`/`import`/`view import` all **act on the metadata backend directly**: whether you can run them from any machine depends on which backend the metadata uses.

| Metadata backend | The base view's entity | Which machine runs the create-view command |
| --- | --- | --- |
| SQLite (local files, default) | one file `meta/<V>/<V>.db` | **must** run on the machine hosting the filesystem named by `--meta-dir`/`--home` (in a cluster usually the metadata/control node); the client machine cannot make it build remotely |
| PostgreSQL (`--meta-store postgres://…`) | a `grovefs_v_<hex>` schema inside PG | **any** machine that can reach that PG URI — it connects to the shared PG and does not require sitting on the metadata server |

- **Top-level `import --source DIR`**: besides the metadata landing spot the bytes have one too — it hardlinks/copies `DIR` zero-copy into the data root's `blocks/`, so the machine running import must reach the metadata backend **and** have `--source DIR` plus the data root accessible.
- **Clients only mount, never create**: a remote client mounts existing views via `--manager` (coordinates resolved from the signed roster); the create-view step happens either locally on the metadata node (SQLite) or on a machine with PG reachability (PG).

> **In one sentence**: **SQLite deployment → build it on the metadata machine; PG deployment → build it wherever PG is reachable**. Both are the CLI talking to the backend directly, not meta-server building on your behalf.

#### A minimal creation example (same form as §2 / §14.7)

```bash
# 建一棵空基视图（直写 D/meta/team/team.db），起两个服务后挂上即见空根
    $ grovefs view --meta-dir $D create --view team
    $ grovefs data-server --listen 127.0.0.1:50100 --data-dir $D &
    $ grovefs meta-server --meta-dir $D --listen 127.0.0.1:50053 &
    $ grovefs mount --view team -m $MNT/team --manager 127.0.0.1:50055 --roster-key-file ~/roster.key
    
    # 一上来就带目录骨架（--manifest，见 §3）
    $ grovefs view --meta-dir $D create --view team --manifest seed.txt
    
    # PG 后端：同一个动词换 --meta-store，schema 落 PG，哪台连得上就在哪台跑
    $ grovefs view --meta-store postgres://grovefs:pw@10.0.0.5:5432/grovefs create --view team
    
    # 把盘上已有目录零拷贝纳管成新基视图（视图不存在则顺带建，与 view create 同一判据）
    $ grovefs view --meta-dir $D import --view team --in team.exp   # 装回 view export 的 JSONL
```

### 14.1 The server's two independent directory knobs

| Knob | Stores what | Where it may live |
| --- | --- | --- |
| `data-server --data-dir DIR` | the data base directory: automatically creates `<root>/blocks/` plus the 256 buckets, bytes hashed by key into `blocks/<2hex>/<key>`; comma-separated paths give multi-disk auto placement (a whole object picks one disk by key hash; placement is recomputed live and the disk index is never recorded, so an equal-size clone replacing a disk in place still resolves; the root list must stay fixed — adding/removing disks or reordering remaps every key) | any path/mount point, created automatically if missing |
| `meta-server --meta-dir DIR` | the authoritative view trees `<meta-dir>/meta/<view>/<view>.db` (+ the `_control/` control plane; the SQLite backend shape — on the PG backend both trees and control plane go entirely into PG) | any path, may be a different disk from the objects |

```bash
# 对象盘改指大盘(/mnt/bigdisk)：改 unit 的 --data-dir，并声明挂载依赖：
# ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /mnt/bigdisk --token ${GROVE_TOKEN}
# [Unit] 加： Requires=mnt-bigdisk.mount / After=mnt-bigdisk.mount
sudo systemctl daemon-reload && sudo systemctl restart grove-data-server

# 搬迁已有对象目录(安全：key 只是 UUID 不含路径)：停客户端写→停服务→rsync→改 --data-dir→拉起
rsync -a /data/blocks/ /mnt/bigdisk/blocks/
```

**The exception — striped files**: a stripe layout is self-describing in `data_ref` (`s<N>:<stripe>[:<fp>]:<uuid>`) — with `--member-id` configured, which server holds chunk i is decided by member **identity**, the list may be ordered freely and existing striped files are still found; without it, placement follows the **order** of the data list resolved from the roster (`servers[i%N]`, i.e. the order declared by `manager define --data`), and changing that order loses the chunks. In both modes the **count** must stay consistent (a single address has no such issue). **Multi-disk aggregation**: `--data-dir /data,/mnt/d2,...` with comma-separated roots places whole objects automatically by hash and sums capacity in statfs; placement is recomputed live as the key hash modulo the root count, and neither the root list nor the object records a disk index, so a failed disk is **replaced in place** by an equal-size clone (same path, same position, same root count) and still resolves; but the root list must stay **fixed** (adding/removing or reordering remaps every key — the placement layer reports nothing, it just silently ENOENTs), so scale out in one shot, or synthesize a single filesystem at the OS layer with LVM/mdadm and mount one path. **No per-directory quotas / storage tiering** (unimplemented).

#### 14.1.1 Bringing in large existing datasets: zero-copy · grovefs import is the first choice

**First choice — register in place without moving anything** (same filesystem, §14.7): zero byte copies, seconds, timestamps/permissions preserved. When you need to restructure the data, a PG backend, or want large files to enjoy striping, take the **alternative — pour in through the FUSE write path**:

```bash
# 首选：在存储机一条命令登记整棵已存在的目录树（不读内容、不占额外盘）
grovefs import --meta-dir /data/cluster --view legacy --source /data/legacy --prefix /legacy
# 备选：在任一台已挂载客户端分批灌入（层级随写自动成型）
rsync -a /srv/legacy/ /mnt/da/imported/
# 经挂载写入的回调是 1 MiB 一段，够不到 ≥4MiB 的分片写阈值（§21）；多地址且 ≥16MiB 自动条带（条带按偏移分配，与回调尺寸无关）——导入无需特殊调优
ls /data/blocks | head && find /mnt/da/imported -maxdepth 2 | head   # 抽验
```

Trade-off: import is zero-copy but imported objects are single files (no striping) and a live mount converges via TTL; rsync costs an extra copy of bytes but can stripe and pushes instantly. The FUSE write throughput ceiling sits in the frame link and the central disk, so TB-scale inventories go in batches off-peak; a million files grow view.db accordingly, which is normal. **Remote direct import is unimplemented**: `grovefs import` accepts only local `--meta-dir`/`--data-dir` paths, not `--meta-server`/`--data-servers` remote addresses — it writes the authoritative tree directly, its zero-copy relying on source and `blocks/` being hardlinkable on one disk, and the remote protocol has no counterpart for "commit a whole tree in batch"; cross-machine batches go through the rsync alternative above, or run import on the storage machine.

### 14.2 The display mechanisms at a glance: pick the route by the shape you want to see

| Mechanism | Effect | Use when |
| --- | --- | --- |
| **different `--view` = different trees** | completely independent hierarchies, mutually invisible | A and B are meant to see fundamentally different things |
| **same `--view` = the same tree** | one copy of bytes, all mount points on the same authoritative tree (live sync); make B read-only with `--ro` / a read-only key | A and B share the same data |
| **`mount --layout` display lens (§14.5)** | the same tree, each mount applying its own hide/only/map/link: partial display, paths reorganized, bytes untouched | customizing the displayed shape without a second copy of the data |
| **server-side derived view (§14.6)** | the same lens rules **stored centrally on the server under a name** (`nested` default lands in the base directory `meta/<base>/<name>.layout`; `flat` in `meta/views/`), clients just `mount --view <derived name>`: the same name yields the same shape everywhere, and a read-only key can be bound by name; **derived (virtual) views always mount read-only** (writes go through the base name) | a team sharing a display contract without distributing rule files; distributing a read-only shape |
| **server-side pure alias (§14.8)** | a public name mapped 1:1 onto a physical view (`alias <real name>`, no rules): the alias mount is **fully writable**, and the real name **stops being a mount entry point** (guessing it still gets you nowhere) | name governance: rotate public names freely without exposing the storage identity (on a leak, `--retire` rotates atomically in one command: the old name dies and the real name stays refused throughout); orthogonal and complementary to shape governance (derived) |
| **server-side fork view (§14.8.1)** | **copies** the base view's directory entries into an independent metadata tree (`nested` default inside the base directory `meta/<base>/<name>/<name>.db`; flat `meta/<name>/<name>.db`, keeping inodes/hardlinks), content bytes shared and never copied: **structure writable** (mkdir/rename/unlink/chmod…), **content writes EROFS** (no uploads), deleting a name affects only this view; copying happens at the instant the fork is created, so **things added or renamed in the base tree afterwards do not come in** (a point-in-time snapshot) | you need a copy tree you may organize freely **without harming the base view** (experiment grouping, archive tidying) and the base content is final; for live following of the base tree use a derived view instead; saves bytes compared to "two views, poured twice" |
| **multiple entrances inside one tree: hard + soft links** | one set of bytes presented in several organizations (by year / by class / shortcut entrances) | several view directories inside one view |
| **single-view metadata export/import (§14.8.2)** | writes a view tree as a **host-agnostic** JSONL (id/inode/hardlinks/permissions/ownership/timestamps all kept, no bytes) and rebuilds it under another storage root with an **atomic install**; bytes are copied separately in `blocks/` | moving machines / operating systems / directories, or relocating just one base view; measured: 5052 nodes export 0.19s, import 0.56s |

```text
cd /mnt/da
mkdir -p by_year/2026 by_type/docs
ln imported/report.pdf by_year/2026/report.pdf   # 硬链接：两个名字指同一对象，字节只存一份
ln -s by_year recent                              # 软链接：目录快捷入口(只是路径字符串)
rm imported/report.pdf                             # 安全：硬链接还在，对象不会被删
```

GC semantics: an object is deleted only when **the last directory entry referencing it** disappears, and concurrent hardlinks neither delete wrongly nor leak. Symlinks hold no reference and dangle once the target is truly deleted; **do not point a symlink into another view's path** (the other tree is invisible at that mount point).

#### Only wanting to see part of it: three routes

- **Display lens / derived view** (zero byte copies, **not a hard security boundary**): for a writable shape use the client `--layout` (§14.5), for a distributed read-only shape use a server-side derived view (§14.6); what stops B from mounting the base name is the token / key.
- **Same view + a directory convention**: B only enters a publishing directory such as `by_public/` — simple, but a convention is not enforcement.
- **Two separate views, poured twice**: the public part in its own view with a read-only key — hard isolation with genuinely read-only, at the cost of a second copy of bytes. Choose this for real security isolation.

**Unimplemented (labeled honestly)**: subtree mounts `--subpath`/`--prefix` (`--layout only/hide` is display pruning, not a path chroot); cross-view hardlinks (link works only inside a tree; for cross-view byte sharing use a **fork view** — an independent metadata tree with shared content, §14.8.1); continuous automatic sync of the source directory after an import (watcher / periodic rescan) — `grovefs import` is a manual idempotent incremental command; **remote direct import** (`grovefs import` pushing batches to a remote cluster via `--meta-server`/`--data-servers`) — it runs only on the storage machine, cross-machine goes through rsync against a mount point (§14.1.1); **splice/zero-copy read-back** — fuser 0.18's reply surface only has `writev` and `ReplyData` only accepts `&[u8]`, with no `splice`/`sendfile`/`vmsplice` entry, so it would require forking fuser; measured upside caps at local warm large-block reads (~6%), cold is disk-bound and remote/striped cases gain nothing, not enough to justify the complexity and risk of a fork plus page-cache coherence; per-directory enforced permissions (the existing mechanisms' granularity is view × caller credential; `--layout` can prune display per directory but constitutes no enforcement).

### 14.5 Display lens: · mount --layout rules.txt

The same storage tree, the same bytes, with each client applying its own display rules at mount time (source paths = coordinates in the storage tree, `#` starts a comment, absolute paths):

| Rule | Effect | Typical use |
| --- | --- | --- |
| `hide <src>` | hides the whole subtree at the source location | shielding a private directory |
| `only <src>` | whitelist: show only these subtrees (ancestor directories pass automatically, everything outside the whitelist is unwritable) | exposing only /docs to a client |
| `map <src> <dst>` | reorganize: gone from the source, entries appear at dst, intermediate directories synthesized | putting /data/raw on display as /team/raw |
| `link <src> <dst>` | alias: visible at both places at once, the same inode (no byte copies, no extra reference) | a shortcut entrance /proj/mylib |

```bash
# 客户端 C 的透镜(实录与 README 同源)：
$ cat lens.txt
hide /photos/private
map /data/raw /team/raw
$ grovefs mount --view alice -m /mnt/alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --layout lens.txt
layout overlay lens.txt: 1 hide, 0 only, 1 reloc rule(s)

$ ls /mnt/alice                     # data docs photos team；team 是合成的
$ ls /mnt/alice/photos              # private 已隐藏 → 只剩 public
$ echo hi > /mnt/alice/team/raw/note.txt   # 写直通源对象，无透镜挂载即时可见
$ mkdir /mnt/alice/team             # 脚手架名已占用 → 文件已存在(EEXIST)
```

**Mechanism**: the `LayoutMeta` decorator wraps the outside of `MetaProvider` (a local MetaEngine or a remote RemoteMeta) and only translates display coordinates ↔ source coordinates — **real entries keep their real inodes**, so data IO / locks / striping / GC / invalidation push all pass straight through; synthesized scaffolding directories use virtual inodes. Deletions through the lens act on the source entries; inside `map`/`link` subtrees `hide`/`only` filtering still applies per source paths. **Guards**: creating into a purely synthetic directory returns `EPERM`, colliding with an already-displayed name returns `EEXIST`, and an invalid rule file fails the mount fast. **Boundaries**: the lens writes nothing to disk and changes no server state, and composes with `--ro` / view binding / read-only keys; a client-supplied `--layout` lens stays writable (it is local display customization over a physical view, not server-side governance). When the meta-server is shared, invalidation of synthetic directory entries is broadcast by source path and may miss the lens coordinates, so pairing with `--no-cache` is recommended. The four verbs' full semantics and coordinate conventions are in [§14.11](#1411-the-four-instructions-of-a-derived-view-·-hide-·--·-only-·--·-map-·--·-link-·-in-detail); the `layout` suite's 83 assertions (`pass=83 fail=0` run on 2026-12-02) regress derived mounts being read-only, alias rotation and hot reshaping.

### 14.6 Server-side derived views: · grovefs view define · + · mount --view <derived name>

In §14.5 each client supplies its own lens rules; to **manage the shape centrally on the server** (a team sharing one display contract, authorization by name), use a derived view: `grovefs view define` writes the rules into the base view's directory at `<meta-dir>/meta/<base>/lens_<name>.layout` (nested default; under flat it writes `meta/views/lens_<name>.layout` at the meta root; **a derived name must carry the `lens_` prefix**, so the name itself declares its kind and family; the first line is `base <physical view>`, the rest are §14.5's four verbs, each detailed in [§14.11](#1411-the-four-instructions-of-a-derived-view-·-hide-·--·-only-·--·-map-·--·-link-·-in-detail). The four commands in this section are literally identical across flavors, only the addressing knob changes: SQLite uses `--meta-dir`, PG swaps in `--meta-store <URI>` (§22.1); on the PG backend the same definition lands in `grovefs_control.view_defs` with no local `.layout` written; the treedb flavor does not accept an offline `--meta-store`, so the same verb goes through [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)'s `--control-server` while the definition still lands server-local at `meta/<base>/lens_<name>.layout`), and clients merely `mount --view <derived name>` with **no local rule file**. Derived (virtual) views **always mount read-only** — the shape is centrally governed, distributed but never modified, and writes belong only to the original (base-name) view; for a writable custom shape use §14.5's client-supplied `--layout` lens:

| Command | Parameter meaning | Effect |
| --- | --- | --- |
| `grovefs view --meta-dir D create --view V [--manifest F]` | V = the new **base view** (physical tree) name, F = an optional seed manifest | explicitly creates the physical tree `D/meta/V/V.db`; **only deleting a base view truly reclaims the underlying bytes** (physical GC happens once the cross-view reference ledger hits zero, §13.3); derived views and aliases only reshape/rename and never participate in physical deletion |
| `grovefs view --meta-dir D define --name lens_V --base B --rules F` | D = the meta root (the same `--meta-dir` as meta-server's), V = the derived name, B = the physical view name, F = the rule file | writes/replaces `D/meta/B/V.layout` in the base directory (nested default; `D/meta/views/V.layout` under flat); mounts of `V` are **read-only** (writes go through `B`); for `meta-server` an established connection **reshapes hot** within ≤2s (no remount) |
| `grovefs view --meta-dir D list` | — | lists all derived views with their base and rule counts |
| `grovefs view --meta-dir D rm --name V` | V = the derived name | deletes only the definition, **touching no data at all** |

```bash
$ cat docsonly.rules
# show only the docs subtree
only /docs
$ grovefs view --meta-dir $BASE define --name lens_docsonly --base team --rules docsonly.rules
defined derived view 'lens_docsonly' over base 'team': 0 hide, 1 only, 0 reloc rule(s)
note: mounts of 'lens_docsonly' are read-only (virtual shape) — write to base view 'team'
$ grovefs view --meta-dir $BASE define --name docsonly --base team --rules docsonly.rules   # 派生名必须带 lens_ 前缀
error: invalid derived view name 'docsonly' — derived (lens) views are named 'lens_<name>' so the definition file states its kind and family (try 'lens_docsonly')
$ grovefs view --meta-dir $BASE list
view 'lens_docsonly' -> base 'team': 0 hide, 1 only, 0 reloc rule(s)

$ grovefs mount --view lens_docsonly --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/lens &   # 只给派生名，M_OPEN 握手带回只读契约
derived view 'lens_docsonly' over base 'team': read-only lens
note: derived (virtual) views mount read-only — write to base view 'team'
$ ls /mnt/lens                     # 只有 docs；基名 team 挂出来仍是全树，且可写
docs
$ echo x > /mnt/lens/docs/new.md    # 经虚拟视图的写一律拒绝
bash: /mnt/lens/docs/new.md: Read-only file system
```

Restricting a credential by name: to make some caller read-only on exactly this derived view, mint a key with

--view lens_docsonly --ro

(writes always travel through the base name, and derived mounts are read-only in any case).

### 14.7 Zero-copy intake of existing data: · grovefs import · , the directory stays where it is

When the server already holds a body of data (say `/data/legacy`) and you want clients to reach it per view, there is no need to pour it in first: `grovefs import` registers an **existing local directory tree** into a view with bytes staying put — inside one filesystem the object is a hardlink of the source file (zero extra bytes, both paths one inode, mutually visible in real time), and across devices it degrades automatically to streaming copy:

```bash
$ grovefs --home /data/cluster import --view legacy --source /data/legacy --dry-run
dry run: view 'legacy' under /legacy would mirror 3 dir(s) and 2 file(s) (symlinks/special files and names already in the view are skipped on the real run)
$ grovefs --home /data/cluster import --view legacy --source /data/legacy
created BASE view 'legacy' (target was absent); imported 2 object(s)
imported into view 'legacy' under /legacy: 3 dir(s), 2 object(s) (2 hardlinked zero-copy, 0 copied), 0 skipped, 0 failed
$ echo "new" > /mnt/da/legacy/docs/quarter.txt   # 客户端挂载内写 → 源路径同 inode 同步可见
$ cat /data/legacy/docs/quarter.txt
new
$ rm /mnt/da/legacy/photos/2026/y.jpg            # 视图里删名字 → 只摘 blocks/ 链接，源文件毫发无损
```

| Command | Parameter meaning | Effect |
| --- | --- | --- |
| `grovefs import --view V --source DIR` | V = the target view (created if absent), DIR = an existing source directory | mirrors the whole tree into the view (default prefix `/<DIR name>`): directories become nodes, files are hardlinked into `blocks/` and registered; mtime/atime/permissions/ownership preserved |
| `... --prefix P` | P = the target directory inside the view | mirrors under the given prefix, created automatically if missing |
| `... --meta-dir D [--data-dir R]` | D = the meta root, R = the storage root (default D) | under a meta-server deployment run it on the **storage machine**, writing directly into that deployment's authoritative SQLite tree `meta/V/V.db` and `R/blocks/`; already-mounted clients converge via TTL (≤2s) |
| `... --meta-store URI` (or `GROVEFS_META_STORE`) | URI = `postgres://…` | **refused**: import's product can only be a local SQLite tree (`meta/<view>/<view>.db` + `blocks/`), and writing it under a PG deployment would create a shadow tree the server never reads; pour bytes through the mount instead (§14.1.1), and the message names that alternative path directly; to bring an existing directory into the cluster in bulk use three steps — local `import` as staging → `view export` → `view --meta-store postgres://… import` ([§14.8.2](#1482-single-view-metadata-exportimport-moving-machines-moving-systems-·-grovefs-view-export--import)) |
| `... --dry-run` | — | only reports how many directories/files would be imported, **not even creating the view db** |

Semantic points (the `import` suite, 38 assertions): **re-running is incremental** (existing names skipped, new files registered); **GC only removes links** (source paths are never deleted by view operations); imported entries hold exactly the same rights as native writes (read/write/locks/snapshots/invalidation push all apply), and §14.6's derived view `map`/`link` can compose them into any virtual directory shape — that shape mounts **read-only** (writes go to the original imported view, reaching the virtual shape through dual broadcast; proven in section 6 of the suite: after `map /legacy/photos /album`, a client `mount --view albumview` reaches the imported bytes directly and writing through the virtual directory is refused with `EROFS`); `grovefs import` also refuses a derived name as target (otherwise it would write a shadow `<view>.db` nobody can read). Regression: the `import` suite in `run_all.sh`.

### 14.8 Pure aliases: name governance: · grovefs view alias

§14.6's derived views govern "what it looks like"; a **pure alias** governs "what it is called": the name is the alias and the mapped value is the real name. An alias name must carry the `bias_` prefix, and its definition sits in the same place, the base view's directory at `<meta-dir>/meta/<real name>/bias_<name>.layout` (nested; `meta/views/bias_<name>.layout` under flat; on the PG backend it lands in `grovefs_control.view_defs` — again only the addressing knob changes, SQLite and PG literally identical; the treedb flavor sends no offline `--meta-store`, so the same verb goes through [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)'s `--control-server` and the definition stays server-local), first line `alias <real view>` and **no rule lines at all**. It is the exact inverse of a derived view: **an alias mount is fully writable** (it is the real view's own shape), while **the real name ceases to be a mount entry point** — both local (`--home`) and `meta-server` refuse mounting a governed real name: the public name decouples from the storage identity, public names rotate freely, and guessing the real name still gets you nowhere:

| Command | Parameter meaning | Effect |
| --- | --- | --- |
| `grovefs view --meta-dir D alias --name bias_A --real R` | A = the public name, R = the physical view name | writes/replaces `D/meta/R/bias_A.layout` in the real view's directory (nested default; `D/meta/views/bias_A.layout` under flat; contents just `alias R`); mounting `A` gives the whole tree **writable**; `R` is **no longer directly mountable** (refused locally and server-side) |
| mounting | no extra parameters at all | `mount --view A` yields the real view's whole tree; remotely it resolves server-side at `M_OPEN`, and view-bound / read-only keys take effect on the physical view name (resolution happens at `M_OPEN`), so one key bound to `--view R` works for the alias and the base name alike |
| `grovefs view --meta-dir D rm --name A` | — | deletes the alias; the real name becomes mountable again for **new** mounts (established connections unaffected) |
| `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A` | A2 = the new public name, A = the leaked old alias | **atomic rotation**: writes `A2` first then deletes `A`, so the real name `R` is governed throughout with **no bare window**; the old name `A` dies immediately (mounting it is hard-refused: `no tree and no definition`, it does not sprout an empty tree on the spot); view-bound / read-only keys are issued against the physical name `R` and are therefore untouched by rotation, legitimate users just remount with `bias_A2` |

```bash
$ grovefs view --meta-dir $BASE alias --name bias_teamwork --real team
defined pure alias 'bias_teamwork' -> real view 'team'
note: 'team' is no longer a mount entry point while this definition exists (mounts by its real name are refused, locally and via meta-server); alias mounts show the FULL tree and are WRITABLE
$ grovefs view --meta-dir $BASE list
view 'lens_docsonly' -> base 'team': 0 hide, 1 only, 0 reloc rule(s) (read-only)
alias 'bias_teamwork' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
$ grovefs mount --view bias_teamwork -m /mnt/work --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key   # 全树、可写
mounting view 'bias_teamwork' at /mnt/work (fully remote: no local store)
$ echo hello > /mnt/work/docs/2026/new.md   # 别名写入即真实树，经派生名挂载穿透可见
$ grovefs mount --view team -m /mnt/t --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key   # 直挂被治理的真实名：服务端拒挂
error: view 'team' is governed by an alias — mount the alias name instead (`grovefs view list` shows it)
$ findmnt /mnt/work | tail -1   # 别名 rw；派生名的挂载行是 ro
```

After a public name leaks, **one `--retire` command rotates atomically** (writes the new name before deleting the old, the real name never directly mountable, no bare window; view-bound / read-only keys are issued by name and do not rotate with the real name):

```bash
$ grovefs view --meta-dir $BASE alias --name bias_teamwork2 --real team --retire bias_teamwork   # 'bias_teamwork' 已泄露，换成 'bias_teamwork2'
rotated public name for real view 'team': 'bias_teamwork' -> 'bias_teamwork2' (gapless — 'team' stayed governed throughout, 'bias_teamwork' no longer resolves)

$ grovefs view --meta-dir $BASE list
alias 'bias_teamwork2' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
$ grovefs mount --view bias_teamwork -m /mnt/leak --manager ... --roster-key-file ...   # 拿旧泄露名再挂：硬拒，不再解析到真实树
error: view 'bias_teamwork' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree
```

Guards (fail-fast at the `alias` command, 29 assertions in sections 10/11 of the `layout` suite): refuses names without the `bias_` prefix, refuses `name == real`, refuses shadowing a physical `<name>.db`, refuses a derived view as target, and refuses **alias chains**; one real view may have only one outward name at a time (`--retire` writes then deletes inside the same command, so this constraint does not block it). The local (`--home`) side honors the same contract: mounting a governed real name returns `"view 'R' is governed by an alias"`. Implementation facts: alias resolution is **single hop** and rescans the whole `meta/` at every `M_OPEN` (nested definitions sit inside each base directory, flat ones in `views/`), and established connections are unaffected by adding, removing or rotating definitions; a rotated-away name resolves to no tree at all (`M_OPEN` refuses a name with neither tree nor definition outright, it will not grow an empty one on the spot), so a leak means damage control, not data exposure; definition files are ordinary files, so an HA standby syncs them along with the whole `meta/` (including the control-plane libraries). Labeled honestly: refusal reasons **travel back over the protocol** (when a remote mount of the real name is refused, the client prints byte-identical text to the server's; against an old server the payload is empty and the client falls back to a generic message). **Rotation is name governance (leak damage control), not a security boundary** — the hard boundary remains token + revocable api-key.

### 14.8.1 fork views: an independent metadata tree, structure writable, content read-only: · grovefs view fork

A derived view is a read-only "display lens", an alias is a fully writable "public name"; between them sits a real need that neither covers: **being able to organize the directory tree, without uploading content, and deleting your own name must never harm the base view**. `grovefs view fork` is exactly that tier — it **copies** the base view's directory entries into an independent metadata tree (`nested` default inside the base view's directory `<meta-dir>/meta/<base>/<name>/<name>.db`; `flat` at the top level `<meta-dir>/meta/<name>/<name>.db`, preserving inodes and hardlinks), copying not one content byte and sharing them through the cross-view ledger; the definition is a single line `fork <base view>`. The command is literally identical across flavors (swap in `--meta-store` to point at PG), and the landing spot follows the backend: the fork tree goes into a `grovefs_v_<hex>` schema (§22.1):

| Command | Parameter meaning | Effect |
| --- | --- | --- |
| `grovefs view --meta-dir D fork --name V --base B` | V = the new fork name, B = the local SQLite base view name | builds the fork tree `D/meta/B/V/V.db` (nested default; `D/meta/V/V.db` under flat, copying B's directory entries) and writes the definition `D/meta/B/V.layout` (nested; `D/meta/views/V.layout` under flat, contents just `fork B`); from then on the two evolve separately, and names added to the base view later are never injected into an existing fork |
| mounting | `mount --view V` | an independent tree: **structure writable** (mkdir/rename/unlink/symlink/link/chmod/creating empty objects), **content writes always EROFS** (write/truncate); this contract reaches the client as the third flag byte of `M_OPEN`, which refuses content writes before they are attempted |
| `grovefs view --meta-dir D rm --name V` | — | deletes the definition + that fork's own tree db (nested `meta/B/V/V.db`; flat `meta/V/V.db`, plus WAL/SHM) and recomputes the ledger via `refs rebuild`; the base view and its bytes are unaffected |

```bash
$ grovefs view --meta-dir $BASE fork --name lab --base team
forked view 'lab' from base 'team': 42 entries, 37 shared object(s)
note: mounts of 'lab' get an independent tree — structure is writable, content is refused with EROFS (upload bytes belong to base 'team')
note: `grovefs view rm --name lab` deletes this fork's own tree only; shared objects stay while any view (including 'team') still holds them
$ grovefs view --meta-dir $BASE list
fork 'lab' of base 'team' (independent tree: structure writable, content refused EROFS; deletes touch only this view)
base view 'team' -> own tree meta/team/team.db (read-write; deletes free a shared object only when no view holds it)
$ grovefs mount --view lab -m /mnt/lab --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key &
fork view 'lab' of base 'team': independent tree — structure writable, content read-only (EROFS)
$ mkdir /mnt/lab/docs/2026/review      # 组织目录树：放行
$ mv /mnt/lab/docs/2026/a.md /mnt/lab/docs/2026/review/a.md   # 改名：放行(只改 fork 自己的元数据)
$ echo x > /mnt/lab/docs/2026/new.md   # 上传字节：拒绝
bash: /mnt/lab/docs/2026/new.md: Read-only file system
$ grovefs view --meta-dir $BASE rm --name lab
removed fork view 'lab' of base 'team' (its own metadata tree is gone; content bytes stay while any view — including 'team' — still holds a name for them)
```

Semantics and guards: `view fork` refuses `name == base`, refuses a target name that already has a definition or physical db, refuses a base name that itself has a definition (a derived/alias/fork cannot serve as a base), refuses a base view with no tree (on SQLite one `meta/<base>/<base>.db`, on PG one `grovefs_v_<hex>` schema — `has_physical` answers per backend, so both flavors fork/graft); `alias` refuses to point at a fork (issue the key with `apikey create --view lab`). **Structure writable, content read-only**; deleting a name only removes the fork's own `node` rows, and bytes are decided by the cross-view ledger — reclaimed when the last holder drops its name. **Honest boundary**: the content-write gate is a **client-side gate**, and bypassing FUSE to talk to data-server directly can still write bytes — the hard boundary is the server-side token + API key (§19). Regression: the `fork` suite's 76 assertions (creation/guards/grafting/`view list`/`apikey list --view`/dual-path mounting/deletion isolation/ledger).

#### Deleting a name ≠ deleting bytes: fork's ledger in four measured steps (full table)

| # | Operation | the `refs.db` ledger | Bytes |
| --- | --- | --- | --- |
| 1 | the base view `team` writes `/doc/a.md` | `holders=1` (+1 when the first name appears in `team`) | `blocks/<2hex>/<key>` exists |
| 2 | `view fork --name lab --base team` | `holders=2` (the fork copies `data_ref`, recording one more holder) | the same object, **not copied** |
| 3 | `rm /doc/a.md` inside the fork | `holders=1` (−1 when the fork's last name is removed) | **still there** — the base view can still read it |
| 4 | `rm /doc/a.md` on the base view too | hits zero → truly reclaimed | the object is deleted from `blocks/` |

```text
$ sqlite3 meta/_control/refs.db "SELECT substr(data_ref,1,8) AS ref, holders FROM holders ORDER BY ref;"
ref         holders
----------  -------
4f2c9a10    2        # fork 之后：两个视图各挂一个名字
4f2c9a10    1        # fork 里 rm 之后：只剩基视图
```

Timing comparison: `fork` is a **frozen snapshot** (measured 0.61s / 3.5MB for 20,201 entries) and things added or renamed in the base tree afterwards do not come in; a derived `.layout` is several read-only lenses on one live tree (define 0.00s / 47 bytes). **Selection: freeze a copy, decoupled from the base tree → fork; live following without a second directory set → derived.** The ledger mechanism in full: §13.3.

#### Customizing a fork view: seven actions from creation to deletion

A fork lets you customize only two things: the **tree** (the copied directory entries, organized however you like) and the **names** (view name, mount point, key binding); content bytes stay read-only forever and shared with the base view. Walking one real tidy-up:

| # | Action | Command | Result / test |
| --- | --- | --- | --- |
| 1 | choose the base and name it | `view list` to confirm the base is a **bare base view** (no derived/alias/fork definitions) | a fork copies only a local SQLite tree; a PG base, a derived name, an alias or another fork are all refused; the name may equal neither the base name nor an existing db |
| 2 | build the tree | `grovefs view --meta-dir D fork --name X --base B` | measured **0.65s** for 100,002 entries; produces the fork tree `meta/B/F/F.db` (nested; `meta/F/F.db` under flat) (**12 MB**) + the definition `meta/B/F/F.layout` in the same directory (nested; `meta/B/F/F.layout` under flat; older releases used `meta/views/F.layout`) (13 B, containing only `fork B`) |
| 3 | mount | `grovefs mount --view F -m /mnt/F --manager H:PORT --roster-key-file F` | the log shows `fork view 'F' of base 'B': independent tree — structure writable, content read-only (EROFS)` |
| 4 | tidy the skeleton | `mkdir`/`mv`/`ln -s`/`rm`/`chmod`/`chown`/`touch` (empty files) | changes only the fork's own tree (`meta/B/F/F.db` nested; `meta/F/F.db` flat); B's entries and bytes do not move by a hair |
| 5 | decide how to "hide" | `rm` inside the fork (permanent, changes the tree) or add `--layout` at mount time (this mount only, tree unchanged) | after deleting rows, nothing in the audit shows they were "hidden"; `--layout` lets one fork present different shapes to different clients |
| 6 | issue credentials | `grovefs apikey --meta-dir D create --label team-a --view F [--ro]` | the key applies only to F; even when rw, content writes still give `EROFS` (only structure is writable) |
| 7 | replace a generation / delete | fork a new snapshot to `F2` → switch mounts → `view rm --name F` | `rm` deletes F's own tree + definition and runs `refs rebuild`; shared bytes are reclaimed per the ledger (§14.7) |

```bash
# 4) 重排骨架：归档、分组、软链、清理
mkdir -p /mnt/F/archive/2025
mv /mnt/F/raw/*.log /mnt/F/archive/2025/     # 改名/移动：只动 fork 的 node 行
ln -s archive/2025 /mnt/F/latest             # 符号链接：放行(目标文本不改写)
rm -rf /mnt/F/tmp                            # 删名字：只影响 F，基树照旧
# 5) 只想改「这次挂载看到什么」而不动 fork 的树：叠一层客户端规则
printf 'hide /tmp\nonly /archive\n' > hide-tmp.layout
grovefs mount --view F -m /mnt/F2 --manager MGR --roster-key-file KEY --layout hide-tmp.layout
```

| What you want to do | How to do it on a fork | Boundary |
| --- | --- | --- |
| a copy whose directories you may freely reorganize | `view fork` | copies directory entries only; bytes shared, not copied |
| hide certain names | `rm` inside the fork | the base tree is unaffected; but auditing cannot reveal that something "was hidden" |
| let different teams see different shapes | the same fork mounted in several places each with its own `--layout`; or fork again | `--layout` is a client display layer, **not a security boundary** |
| follow the base tree's additions/renames | **not supported**; fork again (blue-green rename) | a fork is a **point-in-time snapshot** |
| upload new files inside a fork | `touch` for an empty file is allowed; writing content gives `EROFS` | the content gate is a client gate; the hard boundary is still the server's token/key |
| delete the fork and reclaim its bytes with it | `view rm --name F` | only bytes whose ledger hits zero are truly reclaimed; `--base` is refused for a fork |

**Four common traps**: ① `view rm --name F --base` is refused by the "name is governed by a definition" guard — a fork is not a base view, so deleting it **must** omit `--base`; ② rebuilding a snapshot throws away all the fork-side tidying, so rotate to a new name `F2` and switch the mount point rather than `rm`-ing and rebuilding in place; ③ every fork is a complete directory catalog (100k entries = 12 MB), so N perspectives cost N × 12 MB, not a few dozen bytes; ④ do not hand-edit `meta/B/F/F.db` (nested, inside the base directory; `meta/F/F.db` under flat) — the ledger `refs.db` is updated as a set only by `fork`/`rm`/`import`, so a hand-made `data_ref` has no holder record and both the reclamation test and `view export`'s reference counts end up disagreeing with reality.

**Two deep dives: why a fork does not follow the base tree / view identity is the name (skippable)**

**"Make a fork follow the base tree's writes" is impossible today and has no entry point.** A fork's `node` rows carry no back-reference saying "which base-tree row this came from", and no change sequence; following would mean producing an increment on every base-tree create/rename/unlink, writing it into the fork, and then resolving conflicts — that is a whole new synchronization protocol. Three ready paths today: ① want a snapshot you can organize → fork, and when the base tree changes fork again (100k entries in **0.65s / 12 MB**), using blue-green renaming to preserve the fork-side tidying; ② want live following without an independent tree → a derived `.layout` (read-only, directories not reorganizable); ③ rebuild a fork on another machine → `view export` + `import --as-fork B` (§14.8.2), equally a one-shot snapshot. **The selection criterion is timing semantics**: freeze a copy decoupled from the base tree → fork; several read-only lenses over one live tree → derived.

**A view's identity is its name** (on SQLite the tree file's `<name>.db` — under `nested` it sits inside the base directory `meta/<base>/<name>/<name>.db`, under `flat` at the top level `meta/<name>/<name>.db`; on PG it is the schema name), and **there is no separate UUID**. The `fork B` inside a fork's `F.layout` is merely a name reference; mounting a fork reads **only its own tree's db** and never consults the base tree at runtime. Hence: ① if the base tree is renamed or moved at the file level, an existing fork **still mounts normally with unchanged content** (a self-contained snapshot); ② the supported way to change an outward name is **alias rotation** (`view alias --retire`), do not `mv meta/<base>/` by hand; ③ dependency guards work by name — as long as some definition references B, `view rm --name B --base` is refused; ④ the ledger counts objects independently of view names, and drift is fixed with `grovefs refs --meta-dir D rebuild`.

#### Selective grafting: load only the part you want, renaming as you go ( · view fork --empty · + · view graft · )

`fork` defaults to a **full snapshot**; when actually delivering a curated view what you usually want is **a small piece of the base view, renamed** (`data/4f2c-9a10.fits` → `M31_2025.fits`). Combining two actions does it, still **copying no bytes**: ① create an **empty fork** (CLI `view fork --empty`, MCP `fork_view` with `seed:false`) — producing only the root row of the fork's own tree (`meta/B/F/F.db` nested; `meta/F/F.db` flat), with definition and mount semantics identical to a full fork; ② use **grafting** (CLI `view graft --map PLAN|-`, MCP `graft_view` passing the same text as `map`) to graft the named entries into any directory of the target view, renaming each one.

**The target may be a fork or a bare base view** — one test decides it: **it must own a `node` table**. Derived lenses and pure aliases are merely someone else's display layer and are refused by role (verbatim messages in the table below). `--src` defaults to the base name recorded in the fork definition; when the target is a **base view** there is nothing to infer and `--src` is mandatory. The line shapes of the plan text are spelled out one by one (no TAB keeps the full relative path / a TAB renames / a trailing `#` counts as part of the filename, etc.) in the [end-to-end walkthrough](#end-to-end-walkthrough-reshaping-a-machine-named-mess-into-a-human-readable-directory-how-to-write-the-plan-text--three-ways-to-feed-it-in) "line shapes" table below.

```text
# 只有「整行以 # 开头」才是注释；行尾 # 不是注释(会被当成文件名的一部分!)
src/docs/2026/a.md	notes/A.md
src/docs/2026/readme.md	src/docs/2026/README.md
src/calib
src/data/4f2c.fits	by_target/M31.fits
```

**A real run (verbatim output)**: prepare a base view (`import` creating the `/src` prefix) and an empty fork, then graft once — a 4-line plan reports `13 entries (8 directories)`, because **the parent directories are created for you** (`/src`, `/src/docs`, `/src/docs/2026`, `/notes`, `/by_target`, plus the whole `calib` subtree = 8 directories; 5 files).

```bash
$ grovefs view --meta-dir /tmp/gv fork --name lab --base team --empty
forked view 'lab' from base 'team' as an EMPTY tree: root only, nothing copied
$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --map plan.tsv
grafted 13 entries (8 directories) from 'team' into 'lab' at /: 5 shared object(s), 0 skipped
$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --map plan.tsv     # 重跑同一份计划：无 --skip-existing 时首个冲突就整份回滚
error: 'A.md' already exists in the destination — rename it in the plan or pass --skip-existing
$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --map plan.tsv --skip-existing
grafted 0 entries (0 directories) from 'team' into 'lab' at /: 0 shared object(s), 5 skipped
```

```bash
# 目标是裸基视图：省略 --src 直接拒；显式 --src 就能反向接枝
$ printf 'src/docs/2026/b.md\n' | grovefs view graft --name team --map -
error: 'team' is a base view — pass --src to name the view its entries come from
$ printf 'notes/A.md\tfrom_lab/A.md\n' | grovefs view graft --name team --src lab --map -
grafted 2 entries (1 directory) from 'lab' into 'team' at /: 1 shared object(s), 0 skipped
note: the destination is a base view — content stays writable there; ...
```

| Case | The refusal verbatim |
| --- | --- |
| the destination name already exists (no `--skip-existing`) | `error: 'A.md' already exists in the destination — rename it in the plan or pass --skip-existing` |
| the destination view does not exist | `error: no tree for graft destination 'ghost' in /tmp/gv (local files) — create it first (…)` |
| the destination/source is a derived lens | `error: graft destination 'lens' is a derived lens: it renders another tree read-only and owns no nodes — use a base view or a fork` |
| the destination/source is a pure alias | `error: graft destination 'bias_pub' is an alias of 'team' — use 'team' (an alias has no tree of its own)` |
| the plan is empty (comments/blank lines only) | `error: empty graft plan — one '<src>' or '<src>TAB<dst>' line per entry (blank lines and '#' comments are ignored)` |
| the source path does not exist in the current source view | `error: 'src/docs/nope.md' does not exist in view 'team'` (the whole plan **writes not a single row**) |

**Rules**: paths are relative to each view's root, `..` is refused outright (a plan is data, it may not escape); **the whole plan is one transaction** — one bad row means no row lands. **Zero byte copies**: a grafted name points at the same object as in the source view, `refs.db` records one more holder, each side deletes its own names and only the last holder triggers reclamation ([the four-step measured ledger](#deleting-a-name-≠-deleting-bytes-forks-ledger-in-four-measured-steps-full-table)); names sharing an inode in the source still share one inode after grafting (the number itself is reallocated). **Can / cannot**: one `--src` per call (several sources mean several calls, each atomic); grafting cannot alter bytes (with a fork target content stays `EROFS`, and into a base view the base stays writable as usual); derived views and aliases may be neither source nor destination; both backends take the same route (PG across schemas, each finishing inside its own transaction); the treedb flavor **does not accept** grafting and reports "no source tree `<meta-dir>/meta/<B>/<B>.db` — a graft copies names out of a LOCAL SQLite view".

#### End-to-end walkthrough: reshaping a "machine-named" mess into a human-readable directory (how to write the plan text + three ways to feed it in)

The commonest use of grafting is not "copy as is" but **changing the shape**. Directories left by ingestion/uploads are typically **UUID filenames + date buckets + raw/calib mixed together**, while delivery demands **grouping by observed target with human-readable names** — the two **structures are entirely different**. A fork's "empty tree + graft" exists precisely for this: **not one byte copied**, it moves the named entries to new positions per a text plan, renames each, and creates the missing parents. Below is the full loop turning a messy `team` base view into a tidy delivery (output verbatim, from one real run).

| ① The starting machine-ingested shape (`team`) | ② The shape delivery wants (`lab`) |
| --- | --- |
| `/calib`<br>`/calib/bias.fits`<br>`/calib/darks/d001.fits`<br>`/calib/darks/d002.fits`<br>`/raw/2025-06/4f2c9a10-1111.fits # a UUID name`<br>`/raw/2025-06/7b1d3300-2222.fits # impossible to tell which target`<br>`/raw/2025-06/c0ffee00-3333.fits`<br>`/raw/a-notes.md`<br>`/README.txt` | `/images/M31_2025-06.fits # renamed + grouped by target`<br>`/images/M33_2025-06.fits`<br>`/images/NGC4565_2025-06.fits`<br>`/docs/NOTES.md # notes moved under docs/`<br>`/calib/… # the whole calibration subtree carried over`<br>`/README.txt # the top-level file stays at the root` |

**③ Three steps**: create an **empty fork** (root only; a full `fork` would copy the entire base tree, which a reshaping job does not need) → write the **plan text** → one **graft**. In the plan, `src` and `dst` are separated by a **TAB** (shown below as →, but the actual file contains TAB):

```text
# 步骤 1：建空 fork（--empty 只建根行，语义与普通 fork 完全一致）
$ grovefs --home $GV view --meta-dir $GV fork --name lab --base team --empty
forked view 'lab' from base 'team' as an EMPTY tree: root only, nothing copied

# 步骤 2：计划文本 plan.tsv（每行一条；下面是文件内容，分隔符是 TAB）
raw/2025-06/4f2c9a10-1111.fits	images/M31_2025-06.fits
raw/2025-06/7b1d3300-2222.fits	images/M33_2025-06.fits
raw/2025-06/c0ffee00-3333.fits	images/NGC4565_2025-06.fits
raw/a-notes.md	docs/NOTES.md
calib
README.txt

# 步骤 3：接枝——从文件读计划（--src 省略时自动取 fork 定义里的基名 team）
$ grovefs --home $GV view --meta-dir $GV graft --name lab --map plan.tsv
grafted 12 entries (4 directories) from 'team' into 'lab' at /: 8 shared object(s), 0 skipped
note: bytes were not copied — every grafted name holds the same object as its source; the object is freed only when no view names it anymore
note: content stays read-only in a fork (EROFS); re-running the same plan with --skip-existing merges into what is already there
```

**Checking the result**: mount `lab` and the new structure is already there, `cat` reads the content (the bytes are still the base view's single copy), and content writes still give `EROFS`. The report's `12 entries (4 directories)` = 5 renamed or top-level-kept files + the whole `calib` subtree (3 files + 2 directories) + the 2 parents synthesized for `images/` and `docs/` (8 files + 4 directories in total); `8 shared object(s)` is the object each of those 8 files references — not one byte copied.

```text
$ grovefs mount --view lab -m $GV/mnt/lab --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key &
$ find $GV/mnt/lab -mindepth 1 | sort          # 交付形状：与基视图完全不同
/calib
/calib/bias.fits
/calib/darks
/calib/darks/d001.fits
/calib/darks/d002.fits
/docs
/docs/NOTES.md
/images
/images/M31_2025-06.fits
/images/M33_2025-06.fits
/images/NGC4565_2025-06.fits
/README.txt
$ cat $GV/mnt/lab/images/M31_2025-06.fits       # 读：放行（指向基树同一对象）
fits-header-a
$ echo x > $GV/mnt/lab/images/new.fits          # 写内容：拒绝
bash: .../new.fits: Read-only file system
```

##### The plan text: every line shape spelled out (the complete answer to "how is this text defined")

A plan is plain text, **one entry per line**, and only the **first TAB** participates in splitting (so names may contain spaces); blank lines and lines starting with `#` are comments and ignored — but a **trailing `#` is not a comment**, it becomes part of the filename. All paths are **relative to their own view's root**, leading/trailing `/` and `.` may be omitted, `..` is refused outright, and the root itself cannot be an entry:

| Line shape | Where it lands | When to use it |
| --- | --- | --- |
| `src` (no TAB on the line) | the destination **keeps the same full relative path** (**not the basename**): a directory source brings **its whole subtree** as is; a file or symlink brings just itself | "I don't change this subtree's shape, carry the whole block over" — like `calib` above |
| `src dst` (with a TAB) | lands at `dst` (relative to the `--dest` prefix or the destination root); **renaming happens exactly by changing the basename**, `dst` may carry directories and missing parents are created automatically (0755) | "this file gets renamed and placed under `images/`" — the workhorse of reshaping |
| `src` (empty after the TAB / a trailing TAB) | equivalent to no TAB: an empty `dst` side falls back to `src` (no rename) | when hand-editing a plan and one line should not be renamed, just leave the right of the TAB empty |
| `dst` (empty before the TAB / a leading TAB) | **refused outright**: an empty left side = an empty source path, `line 1: empty path — the root itself cannot be grafted, name an entry inside it` | what you graft must be a named entry inside the root, never the root itself |
| a line starting `# …` / a blank line | ignored | to section the plan and annotate it; generator scripts can skip entries via comments |
| a trailing `… # x` | `# x` **counts as part of the filename** | a reminder: do not write "comments" at line end, they do not act as comments |

##### Feeding it in: three ways to hand the plan over (one parser, no second implementation)

| Way | Syntax | Fits |
| --- | --- | --- |
| **a plan file** | `graft --name lab --map plan.tsv` | a hand-written, reviewed, reusable tidying plan in an editor |
| **stdin / a pipe** | `graft --name lab --map -` (`--map -` reads stdin) | an external program **computing** the plan and piping it straight in with no intermediate file; the two examples below pick files with `find` and rename via a mapping table |
| **the MCP tool** | `graft_view {"name":"lab","map":"src\tdst\ncalib"}` (`map` takes **the plan text itself**, `\t`=TAB, `\n` splits lines) | on the agent side, **byte-identical implementation and wording** with the CLI ([§14.9](#149-agents-customizing-the-data-listing-the-mcp-interface-·-grovefs-mcp)) |

```bash
# A) 批量只挑文件、不改名：find 每行吐一个源路径（无 TAB → 保留相对路径原样搬）
$ (cd $GV/mnt/team && find raw -name '*.fits') | grovefs --home $GV view graft --name lab --map -
# B) 按映射表换名：rename-map.tsv 每行「旧名<TAB>新名」，边生成边从 stdin 喂
$ while IFS=$'	' read -r old new; do printf 'raw/2025-06/%s\timages/%s\n' "$old" "$new"; done < rename-map.tsv \
    | grovefs --home $GV view graft --name lab --map -
# C) MCP 入口传同样的文本（下面 \t 是 TAB、\n 是换行）
[graft_view] {"name":"lab","map":"raw/a-notes.md\tdocs/NOTES.md\ncalib"}
← grafted ... from 'team' into 'lab' at /: ...
```

##### Incremental tidying and idempotent re-runs ( · --dest · prefix + · --skip-existing · )

`--dest D` wraps every line's destination in an extra `D/` layer (it changes only "where", never the names); `--skip-existing` turns collisions from "refuse the whole plan" into "**merge existing directories, skip existing files**", so one tidying script can be run repeatedly, adding only the new entries — that is the incremental "scaffold today, add a few blocks tomorrow":

```bash
# 不带 --skip-existing 重跑同一份计划 → 首个冲突就整份回滚，一行不落
$ grovefs --home $GV view --meta-dir $GV graft --name lab --map plan.tsv
error: 'M31_2025-06.fits' already exists in the destination — rename it in the plan or pass --skip-existing
# 带 --skip-existing → 8 个已存在的都跳过，骨架保住，目录合并
$ grovefs --home $GV view --meta-dir $GV graft --name lab --map plan.tsv --skip-existing
grafted 0 entries (0 directories) from 'team' into 'lab' at /: 0 shared object(s), 8 skipped
# --dest 前缀：这一行落到 /staging/preview/small.fits（两行都吃 staging）
$ printf 'raw/2025-06/4f2c9a10-1111.fits\tpreview/small.fits\n' | grovefs --home $GV view graft --name lab --dest staging --map -
grafted 3 entries (2 directories) from 'team' into 'lab' at /staging: 1 shared object(s), 0 skipped
```

##### Shape recipes at a glance (copy and change one line)

| Effect wanted | How to write it in the plan |
| --- | --- |
| flatten (drop the date buckets in between) | `raw/2025-06/4f2c9a10-1111.fits images/M31_2025-06.fits` (simply omit `raw/…` in the `dst`) |
| UUID → human name (rename and group) | one `old full path  new full path` per line; generate in bulk from a mapping table + `--map -` |
| carry a whole subtree over unchanged | write only the directory as `src` (no TAB), e.g. `calib` — the subtree comes along keeping its relative paths |
| bin by type | one line each such as `src\tdocs/NOTES.md`, `src\timages/M31.fits`… one directory may gather from different sources |
| graft one object under several names | write the same `src` twice with different `dst` values (the ledger records more holders) |
| several source views | one `--src` per call; to merge several sources **call graft several times**, each atomic |
| the target is a bare base view (reverse graft / merging in) | give `--src source-view` explicitly (a base view has no definition and no inferable source, omitting it is refused); content then stays writable as usual |

> **Hard boundaries (listed above, closed here):** both source and destination must **own a `node` table** — only a fork or a bare base view qualifies, derived lenses and pure aliases are refused by role; grafting **moves names, never bytes**, so a fork target keeps `EROFS` for content; **the whole plan is one transaction**, and any bad row (a nonexistent path, an escaping `..`, an illegal name, a duplicate) means no row lands; **both backends work** (SQLite/PG each inside their own write transaction), while the **treedb flavor refuses** — the source tree is looked for in local SQLite, and failing that it reports "no source tree … — a graft copies names out of a LOCAL SQLite view". The verbatim refusal texts are in the guard table earlier in this section.

### 14.8.2 Single-view metadata export/import: moving machines, moving systems: · grovefs view export / import

GroveFS's metadata is **not bound to hardware**: `node` rows store only `data_ref` (the object key), and the object path `blocks/<two hex of FNV1a(key)%256>/<key>` is a pure function of the key; there are no absolute paths, device numbers, hostnames or host inodes, and GroveFS's own `ino` also lives in the DB. So moving a whole database to another machine works directly — provided **metadata and content bytes travel together**. For per-view, cross-machine, selective migration use `view export` / `view import`:

| Command | Parameter meaning | Effect |
| --- | --- | --- |
| `grovefs view --meta-dir D export --view V --out F [--force]` | D = the source storage root, V = a **physical base view or fork** name, F = the output file | writes a header (format/version/kind/the definition text/node and blob counts) + one node per line (id/inode/name/is_dir/data_ref/link_target/mode/uid/gid/the three timestamps); **contains no bytes**; exportable while mounted (a read-only snapshot); virtual names (aliases/derived) own no tree and are refused outright |
| `grovefs view --meta-dir D import --view V --in F [--replace] [--as-fork B]` | D = the destination storage root, V = the new base view name, F = the file exported above, B = a bare base view already existing on the destination machine | rebuilds the whole tree at `D/meta/V/V.db` (preserving id/inode/hardlinks/permissions/ownership/symlinks), then rebuilds the `refs.db` ledger; an existing tree requires `--replace`; `--as-fork B` additionally writes a `fork B` definition (restoring "structure writable, content EROFS") |

```bash
# 源机：挂载中也可，读到的是快照
$ grovefs view --meta-dir /data/src export --view team --out /tmp/team.jsonl
exported view 'team' metadata: 42 node(s), 37 blob reference(s) -> /tmp/team.jsonl
note: metadata only — copy the store's `blocks/` tree (the whole data root) as well
# 只拷内容字节
$ rsync -a -H /data/src/blocks/ /data/dst/blocks/
# 目标机：导入成新的基视图
$ grovefs view --meta-dir /data/dst import --view team --in /tmp/team.jsonl
imported BASE view 'team' from /tmp/team.jsonl: 42 node(s), 37 blob reference(s); cross-view ledger adjusted
$ grovefs mount --view team -m /mnt/team --manager 127.0.0.1:50055 --roster-key-file ~/roster.key   # 目标机上用 --meta-dir/--data-dir /data/dst 起两个服务再挂；硬链接仍是同一 inode，权限/时间原样
```

**Import is atomic**: it first builds a temporary tree at `D/meta/.V.import-<pid>-<time>`, and only after every row and check passes and the WAL is merged does it `rename` into `D/meta/V/V.db` — so a bad file, a dangling parent, a count mismatch or a failed `--replace` can never damage the existing tree. **Guards**: an existing output requires `--force`; an occupied definition slot at the destination needs `view rm` first; a header format/version mismatch, a root that is not a directory with `id=1`, a dangling parent, or header counts disagreeing with the body all refuse the whole job; `--as-fork` requires the base view to exist on the destination machine and to carry no definition itself.

**Cross-backend transfer: the same pair of commands, either direction (SQLite ⇄ PG, evidenced on both flavors by the `xfer` suite)** (no new tool): the JSONL exported from a SQLite tree is exactly the input a PG schema imports, and vice versa — `view --meta-store postgres://… import` **opens a schema by that name** in the database, while export writes a schema out as the same JSONL format.

```bash
# 源端：一棵 SQLite 树（挂载中也可导，读到的是快照）
$ grovefs view --meta-dir /data/sqlite-store export --view team --out /tmp/team.jsonl
# 内容字节另走：交给目标部署的对象存储
$ rsync -a -H /data/sqlite-store/blocks/ /data/cluster/blocks/
# 目标端：PG 部署导入即在库里开出 schema grovefs_v_<hex>，不必先 view create
$ grovefs view --meta-store postgres://grovefs:pw@10.0.0.9:5432/grovefs --meta-dir /data/cluster import --view team --in /tmp/team.jsonl
# 回滚方向：同一个 dump 反向搬回一棵 SQLite 树
$ grovefs view --meta-store postgres://grovefs:pw@10.0.0.9:5432/grovefs --meta-dir /data/cluster export --view team --out /tmp/team2.jsonl
$ grovefs view --meta-dir /data/sqlite-store import --view team_rolledback --in /tmp/team2.jsonl
```

**The round trip rewrites no rows**: after importing, dumping again from the same storage is **line-for-line identical** to the source dump (the `diff` test) — id/inode/hardlinks/mode/ownership/the three timestamps/symlink text are carried through as original values, not reallocated; on import both allocator watermarks are raised to the dump's maximum (PG via `setval`), so ids of nodes created after migration are strictly greater than the imported maximum and never collide; the cross-view byte ledger is updated in the same transaction as the import and as `--replace`, and a rejected dump has no effect at all. During the migration window **the source storage is not written**, the original tree stays in place, and rollback is simply this command pair run in reverse. **Zero-copy does not survive a move**: import's "the source file and the view share one inode" belongs to local storage only; after moving into a server, the view reads the deployment's own objects and edits on either side are invisible to each other (the `import` suite asserts this negatively rather than avoiding it). The PG flavor uses the same command pair: import is a single transaction DELETE→INSERT→verify→raise sequences→repair the ledger (a REPEATABLE READ snapshot for export); whole-database backups instead go through `pg_dump` (PG) / a cold `.db` copy (SQLite), which is whole-database, not per-view transfer.

**Topological constraints on migration** (data distribution, not hardware binding): with several disks the count and order of `--data-dir` must match (an equal-size clone replacing a disk in place does not affect placement — location is recomputed live as the key hash modulo the root count, and neither the list nor the object records a disk index; only adding/removing or reordering remaps; or merge into one root); a stripe `s<N>:` needs its N data-servers kept (only a count mismatch is refused; with `--member-id` configured order is irrelevant but the set is immutable) — **changing machines or IPs is not itself a constraint**: stripe members are addressed by list **index** (`i % N`), so replacing that one entry in `-o data=` is recognized automatically, existing objects need no rebalance, details in §13.1; an ordering mismatch is not reported, you just get missing files; copying a whole directory carries the HA `epoch` along, so the old primary must be stopped first (`export/import` and `fork` deliberately do not copy `ctrl`/`locks`); on PG use `pg_dump`/logical replication; `view export/import` works on both flavors (a SQLite tree / a PG schema, previous paragraph); a cold copy of a running SQLite (WAL) database must not be a raw copy — stop writes or use `.backup`/`VACUUM INTO`. **Several base views**: create as many as you like (`view create --view A`), each with its own `meta/A/A.db`, trees/bytes/permissions/deletion mutually independent, all listed by `view list`; migration can proceed per view and keys can be bound per view. Regression: the `migrate` suite's 74 assertions (export while mounted / host independence / virtual-name and overwrite guards / imports across absolute paths / hardlink and permission fidelity / atomic replacement / refusal of corrupt input / `--as-fork` ledger sharing / multi-base-view independence).

**How to confirm nothing was missed after copying**: objects are append-only files under `blocks/<2hex>/<key>` whose keys are UUIDs (**not content hashes, and no content dedup**), so a copy has nothing to recompute, but there is also no "hash mismatch found automatically" layer — missed files must be compared deliberately. ① **Count comparison**: the number of keys referenced by the tree (`sqlite3 D/meta/team/team.db 'SELECT COUNT(DISTINCT data_ref) FROM node WHERE data_ref IS NOT NULL;'`) against the `matched` figure in `grovefs gc --meta-dir D --data-dir R` — **`matched` below `refs` means missing objects** (the classic symptom of a missed copy, or of a wrong `--data-dir` list); ② **spot-check a placement**: take one `data_ref`, compute its bucket with §13.1's pure function, and confirm the file is there; ③ use `rsync -a` to preserve mtime: `gc --older-than` judges an object's "new-object grace" by mtime, and having every timestamp read "just now" only makes reclamation conservative (nothing wrongly deleted, but the criterion is falsified); storage that ever used `import` requires `-H` (imported objects are hardlinks to source files, and breaking the link doubles the bytes).

**Measured at scale** (cluster flavor: `meta-server` + `data-server` on loopback, default IO, reproducible with `bash .build-bin/perf_migrate_scale.sh`): migrating a view of 5,052 nodes holding 5,000 objects — `export` takes **0.07s** and produces 1,161,499 B of JSONL (**1.10×** the view database's 1,056,768 B, about 230 B per node), while the byte half, `rsync -a -H blocks/`, lands in 0.1s; `import` into a storage root at a different absolute path takes **0.53s** (including the cross-view ledger rebuild); after starting the service and mounting, enumerating the 5,000 files takes **0.22s**, content byte-identical with permissions and ownership preserved (`664 uid=1005`). Registering this same batch of files into the source view originally (zero-copy import) cost **1.2s** — per-object storage overhead is entirely absent from the export/import path. **Migration cost is set by the size of the namespace, not by the volume of data.**

### 14.8.3 Deleting a whole base view, bytes included: · grovefs view rm --base

One command removes a **physical base view** from end to end — the metadata tree disappears, the cross-view ledger is rebuilt, and **every content byte no longer held by any other view is reclaimed from `blocks/`**. Derived views, aliases and forks are only reshapes or renames, so their `view rm` (without `--base`) deletes just the definition and never touches data; the base view is the only kind that actually GCs. `--base` says "I am letting go of this tree's bytes as well" out loud, which is what prevents an accidental deletion:

| Command | Effect |
| --- | --- |
| `grovefs view --meta-dir D rm --name V --base [--data-dir R]` | deletes `D/meta/V/V.db` (+WAL/SHM) → `refs rebuild` recomputes the holders → `backend.remove` runs on each blob in V's tree **held by no other view**; `--data-dir` points at the root that actually stores `blocks/` (defaults to the metadata root `D`, the same convention as `import --data-dir`, for deployments where meta-server and data-server are separate); the report honestly gives freed/held/not-found/failed counts |

```bash
# 先 umount 该名的所有挂载，再删整棵基视图（无其他视图共享时字节全回收）
$ grovefs view --meta-dir .home rm --name alice --base
removed base view 'alice': 2 node(s) gone, 2 blob reference(s) dropped, 2 object(s) freed from .home/blocks, 0 still held by other views
# 字节在远端 data-server 的根上时，用 --data-dir 指明那个（离线的）数据根
$ grovefs view --meta-dir metaA rm --name rview --base --data-dir dataA
removed base view 'rview': … 1 object(s) freed from dataA/blocks, …
```

**Four guards** (any one that hits refuses, and the tree is not touched at all): ① the name is governed by a definition (it is the definition slot of a derived view/alias/fork) — run `view rm` without `--base` first to remove the definition; ② some alias/lens/fork **definition** still resolves through this base (deleting the base would leave that mount dangling), reporting `view 'lens1' is governed by a definition over base 'alice' — remove it first`; ③ this machine's `/proc/mounts` shows a live `grovefs:<V>` mount, reporting `view 'alice' is mounted here at … — unmount it first` (mounts from **other machines** against the same meta-server are invisible here and must be stopped by yourself); ④ **the PG flavor takes the very same command** (`view --meta-store postgres://… rm --base`): the base tree is a schema, and `remove_view` decrements `grovefs_refs.holders` key by key **inside one transaction** (a row is deleted once it reaches zero) and then runs `DROP SCHEMA … CASCADE`, reclaiming bytes according to `unbooked_refs` after the commit. Dropping the schema by hand around the CLI leaves ledger rows that `refs rebuild` can put back in place, but the ref list vanished with the schema, so those bytes have no record left to reclaim them (§13.3).

**Why the PG flavor can finish in one command**: PostgreSQL's DDL is transactional, so "unbook the ledger + delete the tree" commits as one unit and a crash can never land in "the tree is gone but the ledger still says otherwise"; SQLite cannot do that, which is why there the recipe is two steps, "delete the db, then `refs rebuild`". The e2e test is `.bneck/pg_view_teardown.sh` (**44 assertions**, a real FUSE mount + a real data-server + a real PG: after writes, schema/ledger/bytes are reconciled three ways → transactional deletion → a second deletion refused → both directions of `refs rebuild` after an out-of-band drop → the residue is exactly the part that cannot be reclaimed), plus the self-cleanup at the end of `test_pg.sh`/`test_pg_parallel.sh`.

**Released only when the last namer dies**: a fork's blob references come from the base view's own keys, so the ledger's hold is >1, and when the base is deleted not one byte still named by a fork **may move** (verified through a fresh mount taken via the fork); bytes are truly reclaimed only once the base and every dependent definition are gone and no holder remains in the ledger. Striped keys `s<N>:<stripe>:<uuid>` live on data-servers and cannot be reclaimed from an ordinary local root — they are honestly counted as failed and skipped, never half-deleted. **MCP boundary**: `remove_view` is control-plane only (equivalent to `view rm` without `--base`); **deleting a whole base view goes through the CLI only** — the interface never touches data bytes. Regression: the `viewrm` suite, 42 assertions (planting the tree / the mount guard / the multiple guards / shared bytes surviving the deletion / reclamation after the last namer dies / the separated root via `--data-dir` / the empty-tree semantics of a remount after deletion).

**What happens if you `rm meta/<V>/<V>.db` by hand, around the CLI** (the only path that can make "the base is gone, its dependents remain" true): the guards live in the command, not in the filesystem, so a hard delete leaves **dangling references** rather than corruption — ① the forks that depend on it **mount and work exactly as before**: resolving a fork consults only its own tree (a fork is refused only when its own tree is missing, reporting `fork view 'X' has no tree … removed out-of-band?`), and `view list` still shows `fork 'lab' of base 'team'`, only that base name no longer has a tree; ② operations that need the base tree **fail explicitly**: `view graft` without `--src` takes the base name from the definition and reports `no tree for graft source 'team' … create it first` (passing `--src` explicitly lets it continue); ③ **bytes are never deleted by mistake**: an object still named by a fork is not an orphan, but keys **owned only by that dead tree** are over-counted by the ledger (no unlink ever decremented their hold) — once `refs rebuild` recomputes from the trees that still exist they become reclaimable orphans (`gc --apply`, §16.8); ④ `view rm` still works normally afterwards (removing a fork does not depend on the base: delete the definition first → delete its own db → rebuild the ledger). In one sentence: the price of a hard delete is "dangling references + one `refs rebuild`"; to finish cleanly including the bytes, follow the reverse order of `view rm --base` (remove the dependent definitions first, then the base).

### 14.9 Agents customizing the data listing: the MCP interface: · grovefs mcp

On the treedb flavor (built with `--features treedb`), `grovefs mcp --meta-store treedb://…` works directly: the definition plane and the key plane can use the local control directory, or be pointed at a shared PG with `--control-plane postgres://…`; for a shape-4 deployment whose trees are spread over a meta-server ring of multiple SQLite nodes, attach to any ring member's control port with `--control-server host:port --api-key …` and govern the whole ring. Per-tool boundaries and worked examples for all six shapes are in `docs/mcp_treedb.md`.

The view governance of §14.6/§14.8/§14.8.1 is simultaneously a set of **MCP (Model Context Protocol) tools**: `grovefs mcp` speaks newline-delimited JSON-RPC 2.0 on stdio, any MCP client (Claude Desktop, an IDE agent, …) spawns it as a subprocess, and the agent can then **customize the shape of the data listing through the interface** — query views, **explore the directory listing a view really renders and write rules keyed by absolute display paths** (`list_view_tree` renders through the published lens and can also preview a not-yet-published rule set without touching disk), publish read-only derived lenses with **inline rule text**, rotate public names, delete definitions, and **walk an entire definition through all the governance guards as a pre-publish dry run** (`validate_definition`, nothing written); rules travel as text, so the agent **never has to touch a file**. The ten tools share **the very same library functions** as the `grovefs view` subcommands (`grovefs::mcp`): one contract, two entry points, with validation, refusal wording and on-disk actions byte-identical.

| Tool | Parameters | Effect (same validation and same wording as the CLI) |
| --- | --- | --- |
| `list_views` | optional `db_path` | structured JSON: the physical view list (bare base views without a definition included) + the governed definitions (name/kind(derived\|alias\|fork)/real_view/rule counts), so an agent can act directly; equivalent to `grovefs view list` |
| `define_derived_view` | `name`/`base`/`rules` (inline text) | writes into the base view's directory, `<meta-dir>/meta/<base>/<name>.layout` (nested by default; flat is `<meta-dir>/meta/views/<name>.layout`), equivalent to `grovefs view define`; `mount --view name` immediately gets the read-only shape |
| `alias_view` | `name`/`real`/optional `retire` | publishes a pure public name, or a gapless rotation with `--retire`; equivalent to `grovefs view alias` (whole tree writable, the real name refused for mounting) |
| `fork_view` | `name`/`base`/optional `seed` | copies the base view's directory entry into an independent metadata tree (structure writable, content `EROFS`, bytes shared), equivalent to `grovefs view fork`; `seed:false` creates just an empty root (`view fork --empty`), and the chosen subset is then loaded in with `graft_view` |
| `graft_view` | `name`/`map`; optional `src`/`dest`/`skip_existing` | **grafting**: according to the plan text (one `<src>` or `<src>[TAB]<dst>` line per entry, a directory source bringing its whole subtree) it grafts entries of another view into any directory of the target view (a base view or a fork), renaming entry by entry; missing directories are created, everything that fits in one transaction goes through as a single transaction for the whole plan, and no bytes are copied (the ledger records one more holder); `src` defaults to the base name in the fork's definition |
| `remove_view` | `name` | removes the definition (data untouched; for a fork it also removes its own metadata tree and rebuilds the ledger), equivalent to `grovefs view rm` |
| `preview_rules` | `rules` (inline text) | dry-run validation of the four-verb rules, **nothing written** — an illegal verb is caught before it can land |
| `validate_definition` | `name`/`base`/`rules` | **pre-publish dry run**: walks the whole definition through every governance guard of `define_derived_view` (illegal name, name identical to its base, shadowing a physical db, overwriting a pure alias, rule syntax); on refusal it returns wording byte-identical to a real publish, on acceptance a JSON verdict (`accepted`/counts/`would_replace_existing_definition`/`base_view_db_present`), and it **never writes** |
| `list_view_tree` | `view` or `base`+`rules`; optional `path`/`depth`/`max`/`db_path` | **read-only exploration**: opens the local `<meta-dir>/meta/<view>/<view>.db` read-only and renders the real directory listing through the same `LayoutMeta` lens used when mounting (no mount, no object bytes read), returning JSON with absolute display paths; `base`+`rules` can also preview a not-yet-published shape without writing; `path`/`depth`/`max` narrow the traversal of a large tree. Trees on remote/PG backends are not traversed here; the `size` in the reply is a metadata field rather than a byte count (directories `4096`, files `0`, symlinks the length of the target) — mount and `stat` for real bytes |
| `get_view` | `name` | reads back the raw `definition` text and rule counts of a **single** definition, for read–modify–write iteration; an unknown name errors rather than staying silent |

The same governance is exposed a second time through the rest of MCP's usual method surface, reusing **exactly the same renderers**: **resources** (`resources/list`/`resources/templates/list`/`resources/read` hand views and the manual in as attachable context — `grovefs://guide` returns the sectioned operations manual as is, `grovefs://views` returns the same snapshot as `list_views`, plus `grovefs://view/<name>/definition` and `/tree`; the tree template carries the query parameters `{?path,depth,max}` with the same meaning as `list_view_tree`'s arguments, so a large tree can be attached one subtree at a time and still reports `truncated:true` when a bound cut it short); **prompts** (`prompts/list`/`prompts/get`, two playbooks: `reshape-view` taking `base`/`goal`, `rotate-alias` taking `real`/`new`/`old`); **completion** (`completion/complete` is role-aware via `ref`: `reshape-view.base`/`rotate-alias.real` offer only physical views, `rotate-alias.new`/`old` offer only aliases, everything else offers all view names); **logging** (`logging/setLevel` sets a threshold and then pushes `notifications/message` by severity, with `data` carrying the method and the object acted on, e.g. `tools/call list_views ok`). **Tool metadata**: every tool carries a `title` and `annotations` (`readOnlyHint` marks out the five purely read tools `list_views`/`preview_rules`/`validate_definition`/`list_view_tree`/`get_view`, `destructiveHint` only `alias_view`/`remove_view`, and clients decide whether they may auto-approve from that), the four tools that answer in JSON carry an `outputSchema` and also return `structuredContent`, so clients no longer need to peel `content[0].text`; the `instructions` of `initialize` are laid out in seven sections (Discover/Reshape/Curate/Validate before publishing/Golden order/Beyond tools/Mechanics) and an agent only has to follow them.

```text
# 客户端配置一行(mcpServers)，重启客户端即生效——无需任何注册/发现步骤：
#   "grovefs": { "command": "grovefs", "args": ["mcp", "--meta-dir", "$BASE"] }
# PG 后端把 --meta-dir $BASE 换为 --meta-store <与服务端同一个 URI>（注册表随后端，§14.9.1）
$ grovefs mcp --meta-dir $BASE     # 客户端实际这样拉起：stdin 进帧、stdout 出帧
# 智能体侧 tools/call 的入参与回显(工具结果文本原样呈现)：
[list_views]  {} # 起始只有物理视图
{"db_path":"$BASE","defined":[],"physical":["team"]}
[preview_rules] "rules":"bog /x"         # 先发后落：非法动词被拒
bad layout rules: line 1: unknown layout verb 'bog'
[define_derived_view] {"name":"lens_release","base":"team","rules":"hide /photos/private"}
defined derived view 'lens_release' over base 'team': 1 hide, 0 only, 0 reloc rule(s)
note: mounts of 'lens_release' are read-only (virtual shape) — write to base view 'team'
# 用户侧直接挂智能体定的名(无 --layout、无本地文件)：
$ grovefs mount --view lens_release -m /mnt/rel --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key &
derived view 'lens_release' over base 'team': read-only lens
note: derived (virtual) views mount read-only — write to base view 'team'
$ ls /mnt/rel
docs  photos
[define_derived_view] {"name":"release","base":"team",...}   # 名没带 lens_ 前缀
isError → invalid derived view name 'release' — derived (lens) views are named 'lens_<name>' so the definition file states its kind and family (try 'lens_release')    # 与 CLI 逐字节同文案；前缀守卫过后才轮到 name == base 等其余守卫
```

**Control plane only**: no mounting, no reading or writing data; by default the caller able to start this process is trusted, and when several callers must be served `grovefs mcp --require-api-key` optionally puts an API key gate on the interface (see below). **Semantics**: all governance guards still apply (derived mounts are read-only, the real name is refused for mounting while an alias is live, `--retire` writes before deleting; hot re-reading of a changed definition **happens only at the `meta-server` entry point**, a local `--home` mount resolves it once at mount time). **Protocol**: governance failures come back inside the result (`isError: true` + the CLI's original text, visible to the agent without crashing it), and only protocol-level errors use a JSON-RPC error; notifications (no id) are never answered; a malformed frame gets `-32700` and the session keeps serving. **Negotiation**: `protocolVersion` takes the intersection over `2025-06-18`/`2025-03-26`/`2024-11-05`, and an unrecognized version is answered with `2025-06-18` rather than echoed back verbatim; `arguments` also accepts a JSON string; a missing-parameter error appends `(tool 'x' requires: …)` and a mistyped tool name appends `did you mean '…'?` plus the full `available:` list, so one retry self-corrects. **Exploration**: `list_view_tree`/`get_view` are pure metadata reads, `validate_definition` is a pre-publish dry run that never writes. Regression: the `mcp` suite, 78 assertions (handshake and protocol negotiation / the ten tools' metadata / reshaping / dry runs / graft refusals / resources and `guide`·`views`·tree drill-down / role-aware completion / error suggestions / byte-identical wording with the CLI). The wiring manual ships in `skills/grovefs-mcp/` (`SKILL.md` workflows · `reference.md` method surface · `examples.md` real echoes, plus the zero-dependency `mcp_call.py` client and a `smoke.sh` self-check).

### 14.9.1 Putting a lock on the interface and on the mounts: API key authentication, scope partitioning and call auditing ( · grovefs apikey · )

One service often faces **several different callers** — an agent fronts a `grovefs mcp`, several client machines mount the same `meta-server` over the LAN — and then revocable credentials with attribution auditing are needed. `grovefs apikey` mints API keys (**authentication only ever consults the SHA-256 digest**; the plaintext is echoed at `create`/`rotate` time and the database keeps a **reversible ciphertext copy** — getting hold of `api_keys.db` alone still yields no usable credential; but conversely, `api_keys.db` leaked together with that separate store key means every credential is leaked), and tags each key with a **scope** and an **owner**: `--for mcp` (opens only the governance interface), `--for mount` (opens only `--require-api-key` meta/data servers), `--for admin` (opens only the governance port `meta-server --control-listen`, while also allowing mount+mcp — the account credential that stands in for the database password, see [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)), `--for any` (**the default**, mount+mcp only; `any` is never promoted to `admin`, and rows whose scope is unrecorded or unparseable authenticate at this tier). `--owner <account>` assigns the key to a person or service (one account may hold several keys, and rotation within an account plus per-device revocation depend on it; required with `--for admin`). The two entry points share one registry (SQLite deployment: `<meta-dir>/meta/_control/api_keys.db`; PG deployment: `grovefs_control.api_keys`), isolated by scope: a mount credential cannot be replayed against the governance API, and an agent key cannot open the data plane either.

#### The two access dimensions of a mount key

A mount key may additionally carry **two access-control dimensions**: `--view V` **binds the credential to a single physical view** V (opening another view is refused with `E_AUTH` at the handshake; omitting it makes the key system-level and able to open any view); `--ro` marks it **read-only** (server-side the meta plane refuses every write-intending op with `E_NOTPERM`, the data plane refuses content writes with `EROFS`, and the `M_OPEN` reply tells the client to mount read-only).

#### Three entry points: governance plane / mount plane / audit plane

**Governance plane**: `grovefs mcp --require-api-key` gates every **method that reads or writes governance state** — `tools/list`, `tools/call`, `resources/list`, `resources/templates/list`, `resources/read`, `completion/complete` (`initialize` / `ping` / `prompts/*` / `logging/*` stay always open so a client can complete its handshake and present the key). **Mount plane**: `meta-server --require-api-key` gates `M_OPEN` and `data-server --require-api-key` gates `OP_OPEN` (`--meta-dir` points at the metadata root, defaulting to the first `--data-dir`); clients present the credential as `mount --api-key <ID:SECRET>` (or export `GROVEFS_API_KEY` so the secret never enters argv).

**Audit plane**: every `tools/call`, every `resources/read` and every mount connection (refusals included) is appended to one table (time, key, plane `method`, tool `tool`, outcome, detail), read back with `grovefs apikey calls`. This table **does not grow to the horizon on its own**: one row per governance call, per MCP tool call and per mount handshake, so a deployment that lives in the console accumulates it even when nobody reads it — `meta-server --audit-retention 90d` (must be paired with `--control-listen`; a background pass scans on a window of 1/24, clamped into 5min..1h, and **scans once at startup before sleeping**; with the control port open there is always a window — omitting the flag means 90d, `never` is what keeps everything) or manually `grovefs apikey purge --before 90d [--dry-run]`; changing the window and purging are both SUPERUSER verbs on the governance port, and the console's **Audit page** carries a retention-window panel — a superuser can change the window in the page (`audit.retention.set`, no restart) and clean up immediately with one click (`apikey purge`, with a dry-run preview first), while the ordinary accounts recorded by this table do not see those controls (§14.9.2). Revocation only marks the row revoked (historical calls keep their attribution), a revoked key fails authentication immediately **and established mounts are sealed off as well**. Control-plane state follows the metadata backend: SQLite deployments write `api_keys.db`, PG deployments put it in `grovefs_control` together with the view definitions (`grovefs apikey`/`mcp` accept `--meta-store` or the `GROVEFS_META_STORE` environment variable with the same URI).

#### The nine subcommands

Nine subcommands: `create --label L [--for any|mcp|mount|admin] [--owner ACCOUNT] [--view V] [--ro] [--note TEXT] [--ttl DUR]` (`--note` is a stored remark capped at 500 characters — over the cap it is refused rather than truncated; `--ttl` accepts only the `s|m|h|d` suffixes and `never`, the server computes `expires_at` from it, and a typo is never quietly widened) / `list [--view V] [--label SUB] [--owner SUB] [--scope S] [--note SUB]` (columns `id / key / owner / label / scope / view / rw / created / last_used / expires ∣ revoked ∣ note`, where `key` is the stored **first-4…last-4 fingerprint**, not the ciphertext; expired rows are prefixed `EXPIRED` but still listed (audit attribution is not lost); with `--view` only keys that can open that view are listed, and a pure alias also matches a key bound to the real name; `--label/--owner/--note` are case-insensitive substrings, `--scope` is an exact tier `any|mcp|mount|admin`, and the five conditions point the same way and stack) / `revoke --id ID` (accepts an exact id or a unique prefix) / `rotate --id ID` (recasts the secret for **the same id**: id, label, scope, view binding, owner and all historical audit are kept, only the `secret_hash` column changes and `secret_hint` is recomputed, the new plaintext is printed once more and the ciphertext copy in the database is updated with it — while for rows **with no copy in the database** (no usable store key at minting time) rotate remains the only correct answer to "the secret is lost" (the plaintext itself is never stored, what is stored is always the ciphertext); revoked ids refuse rotation, revoke is a terminal state) / `secret --id ID` (reads back that `id:secret` line which `create`/`rotate` printed. The `secret_enc` column holds an `sbx1.<nonce>.<ct>.<mac>` envelope (HMAC-CTR, encrypt-then-MAC, zero new dependencies), and opening it needs the wrap material: the `GROVEFS_STORE_KEY` environment variable (64 hex) takes precedence, otherwise `<meta-dir>/meta/_control/store.key` (created atomically with 0600 `create_new` when the first key is minted; whoever loses the race reads the winner's file). The four outcomes each speak their own piece: copy present and material present → the credential is printed; that row never stored a copy → *never stored* (rotate is the only way); the copy exists but the material changed → *unopenable* (a failing MAC refuses, it does not guess); copy and digest disagree → *stale* and refused (a string the authentication path would not accept is never handed over). Keys minted without wrap material simply write no copy at all, **never degrading to plaintext**. A read taken through `--control-server` or the console logs an `apikey.secret` row in the server-side audit with `key=<id>`; **the one read that opens the database file directly locally books nothing** — a process able to open that file could already see the whole file) / `set-ro --id ID [--rw|--ro]` (flips the read-only flag of an active key in place: the default and `--ro` set read-only, `--rw` restores read-write; only write permission changes, neither liveness nor authentication, established mounts pick it up hot within ≤1s with no reconnect; revoked ids refuse the flip) / `update --id ID [--note TEXT] [--ttl DUR]` (changes only those two ledger entries, the remark and the term: id/binding/attribution/audit are untouched; `--note ""` clears the remark, `--ttl never` clears the term; giving neither flag is refused outright rather than spinning; **it is also the only recovery path for an expired key**: giving an already-expired key a new term makes it authenticate again; revoked ids refuse the update — revocation is terminal) / `calls --limit N` (default 20, newest first) and `purge --before DUR [--dry-run]` (deletes the audit rows older than that window and reports how many rows were deleted, reporting that number together with "how many rows there were when the deletion started"; `--dry-run` only counts and deletes nothing, which is the question to ask before destroying history). This table does not grow to the horizon on its own: with `--control-listen` open there is a 90d window by default, change the window with `meta-server --audit-retention 90d` (requires `--control-listen`), and only saying `never` out loud keeps everything; changing the window and purging are both SUPERUSER verbs on the governance port, and the console's **Audit page** provides setting the window and immediate cleanup (a dry-run preview going first). Clients that cannot customize their handshake can have the operator export `GROVEFS_MCP_API_KEY='<id>:<secret>'` to **pre-authenticate the whole governance service process** (the mount-side counterpart is `GROVEFS_API_KEY`).

#### Honest boundaries and regressions

Honest boundaries: this key authenticates **the caller at the door** — it decides whether a given caller may (or may not) issue governance write commands and may (or may not) open a given view tree, and it attributes every admission to a specific key, but it changes nothing about governance semantics themselves; the view-binding and read-only dimensions are enforced op by op server-side (§11.1), and read-only↔read-write can be flipped in place with `set-ro`, hot-effective within a ≤1s revalidation tick (no re-mint, no reconnect); revalidation of live connections is **op-driven** (a lookup happens only when there is traffic), so the sealing boundary is "the first server round trip after revocation"; `--token` and `--require-api-key` may coexist and both gates must be passed. With `--require-api-key` off, service behavior is exactly as if there were no gate at all (auditing still happens). The boundary of the copy layer must be spelled out too: it changes "who can get the plaintext back after minting" from **the person who remembers it** to **whoever can reach the store key** — the digest remains the sole authentication authority (`secret` recomputes the digest from the plaintext it read back at the end and compares it, refusing immediately on mismatch), but an attacker holding the registry database plus the wrap material no longer needs any collision. That copy is therefore an **operational convenience**, not a new security boundary: under the default layout `store.key` and `api_keys.db` live together in `<meta-dir>/meta/`, so one cold copy of `meta/` grabs both (the only way around this is to keep the material outside the database: use the `GROVEFS_STORE_KEY` environment variable, which takes precedence over the file and is not carried off by a `meta/` backup). Conversely, backing up only `api_keys.db` while losing the material leaves the copy forever unopenable — those rows stay *unopenable*. Regression: the `apikey` suite, 61 assertions (minting/listing/no plaintext on disk but an `sbx1` envelope and a 0600 `store.key`/`secret` read-back byte-identical to what `create` printed, unknown id refused, read-back following the new secret after rotate/refused without a key/call attribution/revocation taking effect immediately with the row kept/env pre-authentication/the no-gate-by-default regression/`set-ro` flipping in place/short form 16+32 hex/long-form keys authenticating just the same/`rotate` keeping the id and swapping the secret so the old secret no longer authenticates/`list --label·--scope` filtering/`--note·--ttl` stored and echoed/the key column showing only a fingerprint with no plaintext on disk/`list --note` substring filtering/`update` changing the remark and the term (`--ttl never` clearing the term, no flag refused)/expired rows marked `EXPIRED` and the gate refusing with `-32001`/the same key revived with a new `--ttl`/revoked ids refusing `update`) and the `mountkey` suite, 76 assertions (scope minting and typo refusal/six classes of refusal reason entering the protocol/no secret leaking into argv/connection audit down to a specific key/bidirectional scope isolation/revocation sealing live mounts with no dirty endpoint/token and key gates AND'ed/view-bound keys refused across views/read-only keys enforced server-side with writes refused/`set-ro` flipping rw↔ro on the same live mount with no reconnect). The echoes below come from a real run:

```text
$ grovefs apikey --meta-dir $BASE create --label laptop-alice --for mount   # 铸造,回显全文并在库里留一份可逆副本
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id 3fed9a02db704c3d` reads it back):
  id:    3fed9a02db704c3d
  owner: <none>
  label: laptop-alice
  scope: mount
  view:  <any>
  rw:    rw (read-write)
  expires: never (set one with --ttl, or `apikey update --ttl`)
  key:   3fed9a02db704c3d:9f126bb5f3414955b17089ed89dee714   # 16 hex id + 32 hex secret = 49 字符
# 事后要再用它：从库里读回同一条凭据（本地直读不记审计，经 --control-server 的读才落 apikey.secret）
$ grovefs apikey --meta-dir $BASE secret --id 3fed
apikey secret — the stored copy of this credential:
  id:    3fed9a02db704c3d
  …
  key:   3fed9a02db704c3d:9f126bb5f3414955b17089ed89dee714   # 逐字节等于 create 当时打印的那一条
$ grovefs apikey --meta-dir $BASE create --label nightly --for mount --note "staging box, hand over end of March" --ttl 30d
  …
  note:  staging box, hand over end of March
  expires: 2026-12-18T14:52:10.242021918+00:00   # 期限由服务端算并回显，存的就是比的那一个
$ grovefs apikey --meta-dir $BASE list   # key 列是指纹，不是密文
#   id                 key          owner            label            scope   view         rw   created                   last_used                 expires / revoked / note
1   3dfd73c7b4684edc   0609…a89e    -                nightly          mount   <any>        rw   2026-11-18T14:52:10.242127448+00:00  -   expires 2026-12-18T14:52:10.242021918+00:00 | note: staging box, hand over end of March
2   3fed9a02db704c3d   9f12…e714    -                laptop-alice     mount   <any>        rw   2026-11-18T14:52:10.190396303+00:00  -   never
$ grovefs apikey --meta-dir $BASE update --id 3dfd --note "handed to ops" --ttl never   # 只动台账两列
apikey updated: id='3dfd73c7b4684edc' (label 'nightly')
  note:    handed to ops
  expires: never
$ grovefs apikey --meta-dir $BASE update --id 3dfd --ttl "3 weeks"   # 期限拼错不静默改成「永不过期」
error: bad ttl '3 weeks': expected a count and a unit, like 45m, 24h or 7d
$ grovefs apikey --meta-dir $BASE create --label x --for both   # 打错一个词不静默放宽权限
error: unknown api key scope 'both' (expected any|mcp|mount|admin)
$ grovefs meta-server --meta-dir $BASE --listen 0.0.0.0:50110 --require-api-key
meta-server: api-key auth REQUIRED (present `mount --api-key`, minted by `grovefs apikey create --for mount|any`); a revoke closes live mounts on their next op
# 拒因逐字节随握手回传(不只是一个错误码):
$ grovefs mount --view alice -m /mnt/a --manager ... --roster-key-file ...                    # 不带 key
error: no api key presented: this server requires one (pass `mount --api-key ID:SECRET` or export GROVEFS_API_KEY; mint with `grovefs apikey create --for mount`)
$ grovefs mount --view alice -m /mnt/a --manager ... --roster-key-file ... --api-key "$MCP_KEY"  # 拿治理 key 来挂
error: authentication failed: this api key is scoped to 'mcp', not 'mount'
$ grovefs apikey --meta-dir $BASE calls --limit 6   # 挂载连接与治理调用同表审计
ts                            key_id                              method  tool    ok  detail
...                           aac1f51a0d5641dd                      meta    M_OPEN  yes  view='alice' uid=1005
...                           aac1f51a0d5641dd                      data    OP_OPEN yes
...                           -                                     meta    M_OPEN  no   view='alice': authentication failed: this api key is scoped to 'mcp', not 'mount'
$ grovefs apikey --meta-dir $BASE revoke --id aac1f51a0d5641dd   # 撤销(行保留供历史归属)
apikey: revoked id='aac1f51a0d5641dd' (label 'laptop-alice'); it can no longer authenticate, past calls keep attribution
  a LIVE mount presenting this key is refused on its next op (within the 1s re-check window) and unmounts itself;
  a `grovefs mcp` session in flight keeps its identity until it reconnects.
# 封停活挂载实测(无需运维介入):
$ printf 'late' > /mnt/a/new.txt
bash: /mnt/a/new.txt: 权限不够                          # EACCES,携服务端拒因
$ cat /mnt/a/grovefs-mount.log
grovefs: access refused by the server (authentication failed: this api key has been revoked) — unmounting this view
received termination signal, unmounting cleanly...
unmounted view 'alice' at /mnt/a                        # 然后 ls /mnt/a 是干净目录,不是 stale endpoint
# secret 丢了不换身份：rotate 重铸同一 id 的 secret（绑定/归属/审计全留）
$ grovefs apikey --meta-dir $BASE rotate --id 3c7412   # 前缀解析与 revoke 同形
apikey rotated (the new credential's copy is stored — `grovefs apikey secret --id 3c74121c7d9a42fe` reads it back):
  id:    3c74121c7d9a42fe
  owner: <none>
  label: agentD
  scope: any
  view:  <any>
  key:   3c74121c7d9a42fe:eae23ae31f104931a4543d4443e4746c

  the id and every binding are unchanged — only the secret was replaced;
  the OLD secret fails its next handshake, and a live mount established on it
  stays open until it reconnects — `apikey revoke` is the kill-now verb.
$ grovefs apikey --meta-dir $BASE rotate --id ee042d   # 已撤销的 id 拒旋（revoke 是终态）
error: apikey id='ee042d38bedd4435' is revoked — rotate revives nothing (mint a new key)
# key 多了就过滤：--label/--owner 子串、--scope 精确档，可叠加
$ grovefs apikey --meta-dir $BASE list --label agent --scope any
1   3c74121c7d9a42fe   -                agentD           any     <any>        rw   2026-11-18T11:48:36.875649300+00:00 ...
2   ee042d38bedd4435   -                agentC           any     <any>        rw   2026-11-18T11:48:36.806267178+00:00 ...
3   2cb3ddd7275c4bc7   -                agentA           any     <any>        rw   2026-11-18T11:48:35.803484864+00:00 ...
# 治理面门的形状:不带 apiKey 的 initialize 照常应答,随后 tools/list 被拒
$ grovefs mcp --meta-dir $BASE --require-api-key     # 客户端 initialize 不带 apiKey
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"grovefs"},...}}   # initialize 照常应答(门只卡读写治理状态的方法)
{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"message":"authentication required: present a valid apiKey in the initialize params (or export GROVEFS_MCP_API_KEY for the server)"}}
# initialize 携带 "apiKey":"<id>:<secret>" → 该会话鉴权通过，工具面放行：
[tools/call define_derived_view {"name":"lens_release","base":"team","rules":"hide /photos/private"}]
defined derived view 'lens_release' over base 'team': 1 hide, 0 only, 0 reloc rule(s)
$ grovefs apikey --meta-dir $BASE list   # 列为 id / owner / label / scope / view / rw / created / last_used / revoked，绝不含密文；[--view V] [--label S] [--owner S] [--scope S] 可过滤
```

### 14.9.2 Governing the same metadata from any machine: the remote governance plane ( · --control-listen · / · --control-server · )

Governance commands (`view create/define/alias/list/rm`, `fork`/`graft`, `export`/`import`, `apikey`, `refs rebuild`, `gc`) must be able to read and write **the metadata storage itself**. With SQLite the trees are `<meta-dir>/meta/<view>/<view>.db`, reachable only by a process on the host that owns the disk; with PG any machine that can connect to the database can administer it, at the price of handing `postgres://user:pw@…` to every admin machine — one shared password, no way to say who is changing things, and no way to revoke a single person. The remote governance plane separates those two concerns: `meta-server --control-listen HOST:PORT` opens an extra listener that **only runs governance verbs**, and governance commands point at it with `--control-server HOST:PORT --api-key '<id>:<secret>'`, letting the process that already holds the storage perform the real operations on their behalf. The admin machine has no database URI and does not need access to `<meta-dir>`; all three backends (SQLite / PostgreSQL / treedb) take the same route — only the **storage layout** behind that route differs per backend ([§6.9](#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance)): with SQLite both the trees and the definitions live under `<meta-dir>`, with PG both the trees and the entire control layer live inside the database, and with treedb only the trees are handed to the engine while definitions and keys stay in server-local SQLite.

#### The credential is an account key, not a database password

Credentials are minted with `--for admin --owner <account>` from [§14.9.1](#1491-putting-a-lock-on-the-interface-and-on-the-mounts-api-key-authentication-scope-partitioning-and-call-auditing--·-grovefs-apikey-·-): one key belongs to one account, an account may hold several, **minted one by one and revoked one by one**, and every call is audited under its account. The `admin` scope also allows mount/mcp; conversely, keys of scope `any`/`mount`/`mcp` are always refused at the governance port (`any` is never promoted to administrator). The first administrator key must be minted on the host that owns the storage — the governance port does not mint administrators for itself, otherwise this gate would have been pointless.

```text
$ grovefs meta-server --meta-dir /srv/gfs --listen 0.0.0.0:50110 --control-listen 0.0.0.0:50111
meta-server listening on 0.0.0.0:50110 (base /srv/gfs, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: CONTROL plane listening on 0.0.0.0:50111 (admin-scope api keys only; every call is audited as method=control — mint with `grovefs apikey create --for admin --owner <account>` on this host)
# 同时在持盘主机上铸第一把管理员 key(读本地库)
$ grovefs apikey --meta-dir /srv/gfs create --label ops-alice --for admin --owner alice
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id 6e0f9e874f3c4bdc` reads it back):
  id:    6e0f9e874f3c4bdc
  owner: alice
  label: ops-alice
  scope: admin
  view:  <any>
  rw:    rw (read-write)
  key:   6e0f9e874f3c4bdc:8516e6eaf85045178490e81d995d92e6
```

#### The admin machine: only an account key

```text
$ export GROVEFS_CONTROL_KEY='6e0f9e874f3c4bdc:8516…'   # 密钥不进 argv
$ grovefs view --control-server 10.0.0.5:50111 list
no alias/fork/lens definitions in remote control plane at 10.0.0.5:50111 (backend sqlite) — the 1 base view(s) below each map to their own tree
base view 'alice' -> own tree meta/alice/alice.db (read-write; deletes free a shared object only when no view holds it)
view keys: `grovefs apikey --control-server 10.0.0.5:50111 --api-key <admin-key> list [--view NAME]` (add --view to see only that view's keys)
$ grovefs view --control-server 10.0.0.5:50111 create --view bob
created BASE view 'bob' at /srv/gfs/meta/bob/bob.db (via 10.0.0.5:50111)
$ grovefs refs --control-server 10.0.0.5:50111 rebuild
refs ledger rebuilt at /srv/gfs/meta/_control/refs.db: 0 holder entries across the surviving views
  run it QUIESCED: a booking committed between the server's read pass and write pass would be overwritten with the pre-booking count
# 审计与本地同一张表:method=control,tool=动词,detail 带账号(鉴权失败也落行,key_id 为空)
$ grovefs apikey --control-server 10.0.0.5:50111 calls --limit 3
... 6e0f9e874f3c4bdc   control      refs.rebuild           yes  account=alice
... 6e0f9e874f3c4bdc   control      apikey.list            yes  account=alice
... -                                  control      info                   no   authentication failed: this api key is scoped to 'mount', not 'admin'
```

#### The refusal texts verbatim (exit code 1)

```bash
$ grovefs view --control-server 10.0.0.5:50111 list                     # 不带 key
error: --control-server 10.0.0.5:50111 needs an admin account key: pass --api-key '<id>:<secret>' (or export GROVEFS_CONTROL_KEY). The first one is minted ON THE SERVER HOST with `grovefs apikey --meta-dir <server-meta-dir> create --for admin --owner <account>`.
$ grovefs view --control-server 10.0.0.5:50111 --api-key "$MOUNT_KEY" list
error: authentication failed: this api key is scoped to 'mount', not 'admin'
$ grovefs view --control-server 10.0.0.5:50111 --meta-dir /tmp list      # 本地 flag 与远程并用
error: --control-server 10.0.0.5:50111 cannot be combined with --meta-dir/--meta-store: a remote control plane governs the store ITS server owns, so a local path here would describe a different store. Drop the local flags — the account key alone decides what is governed.
$ grovefs view --control-server 10.0.0.5:50111 scan          # 仍在本地的一档
error: `view scan` is not a governance op: it moves or inspects TREE BYTES or cluster state on this machine, so it cannot run through --control-server 10.0.0.5:50111. Governance over the wire covers view create/define/alias/list/rm (including --base), fork/graft, export/import, apikey and refs; run this one on the server host with --meta-dir/--meta-store.
```

#### Coverage: which verbs travel over the wire and which must stay on the storage host

| Via the governance port (any machine) | Must stay on the storage host (`--meta-dir` / `--meta-store`) |
| --- | --- |
| `view create` (the `--manifest` text included) / `define` / `alias` / `list` / `rm` (removes a definition; `--base` removes the whole tree) | `view scan` (takes inventory of this machine's `meta/` files or of the cluster subspace) |
| `view fork` (whole-tree copy, `--empty` included) / `graft` (pick a subset + rename / `--dest`) | `view lease` (the writer lease of a local deployment: read out / release / fence) |
| `view export` / `import` (shard down- and upload; locally there is only `--out` and the input file) | `mount` / `umount` (the mount point lives on this machine) |
| `apikey create` / `list` / `rotate` / `revoke` / `set-ro` / `calls` / `update` / `purge` | `gc --data-dir R` (the SQLite-only form that scans this machine's `blocks/` in place) |
| `refs rebuild` | `du --meta-dir` (this machine's tree files) |
| `gc --data-servers … [--apply]` (the server reads its own trees, bytes enumerated against data-servers) |  |

Every governance verb corresponds to one op name on the server — it is what the `tool` column of an `apikey calls` audit row carries, and what the web gateway's routing table is named after:

| CLI | Server op | Notes |
| --- | --- | --- |
| `view create --view V [--manifest F]` | `view.create` | creates a base view (the physical tree); on the PG multi-instance flavor `--pg-instance NAME` pins the placement |
| `view define --name lens_D --base B --rules F` | `def.put` | writes a lens definition (rewriting the same name reshapes it) |
| `view alias --name bias_A --real R` | `def.put` | writes an alias definition (rewriting the same name re-points it) |
| `view fork --name F --base B [--empty]` | `fork.create` | copies the whole tree to make a fork (`--empty` creates only the root) |
| `view graft --name F --map PLAN [--src S --dest D] [--skip-existing]` | `fork.graft` | grafts according to the plan; **CLI only**, the web gateway does not route it |
| `view rm --name N` / `view rm --name V --base` | `def.remove` / `fork.drop` / `view.rm_base` | removes a definition; a fork name also loses its own tree; `--base` is a modifier bit (no value) and only when it is given is the whole base tree taken apart |
| `view list` | `def.list` + `physical.list` | the read side: definitions and physical trees are each asked once and then merged |

**Semantics and boundaries**: behind the governance port sits the same `ControlStore`, and the refusal reasons — an illegal name, an existing one, a name governed by an alias/lens/fork — are byte-identical to the local ones, only the executing process is different; the port accepts only `admin` and has no anonymous mode, so when `meta/_control/api_keys.db` (on PG, `grovefs_control.api_keys`) is empty nobody gets in; a new connection looks the key up and authenticates on every call, so after `apikey revoke` the very next verb answers `this api key has been revoked`, and an already pinned connection is rechecked on the `KEY_RECHECK` (1 second) tick, which means a live session runs at most one extra second before it receives that same sentence and ends on the spot; the frame protocol is still one request per response with no lease that can be extended, but a client may send `"pin": true` so the server pins the **credential** to that socket (subsequent requests carry no key and are not re-authenticated, saving the TCP setup and the authentication lookup; the server unpins after 512 requests or 300s of silence, the client proactively reopens after 60s idle), and the presence of the `"pinned"` field is itself the capability negotiation, so old and new ends may be mixed freely — **what is pinned is the credential, not the identity**, every op still carries its own account attribution and verdict, and no audit row is lost; `grovefs web` uses a standing connection pool by default, and `GROVEFS_GATEWAY_CTL_PIN=0` falls back to one connection per request (an A/B inside the same binary, and the operator's kill switch); the audit ledger does not grow to the horizon on its own (one row per governance call / MCP tool call / mount handshake), with `--control-listen` open there is a 90d window by default, `meta-server --audit-retention 90d` changes the window and only `never` keeps everything, a background pass scans on a window of 1/24 (5min..1h) and **scans once at startup before sleeping**, and `apikey purge --before 90d [--dry-run]` runs that same pass by hand — changing the window and purging are both SUPERUSER verbs, and the console's **Audit page** carries a retention-window panel (set the window, clean up now, dry-run preview first); the server compares only SHA-256 digests; the governance port and the mount port are two ports that can be firewalled separately (keep the governance port inside the private network), and a failed `--control-listen` bind makes `meta-server` fail at startup; a `meta-server` without `--control-listen` behaves exactly as before, and a governance command without `--control-server` still modifies the local machine's / the given URI's storage directly. **The command shape is identical across the three backends, the capability surface differs verb by verb**: `fork`/`graft`/`export`/`import`/`gc` are all executed by the `meta-server` that holds the storage, and whether the backend is SQLite files, PG `grovefs_v_<hex>` schemas or the treedb engine changes nothing about the command shape; besides the storage layout the difference is also verb coverage — the treedb flavor runs `create`/`fork`/`define`/`alias`/`list`/`rm`/`apikey`/audit through, while `graft` reports "no source tree … — a graft copies names out of a LOCAL SQLite view", `view export`/`view import` report "view export/import is not implemented for a treedb store — treedb snapshots its own directory (`treedb snapshot`), which is the durable dump of these trees", `gc` reports "gc audit is not implemented for a treedb store — it would report every object as garbage, which is worse than refusing", and `refs rebuild` reports "`refs rebuild` has nothing to do for a treedb store: holder counts are maintained inside the engine, never in a separate ledger". In that flavor only view trees and fork trees enter the engine (a new tree is placed by load, and a fork's new tree is planted on the instance holding its base), and the `M_OPEN` decision about a fork name asks the engine here as well (the treedb branch of `physical_tree_exists` runs `find_tree_home` instance by instance), so a fork mounts, and once mounted structural writes are allowed while content writes give `EROFS`. The storage layout is unchanged: the control address of `StoreKind::Treedb` is `None`, so definitions, apikeys and web accounts still go through the server's local-file control plane. Regression: the `ctlplane` suite (`view stats` answered from the control plane per view (kind/family/instance/sessions, `--json` passed through verbatim, and local `--meta-dir` mode demands `--control-server` by name / the startup banner / the first admin key must be minted on the host / remote create·define·alias·list·rm·refs plus the whole apikey set with nothing written on the admin machine / the second home still empty (proving the trees live only on the server) / `--for any`·`--for mount` keys and a junk key refused / remote revocation taking effect immediately / the two classes of refusal for a missing key and for mixing in local flags / the guards still holding after a remote tree deletion / audit retention: `apikey purge`'s dry-run only counts, the real run reports the deleted number together with the number of rows at the start, `--before never` and an unparseable duration are refused, a non-admin key is refused, and a non-superuser account cannot reach `apikey.purge` even straight over the socket, plus both refusals of `--audit-retention` (missing `--control-listen`, an unreadable duration) with `never` accepted as the explicit keep-everything, the default 90d also reported in `store.info` along with the `auditRetention` `store.info` publishes / the two arms of the pinned-connection shape are in the `web` suite (the default arm keeps at least 1 live connection, the `GROVEFS_GATEWAY_CTL_PIN=0` arm keeps 0, while both arms answer the same op byte-identically) / the same assertions on the PG flavor); the remote paths of fork/graft and of export/import are covered by the `forksrv` and `xfer` suites respectively (two backends × local/remote), remote gc by `gcremote`; sharded offline governance by `shard_gov` (two-instance ring + a PG control plane, a view spanning the ring: `du --meta-server` reports for the home and refuses for the peer naming the home — audit verbs refuse rather than follow a hop (ADR-0012); the `views` field of a `gc` scan self-evidences its own-instance scope; `refs rebuild` names its own ledger; `view rm --base` on a non-home control port refuses and points the way; with no PG the whole section SKIPS).

### 14.9.3 Managing views and keys in the browser and parceling base views out to accounts: the web console ( · grovefs web · )

[§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-) lets any machine govern the same metadata, but the entry point is still a terminal: you have to remember the verbs, carry a key and read the refusal reasons. The three high-frequency things — looking at views, issuing keys, carving out a piece of ground for a colleague — are quicker to click in a browser; and an attribution like "**this account governs this piece of ground, including the forks, aliases and keys derived from it**" is something one shared admin key cannot express, and the terminal has no shape for it either. `grovefs web` fills exactly that gap: an HTTP gateway as a **separate subcommand**, with a browser in front and the governance port behind; it **does not add a second body of governance logic** — the verdict on "who may touch which tree" still exists in exactly one place, on the server. **The page shape follows the deployment shape**: under a PG multi-instance registry, the create-base-view form offers a target-instance dropdown (the list comes dynamically from `pgInstances` in `store.info`, the default being "auto", i.e. the least-loaded instance); on a single instance or a non-PG flavor that row is not rendered at all.

#### The first administrator can only be planted by the process that holds the storage (install time)

If the governance entry point could mint its own administrators the gate would be pointless, so the bootstrap hangs on `meta-server` rather than on `web`: the two flags take effect only while the account table is **empty** — a unit file that reads the same flag on every restart is idempotent, whereas changing `--admin-user` refuses to start rather than quietly adding a second administrator. The password only comes from `--admin-password-file`, there is no `--admin-password`: argv is visible to every process on the machine and also lands in the shell history. The account table lives on the side that holds the storage, and its location per backend mirrors the definitions and keys: on SQLite and treedb it is `<meta-dir>/meta/_control/web_accounts.db` (accounts and grants are two tables in that same database), on PG they are the two tables `grovefs_control.web_accounts` / `web_grants`. Once the seeding is done, creating ordinary accounts and granting base views move to the administrator — either the web **Accounts** page or `web account create` / `grant add`; the install-time flags on both sides take no further part.

```text
$ grovefs meta-server --meta-dir .webdoc/srv --listen 127.0.0.1:15698 --control-listen 127.0.0.1:15699 \
    --admin-user rootops --admin-password-file ./root.pw
meta-server listening on 127.0.0.1:15698 (base .webdoc/srv, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: CONTROL plane listening on 127.0.0.1:15699 (admin-scope api keys only; …)
meta-server: web accounts — created the first web account 'rootops' (role admin) from the install-time flags — sign in with it, then delegate base views
meta-server: web console sign-ins are verified HERE (`grovefs web --control-server 127.0.0.1:15699`); accounts and their base-view delegation live in meta/_control/web_accounts.db

# 网关自己不存任何东西：它需要治理口地址 + §14.9.1 那把 admin 账号密钥
$ grovefs web --control-server 127.0.0.1:15699 --api-key-file ./control.key --listen 127.0.0.1:15687
grovefs web: management console on http://127.0.0.1:15687/
  control plane : 127.0.0.1:15699 (backend sqlite)
  sign-in       : accounts of that server's web store; the first owner comes from its --admin-user flag
  sessions      : 8h idle window, 4 worker thread(s)
```

#### Creating accounts and parceling ground: a grant targets a base view, not a leaf

The three commands below can be clicked through on the Accounts page or run headless (CI, a jump host, a machine without a browser). What `grant add` hands out is a **base view**: from then on every fork that grows under that base, every alias changed and every lens added is automatically inside the grant, with no need to append names one by one — that is precisely the difference between "a piece of ground" and "one name" (a `lens`/`alias`/`fork` name is normalized to its base view on the server along the definition chain in ≤ 4 hops).

```text
$ grovefs web --control-server 127.0.0.1:15699 --api-key-file ./control.key account create --account bob --password-file ./bob.pw
web account created: bob
  role:  user
  bases: none — it can sign in and govern nothing yet
  note:  delegate a base view before this account can manage anything

Delegate a base view (a user governs that tree and everything derived from it):
  grovefs web --control-server 127.0.0.1:15699 grant add --account bob --base VIEW

$ grovefs web --control-server 127.0.0.1:15699 --api-key-file ./control.key grant add --account bob --base main
bob now governs 'main' and everything derived from it, as granted by rootops.
That covers its forks, aliases and lenses, and the keys bound to any of those names.

$ … account list
account              role   created                last sign-in           disabled               base views governed
bob                  user   2026-11-17T16:39:25.333958529+00:00 -   -   main
rootops              admin  2026-11-17T16:39:24.081640099+00:00 -   -   <all: an admin is not bounded by grants>

$ … grant list
account              base view                perm     granted                by
bob                  main                     manage   2026-11-17T16:39:25.384892614+00:00 rootops
```

#### What you can do once logged in

The session is a single `gfs_sid` cookie flagged `HttpOnly; SameSite=Strict`, write operations must additionally carry `X-GroveFS-CSRF` (handed out in the login response), and `Origin` must equal `Host`. The single-page app has five pages (the front-end sources live in `console/` [Vue 3 + TypeScript + Vite], the build artifacts are committed under `src/webui/`, and install time `include_str!` pulls them into the binary: the pages never touch a CDN and carry no node_modules at runtime, so an offline host still opens them and `cargo build` needs no node toolchain — only a front-end change runs `npm ci && npm run build`, see `console/README.md`), and **the same ACL set shows different things on different accounts**:

| Page | admin | user (granted `main`) |
| --- | --- | --- |
| Overview | eight deployment counters (backend, current identity, base views, definitions, accounts, live keys, mount sessions, open trees) laid out in a grid of **4 per row, two rows**; when expired keys are nonzero that card turns amber; the "this deployment" fact table below gives backend + the describe line, the metadata root, the server role, the namespace (base views / definitions split), the credentials (live/expired split), the account count and the activity volume | only its own actor/role/bases and the number of base views it governs — no deployment-level numbers at all |
| Views | every view | the list returns only its own tree plus its derivatives; it may create lenses/aliases, create and delete forks, and read each tree's stats; with a base view selected, the right-hand side adds a **genealogy panel** on top of the usual information — its aliases/lenses/forks and the child names level by level |
| Keys | every key, and may mint any scope. Columns include **the key fingerprint (first-4…last-4) / owner / note / validity / minter**, filterable along four dimensions: the status chips (all/live/expiring/expired/revoked), scope, view and a keyword; each row opens a **details drawer** spelling out the consequences of every action (rotation changes only the secret, revocation is terminal, remark and term go through `apikey.update`); the remark and term are editable in place | sees only its own keys and that view's; may mint `--for mount`/`--for mcp` and **must bind a view**, may set-ro, may rotate the secret (rotate, id and binding unchanged), may change the remark and term of its own keys, may revoke its own |
| Accounts and grants | create accounts, change passwords, raise and lower roles, disable and delete, add and withdraw base-view grants; a search box plus role/status filters on top, each row carrying an "N keys · M live" counter chip (clicking it jumps to the Keys page filtered by that account) | the create-account form simply is not rendered (it could not create an account at any moment), and the page becomes "your account + change your own password" |
| Audit | recent calls row by row, with `detail` carrying `account=<person>@<ip>`; searchable along **five dimensions: time window, plane, event type, outcome, keyword** | sees only its own rows |

The five pages share **one design system** (the same type scale and spacing tokens, carded panels and tables, drawers and collapsible detail rows) instead of each writing its own styles; tables are generated from a column description (`tableNode(cols, rows, …)`), so showing another field later means adding one column description and never touching the renderer; every piece of UI text goes through the dictionary, with Chinese/English one click apart. The Keys page realizes "the list shows keys directly" as **showing the stored fingerprint**: the plaintext is given in the minting/rotation reply, and a reversible ciphertext copy is kept in the database at the same time — a row that has that copy gets an extra **Reveal** verb, a row with no copy in the database does not offer it and only says "never stored, rotate it if you need one"; the dialog's three texts (this copy only / a copy was stored / already revealed) each tell their own truth. That trade-off is written out for the user on the page instead of leaving them to guess it.

```text
# bob 登录，在自己那棵上干活（下面是真实回显，不是拼的）
{ "ok": true, "account": "bob", "role": "user", "bases": ["main"], "csrf": "…" }
{ "ok": true, "result": null }                     # def.put {name:"team", text:"base main\nhide /secret\n"}
{ "ok": true, "result": { "blobs": 0, "definition": "fork main\n", "nodes": 1 } }   # fork.create base=main
{ "ok": true, "result": { "name": "main", "kind": "base", "tree": true, "forkTree": true,
              "family": ["lab", "team"], "keys": 1, "sessions": 0 } }               # view.stats
{ "ok": true, "id": "22e14911182f4d4a", "scope": "mount", "owner": "bob" }  # apikey.create
```

#### Stepping out of bounds returns the server's own sentence (not something the gateway invented)

```json
{ "ok": false, "error": "account 'bob' is not an administrator, and 'view.create' is not per-view governance: a new base view picks a storage home (PG instance / data root), which is a deployment decision — an admin must run it (or grant you the base view it acts on)" }
{ "ok": false, "error": "account 'bob' may mint `--for mount` or `--for mcp` keys, not `--for admin`: those scopes govern the whole deployment, and only an administrator may hand that out" }
{ "ok": false, "error": "'gc.scan' is not available from the console: it stays an operator CLI command, where its dry-run report and confirmations are part of calling it" }

# 撤权不必等会话过期：服务端每请求重读主体，grant rm 后下一次调用就撞墙
$ … grant rm --account bob --base main
bob no longer governs 'main'.
{ "ok": false, "error": "account 'bob' is not delegated base view 'main' (the name 'main' resolves to it) — an admin grants it with `grant bob main`" }
```

#### The refusal texts verbatim (the gateway's own layer, exit code 1)

```bash
$ grovefs web --listen 127.0.0.1:15687                     # 不给治理口：它没东西可服务
error: grovefs web needs --control-server HOST:PORT. The console is a gateway in front of `meta-server --control-listen HOST:PORT`: it holds no accounts, views, keys or audit of its own, so there is nothing for it to serve without that address. Try: grovefs web --control-server 127.0.0.1:9502 --api-key-file /etc/grovefs/control.key
$ grovefs web --control-server 127.0.0.1:15699 --api-key 'nope:not-a-key' --listen 127.0.0.1:15687
error: cannot reach the control plane at 127.0.0.1:15699 with this key: authentication failed: unknown api key id The console needs `meta-server --control-listen HOST:PORT` and an `admin`-scope account key (`grovefs apikey create --for admin --owner <account>`), supplied to this process by --api-key / --api-key-file / $GROVEFS_CONTROL_KEY.
$ grovefs web … --listen 0.0.0.0:15690                     # 非 loopback 绑裸 HTTP
error: refusing to bind 0.0.0.0:15690 — this console speaks plain HTTP, so a routable address puts every sign-in and every governance call on the wire unencrypted. Either bind 127.0.0.1 and terminate TLS in a reverse proxy (and pass --use-x-forwarded-for so sign-ins are throttled per CLIENT rather than per proxy), or pass --allow-insecure-http if this network is trusted end to end.
$ … account create --account tiny --password-stdin         # 喂入 "abc"
error: password too short: use at least 10 characters
$ … grant add --account ghost --base main
error: no web account 'ghost' — create it first (`grovefs web account create`)
```

> **The security model, plainly:** the gateway holds a key of `admin` scope, and anyone able to read its configuration can already govern the whole deployment — which is why it listens on `127.0.0.1` by default, and **logging in creates no capability, it only constrains and attributes one**: a session can act only as one account, and every call is audited as `account@ip`. On that premise the gateway does exactly four things: **translation** (session → account, click → op), **subtraction** (the routing whitelist is hard-coded in `src/web.rs::ALLOWED_OPS`, its size grows with the version so it is not copied into prose, `gc.scan`/`gc.apply`/`refs.rebuild`/`view.rm_base`/`fork.graft` do not pass the routing, and every single name in the whitelist has a unit test watching for a server-side ACL rule, so the two lists drifting turns red), **the headers a web page should have** (CSP `default-src 'none'`, `nosniff`, `DENY`, `no-store`), and **rate limiting and anti-enumeration** ("no such account" and "wrong password" replies are byte-identical and timing-padded; five failures from the same client IP within 15 minutes yields 429, base 30s, doubling with every extra failure, **even when that password was right**). Passwords are stored with PBKDF2-HMAC-SHA256 210,000 rounds **on the server**, and by design the gateway never obtains the password store; `web` is a default feature on top of `native`, and a pure client built with `--no-default-features --features remote-only` does not carry it.

> **Regression**: the `web` suite, 201 assertions (the four install-time bootstrap flag combinations and a refused startup not opening the port / five classes of refusal before the gateway starts / the security headers and anonymity being unreachable / the two wrong-login replies being byte-identical / CSRF·Origin and the whitelist verb by verb / headless account creation and granting / `bob`'s positive capabilities and each over-reach refusal / rotating the secret of one's own key through the page route `apikey.rotate` (the id unchanged, the new plaintext only in the reply and in **the ciphertext copy the owner can open**, with neither plaintext findable in the database) and rotation refused across accounts / `store.info` publishing the `pgInstances` key (null on SQLite, an instance ledger on the multi-instance flavor: name + placement count + control-plane marker) / `backendLayout` coming with the snapshot, which is why the Overview page says "metadata root" only on SQLite and switches to "local anchor" on PG/treedb / the routing whitelist **count assertion** (the number of ops routed by the gateway matching `src/web.rs`'s whitelist one by one, with `apikey.update` and `apikey.secret` inside and `fork.graft` outside — a server-side ACL out of sync with the console routing (one more op nobody serves) errors here instead of becoming a broken button in a browser) / the Keys page ledger: the remark and the **server-computed** term come with the reply and the minter is stored, lists give only the head-and-tail fingerprint, and the fingerprint the server stores equals the first 4 and last 4 of the plaintext printed at creation (no list ever contains a plaintext) / expiry being a server verdict returned with the row, a new ttl being the documented recovery path, a mistyped ttl being refused rather than quietly turning into never expiring, changing another account's ledger refused, `update` refusing revoked rows / withdrawal and disable taking effect on the next call / audit attribution not bleeding across rows / export→import in three states / the last admin key protected in three states / the 6th login giving 429 with `retryAfter` / bootstrap idempotency across restart and a rename refused); the two backends of the account and grant storage (PG included) are covered by the `webauth`/`meta` unit tests of `cargo test --lib`. The deployment topology (a third systemd unit + an nginx reverse proxy terminating TLS) is in [deploy.en.md](deploy.en.md) and USAGE §11.4.

### 14.10 The rule sheet for building views: four forms, names, definition files and the resolution order

This section gathers the hard rules involved in "making a view" in one place: what each of the four forms puts on disk, how names are validated, how a definition file is written, what side effect each command produces, and in what order things resolve at mount time. The next section [§14.11](#1411-the-four-instructions-of-a-derived-view-·-hide-·--·-only-·--·-map-·--·-link-·-in-detail) is devoted to the four instructions a derived view supports. The rules and refusal wording follow the validation order in `src/layout.rs` / `src/mcp.rs`, so errors can be checked against them directly.

#### ① The four forms (the comparison table is in · [§10](#four-views-first-tell-apart-the-copy--the-filter--the-door-plate--the-photo-album) ·, only the three hard rules are kept here)

- **Selection in one sentence**: several read-only shapes of one live tree → derived; a public name that can be rotated with the whole tree writable → alias; an independent directory book (tidiable, able to load a chosen subset) → fork (`--empty` + graft); only this mount changes → `--layout`.
- **The PG backend**: the definition lands in `grovefs_control.view_defs` and no local `.layout` file is produced; **a PG fork copies the `grovefs_v_<hex>` schema** — across schemas, in one transaction, booked in the ledger, and the absence of a local `.db` to lean on does not mean there is no way out.
- **A derived view is not a security boundary**: anyone able to mount the base name still sees the whole tree; isolation comes from separate views plus token/API key ([§11](#11-·-shared-views-and-the-permission-model-·-advanced)).

#### ② Name rules: one name = one safe path element = one slot

A view name is used both as a filename (the physical tree `meta/<V>/<V>.db`; a definition file lands by default `nested` inside its base directory `meta/<base>/<V>.layout`, `flat` at the top level `meta/views/<V>.layout`) and as a storage key, so only **a single path component** is allowed: non-empty, not `.`/`..`, no `/`, no `\`, no whitespace of any kind. Base names, derived names, aliases, fork names and the old name given to `--retire` all go through this one check. The name slots are mutually exclusive: **either a physical tree or a definition**, never both:

| Command | What it refuses (refusal wording, excerpts) |
| --- | --- |
| `view define` | illegal name `invalid view name '...' (must be one safe path element)`; a missing `lens_` prefix `invalid derived view name 'X' — derived (lens) views are named 'lens_<name>' so the definition file states its kind and family (try 'lens_X')` (this guard runs first, so a name without the prefix never reaches the later name-equals-base check); name equals base `derived view name must differ from its base`; the name already is a physical tree `'X' already names a physical view db — pick another name`; the old name is an alias/fork `'X' is a pure alias — remove it first ...` / `'X' is a fork ...` |
| `view alias` | a missing `bias_` prefix `invalid alias name 'pub' — pure aliases are named 'bias_<alias>' … (try 'bias_pub')` (checked first); name equals the real name `alias name must differ from the real view name`; the target must be a **physical view**: chained `alias target 'R' is itself an alias (-> 'S') — chains are not supported`, derived `... is a derived (virtual) view — aliases map onto a physical view only`, fork `... is a fork ...`; one real view may have only one alias `real view 'R' is already governed by alias 'A' — ...` |
| `view fork` | name equals base `fork name must differ from its base`; the name already has a definition or a physical tree; the base is governed `base 'B' is governed by a definition (alias/derived/fork) — fork the physical base tree instead`; the base has no tree ``no physical base tree for 'B' in ... — `fork` copies a physical view tree; create the base first ...`` (the same guard, answered per flavor by `has_physical`: SQLite looks for `meta/<base>/<base>.db`, PG queries the schema on the routed instance, treedb asks the engine which instance holds the placement) |
| `view graft` / MCP `graft_view` | the target must be a fork (or a base view with an explicit `--src` / MCP `src`) `'X' is a base view — pass --src to name the view its entries come from`; a view cannot graft from itself `a view cannot graft from its own tree — pick another source`; an empty plan `empty graft plan — one '<src>' or '<src>TAB<dst>' line per entry ...` |
| `view rm` | no definition `no view definition 'X' in ...`; `--base` has the extra four guards ([§14.8.3](#1483-deleting-a-whole-base-view-bytes-included-·-grovefs-view-rm---base)) |

#### ③ Definition files: three mutually exclusive shapes

A definition file is simply a `<name>.layout` text — v3 `nested` puts it inside its base view's own directory `meta/<base>/<name>.layout` (`grouped` collects it under `meta/<base>/views/`; only `flat` puts it at the top level `meta/views/<name>.layout`; on PG it is one text row in `view_defs`). Its content may take only one of the following three shapes, and **they may not be mixed**:

```text
# 形态一：派生（base + 任意条规则；挂载只读）
base team
hide /photos/private
map /data/raw /team/raw

# 形态二：纯别名（只此一行；挂载全树可写）
alias team

# 形态三：fork（只此一行；另有独立的 fork 树，nested 落 meta/<基>/<name>/<name>.db、flat 在 meta/<name>/<name>.db）
fork team
```

| Rule | Details and the refusal text verbatim |
| --- | --- |
| `base` may appear on any line | the whole file is scanned for it and only the remaining lines are handed to the rule parser; appearing twice `line N: duplicate 'base' directive`, with no name `'base' needs a view name`, with more than one `'base' takes exactly one view name`, an illegal name `invalid base view name '...'` |
| exactly one of the three | ``definition has both `alias` and `fork` lines``, ``... both `alias` and `base` lines``, ``... both `fork` and `base` lines``, ``view definition needs a `base <view>`, `alias <view>` or `fork <view>` line`` |
| aliases/forks carry no rule lines | `` `alias` definitions carry no rule lines (use `base` for a shaped view) ``; `` `fork` definitions carry no rule lines (a fork is an independent tree, not a lens) `` |
| comments and blank lines | a line starting with `#` is a comment and blank lines are ignored; **an inline `#` is not a comment** (it becomes a stray argument or path characters) |
| MCP inline rules do not accept `base` | `define_derived_view` takes `base` as a separate parameter; writing `base` in the rule text as well reports `line N: unknown layout verb 'base'` (a definition has exactly one source for the base name) |

The graft plan is another text format, do not mix it with rule files: one `<src>` or `<src>TAB<dst>` entry per line, split only on the **first TAB** (so names may contain spaces), blank lines and `#` comments ignored, `..` refused outright, and the root itself cannot be grafted (full table in [§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork)).

#### ④ What each command leaves on disk and when it takes effect

| Command | What it writes | When it takes effect |
| --- | --- | --- |
| `view create --view V` | `meta/V/V.db` (the physical tree, optionally pre-skeletoned with `--manifest`) | mountable immediately |
| `view define --name lens_D --base B --rules F` | `meta/B/lens_D.layout` (`nested` lands it in the base directory by default; `flat` is `meta/views/lens_D.layout`; the whole set is replaced, never merged incrementally); redefining first prints `already defined — replacing it` | via `meta-server`: mounted connections swap shape hot within ≤2s (no remount); where no server serves them, the direct local read takes effect on the next open |
| `view fork --name X --base B [--empty]` | `meta/B/F/F.db` (`nested` by default; `flat` `meta/F/F.db` — either every row copied, or with `--empty` only the root row) plus, in the same directory, `meta/B/F/F.layout` (`nested`; `flat` `meta/F/F.layout`, content `fork B`). The tree is built first and the definition written after: failing to write the definition rolls the new tree back | new mounts; an already mounted fork does not follow changes to its base tree |
| `view graft --name F --map PLAN\|-` (MCP `graft_view`) | inserts rows only into the fork's own tree (`nested` `meta/B/F/F.db`; `flat` `meta/F/F.db`), one transaction for the whole plan; copies no bytes, `refs.db` records more holders | visible to new mounts / a remount; established connections converge through the TTL |
| `view alias --name bias_A --real R [--retire bias_OLD]` | `meta/R/bias_A.layout` (`nested` by default inside the real view's directory; `flat` `meta/views/bias_A.layout`, content `alias R`); with `--retire` the new name is written before the old one is removed (zero window) | local: next resolution; server-side: next `M_OPEN` |
| `view rm --name X` | removes only the definition (`nested` `meta/<base>/X.layout`; `flat` `meta/views/X.layout`); when `X` is a fork its tree goes with it (`nested` `meta/<base>/X/X.db`; `flat` `meta/X/X.db`) and the ledger is rebuilt | new mounts are refused at once; an already mounted fork keeps names it resolved until it is remounted |
| `view rm --name V --base` | removes `meta/V/V.db` plus the bytes no other view still holds ([§14.8.3](#1483-deleting-a-whole-base-view-bytes-included-·-grovefs-view-rm---base)) | immediately |
| `mount --layout F` | writes no file at all; the rules live only in this mount's memory | this mount |

**Two entry points, one implementation**: `fork --empty` and `view graft` connect MCP's `fork_view` (`seed:false`) and `graft_view` to the same library functions (`grovefs::mcp::{fork_view_seeded, graft_view}`) — the parameter shapes are in this table and the refusal wording is byte-identical. On the CLI side `--map -` reads stdin directly, so a plan generated by an external program can be piped in whole; every other row here (`create`/`define`/`fork`/`alias`/`rm`/`export`/`import`) is likewise an existing CLI command.

#### ⑤ How a mount resolves: single hop, definition before bare tree

The paths below are written in the `flat` layout; under the v3 `nested` default the same definition lands in the base view's directory at `meta/<base>/X.layout` and a fork tree at `meta/<base>/X/X.db` — the server scans **all of `meta/`** by name and finds both, so the decision logic below is independent of the layout.

1. `meta/views/X.layout` says `alias R` → switch to the real view `R`; `R` can no longer be newly mounted under its own name.
2. It says `fork B` → open `X`'s own `meta/X/X.db`; nothing consults `B` at run time.
3. It says `base B` + rules → open `meta/B/B.db` with the read-only lens applied.
4. There is no `X.layout` → `X` is itself a base view, open `meta/X/X.db` directly.
5. `meta/X/X.db` does not exist → **refused outright**; a mount never creates an empty tree.

- **Single hop**: an alias may not point at another alias; a name that has a definition may not serve as a fork's base.
- **The base must be a physical tree**: when `base` names a derived view/alias/fork, `define` may still succeed (with only a `base tree missing` hint), but the mount is refused because `meta/<base>/<base>.db` cannot be found — run `view create` before define and save yourself one debugging round.
- **No derived view on top of a derived view**: resolution goes one layer only, and when `base` is a derived name there is no physical tree to open.
- **Local vs server-side**: the server scans all of `<meta-dir>/meta/` (nested definitions in the base directory, flat ones in `meta/views/`), and a client `--home` scans `<home>/meta/` the same way; locally it resolves once, server-side a change is hot within ≤2s.

#### ⑥ Capability matrix (the counterpart along the structure/content axes is in · [§10, the four-view table](#four-views-first-tell-apart-the-copy--the-filter--the-door-plate--the-photo-album) ·)

| Form | create/delete/rename (structure) | write content bytes | change the "shape" | byte reclamation |
| --- | --- | --- | --- | --- |
| BASE | ✓ | ✓ | — (it is itself the shape) | reclaimed only once the name is gone and the ledger hits zero |
| DERIVED | ✗ | ✗ (`EROFS`) | edit the `.layout` (hot-effective server-side) | never participates |
| ALIAS | ✓ (what you write is the real tree) | ✓ | ✗ (the shape is fixed to the real tree) | never participates |
| FORK | ✓ (changes only its own `F.db`) | ✗ (`EROFS`) | ✓ (tidies its own tree; `graft` loads a subset) | reclaimed per the ledger once the definition/name is removed |
| client `--layout` | per the underlying view's rules | per the underlying view's rules | ✓ (affects only this mount) | does not participate |

#### ⑦ Before making one: explore → dry run → publish

1. **Explore the real paths**: mount the base view and `find`, or use MCP `list_view_tree` (no mount, metadata only). Do not guess from the source machine's directories — `import` places the whole source directory under `/<directory name>`.
2. **Dry-run the rules**: `preview_rules` checks syntax only; `validate_definition` runs the entire definition through all governance guards (nothing written, and the refusal wording byte-identical to a real publish).
3. **Publish and accept**: after `define` / `fork` + `graft`, mount once anew and check `ls`/`find` against the expectation; a changed definition swaps shape hot within ≤2s on mounted connections through `meta-server`, with no remount needed.

> **Seven common misjudgements**: ① a rule states **the base view's display path**, not a path on the host machine; ② **resolution does not check that the source path exists**, a typo raises no error, the content simply never appears; ③ a derived mount is **read-only**, writes belong to the base name; ④ the `<dst>` of `map`/`link` is a **display coordinate**, not a source path; ⑤ rules match on **path text** and do not follow renames in the source tree — once a source entry is renamed the rule points at nothing; ⑥ one `<dst>` may be used by exactly one `map`/`link`; ⑦ a rule path **may not contain spaces** (words are split on whitespace), so names with spaces call for a fork plus a graft plan (TAB-separated).

### 14.11 The four instructions of a derived view: · hide · / · only · / · map · / · link · in detail

The four instructions do only three things: **cut** (`hide`), **keep** (`only`), and **move** plus **give one more name** (`map` / `link`). They decide nothing but "what is seen and where it is seen": no bytes copied, no source-tree structure changed, and no security boundary formed. The four entry points (the client's `--layout`, a server-side derived view, a `--layout` layered on a fork, MCP inline rules) share the very same rule engine (`LayoutRules` / `LayoutMeta` in `src/layout.rs`), with exactly the same semantics.

| Instruction | One-line meaning | Source slot | Target slot | Under a writable lens, where does a write land |
| --- | --- | --- | --- | --- |
| `hide <src>` | cuts a subtree out | disappears | — | invisible means unwritable |
| `only <src>` | a whitelist, keeping only the named subtrees | only the whitelist remains | — | `EPERM` outside the whitelist |
| `map <src> <dst>` | moves: the source slot disappears, the target slot appears | disappears | appears (parent directories synthesized) | lands back on the source entry |
| `link <src> <dst>` | one source entry, two display places | kept | displayed once more | both places write the same source row |

#### ① Syntax and parsing: one rule per line, split on whitespace

```text
# 整行注释；空行忽略；动词必须小写
hide /photos/private
only /docs
only /photos/public
map /data/raw /team/raw
link /docs/2026 /latest
```

| Rule | Explanation / refusal text verbatim |
| --- | --- |
| one rule per line | leading and trailing whitespace is ignored; a line starting with `#` is a comment; **an inline `#` is not a comment** (it turns into a stray argument or path characters) |
| split on whitespace | paths **may not contain spaces** (a name containing spaces cannot be expressed by a rule); a TAB and a run of spaces are equivalent |
| absolute paths | must start with `/`, otherwise `path must start with '/': 'x'` |
| `.`/`..` forbidden | `'.'/'..' not allowed in rule path: '/a/../b'`; a rule may not leave the view root |
| normalization | `//` is collapsed and a trailing `/` dropped; `/` itself is legal (`only /` means show everything) |
| argument count | `hide`/`only` take exactly one path; `map`/`link` exactly two (otherwise `'hide' takes exactly one path` / `'map' takes exactly two paths`) |
| same path / unique target | `src` equal to `dst` → `'map': src and dst are the same (/x)`; the same `<dst>` in two rules → `destination '/x' used by two rules` (the display tree must be unambiguous) |
| unknown verb | `line N: unknown layout verb 'bogus'`; `base` is not a rule verb (see §14.10 ③) |
| line numbers and existence | most errors carry `line N:`, but "not an absolute path", "contains `.`/`..`" and "missing path" are bare texts **without a line number**; the parsing phase **does not check that `<src>` exists** — a typo usually raises no error, that content simply never appears |
| order independent | rules take effect with set semantics; the order you write them does not change the result (the one exception: a `dst` collision fails during parsing) |

#### ② The matching model: by path component, not by wildcard

- **No glob / regex / wildcard**: `/a` matches `/a` itself and its whole subtree (ancestors decided by path component) but never `/ab`; to cover several paths, write several lines.
- **There are two coordinate systems**: `hide`/`only` look only at **source coordinates** (absolute paths inside the base view); for `map`/`link` the `<src>` is a source coordinate while the `<dst>` is a **display coordinate** (it may be a position some other rule moved something to, or sit under a purely synthesized directory).
- **Rules match path text, they do not bind an inode**: rename `/a` to `/b` in the source tree and a `map /a ...` rule points at nothing (the entry stops being displayed); when you rename, change the rules along with it.
- **Display tree = filtered source tree + rule leaves + synthesized directories**: a source child must first pass the filter (cut by `hide`, outside the `only` whitelist, or its source slot taken by `map`) before it renders; rule leaves and synthesized directories are generated first and then de-duplicated against source children by name (**rules win**).

```text
源坐标（基树）                        规则                                 显示树
/photos/private       ── hide /photos/private ──▶   （整棵不见）
/data/raw             ── map /data/raw /team/raw ─▶  /team/raw（/data/raw 消失，/team 合成）
/docs/2026            ── link /docs/2026 /latest ─▶  /docs/2026 与 /latest 两处（同一条目录项）
only /docs            ── 白名单 ──▶                 只留 /docs；/photos、/data 等一律不出现
```

#### ③ · hide ·: cutting a subtree out of the display tree

- **Semantics**: that path and all of its descendants disappear from the display tree, while **the source data, the bytes and every other view are unaffected** (hiding a whole subtree means naming its parent directory, no need to enumerate the children).
- **It filters only real source entries**: a purely synthesized directory is not in the source tree, so `hide` does nothing to it; to cut a subtree that has been moved you must write the **source path**.
- **Same source path as `map`/`link`**: the rule leaf is generated first and the entry itself still appears, but its subtree is cut empty by source coordinate — the result is an empty directory (measured: `hide /a` + `map /a /x/a` shows an empty `/x/a`).
- **Typical uses**: blocking `/photos/private`, hiding a large directory, tailoring the same tree differently for different clients.

```bash
# 实测（基线：/a/1.txt、/a/sub/2.txt、/b/3.txt）
only /a
hide /a/sub
# 显示：/a  /a/1.txt        （hide 胜出，且只剪子树）
```

#### ④ · only ·: a whitelist, showing only the named subtrees

- **Semantics**: only the subtrees named by `only` are shown; **the ancestors along the way are let through automatically** (otherwise the path could not be reached), yet sibling entries inside those ancestors that are outside the whitelist remain invisible. `only /` means show everything, and several `only` lines form a union.
- **It filters only source coordinates**: the `<dst>` of `map`/`link` and the synthesized parents are **not trimmed by `only`** (measured: `only /b` + `map /a /x/a` still shows the whole `/x/a`); a `link` source slot is always kept as well (`only /a` + `link /a /c` shows both places; to "keep only one place" use `map`).
- **Write semantics**: in a writable lens, creating outside the whitelist (including ancestors let through only for the path) gives `EPERM`, while inside the whitelist it works normally; writability is judged by source path, though — a source subtree brought in by `map`/`link` is permitted even when it is not named in `only`.
- **With `hide`**: on the same path `hide` wins; `only` merely says "may appear", it does not let through what `hide` cut away.
- **Typical uses**: a client exposing only `/docs`; a server-side derived view publishing just one project directory.

```bash
only /a/sub
# 显示：/a  /a/sub  /a/sub/2.txt   （/a 是放行的祖先；/a/1.txt 不在白名单，仍不显示）
```

#### ⑤ · map ·: moving — the source slot disappears, the target slot appears

- **Semantics**: the entry (together with its whole subtree) disappears from `<src>` and appears at `<dst>`; intermediate directories are synthesized; **no bytes are copied and no extra reference is created**, only the display position moves.
- **Coordinates**: write a source coordinate for `<src>` and a display coordinate for `<dst>`; inside a moved subtree you may move again (a second-level `map`).
- **Target collision**: when `<dst>` collides with a real entry **the rule wins** and the real entry is shadowed (measured: after `map /a /b`, `/b` shows `/a`'s content); one `<dst>` may be used by exactly one rule, refused during parsing.
- **Under a writable lens**: creates, deletes and renames made through `<dst>` are translated back onto the source entry; `..` stays inside the lens (it returns to `<dst>`'s parent directory); creating under a name a rule already occupies gives `EEXIST`, and nothing can be created inside a purely synthesized directory. The rename trap: rules match path text, so once the source directory is renamed the rule points at nothing.

```text
map /docs/2026 /archive/2026   # /archive 自动合成；/docs/2026 原位置不再出现
map /docs/2025 /archive/2025   # 多行独立；每条 dst 必须不同
```

#### ⑥ · link ·: one source entry, two display places

- **Semantics**: `<src>` is kept and simultaneously displayed again at `<dst>` (a directory can be linked too, showing its whole subtree); both places point at **the same source directory entry** (the same inode), copying no bytes and creating no extra reference (`refs.db` unchanged).
- **Different from a real hard link via `ln`**: `ln` **inserts a new row** into the metadata tree, so deleting one place leaves the other intact; a `link` rule **creates no row**, the two places are two display slots of one row — **a delete or rename in either place changes the other in step**.
- **Target collision / no good for isolation**: when `<dst>` hits a real entry the rule wins; both places share one source, so deleting one deletes it from both — use `map` to "move it away" and a fork for an independent tree.
- **`..` returns to the source parent**: `link` preserves the source identity (it rewrites neither the name nor the parent), so `cd ..` inside `<dst>` lands in the **source parent directory** — path resolution walks real coordinates.
- **Typical uses**: a shortcut entry (`link /projects/2026 /latest`), hanging the same directory under two business prefixes.

#### ⑦ Synthesized directories: directories a rule creates out of nothing

- **Who generates them / their attributes**: every nonexistent parent level along the `<dst>` path of a `map`/`link`; a virtual inode (issued downward from `i64::MAX`, measured: after `map /raw /archive/raw` the inode of `/archive` is `9223372036854775807`), `0755`, `nlink 2`, `size 4096`, owner = the mounting process, time = the moment the lens was created.
- **Listable, cd-able, stat-able; not mutable**: creating inside a purely synthesized directory and deleting or renaming a scaffolding directory both give `EPERM`; a name that does not exist under a virtual parent gives `ENOENT`.
- **Names taken by rules / real directories are reused**: creating or renaming onto a display name already used by a rule returns `EEXIST` (otherwise the new entry would be hidden behind the rule leaf); when some parent level of `<dst>` really exists in the source tree and is not filtered out, its real attributes are reused and nothing is synthesized.
- **The invalidation boundary on a shared meta-server**: invalidation pushes for entries under a synthesized directory are broadcast by source path and may fail to hit the lens coordinate; use `--no-cache` when you need strong consistency (same as §14.5).

#### ⑧ Write semantics: how rules translate inside a writable lens

First be clear about which tree: **a server-side derived mount is always `EROFS`**, so the `EPERM`/`EEXIST`/`ENOENT` below never occur there; they apply to a client `--layout` layered on a writable base view (or on a fork whose structure is writable).

| Operation | Result | Reason |
| --- | --- | --- |
| create inside the whitelist / inside a moved-in subtree | ✓ lands in the source directory | the source path is writable (inside `only`, or the source subtree of a `map`/`link`) |
| create inside a purely synthesized directory | `EPERM` | there is no source anchor, the entry has nowhere to be stored |
| create/rename onto a display name a rule already uses | `EEXIST` | the new entry would be hidden behind the rule leaf |
| create inside an ancestor `only` lets through (outside the whitelist) | `EPERM` | the new name would never appear where users look |
| delete / rename through a `map` target | ✓ changes the source entry | the display coordinate is translated back to the source coordinate |
| delete/rename a synthesized scaffolding directory | `EPERM` | it comes and goes with the rule, there is no source row |
| operating on a nonexistent name under a virtual parent | `ENOENT` | there is no entry behind the rule |

#### ⑨ Combination precedence and the measured matrix

**Precedence, in shorthand**: ① rule leaves and synthesized directories come before a source child of the same name (`lookup` order: rule leaf → synthesized directory → source child); ② `hide` before `only`; ③ `map` takes the source slot away, `link` does not; ④ the rule leaf itself is unaffected by `hide`/`only`, but its subtree is filtered by **source coordinate**; ⑤ on a `<dst>` collision the rule wins and the real entry gives way; ⑥ a duplicate `<dst>` is refused during parsing.

| Rule combination | Displayed result (baseline: `/a/1.txt`, `/a/sub/2.txt`, `/b/3.txt`) | Explanation |
| --- | --- | --- |
| `only /a` + `hide /a/sub` | `/a` `/a/1.txt` | `hide` precedes `only` and cuts only the subtree |
| `only /a/sub` | `/a` `/a/sub` `/a/sub/2.txt` | ancestors are let through, sibling entries are not |
| `map /a /x/a` + `hide /a/sub` | `/b` `/b/3.txt` `/x` `/x/a` `/x/a/1.txt` | `hide` uses source coordinates, so it still works inside the moved subtree |
| `map /a /x/a` + `hide /x/a/sub` | `/x/a/sub` `/x/a/sub/2.txt` still there | writing `hide` at a `dst` coordinate does nothing to a moved subtree |
| `only /b` + `map /a /x/a` | `/b` `/b/3.txt` `/x` `/x/a` … | the `dst` of `map` is not trimmed by `only` |
| `hide /a` + `map /a /x/a` | `/x` `/x/a` | the leaf is there, the subtree empty (`hide` and `map` each take effect on their own) |
| `map /a /b` (the `dst` collides with the real `/b`) | `/b` `/b/1.txt` `/b/sub` `/b/sub/2.txt` | the rule wins, the real `/b` is shadowed |
| `link /a /b` (the `dst` collides with the real `/b`) | the whole `/a` + the whole `/b` | the `dst` rule wins and the `src` is still kept |
| `only /a` + `link /a /c` | the whole `/a` + the whole `/c` | the source slot of a `link` is not trimmed by `only` |
| `map /a /x/a` + `map /a/sub /y` | `/x/a/1.txt` + `/y/2.txt` | nested moves: `src` uses source coordinates, and the child disappears from the moved parent |
| `map /a /x/a` + `map /a/sub /x/a/sub2` | `/x/a/1.txt` + `/x/a/sub2/2.txt` | a `dst` may be written inside a parent that was itself moved |
| `hide /a` + `link /a /b` | `/b` (empty) | the leaf is there, the subtree cut empty by `hide` |
| `only /` | the whole tree | show everything |

#### ⑩ Troubleshooting list: a rule that seems to do nothing, check these eight things first

| Symptom | The likeliest cause / what to do |
| --- | --- |
| the rule does nothing at all | `<src>` is not the base view's display path (check with `list_view_tree`/`find` first); a tree brought in by `import` sits under the `/<directory name>` prefix; resolution never checks existence, so no error is raised |
| the target directory is still there after `only` | a feature: `only` filters source coordinates only, so the `dst` of `map`/`link` and the synthesized directories are not trimmed |
| `hide` does nothing to a moved subtree | `hide` must be written with the **source coordinate**; writing the `dst` is a no-op |
| you expected one place left and got two | `link` does not take the source slot away; use `map` to move |
| the error carries `line N:` | fix it by line number; note that "not an absolute path / contains `..` / missing path" come without a line number |
| the name contains spaces so no rule can express it | rules split on whitespace and cannot express it; use a fork plus a graft plan (split only on the first TAB) |
| the definition changed but the mounted client did not | a local `--home` mount resolves once at mount time and needs a remount; a mount served by `meta-server` is hot within ≤2s |
| writing a file inside a derived mount gives `EROFS` | by design: a derived view is always read-only, writes go back to the base view; for a writable shape use `--layout` (local) or a fork (structure) |

#### ⑪ Honest boundaries: rules are not a cure-all

- **Not a security boundary**: anyone able to mount the base name bypasses the lens and sees the whole tree; isolation comes from separate views plus token/API key ([§11](#11-·-shared-views-and-the-permission-model-·-advanced)).
- **Nothing can be invented, and there are no wildcards**: every rendered entry comes from a base-tree entry (or a synthesized directory); for "a new tree + a chosen subset + renames" use a fork (`--empty`) plus grafting ([§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork)), still with zero bytes copied. Several paths mean several lines, paths cannot contain spaces, and `.`/`..` are always refused.
- **One level of resolution only, and the source tree is untouched**: a derived view cannot be the base of another derived view, an alias cannot point at an alias; the four instructions affect display only and move neither the source tree's structure nor its bytes (except writes under a writable lens, which do change the source entry).

### 14.12 Hands-on recipes and best practices (complete frames and command sequences you can paste)

The earlier sections cover what can be done; this one gives the minimal copy-pasteable sequences in the order of one real wiring job — frame-level MCP examples, best practices for the everyday file operations, and the selection quick-reference. A reader who has come bottom-up to here should be able to run every block directly.

> **Two ground rules up front**: in this section every governance/operations command is literally identical, only the addressing knob changes — SQLite uses `--meta-dir`, PG switches to `--meta-store postgres://…`; there is exactly one flavor-specific refusal: the in-place `gc --data-dir` is a SQLite-only form; zero-copy `import --source` runs on all three flavors, but the bytes still land in the executing machine's local `--data-dir/blocks/` (§22.1).

#### Recipe 1: be an MCP client by hand (see what an agent actually says and receives)

`grovefs mcp` speaks **newline-delimited JSON-RPC 2.0** on stdio: one frame per line, in on stdin, out on stdout. Without an MCP client, a single terminal can simulate the agent's whole path (the frames below are byte-identical to the ones `.build-bin/test_mcp.sh` asserts on; the `jq -c` column has been indented for readability):

```text
# 拉起服务（db-path 指向含元数据树的根，定义与 fork 树按布局嵌在基目录或顶层）；下面以 “→” 发帧进 stdin，“←” 读 stdout 应答
$ grovefs mcp --meta-dir $BASE
# ① 握手：initialize 始终开放（即使服务端开了 --require-api-key）
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{
     "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"suite","version":"0"}}}
← {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18",
     "serverInfo":{"name":"grovefs",…},
     "capabilities":{"tools":{…},"resources":{…},"prompts":{…},"completions":{…},"logging":{…}},
     "instructions":"…”}}                    # 能力面全声明 + 给智能体的使用说明
# ② 握手完成通知：无 id，服务端永不作应答（协议硬规则）
→ {"jsonrpc":"2.0","method":"notifications/initialized"}
# ③ 发现：十个工具固定全集
→ {"jsonrpc":"2.0","id":2,"method":"tools/list"}
← {"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"alias_view"},… {"name":"validate_definition"}]}}
#   恰好：list_views / get_view / list_view_tree / define_derived_view / alias_view /
#         fork_view / graft_view / remove_view / preview_rules / validate_definition
# ④ 先探查再写规则：list_view_tree 返回挂载实际会显示的绝对路径（规则里就该用这些路径）
→ {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_view_tree","arguments":{"view":"team"}}}
← …"entries":[{"path":"/docs","kind":"dir","size":4096},{"path":"/docs/a.md","kind":"file","size":0},…]
#   注意 size 是元数据字段非字节数（目录 4096、文件 0）——要真实大小请挂载后 stat
# ⑤ 干跑：非法动词在落盘前就被抓住（行号定位）
→ {"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"preview_rules","arguments":{"rules":"bogber /x"}}}
← {"jsonrpc":"2.0","id":4,"result":{"isError":true,"content":[{"text":"bad layout rules: line 1: unknown layout verb 'bogber'"}]}}
# ⑥ 发布：治理失败也在结果内（isError + 与 CLI 逐字节相同的原文），只有协议层错误才走 JSON-RPC error
→ {"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"define_derived_view","arguments":{
     "name":"lens_release","base":"team","rules":"hide /photos/private"}}}
← {"…","result":{"content":[{"text":"defined derived view 'lens_release' over base 'team': 1 hide, 0 only, 0 reloc rule(s)\nnote: mounts of 'lens_release' are read-only (virtual shape) — write to base view 'team'"}]}}
# ⑦ 用户侧验收：无需任何本地规则文件，挂发布名即得形状
$ grovefs mount --view lens_release -m /mnt/rel --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key
$ ls /mnt/rel          # docs  photos（private 已被 hide 掉）；写进这棵树 → EROFS，去基名视图写
```

> **Two conventions for wiring it up:** ① configuring an agent takes one line: `"grovefs": {"command":"grovefs","args":["mcp","--meta-dir","/data/cluster"]}`, the client spawns it as a subprocess, with no registration or discovery step; ② once `--require-api-key` is on, put `apiKey` in the params of `initialize` (or have the operator export `GROVEFS_MCP_API_KEY` to pre-authenticate the whole service process), and before authentication `tools/list`/`tools/call` answer `-32001` (the refusal verbatim), while `initialize`/`ping` stay open so a client can complete the handshake and present its key. A zero-dependency stdio reference client ships with the repository in `skills/grovefs-mcp/scripts/mcp_call.py`, and `smoke.sh` self-checks the whole path.

#### MCP best practices

- **The fixed rhythm: explore → dry run → publish**: `list_view_tree` to get the real display paths (never guess) → `preview_rules` to check the rule text → `validate_definition` to run the entire definition through all governance guards (nothing written, refusal wording byte-identical to a real publish) → only then `define_derived_view`. That way a bad rule never lands on a production name.
- **Use `get_view` for read–modify–write**: before changing a published lens, read its `definition` text back and edit that, rather than rewriting from memory (`define` replaces the whole set, it is not incremental).
- **Hot effect depends on the entry point**: change a definition against a live `meta-server` and mounted clients swap shape automatically within ≤2s with no remount; a local `--home` mount resolves once at mount time, so it needs a remount.
- **Writes always go to the base-name view**: a derived mount is always `EROFS` (a hard contract); for "an organizable custom shape" choose a fork (structure writable, content read-only), for "a public name with the whole tree writable" choose an alias.
- **Control plane only is a feature, not a defect**: MCP does not mount and never touches bytes; when an agent needs the content it goes through the normal mount path, and the two sets of permissions are independent.

#### Recipe 2: everyday best practices for the core capabilities

| The operation | Recommended way | Avoid / why |
| --- | --- | --- |
| editing files inside a mount | `vim`/`sed -i`/rsync as usual — renames and replacement-style writes all go through a full POSIX transaction (unlink+create, same key, a new reference) | no special workaround needed; hardlink counts and reference counts stay correct under rename-replacement (pinned by the posix/edge suites) |
| bulk writes of large files | just write sequentially (no manual file splitting, the client does the block division itself). What must be said honestly is where the "fast" comes from: the two thresholds for chunked parallelism (reads ≥1MiB, writes ≥4MiB) are at the scale of a **single backend call**, and the call size on a mount is decided by the kernel — measured on this machine a mount READ is always 128 KiB (raising `dd bs` to 4 MiB does not change it) and writes come back at 1 MiB, `io.remote.chunked` stays 0, so large files on a mount take the single-request path and throughput is set by kernel readahead and `--threads` | do not expect "turning `dd bs` up to ≥1MiB" to trigger chunked concurrency — that size never reaches the backend; the thresholds are built-in constants and are not tunable either. To genuinely make large reads faster: stripe across several data-servers (assigned by offset, which mounts benefit from on writes too), deploy closer, or change the link |
| bringing an existing directory under management | prefer `grovefs import` (same-disk hardlinks, zero copy, re-runs incrementally); across disks it copies. The PG / treedb backends run it directly too (nodes go into their own backend, bytes still hardlink into this machine's `--data-dir/blocks/`), provided it runs **on the machine that holds the data root**; if the bytes are not local, pour them in over the mount with rsync (§14.7), or `import` locally as a staging step and then land them in three moves via `view export` / `view --meta-store postgres://… import` (§14.8.2) | do not copy files into `blocks/` by hand: the tree does not recognize objects with no `data_ref`, and it breaks the bucket layout |
| several people sharing one tree | point everyone at **the same manager deployment** (the roster resolves the same meta) with the same `--view`, and sharing works out of the box; split responsibilities with view-bound/read-only keys (`apikey create --for mount --view V [--ro]`) | do not "each keep a local copy" and synchronize — forking is exactly what the central authority exists to remove |
| publishing a dataset publicly | the base view takes the writes and you only ever hand out the derived name/alias; if a public name leaks, rotate it atomically with `alias --retire` | a lens is a display layer, not a security boundary: hard isolation needs a separate view + token/key |
| backup | `rsync -a -H` for `blocks/`; SQLite stopped for writes or `.backup`/`VACUUM INTO`; PG goes to `pg_dump`/streaming replication; per-view migration uses `view export/import` plus a separate copy of `blocks/` | never copy a `.db` while there is write activity (an inconsistent WAL); never carry the HA `epoch` to the old primary with a whole-directory copy |
| coordinating concurrency (several machines not stepping on each other) | use `flock`/`fcntl` advisory locks directly, centralized through the meta-server across processes and machines | do not rely on the built-in mutual exclusion of non-cooperating applications (cp/dd) — advisory semantics match NFS and require the caller to lock deliberately |

#### Recipe 3: a one-table selection for the key capabilities (an advanced decision quick-reference)

| Decision point | Option A | Option B | The line |
| --- | --- | --- | --- |
| metadata backend | SQLite (default) | PostgreSQL `--meta-store` | only go to PG for database-level HA/PITR or **write parallelism** in the metadata (measured on one rack: ~4.6k vs ~0.8–1.1k ops/s, a 4–6× gap) — see [§22.1, the big table](#22-·-command-quick-reference-·-everyones-cheat-sheet) |
| admission gate | `--token` shared passphrase | `--require-api-key` per caller | need to know "who is accessing", need auditing, need to kick one party out → keys; otherwise a token suffices |
| custom shape | the client's `--layout` lens | a server-side `view define` derived view | a quick look on your own machine (real entries directly writable) vs centrally governed distribution (read-only) |
| consistency | real-time invalidation pushes by default | `--no-cache` zero caching | the default push already guarantees A writes B sees (the freshness suite: <500ms); go strict only if the extreme writeback race window must be eliminated |
| HA | async (RPO≈500ms) | `--sync-repl` (RPO=0) | pay the synchronous RTT only if losing the last half second is unacceptable; anti-split-brain requires the `--witness` arbiter |
| data distribution | a single data address (resolved by the roster) / one `--data-dir` | `manager define --data A,B` comma list striping / several disks | stripe only when you need **aggregated capacity** across nodes; a single link gains no throughput from it (the honest §13.2 measurement) |

[← previous**§13 Data processing and GC**](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced) · [next chapter →**§15 Operations and verification**](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced)

## PART IV · Operations

What to watch daily, where to look when something breaks, how to restore from a backup, how to rotate credentials, and how to accept after a change.

## 15 · Operations and verification: logging / monitoring / troubleshooting / regression · advanced

> **Chapter goal** know where the four kinds of logs go, how `--stats` pinpoints a slow stage, how a symptom routes to the chapter that handles it, and how to run the regressions. **Prerequisite** a deployed stack from §5/§6 (or §2's minimal local cluster). **Skippable** readers who only want commands go straight to the symptom routing table §15.4 and §16.7.

### 15.1 The mount lifecycle: unmounting, the background process and where logs go

```text
$Y umount --mountpoint /mnt/alice     # 卸载(后台挂载进程随之退出)
fusermount -u /mnt/alice              # 等价(前台挂载则 Ctrl-C 即卸载)
ps aux | grep grovefs                  # 查看在跑的 server / mount
```

> **A mount goes to the background by default**: `mount` re-execs itself into a detached session process and returns only once the mount point is genuinely live in `/proc/mounts` (scripts need no sleep-and-poll), printing a single summary line on the terminal (with the pid and the log path); the background process appends its output to `--log-file` (default `$TMPDIR/grovefs-mount-<mountpoint>.log`, `--log-file /dev/null` silences it completely), and `grovefs umount -m MP` unmounts and terminates it. `--foreground` keeps the traditional terminal-attached mode (needed by systemd `Type=exec` units and by debugging). Kernel-implementation note: the session still uses the blocking `Session::notifier() + run()` — **do not** use `spawn + BackgroundSession::join()` as a blocking wait, because `join()` unmounts immediately.

> **Unmounting is not stuck behind in-flight I/O (lazy unmount as the backstop)**: when the background mount process receives SIGTERM/SIGINT (from `grovefs umount`, **and from the self-unmount when its credential is revoked**), it **goes straight to `fusermount -u -z` (`MNT_DETACH` lazy unmount) with a bounded 2s timeout** rather than first trying a plain `fusermount -u` — because on a busy mount the plain `-u`'s `umount(2)` **blocks indefinitely inside the kernel** (draining waits for requests ⇄ invalidations against the busy directory ⇄ new requests queuing — a revocation that lands on live traffic locks up its own teardown exactly this way). If even the lazy unmount errors or times out, an **independent watchdog retries `-u -z` every 500 ms, at most 30 times (≈15 s)**, checking `/proc/mounts` after each attempt until the mount point is gone. A lazy unmount does not block on busy references; once the last opener leaves, the kernel aborts the leftover requests and the mount point eventually drops; and if nothing works it keeps serving (a reported error is recoverable, a dead endpoint is not). Effect: even a revocation under traffic cleanly self-unmounts within 20s.

> **Server-side resources are released automatically after a mount client exits or loses the network**: a mount registers as one subscription session on the meta-server, and that session pins the view engine (on a PG backend ≈ the write floor plus the read floor, by default 8 write + 4 read connections) against idle eviction. The release timing of the three exit paths (measured on four machines): **① a normal unmount / the process is killed**: the kernel's FIN/RST arrives at once, the session is removed and the connection thread exits, released in **seconds**; after the last session disconnects the engine is evicted per `--engine-idle-secs` (default 300s, the example deployment in this booklet uses 8s) and its PG connections are handed back. **② the client loses the network, power or is suspended (a half-open connection with no FIN/RST)**: all long connections (the event subscription, the reused work connections, the data pool, the primary/standby peer, the control plane) enable **TCP keepalive (probing every 10s after 60s idle, disconnected after 6 consecutive failures ≈ detected in 2 minutes)**, and once the kernel drops them the blocked read returns a timeout error and follows exactly the same cleanup chain as ①; measured, after a bidirectional DROP the server's connections, threads, subscription table and engine are all released in **151s**, with the data-server releasing its pool connections in step. **③ client self-healing**: the mount process also detects dead links through keepalive, the subscription thread backs off and reconnects automatically, and once the network returns invalidation pushes **converge again within milliseconds** (measured: an overwrite visible in 9ms). Version boundary: a binary without keepalive pins the engine indefinitely on path ② and leaks threads/fd — client and server must be the same version, upgrade following the §5.4 template. Platform clients (the sibling `grovefs-client` repository, which opens no socket of its own and reuses the same connection layer): the **macOS** build (`remote-only,fuse-bridge`) carries full local keepalive; the **Windows WinFsp** build (`remote-only`, by design independent of libc) sets no local probe, but the **server-side release** of a half-open connection is guaranteed by the keepalive the server applies on accept, regardless of the client platform.

### 15.2 Log management: the four log classes, their destinations and how to collect them

First be clear about "where the logs are", otherwise troubleshooting has no aim. GroveFS has no central log service, but the destination of all four outputs is fixed:

| Log class | Destination | How to read it |
| --- | --- | --- |
| **the background mount process** (the default form) | `--log-file`, by default `$TMPDIR/grovefs-mount-<mountpoint>.log` (append mode); `--log-file /dev/null` silences it completely | `tail -f /tmp/grovefs-mount-mnt-alice.log`; at mount time the terminal prints a single summary line (with pid and log path) |
| **foreground services and mounts** (`--foreground`/systemd) | stderr, collected by journald | `journalctl -u grove-meta-server -f`; the level comes from `RUST_LOG` (tracing's environment filter, default `warn`, `info` recommended for ordinary operations — add `Environment=RUST_LOG=info` in the unit; `debug` only briefly while debugging, the per-frame volume is large) |
| **credential call audit** (who opened which door, when) | the control-plane database: `<meta-dir>/meta/_control/api_keys.db`; on PG, `grovefs_control.mcp_calls` | `grovefs apikey calls --limit 20` (mount connections and governance calls share one table, refusals and their reasons included) |
| **telemetry reports** (opt-in) | stderr at unmount/exit; `--stats-file` adds periodic flushing to disk | see §15.3 |

The keyword-to-action table is in [§16.1](#161-daily-inspection-and-log-keywords) (daily inspection) and [§16.7](#167-troubleshooting-quick-reference) (the fault quick-reference); the two most frequently needed: `access refused by the server … unmounting` (the credential was revoked, the mount self-unmounted cleanly, expected behavior) and `meta HA: promotion refused/deferred` (the arbiter refusing a second primary, normal).

### 15.3 Performance monitoring: measured data instead of guessing

- **An instant check-up (opt-in telemetry)**: add `--stats` when mounting, and for standing sampling `--stats-interval 60 --stats-file /var/log/grovefs-alice-stats.log`; while running, `cat <mountpoint>/.grove-stats` is the current report (this control node exists only when enabled). The report is grouped into the four sections `[op]`/`[io]`/`[meta]`/`[counters]`, each line giving one stage's `ops/p50/p90/p99/max/mean/total_s/bytes` (µs); the stage name is itself the diagnosis: `read.backend_total` slow → the data plane/network, `meta.create` slow → the metadata database, `io.remote.pool_wait` slow → the connection pool is too small, `db.pg_ssi_retry` high → PG serialization conflicts. The full field list and a real echo are in [§19](#19-·-authentication--read-only--performance-mechanisms-·-expert) and [USAGE.en.md §6.1](../USAGE.en.md); end-to-end acceptance is proven by `.build-bin/test_stats.sh`.
- **The kernel negotiation is visible**: every mount (whether or not `--stats` is on) unconditionally prints `grovefs FUSE caps granted: …`, listing bit by bit what this machine's kernel actually granted (`ASYNC_READ`/`BIG_WRITES`/`WRITEBACK`/`ATOMIC_O_TRUNC`/`READDIRPLUS`…) — check here first for behavioral differences between old and new kernels instead of silently assuming the best case.
- **Health at the system level**: there is no central metrics endpoint (not implemented, stated honestly); the criteria are: the process is active + the port is listening + `findmnt` shows the mount + no new anomalous lines in the logs + `df` (real capacity aggregated through `statvfs`) shows no abnormal growth.
- **A/B baselines**: `bench.sh`/`bench_threads.sh`/`bench_striping.sh`/`bench_remote.sh`/`bench_locks.sh` under `.build-bin/` can be re-run (the same suite can also be skipped with `SKIP_BENCH=1 run_all.sh`); the tuning methodology and the measured floors are in [§21](#21-·-performance-tuning-methodology-·-expert).

### 15.4 Something broke, where do I look? (symptom routing)

| Symptom | Look at first | Deeper section |
| --- | --- | --- |
| the mount command errors out and will not mount | the refusal text verbatim (the four classes: token/key/view name/port) | [§16.7](#167-troubleshooting-quick-reference); for credential cases [§14.9.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced) |
| mounted but you cannot see the files the other side wrote | whether either side's log has `invalidation listener stopped`; whether the token changed | [§12](#12-·-cross-client-consistency-·-advanced); for the extreme race window the compatibility switch is `--no-cache` |
| slow (ls / reads and writes) | use `--stats` to pin the stage, then look at the granted caps | §15.3; the tuning route is [§21](#21-·-performance-tuning-methodology-·-expert) |
| clients disconnect or hang after a service restart | automatic failover when a failover list is configured; otherwise a remount restores it | the three procedures in [§16.3](#163-the-three-recovery-and-node-repair-procedures); [§18](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert) |
| the disk did not grow but the object directory got bigger | the cross-view ledger over-counted (an out-of-band db deletion) | [§13.3](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced): `refs --meta-dir D rebuild`; on PG add `--meta-store postgres://…` and run the same command (recomputes `grovefs_refs.holders` from the live trees) |
| you changed code/configuration and need to accept | `run_all.sh` GREEN across the board | §15.5; the post-change regression for maintenance work is [§16.8](#168-honest-words-on-capacity-and-reclamation--post-change-regressions) |

### 15.5 Regression verification

```text
export LC_ALL=C LANG=C                                # 仓库根目录下执行；PKG_CONFIG 不必设（run_all.sh 里那行 shim 导出对构建无影响）
bash .build-bin/run_all.sh                # 全板 49 段 = 48 门控 + bench
                                          #   build unit
                                          #   posix edge e2e remote errors resilience concurrent
                                          #   metasrv ha striping locks freshness disp_fresh
                                          #   layout fork forksrv viewrm gc gcremote shard_gov xfer
                                          #   bwlimit migrate import govcheck govtime
                                          #   grovesci mcp apikey ctlplane web mountkey manager config
                                          #   pg pg_parallel evict control client stats
                                          #   treedb treedb_balance govcheck_treedb
                                          #   govtime_treedb locks_treedb treedbmatrix
                                          #   bench(只打吞吐,不门控)
SKIP_BENCH=1 bash .build-bin/run_all.sh   # 同上,去掉 bench
SKIP_LINT=1  bash .build-bin/run_all.sh   # 同上,去掉 clippy 面矩阵(其余编译腿照旧门控)
```

What the `build` stage gates is more than compilation: `cargo clippy … -- -D warnings` runs **across the whole feature surface** — the default surface (`native,web`) with `--all-targets` (lib + binaries + every integration test), the four surfaces `native`, `native,web`, `remote-only`, `remote-only,fuse-bridge` with `--lib` (their integration tests are native-only and cannot even be linked, which is a known seam rather than a lint verdict), and the `treedb` surface likewise with `--all-targets` when `FEATURES_TREEDB=1`. **Running one surface is not enough**: which code a feature surface compiles varies with the surface, so a lint that explodes only on the binary surface, or only on the client surface, is completely invisible from another one; and a board that never compiled `treedb` will not turn red over a dependency it never built.

#### The two-engine completeness matrix: one governance sequence, run once per backend

`bash .bneck/engine_matrix.sh` executes **the same sequence of governance commands** on SQLite and on PostgreSQL respectively and lays **20 capabilities** side by side in one table: **OK** = this flavor supports it, **REFUSED** = deliberately unsupported on this flavor (quoting the refusal text), **ERROR** = a gap. `gc` takes two rows — the in-place `--data-dir` form and the remote `--data-servers` form — because the former can naturally only ever land on SQLite while the latter walks the same table on both flavors; `du` also takes two rows: being able to measure, and how it answers when the name does not exist at all. This is a pure governance sequence **without FUSE**, so the source of `graft` is a hand-written seed dump (with empty `data_ref`, measuring tree movement only); the bytes-and-ledger path belongs to `forksrv`/`xfer`. Afterwards the two storages are checked to be genuinely empty — `rmbase` is a row of the table rather than a wrap-up detail, because an engine that cannot delete, or a suite that leaves a schema behind, counts as a gap and must show up in this table. Latest run: all 20 rows OK/REFUSED, **no ERROR**, `TEARDOWN CLEAN` (0 sqlite tree files, and the pg schemas and ledger back to **baseline** — the database is shared, so what is measured is "nothing extra left over").

> **This table answers "can it run", not "how to write it"**: the command shape of the same task on the two flavors, and the 2 cases where only one of them can do it, are in [§22.1, the big table](#22-·-command-quick-reference-·-everyones-cheat-sheet); why you would pick one flavor is in [§4.1](#4-·-production-topology-central-storage--multi-client-lan-mounts-·-beginner).

| Capability | SQLite | PostgreSQL |
| --- | --- | --- |
| `view create` (builds the base tree) | OK | OK |
| `view define` (a server-side derived lens) | OK | OK |
| `view alias` (a pure alias) | OK | OK |
| `view fork` (an independent metadata tree) | OK | OK |
| `view list` (definitions + bare base views) | OK | OK |
| `view export` (a metadata dump) | OK | OK |
| `view import` (a dump → a tree) | OK | OK |
| `view import --as-fork`(dump → fork) | OK | OK |
| `view import` (a hand-written seed dump) | OK | OK |
| `grovefs import` (a directory → a view, zero-copy) | OK | OK |
| `view graft` (grafting a chosen subtree onto another tree) | OK | OK |
| `refs rebuild` (recomputing the cross-view ledger) | OK | OK |
| `gc --data-dir …` (scanning this machine's `blocks/` in place) | OK | REFUSED |
| `gc --data-servers …` (orphans enumerated through data-servers, `--apply` included) | OK | OK |
| `du` (total bytes: the tree comes from the backend, the bytes from data-servers) | OK | OK |
| `du --view <a name that does not exist>` (the no-tree guard) | REFUSED | REFUSED |
| `apikey list` (the credential registry) | OK | OK |
| `apikey calls` (MCP call auditing) | OK | OK |
| native HA (`--role standby`) | OK | REFUSED |
| `view rm --base` (taking the tree apart together with its bytes) | OK | OK |

The "OK" on the `apikey`/`audit` rows means **the same two commands with two destinations**: SQLite writes `<meta-dir>/meta/_control/api_keys.db`, PG writes the `grovefs_control` schema; the trees of `du`/`dumiss` also come from those two places (the bytes are always asked from the data-server).

The remaining REFUSED entries come in two shapes, both of them **design boundaries** rather than gaps, each with its "why" and its alternative (written out row by row in §13.3): an **operations surface running on a local data root** (`gc --data-dir`, scanning page files in place) inherently depends on "tree and bytes on the same machine", and on a PG deployment the bytes belong to the data-server, whose counterpart form is the remote `gc --data-servers` (OK on both flavors); a **backend-specific operations surface** is native HA (SQLite file snapshot forwarding). Directory zero-copy ingestion `grovefs import` is not among the refusals (OK on both flavors in the matrix): what it requires is "run on the machine that holds the data root", not "must be SQLite" — nodes go into their own backend while the bytes still hardlink into this machine's `--data-dir/blocks/`; when the bytes are not local, use `rsync` over the mount, or the three steps "local `import` → `view export` → `view import`" (§14.7/§14.8.2). What the two flavors share is **the control plane + trees + ledger + base-view teardown + fork/graft + export/import/`--as-fork` + directory zero-copy ingestion + remote gc + du + apikey/audit**, i.e. the part any metadata engine needs at a minimum (asserted per flavor by the three e2e suites `forksrv`/`xfer`/`gcremote`). The cross-machine item has its own test, `.bneck/pg_view_teardown.sh` (PG's transactional deletion and repairing the ledger in both directions, 44 pass).

> **What `du` answers for "the name does not exist" is the same refusal sentence on both flavors**: a nonexistent view name is explicitly refused and never confused with "a genuinely empty view" (pinned by the matrix's `dumiss` row), and both reach that verdict **without writing a single key**: ``error: no tree for view 'mxnone' in <store> — `grovefs view create --view mxnone` makes one, and `grovefs view list` shows the names that exist``. A measurement tool must not report "a misspelled name" as "empty".

#### What each specialized suite proves

The board has 47 gated stages (build + unit + 45 suites; `bench` is reference-only and not gated); six of them belong to the experimental backend — `treedb` is a shape self-check of 76 assertions (the offline access surface refusing, where the instance registry lands, `fork`'s tree creation / mounting / content gate / deletion, plus the three arms of `rmdir`: an empty directory deletes, a non-empty one refuses with `ENOTEMPTY`, and the whole tree goes with `rm -r`), `treedb_balance` is dual-instance placement and load balancing with 52, `govcheck_treedb` replays the governance verbs cell by cell with 21, `govtime_treedb` covers the governance clock window with 3 plus 2 honest SKIPs, `locks_treedb` covers record-lock refusal cell by cell with 6 plus 9 honest SKIPs, and `treedbmatrix` replays the `posix`+`e2e` assertion matrix label by label over `--meta-store treedb://` with 51 (= 51 OK + 0 SKIP + 0 FAIL, hardlinks becoming real on this backend — since engine v0.5.0 there is `Op::Link`, and the access side passes `link_node` through, so it is gated on the **measured triple** `pass=51 fail=0 skip=0` and any change to that triple turns red; a real run needs `FEATURES_TREEDB=1`); all six SELF-SKIP entirely in a default build; the fifteen specialized suites below each pin one class of contract (open them for the assertion detail).

**Assertion counts: layout 83 / fork 76 / viewrm 42 / gc 42 / migrate 74 / import 38 / mcp 78 / apikey 61 / mountkey 76 / web 201 / config 37 / pg 77 / control 16 / bwlimit 17 / client 60**

the `layout` suite, 83 e2e assertions on display lenses (hide/only/map/link + pass-through create and delete + scaffolding guards + server-side derived views including a derived mount being read-only [remote/local] + pure aliases [whole tree writable / the real name refused for mounting · remote and local · the chain and derived-target guards · removing an alias restores mounting by base name · the atomic rotation `--retire` with zero window], see [§14.5/§14.6/§14.8](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)); the `fork` suite, 76 e2e assertions on independent metadata trees (creation / guards / an `--empty` empty seed + `view graft` grafting [a stdin plan · renames · directory subtrees · a same-name batch refused · `--skip-existing`] / bare base views being listed / `apikey list --view` filtering / mounting through both the local and the `meta-server` paths [structural writes allowed, content `EROFS`, truncation refused] / deletion isolation and the ledger / `view rm` deleting the tree and rebuilding the ledger, see [§14.8.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)); the `viewrm` suite, 42 e2e assertions on deleting a whole base view (the four guards / shared bytes surviving the deletion / release only when the last namer dies / the separated root `--data-dir` / an empty tree on remount after deletion, see [§14.8.3](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)); the `gc` suite, 42 e2e assertions on the offline orphan-object audit and reclamation (a clean database only scans / pages of an out-of-band deleted tree first count as ledger-held and are not deleted / they become orphans after `refs rebuild` / the age gate protects fresh pages / `--older-than 0 --apply` really unlinks / stray files outside the bucket layout are reported but never deleted / a live mount of this database refuses `--apply` while the same view name in another database is not blocked / a zero-intersection `--data-dir` refuses to delete and `--force` crosses only that gate / PG and an illegal duration are refused / the `--json` field shape, see [§16.8](#168-honest-words-on-capacity-and-reclamation--post-change-regressions)); the `bwlimit` suite, 17 e2e assertions on content bandwidth shaping (under `--bw-read 8M` a 24MiB sequential read/write is pinned above a ≥1.4s floor while an unthrottled mount of the same view is markedly faster / the bytes stay byte-perfect after throttling / the `GROVEFS_BW_READ` env fallback / `--bw-read 0` = unlimited / an illegal rate is refused at parse time / `--bw-write` idles on a read-only mount, see [§19](#19-·-authentication--read-only--performance-mechanisms-·-expert)); the `migrate` suite, 74 e2e assertions on metadata migration (`view export` producing host-agnostic JSONL [no absolute paths / hostnames / blocks paths] / after importing into another absolute path the id·inode·hardlink·mode·ownership·symlink fidelity / the ledger rebuild / atomic replacement [a failure does not harm the old tree] / `--as-fork` restoring fork semantics while sharing bytes / several base views staying independent, see [§14.8.2](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)); the `import` suite, 38 e2e assertions on zero-copy import (hardlink pass-through / mtime fidelity / GC not harming the source / incremental re-runs / combined with derived views [read-only], see §14.7); the `mcp` suite, 78 e2e assertions on the agent governance interface (handshake / tool discovery (with the instructions naming all ten tools) / customizing the data listing with inline rules / path exploration and shape preview / pre-publish dry-run validation [every governance guard run, nothing written] / the gapless alias rotation / `fork_view` building an independent tree / an empty fork `seed:false` + `graft_view` grafting with renames / the 11 refusal texts of the graft guard surface (self-graft · an empty plan · `..` · the root path · a base view missing `src` · a target or source that is derived or an alias · a nameless tree · an illegal name · the same-name rollback · `skip_existing` skipping) / the resource surface `grovefs://guide`·`grovefs://views`·a single view's definition and the tree drill-down with `?path/&depth/&max=` (byte-identical to the tool reply) / the two prompt playbooks / role-aware completion / tool annotations and outputSchema / protocol version negotiation with the missing-parameter and mistyped-name self-correction texts / byte-identical wording with the CLI / notifications left unanswered and recovery after an illegal frame, see [§14.9](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)); the `apikey` suite, 61 e2e assertions on API key authentication and call auditing for the MCP interface (minting / listing / no plaintext on disk but an `sbx1` envelope and a 0600 `store.key` / the `secret` read-back byte-identical to what `create` printed · an unknown id refused · after rotate it follows the new secret / no key refused · a wrong secret refused · a correct key admitted / call attribution / revocation effective immediately with the row kept / revocation by short id prefix / env pre-authentication / `list --view` filtering / the no-gate-by-default regression / `set-ro` flipping ro↔rw in place · still authenticating after the flip · an unknown id erroring / short form 16+32 hex · a long-form key authenticating just the same · `rotate` keeping the id and swapping the secret with the old secret refused immediately · `list --label·--owner·--scope` filtering / `create --note·--ttl` echoing the remark and the server-computed term · `list` carrying both on the row · the key column being the **stored** head-and-tail fingerprint rather than a secret (no plaintext on disk, the fingerprint itself is stored and never reverse-derived on read) · `list --note` substring filtering without false hits / `update` touching only the two ledger fields, remark and term (clearing the remark, `--ttl never` removing the term, and refusing outright when neither flag is given) / a key past its term listed as `EXPIRED` and no longer authenticating at any gate · a new `--ttl` being the revival path of that same key · `update` refusing a revoked id, see [§14.9.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)); the `web` suite, 201 e2e assertions on the web console (the install-time `--admin-user`+`--admin-password-file` seeding the first administrator only while the account table is empty, with a missing side or an empty password file refusing to start and the port never opened / the gateway refusing **before startup** (no `--control-server`, no credential, an invalid credential, a routable address without `--allow-insecure-http`) and `--session-ttl 0` refused / the SPA and the security headers with no anonymous capability / the two wrong-login replies byte-identical / CSRF·Origin and the op whitelist (`gc.scan`·`gc.apply`·`refs.rebuild`·`view.rm_base`·`fork.graft` not passing the routing, `login` not a routable op) / headless account creation and granting, a password too short or equal to the account name both refused, and the three control-plane databases `api_keys`/`refs`/`web_accounts` never being treated as views by any enumerator / a granted account **going through the page path** governing its own base view and family (a fork appearing exactly once in `view.stats`' family) and minting keys only for its own view, rotating the secret of its own key through the page route `apikey.rotate` (the id unchanged, the new plaintext only in the reply and in **the ciphertext copy the owner can open**, with neither plaintext findable in the database) while rotation across accounts is refused, and deployment-level verbs refused / withdrawal taking effect on the **next call** / the audit attributing to a person as `account@ip` / the export·import round trip over both routes / disable and the last-administrator guards / login rate limiting per client IP: the 6th attempt gives 429 with `retryAfter` **even when the password was right** / the same install flag on restart neither seeding twice nor locking itself out, while a different `--admin-user` refuses to start and does not open the governance port / the two arms of the pinned connection (the default arm keeping at least 1 live connection to the governance port, the `GROVEFS_GATEWAY_CTL_PIN=0` arm keeping 0, while both arms answer the same op byte-identically) / `store.info` publishing the `pgInstances` key (null on SQLite, an instance ledger on the multi-instance flavor: name + placement count + control-plane marker) and `backendLayout` (the Overview page's anchor label renaming with the backend) / the delivered bundle really containing the cross-page jump strings (key↔view, audit↔entity) in both dictionaries, see [§14.9.3](#1493-managing-views-and-keys-in-the-browser-and-parceling-base-views-out-to-accounts-the-web-console--·-grovefs-web-·-)); the `mountkey` suite, 76 e2e assertions on revocable mount credentials (scope minting and typo refusal / six classes of refusal reason entering the protocol / admission and the env fallback (no secret in argv) / connection audit down to a specific key and view / bidirectional scope isolation / revocation sealing live mounts with no dirty endpoint / other keys unaffected / token and key gates AND'ed / the data plane's independent gate / failover carrying the credential / no regression on the ungated default path / a view-bound key refused across views with audit attribution / a read-only key enforced server-side with writes refused / `set-ro` on the same live mount rw→ro refusing writes · ro→rw allowing them · no reconnect and no remount · a revoked row not coming back to life, see [§14.9.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced) and [§19](#19-·-authentication--read-only--performance-mechanisms-·-expert)); the `config` suite, 37 e2e assertions on command-line slimming (an auto-loaded `KEY=VALUE` configuration file and the env fallback: the flag > env > file > default priority chain (GROVEFS_HOME / GROVEFS_MANAGER / GROVEFS_ROSTER_KEY_FILE / GROVEFS_DEPLOYMENT / GROVEFS_TOKEN / GROVEFS_META_DIR) / parsing boundaries (comments, an `export` prefix, quoted values, a warning then ignoring of non-`GROVEFS_*` keys, warnings locating the bad line, an unreadable explicit `$GROVEFS_CONFIG` not being fatal) / a real FUSE mount behind a token gate driven purely by the file with no coordinate on the command line at all, see §2); the `pg` suite, 77 e2e assertions on the PostgreSQL backend (besides single-view CRUD/rename/hardlink and cross-client convergence, section 8 pins the multi-instance registry and the switching mechanism: the startup banner reporting two instances, automatic placement landing on main, `--pg-instance team` landing on the team database, cross-instance mounts reading and writing through the **same** meta-server, after rm the schema and the placement row being cleared together, an unknown instance name refused; the four steps of `view move` measured — main→team switching with the source schema gone, already-lives refused naming the state, moving back succeeding, `--keep-source` leaving 1 schema behind, a rollback reusing the copy and switching only the row, and after the move a mount's writes and reads all working; the last section tears down the trees built here with `view rm --base` and asserts that both the schemas and the ledger return to zero; section 10's 18 assertions pin the backend-isolation guards: with no env a PG run neither reads nor writes a local `store.key` (show-once, no copy in the database), across nodes the same env material reads back and never lands in a `store.key` file, `secret` without env refuses naming only the env, a changed env reporting a material mismatch without pointing at the SQLite directory again, and `rotate` re-wrapping) — if no reachable PG exists on the host it auto-SKIPs and does not lower GREEN; the `control` suite, 16 e2e assertions on control-plane unification (`view define`/`alias` landing in `grovefs_control.view_defs` with no local `.layout` / `apikey` landing in `grovefs_control.api_keys` with no local `api_keys.db` / a PG meta-server resolving a derived-lens mount from PG through `M_OPEN` / after a redefine in PG a new mount swapping shape hot / keys minted in PG gating mounts [no key refused, with key admitted] — likewise auto-SKIP without PG); the `client` suite, 60 e2e assertions on the platform client (the prebuilt `grovefs-mac` of the sibling `grovefs-client` repository mounting this kernel's `meta-server`+`data-server`: mount read/write on the SQLite flavor · the bytes landing on the data-server rather than on the client machine · the getattr size · the kernel mount reading back what a client wrote (two clients on one tree), **multi-megabyte objects going over the board** — an 8 MiB object planted first by the kernel mount and **cold-read** back by the client mount (whole-file md5 · a 2 MiB application block · an unaligned window crossing a MiB boundary · getattr reporting 8388608; before this suite the picture only ever covered a few bytes, and an object that large had never been verified on this release artifact), while honestly recording that scale boundary: the request size a mount hands to the backend is set by the kernel (measured locally, 128 KiB reads and 1 MiB write callbacks), so those reads still take the single-request path and the chunked path is gated by `tests/remote_roundtrip.rs` (the criteria in [§21](#21-·-performance-tuning-methodology-·-expert)), an unknown view refused for mounting with the explicit-view text, the `--token` gate refusing without a key and admitting with one, the two-part counter-proof of the `--data-access-key` (DAC) gate: a current client obtains the capability from `M_OPEN` and replays it, the content still landing on the gated data-server, and **the very same binary** mounting fine on the ungated pair (that functional baseline is the premise of the second half — without it, "the gated pair refused it" proves nothing, and a client too ancient to ever speak to the current kernel would be read as "the gate works" forever), while an old-generation client selected on the spot by a content probe (the first build in the `dist/` history with no `view-definition tail`, chosen neither by timestamp nor by filename) is refused by the data-server on the gated pair, whenever a mount fails the refusal must name the Data-Access Capability, and the same command sequence re-run on the PG flavor with an explicit `view rm --base` teardown; of these, section H's 16 checks pin `--manager` mount bootstrapping: mounting with no coordinate on the command line at all but the manager address, the bootstrap line naming which manager was asked and printing the two coordinates resolved from the roster, a write-read round trip with the bytes landing on the roster's data-server, giving it together with explicit coordinates refused as a conflict, a missing `--roster-key-file` refusing to mount and naming that flag, a roster whose signature does not verify refused, a malformed key refused **before the manager is asked**, an unreachable manager named in the refusal text, the `GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE` fallback with no flags, **a multi-member data roster refused by the client while the kernel's `grovefs mount` mounts the very same roster** (a client built `remote-only` cannot link the striping backend, so picking one member on its behalf would silently change the layout); with no sibling checkout / no binary / no `fusermount` it auto-SKIPs, the PG arm auto-skips without PG, when the binary under test has no `--manager` flag the whole of section H SELF-SKIPs, and when no pre-DAC `dist/` build can be found in the sibling checkout (or that build cannot even mount the ungated pair) that half-section reports SKIP honestly instead of counting it as a pass).

[← previous**§14 Customization and display**](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced) · [next chapter →**§16 Maintenance manual**](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced)

## 16 · Maintenance manual: inspection / backup and restore / upgrades / credential rotation / fault handling · advanced

> **Chapter goal** a 30-second daily inspection, knowing what to back up, recovering through the three procedures when something happens, swapping the binary / rotating credentials / adding a new tree, and symptom→action. **Prerequisite** a deployed stack from §5/§6 (or §2's minimal local cluster). **Skippable** to copy commands go to §6.6; for the full criteria and boundaries read this.

This chapter is organized as "what you want to do → which subsection to follow": the daily routine is 14.1, what to back up is 14.2, recovery when something breaks is 14.3, swapping the binary is 14.4, taking in and rotating credentials is 14.5, adding a new tree is 14.6, symptom→action is 14.7, and accepting after a change is 14.8.

> **How this divides the work with §6.6**: [§6.6](#6-·-six-scenarios-copy-them-verbatim-·-beginner) is the **paste-ready command version** following the three-machine topology of §5/§6 (`/data` + `/mnt/da`); this chapter is the **complete criteria and boundary notes** for the same operations, with the paths in the commands replaced by your own deployment. To copy commands go to §6.6; to know "does this count as healthy, and what is lost if it goes" read this.

### 16.1 Daily inspection and log keywords

**One 30-second round every day** (once on the storage machine and once on each client; replace the paths and ports with your deployment):

```bash
systemctl is-active grove-data-server grove-meta-server     # 客户端改查 grove-mount@<视图>
findmnt -t fuse | grep grovefs                              # 挂点在位，且没有 ro（除非本就该只读）
ss -lntp | grep -E '50100|50110'                            # 两个端口都在听
du -sh /data/cluster/blocks; df -h /data/cluster             # 每周同一天记一行，看斜率；判据见下
journalctl -u grove-meta-server --since yesterday | grep -E 'meta HA|sync-repl|fenced|promotion'
grovefs apikey --meta-dir /data/cluster list                  # 仅在开了 --require-api-key 时：last_used 是否在动、有无意外 revoked
```

- Health means four things present at once: **the process is active + the port is listening + the mount point is there + no new anomalous lines among the keywords in the table below** (there is no central metrics endpoint, it is not implemented, so do not go looking for one).
- Log level: `RUST_LOG` drives the tracing filter (default `warn`), and `info` is recommended for ordinary operations (add `Environment=RUST_LOG=info` in the unit).
- Where the output lands: a background mount (the default form) writes `--log-file` or `$TMPDIR/grovefs-mount-<mountpoint>.log`; only a foreground mount (`--foreground` / a systemd unit) reaches the terminal or the journal — if the journal has no mount log, first check whether the mount is the background form.
- How to judge capacity (three rules that turn the `du` above into comparable numbers):

  - **Record the slope, not the size**: append one dated reading every week on the same weekday; only a growth slope that disagrees with the business increment is an anomaly, and "bigger than expected" is no criterion by itself.

    ```bash
echo "$(date +%F) $(du -sh /data/cluster/blocks | cut -f1)" >> /var/log/grovefs_capacity.log
```

  - **Divide once by the logical volume**: `blocks/` holds physical bytes while a mount shows logical bytes, and being of the same magnitude is what normal looks like (compute the logical volume from the mount point, since the metadata is itself the authority):

    ```bash
find /mnt/da -type f -printf '%s\n' | awk '{t+=$1} END{printf "logical %.2f GiB\n", t/1073741824}'
```

  - **A ratio > 1 has only two causes**: something that should have been deleted was not (confirm inside the view that the file really was unlinked), or bytes shared by import/fork are still held by another view (`grovefs view --meta-dir D list` shows who else references them, and reclamation is physical only at zero, §13.3). **The third, most common one is in fact an incident**: deleting `meta/<view>/<view>.db` directly, bypassing the mount, triggers no backend deletion, so those objects stay in `blocks/` forever (audit and reclaim offline with `grovefs gc`, [§16.8](#168-honest-words-on-capacity-and-reclamation--post-change-regressions)).

- To see only what one machine is using: `grovefs apikey --meta-dir D calls --limit 20` reads back the mount connections and governance calls attributed to each key.

| Log keyword (as printed by `eprintln` in the source) | Meaning | Action |
| --- | --- | --- |
| `meta sync-repl: ... degraded to async for this op` | the standby is unreachable or the ACK timed out, so this write's RPO falls back to ~500ms (an honest degradation instead of a false 0) | check the standby and the network; if it keeps happening, repair the standby or accept the async RPO |
| `meta HA: promoted to primary at epoch N` | the standby was promoted successfully | confirm the old primary is stopped or about to demote, and investigate afterwards why the primary was lost |
| `meta HA: peer HOST is not answering heartbeats (reason); replication is idle from here on …` | the async replication tick cannot reach the standby: `connect failed: …` means it cannot be connected to (killed / the port is not listening), `the connection stayed open and said nothing for 2s` means it connected but answers nothing (a partition / half-open); replication stalls from here on, and if this node is promoted it will lose everything after the last snapshot | check that the standby is alive and the network; the same reason is restated every 20s and stops as soon as the peer answers (the counter is `ha peer heartbeat failures`) |
| `meta HA: demoted to standby (peer epoch N / a quorum ... holds ...)` | the peer or a quorum holds a higher epoch, so it demotes itself | normal convergence; if both sides do it often, look for network jitter |
| `meta HA: cannot form lease quorum ... fail-safe self-demote` | the witness quorum was unreachable beyond the grace period (3s), so **writes freeze** (fail-safe) | expected protection, not a fault: restoring arbiter reachability thaws it automatically |
| `meta HA: promotion refused/deferred` | promotion was denied (the peer holds a higher token, or the previous lease is still alive) | normal: never two primaries; if both halves refuse to promote, check the witness quorum |
| `invalidation listener stopped: token rejected` | the client's invalidation push channel was rejected by the token (the central token changed) | restart the corresponding grove-mount@ instance with the new token |

#### A read-only quick check (for when you cannot recall the commands)

- The storage machine's `is-active` showing two greens and the client unit active → the services are alive.
- `findmnt` returning no line → it never mounted at all (or there is a dead-mount residue, see the first row of 14.7).
- `promoted`/`demoted` now and then in the journal is convergence, frequently is network jitter; `fail-safe` with every write giving `EROFS` means the arbiter is unreachable, not that the metadata is broken.

### 16.2 What to back up

| Item | Location | How |
| --- | --- | --- |
| data objects | `<center>/blocks/` | an ordinary directory, backed up directly with `rsync -a` or a filesystem snapshot; after using `grovefs import` (§14.7) some objects are hardlinks shared with the source directory — `rsync -a -H`/`cp -a` preserve the links so content is not duplicated, and the source directory belongs in the same backup |
| authoritative views | `<meta-dir>/meta/<view>/<view>.db` (WAL included); on PG the `grovefs_v_<hex>` schema (a multi-instance deployment spreads them over instances, and the placement distribution is in `grovefs_control.view_placement`, [§24.6](#246-multi-instance-operations-inspection--backups--reclamation)) | **never copy bare while there is write activity**; the procedure is in 14.3; on PG the trees live in the database and travel with a per-instance `pg_dump` (one per instance in a multi-instance deployment, see 16.3 and [§24.6](#246-multi-instance-operations-inspection--backups--reclamation)) |
| view definitions (derived/alias/fork) | SQLite: the `nested` default embeds them in the base directory as `<meta-dir>/meta/<base>/*.layout` (only `flat` puts them in `<meta-dir>/meta/views/*.layout`); PG: `grovefs_control.view_defs` | SQLite: ordinary text files copied along with all of `meta/` (including the control directory `meta/_control/`; an HA standby also needs manual synchronization, see §14.6/§14.8); PG: travels with replication or into the dump, no manual synchronization |
| the token | `/etc/grovefs/grovefs.env` | kept encrypted, separately (losing it = no client can mount) |
| the API key registry and audit | SQLite: `<meta-dir>/meta/_control/api_keys.db` (with its `-wal`; it exists only once `apikey create` has been used) / PG: `grovefs_control.api_keys` + `mcp_calls` | on SQLite, **cold-copy** it together with `meta/` (stop writes first). With `--require-api-key` on, it is the sole basis of admission — losing it means no key authenticates and the audit history breaks. **Never delete `-wal` on its own** (that takes the not-yet-checkpointed key and audit rows with it); in PG mode it lives in `grovefs_control`, travels with `pg_dump`, and there is no separate file to back up |

#### The five-step cold copy (SQLite deployments, the only loss-free default path)

1. Stop the writes: clients `umount` first (otherwise the page cache still holds unflushed writes), then `systemctl stop grove-meta-server`.

   ```bash
sudo systemctl stop grove-meta-server
```

2. Copy away the whole metadata root (`meta/` goes with it: `<view>/<view>.db` + WAL, every database under `_control/` + WAL (copy WAL/SHM together with the .db, or stop first and checkpoint), `views/*.layout`):

   ```bash
sudo cp -a /data/cluster/meta /backup/meta-$(date +%F)
```

3. Copy the data objects separately (keys are UUIDs, append-only and independent of what surrounds them, so this half can be hot-copied; **but there is no content-hash style auto-correction either**, the copy relies entirely on `rsync -a -H`, for verifying nothing was missed see §14.8.2):

   ```bash
rsync -a -H /data/cluster/blocks/ /backup/blocks/   # 用过 import 必带 -H，见上表
```

4. Store the credentials separately and encrypted: `/etc/grovefs/grovefs.env` (the plaintext token / key lives nowhere else).
5. Bring the services back up and spot-check: `systemctl start grove-meta-server` → `ls` / `cat` a known file → write a probe file and read it back.

   ```bash
sudo systemctl start grove-meta-server
sudo sh -c 'echo probe > /mnt/da/probe.txt' && cat /mnt/db/probe.txt
```

> **When writes cannot be stopped**: `sqlite3 /data/meta/share/share.db ".backup /backup/share.db"` (or `VACUUM INTO`) uses SQLite's own online backup; never `cp` the live primary database file. A PG deployment has no such step: the trees and the control plane are all inside the database and one `pg_dump` command covers them (see 14.3).

### 16.3 The three recovery and node-repair procedures

- **One storage machine (metadata root and data root in the same directory)**: first `umount` to stop writes and stop `meta-server` and `data-server`, then `cp -a`/`rsync` the whole storage root; recovery = copy it back into place → start both services → clients remount → `ls`/`cat` spot-check. The binary is not part of the backup — reinstalling `grovefs` is enough. **A split deployment must be copied per root**: the two roots are the products of two independent commands (`meta-server --meta-dir` and `data-server --data-dir`), and missing either one makes recovery impossible — `meta/` holds no bytes and `blocks/` holds no names.
- **SQLite + the built-in HA**: the standby dies → repair it and simply `systemctl start`, it catches up from the primary on the ~500ms snapshots with no manual data feeding; the primary dies → the standby is promoted automatically, and once the old primary is repaired and `start`ed it sees the higher epoch and **self-demotes**; with `--witness` configured, restarting it with an old snapshot is also held at standby by the arbiter (`test_ha.sh` segment 9 proves this). If both halves are lost you must rebuild: restore `<meta-dir>/meta/` from an archived snapshot, and the precondition for resetting the epoch is that **all data-servers are replaced at the same time** (otherwise a leftover `.fence_token` blocks writes — the correct fail-safe behaviour, not corruption). The standby's live snapshot is **a replica, not an archival backup**, so periodically taking an off-site archive snapshot of either the primary or the standby is still advised.
- **PostgreSQL backend**: the view-tree backup is handed entirely to the PG toolchain (`pg_dump`/`pg_basebackup` + WAL archiving/PITR); **a multi-instance deployment takes one dump per instance** (the control-plane instance's dump covers the placement table and the control plane at the same time, [§24.6](#246-multi-instance-operations-inspection--backups--reclamation)); the GroveFS side only backs up `blocks/` plus the env file. In `--meta-store` mode the built-in snapshot backup API deliberately returns an error (by design).

#### Post-recovery acceptance (applies to all three procedures)

- Spot-check before sending traffic: `ls` a known directory, `cat` a known file, write a probe file and read it back from **another** client (with only one machine, confirm the local write and the local read separately).
- Cross-view hardlinks were not split apart: in the two views that imported the same source file, a change on one side is visible on the other (import/fork share bytes, §14.7/§14.8.1).
- The control plane is still there: a deployment that uses keys re-runs `grovefs apikey --meta-dir D list` (on PG replace `--meta-dir D` with `--meta-store <URI>`); being able to list the old keys means `api_keys.db` is intact. For derived views/aliases re-run `grovefs view --meta-dir D list`.
- After an HA recovery confirm the roles first: in `journalctl -u grove-meta-server` `promoted to primary` should appear on exactly one side, with the other being a standby catching up on snapshots; if both sides claim to be primary, stop writes immediately and investigate.
- For a rebuild that reset the epoch: **all data-servers must be replaced at the same time**, otherwise a leftover `.fence_token` blocks writes — that is the correct fail-safe behaviour, not damaged data (§18).

### 16.4 Upgrades and rolling changes

What the three forms have in common: the data all lives in `--home`/`--meta-dir`/`blocks/`, and **swapping the binary does not touch the data**; they differ only in whether an interruption has to be accepted.

- **The client binary** (no interruption per machine): `systemctl stop grove-mount@alice` → replace `/usr/local/bin/grovefs` → `start`. Killing it directly does not work — a dead mount must be cleared by hand with `fusermount -u`.
- **The central server (no HA)**: replace the binary → `systemctl restart grove-data-server grove-meta-server`, accepting a second-scale IO pause. The client mount processes **do not** need to restart along with it — the remote link is transparent to a server restart (the resilience suite: after the connection pool is dropped wholesale, reconnect with bounded backoff).
- **Rolling HA upgrade**: upgrade and bring up the standby first → stop the primary (the standby promotes within the ≤3s `PROMOTE_TIMEOUT`, clients switch addresses automatically) → upgrade the old primary and bring it up as standby (it self-demotes back to the initial shape). Within the switchover window an in-flight or first write round trip may fail (`EIO`, or `EROFS`/`EPERM` on the gating path; measured to be state-dependent), so callers should retry; the promise of uninterrupted writes holds only for the new primary once the switchover has completed. Mixed versions are unverified, so within one major-version upgrade keep the center and the clients on the same version.
- **Metadata layout generation change (v1 flat → one tree per directory, this build reports v3)**: an old storage root (`meta/` with `team.db`/`refs.db` laid flat) has no command that reads it, and after a new binary every command that needs to read a view tree refuses and names the migration verb. `grovefs layout --meta-dir D show` displays the shape, `grovefs layout --meta-dir D migrate` migrates (run `--dry-run` first to see the plan). The migration requires that storage root to have no live mount and the machine to have no grovefs process (two silence gates); file by file it checkpoints first to fold the WAL and then moves things into `meta/<view>/<view>.db` and `meta/_control/`; the ledger records only content keys and not paths, so it is not rewritten. **`migrate` only pulls the old v1 flat tree up into one tree per directory; it does not move the files of existing family members**; where v3 places the family members (where a new fork/derived/alias lands) is controlled separately by the `nested`/`grouped`/`flat` policy, changeable at any time with `grovefs layout --meta-dir D set-family <MODE>` (no restart needed, details in §13.1). An HA standby and any machine that syncs the whole `meta/` by hand must each be migrated **once on their own**.

> **Two hard rules**: ① after an upgrade always run `bash .build-bin/run_all.sh` for unified acceptance (see 14.8); ② **mixed versions are unverified**, so within one major-version upgrade keep the center and the clients on the same version.

#### Pre-upgrade quick check

- Back up before touching anything (the five cold-copy steps of 14.2): if the upgrade fails you just put the original binary back, the data never moved.
- Roll the clients one machine at a time: for a single machine `stop` → swap the binary → `start`, the other clients are unaware throughout.
- If it really was killed (never went through `systemctl stop`): clear the dead mount with `fusermount -u` before remounting, otherwise `findmnt` keeps holding an unreachable point.
- After the upgrade, first verify the errno semantics have not regressed: if the `posix`/`edge`/`errors` errno sets in `run_all.sh` do not pass, do not ship it to production.

### 16.5 Credential rotation: token and API key

Get the division of labour straight first: **a token is one shared passphrase** (any host holding it can mount, and you cannot tell "who mounted"), **an API key is a per-caller credential** (listable, auditable, revocable, and revoking can shut down an **already established** mount). The mechanism is in [§19](#19-·-authentication--read-only--performance-mechanisms-·-expert), the commands in [§14.9.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced), the step-by-step drill in [§6.3](#6-·-six-scenarios-copy-them-verbatim-·-beginner).

#### Rotating the shared token (when some machine "knows too much")

1. Regenerate it on the storage machine, into a root-owned 0600 env file:

   ```bash
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
sudo chmod 600 /etc/grovefs/grovefs.env
```

2. Restart both services on the storage machine so they read the new token (`EnvironmentFile` is not re-read hot):

   ```bash
sudo systemctl restart grove-data-server grove-meta-server
```

3. Distribute the same env file to every client (`chmod 600` after `scp`; the token in the three places must match).
4. Restart the mount units one machine at a time:

   ```bash
sudo systemctl restart grove-mount@share
```

5. Spot-check: the new token can read and write; `journalctl -u grove-meta-server` shows no `invalidation listener stopped: token rejected` (that line means one machine still holds the old token — go back and finish step 4).

> **Two costs**: the old token has no "partial invalidation" mechanism — rotating means a full disconnect and restart, **every client without the new token fails to mount**; and as soon as the storage machine `restart`s, the clients' invalidation-push channel drops and reconnects too, and reconnecting with the old token is refused and triggers a clean self-unmount (the log line is exactly `invalidation listener stopped: token rejected`) — so steps 3/4 have to be finished immediately afterwards. If you want "kick one machine, nobody else notices", use the key re-minting below.

#### Re-minting / revoking a per-caller key

1. Mint (`--meta-dir` must point at the same metadata root as the meta-server's `--meta-dir`; on a PG deployment pass `--meta-store <URI>` or the env `GROVEFS_META_STORE` instead, and the key lands in `grovefs_control.api_keys` accordingly):

   ```bash
sudo grovefs apikey --meta-dir /data create --label A-rw --for mount --view share
sudo grovefs apikey --meta-dir /data create --label B-ro --for mount --view share --ro
sudo grovefs apikey --meta-dir /data list   # 核对 scope / view / rw 列
```

   The plaintext is given in the `create`/`rotate` reply (the database stores only the SHA-256 used for authentication plus a reversible ciphertext that needs the store key to open), and it must not be written into unit text visible to `ps` — it lands in the same root-owned 0600 `grovefs.env`, and the client uses `--api-key ${GROVE_API_KEY}` (or the env `GROVEFS_API_KEY`); to get it back later, `apikey secret --id`.

2. Swap the credential on the client and restart the unit:

   ```bash
sudo systemctl restart grove-mount@share
```

3. Revoke the old key (unique id prefixes are supported):

   ```bash
sudo grovefs apikey --meta-dir /data revoke --id <旧 key id>
```

4. Accept that "it really broke": the kicked mount prints the refusal reason on its **first server round trip**, unmounts itself cleanly and exits with code 0, and the unit lands in `inactive (dead)`; remounting with the revoked key fails fast. The other hosts are unaffected throughout.

   ```bash
sudo grovefs apikey --meta-dir /data calls --limit 8
```

- The backup must include the control-plane databases: on SQLite that is `meta/_control/api_keys.db` (with its `-wal`, never delete that one on its own), on PG it rides along with `pg_dump`.
- `revoke` only marks the row, **past calls keep their attribution**; there is no query interface for a lost plaintext, you can only mint another key.
- Revalidation is **op-driven**: the shut-down boundary is "the first server round trip", not millisecond-immediate.
- The unit must distinguish "kicked" from "crashed on its own": exit code 0 is not relaunched by `Restart=on-failure`; if you want an automatic retry after being kicked, switch to `Restart=always` and identify the culprit by that refusal line in the journal.
- There is another tool for capping the damage of a leaked public name: `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A` writes before deleting, with a zero window (§14.8); but **renaming is not a security boundary**, the hard boundary remains token + revocable keys.
- This whole set (minting / isolation / revoking shutting down live mounts / view binding / read-only / the in-place hot switch of `set-ro` / after losing a secret, `rotate` re-minting while keeping the id / the three ledger fields remark·term·minter with expiry taking effect immediately, and `update` editing the ledger in place) is guarded by regressions: `run_all.sh apikey mountkey` (56 + 76 assertions).

### 16.6 Adding a new tree: a new view, a key, an alias

The core rule is one sentence: **an unknown view name is refused outright, you never get an empty tree**; making a tree requires an explicit `view create` (SQLite) or `view --meta-store postgres://… create` (PG) first, and only then mounting (the §11.2 note and the §5 permission list). There is no switch to fall back to lazy creation.

1. Create the physical tree (only deleting a base view actually reclaims the underlying bytes):

   ```bash
sudo grovefs view --meta-dir /data create --view carol
```

2. Mounting it directly shows an empty tree; the PG backend has no offline `init`, the schema is created explicitly by `view --meta-store … create` (or restored from a dump, §11.2).
3. Give the new view a credential (`--view` binds a single tree; a cross-view handshake is refused with `E_AUTH`):

   ```bash
sudo grovefs apikey --meta-dir /data create --label C-rw --for mount --view carol
```

4. To expose a shape without the whole tree, define first and then mount (the name must already have a tree or a definition):

   ```bash
sudo grovefs view --meta-dir /data define --name lens_docsonly --base carol --rules docsonly.rules
sudo grovefs view --meta-dir /data alias  --name bias_teamwork --real carol
sudo grovefs view --meta-dir /data list
```

   A derived (virtual) view mount is **always read-only**, writes go through the base name; a pure-alias mount has the whole tree writable, but from then on the real name cannot be mounted directly (§14.6/§14.8). Against a `meta-server`, after a redefine the mounted connections swap shape hot within ≤2s; a local `--home` mount needs a remount.

5. The new tree immediately enters the backup scope: `meta/<view>/<view>.db` is copied as part of `meta/` taken as a whole (14.2); on a SQLite deployment both the definitions and the fork trees are ordinary files, synced to the HA standby along with the entire `meta/` (nested sits embedded inside each base directory, flat sits in `meta/views/`) (PG has no such manual step — the definitions are in the database).
6. If you handed out a read-only client, add one acceptance step: reads work, every write gives `EPERM` (that is a permission, not a fault, and it also differs from `EROFS`; 14.7).

### 16.7 Troubleshooting quick-reference

A three-step locating method: **first separate the boundary** (mount/network/service/credential) → **then read the refusal verbatim** (it comes back byte-for-byte with the handshake, do not guess) → **only then touch the data**. Every row below is a "first reaction", not a root-cause conclusion.

| Symptom | First reaction | Explanation |
| --- | --- | --- |
| `ls` reports `Transport endpoint is not connected` | `fusermount -u /mnt/x` (or `grovefs umount -m /mnt/x`) and then restart the mount service | the mount daemon died/was killed, leaving a dead mount point |
| mounting immediately reports `Permission denied` | read the **refusal verbatim** in the error (it comes back byte-for-byte with the handshake): `meta-server rejected the access token` / `no api key presented` / `unknown api key id` / `invalid api key secret` / `malformed api key` / `scoped to 'mcp', not 'mount'` / `this api key has been revoked` | the `OP_OPEN`/`M_OPEN` handshake does not retry on failure, it fails fast; for the former compare the token, for the latter check the scope/revoked columns of `grovefs apikey list` and the attribution rows of `apikey calls` |
| a mount in use unmounts itself (log `access refused by the server … — unmounting this view`) | `grovefs apikey calls` to see whether that key was just revoked | expected behaviour: the server revalidates live connections once a second, and after a revocation the first round trip shuts that mount down (§19), so as not to leave a view that can still be read but that the server no longer recognizes; exit code 0 (a deliberate withdrawal, not a crash), so `Restart=on-failure` does not relaunch it |
| every write gives `EPERM` while reads are fine | `grovefs apikey list` to check whether that key is `--ro` | the write gate re-checks per op and takes effect immediately; **this is a permission, not a fault**, deliberately distinguished from `EROFS`. Another source: an old/modified client writing while mounted on a derived (virtual) view name (the server-side derived read-only gate also answers `EPERM`, §14.6) |
| mounting the base name is refused with `"view 'R' is governed by an alias"` (local and remote give the same text, §14.8) | `grovefs view list` to check whether that real name is governed by a pure alias | expected behaviour: the alias is its only mount entry point; to restore direct mounting by base name, `grovefs view rm --name <alias>` (affects new mounts only) |
| a remote mount refuses every write with `EROFS` | `journalctl -u grove-meta-server` to look at fenced/write-freeze/role; `findmnt` to see whether the mount line carries `ro` | three normal cases: ① the node is a standby (read-only, awaiting promotion); ② the witness majority became unreachable and triggered the fail-safe write freeze — fix arbiter reachability, better to stop writing than to double-write; ③ what is mounted is **a derived (virtual) view name** (the read-only contract, §14.6) — remount the base name to write |
| `flock` looks held while the holder's machine has crashed entirely | wait ≤15s for the lease to expire and be swept automatically (`LOCK_LEASE_SECS`) | with no `release` signal the lease is the only fallback; a normal process crash is reclaimed immediately |
| client IO hiccups after a data-server restart and then recovers | no action needed | after the connection pool is dropped wholesale it reconnects with bounded backoff (proven by resilience) |
| `allow_other` has no effect / a non-root user cannot see the mount point | check `user_allow_other` in `/etc/fuse.conf`; check the SUID bit on fusermount | a conventional FUSE restriction, unrelated to GroveFS |
| `--meta-store postgres://…` plus `--peer` exits at startup | drop the HA parameters | PG and the built-in snapshot HA being mutually exclusive is a design decision; for high availability use PG streaming replication |
| no striping visible on a large file | confirm the file is ≥16MiB and that the manager declared a multi-address data list (`manager define --data A,B`) | a small file naturally lands only in chunk0, which is design rather than a bug |
| the disk fills up | first grow the volume holding `blocks/`; afterwards use the three capacity criteria of 14.1 to tell "real workload or not reclaimed" | capacity governance has no magic: objects are only added and deleted, never compacted, so long term you locate it through the `du` slope plus the physical/logical ratio |
| after one data-server's IP changed on a striped mount, **some files fail to read** (the rest are fine) | verify the **positions** rather than the contents of the `-o data=` list: put the new address back **in its original slot**, do not reorder it and do not prepend it | members are addressed by the **list index** of `i % N`, and the key contains no address; `check_layout` only compares counts, so **a misalignment is never reported** and only shows up as the node that took over missing the `{uuid}#{i}` entries assigned to it (§13.1) |
| after a migration you want to confirm `blocks/` was copied completely | `grovefs gc --meta-dir D --data-dir R` and compare `refs` with `matched` in the output | `matched < refs` means there are keys without objects (a missed copy or a wrong `--data-dir` list). Object names are UUIDs rather than content hashes, **the read path has no verification step**, so you can only compare actively (§14.8.2) |
| after a manual `rm meta/<V>/<V>.db`, the forks in `view list` still name a base that does not exist | `grovefs refs --meta-dir D rebuild`; from then on a `view graft` that needs a base tree must be given `--src` explicitly | the guards live in the CLI, not in the filesystem: a hard delete only creates **dangling references**, each fork's own tree stays intact, shared bytes are never deleted by mistake, and exclusive keys cannot be reclaimed for a while because the ledger over-counts (§14.8.3) |
| any command that needs to read a view tree reports `still uses the flat pre-v2 metadata layout` | `grovefs layout --meta-dir D show` to see the shape, `grovefs layout --meta-dir D migrate` to migrate | the old storage root is still on the v1 flat layout and no command reads it ([§16.4](#164-upgrades-and-rolling-changes)); before migrating, stop the mounts on that storage and the grovefs processes on this machine |

### 16.8 Honest words on capacity and reclamation + post-change regressions

#### Capacity: no magic, only four facts

- On `unlink` (when the last link disappears) the backend best-effort deletes the object / all of its chunks by key, idempotently. **Any page that no live view tree names and that the ledger no longer accounts for** (an orphan) is audited by the offline command `grovefs gc --meta-dir D [--data-dir R]`: by default it only scans, listing the largest orphans, the keys still held by the ledger (run `refs rebuild` first) and the non-object entries skipped; only `--apply` really deletes, and only pages older than `--older-than` (default `24h`; a hardlink `import` inherits the source file's old mtime, so the age gate is a hard constraint), never deleting keys the ledger still holds, and it requires no live mount of this storage and no grovefs process on this machine; if any view tree cannot be read it aborts as a whole, and it refuses when `--data-dir` has zero intersection with all trees (`--force` can cross that gate), while a PG deployment is refused outright. `--json` emits a machine-readable report; the e2e is the `gc` suite (42 assertions).
- Reclamation goes only through the mount: **bypassing it with a direct `rm meta/<view>/<view>.db` triggers no backend deletion**, and the objects in `blocks/` stay forever (the ledger only over-counts and never under-counts, so it costs space, never data).
- Cross-view shared objects are accounted by `<base>/meta/_control/refs.db` (PG: `grovefs_refs.holders`): **deleting a view db out-of-band, or a crash landing between the two databases' commits**, can all skew the ledger (over-counting keeps extra bytes, under-counting can reclaim by mistake, the latter only inside a crash window, §13.3); after a view db was deleted out-of-band, `grovefs refs --meta-dir D rebuild` recomputes it back into place (SQLite-only, §13.3); on PG, after an out-of-bounds schema deletion, `grovefs refs --meta-store postgres://… rebuild` recomputes from the surviving trees (over-counted rows are removed; `holders` rows deleted by mistake can also be restored from the trees).
- Only deleting a **base view** truly reclaims the underlying bytes — with `grovefs view rm --name V --base` (deletes `meta/V/V.db` + WAL/SHM, `refs rebuild` rebuilds the ledger, reclaims exactly the bytes no other view holds, the byte root given by `--data-dir`; a governed name or a live mount is refused, and the PG flavor uses the very same command (§14.8.3)); derived views/aliases only reshape, and `view rm`-ing their definitions (without `--base`) never touches data.

#### What to run after a change: change type → minimal regression set

- After any upgrade or configuration change, run the whole board: `bash .build-bin/run_all.sh` (or `SKIP_BENCH=1` for functionality only); the GREEN verdict is in [§15](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced).
- When only a small piece changed, name the stages for a fast run: `run_all.sh metasrv ha locks` — for HA/arbiter changes add `ha`, for lock semantics add `locks`, for lenses/aliases add `layout fork`, for credentials add `apikey mountkey`, for control-plane persistence add `control`, for the PG backend add `pg pg_parallel` (with no reachable PG it auto-SKIPs and does not drag GREEN down).
- After changing credentials/permission configuration, add one manual acceptance run: mount, write, revoke, confirm the kicked unit lands in `inactive (dead)` (§6.3).
- After changing the backup policy, run one recovery drill: copy back from the archive → spot-check reads and writes (§6.6); a backup that was never drilled is not a backup.

[← previous**§15 Operations and verification**](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced) · [next chapter →**§17 Architecture and principles**](#17-·-architecture-and-principles-·-expert)

## PART V · Deep water

The three-layer trait architecture, HA and fencing, the authentication and performance mechanisms, the wire protocol, the tuning methodology and the measured floors. The goal is to be able to change it, tune it, and state the evidence.

## 17 · Architecture and principles · expert

> **Chapter goal** understand the three-layer trait architecture: how one write request travels from the mount point to disk/the server. **Prerequisite** the four view concepts of §10. **Skippable** readers starting from zero may run §2 first and then come back; to look up concepts only, go straight to §10.

Three layers decoupled, everything through trait abstractions:

```text
┌─ FUSE 挂载进程  fs_impl.rs:GroveFS(&self, 多线程安全)
│    ├── MetaProvider trait  视图树访问(22 方法)
│    │     ├── 本地:  MetaEngine  → <home>/meta/<view>/<view>.db
│    │     └── 远程:  RemoteMeta  → meta-server(中心权威)
│    └── StorageBackend trait 数据对象 IO
│          ├── 本地:  LocalBackend → <home>/blocks/<key>
│          ├── 远程:  RemoteBackend → data-server
│          └── 条带:  ShardedBackend → 多 data-server
└─ 传输:自定义二进制帧 over TCP(定长头+变长体),连接池并发
```

### Why it is designed this way

- **Pluggable trait seams**: local/remote/striping are transparent to the layers above, and switching is only swapping an implementation.
- **The central MetaServer**: the same user on several clients shares **one authoritative view**, instead of each keeping its own copy and diverging.
- **Event bus + Notifier**: after a successful write, invalidations are pushed to subscribers, which solves "content freshness under the default caching".
- **fuser 0.18 multithreading**: each thread has its own `/dev/fuse` fd (`clone_fd`), so requests are dispatched concurrently rather than serialized.
- **Parallel metadata reads + directory paging + READDIRPLUS**: every view engine keeps a warm read connection pool in addition to its write connection (**server side, per view engine: warm floor `READ_POOL_SIZE = 1`, burst retention cap `READ_POOL_RETAIN = 8`**; the env `GROVEFS_SQLITE_READ_POOL` raises the warm floor 0–16, `0` disables the pool entirely; the PG counterpart warm floor is `PG_READ_POOL_SIZE = 4` / `GROVEFS_PG_READ_POOL`; a mount process contains no engine, so the client's `--threads` is unrelated to this pool) serving `lookup`/`getattr`/`readdir`, so reads never queue behind the write lock; each read-only PG connection also caches its own prepared statements (≤ 16 per connection: lookup/getattr/two readdir pages/lock probe/epoch read), so a read no longer sends an unnamed statement for PG to re-parse and re-plan every time — for how to measure the gain see the write-path comparison of `bench_pg_conc.sh` in §24.1 (same machine, same op sequence, the control group being readings from a build without the cache); directory listing is pushed down into SQL pages by `readdir_page`, **with a keyset cursor recorded every 32 rows** (the offset at which the kernel resumes when the reply buffer is full does not line up with page boundaries), the reply buffer being filled in geometric blocks (READDIRPLUS 32→1024, plain READDIR 128→1024), so one kernel request pays `O(buffer)` instead of `O(whole directory)`; `FUSE_DO_READDIRPLUS` is negotiated by default (kernel ≥4.6) so attributes come back alongside the directory entries in one go. On the write side: SQLite still serializes on the same authoritative connection, PG goes through a SERIALIZABLE write pool in parallel (see §11.2).

**Measured: `ls -l` on a 5001-entry directory takes 2.56s locally and 2.29s remotely; a 100k-entry directory is in the 1-second range**

- **Local**: the same 5001-entry directory, the same mount point, a fresh mount per run, measured `ls -l` **2.56s** (5.22s with `--no-readdirplus` leaving only paging; the two outputs are byte-identical once sorted).
- **100k entries**: a directory of 10,002 entries takes `ls -f` **131ms** on the base view and **105ms** on a 100-rule derivation (`ls -l` 162ms); a directory of 100,002 entries takes `ls -f` **1.19s** on the base view, **1.19s** on a fork and **1.01s** on a 100-rule derivation (re-reading within 2s takes **0.12s**).
- **The three key points behind the local 100k**: ① resumption uses a keyset cursor every 32 rows, with OFFSET only as the no-cursor fallback; ② the listing SQL carries the always-true `name>''` to pin the plan onto `UNIQUE(parent_id,name)` (otherwise it degrades to a prefix index plus a temporary B-tree sort, 13–55ms per page); ③ directory nlink uses the covering index `idx_node_parent_kind(parent_id,is_dir)`, **0.02ms** for 100k children.
- **Remote**: the new `M_READDIRP` frame pushes `offset/limit` down to the server, and the same 5001-entry directory takes **2.29s** measured through `meta-server`+`data-server` (4.22s with `--no-readdirplus` leaving only paging; the two outputs byte-identical).
- **Coverage**: enabled both for local SQLite/PG and for remote mounts against a SQLite/PG `meta-server`; `LayoutMeta` derivations/lenses also override `readdir_page` (one materialized shape per parent directory, 4 directories / 400k rows / TTL 2s, and above the limit it still computes per buffer); only an old server without that capability bit falls back to one full listing per buffer with no PLUS negotiation.

### The full path of one write request (data plane / metadata plane each carry half)

```text
app write()/close()
   ├─ 数据面   → RemoteBackend ─TCP帧→ data-server → blocks/<2hex>/<key>（UUID、256 桶自动扇出）
   │                                    单次调用 ≥4MiB 才分片并发（挂载递不到，§21）；大文件按偏移跨多 data-server 条带
   └─ 元数据面 → RemoteMeta   ─TCP帧→ meta-server → 权威视图树（默认 SQLite，或 PostgreSQL）
          create / rename / setattr / touch_mtime …
          └─ 写成功 → 事件总线推 inval_entry+inval_inode → 对端下次访问即时可见
```

- **Who holds the authority**: `meta-server` is the **single authoritative serialization point** — one tree of one view is landed in the storage engine by that one process only (SQLite: one independent tree directory per view, `meta/<view>/<view>.db`; PG: one schema per view), and every client converges into it over TCP frames. **Deliberate** (it eliminates views diverging because each side keeps a copy), not an oversight.
- **Clients never touch storage directly**: they neither open a `.db` file nor hold a PG connection string, they only speak the GroveFS wire protocol; whether the backend is SQLite or PG is **completely transparent** to the client and not one word of the commands changes.

[← previous**§16 Maintenance manual**](#16-·-maintenance-manual-inspection--backup-and-restore--upgrades--credential-rotation--fault-handling-·-advanced) · [next chapter →**§18 High availability**](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert)

## 18 · High availability: meta-server primary/standby and fencing · expert

> **Chapter goal** understand primary/standby snapshot replication, automatic promotion/demotion, and fencing against double writes; `manager define --meta primary,standby` declares the ordered failover list and clients benefit as soon as they resolve it from the roster. **Prerequisite** §5 deployed a central cluster. **Skippable** if a minute-scale outage of the central service is acceptable you do not need HA; the drill commands are in §6.5.

Two meta-servers, each with its own `--meta-dir`, kept consistent by snapshot replication: the primary writes and the standby follows; when the primary dies the standby is promoted automatically, and when the old primary comes back it demotes automatically. The operator only needs to declare this ordered failover list in `manager define --meta primary,standby`, and clients mount with `--manager` as usual and benefit by resolving the same list from the roster — no extra component, and no PG required.

```text
# 主:读写,并把快照周期推送给备
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111
# 备:只读服务,主心跳丢失后自动提升为 primary
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110
# 主(可选 RPO=0):加 --sync-repl,写返回前同步等备落盘 ACK
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111 --sync-repl
# 真 fencing(opt-in):加 --witness <逗号分隔的 data-server 仲裁者列表,推荐奇数 N>,多数派授权把双写窗口收敛为有界(fail-safe)
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111 --witness 10.0.0.7:50100,10.0.0.8:50100,10.0.0.9:50100
# 故障转移列表由 manager define --meta 声明(§4.2)，主挂自动切备继续读写，客户机只指 manager
$Y --home /srv/mgr manager define --meta 10.0.0.5:50110,10.0.0.6:50111 --data 10.0.0.5:50100
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

#### How to configure the two nodes

- The two nodes must use **separate `--meta-dir`s** (each holds its own copy of the views, replicated between the nodes by snapshots).
- The primary pushes a snapshot plus a heartbeat epoch every ~500ms; the standby promotes itself after a heartbeat timeout and sets epoch+1, and a recovered old primary demotes automatically when it sees a higher epoch.
- `--sync-repl` (opt-in, off by default): before a write op is returned to the client, the snapshot is pushed synchronously and the standby's ACK of fsync + atomic rename is awaited, bringing **the RPO down from ~500ms to 0**; the price is one extra control-channel RTT plus one `VACUUM INTO` fsync. When the standby is unreachable/times out it **honestly degrades to async and logs a warn** (it does not claim 0). The degradation has three budgets: the push slot (globally unique, spanning the whole snapshot round trip) waits at most `SYNC_PUSH_SLOT_WAIT`=200ms, failing to connect to the standby waits at most `SYNC_PUSH_CONNECT`=1s (when the standby's port is **filtered** a bare connect walks the kernel's SYN-retransmit sequence, i.e. minutes), and a standby given as a domain name allows at most `DNS_RESOLVE_BUDGET`=500ms for name resolution (at most `DNS_MAX_INFLIGHT`=2 resolutions in flight process-wide at once; once those are occupied a name is refused as unreachable immediately, so no per-write uninterruptible resolver thread is ever started; IP literals do not enter the resolver and do not occupy those two slots), and exceeding any of the three budgets degrades that op to async + warn + one increment of `ha sync-repl pushes degraded` (the two resolution branches also add one `ha peer name lookups stalled`). Proven by `test_ha.sh` segment 7 (RPO=0) / segment 8 (degradation under partition) / segment 13(a) (when the peer connects but says nothing at all, the write still returns within bounds).
- `--witness <addr[,addr...]>` (opt-in, off by default): uses one or more shared `data-server`s reachable to both primary and standby as an **independent arbiter set** (comma-separated, an odd N recommended; N=1 is a single arbiter and only requires 1 grant). The authority needs a **strict majority** `quorum_size(N)=N/2+1` of arbiters granting simultaneously — each arbiter is the same `Fence` lease node described below, and the meta side fans out to the whole list concurrently and decides by majority (`witness_quorum`).

**Unfolded: how the lease is renewed, how the data plane is gated along with it, and the deployment precondition**

- **Why there can be no double primary**: **majority overlap** guarantees correctness — two majority sets must intersect in ≥1 arbiter, and that arbiter raises the token only for the first claimer (for the second, seeing `prev==me` counts as renewing, not as raising), so a same-value collision naturally leaves exactly one primary. Each arbiter maintains a monotonic `fence` token (the `fetch_max` CAS of `OP_FENCE` returns **the value `prev` before folding**): a claim wins if and only if `prev < my epoch`, and `prev >= me` means being fenced (the peer won, or a same-value collision) — using `prev` rather than the folded max is precisely what distinguishes a same-value collision when an arbiter recovers, so a double primary is impossible. The incumbent primary renews **one bounded lease (default 3s)** with the majority every tick (if the majority reports `prev>me` it self-demotes); each arbiter **refuses overlapping leases** — at most one live lease at any instant, so **a majority of live leases is itself the proof of exclusive authority**, and write requests are admitted directly based on **local lease validity** (no arbiter RTT per write, only one per lease renewal, amortized over the whole window); a fenced stale primary is rejected at the next revalidation after its lease expires. Promotion is likewise **non-overlapping** — a candidate may only preempt once the predecessor's lease has expired (`prev>=candidate` for a same-value collision or a higher peer, or a predecessor lease still alive, means refuse/defer, and the old primary is provably stopped). **The data plane is gated the same way**: metadata-plane revalidation cannot stop content bytes (`write()` lands on the backend first and touches meta debounced), so the client stamps its live epoch onto every **write-intent data frame** (create/write/truncate/remove/fsync), and a data-server acting as witness answers frames with `epoch < token` directly with `EROFS`, so a stale primary cannot silently write content behind the metadata plane; a fenced frame re-fetches the epoch from the authority and retries once automatically (self-healing). More crucially, the data-server **linearizes** "epoch check + landing" against "arbiter claim" with a read/write lock (a **promotion** claim takes exclusivity and waits for in-flight writes to drain; a renewal with `sent == cur` leaves the token alone, takes the shared gate and does not drain), and the witness sits on the same node as the storage, so bytes from a stale write can never interleave with new-primary writes — **content tearing writes are genuinely closed at the arbiter node** (not a "bounded window"). **The arbitration cost on the write path is bounded**: the synchronous revalidation after a lease lapses fans out to the whole list only once and **returns as soon as the majority is in** (it does not wait for the slowest node, budget `WITNESS_PROBE_TIMEOUT`=1s), and concurrent writes **single-flight** to share that verdict (waiting capped at `PROOF_JOIN_WAIT`=1250ms, on timeout it is treated as "no fresh proof this round" and let through, the same verdict as an arbiter error); the counters are `ha arbiter proofs joined` / `ha writes without a fresh proof`. The individual budgets of these calls, the degradation after exceeding them and the measured numbers are in `docs/adr/0005-write-path-blocking-budget.md`.
- **Deployment precondition**: this data-plane gating only takes effect on data-servers whose token was raised by the quorum (i.e. the nodes inside the `--witness` list), so the witness must be deployed **on the same node as** the content disk that clients actually write to; if the content disk sits outside the witness set, its token stays 0 forever and the data-plane gate does not apply, leaving only the metadata-plane fence as the backstop (still no double primary, just without the second line of defense at the content layer).

#### With a witness configured: freeze writes, do not write blind

- **FAIL-SAFE**: with a witness configured but **unable to assemble a lease majority** for longer than the grace period (3s) in a row, the node gives up its write rights — the primary self-demotes and the standby refuses promotion (a **write freeze**, preferring to sacrifice availability over risking a double write); a transient arbitration error does not harm a single writer, only a sustained failure is caught by the grace period.
- **Availability gain over a single arbiter**: losing a **minority** of arbiters still allows assembling a majority and renewing the lease, so **writes are not frozen**, and losing the `.fence_token` disks of a minority of arbiters does not resurrect a stale primary (the majority still keeps a monotonic token); only **losing the majority** triggers the fail-safe freeze. Each arbiter persists its own token to `<root>/.fence_token`, so its restart does not reset it. The double-write window is thereby bounded by the **lease safety margin** (`WITNESS_LEASE_SLACK`=500ms) — the peer can only take the token after our lease has expired, while we stop trusting the locally cached lease that much earlier (rather than the unbounded peer-only case). Proven by `test_ha.sh` segment 9 (a restarting stale primary is blocked back into standby + token persistence), segment 10 (killing one witness → self-demote → exactly one primary after recovery), segment 11 (with 3 arbiters, 1 down still renews without freezing, only 2 down breaks the majority and fail-safes), and segment 13(c) (when the peer is partitioned rather than dead, degradation can only come from arbitration evidence).
- **A partition ≠ a crash** (pinned on 2026-11-28 by the black-hole socket measurement of `test_ha.sh` segment 13): a partition has the shape **handshake succeeds, frames are written out, the reply never arrives**, which is two different code paths from a killed peer's `Connection refused` — the latter fails inside `connect_bounded` (not one frame is sent), while the former can only be released by a **read timeout** returning the thread (`SYNC_REPL_ACK_TIMEOUT`=2s, `CONTROL_TIMEOUT`=2s), so the kill-style cases do not cover it. Measured: after the peer falls into the black hole, one `--sync-repl` write returns in **4.11s** (= two write-intent ops × the 2s ACK timeout), and the standby promotion completes in **2.80s**, neither stretching to minutes. Without a witness a "silent peer" and a "dead peer" are evidentially indistinguishable, so the standby promotes anyway and the old primary never learns and keeps writing (segment 13(b) turns that window into an assertion); with a witness, on the same ground the old primary self-demotes **on arbitration evidence alone**, its writes are refused with `E_ROFS` while reads keep being served, one primary throughout (segment 13(c)). An async-replication tick failure is no longer swallowed by `Err(_) => continue`: each attempt counts one `ha peer heartbeat failures`, at the first moment it logs `meta HA: peer … is not answering heartbeats (<cause>)`, then repeats every `PEER_QUIET_REPEAT`=20s, and on recovery it logs the recovery line; the two transport shapes have mutually exclusive wording (`connect failed: …` versus `the connection stayed open and said nothing for 2s`), pinned in both directions by segments 13(b)/(d), with the throttling pinned by three `peer_quiet_tests` unit tests independent of the wall clock.

> **Honest labeling:**

- **RPO**: with the default async, **RPO ≈ 500ms**; under an extreme failure the last <500ms of writes may be lost. `--sync-repl` brings it down to 0.
- **Without a third arbiter, split-brain cannot be prevented**: with strictly two nodes and no `--witness`, the double-write window is **unbounded** (a hard CAP boundary), and the black-hole socket measurement (`test_ha.sh` segment 13(b)) confirms it: with no arbiter, a peer that is **partitioned** is indistinguishable from one that was **killed**, the standby promotes anyway and the old primary keeps writing; configure one and you get fail-safe — when the arbiter **majority is unreachable** it **freezes writes** instead of writing blind or promoting blind, converging the double-write window to **within the lease safety margin** and guaranteeing convergence to a single primary (segment 13(c): the old primary never received a single word from the peer, yet demoted on arbitration evidence alone).
- **The cost**: one fan-out to the arbiter list per lease renewal; the witness must share a node with the content disk (see above). (N=1 is a single arbiter, whose majority is 1.)

>

[← previous**§17 Architecture and principles**](#17-·-architecture-and-principles-·-expert) · [next chapter →**§19 Authentication / read-only / performance**](#19-·-authentication--read-only--performance-mechanisms-·-expert)

## 19 · Authentication / read-only / performance mechanisms · expert

> **Chapter goal** understand token dual-plane authentication, the difference between read-only and refusal semantics, bandwidth shaping and telemetry; configure per-plane gating. **Prerequisite** the permission model of §11. **Skippable** day-to-day use only needs the token syntax and the `--bw-*` parameter table looked up; revisit the underlying mechanisms as needed.

### Token dual-plane authentication

A central server listening bare on the LAN lets any host on the same segment read and write objects by key and open other people's views. Add a shared passphrase (it covers the data plane `OP_OPEN` and the metadata plane `M_OPEN` together):

```text
$Y data-server     --listen 0.0.0.0:50100 --data-dir /data/cluster --token s3cr3t
$Y meta-server --meta-dir ... --listen 0.0.0.0:50110 --token s3cr3t
$Y mount --view alice --manager ... --roster-key-file ... --token s3cr3t -m /mnt/alice
```

A token mismatch → PermissionDenied directly at connect time, no retry. An empty token (default) = LAN-trusted with no authentication, for trusted internal networks only. The key's view binding / read-only (`--view`/`--ro`, see [§14.9.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced)) is in [§11](#11-·-shared-views-and-the-permission-model-·-advanced).

### Revocable per-caller credentials (the API key gate)

A token is one shared passphrase — any host holding it can mount, and you cannot tell "who mounted"; kicking one caller out means rotating the token and disconnecting everyone. The same entry point can instead take keys minted by `grovefs apikey` (`--for mount` opens only the mount/data entry, authentication recognizes only the SHA-256, the plaintext is kept separately as a reversible copy), auditable and revocable per caller; adding `--view V` **binds the key to a single view** (opening another view is refused with `E_AUTH` at the handshake), and `--ro` makes the server **enforce read-only per write-intent op** (`E_NOTPERM` on the meta plane, content writes `EROFS` on the data plane) — those two dimensions fold "who may touch which tree, read-write or read-only" into the credential itself, enforced by the server op by op:

```text
$Y apikey --meta-dir /data/cluster create --label client-a --for mount   # 回显全文，库里同时留一份可逆副本
$Y apikey --meta-dir /data/cluster create --label reader --for mount --view alice --ro   # 视图绑定 + 只读
# PG 后端把 --meta-dir /data/cluster 换为 --meta-store <与服务端同一个 URI>（key 落 grovefs_control.api_keys，即时对全库生效）
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --require-api-key
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --require-api-key --meta-dir /data/cluster
$Y mount --view alice --manager ... --roster-key-file ... --api-key '<id>:<secret>' -m /mnt/alice  # 或 export GROVEFS_API_KEY 使密钥不进 argv
$Y apikey --meta-dir /data/cluster calls --limit 20   # 每次挂载连接(含被拒)都归属到具体 key
$Y apikey --meta-dir /data/cluster revoke --id <id>   # 封停该 key 的活挂载(秒级)
$Y mount --view bob --manager ... --roster-key-file ... --api-key '<reader key>'   # 绑定 alice 的 key 挂 bob
error: permission denied: this api key is bound to view 'alice', not 'bob'   # 视图绑定 key 开其它视图即拒
$ mkdir <ro key 挂载点>/x   # --ro key 的挂载写一律被服务端拒，客户端据握手标志落内核只读
bash: ... Read-only file system
```

The two key differences from a token: ① **each refusal reason comes back to the client byte-for-byte with the handshake** (a missing key / an unknown id / a ciphertext mismatch / a malformed key (no colon) / a scope mismatch / already revoked each have their own text), and the server **revalidates live connections every second** — after a revocation the mount is interrupted on its first server round trip, prints the server's verbatim text and **unmounts itself cleanly** (no leftover `Transport endpoint is not connected`), while mounts of other keys are unaffected; ② mount connections and governance calls are auditable in the same table. `--token` and `--require-api-key` can be on at the same time (both must pass); with neither on, the behaviour is exactly as if no gate existed (auditing still lands). Both plane gates are **opt-in**; `data-server --meta-dir` defaults to **its first `--data-dir`** (no parameter needed for same-host colocation, a split-disk deployment must point correctly — pointing at an empty key database fails closed and every mount is refused). The detailed echo and the honest boundaries are in [§14.9.1](#14-·-customization-and-display-lens--derived--alias--fork--mcp-·-advanced) and [USAGE.en.md §17.5.1/§4](../USAGE.en.md).

#### data-server --meta-dir · when it is actually needed (decided by the backend; do not remember it as "always required")

`--meta-dir` is **unique to data-server**, and it only takes effect when `--require-api-key` is on, telling it "where to read that key registry". **Whether it is really used is decided entirely by the control-plane backend** — in the source `ApiKeyStore::open_for(kbase, store)`, `store` takes precedence over `kbase` (`store` being the explicit `--meta-store`, otherwise the env `GROVEFS_META_STORE` fallback):

| Backend case | Where the key is read from | `--meta-dir` |
| --- | --- | --- |
| **PostgreSQL** (`--meta-store postgres://…` or `GROVEFS_META_STORE` pointing at PG) | the shared table `grovefs_control.api_keys`, the very same registry `meta-server` uses | **ignored, not needed** (carrying it is not even looked at, keys never land in a local file) |
| **SQLite**, and the key database sits under this node's **first `--data-dir`** (same-host colocation) | `<first --data-dir>/meta/_control/api_keys.db` | **omit it** (the default is the first `--data-dir`) |
| **SQLite**, and the key database is **somewhere else** (control plane and data on separate disks/machines, or several `--data-dir`s with the key not in the first) | `<meta-dir>/meta/_control/api_keys.db` | **must be pointed explicitly and correctly**; pointing at an empty key database fails closed and every mount is refused |

By contrast, `meta-server` has no such "point somewhere else to find the key database" trouble — its control-plane root is its own `--meta-dir` (SQLite) or `--meta-store` (under PG, `--meta-store` is the control-plane root and `--meta-dir` may be omitted, §22.1). The mnemonic: **with PG omit it, with SQLite colocated omit it too, only a split-disk SQLite has to write it**.

### Read-only mounts

```text
$Y mount --view alice --mountpoint /mnt/alice_ro --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --ro
```

Every write operation returns `EROFS` (a double guarantee: kernel `MS_RDONLY` plus a filesystem-side guard). Suited to distribution/archive views.

### Performance knobs

| Item | Description |
| --- | --- |
| `--threads N` (default 4) | FUSE concurrent-dispatch worker threads, each with its own `/dev/fuse` fd (`clone_fd`, Linux 4.5+). `0` = single-threaded (legacy / A-B comparison). |
| Chunked parallel IO | Client reads ≥1MiB are sliced into 1MiB pieces fetched concurrently; writes ≥4MiB are sharded concurrently (no protocol change). **Both thresholds are at the scale of a single backend call**: measured on this machine (5.4 + fuser 0.18) a mount READ is always 128 KiB and WRITE callbacks come back at 1 MiB (add `--stats` to the mount and read `.grove-stats` to observe — the number is taken on the kernel-mount side; the client shell has no `--stats`, but it links the same `src/remote/client.rs`: `io.remote.chunked` stays 0), so streaming large files over a mount does not take this path, its concurrency coming from kernel readahead and `--threads`; this path serves callers that hand several megabytes at once directly to `StorageBackend`, and it is gated by `tests/remote_roundtrip.rs`. |
| `--o allow_other` | Extra fuser mount options passed through. |
| touch debouncing | Metadata mtime has only epoch-**second** precision, so `write()` touches `mtime/ctime` only when "the current second ≠ the second recorded for that inode"; a newly created file records the creation second directly (a first write within the same second no longer touches); the `SETATTR` the kernel writes back at close follows the same rule — a written-back mtime landing in the same stored second is not persisted, and an equal written-back size is not ftruncated, so a "create → write → close" small file pays exactly one create transaction. |
| Metadata read connection pool | One pool of warm read connections per view (SQLite warm floor `READ_POOL_SIZE = 1`, burst retention cap `READ_POOL_RETAIN = 8`, env `GROVEFS_SQLITE_READ_POOL` raises the floor 0–16; PG warm floor `PG_READ_POOL_SIZE = 4`, env `GROVEFS_PG_READ_POOL` / ceiling `GROVEFS_PG_READ_POOL_MAX`) serving `lookup`/`getattr`/`readdir`, so reads never queue behind the write lock, opened on demand during a cold burst and returned after use; on the write side SQLite uses a single connection and PG a write pool of 8 (`GROVEFS_PG_WRITE_POOL` tunable; both are **warm floors**, the burst retention cap being set separately by `GROVEFS_PG_*_POOL_MAX`, §24.1). This pool lives on the **server-side storage engine** and is unrelated to the client's `--threads`. |
| Directory paging + READDIRPLUS | `readdir` is pushed down into SQL pages plus a keyset cursor every 32 rows (any resumed read no longer pays an OFFSET scan), attributes coming back alongside the directory entries in one go; `--no-readdirplus` turns it off for an A/B. |
| Staged latency telemetry `--stats` | Aggregates the wall-clock latency of the stages inside one op into p50/p90/p99/max, **off by default and zero cost**, enabled only when troubleshooting. |
| PG commit durability `GROVEFS_PG_SYNC_COMMIT=off` | A session-level `SET synchronous_commit = off` on write connections, so COMMIT returns without waiting for the local WAL to land. Two-round comparison on the same rack (`bench_pg_conc.sh`, N∈{1,4,8}, T=8, 6s, with the write statement cache already in place): **3,305 / 5,225 / 4,284 → 3,194 / 6,142 / 4,180 ops/s** — the only stable conclusion is **N=4 (write pool saturated) +18%**, N=1/N=8 falling inside single-run jitter (−3% / −2%; the earlier two-round comparison likewise had N=4 alone winning +29%). The cost: **on a crash the most recent committed transactions may be lost**, and with `synchronous_standby_names` configured it no longer waits for standby confirmation either (RPO=0 requires keeping the default `on`); SSI, the ledger and the governance invariants are unchanged. |
| The round trips of a remote name creation | `M_CREATE`/`M_SYMLINK` inline the just-committed row into the reply (`create_node_with_attr`), so the client fills the FUSE reply directly and one create pays only the two round trips `LOOKUP` + `M_CREATE`. Measured on the same remote mount point with 1500 sequential creates: `remeta.rpc` **2.003** per create, **0.360–0.407ms/op**; against an old server whose reply carries no row, the client falls back to one extra `M_GETATTR` automatically. |
| PG write statement cache | The write path caches prepared statements per connection just like the read path: ≤32 per PG write connection (`WRITE_STMT_CACHE_CAP`, covering `INSERT` / lookup by name / `DELETE` / `rename` / the four `setattr` variants / the lock op and the three ledger statements). `postgres` 0.19 has no `prepare_cached`, so the cache is hand-built: `WriteTx` shadows `Transaction::query/execute` with inherent methods, hitting **without one word of the SQL inside the transaction body being changed**; statements survive `COMMIT`/`ROLLBACK`, and only a DDL that changes the result type reports `0A000`, in which case that entry is evicted and falls back to one unnamed statement. Measured on a single connection in one transaction **577–670µs → 316–330µs** (−45%), and on the FUSE rig with N∈{1,4,8} write throughput **3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s** (N=8 +30–36%). |
| Write statement cache (SQLite) | The engine caches on the connection the "does this view already have that key" `COUNT`/`INSERT`/`ino` backfill of `create`, the row lookup/deletion/reference counting of `unlink`, and the increments and decrements of the ledger `holders` (`prepare_cached`), so the same SQL is no longer parsed row by row on the spot. Engine-level microbenchmark (same transaction, same batch of statements, N=1200): a single create **83µs/row**, groups of 3 **38µs/row**, groups of 8 **25µs/row**. The delete side takes the same road: single-threaded `rm` of 2000 small files **3,013 files/s** (`meta.unlink` p50 **101µs**, mean 126µs), and the parallel gain comes from **commits overlapping on the server side** (see the next row). |
| Parallel deletion | There is no client-side group commit on a mount (the client holds no authoritative tree and cannot fold N requests into one transaction), so the parallel-delete gain comes from **commits overlapping on the server side**: SQLite writes still serialize on the same authoritative connection, but WAL lets the fsyncs of concurrent commits overlap, and each op no longer has to wait for someone else's transaction either; byte reclamation (`backend.remove`) already happens inside the data-server process. Same mount point, `--threads 16`, one parent directory per thread, 400 files per thread (python driver, `.build-bin/probe_unlink_cluster.sh`): T=1 **2,082** / T=2 **4,270** / T=4 **5,062** / T=8 **5,120** / T=16 **5,767** files/s. Batch transactions remain an engine capability: deleting N rows in one transaction (N=2400) with batches 1/2/4/8/16 gives **53.9 / 30.0 / 18.7 / 13.2 / 10.8 µs/row**. |
| The server-side cost of console traffic: a resident control connection `GROVEFS_GATEWAY_CTL_PIN` | `grovefs web` holds one resident credential-pinned connection to the governance port by default (requests carry `"pin": true`, replies use `"pinned"` to signal reusability; the server unpins after 512 requests or 300s of silence, the client reopens after 60s idle), saving the two queries of the per-op TCP connect and authentication (the `api_keys` SELECT + the `last_used_at` UPDATE). Interleaved two-arm measurements on the four-machine PG rig at the same host: `def.list` p50 4.00→2.30ms, server CPU/op 833→417µs (−50%), P=16/32 throughput +18%/+25%, P=32 p50 83→26ms, while the difference at P≤8 sits inside the run-to-run spread; the audit row counts are identical on both arms and the op replies byte-identical (what is pinned is the credential, not the identity). `=0` reverts to one connection per request (so the A/B runs inside a single binary, and it doubles as the kill switch). The cost: a pinned session is revalidated at the `KEY_RECHECK` ≤1s cadence, so a revoke reaches a live session up to a second later; the new secret from a `rotate` only takes effect at the next reconnect. |
| The cost breakdown of one create | Cluster flavor (`meta-server` + `data-server` on this machine's loopback), N=2000, three arms against the same fresh view (`--stats` sampled on the client, so what it reads is the end-to-end round trip): **creating a file that only names and writes no bytes takes 0.281ms/op** (3,560 ops/s, `meta.create` p50 127µs, `remeta.rpc` p50 86µs), **`mkdir` 0.211ms** (4,741 ops/s, `meta.create` p50 117µs), **`utime` 0.391ms** (2,561 ops/s, `meta.setattr` p50 109µs). The first two pay two RPCs per op (`M_CREATE` inlines the just-committed row into the reply, saving a follow-up `M_GETATTR`), `utime` four (`lookup` + two `getattr` + `M_SETTIMES`) — so the `mkdir → utime` gap is mostly **the number of round trips**, and `file − mkdir ≈ 70µs` is the server work of naming a data_ref plus the cross-view ledger entry. **create does not touch the data plane**: the name lands in the database and it returns, the backend object being opened by the first `write`/`truncate` (each with its own `O_CREAT`) — a "create without writing" (`touch`, `cp -r` of an empty file tree) pays neither an open/close nor a cached fd. The semantic invariants are unchanged: a never-written file reports 0 bytes for `getattr`/`read` (a nonexistent object **is** an empty file), `fsync` succeeds, and `unlink` deletes only the name (the ledger has no object to reclaim). The failure surface is cleaner too: with `data-server` unreachable `touch` still succeeds (a name only crosses the metadata plane) and the first genuinely data-plane op reports the error (`fsync` gives `EIO`); a write without `fsync` already sits in the page cache, so the application could not have seen this failure anyway. On the same mount point, the concurrency curve of "create without writing" (one parent directory per thread, `--threads 16`, files/s): T=1 **3,201** / T=2 **6,329** / T=4 **8,683** / T=8 **4,846** / T=16 **4,640** — T≤4 is the net gain of overlapping commits, and from T≥8 the single write connection and RPC thread queuing cancel it out. **SQL is not the bulk of it**: raw SQLite on the same volume with WAL+NORMAL per commit **p50 46µs** (mean 404µs, the tail spikes coming from the periodic checkpoint's fsync), `synchronous=OFF` p50 30µs, `FULL` **16.7ms**, `journal_mode=DELETE` **20.5ms**, and the same code on tmpfs collapses entirely to ~26µs. So this flavor **offers no lower-durability knob such as `synchronous=OFF`** (it could be 3–7× faster, but the price is that a commit may still roll back after it has returned); to go faster, change the medium or change the backend. Scripts: `probe_sqlite_create_breakdown.sh`, `probe_wal_modes.sh`. |

**Unfolded: the values and boundaries of the read pool / paging / telemetry**

- **Read pool**: the SQLite engine holds a pool of warm read connections that read committed data under WAL read transactions, with its own writes visible immediately (the `reads_through_the_pool_observe_committed_writes` assertion), and when the pool is borrowed dry each read opens a temporary connection and returns it afterwards (returns capped); **the width is the server-side engine's own warm floor** — SQLite warms 1 (`READ_POOL_SIZE = 1`, one idle read connection costing about 3 fds) and retains up to 8 on a burst (`READ_POOL_RETAIN = 8`, measured to flatten out beyond ~8 concurrent readers); an HA standby / read-only engine pre-opens nothing, the first read establishing it on demand and returning it. This pool lives on the **server-side storage engine** (and on callers that embed the library in their own process) — there is no engine inside a mount process, what the client gets is `M_READDIRP`/`M_GETATTR` style results that push `offset/limit` down to the server, so it is unrelated to the client's `--threads`; `meta-server`'s concurrent RPC handlers each use their own backend's pool and never wait on one another. Measured on the cluster rig: raising the server-side warm read floor from 1 to 8 leaves the "create without writing" concurrency curve's shape unchanged (same arm: 3,213 / 6,344 / 4,864 / 6,101 / 4,337 files/s), because the bottleneck is the single write connection and RPC queuing, not the read pool. `GROVEFS_SQLITE_READ_POOL` (0–16) raises the **warm connection floor**, and the retention ceiling takes `max(floor, READ_POOL_RETAIN = 8)`; `0` disables the pool entirely (fewest fds, suited to thousands of inactive views). `PgEngine` holds the counterpart `PG_READ_POOL_SIZE = 4` read-only **warm floor** (`GROVEFS_PG_READ_POOL`, burst retention cap `GROVEFS_PG_READ_POOL_MAX` defaulting to the floor and quietly reclaimed past `--pg-pool-idle-secs`, §24.1; when none can be obtained it falls back to a write connection so failures surface honestly), and every read connection caches its own prepared statements (≤ 16 per connection: lookup/getattr/two readdir pages/lock probe/epoch read) — otherwise PG's `Client::query` sends an unnamed statement every time and forces a re-parse and re-plan; the caching gain is measured on the write path by `bench_pg_conc.sh` (same machine, same op sequence, the control group being readings from an uncached build, see §24.1 and USAGE §8); the PG write side commits in parallel through a SERIALIZABLE write pool of `PG_WRITE_POOL_SIZE = 8` (`GROVEFS_PG_WRITE_POOL`) with SSI conflicts retried transparently (see §11.2). The fd planning formula "active views × (fd per view) ≤ `RLIMIT_NOFILE`" is computed from the warm floor: at `READ_POOL_SIZE = 1` each view costs about 10 fds, so raising the floor has to be counted together with it.
- **Paging**: `readdir_page(parent, offset, limit)` is pushed down into SQL pages on both SQLite and PG; the kernel resumes reading wherever its reply buffer filled up and that offset does not line up with our page boundaries, so a cursor is recorded every 32 rows (`(parent,n) -> the name of row n-1`): any resumed read first locates with `name > cursor ORDER BY name LIMIT n` and then discards the in-memory prefix of fewer than 32 rows; any name change (create/unlink/rename/link) clears the cursors immediately. All listing SQL carries the always-true `name>''` to pin the plan onto `UNIQUE(parent_id,name)`; the directory nlink `COUNT` uses the covering index `(parent_id,is_dir)`. FUSE callbacks fill the buffer in geometric blocks (READDIRPLUS 32→1024, plain READDIR 128→1024); `FUSE_DO_READDIRPLUS` and the ordinary capability bits belong to different all-or-nothing groups, so a kernel without support falls back naturally. Both are gated by `supports_paged_readdir()`: local SQLite/PG, paged-capable `meta-server` remote mounts (the `M_READDIRP` frame) and `LayoutMeta` derivations/lenses (slice after materializing the shape) all use both; only an old server takes one full listing per buffer and does not negotiate PLUS.
- **Telemetry**: the stages are `op_total` / key resolution / backend IO / chunk fan-out / metadata DB / remote RPC — a troubleshooting tool rather than a throughput measurement. When off, each probe site short-circuits on a single relaxed atomic read (not even calling `Instant::now()`, no lock, no allocation), and the histograms are sharded per worker thread. The switches are `--stats` / `--stats-file <path>` / `--stats-interval <secs>` / the env `GROVEFS_STATS=1`; the read-only control node `<mnt>/.grove-stats` appears only when enabled (`cat` gives the current report), and on exit the final report is printed to `stderr`. End to end see `.build-bin/test_stats.sh`; **known deferred item**: counting errno for failed ops needs the counter registry extended, which this round did not do.

### Accelerations and kernel self-adaptation (new kernels take the fast path, old kernels degrade automatically)

| Item | Description |
| --- | --- |
| Background WAL checkpoint | Every writable view engine starts one background `wal_checkpoint(PASSIVE)` thread (every 1s, a `TRUNCATE` roughly every 30s) and sets its write connection to `wal_autocheckpoint=0` — moving the synchronous checkpoint stall out of the commit, off the write hot path; it shuts down with the engine's `Drop`, and read-only/standby engines do not start it. Measured (the same 3000-file mkdir): `meta.create` total **0.38s**, max **33ms**; `lookup` p50 17µs, `getattr` p50 36µs. |
| `--cache-ttl <secs>` read cache TTL | Enlarges the kernel attr/dentry cache TTL from the default 2s, suited to read-heavy or immutable trees (astronomy-style one-off streaming reads where "data never lands"). Safety boundary: cross-client freshness is still guaranteed by the default `notify` real-time invalidation pushes, and on new kernels (≥ 3.15) `FUSE_AUTO_INVAL_DATA` is negotiated (stale page data dropped when size/mtime changes); `--no-cache` always pins the TTL to 0. Capability bits are negotiated per their own group and `AUTO_INVAL_DATA` forms its own group → an old kernel loses only that bit without harming the rest. See `run_all.sh` `freshness`/`disp_fresh`. |
| `--bw-read <rate>` / `--bw-write <rate>` content bandwidth shaping | Puts a client-side GCRA token bucket on this mount's content reads and writes respectively, laying out non-overlapping time slots across the bytes actually delivered (over a long run the rate equals the cap exactly; a single op bigger than a 1-second budget is admitted at most 1 second early): reads before the reply, writes after landing, an over-budget op only sleeps until its own time slot, never dropping bytes or truncating, and the write-side delay naturally forms backpressure. The syntax accepts `K`/`M`/`G` (base 1024) and plain byte counts, `0`/absent = unlimited (one `rate == 0` branch on the hot path); env fallback `GROVEFS_BW_READ`/`GROVEFS_BW_WRITE`, and an illegal rate is refused at parse time. `--stats`' `bytes read`/`bytes written` lets you verify the actual throughput (when shaping is on, `op_total` includes the deliberate waiting and `backend_total` does not). Honest boundary: the client throttles itself, this is not isolation — bypassing FUSE to reach the data-server directly, or several mounts of the same view each taking a full budget; and the server cannot attribute content-addressed bytes to a particular view either. See `run_all.sh` `bwlimit`. |
| Kernel-adaptive large-block IO | `max_write`/`max_readahead` request 4MiB, with fuser and the kernel each truncating it against `FUSE_MAX_MAX_PAGES`: an old kernel (5.4) automatically drops to the page cap, 6.x+ uses bigger blocks = fewer round trips. Capability bits are requested **bit by bit** during `INIT` (`add_capabilities` is all-or-nothing per group, so asking bit by bit means the kernel missing one bit costs only that bit rather than the whole group): large `PARALLEL_DIROPS`, `WRITEBACK_CACHE`, `MAX_PAGES` etc. are all capability-negotiated, and when `ATOMIC_O_TRUNC` is granted the `O_TRUNC` truncation completes inside `open`, saving one `FUSE_SETATTR` round trip (measured: `O_WRONLY\|O_TRUNC` from 131µs/op on 5.4 down to 84µs/op). Every mount logs `grovefs FUSE caps granted: …` unconditionally, showing the bits this machine actually granted (`clone_fd` depends on `FUSE_DEV_IOC_CLONE`, which needs 4.5+; below that it falls back to a single worker thread). Large block reads and writes already sit close to the underlying floor, measured at only ~50–70µs added per FUSE op. |

> These accelerations are troubleshooting/tuning observations and **constitute no throughput or scalability claim** (consistent with the paper's boundaries); the numbers above are this machine's single-process `--stats` measured distributions, which show run-to-run jitter but are mechanistically attributable. The bottleneck of remote/PG backends is the network RTT and must be measured separately with `bench_remote.sh`.

> **A real echo** (a local SQLite mount with `--stats`, after some reads/writes / mkdir / readdir, the `[op]` section of `cat <mnt>/.grove-stats`, in µs; `[data-io]`/`[meta]`/`[counters]` have the same shape, the full list is in `USAGE.en.md` §6.1):

```text
GroveFS per-stage latency telemetry  (durations in µs)
  diagnostic tooling only — not a throughput/scalability claim
  bytes= is tallied only on the backend-boundary stages (read/write.backend_total, io.*);
    a 0 there is expected on op_total lines and means "not counted at this stage", not "no data"
  a latency of 0 is sub-µs (below the histogram's µs resolution), not a missing sample
  snapshot @ 2026-10-25 01:48:05

[op]
  read.op_total              ops=17       p50=164      p90=439      p99=445       max=445       mean=206      total_s=0.00    bytes=0
  write.op_total             ops=6        p50=1263     p90=3535     p99=3535      max=3535      mean=1599     total_s=0.01    bytes=0
  read.key_resolve           ops=17       p50=0        p90=1        p99=1         max=1         mean=0        total_s=0.00    bytes=0
  read.backend_total         ops=17       p50=80       p90=341      p99=343       max=343       mean=128      total_s=0.00    bytes=4000003
  write.key_resolve          ops=6        p50=1        p90=1        p99=1         max=1         mean=1        total_s=0.00    bytes=0
  write.backend_total        ops=6        p50=1175     p90=3359     p99=3359      max=3359      mean=1465     total_s=0.01    bytes=4000003
  write.touch_mtime          ops=6        p50=1        p90=148      p99=148       max=148       mean=40       total_s=0.00    bytes=0
```

>

[← previous**§18 High availability**](#18-·-high-availability-meta-server-primarystandby-and-fencing-·-expert) · [next chapter →**§20 Internals and extension development**](#20-·-internals-and-extension-development-·-expert)

## 20 · Internals and extension development · expert

> **Chapter goal** hooking up a new backend/client: the three-layer trait extension points, the wire-protocol frame format, the library-reuse surface. **Prerequisite** the §17 architecture plus Rust fundamentals; pure users need not read this chapter. **Skippable** readers who never change code may skip the whole chapter; symbol names follow the current code in `src/`.

Written for readers who change code to hook up a new backend, want to understand the wire protocol, or reuse GroveFS as a library. Every signature, constant and frame format in this section follows the current code in `src/` (line counts shift with evolution, so symbol names are the anchor points); after wiring up, run the full-board regression acceptance of [§15.5](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced).

### 20.1 The three trait extension layers: interface surface and every implementation point

| Abstraction | Defined in | Method surface | Existing implementations (the template to copy when wiring a new backend) |
| --- | --- | --- | --- |
| `MetaProvider` | `src/meta.rs` | 22 methods: `lookup/getattr/readdir` · `create_node/create_symlink/link_node/unlink/rename` · `set_mode/set_uid_gid/set_times/touch_mtime` · the lock surface `lock_op/get_lock/release_locks_of_owner/renew_locks` · `fence_handle/fetch_fence_epoch`; extension points carrying default implementations: `readdir_page`/`supports_paged_readdir`/`display_targets`/`flush_listing` | `MetaEngine` (SQLite, one database per view), `PgEngine` (PG, one schema per view), the `MetaStore` enum (choosing Sql/Pg at runtime), `RemoteMeta` (client→meta-server), `LayoutMeta` (the governance decorator) |
| `StorageBackend` | `src/backend/mod.rs` | 10 methods: `new_key/create/read/write/len/fsync/truncate/remove/import_at/statvfs`; must be `Send + Sync` (called concurrently from the fuser thread pool); `new_key` is the entry point for striping's self-describing keys — a backend must be able to parse every key it produces | `LocalBackend` (`blocks/<2hex>/<key>`, 256-bucket fan-out), `RemoteBackend` (TCP frames→data-server, connection pool), `ShardedBackend` (deterministic striping over several data-servers), `PlacementBackend` (multi-disk placement) |
| The governance decorator `LayoutMeta` | `src/layout.rs` | wraps any `MetaProvider`: source-path translation, **materializing no directory entries**; overrides `display_targets` to add synthesized coordinates, and overrides `readdir_page` to materialize the rendered result as slices per parent directory (4 directories / 400k rows / TTL 2s, computing per buffer once past the limit) — so derivations/lenses also benefit from paging and READDIRPLUS. Materializing is caching, and **it must be flushed by the invalidation push as well**: events where a peer changes the base tree do not pass through this lens (only this mount's own writes/reshaping go through `invalidate`), so the push path calls `flush_listing(coordinate)` while dropping the kernel entries; a client-side self-supplied lens is covered by `run_event_stream` and a server-rendered derived view by `broadcast_derived_display` — `tests/layout.rs` pins the interface semantics and the `disp_fresh` suite pins the <500ms convergence end to end | runs above FUSE and below the authoritative engine; the server-side derived view and the client's `--layout` share one implementation |
| The control plane `ControlStore` | `src/control.rs` | the dual-backend abstraction for view definitions/keys/audit: SQLite files (`<name>.layout`, nested embedded in the base directory, flat in `meta/views/` + `api_keys.db`) and the PG `grovefs_control` schema under the same contract | `grovefs view`/`apikey`/`mcp`/`data-server` reach the same URI through `--meta-store`/`GROVEFS_META_STORE` |

The wiring-point factories: a startup choice of the `backend::open_local(root)` kind maps CLI parameters into `Box<dyn StorageBackend>`/`Box<dyn MetaProvider>`, and the layer above, `GroveFS` (fs_impl), only ever sees trait objects — that is the mechanism itself behind local/remote/striping being transparent to the upper layers.

### 20.2 The wire protocol: the complete format of the custom TCP frames

Design goals (LAN, high throughput, zero NFS): a fixed-length header plus a variable body, all integers big-endian; a frame is written out in **one `writev`** (the 9B/20B header and the body/data go out in the same syscall, with the bulk payload going from the caller's buffer straight into the kernel, **not assembled into a temporary `Vec` first** — copying every byte one extra time just to build the frame is a pure loss on the hot path); the read direction is symmetric: response payloads land directly in the caller's destination buffer via `recv_response_into` — each 1 MiB chunk of a chunked read is written into the final position of the result `Vec`, **no per-chunk `Vec` and no concatenation copy** (peak memory halved, measured in [§21.3](#21-·-performance-tuning-methodology-·-expert)); one request–one reply per connection, at most one in-flight request per connection at a time, concurrency coming from the client connection pool; the server-side data-server starts a thread per connection, while meta-server's mount plane and governance plane each collect frames on 2 epoll loops and hand them to `GROVEFS_META_WORKERS` (default 8) worker threads for execution, so that the synchronous `StorageBackend` trait can be driven directly by fuser worker threads; the whole transport is isolated in `src/remote/proto.rs`, and switching to gRPC/HTTP2 would touch only that layer (the upgrade has been assessed as GO and deliberately deferred).

```text
# 请求帧与响应帧（均定长头 + 变长体，全大端整数）
request  : [u32 MAGIC][u8 OP][u32 body_len][body]
response : [u32 MAGIC][i32 STATUS][u64 VAL][u32 data_len][data]
MAGIC = 0x5948_4653 ("YHFS")；STATUS=0 成功，否则携带 raw errno；body/data 为大端编码字段串
# 防御上限
MAX_FRAME = 1<<28 (256 MiB)：声明超此值的帧直接拒收而非先分配后读，封死内存耗尽 DoS
MAX_READ_REQ = 8<<20 (8 MiB)：OP_READ 一帧能声明的读取上限，超限回 EINVAL 而不夹取——夹短即“读到 EOF”，会把后面还有字节的对象报成已结束；客户端每片只请 1 MiB
帧内条数（OP_BATCH_LEN 的 count、OP_LIST 回包的行数、M_TREE_DUMP 的节点数）先按「这一帧物理上装得下这么多条吗」验，装不下就是帧错误，不照 u32 声明去 with_capacity（四条字节即可让进程因分配失败而 abort）
key 前缀 u16：超 u16::MAX 的键在 release 构建夹到前缀能声明的字节数（帧仍可解析，该 op 按错键失败），debug 构建由 debug_assert 拦住——回绕会少声明字节数，把键尾读成后续字段，整条池化连接从此错位
```

| Plane | Opcodes (all defined in code, values are u8) |
| --- | --- |
| **Data plane** (`proto.rs`, client↔data-server) | `OP_CREATE=1 OP_READ=2 OP_WRITE=3 OP_LEN=4 OP_FSYNC=5 OP_TRUNC=6 OP_REMOVE=7 OP_STATFS=8 OP_OPEN=9 OP_FENCE=10`; `OP_OPEN` is the mandatory first frame after TCP accept (the body carries the token, optionally then `<id>:<secret>`; on refusal the reason verbatim goes back to the client in the response payload); `OP_FENCE` is the HA arbitration claim (carries the epoch, returns the prev before folding); **the five write-intent frames** (create/write/trunc/remove/fsync, `is_data_write`) carry a leading `[u64 epoch]` prefix in the body for the witness gate, while reads and the handshake frame do not |
| **Metadata plane** (`remote/meta.rs`, client↔meta-server) | `M_OPEN=16 M_LOOKUP=17 M_GETATTR=18 M_READDIR=19 M_CREATE=20 M_SYMLINK=21 M_LINK=22 M_UNLINK=23 M_RENAME=24 M_SETMODE=25 M_SETUIDGID=26 M_SETTIMES=27 M_TOUCH=28 M_SUBSCRIBE=29 M_PING=30 M_PUSH=31 M_FORWARD=32 M_SETLK=33 M_GETLK=34 M_RELEASE_LOCKS=35 M_RENEW=36 M_READDIRP=37`; the `M_OPEN` reply carries the resolved view identity and the flag bytes (derived read-only / fork content gate / alias governance…); `M_SUBSCRIBE` is the long-lived subscription channel of the real-time invalidation pushes; `M_PUSH/M_FORWARD` are internal frames for HA snapshot replication / write forwarding and are never sent by clients |

> **Extension rules (read this before changing the protocol)**: new capabilities always go through opt-in negotiation rather than a version-number overhaul: `M_READDIRP` is enabled only when the `M_OPEN` ack advertises the paging capability; the api-key fields of `OP_OPEN` need presenting only when the server requires them; stripe keys are self-describing via the `s<N>:` prefix, no prefix = a single object; the identity mode appends one more segment after `<stripe>`, a set fingerprint (distinguished by the number of segments, so decoding is unambiguous). Client and server must be on the same version (or both from the three-byte era): the `M_OPEN` ack always carries three capability bytes, a new client strictly validates that all three are present and, if any is missing (the peer being an earlier generation that sent only two), reports an error outright with no fallback. Measured: within the same generation where all three bytes are present, handshakes agree in either direction and both reads and writes work; the only thing worth flagging is that "an old two-byte-era client against the current server" parses leniently and ignores the third byte (content read-only), so mounting a **fork view** will not produce the content-read-only `EROFS` at the FUSE layer (the server does not gate the byte stream) — in the upgrade order, bring the service/storage side up to the three-byte generation first. The regression gates for frame-format changes: the Rust integration tests `tests/proto.rs`, `tests/remote_roundtrip.rs` and the bash board's `remote/resilience` suite.

### 20.3 Adding a new backend: steps, contract tests and trade-offs

1. **Choose the layer**: replacing only byte storage (e.g. S3/MinIO) → implement `StorageBackend`; replacing the directory-tree engine → implement `MetaProvider` (note that the lock surface and `fence_handle` are also inside the tree engine's duties and must be atomic); replacing both → implement the two layers separately, independently of each other.
2. **Implement the mandatory contract**: `Send + Sync`; `read` returns a short read at EOF, `write` past EOF extends automatically; `remove` is idempotent (leftover chunks can be cleared by GC); `statvfs` reports real capacity for `df`; if you use a self-describing `new_key` format, you must be able to parse every key your implementation produces.
3. **Wire it up**: in a factory function of the same kind as `backend::open_local`, return the new implementation's `Box<dyn …>` according to the CLI option; the layers above — `GroveFS`, `LayoutMeta`, MCP — need zero changes.
4. **Declare capabilities**: only a `MetaProvider` that can page inside the store may override `supports_paged_readdir()=true` (overriding `readdir_page` at the same time), otherwise keep the default (full listing, no READDIRPLUS negotiation); when writing a new lens-like decorator, supply the invalidation coordinates in `display_targets`, and to benefit from paging you must also override `readdir_page` (the existing `LayoutMeta` already does: materialize the shape per parent directory and slice it); **once you cache a listing yourself you must also override `flush_listing` and have the invalidation push call it**, otherwise the cache presses push invalidation back down to the TTL scale (`disp_fresh` is exactly the gate on that contract).
5. **Acceptance**: first run the corresponding contract-test template (data plane: `tests/stripe_probe.rs`/`remote_roundtrip`; metadata plane: `tests/meta.rs`/`meta_roundtrip.rs`/`fanout_scale.rs`), then `bash .build-bin/run_all.sh` to GREEN on the whole board (including the posix/e2e/edge end to end); any new performance claim must come with a rerunnable benchmark per [§21](#21-·-performance-tuning-methodology-·-expert) — no measurement, no claim.

#### Known architectural trade-offs (worth knowing "why not built the other way" before taking it over)

- **A single authoritative serialization point rather than distributed consensus**: one tree of one view is landed in the database by one meta-server process only, and clients converge into it — which eliminates divergence between replicas; write scaling inside a single node is handled by parallelizing on the PG write pool (§11.2), and **multi-authority across nodes is deliberately not done** (the complexity/benefit ratio does not pay off; HA uses primary/standby + fencing to solve availability, not write scaling); multi-PG-instance placement under a single authority is a formally supported surface (§24: registry + placement table + `view move`), with each view still being single-writer.
- **No Redis cache layer**: view trees need transactions (rename/unlink/refcount) and row-level arbitration (locks); the K/V+TTL model is not isomorphic, and forcing it in amounts to rebuilding PG at the application layer (the trade-off record is in §11.2).
- **A deliberately paper-thin transport layer**: one request–one reply with no in-connection multiplexing, concurrency scaled horizontally through connection pools; that lets the synchronous traits be used directly, at the cost of long-tail connection overhead — the gRPC upgrade gate has been assessed GO and is a deliberate deferral, not overlooked technical debt.
- **MCP hand-writes JSON-RPC without a framework crate**: only the commonly used method surface is implemented (the declared capabilities exclude resource subscriptions and listChanged), and newline-delimited frames make the wording easy to assert byte-for-byte from bash.

[← previous**§19 Authentication / read-only / performance**](#19-·-authentication--read-only--performance-mechanisms-·-expert) · [next chapter →**§21 The tuning methodology**](#21-·-performance-tuning-methodology-·-expert)

## 21 · Performance tuning methodology · expert

> **Chapter goal** master the five-step "measure before tuning, one variable, always re-measure" closed loop and the knob table, replacing guesswork with measured numbers. **Prerequisite** the `--stats` telemetry of §15.3. **Skippable** readers who never tune need remember only one line: no measured number, no benefit claim.

There is exactly one principle: **measure before tuning, always re-measure afterwards, and make no benefit claim without a measured number** (the same root as the honest boundaries of [§23](#23-·-honestly-labelled-boundaries-·-mandatory-reading-for-everyone)). This section gives the complete "symptom → knob → verification" loop and the measured floors already on record.

### 21.1 The tuning loop: a five-step closed cycle

1. **Baseline**: run the target workload once against the untouched mount/service first and keep the `--stats-file` report as the comparison (the direction of a difference is more reliable than its absolute value: loopback measurements show run-to-run jitter).
2. **Locate**: see which stage holds `total_s` in the report's four sections (`[op]`/`[io]`/`[meta]`/`[counters]`), then map stage → subsystem against [§15.3](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced); also check the `grovefs FUSE caps granted` line in each mount log to see which fast paths this machine's kernel actually granted.
3. **One variable**: turn exactly one knob at a time (table below) and rerun the same workload; the `--stats-file` output is diff-friendly by design, suited to machine-checked A/B.
4. **Verify**: adopt a change only when the benefit goes the expected direction and is attributable to a mechanism; when in doubt, reproduce it under a fixed workload with `.build-bin/bench*.sh` (`bench_threads.sh` treats `--threads 0` as the legacy single-threaded control arm, `bench_striping.sh` verifies stripe aggregation, `bench_remote.sh` measures the network link).
5. **Regression**: any tuning that changes default behaviour (enlarging the TTL, turning off READDIRPLUS) requires rerunning the relevant specialized suites (freshness/disp_fresh verify that the freshness contract is not broken by the tuning).

### 21.2 Knob inventory: symptom → action → cost

| Symptom | Knob | Mechanism and cost |
| --- | --- | --- |
| many metadata round trips, frequent small IO | `--threads N` (default 4) | each thread has its own `/dev/fuse` fd (clone_fd, kernel 4.5+) and dispatches concurrently; raise it especially in lock-waiting scenarios (a synchronous polling lock wait occupies a worker). Cost: thread count × stack memory, with diminishing marginal returns — use bench_threads to find the knee |
| repeated `ls` on large trees (read-heavy/immutable) | `--cache-ttl <secs>` (default 2) | enlarges the kernel attr/dentry TTL, cutting repeated LOOKUP/GETATTR; freshness is still backstopped by invalidation pushes + AUTO_INVAL_DATA (≥3.15). Cost: the upper bound on peer-visible delay grows; `--no-cache` pins it to 0 |
| throttling one mount while copying large data / running a backup | `--bw-read` / `--bw-write <rate>` | the client GCRA token bucket schedules by delivered bytes, an over-budget op only delays and never drops bytes; `0` = unlimited. Honest boundary: self-throttling is not isolation (several mounts / a raw-protocol client get around it) |
| an extreme cross-peer visibility race window is unacceptable | `--no-cache` | DIRECT_IO + zero TTL bypasses the kernel cache entirely; cost: markedly more round trips — a backstop, not a default |
| A/B troubleshooting | `--no-readdirplus` | falls back to plain READDIR plus per-entry LOOKUP, for A/B debugging only; derivation/lens mounts never negotiate PLUS anyway, so this switch is a no-op there |
| one data-server's capacity/bandwidth maxed out | `manager define --data a,b,c` striping | files ≥16MiB are round-robined across nodes in 16MiB blocks, aggregate capacity scaling linearly; **honest**: on a single already-saturated link there is measurably no throughput gain, so a gain may only be claimed with genuinely independent links |
| serialized metadata writes becoming the bottleneck (several clients rewriting the same view) | `--meta-store postgres://…` | one write connection becomes a SERIALIZABLE write pool of up to 8 connections, disjoint rows truly in parallel with SSI conflicts retried transparently; cost: PG operations enter the picture, and it is mutually exclusive with the built-in HA |
| network RTT dominating remote reads | kernel readahead + `--threads` (built in) + the link itself; with several databases, stripe fan-out | chunked concurrency (reads ≥1MiB / writes ≥4MiB, ≤ 8 parallel chunks, zero protocol change) only serves callers that hand big blocks to the backend directly: measured on this machine a mount READ only reaches 128 KiB and write callbacks 1 MiB, `io.remote.chunked` stays 0, so mount reads cannot lean on it. Making a mount read faster only means changing the link / deploying closer (or spreading the content stripe across several data-servers); the software layer is already at the floor |

### 21.3 The measured floors and numbers on record (rerunnable, not a claim)

- **FUSE's own overhead**: large block reads and writes add only ~50–70µs per op (already at the underlying floor, §19 measured).
- **readdir measured**: `ls -l` on a 5001-entry directory takes **2.56s** locally (5.22s with `--no-readdirplus` leaving only paging); remotely over `M_READDIRP` the same directory takes **2.29s** (4.22s with only paging; the two outputs byte-identical once sorted, §17). The keyset cursor + a pinned plan + the covering index for directory nlink push the same mechanism to the 100k scale: `ls -f` on a 10,002-entry directory takes 131ms; on a 100,002-entry directory 1.19s (fork 1.19s, a 100-rule derivation 1.01s / re-reading within 2s 0.12s).
- **Background WAL checkpoint**: the 3000-file mkdir gives `meta.create` total 0.38s, max 33ms; `lookup` p50 17µs (§19).
- **Metadata write floor (several clients concurrently, rerunnable with `cargo test --release --test meta_ledger -- --ignored --nocapture`)**: 1/2/4/8 views each creating concurrently (200 creates per view, release): **1416 / 1397 / 1274 / 1264 ops/s** (i.e. **0.7–0.8ms** each; dropping to ≈0.39ms after the WAL switch below), rename **9.5–12.1k**, unlink **1.2–1.5k**, **barely dropping at all with the view count** — the ledger write itself is serialized by `BEGIN IMMEDIATE`, and `LEDGER_SERIAL` is not an extra wall (removing it makes things worse); after switching `refs.db` from the default rollback journal to WAL, 8-view create/unlink go **1264/1213 → 2513–2585/1686–1717** and 1 view **1416/1405 → 2565–2654/2585–2714** (ranges over three reruns; the synchronisation semantics unchanged: still a single writer, still in the same transaction as the node row). Headroom reference: temporarily turning the ledger write into a no-op gives create **~10.5k/s**, i.e. "committing the shared ledger" is still the dominant cost of a metadata write, details in [§13.3](#13-·-data-handling-layout--striping--gc--backup--migration-·-advanced).
- **Chunked read without the concatenation copy (rerunnable with `cargo test --release --test chunked_read_bench -- --ignored --nocapture`, each round in a separate process)**: reading the same 256 MiB object, **peak RSS 527 → 271 MiB** (the old path = a per-chunk `Vec` of 256 MiB + a 256 MiB concatenation target, the new path only the destination buffer); under loopback page cache **40ms** (the old path 185ms, which includes ≈23ms of re-entering the common dispatcher per chunk and ≈120ms of concatenation copy), with the byte checksums strictly equal.
- **Metadata migration scale**: measured on the cluster flavor — a 5,052-node view `export` takes **0.07s** producing 1,161,499 B, `import` **0.53s** (including the ledger rebuild), and after starting the service and mounting, enumerating 5,000 files takes **0.22s**, independent of the data volume; rerunnable with `bash .build-bin/perf_migrate_scale.sh` (§14.8.2).
- **Data-plane CPU floor (a single data-server process, loopback + page cache, rerunnable with `bash .bneck/probe_ds_cpu.sh`)**: writes at 1 client/8 streams **1.04 → 0.92** CPU-s/GiB, 4 clients/32 streams **1.28 → 1.07**; reads at 1 client/8 streams **0.40 → 0.32**, 3 clients/24 streams **1.04 → 0.89** (two builds on the same machine compared back to back: frames switched to `writev` + the client write path no longer copying the payload). Converted: roughly one core sustains 1 GiB/s of writes, and reads cost less per byte — `CPU` is not the first wall, **you hit the fd budget and the NIC first, and only then CPU**. The fd side has its own regression probe `bash .bneck/probe_fd_emfile.sh <binary>`: under `ulimit -n 512` with 20k objects, fds stay stable around ~170 throughout, no EMFILE.
- **Freshness upper bound**: with the default push invalidation, A writes and B sees it in <500ms (measured by the freshness suite across 100-line append/truncate/reverse-read scenarios, §12).
- **Areas with no claim made**: all verification happened over 127.0.0.1 loopback, real multi-machine/fio-grade benchmarks were not run — after moving environments the numbers must be re-measured before they may be written into any conclusion (§23).

> **Anti-pattern reminder**: treating a `--stats` report as a throughput claim (it is a per-stage latency troubleshooting tool); claiming stripe benefits over loopback; using an enlarged TTL instead of push invalidation to "optimize" a multi-writer scenario (the freshness window stretches out to the TTL); blindly raising `--threads` without looking at the knee. Each of these corresponds to an honest boundary in §23, and the suites plus the bench scripts are the channel to refute or confirm them verifiably.

[← previous**§20 Internals and extension**](#20-·-internals-and-extension-development-·-expert) · [next chapter →**§22 Command quick-reference**](#22-·-command-quick-reference-·-everyones-cheat-sheet)

## APPENDIX · Quick reference and boundaries

The command quick-reference and the engineering-integrity boundaries: for looking things up, not for reading straight through.

## 22 · Command quick-reference · everyone's cheat sheet

### 22.1 One big table: the same job, how SQLite and PG write it (see the note under the table for the treedb flavor)

The middle two columns are **commands that run directly on that flavor** (the shared credential parameters being omitted), and the last column marks only "one flavor can do it" and "the destination differs". Whether the feature surfaces are aligned is measured by the 20-row matrix in [§15](#15-·-operations-and-verification-logging--monitoring--troubleshooting--regression-·-advanced); what is answered here is **how to write it and where to run it**.

| The job | SQLite (default) | PostgreSQL | Only one flavor can do it / the destination differs |
| --- | --- | --- | --- |
| Create a base view (the physical tree) | `view --meta-dir D create --view V` | `view --meta-store postgres://… create --view V` (a multi-instance registry may pin it with `--pg-instance NAME`, §24.4) | only the storage where the tree lives changes |
| Pre-build the directory hierarchy | `view create --view V --manifest M` (or `init --manifest M`) | after building the tree, `view import --view V --in dump` | a manifest is a local seed; a remote database can only take a dump |
| Derived lens | `view --meta-dir D define --name lens_V --base B --rules F` | `view --meta-store postgres://… define …` | where the definition lands: on SQLite `nested` defaults to `meta/<base>/V.layout` (`flat`: `meta/views/*.layout`) / on PG `grovefs_control.view_defs` |
| Pure alias | `view --meta-dir D alias --name bias_A --real R` | the same, switching to `--meta-store` | as above (each flavor's definition lands in its own control-plane storage) |
| fork (an independent metadata tree) | `view --meta-dir D fork --name X --base B` | `view --meta-store postgres://… fork …` | both flavors copy the whole tree in one transaction (booking the ledger in the same transaction); the multi-instance flavor may add `--pg-instance S` to pin the tree to a shard, while the ledger holding is still recorded on the instance where the base view lives (§24.4) |
| Graft | `view --meta-dir D graft --name F --src B --map PLAN` | `view --meta-store postgres://… graft …` | one transaction as long as it fits in one |
| Export metadata | `view --meta-dir D export --view V --out F` | `view --meta-store postgres://… export …` | the JSONL format is identical across flavors (no bytes) |
| Import metadata | `view --meta-dir D import --view V --in F [--as-fork B]` | `view --meta-store postgres://… import …` | the same JSONL works for both flavors, no separate dump per flavor |
| Rebuild the cross-view ledger | `refs --meta-dir D rebuild` | `refs --meta-store postgres://… rebuild` | both read the trees and recompute, run while quiet; the multi-instance PG recomputes per instance and sums the results (§24.4) |
| Move an existing view to another instance | — (each view already has exactly one home) | `view --meta-store file:REG move --view V --pg-instance NAME [--keep-source]` | **only the multi-instance PG flavor**: the four-step switch snapshot→build→flip→retire, with rollback and guards in [§24.5](#245-the-switch-mechanism-moving-an-existing-view-to-another-instance--·-view-move-·-) |
| Delete a base view (bytes included) | `view --meta-dir D rm --name V --base --data-dir R` | `view --meta-store postgres://… rm --base …` | PG: unbooking + `DROP SCHEMA` in one transaction |
| Scan for orphan objects | `gc --meta-dir D --data-dir R [--apply]` | `gc --control-server H:P --data-servers A [--apply]` | the in-place `--data-dir` form is **SQLite only** (tree and bytes on the same machine) |
| Usage accounting | `du --meta-dir D --data-servers A --total` | `du --meta-store postgres://… --data-servers A --total` | when the name does not exist, both flavors give the same `no tree for view …` |
| API key / call auditing | `apikey --meta-dir D list\|calls` | `apikey --meta-store postgres://… list\|calls` | destination: `api_keys.db` / `grovefs_control` |
| Native HA | `meta-server --role primary --peer ADDR [--witness W]` | — (handed to PG streaming replication / PITR) | **SQLite only**; PG is mutually exclusive with `--role/--peer` |
| Bringing an on-disk directory under management | `grovefs import --view V --source DIR` | `grovefs import --meta-store postgres://… --view V --source DIR --data-dir R` | all three flavors run it, but all require **the executing machine to hold the data root**: nodes go into their own backend, and the bytes always hardlink into this machine's `--data-dir/blocks/` |
| Start the metadata service | `meta-server --meta-dir D --listen …` | `meta-server --meta-store postgres://… --listen …` (under PG `--meta-dir` may be omitted, the server landing no authoritative data locally) | the client and mount commands are exactly the same on both flavors |

> **Only 2 places differ**: the two "SQLite only" items (native HA, the in-place `gc`). Directory ingestion `grovefs import` runs on all three flavors, but the bytes always land in the executing machine's `--data-dir/blocks/`, so like the in-place `gc` it runs on the machine that holds the data root. Every other command is **the same name, the same parameters, only `--meta-store` swapped**; definitions/keys/audit each land in their own flavor's control-plane storage (SQLite local files, PG `grovefs_control`) under the same discipline.

> **How this column reads for the treedb flavor** (experimental, needs a `--features treedb` build): the addressing knob is `meta-server --meta-store treedb://host:port[,host:port]`, and **the offline commands do not take it** — `view`/`mcp`/`refs`/`du`/`gc` given that URI refuse on the spot (only `meta-server` drives the engine), so the two left columns of this table merge into one on the treedb flavor: **all governance goes through `--control-server H:P --api-key '<id>:<secret>'`** (§14.9.2), byte-identical in shape to the PG flavor's remote arm. The destinations are then nearly isomorphic with the SQLite flavor but not exactly: the lens/alias/fork definitions sit alongside the server's local control-plane files under `<meta-dir>` (`meta/<base>/*.layout` and `meta/_control/{api_keys,web_accounts}.db`) — **that flavor has no local `refs.db`**, the holder count being maintained by the engine op by op; the lock shape differs too: `lock_op` answers `EPERM` directly (`treedb locks are per-inode, not per byte-range; POSIX record locks are not served here`, `flock` visibly failing on that flavor), the engine ledger's `bytes` is always 0 (the size authority is on the data plane), capacity planning asks `du --view V --meta-server H:P --data-servers A` (the offline `du --meta-store treedb://…` names it and refuses with the same sentence as `view`/`refs`) rather than asking the engine, and **only the tree** lives in the engine's `treedb-server --dir` directory; base views and forks have a physical tree, derivations and aliases have no entity (§8.3); a treedb-flavor fork **can be created, listed, deleted and mounted** (after mounting, structural writes are allowed and content is `EROFS`), while `graft`/`view export`/`view import`/`gc`/`refs rebuild` each refuse with their verbatim text on that flavor (§14.9.2). This flavor **has an instance registry** (`<meta-dir>/treedb_instances.conf`, one `name = host:port` per line, added/removed/edited from the web console's **Storage** page (`storage.*`, admin), adopting the `--meta-store` serving address into it at startup with the remaining lines being ledger only), but **no placement table** — a new tree picks the least busy writable engine among the `--meta-store` addresses, `view move` / `--pg-instance` belong to PG, and `--role standby / --peer / --witness` are refused as well; the in-place `gc --data-dir` is unavailable (`gc` with `treedb://` is refused on the spot), reclamation going through `gc --data-servers`; directory zero-copy ingestion, by contrast, does run — `grovefs import --meta-store treedb://… --source DIR` writes the nodes into the instance where that name is placed, through the engine's POSIX metadata ops, and the bytes still hardlink into the executing machine's `--data-dir/blocks/`.

### 22.2 Common commands quick-reference (by task)

| Purpose | Command |
| --- | --- |
| Mounting (the only mount form) | `grovefs mount --view U -m MP --manager H:PORT --roster-key-file F [--deployment NAME] [--token T] [--api-key ID:SECRET] [--ro] [--no-cache] [--threads N] [--run-as-uid N] [--layout F] [--stats [--stats-file F] [--stats-interval S]] [--foreground\|--log-file F]` (goes to the background by default and returns once the mount point is ready; the two coordinates are resolved only from the manager's signed roster — without `--manager`/`GROVEFS_MANAGER` or `--roster-key-file` it fails closed and refuses to mount; the hand-typed `--meta-server`/`--data-servers` have been removed from `mount`, see [§4.2](#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address)) |
| The display rule file | one line each `hide <src>` / `only <src>` / `map <src> <dst>` / `link <src> <dst>` (`#` comments, absolute paths, see §14.5) |
| Create a base view (the physical tree) | `grovefs view --meta-dir D create --view V [--manifest F]` (explicitly establishing a real storage tree; on PG switch to `--meta-store postgres://…` (a multi-instance registry may pin it with `--pg-instance NAME`, [§24.4](#244-multi-instance-the-instance-registry--view-placement)), every other parameter as-is, §22.1; **only deleting a base view truly reclaims the underlying bytes** — the physical GC happens only once the cross-view reference ledger reaches zero, see §13.3/§14.6) |
| Moving a view (multi-instance PG) | `grovefs view --meta-store file:REG move --view V --pg-instance NAME [--keep-source]` (the four-step switch snapshot→build→flip→retire; for rollback, guards and the scaling procedure see [§24.5](#245-the-switch-mechanism-moving-an-existing-view-to-another-instance--·-view-move-·-)) |
| Per-view connection-pool knobs (PG) | `grovefs view --meta-store postgres://… pool --view V [--write FLOOR[:MAX]] [--read FLOOR[:MAX]] [--idle-secs N] [--inherit]` (with no flag it just shows the current values; the declaration lands in that view's own schema `ctrl` table, travels with `view move`, and takes effect at the next engine open, see [§24.1](#241-connection-economics-the-warm-floor-and-the-retain-ceiling-and-the-three-solutions)) |
| Define a derived view | `grovefs view --meta-dir D define --name lens_V --base B --rules F` (stored in `D/meta/B/V.layout` (nested default, embedded in the base directory; `flat`: `D/meta/views/V.layout`; on PG it lands in `grovefs_control.view_defs`), `mount --view V` gives you the shape, a virtual view mounts read-only and writes go to the base name `B`, see §14.6) |
| Define a pure alias | `grovefs view --meta-dir D alias --name bias_A --real R` (a public name mapped 1:1 onto a real view: `A` has the whole tree writable, `R` cannot be mounted directly, see §14.8) |
| Rotating a public name after a leak | `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A` (write before delete, zero window: `A` becomes invalid and `R` stays unmountable throughout, see §14.8) |
| Create a fork view (organizable, not uploadable) | `grovefs view --meta-dir D fork --name V --base B` (copies the base view's directory entries into an independent metadata tree; structure writable, content EROFS, bytes shared through the ledger; `rm` deletes its own tree along with it and rebuilds the ledger; on multi-instance PG add `--pg-instance S` to land it on a shard, while the ledger holding is still recorded on the instance where the base view lives, [§24.4](#244-multi-instance-the-instance-registry--view-placement); see [§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork)) |
| Deliver only a small renamed part of the base view (an empty fork + grafting) | MCP `fork_view {"name":"F","base":"B","seed":false}` creates only the empty tree root → `graft_view {"name":"F","map":"<src>⇥<dst>"}` installs arbitrary directories per the plan, renaming entry by entry (a directory source brings its whole subtree); zero bytes copied, and the whole plan is one transaction as long as it fits. The CLI form `view fork --empty` / `view graft --map PLAN\|-` takes the same parameters and gives the same wording as the MCP tool; the mechanics are in [§14.8.1](#1481-fork-views-an-independent-metadata-tree-structure-writable-content-read-only-·-grovefs-view-fork) |
| Export/import one view's metadata (migration) | `grovefs view --meta-dir D export --view V --out F [--force]` (host-agnostic JSONL, containing no bytes) / `grovefs view --meta-dir D import --view V --in F [--replace] [--as-fork B]` (atomic replacement, preserving id/inode/hardlink/permissions; the bytes are copied separately in `blocks/`, see §14.8.2) |
| List/delete view definitions | `grovefs view --meta-dir D list` / `grovefs view --meta-dir D rm --name V` (derived/alias/fork share the same directory and command; derived and alias delete only the definition, a fork deletes its own metadata tree along with it, and undefined bare base views are listed too, see §14.8.1) |
| Delete a whole base view (reclaiming bytes) | `grovefs view --meta-dir D rm --name V --base [--data-dir R]` (deletes `meta/V/V.db`+WAL/SHM, `refs rebuild` rebuilds the ledger, reclaims exactly the bytes no other view holds; a governed name / a dependent definition / a live local mount are all refused, and the PG flavor uses the same command (unbooking + `DROP SCHEMA` + byte reclamation), see §14.8.3) |
| The agent interface (MCP) | `grovefs mcp --meta-dir D [--require-api-key]` (stdio JSON-RPC: spawned as a subprocess by the MCP client, offering the eight governance tools `list_views`/`define_derived_view`/`alias_view`/`fork_view`/`graft_view`/`remove_view`/`preview_rules`/`validate_definition` + the two read-only exploration tools `list_view_tree`/`get_view`, with rules inlined as text; the same validation and the same wording as `grovefs view`, control plane only; the same governance is additionally exposed through the commonly used method surface `resources/*`/`prompts/*`/`completion/complete`/`logging/setLevel`; `--require-api-key` optionally puts an API key gate on **the methods that read or write governance state** and records call auditing, see §14.9/§14.9.1) |
| API key and call auditing (incl. view binding / read-only) | `grovefs apikey --meta-dir D create --label L [--for any\|mcp\|mount\|admin] [--owner ACCT] [--view V] [--ro] [--note TEXT] [--ttl DUR]` / `list [--view V] [--label S] [--owner S] [--scope S] [--note S]` / `revoke --id ID` (unique prefixes supported) / `rotate --id ID` (re-mints the secret under the same id, bindings and audit all retained) / `secret --id ID` (reads the stored copy back, needs the wrap material) / `set-ro --id ID [--rw\|--ro]` / `calls --limit N` (default 20) / `update --id ID [--note TEXT] [--ttl DUR]` / `purge --before DUR [--dry-run]`: mint/list/read back/revoke/rotate/flip read-only/re-read the audit/edit the ledger/purge the audit by age, authentication recognizing only the SHA-256 digest, the plaintext being echoed once by `create`/`rotate` and kept as one reversible ciphertext, the key column of `list` being the **stored** head-and-tail fingerprint (not computed from the plaintext at read time), with scope/view/rw/created/last_used/expires/revoked/note columns and filtering by label/owner/scope/view/note, rows past their term marked `EXPIRED` in their own column (the row is still listed, authentication already refuses); `--view` binds a single view, `--ro` is server-enforced read-only, and the term of `--ttl` is compared by the server at every authentication (`update --ttl` is the recovery path of an expired key and refuses to edit a revoked id); used together with `grovefs mcp --require-api-key` to gate the methods that read or write governance state, or with `meta-server`/`data-server --require-api-key` to gate the mount entry; every call and every mount connection lands in the control plane (SQLite: `meta/_control/api_keys.db`; PG: `grovefs_control`), and revocation shuts down live mounts, see §14.9.1 |
| Rebuilding the cross-view reference ledger | `grovefs refs --meta-dir D rebuild`: recomputes the holder counts of `meta/_control/refs.db` from the existing view trees (§13.3), restoring the over-counts left by out-of-band database deletion (`rm meta/x/x.db`, a new `--home`); supported on both flavors and a healthy database needs no rebuild: on PG use `grovefs refs --meta-store postgres://… rebuild` (rewriting `grovefs_refs.holders`), both reading the trees and recomputing, run while quiet (§13.3/§16.8) |
| Diagnose/reclaim orphan objects (offline) | `grovefs gc --meta-dir D [--data-dir R] [--apply] [--older-than 24h] [--json]`: by default it only scans (the largest orphans / the keys the ledger still holds / the skipped items); `--apply` requires no live mount of this storage and no grovefs process on this machine; it never deletes keys the ledger still holds (run `refs rebuild` first); the in-place form is SQLite-only (PG refuses and the error text names the alternative path), while the remote form `gc --control-server … --data-servers …` works on both flavors, see [§16.8](#168-honest-words-on-capacity-and-reclamation--post-change-regressions) |
| Import an existing directory | `grovefs import --view V --source DIR [--prefix P] [--data-dir R] [--meta-store URI] [--dry-run]` (same-volume hardlink zero copy, re-runs incrementally; executed on the storage machine; accepted by all three flavors — nodes are written into the backend named by `--meta-dir`/`--meta-store`, and the bytes hardlink into this machine's `--data-dir/blocks/`, details in [§14.7](#147-zero-copy-intake-of-existing-data-·-grovefs-import-·--the-directory-stays-where-it-is)) |
| Unmount | `grovefs umount -m MP` |
| The data service | `grovefs data-server --listen IP:PORT --data-dir DIR [--token T] [--require-api-key [--meta-dir D]]` (`--meta-dir` defaults to the first `--data-dir`) |
| Metadata service (default SQLite) | `grovefs meta-server --meta-dir D --listen IP:PORT [--token T] [--require-api-key] [--role primary\|standby --peer ADDR [--sync-repl] [--witness ADDR[,ADDR...]]]` |
| Metadata service (PostgreSQL backend) | `grovefs meta-server --meta-store postgres://user:pw@host:5432/dbname --listen IP:PORT` (under PG `--meta-dir` may be omitted; mutually exclusive with `--role standby / --peer / --witness`) |
| Open the remote governance port (govern the same metadata from any machine) | `grovefs meta-server --meta-dir D --listen IP:PORT --control-listen IP:PORT [--meta-store URI]` (the second port only serves governance verbs, only accepts `admin` keys, and audits every call; the first admin key is minted on the disk-holding host with `apikey create --label L --for admin --owner ACCT`, see [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)) |
| Start the web console (accounts + base-view grants) | seeding during installation: `meta-server … --control-listen H:P --admin-user A --admin-password-file F` (only takes effect while the account table is empty); serving: `grovefs web --control-server H:P --api-key-file K [--listen 127.0.0.1:8787]`; headless: `web account create\\|list\\|passwd\\|role\\|disable\\|enable\\|rm`, `web grant add\\|rm\\|list` (see [§14.9.3](#1493-managing-views-and-keys-in-the-browser-and-parceling-base-views-out-to-accounts-the-web-console--·-grovefs-web-·-)) |
| Remote governance (handing out account keys, not database passwords) | `grovefs view --control-server H:P --api-key ID:SECRET create\|define\|alias\|list\|rm\|fork\|graft\|export\|import` / `apikey --control-server … list\|create\|revoke\|rotate\|set-ro\|calls\|update\|purge` / `refs --control-server … rebuild` / `gc --control-server … --data-servers …` (the env `GROVEFS_CONTROL_KEY` may stand in for `--api-key`; only `scan`/`lease` still have to run on the disk-holding host, see [§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)) |

### The full view-parameter table (honouring the §10 pointer)

| Parameter | What it does | Used by | See |
| --- | --- | --- | --- |
| `--meta-dir D` | the control-plane / metadata root | every `view`/`apikey`/`mcp`/`refs` subcommand (env `GROVEFS_META_DIR`) | §5 |
| `--meta-store URI` | a direct PG connection (the control plane follows the metadata backend), shaped `postgres://…` | `view`/`apikey`/`mcp`/`meta-server`/`refs`/`du` | §11.2 / §22.1 |
| `--control-server HOST:PORT` | switch to the remote governance port (`meta-server --control-listen`), touching no storage locally; mutually exclusive with `--meta-dir`/`--meta-store` | `view`/`apikey`/`refs` | §14.9.2 |
| `--api-key ID:SECRET` (governance) | an `admin`-scope account key for the governance port (env `GROVEFS_CONTROL_KEY`, then falling back to `GROVEFS_API_KEY`) | paired with `--control-server` | §14.9.2 |
| `--view V` | the tree name being built / the export subject | `create`, `export` | §14.5 / §14.8.2 |
| `--manifest F` | a seed manifest (`name⇥content`) | `create` (same as `init --manifest`) | §3 |
| `--name V` | the governed name (a derivation/fork/alias/removal target) | `define`, `fork`, `alias`, `rm`, `graft` | §14.6–§14.8 |
| `--base B` | the physical base-tree name | `define`, `fork` | §14.6 |
| `--empty` | the fork only creates an empty root and waits for `graft` to fill it | `fork` | §14.8.1 |
| `--rules F` | a rule file (`hide/only/map/link`) | `define` | §14.6 / §14.11 |
| `--real R` | the real view an alias points at | `alias` | §14.8 |
| `--retire bias_A` | rotate out an old alias write-before-delete (zero window) | `alias` | §14.8 |
| `--map F\|-` | the graft plan file (`-` = stdin) | `graft` | §14.8.1 |
| `--src V` / `--dest D` / `--skip-existing` | where entries are taken from (defaults to the fork's base) / the target directory for lines without a TAB / skip names that already exist | `graft` | §14.8.1 |
| `--out F` / `--force` | the export file / overwriting | `export` | §14.8.2 |
| `--pg-instance NAME` | the multi-instance PG flavor: `create` pins the placement instance; `move` names the target instance | `create`, `move` | [§24.4](#244-multi-instance-the-instance-registry--view-placement) / [§24.5](#245-the-switch-mechanism-moving-an-existing-view-to-another-instance--·-view-move-·-) |
| `--keep-source` | after a move switch, keep the source schema as a rollback point (the reverse move idempotently reuses the copy) | `move` | [§24.5](#245-the-switch-mechanism-moving-an-existing-view-to-another-instance--·-view-move-·-) |
| `--in F` / `--replace` / `--as-fork B` | the import file / replacing the old tree / recording it as a fork | `import` | §14.8.2 |
| `--base` (rm) / `--data-dir R` | deleting a whole base tree + reclaiming the bytes nobody holds | `rm` | §14.8.3 |

### Grouped by function · the learning / practice list

Above is the full-parameter quick-reference; this one is reorganised by "functional role" so you can practise from zero. Every item runs directly in [§2](#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner) (5 minutes on this machine) or [§5](#5-·-hands-on-deployment-production-from-zero-to-acceptance-·-beginner) (three machines under systemd); once the environment variables / configuration file of [§9](#9-·-slim-commands--configuration-·-readable-from-zero) are set up, a long command shrinks to one line (e.g. `grovefs du --view alice`).

| Function | Command | What it does in one sentence |
| --- | --- | --- |
| **① The two daemons — the data plane / the metadata plane** |  |  |
| Start the data service | `grovefs data-server --data-dir DIR[,DIR] --listen IP:PORT [--token T]` | serves local disks as object storage to the outside; a comma list = multi-disk striping |
| Start the metadata service | `grovefs meta-server --meta-dir D --listen IP:PORT [--token T] [--role primary\|standby --peer ADDR [--sync-repl] [--witness ADDR]]` | the central metadata shared by several clients that resolve their coordinates through `--manager` and mount; native primary/standby HA is SQLite only — `--role/--peer/--witness` are mutually exclusive with `--meta-store` (PG), and those flavors leave availability to their own system (§5.8/§5.9) |
| **② Getting running — build a view → mount → unmount** |  |  |
| Mount | `grovefs mount --view V -m MP --manager H:PORT --roster-key-file F [--deployment N] [--ro] [--no-cache] [--cache-ttl S] [--run-as-uid N] [--threads N] [--layout F] [--stats] [--foreground]` | mounts a view on a local directory; the two coordinates are resolved only from the manager's signed roster, and a missing `--manager`/`--roster-key-file` fails closed and refuses to mount (the hand-typed `--meta-server`/`--data-servers` have been removed from `mount`, §4.2) |
| Unmount | `grovefs umount -m MP` | unmounts one mount point |
| **③ View governance — the canonical copy / the filter / the door plate / the copy ledger (all through `view`, and `--meta-dir` must come **before** the subcommand; on PG swap `--meta-dir D` for `--meta-store <URI>`, the command literals being identical across flavors, §22.1)** |  |  |
| Create a base view (the canonical copy) | `grovefs view --meta-dir D create --view V [--manifest F]` | sets up a real storage tree; **only deleting a base view actually reclaims bytes** |
| List views | `grovefs view --meta-dir D list` | lists the base / lens / fork / alias shapes and their read-write behaviour |
| fork (the copy ledger) | `grovefs view --meta-dir D fork --base B --name N` | an independent metadata tree + shared content bytes: structure writable, content read-only (EROFS) |
| define (the lens filter) | `grovefs view --meta-dir D define --base B --name lens_N --rules F` | a read-only shape defined server-side (`hide/only/map/link`), mounting gives you that shape |
| alias (the door plate) | `grovefs view --meta-dir D alias --real R --name bias_A [--retire bias_OLD]` | the public name is writable across the whole tree and the real name cannot be mounted directly; `--retire` rotates with a zero window |
| graft | `grovefs view --meta-dir D graft --name N --src S [--dest DIR] --map PLAN\|-` | installs entries into a fork with a rename / a directory change, one transaction as long as one fits (over budget it batches), zero byte copying |
| Export / import (migration) | `view --meta-dir D export --view V --out F` / `import --view V --in F [--as-fork B]` | single-view metadata JSONL (host-independent, no bytes; the bytes are copied separately out of `blocks/`) |
| Delete a view | `grovefs view --meta-dir D rm --name N [--base] [--data-dir R]` | deletes the definition; `--base` takes the whole base tree with it and reclaims the bytes nobody holds |
| **④ Usage and operations (no FUSE, connecting to the backend directly)** |  |  |
| Usage | `grovefs du --view V [--total]` | a subtree byte rollup with `du`-compatible output; accurate even under cross-node striping; two direct-connection shapes: PG uses `--meta-store <URI>` + `--data-servers`, or everything goes through `--meta-server` (§13.5) |
| Offline GC | `grovefs gc --meta-dir D [--data-dir R] [--apply] [--older-than 24h]` | audits / reclaims orphan objects (scan only by default, never deleting a key the ledger still holds); the in-place form is SQLite-only, the remote form works on both flavors (§16.8) |
| Ledger rebuild | `grovefs refs --meta-dir D rebuild` | recomputes the cross-view reference counts after a view database was `rm`'d externally; on PG `refs --meta-store <URI> rebuild` (§13.3) |
| Bringing an existing directory under management | `grovefs import --view V --source DIR [--data-dir R] [--dry-run]` | takes a directory already on disk into a view with zero copying (hardlinks on the same disk); all three flavors accept it, but the bytes land in this machine's `--data-dir/blocks/`, so it runs on the machine holding the data root (§14.7) |
| **⑤ Permissions and the agent interface** |  |  |
| API key | `grovefs apikey --meta-dir D create --label L [--for any\|mcp\|mount\|admin] [--owner ACCT] [--view V] [--ro]` / `list [--view V] [--label S] [--owner S] [--scope S]` / `revoke --id ID` / `rotate --id ID` / `set-ro --id ID` / `calls --limit N` | mints / lists (filterable) / revokes / rotates the secret (keeping the id and its bindings) / flips to read-only / audits; `--view` binds a single view and `--ro` enforces read-only server-side; the addressing knob follows the backend (`--meta-dir` ↔ `--meta-store <URI>`, §14.9.1) |
| MCP (for agents) | `grovefs mcp --meta-dir D [--require-api-key]` | exposes view governance over stdio JSON-RPC, with the same validation and the same wording as `grovefs view`; on PG swap in `--meta-store <URI>` (§14.9), and the treedb flavor, built with `--features treedb`, takes `treedb://` directly (`docs/mcp_treedb.md`) |
| **⑥ Environment variables / configuration file (filling defaults, never overriding an explicit flag, see [§9](#9-·-slim-commands--configuration-·-readable-from-zero))** |  |  |
| Client defaults | `GROVEFS_META_SERVER` · `GROVEFS_DATA_SERVERS` · `GROVEFS_META_DIR` · `GROVEFS_META_STORE` · `GROVEFS_TOKEN` | in `~/.config/grovefs/grovefs.conf` (0600) or the environment; the `mount`/`du` addresses fall back to them |
| With no env fallback | `grovefs view` · `grovefs apikey` | the control plane must be given `--meta-dir` (or `--home`) explicitly; interactively a shell helper may inject it |

> **Suggested practice order**: ① a minimal local cluster `view create` → start the two services → `mount` → `du` → `umount` to build the feel → ② get a feel for caching and consistency through `mount --ro/--no-cache/--cache-ttl` → ③ the difference between the three governance moves `view fork / define / alias` (structure writable / a read-only shape / a writable whole tree under a renamed public name) → ④ operations `du / gc / refs rebuild` → ⑤ permissions and agent access `apikey / mcp`.

[← previous**§21 The tuning methodology**](#21-·-performance-tuning-methodology-·-expert) · [next chapter →**§23 Honest boundaries**](#23-·-honestly-labelled-boundaries-·-mandatory-reading-for-everyone)

## 23 · Honestly labelled boundaries · mandatory reading for everyone

The following are limitations this project calls out explicitly under the "engineering integrity" principle, not hidden assumptions. Each one corresponds to something in the code, either implemented or deliberately not implemented.

#### Transport, HA and verification

- **Transport protocol**: currently custom TCP frames, not gRPC. gRPC (tonic/prost) passed the go/no-go gate assessment (GO, tonic 0.14 needs no protoc), but the full integration is **deliberately deferred** — an independently discardable last item, and the current protocol is already correct and tested.
- **HA**: RPO ≈ 500ms (async; `--sync-repl` can bring it to 0). Real fencing depends on a third-party witness: `--witness` quorum arbitration and **fail-safe** — when the arbitration quorum is unreachable, writes are frozen rather than blindly promoting, the primary holds a bounded lease, and the double-write window converges inside the lease safety margin; only a strict two-node setup **without a witness** still cannot prevent split-brain and the window is unbounded (a hard CAP boundary, measured in the black-hole socket segment 13(b)); **partition ≠ crash**: both the write path and the promotion have a read-timeout backstop (measured 4.11s / 2.80s), and an async tick failure is no longer silent (`ha peer heartbeat failures` + an alarm on the first tick + 20s throttling). Details in §18.
- **Striping**: a single saturated link gains no throughput, the value is aggregate capacity across nodes; a real multi-machine link must be re-measured before any benefit may be claimed.
- **Verification environment**: everything was verified over 127.0.0.1 loopback (a simulated LAN); real multi-machine and fio-grade benchmarks have not been run.

#### Permissions and identity

- **uid attribution**: the client-reported uid is **advisory** (spoofable, or overridden with `--run-as-uid`), recorded only into lock arbitration and auditing, and **never used as an access-control gate**; cluster admission is guarded by `--token`/`--require-api-key`, and tree selection plus read/write is enforced per op server-side by the key's `--view`/`--ro` (a read-only key even rejects `flock` — lock ops count as write intent).

#### Display and view governance

- **The display lens `--layout`**: a **display-layer customisation rather than a security boundary** — mounting the same view directly still shows the whole tree, and hard isolation means a separate view + token / a view-bound key; creating/renaming into a purely synthetic directory returns `EPERM`, colliding with a name the lens already displays returns `EEXIST`, and nothing outside the `only` whitelist is writable; symlink target text is not rewritten; under a shared meta-server the invalidation push for a synthetic directory entry may miss the lens coordinate (`--no-cache` advised); the rules cover rearranging inside one view only and do not support cross-view references.
- **Server-side derived views `grovefs view`**: **always mounted read-only (a hard contract)** — the shape is governed centrally, distributed but never modified, and writes belong only to the base-name view. Three layers of enforcement: `M_OPEN` negotiates a kernel RO → the client returns `EROFS`; the server gates op by op and answers `E_NOTPERM`; a local `--home` mount is judged the same. For a **writable** custom shape, use a client-supplied `mount --layout` lens (§14.5, writing straight through to the real entries). **Not a security boundary**: mounting the base name directly still shows the whole tree. The rest: replacing a `define` **takes effect hot** (≤2s, no remount); `view rm` is not hot (anything already mounted keeps the old shape until it remounts); during a shape change, synthetic paths/fds of old virtual inodes may fall back to `ENOENT`, while real entry inodes stay stable; no nesting, may not take the base's name, may not shadow the physical db. Control plane: on SQLite it lands in `<name>.layout` (nested embedded in the base directory, flat under `meta/views/`), on PG it replicates with `grovefs_control.view_defs` (no local file). Details in §14.6.
- **Server-side pure aliases `grovefs view alias`**: the mirror image of a derived view — an alias mount is **writable** across the whole tree, and the real name, once governed, **cannot be mounted directly** (refused both locally and server-side). Single-hop resolution, re-scanning all of `meta/` on every `M_OPEN` (nested definitions are embedded in the real view's directory, flat under `views/`); alias chains/derivation targets/one real name behind several aliases are all refused; `import` refuses an alias target; deleting an alias only affects **new** mounts. Renaming is not a security mechanism, the hard boundary remains the token + a revocable api-key. Details in §14.8.
- **fork views `grovefs view fork`**: **copies the directory entries** (preserving ino/hardlinks) into an independent metadata tree, with the bytes shared through the cross-view ledger; **structural writes are allowed, content writes give `EROFS`** — but this is a **client-side gate** (bypassing FUSE and talking the raw protocol straight to the data-server can still write bytes, the hard boundary remaining token + API key). The base must be **a physical view in the same store** (SQLite: a local `meta/<base>/<base>.db`; PG: one `grovefs_v_<hex>` schema — `fork`/`graft` honour the same contract on both flavors, copying the whole tree inside their own store; the treedb flavor plants the fork's tree in the engine, and `M_OPEN` also asks each engine for the name (`find_tree_home`), so a fork on that flavor mounts just the same with the same semantics as the other two; only `graft` is refused there); `alias` refuses to point at a fork; `import` refuses a fork target; `view rm` deletes the fork's tree and runs `refs rebuild`, and an already mounted fork keeps its resolved name until it remounts. Proven by the `fork` suite's 76 assertions (including `--empty` and `view graft`). Details in §14.8.1.
- **Metadata export/import `grovefs view export / import`**: moves only the **metadata tree**, the content bytes must be copied separately out of `blocks/`; the export is host-agnostic JSONL (no absolute paths/device numbers/hostnames/host inodes), migratable across machines and across backends (a SQLite file tree ⇄ a PG schema). An import first builds a temporary tree then `rename`s it atomically (the SQLite flavor); on PG the whole thing is written inside one transaction and a refused dump leaves no half-product; when done it updates the cross-view byte ledger, keeps id/inode (hardlinks)/mode/uid/gid/times/symlink text, and lifts the allocator watermark to the exported maximum. **Boundaries**: a virtual name (alias/derivation) has no tree of its own and refuses to export (export its physical base instead); **the treedb flavor refuses both outright** — the engine's own `treedb snapshot` is the persistent dump of those trees ([§14.9.2](#1492-governing-the-same-metadata-from-any-machine-the-remote-governance-plane--·---control-listen-·--·---control-server-·-)); `--as-fork` has the server record a `fork <base>` definition on both flavors (demonstrated on both by the `xfer` suite); a dump of a cross-database fork carries only the tree's name space: replaying it on the target store with `import --as-fork B` yields a same-database fork (the ledger home being the importing instance), `ledger_instance` is not replayed; whole-database backups go through `pg_dump`/logical replication instead (PG); multi-disk `--data-dir` and stripe `s<N>:` belong to **data distribution** — the target machine must keep the same number/order of roots, or the same number/order of data-servers, otherwise things map wrongly or are explicitly refused; a cold copy of a whole directory carries the HA `epoch` along, and the old primary must be stopped first. Proven by the `migrate` suite's 74 assertions and the `xfer` suite's 96 assertions (including a two-way `diff` criterion).

#### The agent interface and credentials

- **The agent interface `grovefs mcp`**: exposes view governance as MCP tools, sharing the same library functions with `grovefs view` (**one contract, two entry points**, with byte-identical validation, refusal wording and on-disk actions), so an agent can do nothing the CLI cannot and bypass no guard. **Control plane only**: it does not mount, and neither reads nor writes data; by default it trusts whoever could start this process, and cross-network admission remains the job of the token / API key (`--require-api-key` sets that gate). It covers the common method surface of the 2025-06-18 protocol (hand-written JSON-RPC, no framework crate); client notifications are silently ignored; the read surface reuses the same renderers and is byte-identical to the tools. **Not done**: resource subscriptions and `listChanged` pushes on the surfaces (both declared `false`). Details in §14.9.
- **Revocable credentials `grovefs apikey` + `--require-api-key`**: it is an **entry gate**, not an isolation wall — it authenticates "which caller opened which door" (scopes separating `mcp`/`mount`, attributing every connection/call to a concrete key) but does not change the governance semantics themselves; "who may touch which tree, read-write or read-only" is enforced per op server-side by `--view`/`--ro`. Re-verification is **op-driven**, and the revocation cutoff boundary is "the first server round trip". Both door gates are **opt-in**; `--token` stacks with it (both must be passed); `data-server --meta-dir` defaults to the first `--data-dir`, so a sharded deployment must point it correctly (pointing at nothing fails closed). Authentication only trusts `secret_hash` (SHA-256); the store additionally keeps a reversible copy that only opens with a store key, read back with `apikey secret --id ID`; rows whose copy cannot be opened are recast with `apikey rotate` (same id, bindings unchanged), and to kill access immediately use `revoke`. Details in §14.9.1 and the [§6.8 revocation drill](#6-·-six-scenarios-copy-them-verbatim-·-beginner).

#### Data ingestion and backends

- **Zero-copy import `grovefs import`**: hardlinks require the source and `blocks/` to be on the same filesystem (across disks it automatically degrades to an independent copy and counts it honestly); when an external tool updates a source file by **rename/replace-write** (vim's default behaviour), the view side keeps the last content of the old inode and the import must be rerun for the new content (existing names are skipped, and a different `--prefix` forces re-registration); symlinks/special files are deliberately skipped; a single file does not take ≥16MiB cross-server striping; under a meta-server deployment it writes the authoritative db file directly, so it must run on the storage machine, and anything already mounted converges via the TTL (≤2s); **not supported on the PG backend** (pour the data in through the mount point with rsync instead). Details in §14.7.
- **The PostgreSQL backend is mutually exclusive with HA**: under `--meta-store postgres://…` the in-house HA (`--role standby / --peer / --witness`) fails fast at startup and `backup_to_bytes` errors — hand high availability to PG's own **streaming replication / logical replication / PITR**. Credentials and control-plane state (keys/audit/view definitions) follow `--meta-store` entirely into the `grovefs_control` schema, so one `pg_dump` covers them and no separate cold backup is needed.
- **The scope of metadata read parallelism / directory paging**: the read-only connection pool and SQL paging live in **the two storage engines** (SQLite `MetaEngine` / PG `PgEngine`); the former's width follows the mount dispatch (local `--threads`, 1 for the embedded default), the latter has 4 read connections each caching ≤16 prepared statements (both tunable via `GROVEFS_SQLITE_READ_POOL` / `GROVEFS_PG_READ_POOL`). A local `--home` gets the full paging and PLUS; the meta-server's concurrent handlers each take their backend's pool, and the `M_READDIRP` frame pushes paging down to the server. `LayoutMeta` derivations/lenses override `readdir_page` too (one materialised shape per parent directory, 4 directories / 400k rows / TTL 2s), and the only thing still on the trait's default implementation is mounts against an **older `meta-server`**. Metadata **write** parallelism is covered on PG (a SERIALIZABLE write pool, §11.2); **cross-node multi-authority** is not done; **multi-PG-instance placement** under a single authority (an instance registry + a placement table + the `view move` switch) is a formal surface ([§24](#24-postgresql-in-focus-connection-economics-·-storage-layout-·-multi-instance-placement-·-the-switch-mechanism-·-advanced)), but a view's tree still lands on exactly one instance — no view-level replication or active-active.

> Wherever a number was not measured, the documentation makes no benefit claim; wherever there is a limitation, it is stated in the code comments and in this section.

> **Documentation policy: only the behaviour of the current version is stated.** Removed parameters/environment variables/switches are not recorded (naming them would be conjuring the old behaviour back to life); no before/after version comparisons, no historical baseline numbers, no change narration of the sort "added / now supports / same as the old version / reverted to the old behaviour" — the evolution history belongs to the git log and a manual only covers how things are used now. Two kinds of content are exempt and stay as normal: ① genuine fallback semantics inside the current version (a cross-device import degrading to an independent copy, falling back to a full listing against a server without some capability bit); ② this section's "not implemented (honestly labelled)" negative-space list.

[← previous**§22 Command quick-reference**](#22-·-command-quick-reference-·-everyones-cheat-sheet) · [back to →**Feature map**](#feature-map-·-full-feature-index-·-for-lookup)

## 24 PostgreSQL in focus: connection economics · storage layout · multi-instance placement · the switch mechanism · advanced

> **Chapter goal** explaining the four things unique to the PG flavor all at once: where connections come from, where bytes are kept (including the shape of one tree inside the database), how several instances are placed, and how an existing view is moved. **Prerequisite** §5.9 has been switched over, or you are about to. **Skippable** the SQLite flavor has neither connection economics nor an instance concept, so the whole chapter may be skipped; the switch procedure itself is in §5.9/§6.4.

PG material is spread across the chapters (§4.1 selection, §5.9 the swap-over comparison, §6.4/§6.9.2 hands-on, §11.2 semantics, §13.3 the ledger, §16.2–§16.3 backups); this chapter gathers it into one PG main line and spells out the three big matters unique to this flavor — **the storage layout and the view schema structure** (who stores what and where), **multi-instance placement** (solving the connection ceiling) and **the switch mechanism** (moving an existing view to another instance). The client never notices anything: the mount command stays byte-identical, and the instance topology is a private affair behind the meta-server.

### 24.1 Connection economics: the warm floor and the retain ceiling, and the three solutions

On the PG backend every **active** view keeps a resident engine pool inside the meta-server: **8 SERIALIZABLE write connections** (transparent SSI retry, §11.2) + **4 read connections** (each caching ≤16 prepared statements). The write path caches symmetrically at ≤32 (`WRITE_STMT_CACHE_CAP`, built in with no knob) — `tokio-postgres` has no `prepare_cached`, so the cache is hand-built on `WriteConn`/`WriteTx`, and SQL inside a transaction body hits it without a single character being changed. Measured (`bench_pg_conc.sh`, default `sync_commit=on`): the FUSE bench write throughput at N=1/4/8 is **3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s**, against a build without the cache at 2,556–2,577 / 4,131–4,200 / 3,350–3,497, i.e. **+18–21% / +15–24% / +30–36%**; adding `GROVEFS_PG_SYNC_COMMIT=off` steadily reaches 6,142 at N=4 (+18%). The pool widths are tuned with `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_READ_POOL` — those two are the **warm floor** below, not the pool ceiling.

**These 8 + 4 are a "warm floor", not a "pool ceiling"**: the floor is the connections prefilled when the engine opens and **never reclaimed** — reclaiming them means throwing away the same session's prepared statements and paying connect + the `SERIALIZABLE` pragma + re-parsing again next time (the 577µs → 316µs gap above is exactly that cost). Above the floor sits a separate **retain ceiling**: during a burst an empty pool builds connections on demand, and on return it keeps at most up to the ceiling and closes anything above it; after going quiet past `--pg-pool-idle-secs` (default 60, `0` disables), the reclamation thread detaches the connections above the floor one by one **from the least recently used end**, stopping as soon as it meets a connection inside the window (hysteresis, so a just-used connection is never detached). Four knobs `--pg-write-pool`/`--pg-write-pool-max`/`--pg-read-pool`/`--pg-read-pool-max` plus the window `--pg-pool-idle-secs` (same-named envs `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_WRITE_POOL_MAX`/`GROVEFS_PG_READ_POOL`/`GROVEFS_PG_READ_POOL_MAX`/`GROVEFS_PG_POOL_IDLE_SECS`), and **the ceiling defaults to the floor**: set nothing and one active view holds a constant `PG_WARM_PER_VIEW = 12` connections (`PG_WRITE_POOL_SIZE = 8` + `PG_READ_POOL_SIZE = 4`, both figures and this total being reconciled between `pg_store::pool_tests` and the documentation), and section 9 of `test_pg.sh` pins that sentence as an assertion. A single view may override it with `grovefs view pool --view V --write 1:4 --read 1:2 --idle-secs 5`, the declaration being written into the `ctrl` table of that view's own schema (migrating with `view move`, no credentials entering the store) and taking effect at the view's next engine open (a mount session pins the engine, so no connection is snatched from under a live mount).

**Measured: dropping the floor to 3 does not trade throughput away** (`.build-bin/probe_pool_floor.sh`, this machine, the same PG, 2–3 rounds per configuration; the connection count comes from `pg_stat_activity` counting only the probe's own freshly created database minus the baseline):

| Configuration (write floor:ceiling / read floor:ceiling) | create-heavy (4 mounts × 8 threads, 8s) | peak connections in the burst | retained after the burst | after the window passes |
| --- | --- | --- | --- | --- |
| `default` 8:8 / 4:4 | 3,842–4,000 ops/s | 30–31 | 12 | 12 |
| `elastic` 2:8 / 1:4 | 3,827–3,991 ops/s | 31–33 | 12 | **3** |
| `tight` 2:2 / 1:1 (shrinking the pools directly) | 2,056–2,064 ops/s (**−47%**) | 13 | 3 | 3 |

The gap between `elastic` and `default` sits inside the round-to-round jitter (each coming out ahead in one of the two rounds), which is to say that taking an idle view from 12 connections down to 3 carries no measurable throughput cost; `tight` uses the same 3-connection floor yet loses nearly half, because inside a burst every excess has to repay connection setup and re-parsing — that is exactly the net gain of "separating floor/ceiling" over "shrinking the pool". Under steady load (1 mount × 2 threads, three rounds, including a control that only tops the read floor back up to 4), the client `remeta.rpc` percentiles are within each other's noise: p50 273–324µs, p99 1,318–1,580µs.

**Idle eviction turns "total views × 12" into "recently active × the floor"**: `meta-server --engine-idle-secs N` (default 300, `0` disables) reclaims an entire engine once the view's last mount session has ended and it has been quiet for N seconds, the connections closing with it, and the next access transparently reopening it without the client noticing; a mounted view is never evicted (the session count pins the engine). Measured (the `evict` suite): 6 views 76 connections → falling back to 4 after unmounting and going quiet. The two layers each close a different gap: eviction cannot reach views that are "mounted but nobody reads or writes", the floor/ceiling separation can.

#### Solution 1: idle eviction (already on by default)

Resident connections stay proportional only to "the number of views active in the last N minutes". Suits deployments whose active set remains between single digits and a few dozen.

#### Solution 2: separating the floor from the ceiling ( · --pg-*-pool[-max] · )

A large active set with low concurrency (typically a fleet with many forks, where content writes are blocked by `EROFS`) — bring the floor down to the real concurrency level, a burst still climbs back up to the ceiling, and measured it costs no throughput. A single view may be named individually with `grovefs view pool`.

#### Solution 3: multi-instance placement (§24.4)

When there really are many active views and a single PG cluster's `max_connections` still caps you, put different views on different **independent PG processes/hosts**, and capacity grows linearly with the instance count.

> **The capacity formula and two common misjudgements**: single-instance capacity ≈ `(max_connections − the operations margin) / (write floor + read floor)` concurrently live views (on the default settings, `/ 12`), and multi-instance = a per-instance sum. Two misjudgements: ① **creating a second database inside the same PG cluster does not raise capacity** — `max_connections` is per cluster process; real expansion means an independent PG process / an independent host. ② **the ceiling is not a concurrency gate**: the measured burst peak of 31–33 connections far exceeds the ceiling of 12, because 32 in-flight write threads each build a temporary connection while the pool is empty — capacity must be computed from "floor + burst concurrency", not from the ceiling.

### 24.2 The whole storage layout: which instance stores what and where

Before discussing routing and moving, first nail down "where the records actually are". The PG flavor **puts only metadata in the database**: content bytes always lie in the `blocks/` directories of the various `data-server`s (§13) — which instance a view is placed on does not decide where its bytes are, that being a separate axis on the data plane. One `--meta-store` spec is parsed by `expand_store_spec` into an ordered instance list, `PgBook` (`src/pg_store.rs`), and the **first entry of the registry is the control plane** (`PgBook::control()`). Four kinds of destination:

| Destination | schema / table | what it stores | who reads and writes it |
| --- | --- | --- | --- |
| **The control-plane instance**  (the first registry entry) | `grovefs_control.view_defs` | the derived view / alias / fork definitions (the equivalent of the SQLite flavor's `<name>.layout` — nested embedded in the base directory, flat under `meta/views/`) | written by `view define/alias/rm --name`; read by the meta-server on every `M_OPEN` |
| `grovefs_control.api_keys` | the per-caller revocable credentials (scope, TTL, revocation, minter, note and key fingerprint) | minted by the `apikey` commands; the meta- and data-server gates both consult this same book |  |
| `grovefs_control.mcp_calls` | the governance-plane audit stream | one row per governance op; read by `apikey calls` / the web ledger |  |
| `grovefs_control.view_placement` | the placement table: view name → instance **name**, plus the nullable column `ledger_instance` (the ledger home of a cross-instance fork = the instance holding the base view; NULL = the ledger and the tree live together in one instance) (URIs and credentials are never stored in it) | written by `view create` / `--pg-instance` / `view fork --pg-instance` / `view move` / `rm`, read at engine open (§24.4) |  |
| `grovefs_control.web_accounts` / `web_grants` | the web console accounts and their base-view grants | the `grovefs web` gateway ([§14.9.3](#1493-managing-views-and-keys-in-the-browser-and-parceling-base-views-out-to-accounts-the-web-console--·-grovefs-web-·-)) |  |
| **Every PG instance** (the control plane included) | `grovefs_refs.holders` | the cross-view shared-byte ledger (`data_ref → holders` counts, mirroring SQLite's `<meta>/refs.db`) — **one book per instance**: an SQL transaction cannot cross databases, but every share has exactly one accounting home — a same-database fork is booked in its own database, and the holding of a cross-database fork is booked back on the instance where the base view lives (the placement row's `ledger_instance` points the way, `graft` refuses cross-instance pairs), so each book is complete for every share it can see, and in the same transaction as the tree write | `refs rebuild` recomputes per instance and sums (a cross-database fork counting only in its ledger's instance); `gc` judges an orphan only after a cross-instance union scan |
| **The instance holding the view** | the `grovefs_v_<hex>` schema (internal structure in §24.3) | that view's one tree: nodes / ctrl / POSIX locks; a tree lands on exactly one instance | the engine pool the meta-server opens for that view (§24.1) |
| **data-server (not in PG)** | `<data-dir>/blocks/` | the content bytes (the data-plane authority), stored separately per data-server | direct IO by the data-server; backups go over `rsync`, not `pg_dump` |

```text
# 一张图（三实例注册表，main 为首 = 控制面）
meta-server --meta-store file:/etc/grovefs/instances.conf
 ├─ main   grovefs_control.*（定义/凭据/审计/放置/网页账号）+ grovefs_refs.holders + grovefs_v_*（落在 main 的树）
 ├─ team1  grovefs_refs.holders + grovefs_v_*（落在 team1 的树）
 └─ team2  grovefs_refs.holders + grovefs_v_*（落在 team2 的树）
data-server×N  blocks/ 内容字节——从不进 PG
客户端          只见 meta-server 一个地址（实例拓扑是服务端私事）
```

Three corollaries: **① backups split by destination** — one `pg_dump` per instance, and the control-plane instance's copy covering all control tables plus the trees it carries (§24.6); **② the control plane has exactly one authoritative record** — however many instances beyond the first you install, `view_placement`/`api_keys` exist only in that one book, there is no cross-instance negotiation, and relocating the control plane has no automated tool (§24.7); **③ every instance must have its own data-server** — the ledger and the bytes sit in two processes, each share is booked on only one instance (a cross-database fork booking back on the base view's instance) and `graft` refuses cross-instance pairs, precisely so that every book is complete and independently reclaimable.

### 24.3 The storage structure of a view in PG: one physical tree, one schema

The PG flavor's mapping copies SQLite's file layout verbatim (the `pg_store.rs` module-header comment): one `<home>/meta/<view>/<view>.db` file ⇄ one `grovefs_v_<hex(view)>` schema; `INTEGER PRIMARY KEY` (rowid) ⇄ `BIGSERIAL PRIMARY KEY`, with per-view sequences keeping `id`/`ino` as small as in the "one view, one file" model. The DDL is established idempotently by `ensure_schema` at engine open, and one schema contains just three tables:

| Table | Shape | Role and indexes |
| --- | --- | --- |
| `node` | `id` (BIGSERIAL PK), `parent_id`, `name`, `is_dir`, `data_ref`, `link_target`, `mode`, `uid`/`gid`, `mtime`/`atime`/`ctime`, `ino`; `UNIQUE(parent_id, name)` | the filesystem node metadata. Four indexes: `node_parent(parent_id)`, `node_parent_kind(parent_id, is_dir)` (the directory nlink `COUNT` staying inside the index without a heap fetch), `node_dataref(data_ref)` (finding rows by key on unlink-unbooking/graft), `node_ino(ino)` (the getattr main path). The root row is pinned at `id=1` (`crate::meta::ROOT_INO` always true); after an explicit id insert the BIGSERIAL sequence is realigned so the next default id starts at `max(id)+1` |
| `ctrl` | `(k TEXT PK, v BIGINT)` | view-level key/value: one is `epoch` (the API-compatibility slot for HA — the PG flavor refuses the in-house HA at startup, so this is a dead path here), and five pool declarations `POOL_CTRL_KEYS`: `pg_write_warm`/`pg_write_max`/`pg_read_warm`/`pg_read_max`/`pg_pool_idle_secs` (written by `grovefs view pool`, read at the next engine open, §24.1). The key/value lives in the tree's own schema, so the `view move` snapshot carries it along, with zero extra tables and without touching the control plane |
| `locks` | `id`, `ino`, `owner`, `sid`, `l_start`/`l_end`, `pid`, `ltype`, `expires_at` | POSIX record locks (including the session `sid` and the expiry time). Indexes `locks_ino(ino,l_start,l_end)` (conflict probing), `locks_owner`/`locks_sid` (bulk release by holder/session), `locks_expire` (expiry reclamation) |

#### Where the schema name comes from, and injection safety

- `schema_for(view)` = `grovefs_v_` + the **lowercase hex of the view name's raw bytes**. Hex collapses the character set to `[0-9a-f]`: an identifier never needs quoting and no schema name can be forged with quotes, dots or spaces — a view name is never spliced into SQL directly, the injection surface being cut off at the encoding step;
- PG identifiers cap at 63 bytes: `grovefs_v_` takes 10 and hex costs 2 bytes each, so a view name is **≤ 25 bytes**; an over-long name is named and refused at open rather than silently truncated (truncation would let two names into the same tree);
- the few operator-facing queries (reading and writing the `ctrl` keys) all go through `quoted_schema()` to double-quote them — not required today (a hex name is provably quote-free), it pins the quoting rule, guarded by the unit test `quoted_schema_wraps_for_the_sql_interpolation`;
- the schema name is irreversible hex, and the original view name exists only in the placement table `view_placement.view` (the TEXT primary key) and in the control plane — to find a database by name during an inspection, go through the same resolution order in reverse (§24.4), or count trees by hex prefix with `\dn grovefs_v_*` (§24.6).

**Only a physical tree has a schema, and only a physical tree pays a connection cost**: a base view and a fork each hold a tree, each occupy a schema and each pay for a pool set (§24.1's billing basis is "active **physical trees** × the floor", not the number of view names); a derived view's definition is in `grovefs_control.view_defs` and a pure alias resolves to the real name — neither opens an engine, mounting them reuses the base tree's pool at a connection cost of 0.

### 24.4 Multi-instance: the instance registry + view placement

The answer for multiple instances is **putting different views on different instances** (a view's tree always lands on exactly one instance, never replicated). The spec's parsing entry point is `pg_store.rs::expand_store_spec` → `PgBook`; `is_pg_store` recognises the three shapes `postgres://`/`postgresql://`/`file:` uniformly (every per-site `starts_with("postgres://")` test in the old code has been replaced with it). Two ways to write `--meta-store`:

```bash
# 形态 A：内联逗号列表——自动命名 pg1..pgN，名字只在列表顺序不变时稳定，适合不再增长的小集合
$Y meta-server --meta-store 'postgres://…/db1,postgres://…/db2' --listen 0.0.0.0:50110

# 形态 B：file: 实例注册表（推荐）——/etc/grovefs/instances.conf，每行 `名字 = postgres://…` 或字段行 `名字 | 主机[:端口] | 账号 | 口令 | 库名`；# 注释；第一条 = 控制面
# main  = postgres://grove:pw@10.0.0.1:5433/grovefs
# team1 | 10.0.0.2:5433 | grove | pw | grovefs          （省端口即 5432；口令里的 @ : / % 按 RFC3986 转义）
$Y meta-server --meta-store file:/etc/grovefs/instances.conf --listen 0.0.0.0:50110
# 启动横幅：N PG instance(s) [main, team1] — control plane on 'main'  （只有名字，没有 URI）
```

The registry keeps the credentials in the file (not in argv, not in the journal, not in the database — the placement table stores only **names**); field lines and URI lines are equivalent: a bare `host[:port]` (without `postgres://`, a bare IPv6 in `[]`), omitting the port means 5432, the password percent-encoded, and any bad line errors with its **line number** and refuses to start; an unreadable registry = a fail-fast refusal to start, never a silent degradation.

#### Placement: one tree on one instance, with the placement table deciding where

- **Automatic placement**: `view create` picks the instance with the **fewest placements** (ties going to registry order) — `place_new_view` in the code takes `placement_counts` (a `GROUP BY instance` over the placement table) and picks the minimum, greedily spreading new views across the whole instance set.
- **Explicit pinning**: `view create --pg-instance team1` — an instance named by the operator beats any stale placement row (`write_placement` writing over it); `view move` is the other entry point that rewrites placement rows, see §24.5.
- **A fork follows its base by default** (`place_with_home`: the home is decided by the base tree being copied, and `DO NOTHING` keeps the existing row — rebuilding the same name elsewhere would leave a schema nobody references); **`view fork --pg-instance S`** pins the tree to shard S — `fork_tree_off_instance` snapshots the source database → builds the tree in one transaction on the target → books the holdings back on the instance where the base view lives → writes the placement row `(S, ledger_instance=the base view's instance)`, and on failure `DROP`s the newly created schema with the placement row untouched; `view import` places automatically and `view rm --base` forgets the placement row (schema and placement row cleared together; `forget_view_placement` is best-effort — the tree is already deleted, so a temporarily unreachable control plane only skews later balancing and is not an error).
- The placement table `grovefs_control.view_placement` (`view TEXT PK / instance TEXT / updated_at TEXT / ledger_instance TEXT NULL`) lives on the control-plane instance, and its writes/deletes are serialised with the control-plane DDL under the same advisory lock; only instance names are stored, credentials never enter the database; `ledger_instance` is non-null only for a cross-instance fork, its value = the name of the instance holding the base view, and the engine's unlink/rename/link book the holdings back to that ledger accordingly (`ledger_home`). Every meta-server and CLI inside a deployment must use the same build and know the `ledger_instance` column — a member that does not know it will book that fork's holdings into the shard's own ledger, and the deletion path judges freed from that; before shrinking or rolling back, delete the cross-database forks first and then run `refs rebuild`. The placement row stores only instance names: settle what references a name before renaming an entry in the registry (`ledger_home` errors hard when a name cannot be found, never degrading silently). The ledger accounting of a cross-database fork uses connections pooled per view (at most 4 idle, appearing as `application_name='grovefs-ledger'` in `pg_stat_activity`): per-blob accounting reuses the same session, an idle session the server dropped is replaced with a fresh one next time, and a release is not retried — with a lost reply it is better to leave a holding in place (`refs rebuild` can clear it) than to free bytes still referenced.

#### How a mount finds the right database: the client always connects only to the meta-server

The client is unaware of instances — the meta-server resolves the view to an instance at `M_OPEN`, and the **server** fans its PG connections out to the instances ("everything through one service's load" refers only to metadata RPC, which is a lightweight path to begin with; PG connections are not relayed through it, it picks the route on your behalf). The resolution entry point is `resolve_view_home` (the engine open reaching it via `resolve_view_uri`), a four-layer order:

1. **Single-instance passthrough**: one URI forwarded as-is with zero extra queries — a single-instance deployment pays exactly 0 in runtime cost for this mechanism.
2. **The placement row**: `view_placement` decides (`lookup_placement`); a row naming an instance the registry never defined = an error naming both sides, no guessing.
3. **Self-healing on expansion**: no row but the schema present on the control-plane instance = an old view from before a single instance was promoted into a registry, pinned back to its original database once (writing a placement row along the way) — `lookup_placement` probes `information_schema.schemata` in the same transaction, without an extra round trip.
4. **FNV-1a hash fallback**: compatibility with older hash-sharded deployments (`.build-bin/probe_pg_shard.sh`) — `view_hash` takes the modulus over the **expanded** instance list, producing a mapping consistent with the old `route_store` over the same comma list.

> **When the control plane is unreachable it refuses rather than guesses** — guessing the wrong database plants a schema nobody will find again. Adding a machine to the instance set **does not affect** where already placed views live (the placement row decides), it only affects the balancing of new views. Why placement is layered on top of hashing (the `pg_store.rs` module-header comment): pure hashing is a one-to-one mapping by name and adding an instance would remap every old view — that is data migration, not flipping a switch; with placement rows, expansion affects only new views, and moving an old one must go through the explicit `view move`.

#### Semantic invariants (all of them still holding under multiple instances)

- `view list` **merges across instances**;
- `refs --meta-store … rebuild` **recomputes per instance and sums** (single-instance behaviour unchanged);
- the server-side `gc` (`gc.scan`/`gc.apply`) **scans the union across instances** — every instance's ledgers and trees are counted before anything is judged an orphan;
- `du`, `view export`/`import` connect straight to the database of the instance the name resolved to;
- **a fork may cross instances, a graft may not**: `view fork --pg-instance` goes "snapshot the source database → write row by row into the target", with the holdings booked back on the instance where the base view lives; `graft` only copies names inside one database, and a cross-instance pair (as well as a cross-database fork and its base) is refused with both destinations named, rather than connecting to the wrong server.

#### Boundaries (deliberately so)

- **one instance = one independent "metadata + content" domain**: the `grovefs_refs.holders` ledger exists once per instance (an SQL transaction cannot cross databases), but every share has exactly one accounting home — a same-database fork is booked in its own database, the holdings of a cross-database fork are booked back on the instance where the base view lives (the placement row's `ledger_instance` pointing the way), and `graft` refuses cross-instance pairs — so each book is complete for every share it can see (in the same transaction as the tree write), and each instance therefore **must have its own data-server**;
- derivations/aliases live on the same instance as their base; the holdings of a cross-database fork are booked on the instance where the base view lives, and the base view's deletion together with the holdings reaching zero are still judged in one database and one transaction — the problem "references dangle once the base view deletes the file" does not exist;
- the capacity formula is in §24.1: building a second database in the same cluster does not help, real expansion = an independent process/host.

### 24.5 The switch mechanism: moving an existing view to another instance ( · view move · )

Placement is chosen automatically only at creation; this command is how you adjust afterwards (code: `pg_store.rs::move_view` → `PgMoveReport`; building the tree reuses `import_into` — the same path `view import` takes, which does not touch placement):

```text
$Y view --meta-store file:/etc/grovefs/instances.conf move --view V --pg-instance team1
$Y view --meta-store file:/etc/grovefs/instances.conf move --view V --pg-instance team1 --keep-source   # 源留作回滚点
```

#### The four-step switch: snapshot → build → flip → retire

1. **snapshot**: a `REPEATABLE READ` snapshot export of the source schema (no tearing even while mounts keep writing);
2. **build**: create the copy on the target instance and self-verify against the row count in the dump header — **touching no placement**, so a failure leaves no observable change whatsoever;
3. **flip (the single atomic switch point)**: rewrite the placement row, under the same advisory lock as the control-plane DDL; a failure at this step rolls the freshly built back with `DROP SCHEMA CASCADE`, so retrying is safe;
4. **retire**: retire the source by default (schema + its ledger holdings, in one transaction) — unless `--keep-source`.

The order deliberately **builds the tree before switching the row**: the other way round a failed build would leave a live view resolving to an empty target, whereas building first means any failure leaves the online view untouched. The whole procedure is **metadata only**: content bytes stay put in their own data domain (gc scans the ledgers as a cross-instance union, so bytes in the source domain are never judged orphans); mounted clients are unaffected and route to the new home automatically at their next `M_OPEN`.

#### Rollback: --keep-source + a reverse move (idempotently reusing the copy)

The source schema left behind by `--keep-source` is exactly the rollback point — a **reverse move** of the same view back to the original instance suffices. When a reverse move finds a schema of the same name already on the target **and the row counts match**, it skips the build and switches the row directly (an idempotent reuse), so a rollback copies no data and touches the placement row once. To clear the leftover source once stability is confirmed: run one more move without `--keep-source`, or simply `view rm --base` (no placement row points at the source schema any more, so there is no dual-active state).

#### Guards and boundaries

- refused while the view is mounted (unmount the local mount first; mounts on other machines are yours to silence);
- must run on the storage machine (refused with `--control-server`); refused on the SQLite flavor (each view already has exactly one home);
- aliases/derivations refused (they own no tree);
- **a same-database fork may be moved, but its base does not follow** — after the move the fork and its base sit on two instances, and any later `graft` on that pair will be refused as cross-instance (a corollary of boundary ① in §24.4, think it through before moving);
- **a cross-database fork (built with `--pg-instance`) cannot itself be moved** — its tree and its ledger are on two instances, and `view move` refuses it by name (refused whenever `ledger_home` has a value); to change its destination, `view rm` it and fork again, and its base view is blocked by the very same dependency (`off_instance_forks`).

#### The whole expansion procedure (five steps strung together)

```bash
# ① 新 PG 实例装好库与账号（每实例一条，GRANT 同 §6.4）
sudo -u postgres createdb grovefs && sudo -u postgres psql -c "GRANT CREATE, CONNECT ON DATABASE grovefs TO grove;"
# ② 注册表文件加一行（凭据留文件里，不进 argv）
echo 'team1 = postgres://grove:pw@10.0.0.2:5433/grovefs' >> /etc/grovefs/instances.conf
# ③ 重启 meta-server（横幅报新实例清单）
sudo systemctl restart grove-meta-server
# ④ 新视图自动向新机器均衡；旧视图原地不动（放置行 / 自愈 pin 说了算）
# ⑤ 热点视图减负：view move（§24.5 四步）
```

### 24.6 Multi-instance operations: inspection / backups / reclamation

```bash
# 巡检：每实例各看 schema 数与放置分布（放置表在控制面实例上）
psql "postgres://…@main/grovefs" -c "SELECT instance, count(*) FROM grovefs_control.view_placement GROUP BY instance ORDER BY 2;"
psql "postgres://…@main/grovefs" -c '\dn grovefs_v_*'          # 逐实例跑一遍；目标分布与放置表一致
# 备份：每实例一份 pg_dump（控制面实例那份同时覆盖放置表与控制面）；blocks/ 仍逐 data-server 单独 rsync
pg_dump --format=custom "postgres://…@main/grovefs" > grovefs-main.dump
pg_dump --format=custom "postgres://…@team1/grovefs" > grovefs-team1.dump
# 回收/账本：命令不变，行为已跨实例——refs rebuild 逐实例求和；服务端 gc 跨实例并集扫描
```

Governance commands such as `du`, `view export`/`import` and `apikey` still take `--meta-store <spec>` (a registry string or a file: path) and connect straight to whichever instance the name resolves to; the remote `gc --control-server` form works on both flavors and automatically scans the union under multiple instances.

### 24.7 Honest boundaries and forensics

- **There is no tool for switching the control plane itself**: the first instance in the registry carries it (`grovefs_control.*` + the placement table); to move it to another machine you must migrate the tables by hand with `pg_dump -t 'grovefs_control.*'` and edit the registry's first line. A rare operation is deliberately left unautomated — the risk window is large enough to prefer a human review.
- **PG and the in-house HA are mutually exclusive** (giving `--role/--peer/--witness` together fails fast at startup); availability on the PG flavor is handed to PG's own streaming replication / PITR (§16.3).
- **Building a second database in the same cluster does not raise capacity** (§24.1); **every instance must have its own data-server** (§24.4 boundary ①).
- **The knock-on effects of moving a fork**: a same-database fork may be moved but its base does not follow, after which `graft` on that pair is refused cross-instance — whether you move the fork first or the base first decides whether the pair can ever be grafted again; a cross-database fork built with `--pg-instance` cannot be moved, nor can its base view (to change the destination: delete the fork and rebuild it).
- The compatibility line for old hash-sharded deployments: a deployment with no registry and no placement rows is still readable (the fourth layer of the resolution order falls back to it), but every new deployment is advised onto a file: registry — a hashed destination cannot be changed or moved away, whereas registry + placement is the operable form.

> **Forensics**: the hash-routing mechanism `.build-bin/probe_pg_shard.sh` (two databases, 8 views: the schema exists "in one and only one", one and the same meta-server serving both sides, no ledger crossing shards); the registry and placement plus the switch mechanism in `test_pg.sh` section 8, **55 assertions** (the banner reporting both instances, automatic placement landing on main, `--pg-instance team` landing on the team database, a cross-instance mount reading and writing successfully through **the same** meta-server, schema and placement row cleared together after an rm, an unknown instance name refused; the four move steps measured — a main→team switch with the source schema disappearing, an already-lives refusal naming the state, a successful move back, `--keep-source` leaving 1 residual schema, the rollback reusing the copy and switching only the row, and writes and reads through the mount all passing after the move); 15 unit tests for the pure parsing/placement logic (`shard_tests`); the cross-database fork (two routing columns, the tree only on the shard, the ledger only in the base view's database, `refs rebuild` counting only the ledger side, the graft/move guardrails) separately in `tests/fork_shard.rs`, 7 real-database integration tests (self-skipping when the two real databases cannot be reached).

> **Re-verified on a real four-machine deployment**: the registry/placement/switch/move surface above was additionally run end to end on a real four-machine topology — **gfs1+gfs2** as two data-servers (striping `stripe=16777216`), **gfs-client** as a client with several mounts, **gfs-fdb4** as the metadata end running **3 docker PG instances** (5433/5434/5435, a `--meta-store file:` registry). Green item by item: `view list` merging across instances, `refs rebuild` summing per instance, the server-side `gc` scanning the union across instances, the four move steps (snapshot→build→flip→retire) plus `--keep-source` leaving a rollback point plus an idempotent fallback, `--engine-idle-secs` idle eviction, and `apikey` governance scope/revoke/rotate/update/set-ro/calls (a `--ttl` expiry and a `revoke` cut off a running mount through **the same** re-check path, though each states its own reason — the expired one handing back `apikey update --id … --ttl` directly), as well as cross-mount concurrent reads and writes with invalidation pushes (including the final-close authoritative invalidation from [§12](#12-·-cross-client-consistency-·-advanced), converging stably under a 50 ms tight poll during a large-file write). The mount-semantics suite 23/23 all green. The web console ran two further real-machine assertion sets on the same topology: `.build-bin/fdb4_console_read.sh` with 49 items (login/session/whitelist counts reconciled against the numbers `src/web.rs` computes live, static assets byte-identical to the build output, the eight overview cards and the masked connection strings, the key ledger's fingerprint/note/expiry/minter, the base-view graph, and both audit entry points attributing to a person) and `.build-bin/fdb4_keys.sh` with 34 items (minting a key on the page → editing the ledger → a short TTL being blocked on a real mount and revived with --ttl → a running mount being torn down automatically on expiry with the reason naming the expiry → revoke being terminal). The resident control connections were also evidenced on the same topology: `.build-bin/probe_gov_pool.sh` 12/12 (exactly 1 connection from the gateway to the governance port while idle; during 60 serial ops `api_keys` writes **+1** (against +60 in the comparison build) while `mcp_calls` is exactly **+60**; a revoke mid-session getting the verbatim handshake sentence) and `probe_gov_actor.sh` 14/14 (the same run of 5 requests judged byte-identically under "1 connection carrying 5 requests" and "5 connections carrying 1 request each"; with 3 different accounts on one connection, the audit attribution follows the request line by line). As for "whether the web console takes metadata capacity away", the answer was measured (`probe_mount_contention.sh`, the mount running pure metadata syscalls and the console 16-way concurrent full-speed reads): mount metadata throughput **232 → 160 ops/s (−31%)**, p50 **2.5 → 4.1ms**, p99 essentially unchanged; the cost lands on **meta-server CPU** (+321 → +1174 ticks on top of the same mount load), with PG active connections constant at 25 and not squeezed — the flood intensity was not client-reported but counted from the server-side audit (3707–3759 ops per shot, ≈137 ops/s).

[← previous**§23 Honest boundaries**](#23-·-honestly-labelled-boundaries-·-mandatory-reading-for-everyone) · [back to →**Feature map**](#feature-map-·-full-feature-index-·-for-lookup)

GroveFS · a user-view FUSE filesystem · the zero-to-expert manual | parameters follow

grovefs <sub> --help

the measured output | reading route: §1–§7 quick start → §8–§9 using views and configuration → §10–§14 understanding the principles → §15–§16 operations → §17–§21 the deep end → §22–§23 quick reference and boundaries → §24 PostgreSQL in focus.

A single self-contained Markdown document, readable natively on GitHub or distributed offline.

↑

