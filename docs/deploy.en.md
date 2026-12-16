# GroveFS Deployment and Command Walkthrough

This page is a stand-alone, **hands-on** tutorial: the first part gives the topology and the steps for three deployments (each with its example environment of node and disk counts set up front, the commands copyable as-is once you swap in your own addresses); the second part demonstrates every common command grouped by feature on each deployment — creating base views, granting access, creating and verifying the four view kinds (base / derived / alias / fork), how to write a configuration file, and day-to-day operations.

[中文](deploy.md)

- Local deployment = 1 machine · 3 processes (two services + one mount)
- SQLite distributed = 1 storage host + N client machines
- PG distributed = metadata into PostgreSQL
- Sharding = several meta-server processes splitting the served views (stacked on top of any of the three)
- All example environments are the fictitious private network 10.0.0.x

Convention: `$G` below means the GroveFS executable (`./target/release/grovefs` or the installed `grovefs`). All three deployments use **the same binary**, differing only in "where the metadata lives and who starts the services". Port convention: the bootstrap service `50055`, the data service `50100`, the metadata service `50110`. Every example IP is a fictitious private-network address; replace it with your own when copying.

## Part one · The three deployment methods

The difference between the three deployments in one sentence: **the local deployment** puts the bootstrap service, the two services and the mount on the same machine (addresses written as `127.0.0.1`), starting from four processes; **the SQLite distributed** deployment splits storage and metadata onto two central services on one storage host (data-server + meta-server), clients mount remotely and land nothing locally; **the PG distributed** deployment changes exactly one thing about meta-server — swapping the metadata from local SQLite files to a PostgreSQL database, with the client mount command byte-identical. All three share **one mount command shape**: a mount only points `--manager` at the deployment's bootstrap service, and both the metadata and data coordinates are resolved from the roster it signs — the hand-typed `--meta-server`/`--data-servers` direct connection has been removed from `mount`, without a manager bootstrap it exits non-zero, and the "just give a directory and it mounts" shape does not exist either.

### 1.0 Pre-flight checks before deploying (shared by all three, run once per node)

All three deployments have only one answer to **what to install**: **a single `grovefs` binary** — SQLite is statically linked inside, and a client machine needs nothing beyond `fusermount`. Since the difference is only where the metadata lands and who starts the services, there is one round of pre-flight checks as well: the kernel, the FUSE helper, the fd budget, the ports, the token, the data disk.

```bash
# 每台节点都跑（构建机另需 Rust 工具链 edition 2021；不需要 pkg-config，也不需要 libfuse 开发包）
uname -r                                   # 期望 >= 4.5：多线程派发靠 FUSE_DEV_IOC_CLONE；低于它 mount 退回单工作线程并回显一行提示，读写照常
ls -l /dev/fuse                            # 存在且当前用户可读写；非 root 的挂载与卸载都走那个 setuid 助手
which fusermount fusermount3 || true       # 至少命中一个（有 CAP_SYS_ADMIN 时直连 mount(2)，不需要助手）
ulimit -n                                  # 手工起服务/挂载才读得到：期望 >= 65535（交给 systemd 就写 LimitNOFILE，见 2.2.1）
$G --help | head -3                        # 二进制可跑、子命令齐全；三台机器必须同一版本（握手强制校验能力字节）
ss -lntp | grep -E '50055|50100|50110' || true   # 三个端口空着：引导 50055 / 数据 50100 / 元数据 50110（PG 另占 5432，治理口演示用 50130）
TOK=$(head -c 24 /dev/urandom | base64)    # 存储机与每台客户机同一个值；生产写法是 root-only 的 env 文件，不进命令行（ps 全机可见）
df -h /data/cluster                        # 数据根要有真实容量：字节全落在它的 blocks/ 下，不要把数据根建在 tmpfs 上
```

> **Two things you skip now will come back later in a harder-to-find form**: ① **the firewall** — these three ports are opened only to the private subnet, never to the public internet. ufw: `sudo ufw allow from 10.0.0.0/24 to any port 50100:50110 proto tcp` (with the mount bootstrap service running, also open 50055; the governance port 50130 and the web gateway 8787 likewise only to the private network or localhost). firewalld has the same effect: `sudo firewall-cmd --permanent --add-rich-rule='rule family="ipv4" source address="10.0.0.0/24" port protocol="tcp" port="50100-50110" accept'` followed by `sudo firewall-cmd --reload`. ② **the fd budget** — a systemd unit without `LimitNOFILE=65535` uses `DefaultLimitNOFILE` (**1024**), and bulk-copying tens of thousands of small files makes `data-server` answer `EMFILE (Too many open files)`; every unit in sections 2.2.1 and 2.3.2 of this page carries that line, and the way to verify is `Max open files` in `cat /proc/<pid>/limits`. Raising it also raises the server-side object handle cache ceiling (about 3/4 of the soft limit), so a growing object count no longer accumulates held fds.

