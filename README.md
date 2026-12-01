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

[English](README.en.md) · [使用手册](USAGE.md) · [部署指南](docs/deploy.html) · [更新记录](CHANGELOG.md) · [贡献指南](CONTRIBUTING.md) · [Releases](https://github.com/TechWander/GroveFS/releases)

> **给 AI Agent 和多租户应用一棵真正隔离、可以像本地目录一样使用的文件系统。**

GroveFS 是一个用户视图分布式文件系统：文件字节由 data-server 统一管理，每个用户或 Agent 通过自己的 API key 挂载一棵独立目录树。上层应用继续使用熟悉的 POSIX 调用，无需改造代码，也不必依赖 NFS。元数据可选用内嵌 SQLite、PostgreSQL，或实验性的 treedb 后端；同一套二进制可以从单机开发平滑扩展到多机部署。

```text
$ grovefs mount --view team --mountpoint /mnt/team --manager 10.0.0.5:50055 \
    --deployment prod --roster-key-file /etc/grovefs/roster.key
$ ls /mnt/team
docs  datasets  workspace
$ cat /mnt/team/docs/readme.txt
hello from GroveFS
```

<!-- 发布素材待就位：assets/grovefs-demo.gif。就位后可在首屏展示真实录制的 mount → ls → cat 演示；当前使用可运行的终端流程占位，避免坏链。 -->

## 为什么选择 GroveFS

- **单机即用，多机不改码**：manager、meta-server、data-server 可以同机运行，也可以拆到多台机器；客户端始终使用同一条 `grovefs mount`。
- **用户视图隔离**：每个基视图是一棵独立目录树；API key 还能绑定视图、只读权限、归属、备注和 TTL。
- **FUSE 对上层透明**：现有 shell、Python、构建工具和 Agent 运行时继续使用 `open`、`read`、`rename`、`flock` 等 POSIX 语义。
- **一份数据，多种形状**：派生视图提供只读透镜，别名隐藏真实存储名，fork 共享字节但拥有独立结构，挂载级 layout 还能按客户端裁剪目录。
- **运维能力完整**：独立 Web 管理台、审计日志、跨客户端失效推送、分布式锁、SQLite 主备 HA、多 meta-server 分片和 PostgreSQL 连接池弹性。
- **Agent 原生入口**：MCP 以 stdio JSON-RPC 暴露 10 个视图治理工具，让 Agent 在不接触数据库的前提下管理视图。

## 适用场景

- **AI Agent 沙箱**：为每个任务或租户发放独立视图和可撤销 key，Agent 像操作本地目录一样读写数据。
- **多租户存储**：把共享字节、权限边界和目录呈现分开，适合构建团队空间、项目存储和按用户隔离的网盘后端。
- **个人云盘与自建存储**：通过 FUSE 挂载现有设备，用 Web 管理台完成密钥、授权和审计。
- **传统工具链接入**：让备份、索引、数据分析和构建脚本继续使用标准文件 API。

## 架构一图读懂

### 进程边界与示例端口

下列端口是本文统一使用的**示例端口**，命令中均显式指定；它们不是不可更改的协议常量。

| 进程 | 核心职责 | 是否在文件 IO 路径上 | 示例端口 |
| --- | --- | --- | --- |
| `manager` | 声明部署拓扑、接收节点注册、签发签名 roster | 否，仅挂载引导 | `50055` |
| `meta-server` | 权威目录树、inode、锁、视图定义、密钥、审计 | 是，元数据 RPC | 挂载面 `50110`；可选控制面 `50111` |
| `data-server` | 文件字节、对象块、条带成员 | 是，数据 RPC | `50100` |
| `mount` | FUSE 客户端；解析 roster 后直连 meta/data | 是，客户端进程 | 无监听端口 |
| `web` | 独立 HTTP 管理台；转发治理请求到 meta-server 控制面 | 否 | `8787` |
| PostgreSQL | 可选的元数据与控制面后端 | 不适用 | `5432` |

roster 是 manager 签发的部署成员清单，包含 meta/data 地址、epoch 和有效期；客户端使用 roster key 验签。

架构图使用仓库内 SVG，不依赖 Mermaid 运行时；GitHub、Gitee 与常见 IDE 预览均可显示。

![挂载引导流程：客户端向 manager 请求签名 roster，再直连 meta-server 与 data-server](assets/mount-bootstrap.svg)

关键点：manager 只参与挂载引导，不代理文件读写；已经建立的挂载不会因 manager 重启或宕机而中断，但新挂载会 fail-closed。

<!-- 架构图已使用仓库内 SVG；如需品牌化，可直接替换同名文件。 -->

### 单机开发拓扑

单机档仍然是四个独立进程：manager 只负责挂载引导，meta-server 管理权威元数据，data-server 管理字节，mount 通过 FUSE 向应用呈现目录树。

<!-- 架构图已使用仓库内 SVG；如需品牌化，可直接替换同名文件。 -->

![单机开发拓扑：manager、meta-server、data-server 与 mount 四个进程运行在同一台 Linux 主机](assets/topology-single-host.svg)

### 元数据部署形态

前三种形态回答“一个 meta-server 的视图树与控制面分别落在哪里”；形态 4–6 是多 meta-server 分片的三个后端变体。形态 5 和形态 6 是形态 4 的后端变体，三者共同点是“多 meta-server + 分片”。六种形态共享同一套客户端协议与挂载命令，差异只在服务端拓扑、树后端和控制面落点。

| # | 形态 | 视图树落点 | 控制面落点 | 证据 / 状态 | 图示重点 |
| --- | --- | --- | --- | --- | --- |
| 1 | SQLite 单机/分布式 | 各 meta-server 本地 `<meta-dir>/meta/<view>/<view>.db` | 同一 `<meta-dir>/meta/_control/` 三件套，与视图树并列 | 源码横幅 `one db file per view under <base>/meta/`；快速上手实测 | 单机或少量进程同机，SQLite 文件并列 |
| 2 | PG 单 meta-server | PostgreSQL；每视图一个 `grovefs_v_<hex>` schema | 同一个 PG 实例的 `grovefs_control`（基础 6 表） | 源码横幅 `one schema per view in PostgreSQL; <base> holds no trees` | 一个 meta-server 连一个 PG；树与控制面同库 |
| 3 | treedb 单 meta-server | treedb 引擎；`--meta-store treedb://host:port` | 本地 SQLite `<meta-dir>/meta/_control/`；`.layout` 定义也留本地 | 实验性；`StoreKind::Treedb.control_uri()` 返回 `None`；状态行 `treedb serves trees, not accounts` | 树在引擎，控制面在本地 |
| 4 | 多 meta-server 分片（SQLite 后端） | 各 meta-server 各自本地 SQLite | 必须共享 PostgreSQL `grovefs_control`；`meta_placement` 决定 home | ADR-0006 + `tests/shard_routing.rs` e2e；实读 `meta_placement` | 多 meta-server + 共享 PG + 放置表 |
| 5 | 多 meta-server 分片（PG 后端） | 同一个 PG 实例内的不同 per-view schema | 同一个 PG 实例的 `grovefs_control`；`meta_placement` 决定 home | ADR-0006 + `tests/shard_routing.rs` e2e；`--shard-ring` 指向同一 URI | 多 meta-server 按 home 行服务；树与控制面同库 |
| 6 | 多 meta-server 分片（treedb 后端） | 多台 treedb 引擎；逗号列表 `--meta-store treedb://a,b,...` | 必须共享 PostgreSQL `grovefs_control`；不能各用本地 SQLite | 实验性/文档推导：ADR-0004 + ADR-0006 组合；未声称专项 e2e | 多 meta-server + 共享 PG + treedb 引擎池 |

PG 基础控制面的 6 张表是 `api_keys`、`mcp_calls`、`view_defs`、`web_accounts`、`web_grants`、`view_placement`；启用多 meta-server 分片后，再增加 `meta_placement`。`view_placement` 记录 PG 视图树落在哪台 PG 实例，`meta_placement` 记录哪个 meta-server 进程服务该视图；两者回答不同问题。

> **形态 6 的事实边界。** “多 meta-server + treedb + 各自本地 SQLite 控制面”不是当前支持形状。`--shard-ring` 要求所有实例读取同一张 PostgreSQL 放置表，因此 treedb 分片也必须额外提供 `--control-plane postgres://…`；treedb 只改变视图树落点，不改变控制面约束。

> **`grovefs mcp` 对六形态的覆盖。** 形态 1、2、3、5、6 均可对称用 `grovefs mcp`（分别落进 `FileControlStore`/`PgControlStore`/`TreedbControlStore`；形态 6 的 treedb 引擎树 + 共享 PG 控制面由 `TreedbControlStore` 加 `--control-plane postgres://…` 折叠——定义面走共享 PG、树面走引擎，与 `meta-server --control-plane` 同语义）。形态 4——树摊在各节点本地 SQLite、必须靠 `--shard-ring` 跨进程路由才看得全——改用 `grovefs mcp --control-server host:port --api-key …` 挂到任一台 ring 成员的控制口，十工具里九个经服务端治理整环，只有要在本机开树的 `list_view_tree` 回落到 mount/du。逐形态启动式、PG 跨实例并集读树与 treedb 引擎多实例 vs 分片环的边界见 `docs/mcp_treedb.md` §6。

#### 形态 1：SQLite 单机/分布式

![形态 1：一个 meta-server 将视图 SQLite 文件与本地控制面文件并列存放](assets/topology-shape1-sqlite.svg)

树与控制面同在本机 SQLite，文件并列，零外部数据库。

#### 形态 2：PG 单 meta-server

![形态 2：一个 meta-server 将每视图 schema 与 grovefs_control 放在同一个 PostgreSQL 实例](assets/topology-shape2-postgres.svg)

一棵树一个 schema，控制面也在同一个 PG 实例。

#### 形态 3：treedb 单 meta-server

![形态 3：meta-server 将视图树写入 treedb 引擎，将控制面留在本地 SQLite](assets/topology-shape3-treedb.svg)

树在引擎，控制面在本地——两半物理分离。

#### 形态 4：多 meta-server 分片（SQLite 后端）

![形态 4：多个 meta-server 各持本地 SQLite 树，并共享 PostgreSQL meta_placement 控制面](assets/topology-shape4-sqlite-sharded.svg)

树各留本机，归属只认共享 PG 的一张放置表。

#### 形态 5：多 meta-server 分片（PG 后端）

![形态 5：多个 meta-server 连接同一个 PostgreSQL，按 meta_placement 行服务不同视图 schema](assets/topology-shape5-postgres-sharded.svg)

树与控制面同库，分片只改变谁服务哪个 schema。

#### 形态 6：多 meta-server 分片（treedb 后端）

![形态 6：多个 meta-server 共享 PostgreSQL 控制面，并将视图树分布在 treedb 引擎池](assets/topology-shape6-treedb-sharded.svg)

树在共享引擎池，路由与治理在共享 PG——控制面不能分藏。

#### treedb 治理边界与多实例放置

- **离线 CLI 边界**：`view`、`refs`、`gc`（以及 `du`）带 `--meta-store treedb://…` 会被当场拒绝；治理必须走 `meta-server` 的远程控制面，支持远程治理的子命令使用 `--control-server`，而不是让 CLI 直接驱动引擎。例外：`--features treedb` 构建下 `grovefs mcp` 直接吃这串 URI——定义与密钥留本地控制目录、树面问引擎，与 meta-server 同语义（详见 `docs/mcp_treedb.md`）。
- **新树放置**：逗号列表 `--meta-store treedb://a,b,...` 将新树放在“最闲的可写实例”。判据依次为可达且可写、树数最少、节点数最少、累计写 op 最少、serve set 顺序；名称哈希只在无法探测到可写引擎时兜底。
- **已有树解析**：已存在的树不再重新计算放置，而是逐台查询引擎 `ListViews`，以引擎侧清单为准。
- **证据边界**：treedb 单实例与多引擎放置有源码横幅和 ADR-0004 实测；多 meta-server × treedb 分片是 ADR-0004 与 ADR-0006 支持的组合，但本文不把它写成已有专项端到端实测。

## 5 分钟快速上手

### 环境要求

- Linux，具备可用的 FUSE：`/dev/fuse` 存在，非 root 用户通常需要 `fusermount` 或 `fusermount3`。
- Rust 稳定版工具链；SQLite 已 bundled，无需安装数据库或 `libfuse` 开发包。
- 三个空闲端口：manager `50055`、meta-server 挂载面 `50110`、data-server `50100`。

> 当前 [Releases](https://github.com/TechWander/GroveFS/releases) 尚未提供预编译资产，因此以下从源码构建。Gitee 用户可把克隆地址换成 `https://gitee.com/techwanderer/grovefs.git`。

### 第 1 步：构建并设置路径

```bash
git clone https://github.com/TechWander/GroveFS.git
cd GroveFS
cargo build --release

Y="$PWD/target/release/grovefs"
BASE="$HOME/.grovefs-demo"
MNT="$HOME/grovefs-demo"
mkdir -p "$BASE" "$MNT"
```

预期：构建最后出现 ``Finished `release` profile [optimized] target(s)``；`$Y` 指向可执行文件，`$BASE` 与 `$MNT` 已创建。

### 第 2 步：显式创建视图并启动 manager

挂载不会自动创建视图。先创建基视图，再声明拓扑并启动 manager；首次 `manager serve` 会生成 `join.key` 与 `roster.key`。

```bash
$Y view --meta-dir "$BASE" create --view alice

$Y --home "$BASE" manager define \
  --meta 127.0.0.1:50110 --data 127.0.0.1:50100

$Y --home "$BASE" manager serve --listen 127.0.0.1:50055 \
  >"$BASE/manager.log" 2>&1 &
MGR=$!

# 等待 manager 生成密钥并开始监听
for _ in $(seq 1 50); do
  [ -f "$BASE/manager/join.key" ] && grep -q 'manager listening' "$BASE/manager.log" && break
  sleep 0.1
done
grep 'manager listening' "$BASE/manager.log"
```

预期输出：

```text
+ created BASE view 'alice' at .../meta/alice/alice.db
+ deployment 'default' declared in .../manager/deployments.json
```

`manager.log` 应包含：

```text
manager listening on 127.0.0.1:50055 (host-readable state .../manager/deployments.json)
manager: deployment 'default' (epoch 1) — meta [127.0.0.1:50110] data [127.0.0.1:50100]
```

### 第 3 步：启动 meta-server 与 data-server

两个服务都通过 `--register-with` 向 manager 注册；`--advertise-addr` 必须与 `manager define` 中声明的地址一致。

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

`meta.log` 与 `data.log` 应分别包含：

```text
meta-server listening on 127.0.0.1:50110 (base ..., role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
data-server listening on 127.0.0.1:50100 (host ..., 1 data root, ...)
```

### 第 4 步：确认注册状态

```bash
sleep 2
$Y manager status --server 127.0.0.1:50055 \
  --join-key-file "$BASE/manager/join.key"
```

预期：JSON 中 `default` 部署的 meta 与 data 节点都出现 `"registered": true`。若为 `false`，先检查服务日志、`--advertise-addr` 和 `--deployment` 是否与声明一致。

### 第 5 步：挂载并用 POSIX 命令验证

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

预期输出：

```text
+ manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for 300s more)
+ mounted view 'alice' at .../grovefs-demo
hello.txt
hello from GroveFS
hello from GroveFS
```

### 第 6 步：卸载并停止演示服务

```bash
$Y umount --mountpoint "$MNT"
kill "$META" "$DATA" "$MGR" 2>/dev/null || true
```

这只是回环地址上的无认证演示。对外开放前，请启用服务端 token 或 API key，并把管理台与数据面限制在受信网络内。

## 功能全景

| 能力 | 说明 |
| --- | --- |
| FUSE 挂载 | 通过 manager 签发的 roster 连接 meta-server 与 data-server，挂载后直接使用 POSIX 文件 API。 |
| 四种视图 | `base` 是可写物理树；`derived` 是只读透镜；`alias` 是可写公开名；`fork` 是结构可写、内容只读的共享字节树。 |
| 密钥与授权 | 铸造、列出、读取、轮换、撤销 key；支持视图绑定、只读切换、归属、备注、TTL，以及 Web 账号到基视图的授权。 |
| 审计与可观测性 | 记录 key、MCP 和远程治理调用；支持保留策略、调用审计、容量统计和视图状态检查。 |
| Web 管理台 | 独立 `grovefs web` 进程，五个核心管理页：总览、视图、密钥、账号与授权、审计；当前版本另有存储页。 |
| 远程治理 | `meta-server --control-listen` 暴露管理面；运维人员使用 admin key 操作远端部署，无需接触数据库密码。 |
| 多后端 | SQLite 零外部依赖；PostgreSQL 每视图一个 schema；treedb 为实验性独立引擎后端。 |
| 高可用 | SQLite 支持 primary/standby、同步或异步复制以及 witness 仲裁；PostgreSQL 的元数据 HA、备份与 PITR 交给 PostgreSQL，data-server 字节仍需独立备份。 |
| 分片与条带 | 多 meta-server 通过共享控制面和放置表分片；多 data-server 默认按 16 MiB 条带存储。两者是正交维度。 |
| 连接池弹性 | PostgreSQL 每视图支持读写连接池、预热下限、突发上限和空闲回收；空闲视图引擎可自动驱逐。 |
| 数据工具 | 零拷贝 import、`du` 容量统计、离线 GC、`refs rebuild`、`view stats`、`view export`/`import`、目录分页和 READDIRPLUS。 |
| 一致性与锁 | 默认跨客户端失效推送、`flock`/`fcntl` advisory lock；需要零 TTL 和绕过页缓存时使用 `mount --no-cache`。 |
| CLI 与 MCP | CLI 覆盖服务、挂载、视图、密钥、审计和数据工具；MCP 通过 stdio 暴露 10 个控制面工具，不挂载文件系统。 |

## Web 管理台

`grovefs web` 是独立进程，也是 `meta-server --control-listen` 控制面前的 HTTP 网关。它内嵌单页应用，提供总览、视图、密钥、账号与授权、审计五个核心管理页；当前版本另有“存储”页，用于查看存储引擎与容量状态。

web 进程不替代 meta-server，也不直接持有数据库凭据。它持一把 `admin` scope 的控制面 key，把浏览器会话翻译为控制面可识别的 `account` / `ip`；meta-server 每次请求重读账号并执行治理 ACL。web 只做会话、CSRF、路由和能力减法，不复制治理 ACL；`gc.scan`、`gc.apply`、`refs.rebuild`、`view.rm_base`、`fork.graft` 等操作仍留在 CLI。

### 请求链路

![Web 管理台架构：浏览器通过 HTTP 访问独立 web 进程，web 调用 meta-server 控制面 API，再由 meta-server 读写 SQLite 或 PostgreSQL](assets/web-architecture.svg)

核心：浏览器只面向 web，治理 ACL 与数据库访问仍由 meta-server 控制。 / Core: browsers face only web; meta-server retains governance ACLs and database access.

### 启动与访问

先为 meta-server 增加 `--control-listen 127.0.0.1:50111`，再准备内容为 `<id>:<secret>` 的 `admin` scope key 文件。控制面端口是 `50111`，不是挂载面 `50110`。

```bash
grovefs web --control-server 127.0.0.1:50111 \
  --api-key-file /etc/grovefs/web-admin.key --listen 127.0.0.1:8787
```

预期关键输出：

```text
grovefs web: management console on http://127.0.0.1:8787/
  control plane : 127.0.0.1:50111 (backend sqlite)
  sign-in       : accounts of that server's web store; the first owner comes from its --admin-user flag
  sessions      : 8h idle window, 4 worker threads
```

默认只监听回环地址。启动时会先调用控制面 `info` 探测后端与凭据，失败则不绑定端口。需要远程访问时，请使用 SSH 隧道或带 TLS 的反向代理；不要直接把明文 HTTP 管理台暴露到公网。

### 界面示例

![Web 管理台总览页：展示树引擎、登录账号、基视图、定义、密钥和挂载会话等治理状态](assets/screenshots/web-overview.png)

核心：总览把部署、账号、视图与密钥状态集中在一页。 / Core: Overview consolidates deployment, account, view, and key state.

![Web 管理台审计页：展示保留策略、治理调用筛选条件和最近审计记录](assets/screenshots/web-audit.png)

核心：审计页集中查看保留策略、调用结果与失败记录。 / Core: Audit centralizes retention policy, call results, and failures.

### 主要操作场景

- **创建与检查视图**：创建基视图、派生视图、别名和 fork，并查看定义与挂载状态。
- **铸造与轮换密钥**：为账号或视图签发 key，设置只读、归属、备注和 TTL，并支持轮换与撤销。
- **管理账号与授权**：创建 Web 账号，把账号授权到基视图，并调整角色与权限。
- **查看审计日志**：按账号、key、操作、视图和结果筛选控制面调用，设置保留窗口。
- **观察存储状态**：在存储页查看树引擎、容量和部署后端信息。

### 与六形态的关系

Web 管理台不按元数据形态分支。它只连接一台已启用 `--control-listen` 的 meta-server；SQLite 单机、PG 单实例、treedb 单实例、多 meta-server 分片和共享 PG 控制面都经同一控制面协议读取状态。形态 4 下，把 web 的 `--control-server` 指向 ring 中任一成员的控制口，整环状态由该 meta-server 路由给出。

## MCP 智能体接口

`grovefs mcp` 是 MCP 客户端按需启动的 stdio 子进程，不是常驻服务，也不监听端口。它使用换行分隔的 JSON-RPC 2.0，默认协商 MCP `2025-06-18`，并兼容 `2025-03-26` 与 `2024-11-05`；常用方法面包括 `initialize`、`ping`、`tools/list`、`tools/call`，以及 resources、prompts、completion、logging 和通知。

MCP 固定暴露 10 个控制面工具，只操作视图定义与元数据，不挂载文件系统，也不读写对象字节。入口分两类：本地绑定用 `--meta-dir`、`--meta-store` 或 `--control-plane` 直接打开 SQLite、PostgreSQL 或 treedb 控制面；远程绑定用 `--control-server` 加 `--api-key` 把每个工具调用发到远端 meta-server 控制口，用于治理单进程无法直接看全的分片环。

### 六形态接入方式

| # | 形态 | MCP 启动式 | 绑定 store | 工具覆盖 |
| --- | --- | --- | --- | --- |
| 1 | SQLite 单机/同机多进程 | `mcp --meta-dir D` | `FileControlStore` | 10/10 |
| 2 | PG 单 meta-server | `mcp --meta-store postgres://…/db` | `PgControlStore` | 10/10 |
| 3 | treedb 单 meta-server | `mcp --meta-dir D --meta-store treedb://a[,b]` | `TreedbControlStore`：定义/密钥本地 SQLite，树在引擎 | 10/10 |
| 4 | 多 meta-server 分片（SQLite 树） | `mcp --control-server host:port --api-key ID:SECRET` | `RemoteControlStore`：请求发到 ring 成员控制口 | 9/10，`list_view_tree` 回落到 mount/du |
| 5 | 多 meta-server 分片（PG 后端） | `mcp --meta-store postgres://…/db` | `PgControlStore`：同一 PG schema 池，跨实例并集读树 | 10/10 |
| 6 | 多 meta-server 分片（treedb + 共享 PG） | `mcp --meta-dir D --meta-store treedb://a,b --control-plane postgres://…/db` | `TreedbControlStore`：定义/密钥走共享 PG，树在引擎 | 10/10 |

`--control-plane` 只与 treedb `--meta-store` 配合；`--control-server` 与本地 `--meta-dir` / `--meta-store` / `--control-plane` 互斥。远程模式下 `--api-key` 是 admin key，服务端自己写 MCP 审计，因此不能叠加 `--require-api-key`。

### 调用链路

![MCP 架构：AI 客户端启动 grovefs mcp 子进程，通过 stdin/stdout 交换 JSON-RPC，进程本地读写元数据后端，或经远程治理口访问远端服务端](assets/mcp-flow.svg)

核心：客户端拥有 MCP 子进程，工具调用最终复用 CLI 的库函数与元数据契约。 / Core: the client owns the MCP child process, whose tools reuse the CLI library contract and metadata store.

### 工具清单

以下名称与顺序和 `tools/list` 一致：

| # | Tool | 用途 | 必需参数 |
| --- | --- | --- | --- |
| 1 | `list_views` | 列出物理视图与治理定义 | 无 |
| 2 | `define_derived_view` | 创建或替换只读派生视图 | `name`, `base`, `rules` |
| 3 | `alias_view` | 创建或替换物理视图的纯别名 | `name`, `real` |
| 4 | `fork_view` | 从基视图创建独立元数据 fork | `name`, `base` |
| 5 | `graft_view` | 将筛选后的子树 graft 到目标视图 | `name`, `map` |
| 6 | `remove_view` | 删除派生、别名或 fork 定义 | `name` |
| 7 | `preview_rules` | 预检规则语法 | `rules` |
| 8 | `validate_definition` | 发布前执行完整 dry-run | `name`, `base`, `rules` |
| 9 | `list_view_tree` | 渲染挂载视角的目录列表 | 无 |
| 10 | `get_view` | 读取单个视图的完整定义 | `name` |

### 最小客户端配置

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

将 `/data/grovefs` 替换为控制面元数据目录，并确保客户端能找到 `grovefs` 可执行文件。

### 远程治理配置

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

把 `10.0.0.1:50111` 替换为 ring 中任一 meta-server 的 `--control-listen` 地址，把 `<id>:<secret>` 替换为 admin key。

### 一次工具调用

请求：

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_views","arguments":{}}}
```

空元数据目录上的响应：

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

治理拒绝通常放在 `result.isError` 中，并沿用 CLI 的拒绝文案；JSON-RPC `error` 层只描述协议错误。

### 与 CLI 的关系和鉴权

**一个契约、两个入口**：`grovefs mcp` 与 `grovefs view` 子命令共用 `grovefs::mcp` 库函数、参数校验和拒绝文案，因此 Agent 工具面不会与 CLI 治理语义漂移。

可用 `grovefs mcp --require-api-key` 开启可选鉴权门。客户端在 `initialize.params` 中传入 `apiKey: "<id>:<secret>"`，或由运维方在子进程环境中设置 `GROVEFS_MCP_API_KEY`。未鉴权时，`initialize` 与 `ping` 仍开放，`tools/list`、`tools/call` 等状态方法会被拒绝；每次工具调用都会落审计。

## 部署指南

三档部署共享同一套客户端协议和挂载命令，区别主要在服务端拓扑、元数据后端和运维方式。上面的六种元数据形态细分“树与控制面落在哪里”，与下面的三档运维选型正交。

### 部署选型建议

- 只在单机验证功能、CI 或开发调试：选择**单机开发**。
- 一台 meta-server 加多台 data-server，希望零数据库运维：选择 **SQLite 分布式**。
- 需要多 meta-server 分片、集中治理和数据库级 HA：选择 **PostgreSQL 生产**。

### 三档部署对比

| 维度 | 单机开发 | SQLite 分布式 | PostgreSQL 生产 |
| --- | --- | --- | --- |
| 典型拓扑 | 四进程同机 | manager + 单 meta-server + 多 data-server + 多客户端 | manager + 多 meta-server 分片 + 多 data-server 条带 + PostgreSQL |
| 元数据后端 | 内嵌 SQLite，每视图一个 DB 文件 | 内嵌 SQLite，每视图一个 DB 文件 | 每视图一个 schema；控制面在 `grovefs_control` |
| 控制面 | meta-server 本地文件 | meta-server 本地文件；可选 `--control-listen` 远程治理 | PostgreSQL 共享控制面 |
| 示例端口 | `50055` / `50110` / `50100`；可选控制面 `50111`、Web `8787` | `50055` / `50110` / `50100`；可选控制面 `50111`、Web `8787` | `50055` / `50110` / `50100`；PostgreSQL `5432`；可选控制面 `50111`、Web `8787` |
| HA 方案 | 无，适合开发测试 | GroveFS 原生 primary/standby、`--sync-repl`、`--witness` | PostgreSQL 流复制、备份与 PITR |
| 多 meta-server 分片 | 不适用 | 默认不支持；需额外引入共享 PostgreSQL 控制面 | `--shard-ring` / `--shard-id`，与 HA 正交 |
| 多 data-server 条带 | 可选，同机多进程 | 支持，成员需稳定且唯一 | 支持，成员需稳定且唯一 |
| 适用规模 | 单机开发、功能验证、CI | 小型内网、团队共享、简单运维 | 生产多租户、集中治理、多分片与数据库级 HA |
| 运维成本 | 最低 | 中等 | 最高 |

> **SQLite 分布式不是共享同一个 SQLite 文件。** 默认仍由一台 meta-server 持有权威树，多台客户端远程挂载；多台 data-server 只负责字节条带。需要多个 meta-server 分片时，使用 PostgreSQL 作为共享控制面。

### 单机开发

最快路径就是上面的快速上手：四个进程同机、回环地址、内嵌 SQLite，无需外部数据库。完整步骤见 [USAGE.md](USAGE.md) 或 [docs/deploy.html#s11](docs/deploy.html#s11)。

### Docker 镜像

仓库提供 [Dockerfile](Dockerfile)，可构建包含服务端与 CLI 的镜像：

```bash
docker build -t grovefs:local .
docker run grovefs:local --help
```

预期：`--help` 列出 `mount`、`manager`、`meta-server`、`data-server`、`view`、`web` 等子命令。镜像默认以非 root 用户运行；容器内 FUSE 挂载仍需宿主机提供 `/dev/fuse` 并授予相应设备权限。

### 分布式生产拓扑

下图以 PostgreSQL 生产档为例：manager 集中签发 roster；两台 meta-server 服务不同视图分片；两台 data-server 组成条带成员集；客户端拿到 roster 后直连 meta/data。

<!-- 架构图已使用仓库内 SVG；如需品牌化，可直接替换同名文件。 -->

![PostgreSQL 分布式生产拓扑：manager 集中引导，多 meta-server 分片，多 data-server 条带](assets/topology-distributed.svg)

分片与高可用是两件事：分片让不同 meta-server 服务不同视图；HA 让同一视图在主备之间切换。二者可以组合，但不能互相替代。

### SQLite 分布式命令示例

示例节点：

- `node0` `10.0.0.4`：manager。
- `node1` `10.0.0.5`：meta-server + data-server `member-id 0`。
- `node2` `10.0.0.8`：第二个 data-server `member-id 1`，用于条带。
- `node3` / `node4`：客户端。

所有存储节点和客户端应通过权限为 `600` 的 `/etc/grovefs/cluster.env` 或 systemd `EnvironmentFile` 注入同一个 `GROVEFS_TOKEN`；下面省略 `--token`，避免把口令放进 argv。在当前 shell 手动执行后续命令前，先运行 `set -a; . /etc/grovefs/cluster.env; set +a`；systemd 会自动完成注入。

环境文件内容：

```dotenv
GROVEFS_TOKEN=replace-with-a-long-random-value
```

下列服务命令按前台 `ExecStart` 形式展示；手动演练时请在独立终端运行每条服务命令，生产环境交由 systemd 托管。

#### node0：声明拓扑并启动 manager

```bash
grovefs --home /srv/mgr manager define --name prod \
  --meta 10.0.0.5:50110 \
  --data 10.0.0.5:50100,10.0.0.8:50100

grovefs --home /srv/mgr manager serve --listen 0.0.0.0:50055
```

预期关键输出：

```text
+ deployment 'prod' declared in .../manager/deployments.json
manager listening on 0.0.0.0:50055 (host-readable state .../manager/deployments.json)
```

首次启动后，把 `manager/join.key` 安全复制到每台存储节点，把 `manager/roster.key` 安全复制到客户端。客户端永远不需要 join key。

#### node1：创建视图并启动 meta/data 服务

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

预期关键输出：

```text
+ created BASE view 'team' at .../meta/team/team.db
meta-server listening on 0.0.0.0:50110 (base /data/cluster, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
data-server listening on 0.0.0.0:50100 (host ..., 1 data root, /data/cluster)
```

#### node2：启动第二个条带成员

```bash
grovefs data-server --data-dir /data/cluster-b --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.8:50100 --member-id 1 \
  --register-with 10.0.0.4:50055 --join-key-file /etc/grovefs/join.key \
  --deployment prod
```

`member-id` 必须在整个集群中唯一且稳定；客户端按身份而非地址顺序放置条带块。

#### 检查注册并挂载

```bash
# 在 node0（manager）检查注册
grovefs manager status --server 10.0.0.4:50055 \
  --join-key-file /srv/mgr/manager/join.key

# 在 node3/node4（客户端）挂载
grovefs mount --view team --mountpoint /mnt/team \
  --manager 10.0.0.4:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key
```

`manager status` 应显示三个节点均已注册（JSON 节选）：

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

挂载成功标志：

```text
+ manager 10.0.0.4:50055: deployment 'prod' epoch 1 resolved meta [10.0.0.5:50110] data [10.0.0.5:50100,10.0.0.8:50100] (signature verified, valid for 300s more)
+ mounted view 'team' at /mnt/team
```

> roster 携带的是**声明集**，不是健康子集。使用条带时必须把全部 data-server 写入 `manager define --data`；任一已声明成员未启动都会导致挂载失败，而不是静默跳过。

### PostgreSQL 生产命令示例

PostgreSQL 档只改变元数据与控制面的落点：每视图一个 schema，控制面位于 `grovefs_control`；data-server 的字节路径不变，客户端命令也与 SQLite 档一致。

#### db1：创建角色与数据库

```bash
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'CHANGE_ME';"
sudo -u postgres createdb -O grove grovefs
sudo -u postgres psql -d grovefs \
  -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"
```

把 `CHANGE_ME` 换成强口令；若口令包含 URL 保留字符，按 URL 规则编码。GroveFS 只需要 `CREATE` 与 `CONNECT`，不需要 superuser，也不需要预建业务表。

#### node1：通过环境变量提供后端与凭据

创建权限为 `600` 的 `/etc/grovefs/meta.env`：

```dotenv
GROVEFS_META_STORE=postgres://grove:CHANGE_ME@10.0.0.9:5432/grovefs
GROVEFS_TOKEN=replace-with-a-long-random-value
```

先在当前 shell 加载环境文件并创建视图：

```bash
set -a
. /etc/grovefs/meta.env
set +a
grovefs view create --view team
```

然后在独立终端或 systemd 中启动服务：

```bash
grovefs meta-server --listen 0.0.0.0:50110 \
  --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.4:50055 \
  --join-key-file /etc/grovefs/join.key --deployment prod

grovefs data-server --data-dir /data/cluster --listen 0.0.0.0:50100 \
  --advertise-addr 10.0.0.5:50100 --member-id 0 \
  --register-with 10.0.0.4:50055 --join-key-file /etc/grovefs/join.key \
  --deployment prod
```

预期关键输出：

```text
+ created BASE view 'team' (schema grovefs_v_<hex>) on instance 'pg1'
meta-server listening on 0.0.0.0:50110 (base ..., role Primary)
meta-server: metadata backend postgres — one schema per view in PostgreSQL; <base> holds no trees
```

客户端仍使用同一条挂载命令：

```bash
grovefs mount --view team --mountpoint /mnt/team \
  --manager 10.0.0.4:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key
```

注意事项：

- PostgreSQL 下视图名不得超过 25 字节。
- PostgreSQL 备份覆盖元数据与控制面；data-server 的 `blocks/` 字节仍需单独备份与恢复。
- GroveFS 原生 `--role` / `--peer` / `--witness` 与 PostgreSQL 后端互斥；HA、备份和 PITR 交给 PostgreSQL。
- 多 meta-server 分片使用共享 PostgreSQL 控制面、`--shard-ring` 和 `--shard-id`；客户端不需要任何分片参数。完整示例见 [docs/deploy.html#s15](docs/deploy.html#s15)。
- 连接串和 token 不要写进命令行或提交进仓库；使用权限受限的环境文件或 secret manager。

### 生产环境检查清单

- 所有节点使用同一版本的 GroveFS 二进制。
- `manager define` 中的地址与各节点 `--advertise-addr` 完全一致。
- `--data` 列出完整条带成员集，每个 `member-id` 唯一且稳定。
- `join.key` 只分发给存储节点；`roster.key` 分发给客户端；两者都按 `0600` 或更严格权限保护。
- 启用 token 或 API key；管理面与数据面仅对受信网段开放。
- 用 systemd 托管服务，设置 `Restart=on-failure` 和合理的 `LimitNOFILE`。
- SQLite HA 部署配置 `--witness` 第三方仲裁；使用多个 witness 时选奇数个，避免偶数票无法形成稳定多数派。PostgreSQL HA 使用数据库自身的复制与恢复机制。

### 常见问题与排障

| 症状 | 优先检查 |
| --- | --- |
| 架构图提示富文本渲染失败 | 本文已改用仓库内 SVG；若仍出现，确认 Markdown 预览器允许加载本地图片，或直接打开 `assets/*.svg`。 |
| mount 提示 roster 签名验证失败 | `--roster-key-file` 必须对应签发 roster 的 manager；重新安全分发 `roster.key`。 |
| mount 提示连接拒绝或超时 | 用 `manager status` 确认节点 `registered: true`，并核对 `--advertise-addr` 与 `manager define` 完全一致。 |
| 条带挂载失败，但部分 data-server 正常 | roster 是声明集；启动 `manager define --data` 中列出的全部成员，或从声明中移除退役成员。 |
| FUSE 报权限错误 | 检查 `/dev/fuse`、`fusermount`/`fusermount3` 和挂载点权限。 |
| PostgreSQL 视图创建失败 | 检查视图名不超过 25 字节、数据库角色具备 `CREATE`/`CONNECT`，且 `GROVEFS_META_STORE` 已加载。 |

## 使用示例

### 挂载视图

```bash
# 读写挂载
grovefs mount --view team --mountpoint /mnt/team \
  --manager 10.0.0.5:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key

# 只读挂载
grovefs mount --view team --mountpoint /mnt/team-ro \
  --manager 10.0.0.5:50055 --deployment prod \
  --roster-key-file /etc/grovefs/roster.key --ro

# 卸载
grovefs umount --mountpoint /mnt/team
```

manager 只在挂载引导时参与，不在数据 IO 路径上；manager 宕机不会影响已经建立的挂载。

### 使用标准文件命令

```bash
ls /mnt/team
cat /mnt/team/docs/readme.txt
mkdir -p /mnt/team/workspace/demo
mv /mnt/team/workspace/demo /mnt/team/workspace/renamed
flock -x /mnt/team/workspace.lock -c 'echo locked'
```

GroveFS 没有名为 `gfs` 的文件命令封装；挂载后直接使用系统自带的 `ls`、`cat`、`mv`、`flock` 等工具。

默认跨客户端失效推送会让另一挂载中的新建、删除、重命名和追加及时可见；需要零 TTL、绕过页缓存的严格模式时，在挂载命令中加入 `--no-cache`。

### 铸造、轮换和撤销 API key

```bash
# 为 team 视图铸造一把只能挂载的 key；明文只打印一次
grovefs apikey --meta-dir /data/cluster create \
  --label team-mount --for mount --view team --ro

# 查看 key 元数据，不显示 secret
grovefs apikey --meta-dir /data/cluster list --view team

# 轮换：保留 id、标签、scope、视图绑定和审计历史，只替换 secret
read -r -p "Key id: " KEY_ID
grovefs apikey --meta-dir /data/cluster rotate --id "$KEY_ID"

# 撤销：保留审计归属，但拒绝后续认证
grovefs apikey --meta-dir /data/cluster revoke --id "$KEY_ID"
```

服务端启用 `--require-api-key` 后，客户端用 `mount --api-key "$KEY"` 传入 `<id>:<secret>`。轮换后的旧 secret 在下次握手失效；已建立会话会在 1 秒复验窗口内被撤销切断。

### 启动 Web 管理台

先为 `meta-server` 配置控制面监听，再启动独立 HTTP 网关。控制面端口是 `50111`，不是挂载面 `50110`。

```bash
# meta-server 启动命令追加：
#   --control-listen 127.0.0.1:50111

grovefs web --control-server 127.0.0.1:50111 \
  --api-key-file /etc/grovefs/web-admin.key --listen 127.0.0.1:8787
```

预期：

```text
grovefs web: management console on http://127.0.0.1:8787/
  control plane : 127.0.0.1:50111 (backend sqlite)
```

默认只监听回环地址。需要远程访问时，请使用 SSH 隧道或带 TLS 的反向代理；不要把明文 HTTP 管理台直接暴露到公网。

### 远程运维与可观测性

以下命令不经过 FUSE，可直接核对拓扑、容量、孤儿对象和视图状态。`ADMIN_KEY` 是具备 `admin` scope 的 `<id>:<secret>`；`gc` 默认只扫描，不删除对象。

```bash
# 查看已注册节点与 roster 状态
grovefs manager status --server 10.0.0.5:50055 \
  --join-key-file /srv/mgr/manager/join.key

# 直接统计视图树与字节；条带存储需列出全部 data-server
grovefs du --meta-server 10.0.0.5:50110 --view team \
  --data-servers 10.0.0.5:50100,10.0.0.8:50100

# 通过控制面扫描孤儿对象，并以 JSON 输出
grovefs gc --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" --data-servers 10.0.0.5:50100,10.0.0.8:50100 \
  --older-than 1h --json

# 重建引用账本，查看会话与驻留状态
grovefs refs --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" rebuild
grovefs view --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" \
  stats --view team --json

# 离线导出元数据树；真实字节需单独迁移
grovefs view --meta-dir /data/cluster export --view team --out team.jsonl
```

## 当前开发版聚焦

当前源码版本为 **Cargo 0.1.0**，master 重点能力包括：manager 统一挂载引导、五页 Web 管理台、远程治理面、多 meta-server 分片、PostgreSQL 连接池弹性，以及实验性 treedb 后端。完整发布记录请以 [Releases](https://github.com/TechWander/GroveFS/releases) 和 [CHANGELOG.md](CHANGELOG.md) 为准；README 不复制完整变更历史。

## 社区与贡献

- **报告问题**：[GitHub Issues](https://github.com/TechWander/GroveFS/issues) · [Gitee Issues](https://gitee.com/techwanderer/grovefs/issues)
- **提交建议**：请附操作系统、GroveFS 版本、完整命令、最小复现步骤和相关日志；涉及数据安全的日志请先脱敏。
- **开发与测试**：阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 和 [USAGE.md 的扩展开发章节](USAGE.md#16-内部机制速览与扩展开发改代码的读者)，并运行构建、测试和文档检查。
- **行为准则**：保持尊重、具体、可复现；安全漏洞请按 [SECURITY.md](SECURITY.md) 私下报告，不要公开密钥、token 或用户数据。

项目采用 [Apache License 2.0](LICENSE)。

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=TechWander/GroveFS&type=Date)](https://star-history.com/#TechWander/GroveFS&Date)

Star History 使用公开 SVG API，无需额外配置；若遇到限流，可改用 star-history CLI 生成静态 SVG。

**如果 GroveFS 帮到了你，点个 Star 是最好的支持。**