> Pre-flight pass criteria: `uname -r` no lower than 4.5, `/dev/fuse` readable and writable by the current user, at least one of the two fusermount helpers found, the three port queries producing no output, and a token already generated and ready to be written into a `chmod 600` `/etc/grovefs/grovefs.env`. The two most common failures: `/dev/fuse` missing or not readable/writable — that kernel or container has no fuse support, solve the module and device permissions first (or call `mount(2)` directly as an identity holding `CAP_SYS_ADMIN`); a non-root mount reporting `Permission denied` — confirm read/write rights on `/dev/fuse`, or use `sudo` (the same beginner trap as [docs.en.md §2](docs.en.md#2-·-five-minute-start-three-services--one-mount-·-absolute-beginner)). A kernel below 4.5 is **not a failure**: the mount falls back to a single worker thread and prints a notice, the functionality is unchanged, only the parallelism is gone.

### 1.1 Local deployment (four processes on one machine, the minimal cluster)

**Example environment**: one development machine (8 cores / 32GB / 1TB NVMe), Linux, with the GroveFS binary installed. Data and metadata both land under `/data/gfs` on the same disk. **All four processes must be up** — manager handles the mount bootstrap, data-server the bytes, meta-server the authoritative tree, and mount is the fourth process; the three ports on `127.0.0.1` (50055/50100/50110) are its "cluster network". **No database needs to be installed**: the metadata is embedded SQLite (compiled into the binary, zero external dependencies) and the bytes are written straight to the local object directory.

The internal structure of the storage root (at startup `meta-server --meta-dir` and `data-server --data-dir` point at the same directory) is maintained automatically by GroveFS and needs no pre-creation:

```text
/data/gfs/
├─ blocks/<2hex>/<key>   # 文件字节：按 key 哈希分 256 个桶目录，key 是 UUID
└─ meta/
   ├─ <视图名>/            # 每个物理视图一棵权威树，自成一个目录（ls meta/ 列出的就是树）
   │   ├─ <视图名>.db       # 树本体：node/ctrl/locks 三张表（-wal/-shm 同目录，随 checkpoint 出没）
   │   ├─ <fork>/<fork>.db  # v3 nested 默认：该基视图的 fork 树嵌在本目录里（grouped 则收进 <视图名>/forks/）
   │   └─ <名>.layout       # v3 nested 默认：该基视图的派生/别名定义（纯文本，可 git diff）
   ├─ _control/             # 控制面，不是树：refs.db 跨视图持有账本 · api_keys.db 密钥与审计 · web_accounts.db 网页账号与基视图授权（两张表同在一个库）· store.key
   ├─ views/<名>.layout    # 仅 flat 布局（v2 顶层平铺）用这集中目录；nested 下通常为空，读取一律扫描
   └─ .xfer/                # export/import 的服务端暂存区（点开头，永不是树）
```

#### Deployment steps (create the view → a manager declaring the topology → the two services registering → mount)

```bash
# 1) 建基视图（显式创建——挂载从不自动建树，名字不存在直接拒绝，无开关）
$G view --meta-dir /data/gfs create --view team
# created BASE view 'team' at /data/gfs/meta/team/team.db

# 2) 起引导服务 manager：先声明这台集群的拓扑，再 serve（首次 serve 铸 join.key/roster.key 于 /data/gfs/manager/）
$G --home /data/gfs manager define --meta 127.0.0.1:50110 --data 127.0.0.1:50100
$G --home /data/gfs manager serve --listen 127.0.0.1:50055 &
# manager listening on 127.0.0.1:50055 (host-readable state /data/gfs/manager/deployments.json)

# 3) 数据服务（管字节），顺手向 manager 注册；前台阻塞单独一个终端，验证过了再交给 systemd（2.2.1）
$G data-server --listen 127.0.0.1:50100 --data-dir /data/gfs \
     --advertise-addr 127.0.0.1:50100 --register-with 127.0.0.1:50055 --join-key-file /data/gfs/manager/join.key
# data-server listening on 127.0.0.1:50100 (host <机器名>, 1 data root(s): /data/gfs)

# 4) 元数据服务（托管权威树），同样向 manager 注册
$G meta-server --meta-dir /data/gfs --listen 127.0.0.1:50110 \
     --advertise-addr 127.0.0.1:50110 --register-with 127.0.0.1:50055 --join-key-file /data/gfs/manager/join.key
# meta-server listening on 127.0.0.1:50110 (base /data/gfs, role Primary)

# 5) 挂载（默认转后台：挂载点就绪即返回）——坐标只从 manager 解析，本机也不手抄两个地址
$G mount --view team -m /mnt/team --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key
```

> Acceptance: the mount first prints one roster-resolution line `manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for …s more)`, then `using remote metadata service at 127.0.0.1:50110`, `using remote data service at 127.0.0.1:50100`, `mounting view 'team' at /mnt/team (fully remote: no local store)`, and finally a line carrying the background pid `grovefs: mounted view 'team' at /mnt/team (background pid …)`. Then `mkdir -p /mnt/team/docs && echo hello > /mnt/team/docs/a.txt && cat /mnt/team/docs/a.txt` prints `hello`; `ls /data/gfs/blocks | head` shows the hash bucket directories (`00 01 02 …`) — the bytes really do land in the storage root, not in the mount point. Unmount with `$G umount -m /mnt/team` (printing `unmounted /mnt/team` and reaping the background mount process at the same time; do not use the system `umount` command).

Characteristics of the local deployment (four processes on one machine):

| Dimension | Behaviour of the local deployment |
| --- | --- |
| Metadata | embedded SQLite, one independent tree directory per view `meta/<name>/<name>.db` (v3 default `nested`: a base view's forks/derivations/aliases are embedded inside that directory), no database to install; the **only** process opening it is the meta-server, a client holds not one byte |
| Write model | a single writer (one write transaction at a time); reads go through WAL and may run in parallel |
| Mount coordinates | both addresses are resolved from the `--manager`'s signed roster. No `--manager`/`--roster-key-file` → exit code 1 (`a mount resolves its cluster coordinates from the deployment's manager …`), no guessing an address and no degrading into a local direct connection |
| Admission | gated **server-side**: without `--token`, any local process that can reach those two ports can mount any view, so the minimum of diligence is binding `--listen` to `127.0.0.1`; further in is the mount point's own OS permissions |
| Multiple users | any number of base views, each its own tree and mutually invisible; derivations/aliases/forks are all available locally too (see 2.1.3) |
| Boundary | a single writer, a single process group; change the two services' `--listen` to a private-network address and have clients swap `127.0.0.1` for the storage host's IP, and the command shape is byte-identical into the distributed deployment of 1.2 |

### 1.2 Distributed deployment with SQLite as the backend

**Example environment**: a private network of 3 machines (10.0.0.0/24). · **node1** (10.0.0.5) — the storage centre: 4 × 8TB HDD (one data disk mounted at `/data/cluster` besides the system disk), running **data-server** (the bytes) + **meta-server** (the metadata), both services starting on the same machine and the same disk; · **node2** (10.0.0.6) — client A: a read-write mount, landing no data; · **node3** (10.0.0.7) — client B: read-write/read-only mounts, landing no data. Later extensions (optional): add **node0** (10.0.0.4) for a meta-server primary/standby HA; or let node0 double as a second data-server for stripe aggregation.

```text
          ┌────────────── node1 (10.0.0.5) 存储中心 ──────────────┐
          │  /data/cluster（4×8TB 数据盘）                        │
          │   ├─ blocks/   ← data-server :50100 收到的字节         │
          │   └─ meta/     ← meta-server :50110 托管的权威视图树    │
          └──────────────┬───────────────────────┬───────────────┘
                 50100+50110 │                       │ 50100+50110
                   ┌─────────┴─────────┐   ┌─────────┴─────────┐
                   │ node2 10.0.0.6    │   │ node3 10.0.0.7    │
                   │ 客户机 A（读写）    │   │ 客户机 B（读写/RO） │
                   │ 本地不落盘         │   │ 本地不落盘         │
                   └───────────────────┘   └───────────────────┘
```

The ability for several machines to share one tree comes from "the same meta-server + the same --view", independent of the backend — **the default SQLite is already enough**, PG is not a precondition for distributing. The two services split the duties:

| Service | Responsibility | Key parameters |
| --- | --- | --- |
| `data-server` | receives and sends file bytes, writing physical objects into this node's disk directory | `--listen`, `--data-dir`, `--token`, `--require-api-key` (paired with `--meta-dir` to read the registry), `--data-access-key` (verifying the `OP_OPEN` capability, the same value as on meta) |
| `meta-server` | hosts the authoritative tree per view, several clients mounting the same `--view` share the same one; runs lock arbitration, invalidation pushes and the API key gate | `--listen`, `--meta-dir` (the metadata root, the view databases under its `meta/`), `--token`, `--require-api-key`, `--data-access-key`/`--data-access-ttl` (signing the `M_OPEN` capability), and for HA `--role/--peer/--witness` |
| the client `mount` | mounting: **remote form only**, the coordinates always resolved from the manager-signed roster, landing no authoritative data locally | `--view`, `--manager` + `--roster-key-file` (the only source of the coordinates), `--deployment`, `--token`/`--api-key`, `--ro` (`--meta-server`/`--data-servers` have been removed from `mount` entirely) |

#### Deployment steps (on node1: create the view → a manager declaring the topology → the two services registering)

```text
# 0) 生成共享 token（强烈建议；三台机器用同一个值）
TOK=$(head -c 24 /dev/urandom | base64)

# 1) 先建基视图，再起服务（视图只能显式创建——不建就挂会被拒，且什么都不写）
$G view --meta-dir /data/cluster create --view team

# 2) 起引导服务 manager：声明拓扑，两个坐标都从这里签发（首次 serve 在 <state-dir>/manager/ 铸 join.key/roster.key）
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110 --data 10.0.0.5:50100
$G --home /srv/mgr manager serve --listen 0.0.0.0:50055 &

# 3) 数据服务：把对象存到本节点数据盘，顺手向 manager 注册（对外坐标用 --advertise-addr）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK" \
     --advertise-addr 10.0.0.5:50100 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key --deployment prod

# 4) 元数据服务：托管权威视图树，同样注册
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token "$TOK" \
     --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key --deployment prod
```

In production write the two services as persistent systemd units (`grovefs-data.service` / `grovefs-meta.service`, the token coming from the root-only env file pointed at by `EnvironmentFile`, never on the command line), and expose the two ports 50100/50110 only to the private subnet.

#### Client mounts (node2 / node3)

```text
# 挂载不需要 --home，本地不落任何权威数据；坐标只从 node1 的 manager 解析（roster key 从 node1 拷来，客户端永不持 join.key）
export GROVEFS_TOKEN=<与 node1 相同的串>
$G mount --view team -m /mnt/team \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key          # 读写
$G mount --view team -m /mnt/team_ro \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key --ro     # 本机只读（服务端硬只读另见 2.2.3）
```

> Acceptance (node2 writes, node3 reads immediately): on node2 `echo x > /mnt/team/t.txt`, on node3 `cat /mnt/team/t.txt` shows it within 2 seconds — the invalidation push is real-time, no polling and no remounting. Distributed locks also take effect across machines: while `flock -x /mnt/team/lk -c 'sleep 30'` runs, another machine's `flock -x /mnt/team/lk -c 'echo got'` waits for the first to exit before printing.

#### Optional extension A: meta-server primary/standby HA (adding node0)

```text
# node1（10.0.0.5）：主，读写，周期推快照给备；两节点各用独立的 --meta-dir
$G meta-server --meta-dir /data/cluster --listen 10.0.0.5:50110 \
     --role primary --peer 10.0.0.4:50111 --token "$TOK"
# node0（10.0.0.4）：备，只读服务，主心跳丢失后自动提升
$G meta-server --meta-dir /data/ha     --listen 10.0.0.4:50111 \
     --role standby --peer 10.0.0.5:50110 --token "$TOK"

# 故障转移列表写进 manager 的 --meta（有序：首位就是主），客户机只指 manager，主挂自动切备
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110,10.0.0.4:50111 --data 10.0.0.5:50100
$G mount --view team -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
```

The default async replication gives RPO≈500ms (an extreme failure loses the writes of the last half second); `--sync-repl` brings the RPO to 0 (a write waits for the standby's disk ACK before returning); adding `--witness <the data-server arbiter list>` (an odd number recommended) gets real fencing: unable to form a lease quorum, writes freeze instead of double-writing. The honest boundary: a strict two-node setup without a witness cannot prevent split-brain, that being a hard CAP limit.

> HA acceptance (walk it tick by tick): ① with a client mounted at `/mnt/team`, stop the primary: `ssh node1 systemctl stop grove-meta-server`; ② look at the standby's log `journalctl -u grove-meta-server -n 5`, which should show `meta HA: promoted to primary at epoch N` — the promotion threshold `PROMOTE_TIMEOUT` is 3s, so it must appear within a few seconds; ③ the client keeps writing: during the **window** from stopping the primary to the new primary being usable, in-flight or first writes may fail (measured `EIO`, and paths going through the server-side gate also show `EROFS`/`EPERM`, with the same operation sometimes returning `rc=0`, it being state-dependent), so callers must retry the first write of that window at the application level (confirming the previous one did not land before retrying); "writes are uninterrupted" only holds for the new primary after the switch completes; ④ the old primary returns: `systemctl start grove-meta-server`, and once its replication thread sees a higher epoch it demotes itself, logging `meta HA: demoted to standby (peer epoch N)` — if both sides claim to be primary, stop writing immediately and investigate; ⑤ with `--witness` configured there are two further things to check: the log `meta HA: registered fencing epoch N at witness quorum (q/M arbiters)`, and each arbiter persisting the token to `<root>/.fence_token` **surviving a restart** (which is why "starting over with a new epoch" requires every data-server to rotate to the new one simultaneously, otherwise a leftover token blocks writes — that is fail-safe, not corruption). Two RPO settings: async replication ≈500ms by default, `--sync-repl` bringing it to 0, and when the standby is unreachable or the ACK times out that write honestly degrades back to async and prints `meta sync-repl: … degraded to async for this op`. The tick-by-tick mechanism, the fenced write frames and the regression section numbers are in USAGE.en.md §11.8 and §12.1.

#### Optional extension B: multiple data-servers striped (aggregating capacity)

```text
# 让 node0（10.0.0.4）也跑一台 data-server，配稳定成员 id（消除列表顺序隐患）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster2 --member-id 2 --token "$TOK"
# 把完整成员集写进 manager 的 --data → 大文件（≥16MiB）自动确定性条带；小文件只落一台
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110 --data 10.0.0.5:50100,10.0.0.4:50100
$G mount --view team -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
```

#### Extension C: the mount bootstrap manager in detail (declaring the topology centrally, node registration and roster semantics)

**It centralises the topology declaration into one place**: previously every client machine had to hand-copy `--meta-server` (an ordered failover list) and `--data-servers` (the **complete striped member set**) — now both coordinates are collected into a single `manager define` declaration. The operator fixes the lists and their order in `define`, **node0** (10.0.0.4) runs one `manager serve` answering signatures, a client points at that single address, gets back the same pair of coordinates and then **connects directly** to the two services — the manager is never on the IO path; the hand-typed `--meta-server`/`--data-servers` have been removed from `mount` entirely, so the "copy the coordinates onto each machine" route no longer exists.

```text
# node0：声明拓扑（写进 <state-dir>/manager/deployments.json），再起引导服务
$G manager --state-dir /srv/mgr define --name prod \
     --meta 10.0.0.5:50110 --data 10.0.0.5:50100
$G manager --state-dir /srv/mgr serve --listen 0.0.0.0:50055
# 两份 key 就落在 /srv/mgr/manager/{join,roster}.key（0600，首次 serve 铸造）

# node1：两个服务起时顺手注册自己（join key 从 node0 拷来，客户端永不持有它）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --member-id 0 --token "$TOK" \
     --register-with 10.0.0.4:50055 --advertise-addr 10.0.0.5:50100 \
     --join-key-file /etc/grovefs/join.key --deployment prod
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token "$TOK" \
     --register-with 10.0.0.4:50055 --advertise-addr 10.0.0.5:50110 \
     --join-key-file /etc/grovefs/join.key --deployment prod

# node2 / node3：只指一个地址（roster key 从 node0 拷来）
$G mount --view team -m /mnt/team --manager 10.0.0.4:50055 --deployment prod \
     --roster-key-file /etc/grovefs/roster.key
```

> **Four semantics decide whether it can get things right on your behalf**: ① **the roster is the declared set, not a healthy subset** — if you used the striping of extension B you must write both addresses in full in `define --data` (declaring one address short makes the mount fail with an explicit `EIO` when it reads a striped object, it will not silently hand you an empty file), and a data-server that is "declared but not running" makes the mount fail rather than get skipped; ② **registration is not admission** — a node that cannot reach the manager keeps serving as normal and reconnects with backoff (logging on state changes rather than per attempt); ③ **an undeclared address cannot get in** — even a leaked join key cannot insert an attacker's machine, a registration only takes effect on an address that `define` declared; ④ **fail to verify, refuse the mount** — a missing roster key, a bad signature or an expired roster all exit non-zero, there is no "mount first, warn later".

`--manager` is now the **only** source of coordinates for `mount`: the hand-typed `--meta-server`/`--data-servers` have been removed from `mount` entirely, so there is no "both present or mutually exclusive" case — only this one road remains (one mount has exactly one source of truth). The address list resolved from the roster is fed straight into the same pair of values as before, the failover and striping semantics are unchanged. Killing the manager touches no existing mount, it only makes **new** mounts fail-closed; on the operations side use `manager status --server 10.0.0.4:50055 --deployment prod --join-key-file /etc/grovefs/join.key` to see per address who registered and what member-id they reported. `serve --require-registered` is a **pre-flight gate** — once enabled, a member that is "declared but not registered" makes the whole lookup rejected rather than skipped, and the roster itself still does not shrink into a healthy subset; off by default. For the per-parameter semantics, the rejected alternatives and the residual risk see [docs.en.md §4.2](docs.en.md#42-mount-bootstrap-coordinates-declared-once-server-side-clients-point-at-one-address) and `docs/adr/0001-manager.md`.

### 1.3 Distributed deployment with PostgreSQL as the backend

**Example environment**: 4 machines in total. · **db1** (10.0.0.9) — a dedicated PG server: 16 cores / 64GB / 2TB NVMe, PostgreSQL 16, `max_connections=200`; it runs the database only, **neither the clients nor the storage host installs PG**; · **node1** (10.0.0.5) — the storage centre: same as 1.2 (4×8TB data disks), running data-server + meta-server; meta-server now connects to db1 and lands no authoritative metadata locally; · **node2** (10.0.0.6) / **node3** (10.0.0.7) — clients, same as 1.2. Later extension (optional): add **db2** (10.0.0.11) as a second PG instance and scale out through "instance registry + view placement" (demonstrated in 2.3.6).

```text
  ┌──────────── db1 (10.0.0.9) ────────────┐
  │  PostgreSQL 16 · grovefs 库             │
  │   grovefs_v_<hex(视图名)>  ← 一视图一个 schema │
  │   grovefs_refs             ← 跨视图引用账本（共享表）   │
  │   grovefs_control          ← 控制面（key/定义/放置表/审计）│
  └──────────────┬─────────────────────────┘
                 │ 5432（只有 node1 的 meta-server 连它）
  ┌──────────────┴── node1 (10.0.0.5) ──────────┐
  │  data-server :50100 → /data/cluster/blocks/  │   ← 字节仍在本地数据盘
  │  meta-server  :50110 ── PG 后端（--meta-store）│   ← 元数据在 db1
  └──────────────┬───────────────┬──────────────┘
        ┌────────┴──────┐  ┌─────┴─────────┐
        │ node2 10.0.0.6│  │ node3 10.0.0.7│   ← 客户机：命令与 SQLite 档一字不差
        └───────────────┘  └───────────────┘
```

The essence of the PG tier: **exactly one thing changes** — the authoritative tree moves from local SQLite files to a PG schema (one `grovefs_v_<hex(view name)>` per view), and the control plane (API keys, view definitions, the placement table, the audit log) follows it into the database. Clients only speak GroveFS's TCP frame protocol and are entirely unaware of what the backend is. When PG is worth it: you want 8-way parallel writes (measured ~4.6k vs SQLite's ~0.8–1.1k ops/s), or you want to hand backup / PITR / high availability to the database itself.

#### Deployment steps

```bash
# ===== db1 上（一次性）：建角色与库，最小权限 =====
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD '换成强口令';"
sudo -u postgres createdb grovefs
sudo -u postgres psql -d grovefs -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"
# 只需 CREATE（建 schema/表）+ CONNECT：不需要 SUPERUSER，不需要预建任何表

# ===== node1 上：起服务（meta-server 只多一个 --meta-store；引导 manager 与后端无关，照 1.2）=====
TOK=$(head -c 24 /dev/urandom | base64)
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110 --data 10.0.0.5:50100
$G --home /srv/mgr manager serve --listen 0.0.0.0:50055 &
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK" \
     --advertise-addr 10.0.0.5:50100 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key --deployment prod
$G meta-server --listen 0.0.0.0:50110 --token "$TOK" \
   --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs \
     --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key --deployment prod
# PG 下不需要 --meta-dir：权威树与控制面都在库里，服务端本地不落权威数据

# ===== node1 上：显式建视图（PG 下 = 建一个 schema，挂载不会建）=====
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs create --view team

# ===== 客户机：与 SQLite 后端一字不差（线协议不变，坐标同样只从 manager 解析）=====
$G mount --view team -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
```

> **Three hard rules**: ① views must be created explicitly (the same discipline across all three backends), and under PG a view name is ≤ 25 bytes (PG's 63-character identifier limit, the hex encoding doubles it; roughly 8 CJK characters); ② `--meta-store` is **mutually exclusive** with the in-house HA `--role/--peer/--witness`, giving both fails at startup — high availability for the PG tier is left to PG's own streaming replication / PITR, the treedb tier recovers from the engine's own WAL and snapshots; ③ keep connection strings off the command line (argv is visible across the whole network in `ps`), the production approach is in the env file of 2.3.2.

Shape differences between the PG and SQLite tiers (for comparison when choosing):

| Dimension | SQLite (1.2) | PostgreSQL (1.3) |
| --- | --- | --- |
| Write model | a single writer | 8 writers per view (SERIALIZABLE) + 4 read connections, disjoint rows commit in parallel, conflicts retried transparently by SSI |
| High availability | native primary/standby (--role/--peer/--witness, snapshot shipping) | left to PG itself (streaming replication / PITR), GroveFS does not manage it |
| View scale ceiling | one engine per view per file, fd/memory grow linearly | 12 connections per view; after `--engine-idle-secs` evicts idle views the count is "recently active views", scale out with the multi-instance registry (2.3.6) |
| Control plane landing spot | each base view directory's `.layout` (nested by default; flat under `meta/views/`), the local `meta/_control/api_keys.db` file | all of it in `grovefs_control`, any reachable node with the same `--meta-store` can govern it, no local files to sync |
| Commands unique to it | the offline `gc` scanning this machine's blocks, native HA | none (same command names, different shell: --meta-dir replaces --meta-store) |

> **The third backend: treedb (experimental, needs a `--features treedb` build)**. It does not change the command shape of the three demonstrations in 1.1–1.3 of this page (its deployment leg is 1.3b below), but you must count it when selecting, because its **landing spot is hybrid**: the trees go into the engine (a new tree lands on **the least-loaded writable instance** — replicas and addresses that do not answer are not candidates, the criteria are in `docs/adr/0004-treedb-load-aware-placement.md`; a fork's new tree is still planted on **the instance holding its base**), while the control plane — lens / alias / fork definitions, apikeys, web accounts and the audit log — stays in the server's local `--meta-dir` under `meta/_control/`, **not in the engine**. The addressing knob is the same `--meta-store treedb://host:port[,host:port]`, but only `meta-server` drives the engine: the offline `view`/`mcp`/`refs`/`du` given this URI are refused on the spot (`gc` has no `--meta-store` flag at all, its backend comes from `GROVEFS_META_STORE`, and pointing that at a treedb URI is refused by name too), so governance in this tier always goes through `--control-server H:P --api-key '<id>:<secret>'` (the governance-port shape of 2.4). The zero-copy directory import `grovefs import --meta-store treedb://… --source DIR` works: nodes enter the engine through its POSIX metadata ops, while the bytes are still hardlinked into the executing machine's `--data-dir/blocks/`. This tier **has an instance registry** (`<meta-dir>/treedb_instances.conf`, one `name = host:port` per line, the web console's **Storage** page lets an admin add/edit/remove the `storage.*` entries, at startup the serving addresses from `--meta-store` are adopted into it and the remaining lines are a ledger only), but it has **no placement table** — a new tree only picks the least-loaded writable engine among the `--meta-store` address group, `--pg-instance` / `view move` belong to PG, it also refuses `--role standby / --peer / --witness`, and the `view export`/`view import`, `gc` and `refs rebuild` run through the governance port each quote their original refusal; a fork tree created in this tier lives in the engine and `view list` lists it, and `M_OPEN` in this tier also hands the fork name to the engine to ask machine by machine (the treedb branch of `physical_tree_exists` goes through `find_tree_home`), so it mounts, and once mounted structural writes are allowed while content writes answer `EROFS` — on this machine the real run printed `forked view 'lab' from base 'tbhome': 1 entries, 1 shared object` and afterwards `mount --view lab` shows the entries as of the fork moment. The per-tier storage distribution and the complete path are in [docs.en.md §6.9](docs.en.md#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance) and [§8.3](docs.en.md#83-other-view-shapes-derived--alias--fork--graft).

### 1.3b Distributed deployment with treedb as the backend (experimental)

**Example environment**: the machine topology and port allocation follow 1.2 exactly — **node1** (10.0.0.5) runs manager + data-server + meta-server, **node2** / **node3** are clients; the treedb engine is installed on node1 (a separate machine works too, as long as meta-server can reach it). The only step this tier adds compared with the other two is **the build**: the treedb backend is feature-gated, the default binary does not recognise the URI. Governance in this tier must go through the server: the port opened by `--control-listen` is not optional, because the offline `view` / `refs` / `mcp` all do not drive the engine.

```text
  ┌───────────────── node1 (10.0.0.5) ──────────────────┐
  │  treedb-server :50200 → /data/treedb/                │  ← 一视图一棵物理树，在引擎内部
  │  data-server   :50100 → /data/cluster/blocks/        │  ← 字节仍在本地数据盘
  │  meta-server   :50110（--meta-store treedb://…）      │  ← 权威树在引擎
  │    ├ /srv/meta/treedb_instances.conf   ← 实例注册表   │
  │    ├ /srv/meta/meta/_control/  ← 定义/apikey/账号/审计 │
  │    └ 治理口 :50130（--control-listen，只收 admin 域 key）│
  └──────────────┬───────────────────┬───────────────────┘
        ┌────────┴──────┐  ┌─────────┴───────┐
        │ node2 10.0.0.6│  │ node3 10.0.0.7  │  ← 客户机命令与 SQLite 档一字不差
        └───────────────┘  └─────────────────┘
```

The essence of the treedb tier: **handing the authoritative tree to a storage service running as a separate process**, while the control plane (view definitions, apikeys, web accounts and the audit log) stays in the `--meta-dir` of the machine running meta-server. So it is neither "everything in the engine" nor "everything local" — a backup has to copy two places (see the warn below). Consider it when: you want the metadata to live in an engine that ships its own WAL and snapshots rather than crammed into a SQL database or a single-file SQLite; the price is that neither GroveFS-native HA nor server-side migration holds in this tier. The command shapes and the output echoed in quotes below come from this machine's current live run (a single instance, engine 60751, meta 49963, governance 36355, data 41381, manager 34275).

#### Deployment steps

```bash
# ===== ① 构建：treedb 是 feature 门，默认构建不编进来 =====
cargo build --release --features treedb
# 默认二进制吃 treedb URI 会当场拒：not a --meta-store scheme this build serves

# ===== ② node1 上起引擎（独立进程、自己的目录与端口）=====
treedb-server --dir /data/treedb --listen 0.0.0.0:50200 --pid-file /var/run/treedb.pid

# ===== ③ node1 上起三个服务（manager 引导与后端无关，照 1.2）=====
mkdir -p /srv/meta   # --meta-dir 得先存在，否则启动即报 cannot write /srv/meta/treedb_instances.conf.tmp
TOK=$(head -c 24 /dev/urandom | base64)
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110 --data 10.0.0.5:50100
$G --home /srv/mgr manager serve --listen 0.0.0.0:50055 &
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK" \
     --advertise-addr 10.0.0.5:50100 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key --deployment prod
$G meta-server --listen 0.0.0.0:50110 --meta-dir /srv/meta --token "$TOK" \
   --control-listen 127.0.0.1:50130 --meta-store treedb://10.0.0.5:50200 \
     --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key --deployment prod
# 多实例：把 --meta-store 写成逗号列表 treedb://h1:p,h2:p，新树落最闲的可写引擎

# ===== ④ 铸一把 admin 域 key（治理口只认它；本地跑，不需要 URI）=====
$G apikey --meta-dir /srv/meta create --label root-box --for admin --owner root
# 明文 key 只在创建这一回打出来（<id>:<secret>），之后用 apikey secret --id 取回

# ===== ⑤ 建视图 / fork / 列视图：走治理口，形状就是 2.4 的治理命令 =====
K='<id>:<secret>'
$G view --control-server 127.0.0.1:50130 --api-key "$K" create --view tbhome
$G view --control-server 127.0.0.1:50130 --api-key "$K" fork --name lab --base tbhome
$G view --control-server 127.0.0.1:50130 --api-key "$K" list

# ===== ⑥ 存量目录零拷贝入库：这一档 import 认 --meta-store（离线 view/refs 仍不认；MCP 可在 treedb 构建下吃 treedb://）=====
$G import --meta-dir /srv/meta --meta-store treedb://10.0.0.5:50200 --source /data/seed --view imported1

# ===== 客户机：与 SQLite 后端一字不差（线协议不变，坐标只从 manager 解析）=====
$G mount --view tbhome -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
```

> **Acceptance criteria** (the quoted text is this live run's verbatim echo): ① the engine is up: `treedb-server pid=… listen=127.0.0.1:60751 dir=… protocol=9 durability=group backlog=4096 max_conn=unlimited workers=8 auth=off secure=n/a (no key) archive=off`; ② meta-server accepted the backend and **adopted the registry**: `meta-server: treedb registry <meta-dir>/treedb_instances.conf seeded with the serving address(es) (treedb is EXPERIMENTAL — control plane stays in local SQLite, no server-side move yet)`, immediately followed by `meta-server: metadata backend treedb — one tree per view in a treedb server (a comma-list --meta-store places new trees on the least-loaded writable instance, existing ones resolve by engine listing); <base> holds definitions and keys only`; ③ the tree lands inside the engine: the governance port echoes `+ created BASE view 'tbhome' in treedb on instance 'primary' at 127.0.0.1:60751 (via 127.0.0.1:36355)`, `<meta-dir>/treedb_instances.conf` now contains `primary = 10.0.0.5:50200` (its header comment states that this line is maintained by the web console's Storage page and the remaining lines are a ledger only), while under `<meta-dir>/meta/` there is **no** per-view spread of `<view>.db`, only `_control/api_keys.db` and `_control/web_accounts.db`; ④ `view list` names the backend line by line: `base view 'tbhome' -> tree inside the treedb engine (read-write; deletes free a shared object only when no view holds it)`, `fork 'lab' of base 'tbhome' (independent tree: structure writable, content refused EROFS; deletes touch only this view)`; ⑤ the mount criterion is exactly the same line as in 1.2 (`+ mounted view 'tbhome' at …` plus the `grovefs FUSE caps granted:` line), the bytes written go into the data-server's `blocks/`; and `ls /data/treedb` shows only `.lock` and `treedb.wal` — the tree lives inside the engine, it is not spread per view.

> **Four things to know first**: ① **Governance can only go through the server** — the offline `view` / `refs` / `du` given a treedb URI are refused by name (`grovefs mcp` is the exception: a `--features treedb` build takes this URI directly, definitions stay local, the tree is asked of the engine, see `docs/mcp_treedb.md`) (``error: grovefs view does not drive --meta-store treedb://…: only `grovefs meta-server --meta-store treedb://host:port` (an EXPERIMENTAL `--features treedb` build) serves that engine, so manage its views through it (`--meta-server <host:port>`)``), `du` is in that list too — a command that measures bytes answers wrong worse than it answers nothing, and it gets the same refusal by name; `gc` has no `--meta-store` flag, its backend comes from `GROVEFS_META_STORE`, and pointing that at treedb gets the same refusal by name. ② **Neither HA nor server-side migration holds** — `--meta-store treedb://` is mutually exclusive with `--role standby / --peer / --witness`, giving both fails at startup (`… cannot be combined with --role standby / --peer / --witness: GroveFS-native HA snapshot shipping is SQLite-only`); `view move` and `--pg-instance` belong to PG, this tier only has the placement rule "new trees land on the least loaded instance", no placement table. ③ **A backup must copy two things** — the engine directory (`treedb snapshot`, or `treedb-backup --primary 127.0.0.1:50200 --out /backup/tb`) plus the whole `--meta-dir` (definitions, apikeys, web accounts and the audit log are inside it), copying only one side cannot be restored; `view export` / `view import` are refused in this tier: ``error: view export/import is not implemented for a treedb store — treedb snapshots its own directory (`treedb snapshot`), which is the durable dump of these trees``. ④ **Locks are not served** — the server-side `lock_op` answers `EPERM` directly (`treedb locks are per-inode, not per byte-range; POSIX record locks are not served here`), and in the live run both `flock` and `fcntl` record locks on the mount point ended up `EIO`; pick the SQLite / PG tiers for workloads that rely on file locks. The systemd unit and `LimitNOFILE` follow the shape of 2.2.5 (treedb-server gets its own unit, its port going into the 1.0 firewall allowlist as well). The per-tier landing paths are in [docs.en.md §6.9](docs.en.md#69-one-complete-hands-on-path-per-backend-sqlite--pg--treedb-each-copied-start-to-finish-through-acceptance) and [§8.3](docs.en.md#83-other-view-shapes-derived--alias--fork--graft), the placement criteria in `docs/adr/0004-treedb-load-aware-placement.md`, the addressing identity in `docs/adr/0003-treedb-address-identity.md`.

> **This tier does mount forks, on the same semantics as the other two tiers**: after `view fork` (`forked view 'lab' from base 'tbhome': 1 entries, 1 shared object`) `mount --view lab` mounts as usual and shows the entries as of the fork moment; writing content into it answers `EROFS`, `mkdir` / `rm` are allowed, and after a name is deleted the base view still holds its copy and the object count in `blocks/` is unchanged (releasing shared bytes is decided by the engine's cross-view ledger). The only thing refused is `view graft` — it copies names out of a **local SQLite view**: `error: no source tree <meta-dir>/meta/tbhome/tbhome.db — a graft copies names out of a LOCAL SQLite view`.

### 1.4 Upgrading an existing storage root: v1 flat → one directory per tree (this version reports v3)

The metadata layout this GroveFS version reports is **v3**: on top of v2's "each physical view tree owns its own directory `meta/<view-name>/<view-name>.db`, with the control plane centralized in `meta/_control/`", it adds one layer of **family ownership placement** — a base view's **newly created** forks/derivations/aliases land inside the base view's own directory by default (`nested`; only `flat` collects them into `meta/views/*.layout`). **What this section migrates the old v1 flat shape to is the one-directory-per-tree shape underneath that placement layer**: `migrate` only reorganizes existing flat trees, it moves no file that is already a family member (details in §13.1). **The directory name is the type**, what `ls meta/` lists is exactly the trees (the storage-root diagram of 1.1 is this shape). The old **v1 flat** shape (`team.db`/`refs.db` tiled directly under `meta/`) **has no command that reads it**: after swapping in a new binary, any command that needs to read a view tree refuses and names the migration verb.

**Why no dual-read transition**: v1 looks like an empty shop under v2's enumerator — the ledger would record its holders as zero, so `gc --apply` proceeds to reclaim the whole store's bytes. There is therefore exactly one road: migrate first, then start the services.

```text
# 0) 停掉这个存储根上的挂载与本机 grovefs 进程（迁移有两道静默门：/proc/mounts 与进程 cmdline/env）
# 1) 看形态：v1 扁平还是 v3，并列出树清单
$ grovefs layout --meta-dir /data/gfs show
metadata root:  /data/gfs
layout:         v1 FLAT (pre-v2) — no command reads this shape; migrate it
flat files:     10
  /data/gfs/meta/refs.db  ->  /data/gfs/meta/_control/refs.db
  /data/gfs/meta/refs.db-shm  ->  /data/gfs/meta/_control/refs.db-shm
  /data/gfs/meta/refs.db-wal  ->  /data/gfs/meta/_control/refs.db-wal
  /data/gfs/meta/alice.db  ->  /data/gfs/meta/alice/alice.db
  /data/gfs/meta/alice.db-shm  ->  /data/gfs/meta/alice/alice.db-shm
  /data/gfs/meta/alice.db-wal  ->  /data/gfs/meta/alice/alice.db-wal
  /data/gfs/meta/lab.db  ->  /data/gfs/meta/lab/lab.db
  /data/gfs/meta/team.db  ->  /data/gfs/meta/team/team.db
  /data/gfs/meta/team.db-shm  ->  /data/gfs/meta/team/team.db-shm
  /data/gfs/meta/team.db-wal  ->  /data/gfs/meta/team/team.db-wal
definitions    /data/gfs/meta/views (3 entr(y|ies))
control plane  /data/gfs/meta/_control (0 entr(y|ies))
transfer spool /data/gfs/meta/.xfer (0 entr(y|ies))

# 2) 先看计划（--dry-run 不动盘）
$ grovefs layout --meta-dir /data/gfs migrate --dry-run
dry run: 10 flat file(s) in /data/gfs/meta would move into the v2 layout (3 view tree(s), control plane into meta/_control)
  /data/gfs/meta/refs.db  ->  /data/gfs/meta/_control/refs.db
  /data/gfs/meta/refs.db-shm  ->  /data/gfs/meta/_control/refs.db-shm
  /data/gfs/meta/refs.db-wal  ->  /data/gfs/meta/_control/refs.db-wal
  /data/gfs/meta/alice.db  ->  /data/gfs/meta/alice/alice.db
  /data/gfs/meta/alice.db-shm  ->  /data/gfs/meta/alice/alice.db-shm
  /data/gfs/meta/alice.db-wal  ->  /data/gfs/meta/alice/alice.db-wal
  /data/gfs/meta/lab.db  ->  /data/gfs/meta/lab/lab.db
  /data/gfs/meta/team.db  ->  /data/gfs/meta/team/team.db
  /data/gfs/meta/team.db-shm  ->  /data/gfs/meta/team/team.db-shm
  /data/gfs/meta/team.db-wal  ->  /data/gfs/meta/team/team.db-wal
  nothing was moved; run without --dry-run to migrate

# 3) 真迁（离线：要求该存储根无活挂载、本机无 grovefs 进程）
$ grovefs layout --meta-dir /data/gfs migrate
migrated 4 flat file(s) into the v2 layout: 3 view tree(s) now live in meta/<view>/<view>.db, the control plane in meta/_control/ (6 sidecar(s) needed no move: the checkpoint had already folded them into their db)
  the ledger was NOT rewritten (it books content keys, not paths) — but every OTHER node holding a copy of this meta dir must be migrated the same way: an HA standby and any host that receives `meta/views/` by hand
  verify with `grovefs layout --meta-dir /data/gfs show`, then start the meta-server

# 4) 复核形态 + 看目录
$ grovefs layout --meta-dir /data/gfs show
metadata root:  /data/gfs
layout:         v3 — one directory per view tree, control plane in meta/_control
family mode:    nested — new family members land inside their base's directory (meta/.family)
view trees:     3
  alice                    /data/gfs/meta/alice/alice.db
  lab                      /data/gfs/meta/lab/lab.db
  team                     /data/gfs/meta/team/team.db
definitions    /data/gfs/meta/views (3 entr(y|ies))
control plane  /data/gfs/meta/_control (1 entr(y|ies))
transfer spool /data/gfs/meta/.xfer (0 entr(y|ies))

$ ls /data/gfs/meta
alice  _control  lab  team  views
```

> **Why "10 files" only moved 4**: `-wal`/`-shm` are the sidecar files of every `.db`, and the migration checkpoints that `.db` first, so what is in the WAL is folded into the main database and the sidecars disappear — their content already travelled with the main database, so there is nothing left to move separately. Only a missing main `.db` is a hard error (it then reports `No such file or directory` and aborts).

**The migration touches neither the ledger nor anyone else's copy**: the cross-view ledger records content keys only, never paths, so nothing has to be rewritten after the move; but **every machine holding the same `meta/` must migrate its own copy** — the HA standby, and the machine you sync definition files to by hand (under v3 `nested` the definitions are spread across the base view directories, so it is the whole `meta/` that needs syncing; see the shape-difference table of 1.3 and the inspection section of 2.3). The PG backend has no local files, so this step does not apply there.

### 1.5 Multiple sharded meta-servers (an orthogonal variant on top of the three deployments)

**Example environment**: one machine added to the four of 1.3. · **db1** (10.0.0.9) — the same PostgreSQL: `grovefs_control` holds, besides the view definitions, keys, accounts and audit log, one extra `meta_placement` table (which view is served by which meta-server); · **node1a** (10.0.0.5) / **node1b** (10.0.0.6) — **two** meta-server processes, each holding part of the view trees (here the SQLite trees under their own `--meta-dir`, though both could also point at the same PG / treedb backend); both go into the manager's `--meta` list; · **node2** (10.0.0.7) — a client, its mount command **carries no sharding parameter at all**; · the content disk is still the data-server, independent of sharding. The three deployments of this page (1.1–1.3) describe "which backend the metadata lives in"; **sharding answers "how many meta-server processes serve it"**, so it is a variant stacked on any of the three, not a fourth deployment.

```text
  ┌──────────── db1 (10.0.0.9) ─────────────┐
  │  PostgreSQL · grovefs_control           │
  │    view_defs / api_keys / web_* / audit │   ← 控制面:唯一权威
  │    view_placement  ← 视图 schema 在哪台 PG │   ← 1.3 的那根轴
  │    meta_placement  ← 视图由哪个进程服务    │   ← 本节的那根轴
  └───────┬─────────────────────┬───────────┘
          │ 5432                │ 5432
  ┌───────┴────────┐    ┌───────┴────────┐        客户端只连一个入口,
  │ node1a         │    │ node1b         │        连到非 home 那台时
  │  meta-server   │◄───┤  meta-server   │   ┌──► 收 E_SHARD + home 地址,
  │  :50110 (挂载) │    │  :50110 (挂载) │   │    重拨那一台(树不被代理)
  │  :50111 (治理) │    │  :50111 (治理) │   │
  │  meta/ 本地树  │    │  meta/ 本地树  │   │
  └───────┬────────┘    └───────┬────────┘   │
          └──────────┬──────────┘────────────┘
              ┌──────┴───────┐
              │ node2 客户机 │   ← mount --manager,没有 --shard-* 这类参数
              └──────────────┘
```

#### Deployment steps

```text
# ===== db1 上：与 1.3 完全相同（一个角色、一个库、GRANT CREATE,CONNECT）=====

# ===== node1a 上：--control-plane 指同一个库,--shard-ring 写全环,--shard-id 说自己 =====
$G meta-server --meta-dir /srv/gfsA --listen 0.0.0.0:50110 --control-listen 0.0.0.0:50111 \
  --control-plane postgres://grove:pw@10.0.0.9:5432/grovefs \
  --shard-ring m1=10.0.0.5:50110,m2=10.0.0.6:50110 --shard-id m1 --token "$TOK" &
meta-server: control plane is PostgreSQL (grovefs_control) — view definitions, api keys, accounts, audit and both placement tables live there; trees stay on sqlite
meta-server: sharded across 2 meta-servers — this instance is 'm1' (10.0.0.5:50110), placement in grovefs_control.meta_placement (`M_OPEN` redirects a view it does not serve)

# ===== node1b 上：同一份 --shard-ring 文本,只有 --meta-dir 与 --shard-id 不同 =====
$G meta-server --meta-dir /srv/gfsB --listen 0.0.0.0:50110 --control-listen 0.0.0.0:50111 \
  --control-plane postgres://grove:pw@10.0.0.9:5432/grovefs \
  --shard-ring m1=10.0.0.5:50110,m2=10.0.0.6:50110 --shard-id m2 --token "$TOK" &

# ===== 治理 key 在共享控制面上铸一次,两台都能用 =====
$G apikey --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs create --label ops --for admin --owner ops

# ===== 视图在“哪家”建,就归谁服务(放置行写在树之前,别处再建同名一律被拒) =====
$G view --control-server 10.0.0.5:50111 --api-key "$KEY" create --view va
$G view --control-server 10.0.0.6:50111 --api-key "$KEY" create --view vb
$G view --control-server 10.0.0.6:50111 --api-key "$KEY" create --view va
error: view 'va' is placed on meta-server 'm1' (mount address 10.0.0.5:50110) — run `view create` against THAT instance's own --control-listen port, or move the placement here first (`view move --view va --to-meta m2`, against the control port you are talking to)

# ===== 环里每台都进 manager 的 meta 列表;客户端只认一个入口 =====
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110,10.0.0.6:50110 --data 10.0.0.5:50100
$G mount --view va --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key -m /mnt/va

# ===== 搬家:在 TARGET 的治理口上执行(由它探测“这棵树我打得开”再写行) =====
$G view --control-server 10.0.0.6:50111 --api-key "$KEY" move --view va --to-meta m2
# 共享后端(PG / treedb)下这是改行、零复制;SQLite 树搬不动,会拒绝并指向 export/import
```

> **Two correspondences you must remember**: ① **the governance port ≠ the mount port** — the ring stores the `--listen` addresses (where clients are meant to be sent), while the governance commands use the `--control-listen` port; when refused, the hint points at "that instance's own `--control-listen`", so do not copy the mount port from the banner into `--control-server`. ② **sharding ≠ high availability** — the processes in this section each serve **different** views, one view always has exactly one server; if you want another machine to take over when one dies, that is the `--role/--peer/--witness` of 1.2, and the two can be stacked into a single ring entry `m1=primary+standby`.

> **Acceptance checklist (tick it item by item)**: ① both banners carry `control plane is PostgreSQL` and `sharded across 2 meta-servers`, and their `this instance is 'm1'/'m2'` differ; ② with identical ring text, both sides' `view list` shows every view definition, while where each tree lives is stated as a local file (`own tree meta/va/va.db`) — the control plane is in PG, the trees are local, and this line must be talking about the tree; ③ `psql -d grovefs -c "SELECT * FROM grovefs_control.meta_placement"` has one row per base view, the `meta` column being the name from the ring; ④ on the **non-home** machine, `view create` of a same-named view is refused and `view rm --base` likewise, both refusal reasons landing in the audit log (visible under `apikey calls`); ⑤ a client can mount **any** view through either entry point (cross-machine costs one extra redirect handshake, measured on loopback 4.86/5.92/4.86 ms for its own views and 8.17/8.86/7.71 ms when a redirect is needed, paid once at mount establishment only); ⑥ after `move --to-meta` the old instance lets go within the next sweep (measured 4.800/4.785/4.794 s; that window is set by `--shard-sweep-secs`, default 5, with `1` measured 0.783/0.810/0.799 s, and `0` refused at startup), **established mounts keep working without a remount**, and `ls` shows the directories created both before and after the move (measured 60.8–63.5 ms to follow one hop); ⑦ with the control-plane PG shut down: new mount establishments are refused with the reason named, established mounts keep serving, and everything recovers once PG restarts; ⑧ the four shard counters of `grovefs stats` — `shard mounts redirected` / `shard management verbs refused` / `shard placement read/write errors` / `shard engines dropped by the placement sweep` — grow with the actions above (the last one is not visible inside the meta-server process, because the telemetry registry only opens when a mount passes `--stats`; the real handles on the sweep side are `evictedTotal`/`lastEvictedAt` in `store.info` plus the line printed on eviction naming the view and the target instance), and `residentEngines` stays flat when this machine serves nobody else's views; the hop-following in ⑥ covers the mount's invalidation stream too (it is the third `M_OPEN`, and following one hop also increments `shard mounts redirected`), a subscriber reconnect increments `invalidation stream reconnects` separately and names the refusal reason in the mount log — that counter growing while `remote reconnects` does not is exactly the shape of "ops fine, kernel cache invalidated". ⑨ two people run `view move` on the same view in the same second (or one runbook and one person): the table still holds a single row, `(meta, store)` coming from the same process, and the un-named machine's `residentEngines` returns to zero on the next sweep; ⑩ using `psql` to change some row's `store` to a backend this process does not serve: mounts through all three entry points are refused naming that backend, the table is not rewritten, and changing it back restores service (the backend fingerprint records the database string without credentials, so keeping the same `--meta-store` and only changing `--meta-dir` does not trip this; if the table still carries a row in the `postgres registry <path>` shape it is allowed per that book's database, and folded into the new spelling on the spot once a mount is genuinely served by it, see `docs/adr/0008-store-fingerprint-databases.md`); ⑪ reading back any governance reply through `2>&1 | cat -A` must yield **one line** — no second wrapping inside the pipe, since a mid-sentence newline plus a column of indentation gets copied verbatim into logs and documentation examples (the shape constraint of ADR §7 and the three guards (binary stderr reads from the third one on)). The mechanism and the failure-domain derivation are in `docs/adr/0006-view-sharding.md`.

End of part one [Enter part two ↓](#part-two-·-command-demonstrations-grouped-by-feature)

## Part two · Command demonstrations (grouped by feature)

Each of the three deployments gets its own pass. The only difference between deployments for the same feature is **the addressing knob**: the node-side verbs (`view`/`import`/`gc`/`apikey`/`du`) use `--meta-dir` on the local machine and on the storage host (the PG tier swaps in `--meta-store`); **a mount always points only at the manager** (`--manager` + `--roster-key-file`), both coordinates resolved from the roster it signs — the hand-typed `--meta-server`/`--data-servers` have been removed from `mount`. The local tier is nothing more than writing both the manager and the two service addresses as `127.0.0.1`. Every section gives copyable commands and the expected output.

### 2.1 The local minimal cluster · command demonstration

The scenario continues from 1.1: one devbox, storage root `/data/gfs`, the two services listening on `127.0.0.1:50110` (metadata) and `127.0.0.1:50100` (data). The team view `team` and the personal view `alice` are demonstrated.

#### 2.1.1 Creating a base view

A base view is the physical tree that actually stores data, and there is exactly one explicit entry point for building a tree: `view --meta-dir D create --view V` (the top-level `import` builds one along the way, see 2.2.2). The most common misconception is "writing files into the mount point = creating a view" — **it is not**: a write only adds nodes to an existing tree, and when the name does not exist meta-server simply **refuses the mount**, it never auto-creates an empty tree.

```bash
$G view --meta-dir /data/gfs create --view team      # 建团队基视图 → /data/gfs/meta/team/team.db
# created BASE view 'team' at /data/gfs/meta/team/team.db

# 用种子清单一次性铺好目录骨架（每行 mkdir / touch 两种指令，# 注释，幂等可重跑）
cat > seed.txt <<'EOF'
mkdir docs
touch docs/README.txt
mkdir photos
EOF
$G view --meta-dir /data/gfs create --view alice --manifest ./seed.txt   # 第二个视图；两棵树互不可见
# created BASE view 'alice' at /data/gfs/meta/alice/alice.db
# applied seed manifest ./seed.txt
```

```bash
# 名字不存在：这次挂载被拒，退出码 1，服务端什么都不建
$G mount --view ghost -m /mnt/ghost --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key
# manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for …s more)
# using remote metadata service at 127.0.0.1:50110
# error: view 'ghost' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree; create it first: `grovefs view --meta-dir /data/gfs create --view ghost` (or seed a tree with `grovefs view import`)
# error: grovefs: background mount exited (exit status: 1) before mounting
# ls /data/gfs/meta 里仍然只有 alice/ team/ _control/ views/ —— 没有 ghost/
```

#### 2.1.2 Mounting and reading/writing

```bash
$G mount --view team -m /mnt/team --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key   # 默认转后台，挂载点就绪即返回
$G mount --view alice -m /mnt/alice --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key
# manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for …s more)
# using remote metadata service at 127.0.0.1:50110
# using remote data service at 127.0.0.1:50100
# mounting view 'alice' at /mnt/alice (fully remote: no local store)
# grovefs: mounted view 'alice' at /mnt/alice (background pid …)

mkdir -p /mnt/team/docs/2026 && echo 年度报告 > /mnt/team/docs/2026/report.txt
cat /mnt/team/docs/2026/report.txt      # 年度报告
ls /mnt/alice                           # docs photos   ← 清单铺出来的骨架，看不到 team 的任何文件

$G umount -m /mnt/team                  # 卸载（后台挂载进程随之退出）
# unmounted /mnt/team
fusermount -u /mnt/alice                # 等价写法
```

The mount command no longer carries the coordinates: passing `--meta-server`/`--data-servers` to `mount` is now an unknown argument (clap errors out directly), and omitting the bootstrap (no `--manager` or no `--roster-key-file`) makes the mount exit 1 immediately with `error: a mount resolves its cluster coordinates from the deployment's manager: there is no longer a way to name a metadata or data service by hand. …` — no guessing an address and no fallback to "a direct local directory". Note that `--home` has disappeared from the mount command: it is the storage root of the node-side verbs and of the two services, a mount never reads it, not in the local tier either (nothing but FUSE lands in the mount point directory).

Why the capability was **removed** rather than "downgraded to test-only", and what legacy remains after the removal (the engine batch interface currently has no production caller), is in `docs/adr/0002-no-local-mount.md`.

The output of a background mount is appended to a log file (`$TMPDIR/grovefs-mount-<mount point>.log` by default); for systemd/debugging use `--foreground` to stay attached to the terminal, Ctrl-C unmounts.

#### 2.1.3 Creating and demonstrating the four view kinds (derived / alias / fork / graft)

Besides base views there are three governance shapes, and graft adds "selective budding" on top of a fork, covering most distribution needs. One table first:

|  | base view | derived view | pure alias | fork |
| --- | --- | --- | --- | --- |
| **Essence** | a real physical tree | base tree + rules (no tree built) | a name → a real view (no tree built) | an independent physical tree (directory entries copied from the base) |
| **Creation command** | `view --meta-dir D create --view V` | `view define --name lens_D --base B --rules F` | `view alias --name bias_A --real R` | `view fork --name F --base B` |
| **Directory editable** | yes | no (read-only) | yes | yes |
| **Content writable** | yes | no (EROFS) | yes | no (EROFS) |
| **Landing spot** (nested by default) | `meta/V/V.db` | `meta/B/lens_D.layout` | `meta/R/bias_A.layout` (a single line) | `meta/B/F/F.db` + `meta/B/F.layout` |
| **Typical use** | actually storing data | a team sharing one read-only shape | hiding the real storage name / publishing under a public name | an independent, tidy-able branch over the base data |

**① The derived view (a read-only lens)**: the rule file is plain text with the four verbs `only / hide / map / link`.

```bash
cat > docsonly.rules <<'EOF'
# 只显示 /docs 子树
only /docs
EOF
$G view --meta-dir /data/gfs define --name lens_docsonly --base team --rules docsonly.rules
# 输出: defined derived view 'lens_docsonly' over base 'team': 0 hide, 1 only, 0 reloc rule(s)
# note: mounts of 'lens_docsonly' are read-only (virtual shape) — write to base view 'team'
$G mount --view lens_docsonly -m /mnt/lens --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key &
# 只给派生名，不带 --layout：只读契约由 M_OPEN 握手从服务端带回来
# derived view 'lens_docsonly' over base 'team': read-only lens
# mounting view 'lens_docsonly' at /mnt/lens (fully remote: no local store, read-only)
ls /mnt/lens            # docs            ← 只有 docs，其余子树连存在性都不泄露
echo x > /mnt/lens/docs/new.md
# bash: Read-only file system   ← 派生一律只读（硬契约）；写走基名 /mnt/team
```

**② The pure alias (a public name, the whole tree writable)**: mounting the alias = mounting the real view; while the alias exists, the real name `team` can no longer be mounted directly (meta-server refuses). The definition can be issued while the base view is mounted, no prior unmount needed.

```bash
$G view --meta-dir /data/gfs alias --name bias_pub --real team
# defined pure alias 'bias_pub' -> real view 'team'
# note: 'team' is no longer a mount entry point while this definition exists (the meta-server refuses a mount of the real name); alias mounts show the FULL tree and are WRITABLE
$G mount --view bias_pub -m /mnt/pub --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key &
# alias view 'bias_pub' resolves to real view 'team' (full tree, writable)
echo hello > /mnt/pub/docs/note.md      # 可写；写入即落在 team 的同一棵树上
cat /mnt/lens/docs/note.md              # hello   ← 从只读透镜 /mnt/lens 立刻读到同一份

# 真名此时挂不上——拒的是名字，不是挂载状态（基视图还挂着也照样拒）
$G mount --view team -m /mnt/t --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key
# error: view 'team' is governed by an alias — mount the alias name instead (`grovefs view list` shows it)

# 公开名泄露后一条命令原子轮换：先写新名再删旧名，真实名全程被治理、无裸露窗口
$G view --meta-dir /data/gfs alias --name bias_pub2 --real team --retire bias_pub
# rotated public name for real view 'team': 'bias_pub' -> 'bias_pub2' (gapless — 'team' stayed governed throughout, 'bias_pub' no longer resolves)
```

**③ fork (an independent tree: structure writable, content read-only, zero byte copying)**: the directory entries are copied once, the bytes are shared through the cross-view ledger; deleting a name inside the fork only removes your own entry, the base tree is untouched.

```bash
$G view --meta-dir /data/gfs fork --name lab --base team
# forked view 'lab' from base 'team': 5 entries, 2 shared object(s)
$G mount --view lab -m /mnt/lab --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key &
# fork view 'lab' of base 'team': independent tree — structure writable, content read-only (EROFS)
mkdir /mnt/lab/docs/review                       # 结构操作放行
mv /mnt/lab/docs/2026/report.txt /mnt/lab/docs/review/   # 改名放行（只改 lab 自己的树）
ls /mnt/lab/docs                # 2026 note.md review
ls /mnt/lens/docs               # 2026 note.md   ← 基树没被回写：review 只存在于 lab
echo x > /mnt/lab/docs/new.md
# bash: Read-only file system   ← 内容写拒绝；自己 touch 出来的空文件同样写不进
```

**④ graft (budding selected entries of the base view into any directory of a fork, renaming them one by one)**: first `fork --empty` to build only an empty tree, then load the subset you want with a plan file (plain text, `source path⇥target name`, the target name optional) — the bytes are still zero-copy.

```bash
$G view --meta-dir /data/gfs fork --name picks --base team --empty     # 只建根、不复制目录项
# forked view 'picks' from base 'team' as an EMPTY tree: root only, nothing copied
printf 'docs/2026/report.txt\t季度报告.txt\ndocs/note.md\n' > plan.tsv
$G view --meta-dir /data/gfs graft --name picks --src team --map plan.tsv
# grafted 3 entries (1 directory) from 'team' into 'picks' at /: 2 shared object(s), 0 skipped
# note: bytes were not copied — every grafted name holds the same object as its source; the object is freed only when no view names it anymore
# report.txt 接进根目录并改名为 季度报告.txt；note.md 原名接入；可加 --dest DIR 指定落点、--skip-existing 跳过同名
```

> Acceptance: `$G view --meta-dir /data/gfs list` lists every shape at once — derivations (base + rule count), aliases (→ the real view), forks (→ the base view) and undefined bare base views (the verbatim output is in 2.1.6); **under the v3 `nested` default all these family members are embedded in the base view's directory** — `ls /data/gfs/meta/team/` shows four plain-text `.layout` files (`lens_docsonly.layout`, `lab.layout`, `picks.layout`, `bias_pub2.layout` — a name rotated out by an alias leaves no leftover file) plus the two fork trees `lab/lab.db` and `picks/picks.db`, while `meta/views/` stays empty (only `flat` collects the definitions there).

#### 2.1.4 The admission boundary (four processes on one machine)

Admission is gated **server-side**, it is no longer "the mount point's permissions are the whole story": a `mount` must pass two gates, meta-server and data-server. Starting out on one machine usually opens no gate at all — then any local process that can reach `127.0.0.1:50110` / `127.0.0.1:50100` can mount any view, so the minimum of diligence is binding `--listen` to the loopback address. There is one more layer at the OS level:

```bash
chmod 750 /mnt/team                     # 用目录权限控制谁能进挂载点
sudo -u alice ls /mnt/team              # 以另一 OS 用户验证
```

> When you need **per-caller revocable credentials, view binding, server-enforced read-only and call auditing**, the local tier turns them on with one command: a token (1.2) + `--require-api-key` (2.2.3), swapping the `10.0.0.5` there for `127.0.0.1`. These capabilities were never "exclusive to the distributed tier" but "whether the server opened the door" — the local door and the cluster door are the same door.

#### 2.1.5 The configuration file: putting the bootstrap in the file too

The precedence of every knob is always: **command-line argument > environment variable > configuration file > built-in default**. On startup grovefs loads one `KEY=VALUE` configuration file automatically to fill in variables that are not set yet:

```bash
# 查找顺序: $GROVEFS_CONFIG 指定路径 > $HOME/.config/grovefs/grovefs.conf
# 只认 GROVEFS_* 键；支持 # 注释、空行、可选 export 前缀、引号包裹的值
cat > ~/.config/grovefs/grovefs.conf <<'EOF'
GROVEFS_MANAGER=127.0.0.1:50055
GROVEFS_ROSTER_KEY_FILE=/data/gfs/manager/roster.key
GROVEFS_DEPLOYMENT=default
GROVEFS_HOME=/data/gfs
EOF

# 之前: $G mount --view team -m /mnt/team --manager 127.0.0.1:50055 --roster-key-file /data/gfs/manager/roster.key
# 之后: 只剩「这次挂哪个视图到哪儿」——引导由文件里的 manager 补齐，坐标仍从 roster 解析
$G mount --view team -m /mnt/team
```

Note: `--view`/`-m` are deliberately not captured — they differ per mount, writing them into the defaults is wrong. If the file contains a passphrase, `chmod 600` it. A mount's coordinates resolve only from `GROVEFS_MANAGER` + `GROVEFS_ROSTER_KEY_FILE` (with `GROVEFS_DEPLOYMENT` where needed); `GROVEFS_META_SERVER`/`GROVEFS_DATA_SERVERS` are now read only by the node-side auditing verbs (`du`/`gc`) and **no longer drive mount**. `GROVEFS_HOME` feeds only the node-side verbs and the two services (the fallback chain of `--home` is `--home` → `$GROVEFS_HOME` → `~/.grovefs`), and writing it into the file also **does not** give the mount an extra "local form" — the mount does not look at it at all. To switch between several environments use a per-invocation `GROVEFS_CONFIG=~/gfs-B.conf $G …` (one file per environment), do not keep an export resident — an already-exported variable of the same name silently overrides the configuration file.

#### 2.1.6 Counting, usage and deletion

```bash
$G view --meta-dir /data/gfs list                    # 清点：全部定义 + 裸基视图（接 2.1.3 的最终状态）
# view 'lens_docsonly' -> base 'team': 0 hide, 1 only, 0 reloc rule(s) (read-only)
# fork 'lab' of base 'team' (independent tree: structure writable, content refused EROFS; deletes touch only this view)
# fork 'picks' of base 'team' (independent tree: structure writable, content refused EROFS; deletes touch only this view)
# alias 'bias_pub2' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
# base view 'alice' -> own tree meta/alice/alice.db (read-write; deletes free a shared object only when no view holds it)
# base view 'team' -> own tree meta/team/team.db (read-write; deletes free a shared object only when no view holds it)
# view keys: `grovefs apikey --meta-dir /data/gfs list [--view NAME]` (add --view to see only that view's keys)

# 用量：批量取对象字节汇总（直读形态；换 --meta-server/--data-servers 就走服务端）
$G du --view team --meta-dir /data/gfs --data-dir /data/gfs --total
# 19B	/

# 删除规则：派生/别名只删定义；fork 连自己的树一起删；只有删基视图才回收字节
$G view --meta-dir /data/gfs rm --name lens_docsonly      # 删派生定义，数据分毫不动
$G view --meta-dir /data/gfs rm --name bias_pub2          # 删别名，team 真名恢复可挂
$G view --meta-dir /data/gfs rm --name lab           # 删 fork：定义 + 自己的树 + 重算账本；基树与共享字节不动
$G view --meta-dir /data/gfs rm --name picks         # 同上——接了枝的 fork 也只是一棵自己的树
$G view --meta-dir /data/gfs rm --name team --base   # 删基视图：删树 + 回收无人持有的字节（有守卫：被定义治理/仍被指向/还挂着都会拒）
```

The 2.1 local minimal cluster demo ends here [Continue to 2.2: the SQLite distributed demo ↓](#22-the-sqlite-distributed-deployment-·-command-demonstration)

### 2.2 The SQLite distributed deployment · command demonstration

The scenario continues from 1.2: node1 (10.0.0.5, the storage centre, 4×8TB data disks mounted at /data/cluster) plus the node2/node3 clients. The views `team` and `alice` are demonstrated.

#### 2.2.1 Starting the services: verify first, then make them permanent

Both services are foreground blocking processes, `SIGTERM` exits them cleanly, and a systemd `Type=simple` unit supervises them directly. The first time, verify connectivity with manual commands, then hand them to systemd:

```bash
# node1 手工验证（两个窗口）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK"
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token "$TOK"
# 成功标志：各自打印一行 listening …；ss -lntp 里看到 50100/50110
```

Once the verification passes, write the systemd units. First create a root-only env file (the token stays off the command line, avoiding a `ps` leak), shared by the two services:

```bash
sudo install -d -m 700 /etc/grovefs
sudo sh -c 'cat > /etc/grovefs/grovefs.env' <<'EOF'
GROVE_TOKEN=换成你的24字节随机串
EOF
sudo chmod 600 /etc/grovefs/grovefs.env
```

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
```

```bash
# /etc/systemd/system/grove-meta-server.service
[Unit]
Description=GroveFS meta-server
After=local-fs.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStart=/usr/local/bin/grovefs meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token ${GROVE_TOKEN}
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

```bash
# /etc/systemd/system/grove-manager.service —— 挂载引导(§1.2):只在挂载那一刻被问一次,不在 IO 路径上;宕机不动活挂载,只让新挂载 fail-closed
[Unit]
Description=GroveFS manager (mount bootstrap)
After=local-fs.target
[Service]
ExecStart=/usr/local/bin/grovefs manager --state-dir /srv/mgr serve --listen 0.0.0.0:50055
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

To join the bootstrap, add to each server's `ExecStart`: `--member-id N --register-with <mgr>:50055 --advertise-addr <this host's outward IP:port> --join-key-file /etc/grovefs/join.key --deployment prod` (unable to reach the manager, it serves as normal and retries with backoff).

```bash
sudo systemctl daemon-reload && sudo systemctl enable --now grove-data-server grove-meta-server
systemctl status grove-data-server grove-meta-server --no-pager | grep Active   # 两个 active (running)
ss -lntp | grep -E '50100|50110'                                                # 两个端口在听
```

The firewall opens the two ports to the private subnet only (ufw: `sudo ufw allow from 10.0.0.0/24 to any port 50100:50110 proto tcp`); with the mount bootstrap running (§1.2), also open 50055 so that both the nodes and the clients that want to mount can reach it — the meta/data plane itself does not depend on it.

#### 2.2.2 Creating a base view (with a zero-copy import of existing data)

```bash
# 在 node1（存储机）上：--meta-dir 指向元数据根，与 meta-server 同一路径
cat > seed.txt <<'EOF'
mkdir docs
mkdir raw
EOF
$G view --meta-dir /data/cluster create --view team --manifest ./seed.txt

# 已有一批现成数据（如 /data/legacy）想让客户端直接用：零拷贝登记，字节原地不动
$G import --view legacy --source /data/legacy --meta-dir /data/cluster --dry-run
# dry run: view 'legacy' under /legacy would mirror 3 dir(s) and 2 file(s) …
$G import --view legacy --source /data/legacy --meta-dir /data/cluster
# created BASE view 'legacy' …; imported … (2 hardlinked zero-copy, 0 copied)
```

The essentials of import: an object is a hard link to the source file (zero extra bytes, bidirectionally visible in real time, and across devices it automatically degrades into a streaming copy while counting honestly); re-running it is incremental; GC only drops the links, a source file is never deleted because of a view operation. Clients converge and see the new tree automatically through the TTL (≤2s).

#### 2.2.3 Authorization: a token + per-caller API keys

**A token** is the cluster's shared admission passphrase (already configured in 1.2); but it is a shared secret — the audit log cannot tell who mounted what, and to eject one person you can only rotate and break everyone. When you need **per-caller credentials**, enable the API key system:

```text
# node1：铸造三把 key（--meta-dir 与 meta-server 同一路径；回显全文，库里同时留一份可逆副本）
$G apikey --meta-dir /data/cluster create --label node2-rw  --for mount --view team
$G apikey --meta-dir /data/cluster create --label node3-ro  --for mount --view team --ro
$G apikey --meta-dir /data/cluster create --label alice-key --for mount --view alice
# apikey created (a recoverable copy is now stored — `grovefs apikey secret --id …` reads it back):
#   id: aac1f51a…  label: node2-rw  scope: mount  view: team  rw: rw
#   key: aac1f51a…:32位hexsecret      # 新铸 key 统一 16 hex id + 32 hex secret（共 49 字符）；长格式 key 照样鉴得上

# 查看注册表：列表只给入库摘要的头尾指纹；盘上那份是 secret_enc 密文信封，
# 要拿回明文就 apikey secret --id（需 store key；本地直读不记审计，经治理口读才落账）
$G apikey --meta-dir /data/cluster list
# 按视图/label/owner/scope 过滤、轮换 secret、原地切读写/只读、撤销：
$G apikey --meta-dir /data/cluster list --view team
$G apikey --meta-dir /data/cluster list --label node --scope mount   # 子串匹配 label + 精确 scope，可叠加
$G apikey --meta-dir /data/cluster rotate --id aac1                   # secret 丢了：同一 id 重铸 secret，绑定/归属/审计全留（旧 secret 下次握手即拒）
$G apikey --meta-dir /data/cluster set-ro --id aac1 --rw      # 只读 key 热切回读写，活挂载 1s 内生效
$G apikey --meta-dir /data/cluster set-ro --id aac1            # 不带 --rw 即切回只读
$G apikey --meta-dir /data/cluster revoke --id 7c0e            # 撤销：活挂载在下一次服务端往返被封停、自卸载
```

Open the server-side doors (**both gates must be opened**, and it is **fail-closed** — mint the keys first, then add the flag, otherwise nobody gets in): meta-server takes `--require-api-key`; data-server takes `--require-api-key --meta-dir /data/cluster` (reading the same key registry). The client swaps the token for a key:

```bash
# node2（读写 key）
export GROVEFS_API_KEY='aac1f51a…:32位hexsecret'      # 走 env，不进 argv
$G mount --view team -m /mnt/team \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
# GROVEFS_API_KEY 已导出即生效，无需额外参数；也可显式 --api-key '<id>:<secret>'

# node3（只读 key）：写被服务端强制拒
mkdir /mnt/team/should_fail
# mkdir: cannot create directory ‘/mnt/team/should_fail’: Read-only file system

# 拿绑定 team 的 key 去挂 alice：绑定检查处即拒（比存在性检查更早）
# error: permission denied: this api key is bound to view 'team', not 'alice'

# node1：回读审计（每次连接含被拒的都落表）
$G apikey --meta-dir /data/cluster calls
```

The corresponding change to a systemd client is in 2.2.5; the behaviour of a systemd mount unit whose key is revoked: the mount prints the refusal reason and then **unmounts itself cleanly** (exit code 0, so `Restart=on-failure` does not relaunch it — this is a deliberate withdrawal, not a crash).

#### 2.2.3· Data-plane admission binding: the Data-Access Capability (against a rogue meta-server)

Both the token and the API key are **entry doors**, authenticating "may this caller in", but they do not bind "the meta plane and the data plane are the same trusted server". `data-server` is a flat KV that only recognises the shared token, so an attacker holding a valid token can stand up a **malicious `meta-server`** while pointing clients at the **honest `data-server`**, driving it to read and write content bytes it should never touch. The way to close it: configure both services with the same shared HMAC key `K`, and the client needs **no configuration**.

```bash
# 生成一把共享密钥（与 token 独立）
K=$(openssl rand -hex 32)
# node1：两服务同值 K（可写进同一份 root-only env）
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token "$TOK" --data-access-key "$K"   # --data-access-ttl 0=永不过期（默认）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK" --data-access-key "$K"
# 客户端照常挂，无任何新参数——能力在 M_OPEN/OP_OPEN 两次握手间自动流转
$G mount --view team -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key --token "$TOK"
```

**The effect**: on every `M_OPEN` the real meta signs a capability with K and hands it to the client, the client replays it on the data plane at `OP_OPEN`, and a data-server started with `--data-access-key` verifies it with the same K; a rogue meta has no K so it cannot sign a valid capability, and its mounts are refused even with the correct token (`EACCES`). **Opt-in, with the capability field absent from the frame when not enabled.** **The honest boundary**: it is "proof of admission through the real meta" (channel binding), **not a per-view ACL** — the capability does not encode the view, "this caller may only touch that tree" still relies on the `--view` bound key above. Details in USAGE.en.md §6.1.1.

#### 2.2.4 The four view kinds (defined centrally on the server)

The same set of commands as in 2.1.3, only the addressing becomes `--meta-dir /data/cluster` (executed on the storage host); the difference is on the distribution side: the definitions live on the **server**, a client just needs `mount --view <name>` with no local rule file at all. A definition change takes effect hot (≤2s, mounted connections reshape themselves).

```text
# node1 上：定义一个只读透镜给外部协作者
cat > docsonly.rules <<'EOF'
only /docs
EOF
$G view --meta-dir /data/cluster define --name lens_docsonly --base team --rules docsonly.rules
$G view --meta-dir /data/cluster alias  --name bias_pub --real team
$G view --meta-dir /data/cluster fork   --name lab --base team
printf 'raw/logs/2026\tarchive-2026\n' > plan.tsv
$G view --meta-dir /data/cluster graft --name lab --src team --map plan.tsv --dest archive

# node2/node3 上：挂派生名，无需规则文件；M_OPEN 握手带只读标志
$G mount --view lens_docsonly -m /mnt/lens \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
ls /mnt/lens        # docs            ← 服务端渲染的形状

# 改规则热生效：替换 .layout 后，已挂载的派生连接 ≤2s 内换形，免重挂
printf 'only /docs\nhide /docs/internal\n' | tee /data/cluster/meta/team/lens_docsonly.layout   # nested：定义在基视图目录（flat 下才是 meta/views/）
# （或重新跑一条 view define 同名覆盖）

# 分发面差异一览（对照 2.1.3 的四进程同机形态）：
# ① lens_docsonly → 客户机只给名；② bias_pub → 全树可写，真名 team 同时不可直挂（服务端同拒）
# ③ lab → 结构可写/内容 EROFS；删名只影响 fork 自己；④ graft 接枝字节零复制
```

On the SQLite tier `view` operates on server-local files, so it must run on the machine hosting meta-server; under an HA deployment the whole `meta/` (v3 `nested`: the `.layout` files and fork subdirectories inside each base view directory, plus `meta/_control/`) has to be synced to the standby by hand (the PG tier has no such burden, the definitions are in the shared database — see 2.3.5).

**Customising the shape without logging into the storage host**: add `--control-listen HOST:PORT` to `meta-server`, and the governance commands replace `--meta-dir` with `--control-server` plus an **account key**, the real reads and writes being done on your behalf by the process that holds the storage — the management machine has neither the database URI nor any need to reach `--meta-dir`. What runs on this road is the same batch of server-side ops as the web console: `def.put` (creating/editing lenses and aliases), `fork.create`, `fork.graft`, `view.create`, the rule files and graft plans being read as text on the management machine and sent with the request, while the guards still evaluate once server-side. Each call lands in the control-plane audit table as `method=control` (`grovefs_control.mcp_calls` on the PG tier, `meta/_control/api_keys.db` on the SQLite tier), countable one by one with `apikey calls`.

```bash
# 服务端 ExecStart 追加: --control-listen 0.0.0.0:50130（只跑治理动词，不托管挂载）
# 第一把 admin 账号密钥只能在持盘主机铸——治理口上还没有任何凭据可问
$G apikey --meta-dir /data/cluster create --label ops --for admin --owner rootops
# key:   <id>:<secret>   ← 明文只打印这一次，盘上只有摘要

# 换到任意一台管理机：密钥进 env，不进 argv
export GROVEFS_CONTROL_KEY='<id>:<secret>'
$G view --control-server 10.0.0.5:50130 define --name lens_docsonly --base team --rules docsonly.rules
$G view --control-server 10.0.0.5:50130 alias  --name bias_pub --real team
$G view --control-server 10.0.0.5:50130 fork   --name lab --base team
$G view --control-server 10.0.0.5:50130 graft  --name lab --src team --map plan.tsv --dest archive
$G view --control-server 10.0.0.5:50130 list
$G apikey --control-server 10.0.0.5:50130 calls --limit 5   # 上面每一笔都在审计里，归到铸造者
# 三条拒因原文：不带 key → 点名 "needs an admin account key" 并给出服务端主机的铸造命令；
# scope 是 mount/any 的 key → "this api key is scoped to 'mount', not 'admin'"；
# 远程与本地 flag 并用（--meta-dir / --meta-store）→ 拒绝，治理口管的是它那台机器持有的存储
```

> **Which verbs are deliberately outside this road**: the web console's route allowlist is `src/web.rs::ALLOWED_OPS`, listed entry by entry there and growing with each version, so it is **not copied into prose**; `gc.scan`, `gc.apply`, `refs.rebuild`, `view.rm_base` and `fork.graft` do not pass the gateway — their dry-run reports and step-by-step confirmations are part of the call itself, so to run them go back to the CLI of §2.2.6 / §2.3.7. On the governance port this whole batch of ops is available (`fork.graft` included), except that it only accepts an admin account key and has no anonymous mode.

#### 2.2.5 The configuration file: a slimmer client mount + handing the mount to systemd too

```bash
# node2/node3：写一次引导文件，之后挂载只剩「这次挂哪个视图到哪儿」
cat > ~/.config/grovefs/grovefs.conf <<'EOF'
GROVEFS_MANAGER=10.0.0.5:50055
GROVEFS_ROSTER_KEY_FILE=/etc/grovefs/roster.key
GROVEFS_DEPLOYMENT=prod
GROVEFS_TOKEN=s3cret            # 文件里有口令就 chmod 600
GROVEFS_API_KEY=aac1f51a…:32位hexsecret
EOF
chmod 600 ~/.config/grovefs/grovefs.conf

$G mount --view team -m /mnt/team        # 引导从文件补齐，坐标仍从 roster 解析
$G mount --view alice -m /mnt/alice --ro # 本机只读叠加：同一引导，另一个视图
```

A permanent mount uses a template unit (one instance per view, `%i` = the view name, the mount point fixed at `/mnt/%i`; `--foreground` keeps it attached, and `systemctl stop` fusermounts it into a clean unmount):

```bash
# /etc/systemd/system/grove-mount@.service
[Unit]
Description=GroveFS mount view %i
After=network-online.target
Wants=network-online.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStartPre=-/usr/bin/fusermount -u /mnt/%i
ExecStart=/usr/local/bin/grovefs mount --view %i --foreground \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key \
     --api-key ${GROVE_API_KEY} -m /mnt/%i
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl start grove-mount@team grove-mount@alice   # 一台机挂两个视图
findmnt -T /mnt/team      # 源显示 grovefs:team，FUSE 类型
```

Two things to note: systemd starts mounts as root by default, reporting uid=0 (use `--run-as-uid N` to name the owner slot, it only goes into lock arbitration and the audit log); for other users to reach the mount point add `--o allow_other` and enable `user_allow_other` in `/etc/fuse.conf`. Once minted, the key is written into the same root-only env file (a secret never goes into unit text that `ps` can see).

#### 2.2.6 Operations and acceptance

```text
# 跨机实时一致性：node2 写 → node3 立即读（≤2s，失效推送，无需轮询）
node2: echo x > /mnt/team/t.txt
node3: cat /mnt/team_ro/t.txt        # x

# 分布式锁跨机生效（经 meta-server 的 locks 表集中仲裁）
node2: flock -x /mnt/team/lk -c 'sleep 30' &
node3: flock -x /mnt/team/lk -c 'echo got'    # 期望：等 node2 退出后才打印

# 字节确实落在中心、不碰客户机盘：node3 上看挂载点背后无本地文件；node1 上看对象桶
node1: ls /data/cluster/blocks | head    # 256 个哈希桶子目录；对象按 key 命名，不是文件名

# 用量快数（批量取对象字节汇总；在 node1 上也可用 --meta-dir 形态）
$G du --view team --meta-server 10.0.0.5:50110 --data-servers 10.0.0.5:50100 --total
$G du --view team --meta-dir /data/cluster --data-dir /data/cluster --total

# 孤儿对象回收：先审计后应用（卸载全部挂载后做；跨视图账本重算可单独跑）
$G gc --meta-dir /data/cluster --data-dir /data/cluster           # 审计，不动字节
$G gc --meta-dir /data/cluster --data-dir /data/cluster --apply   # 确认无异常后才应用
$G refs --meta-dir /data/cluster rebuild                          # 账本可疑时重建（只多留不少算）

# 单视图迁移：换机器、换系统（元数据 JSONL + 字节另行拷贝 blocks/）
$G view --meta-dir /data/cluster export --view alice --out alice.jsonl
$G view --meta-dir /data/cluster2 import --view alice --in alice.jsonl   # 目标机；--as-fork B 可恢复 fork 语义

# 数据服务重启对客户机透明：node1 拉起 data-server，客户机 IO 自动重连
# 干净卸载：systemctl stop grove-mount@team（或手工 $G umount -m /mnt/team）
```

> If all eight acceptance steps pass (the services alive and listening, the mount carrying the grovefs label, cross-machine real-time visibility, locks effective across machines, the bytes centralised, the data service self-healing after a restart, no residue after unmounting, an unknown view name refused with no tree built) the deployment counts as qualified.

The 2.2 SQLite distributed demo ends here [Continue to 2.3: the PG distributed demo ↓](#23-the-postgresql-distributed-deployment-·-command-demonstration)

### 2.3 The PostgreSQL distributed deployment · command demonstration

The scenario continues from 1.3: db1 (10.0.0.9, PG16, max_connections=200) + node1 (10.0.0.5, the storage host) + the node2/node3 clients. The client commands are byte-identical to 2.2, this section only demonstrates the server-side differences and the PG-only capabilities.

#### 2.3.1 Preparing PG (a one-time job on db1)

```bash
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD '换成强口令';"
sudo -u postgres createdb grovefs
sudo -u postgres psql -d grovefs -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"
# 只需 CREATE（建 schema/表）+ CONNECT：不需要 SUPERUSER，不需要预建任何表
# 第一棵树是在首个 view create 时开出的；pg_hba.conf 放行 node1 的网段即可
```

#### 2.3.2 Starting the services: the connection string never lands in argv

```bash
# node1：连接串只放 root 可读文件（argv 在 ps 里全网可见）
sudo install -d -m 700 /etc/grovefs
sudo sh -c 'cat > /etc/grovefs/meta.env' <<'EOF'
GROVEFS_TOKEN=换成你的32字节随机串
GROVEFS_META_DIR=/data/cluster
GROVEFS_META_STORE=postgres://grove:pw@10.0.0.9:5432/grovefs
EOF
sudo chmod 600 /etc/grovefs/meta.env
```

```bash
# /etc/systemd/system/grovefs-meta.service —— 相比 SQLite 档只改 ExecStart 一行
[Unit]
Description=GroveFS meta-server (PostgreSQL backend)
After=network-online.target
Wants=network-online.target
[Service]
EnvironmentFile=/etc/grovefs/meta.env
LimitNOFILE=65535
ExecStart=/usr/local/bin/grovefs meta-server --listen 0.0.0.0:50110 \
          --meta-store ${GROVEFS_META_STORE} --token ${GROVEFS_TOKEN}
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

```bash
# data-server 单元同 SQLite 档（字节路径不变）；它要开 key 门时读同一份 PG 控制面
# —— 把 GROVEFS_META_STORE 写进 data 的 env 文件即可（--meta-store 的 env 回退）
sudo systemctl daemon-reload && sudo systemctl enable --now grovefs-meta grovefs-data
journalctl -u grovefs-meta -n 20 --no-pager | grep -i 'store\|listen'
# meta-server listening on 0.0.0.0:50110 (store: postgres://…10.0.0.9:5432/grovefs)
```

`GROVEFS_META_STORE` has a double identity: it is both the source for systemd's `${VAR}` expansion and GroveFS's own `--meta-store` environment fallback (`view`/`apikey`/`mcp`/`meta-server`/`data-server`/`du` read it when the flag is absent) — the explicit expansion and the omitted argument take the same value. On PG, meta-server needs no `--meta-dir`: the authoritative trees and the control plane are both in the database, the server lands no authoritative data locally.

#### 2.3.3 Creating a base view: one schema per view

```text
# node1 上：显式建 schema（挂载不会建；三档后端同一纪律）
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs create --view team

# 看 PG 里到底建了什么
sudo -u postgres psql -d grovefs -c '\dn'
#   grovefs_refs        ← 跨视图引用账本（共享表 grovefs_refs.holders）
#   grovefs_v_64656d6f  ← 视图 team 的 schema（名字 = grovefs_v_ + 视图名 UTF-8 字节的十六进制）
#   grovefs_control     ← 控制面（key/视图定义/放置表/审计）
sudo -u postgres psql -d grovefs -c '\dt grovefs_v_64656d6f.*'
#   node / ctrl / locks 三张表
```

> Two hard rules: ① running a `view create` without `--meta-store` against a PG backend only builds a useless local `<view>.db` — the governance commands must carry the same `--meta-store`; ② a view name longer than **25 bytes** is refused (PG's 63-character identifier limit, the hex encoding doubles it; roughly 8 CJK characters).

#### 2.3.4 Authorization: the same API key system, landing in the PG control plane

```text
# 与 2.2.3 同一套命令，寻址换 --meta-store；key 与审计进 grovefs_control，本地不落 api_keys.db
$G apikey --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs \
     create --label node2-rw --for mount --view team
$G apikey --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs \
     create --label node3-ro --for mount --view team --ro
$G apikey --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs list
$G apikey --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs calls     # 审计回读

# 服务端开门与 2.2.3 相同（meta/data 两道 --require-api-key；fail-closed：先铸 key 再上 flag）
# 客户端挂载命令与 SQLite 档逐字相同 —— 线协议不变，客户机无感
```

The advantage of the PG tier: with the same `--meta-store` you can govern from **any reachable node** (keys/definitions/audit are all in the shared database), no local files to sync to a standby; governance credentials can be minted as account keys with `--for admin --owner`, and with `meta-server --control-listen` you govern remotely from a management machine (without ever shipping the database password).

#### 2.3.5 The four view kinds: definitions into grovefs_control, the rest of the semantics unchanged

```bash
# node1 上：同一套 define/alias/fork/graft，寻址换 --meta-store
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs \
     define --name lens_docsonly --base team --rules docsonly.rules
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs alias --name bias_pub --real team
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs fork  --name lab --base team
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs graft --name lab --src team --map plan.tsv

# 验证：定义在库里（本地没有 .layout 文件）
sudo -u postgres psql -d grovefs -c "SELECT name, kind FROM grovefs_control.view_defs;"
# lens_docsonly | derived   bias_pub | alias   lab | fork

# 客户机：与 2.2.4 逐字相同 —— mount --view lens_docsonly 只读、bias_pub 全树可写、lab 结构可写内容 EROFS
# 改定义同样热生效（PG 看行的 xmin，≤2s 换形）
```

There is exactly one difference between the PG and SQLite tiers regarding the view family: the offline `gc` that scans this machine's `blocks/` in place is **refused** on the PG tier, use the governance form of 2.3.7 instead. The top-level `grovefs import` (zero-copy directory registration) works on both tiers — under PG a node writes into that view's schema while the bytes are still hardlinked into the executing machine's `--data-dir/blocks/`, so it runs on node1, which holds the data root, not on a client; only when the bytes are not local do you pour them in through the mount point (mount the view and `cp/rsync` directly). On the treedb tier the trees are in the engine and the definitions are local: the shape of `define`/`alias`/`fork` is unchanged (a fork's new tree is copied engine-side), while `graft` is refused in that tier — it looks for the source tree in local SQLite, so the command shape is the same but the capability surface differs verb by verb (see docs.en.md §14.9.2).

#### 2.3.6 Multi-instance scale-out and moving a view (when the connection count hits the ceiling)

Each active view occupies 12 PG connections (8 writers + 4 readers, `--engine-idle-secs 300` reclaims idle views' connections by default, capacity is counted as "recently active views"). Beyond that each process holds only one control-plane pool: one `meta-server` keeps **1** resident connection to the control database (shared by view definitions / keys / web accounts), and sharded placement opens at most 2 more on demand (only when a mount actually exists). When the active set still threatens `max_connections`, the scale-out answer is **a multi-instance registry + view placement**: put different views on different PG instances (a view's tree always lands on exactly one instance), capacity growing linearly with the instance count. Example: add **db2** (10.0.0.11, a PG of the same specification, max_connections=200) and move the hot view team1 there.

```bash
# ① db2 装好库与账号（同 2.3.1）；② node1 上写实例注册表（# 注释；每行两种写法之一：
#    URI 行 `名字 = postgres://…`，或字段行 `名字 | 主机[:端口] | 账号 | 口令 | 库名`）
sudo sh -c 'cat > /etc/grovefs/instances.conf' <<'EOF'
# 第一条 = 控制面（放置表/key/定义都落在这里）
main  = postgres://grove:pw@10.0.0.9:5432/grovefs
team1 | 10.0.0.11:5433 | grove | pw | grovefs
EOF
sudo chmod 600 /etc/grovefs/instances.conf

# ③ 重启 meta-server：--meta-store 换成 file: 注册表；启动横幅报实例清单
# meta-server: 2 PG instance(s) [main, team1] — control plane on 'main'

# ④ 此后新视图自动向新机器均衡（选放置数最少的实例）；也可显式钉住
$G view --meta-store file:/etc/grovefs/instances.conf create --view team1 --pg-instance team1

# ⑤ 已存在的视图要搬家？view move 四步切换（snapshot → build → flip → retire）
$G view --meta-store file:/etc/grovefs/instances.conf move --view team1 --pg-instance team1
# 快照导出（挂载仍在写也不撕裂）→ 目标建副本并按行数自验（不触碰放置）
# → 改写放置行（唯一原子切换点，失败 DROP 副本回滚）→ 退役源 schema
# → 挂载客户端无感，字节不动，下次 M_OPEN 即路由到新家
```

The essentials and the guards: `--keep-source` keeps the source as a rollback point (the reverse move reuses the copy idempotently, switching rows only once); moving a view that is mounted is refused (unmount first); alias/derived are refused (they do not own a tree); **a same-database fork may be moved but its base view does not follow** — after the move the fork and its base belong to two instances, so a subsequent `graft` of that pair is refused as cross-instance, think it through before moving; **a cross-database fork (`view fork --pg-instance`) cannot be moved at all** — moving the tree severs the ledger (the holding is recorded on the instance where the base view lives), and its base view is blocked by the dependency too (the holding would remain on an instance that the deletion path no longer consults). To land a new fork directly on db2: `view fork --name F --base alice --pg-instance team1` (the tree and the base view part ways, from then on all unlink/rename/link accounting goes back to the ledger on the instance holding the base view). Semantic invariants: `view list` merges across instances, `refs rebuild` recomputes per instance and sums (a cross-database fork counts only on the instance holding its ledger), and `gc` scans the cross-instance union. Adding machines to the set does not affect where an already placed view lives (the placement row decides). Every meta-server in the deployment and the CLI must use the same build that knows the placement table's `ledger_instance` column — a member that does not know the column records a fork's holding in the shard's own ledger, and the deletion path judges freed accordingly; before scaling down or rolling back, delete the cross-database forks first and then run `refs rebuild`. A placement row stores only the instance name: handle the references before renaming an entry in the registry (`ledger_home` errors out hard when a name is missing, never silently degrading). Cross-database fork ledger accounting pools connections per view (at most 4 idle sessions, visible in `pg_stat_activity` as `application_name='grovefs-ledger'`): per-blob accounting reuses the same session; a session idled out by a server restart or a disconnect is replaced on the next accounting call, and a release is never retried — when a reply is lost it prefers to leave the holding in place (clearable by `refs rebuild`) rather than risk releasing bytes that are still referenced.

#### 2.3.7 Operations and inspection (use psql, not sqlite3)

```bash
# 用量快数：du 的 PG 形态（字节来源仍是 data-server）
$G du --view team --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs \
     --data-servers 10.0.0.5:50100 --total

# 孤儿对象回收（PG 档）：meta-server 开治理口，gc 经治理面跨实例并集扫描
# meta-server 启动参数加: --control-listen 0.0.0.0:50130
$G gc --control-server 10.0.0.5:50130 --data-servers 10.0.0.5:50100           # 审计
$G gc --control-server 10.0.0.5:50130 --data-servers 10.0.0.5:50100 --apply   # 应用
$G refs --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs rebuild       # 账本重算（逐实例求和；跨库 fork 只计账本所在实例）

# 巡检：schema 计数、连接占用、控制面放置表
sudo -u postgres psql -d grovefs -c "SELECT count(*) FROM information_schema.schemata WHERE schema_name LIKE 'grovefs_v_%';"
sudo -u postgres psql -d grovefs -c "SELECT count(*), state FROM pg_stat_activity GROUP BY state;"
# 巡检：树与账本分家的 fork（ledger_instance 非空 = 树在 instance、账本在 ledger_instance）
sudo -u postgres psql -d grovefs -c "SELECT view, instance AS tree_home, ledger_instance AS ledger_home FROM grovefs_control.view_placement WHERE ledger_instance IS NOT NULL ORDER BY view;"
$G view --meta-store file:/etc/grovefs/instances.conf list

# 备份与恢复：元数据随 pg_dump 迁移，本地只需另拷 blocks/
sudo -u postgres pg_dump -Fc grovefs > grovefs-$(date +%F).dump
sudo -u postgres pg_restore -d grovefs --clean grovefs-2026-11-16.dump
# 多实例部署逐实例各做一份；控制面实例那份同时覆盖放置表与控制面；跨库 fork 的树随它所在分片那份
# 高可用/PITR 交给 PG 自身（流复制）；--meta-store 与自研 HA 参数互斥，启动即 fail-fast

# 删基视图：一条命令（销账 + DROP SCHEMA 在同一事务，PG 的 DDL 是事务性的，无中间态）
$G view --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs rm --name team --base --data-dir /data/cluster
```

> Acceptance: once the first mount is up, `\dn` shows an extra `grovefs_v_<hex>`; `ls /data/cluster/meta` contains **no** `team.db` (the authoritative tree is in PG, not in a file); the client's read/write acceptance is word-for-word the same as in 2.2.

### 2.4 The web console · accounts, base-view grants and reverse-proxy TLS

**Example environment**: the SQLite deployment of 2.2 (node1 = 10.0.0.5 holding the disks, data `50100` / meta `50110`), with one port left for the governance plane `50130`; the console gateway and nginx both sit on node1, the gateway listening only on `127.0.0.1:8787`; the operator gets in over HTTPS from their own workstation. **The PG tier (2.3) copies this byte for byte** — accounts and grants only change where they are stored (tables in the control database instead of the SQLite tier's `meta/_control/web_accounts.db`; the treedb tier takes the same road as SQLite), the command shape and the page capabilities being identical.

The console is **its own subcommand** `grovefs web`, not another web entry point bolted onto meta-server: it is an HTTP gateway in front of the governance port, storing no accounts, no views and no audit itself, and therefore adding no second permission evaluation either — "which tree may this account touch" is still decided in exactly one place, server-side. A login grants no capability, it only **restricts and attributes** capabilities: a session may act as one account only, and every call lands in the audit log as `account@ip`.

#### 2.4.1 The one-time setup (node1, root)

The first administrator **can only be placed by the process that holds the storage**: the two flags hang on `meta-server` and take effect only while the account table is empty, so a restart whose unit file re-reads the same flags is idempotent, while changing to a different `--admin-user` refuses to start rather than quietly adding a second administrator. The password comes only through `--admin-password-file`, there is no `--admin-password` (argv is visible to every process on the machine and lands in shell history; the policy: at least 10 characters and never equal to the account name). The account table lives on whichever side holds the storage, and its location in the three tiers mirrors the definitions and keys: on the SQLite and treedb tiers it is `<meta-dir>/meta/_control/web_accounts.db` (accounts and grants being two tables in that same database), on the PG tier the two tables `grovefs_control.web_accounts` / `web_grants`. Once seeded, creating ordinary accounts and assigning base-view grants move to the administrator (the **Accounts** page below or the `web account create` / `grant add` verbs), and the install-time flags no longer participate.

```bash
sudo install -d -m 700 /etc/grovefs
# ① 安装期管理员的口令（只在表空时被读一次；事后改这个文件不会改任何口令）
sudo sh -c 'umask 077; printf "%s\n" "RootOps-pw-2026" > /etc/grovefs/web-owner.pw'
# ② 网关要一把 admin scope 的账号密钥（§2.2.3 那套 apikey，回显一次且事后可读回）
sudo sh -c 'umask 077' ; $G apikey --meta-dir /data/cluster create --label web-console --for admin --owner rootops
sudo sh -c 'umask 077; printf "%s\n" "刚打出来的 id:secret" > /etc/grovefs/control.key'
# ③ meta-server 的 ExecStart 追加三面 flag（治理口 + 安装期管理员）：
#    --control-listen 127.0.0.1:50130 --admin-user rootops --admin-password-file /etc/grovefs/web-owner.pw
sudo systemctl restart grovefs-meta
# 横幅多出两行：created the first web account 'rootops' (role admin) from the install-time flags …
# 与  web console sign-ins are verified HERE (`grovefs web --control-server 127.0.0.1:50130`) …
```

#### 2.4.2 The third service and reverse-proxy TLS

The gateway speaks **plain HTTP** only, so it binds loopback by default; binding a routable address refuses to start outright. TLS termination is left to a front reverse proxy, and the gateway then needs `--use-x-forwarded-for`, otherwise the IPs in the login rate limiter and in the audit log are all the proxy's own.

```bash
# /etc/systemd/system/grove-web.service
[Unit]
Description=GroveFS management console
After=grovefs-meta.service
Requires=grovefs-meta.service
[Service]
ExecStart=/usr/local/bin/grovefs web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key --listen 127.0.0.1:8787 --use-x-forwarded-for
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

```text
# /etc/nginx/sites-available/grovefs-console —— TLS 在这里终止
server {
    listen 443 ssl http2;
    server_name gfs-console.internal;
    ssl_certificate     /etc/letsencrypt/live/gfs-console.internal/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/gfs-console.internal/privkey.pem;
    add_header Strict-Transport-Security "max-age=31536000" always;
    location / {
        proxy_pass http://127.0.0.1:8787;
        proxy_set_header Host $host;                    # 别改写它：网关校 Origin 的主机部分 == Host
        proxy_set_header X-Forwarded-For $remote_addr;  # 于是限速与审计里是真实客户端
    }
}
server { listen 80; server_name gfs-console.internal; return 301 https://$host$request_uri; }
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now grove-web nginx
# 只对内网开 443；8787 与 50130 不对外（开了 --use-x-forwarded-for 就要确保只有反代能连 8787）
# 没反代也不想开端口时，一条 SSH 隧道就够：ssh -L 8787:127.0.0.1:8787 node1
```

#### 2.4.3 Creating accounts, assigning base views, revoking grants (headless and page are equivalent)

Creating an account only gives a person an identity, `grant add` is what assigns ground; the object of a grant is a **base view** — from then on every fork newly grown under that tree, every alias changed, every lens added and every key bound to those names falls inside the scope automatically, no per-name additions needed. The commands below run on the disk-holding host; given `--control-server` + `--api-key-file` they run anywhere (§2.2.3).

```text
$G web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key \
   account create --account bob --password-file ./bob.pw
# web account created: bob
#   role:  user
#   bases: none — it can sign in and govern nothing yet
$G web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key \
   grant add --account bob --base team
# bob now governs 'team' and everything derived from it, as granted by rootops.
# That covers its forks, aliases and lenses, and the keys bound to any of those names.
$G web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key account list
$G web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key grant list

# 撤权不必等会话过期：服务端每请求重读主体，下一个调用就撞墙
$G web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key \
   grant rm --account bob --base team
# bob no longer governs 'team'.

# 停人用 disable（可逆、授权原样保留），删号用 account rm
# ⚠ account rm 不撤销该号铸过的 api key——否则一个删号会静默停掉一个在跑的生产挂载
$G web --control-server 127.0.0.1:50130 --api-key-file /etc/grovefs/control.key account disable --account bob
```

**The audit ledger's retention window is the thing a deployment must decide for itself**: every console click, every governance call and every mount handshake writes a row into the control-plane database (`grovefs_control.mcp_calls` on the PG tier, `meta/_control/api_keys.db` on the SQLite tier), and a server with the control port open **carries a 90d window by default** (only saying `--audit-retention never` out loud keeps everything). Two roads: append `--audit-retention 365d` to `meta-server` (it must be given together with `--control-listen`; a background pass sweeps at window/24 (5min..1h), doing one sweep at startup before sleeping), or treat it as routine inspection — first count how many rows would go with `$G apikey --control-server 127.0.0.1:50130 --api-key "$(cat /etc/grovefs/control.key)" purge --before 365d --dry-run`, and drop the `--dry-run` only after confirming. The console's **Audit** page carries a retention-window panel: a superuser can change the retention period right there (`audit.retention.set`, no restart) and trigger an immediate sweep in one click (preview with `--dry-run` first, then run) — both verbs are SUPERUSER-gated, an ordinary account recorded in that table never sees these controls, and trimming history stays restricted to the deployment's highest privilege; how large the table has grown is stated outright in the sentence at the top of the panel.

> **Four things that are easy to get wrong**: ① **demoting or deleting the only active admin is refused** — create a second admin and verify you can log in with it before touching the first; ② `account passwd` does not kick out open sessions (those live in the gateway's session table), to stop a person immediately use `disable`; ③ a password only enters through `--password-file` / `--password-stdin`, the two are mutually exclusive and there is no `--password`; ④ the verbs reachable from the page are a hard-coded allowlist (listed entry by entry in `src/web.rs::ALLOWED_OPS`, the count not copied into prose), and `gc.scan`, `gc.apply`, `refs.rebuild`, `view.rm_base`, `fork.graft` do not pass the routes, they stay in the CLI — their dry-run reports and step-by-step confirmations are part of the call, so to run them go back to §2.2.6 / §2.3.7.

> Acceptance: opening `https://gfs-console.internal/` in a browser shows a login page; logging in as `rootops` → the overview page arranges the eight deployment figures into statistic cards **four per row, two rows** (the expired-keys card turns amber when non-zero), and the "this deployment" fact table below reports backend + describe line, metadata root, server role, namespace (base views/definitions split apart), credentials (live/expired split), the account count and the activity volume; logging in as `bob` → the views page lists `team` only, and selecting a base view adds its **lineage panel** on the right (its aliases/lenses/forks and the child names layer by layer down), they can create a fork, mint a `mount` key for their own tree on the keys page and edit its note and expiry in place, while the Accounts page is left with only "change your own password"; deliberately mistyping the password five times → the sixth answers `429` with a `retryAfter`; every row of the audit page carries `account=<person>@<ip>`, searchable along five dimensions: time window, plane, event type, outcome and keyword. The five pages share **one design system** (a type scale and spacing tokens, card-based panels, drawers and collapsible details), all copy going through the dictionary with one-click Chinese/English switching; the key column on the keys page is the head/tail fingerprint from the database rather than the plaintext, and that trade-off is stated on the page itself; reading a copy of some key back succeeds only for its owner (or a superuser) and is refused across accounts. Where the deployment is a PG multi-instance registry, the "new base view" form on the views page offers a **target instance dropdown** (the list coming from `store.info`'s `pgInstances`, the default "auto" naming the currently least-loaded instance), and that row is not shown for a single instance or a non-PG tier; on the PG tier the overview page additionally lists the **instance ledger** (views placed per instance, the control-plane marker and the hashed-route stock), which together with the anchor row renamed "local anchor (--meta-dir)" on non-PG tiers says where the trees actually live in the same sentence as the banner; the end-to-end assertions are in the `web` suite (201 assertions).

End of the page · [Back to part one ↑](#part-one-·-the-three-deployment-methods)

**GroveFS deployment and command walkthrough** · every command in this document is taken from the repository's measured semantics; the fuller semantic boundaries, performance knobs and honest caveats are in the main manual, [docs.en.md](docs.en.md), and in USAGE.en.md. The three deployments share one binary, built with: `cargo build --release` (the Rust toolchain only, no libfuse development package needed).

