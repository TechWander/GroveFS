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

GroveFS 是一个用户视图分布式文件系统：文件字节集中存储，每个用户或 Agent 通过自己的 API key 挂载一棵独立目录树。上层应用继续使用熟悉的 POSIX 调用，无需改造代码，也不必依赖 NFS。元数据可选用内嵌 SQLite、PostgreSQL，或实验性的 treedb 后端；同一套二进制可以从单机开发平滑扩展到多机部署。

```text
$ grovefs mount --view team -m /mnt/team --manager 10.0.0.5:50055 \
    --deployment prod --roster-key-file /etc/grovefs/roster.key
$ ls /mnt/team
docs  datasets  workspace
$ cat /mnt/team/docs/readme.txt
hello from GroveFS
```

<!-- 发布素材：就位后在此首屏展示真实录制的 assets/grovefs-demo.gif（mount → ls → cat）。当前使用可运行的终端流程占位，避免坏链。 -->

## 为什么选择 GroveFS

- **单机即用，多机不改码**：manager、meta-server、data-server 可以同机运行，也可以拆到多台机器；客户端仍使用同一条 `grovefs mount`。
- **用户视图隔离**：每个基视图是一棵独立目录树；API key 还能绑定视图、只读权限、归属、备注和 TTL。
- **FUSE 对上层透明**：现有 shell、Python、构建工具和 Agent 运行时继续使用 `open`、`read`、`rename`、`flock` 等 POSIX 语义。
- **一份数据，多种形状**：派生视图提供只读透镜，别名隐藏真实存储名，fork 共享字节但拥有独立结构，挂载级 layout 还能按客户端裁剪目录。
- **运维能力完整**：内置五页 Web 管理台、审计日志、跨客户端失效推送、分布式锁、SQLite 主备 HA、多 meta-server 分片和 PostgreSQL 连接池弹性。
- **Agent 原生入口**：MCP 以 stdio JSON-RPC 暴露 10 个视图治理工具，让 Agent 在不接触数据库的前提下管理视图。

## 适用场景

- **AI Agent 沙箱**：为每个任务或租户发放独立视图和可撤销 key，Agent 像操作本地目录一样读写数据。
- **多租户存储**：把共享字节、权限边界和目录呈现分开，适合构建团队空间、项目存储和按用户隔离的网盘后端。
- **个人云盘与自建存储**：通过 FUSE 挂载现有设备，用 Web 管理台完成密钥、授权和审计。
- **传统工具链接入**：让备份、索引、数据分析和构建脚本继续使用标准文件 API。

## 5 分钟快速上手

### 环境要求

- Linux，具备可用的 FUSE：`/dev/fuse` 存在，非 root 用户通常需要 `fusermount` 或 `fusermount3`。
- Rust 稳定版工具链；SQLite 已 bundled，无需安装数据库或 `libfuse` 开发包。
- 三个空闲端口：manager `50055`、meta-server `50053`、data-server `50100`。

> 当前 [Releases](https://github.com/TechWander/GroveFS/releases) 尚未提供预编译资产，因此以下从源码构建。Gitee 用户可把克隆地址换成 `https://gitee.com/techwanderer/grovefs.git`。

### 构建、启动、挂载、验证

```bash
git clone https://github.com/TechWander/GroveFS.git
cd GroveFS
cargo build --release

Y="$PWD/target/release/grovefs"
BASE="$HOME/.grovefs-demo"
MNT="$HOME/grovefs-demo"
mkdir -p "$BASE" "$MNT"

# 1) manager：声明拓扑；首次 serve 会生成 join.key 与 roster.key
$Y --home "$BASE" manager define \
  --meta 127.0.0.1:50053 --data 127.0.0.1:50100
$Y --home "$BASE" manager serve --listen 127.0.0.1:50055 \
  >"$BASE/manager.log" 2>&1 &
MGR=$!
sleep 1

# 2) 启动元数据服务与数据服务，并向 manager 注册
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

# 3) 显式创建视图，然后挂载；mount 默认转到后台
$Y view --meta-dir "$BASE" create --view alice
$Y mount --view alice --mountpoint "$MNT" \
  --manager 127.0.0.1:50055 \
  --roster-key-file "$BASE/manager/roster.key"

# 4) 用标准 POSIX 工具验证
printf 'hello from GroveFS\n' > "$MNT/hello.txt"
ls "$MNT"
cat "$MNT/hello.txt"
mv "$MNT/hello.txt" "$MNT/renamed.txt"
cat "$MNT/renamed.txt"

# 5) 卸载并停止演示服务
$Y umount -m "$MNT"
kill "$META" "$DATA" "$MGR" 2>/dev/null || true
```

预期最后两步输出：

```text
hello.txt
hello from GroveFS
hello from GroveFS
```

这只是回环地址上的无认证演示。对外开放前，请启用服务端 token 或 API key，并把管理台与数据面限制在受信网络内。

## 功能全景

| 能力 | 一句话说明 |
| --- | --- |
| FUSE 挂载 | 通过 manager 签发的 roster 连接 meta-server 与 data-server，挂载后直接使用 POSIX 文件 API。 |
| 四种视图 | base 是可写物理树，derived 是只读透镜，alias 是可写公开名，fork 是结构可写、内容只读的共享字节树。 |
| 密钥管理 | 铸造、列出、读取、轮换、撤销 key，支持视图绑定、只读切换、归属、备注和 TTL。 |
| 审计日志 | 记录 key、MCP 和远程治理调用，支持按窗口清理与保留策略。 |
| Web 管理台 | 五页界面：总览、视图、密钥、账号与授权、审计。 |
| 远程治理 | `meta-server --control-listen` 让运维人员用 admin key 管理远端部署，而不必接触数据库密码。 |
| 多后端 | SQLite 零外部依赖；PostgreSQL 使用 schema-per-view；treedb 为实验性独立引擎后端。 |
| 高可用 | SQLite 支持 primary/standby、同步或异步复制以及 witness 仲裁；PG 高可用交给 PostgreSQL 自身。 |
| 分片与扩展 | 多 meta-server 通过放置表分片；多 data-server 默认按 16 MiB 条带存储，可用 `mount --stripe-bytes` 调整新对象；PG 连接池支持预热、突发扩容和空闲回收。 |
| 数据工具 | 支持零拷贝 import、`du` 容量统计、离线 GC、`refs rebuild`、`view stats`、`view export`/`import`、目录分页和 READDIRPLUS。 |
| 一致性与锁 | 默认跨客户端失效推送、`flock`/`fcntl` advisory lock；需要零 TTL 和绕过页缓存时使用 `mount --no-cache`。 |
| CLI | `manager`、`meta-server`、`data-server`、`mount`、`umount`、`view`、`apikey`、`web`、`mcp`、`import`、`gc`、`du`、`refs` 等。 |
| MCP | 通过 stdio 暴露 10 个视图治理工具，只操作控制面，不挂载文件系统。 |

## 部署指南

三档部署共享同一套客户端协议和挂载命令，区别主要在服务端拓扑与元数据后端。

### 单机开发

最快路径就是上面的快速上手：四个进程同机、回环地址、内嵌 SQLite，无需外部数据库。完整步骤见 [USAGE.md](USAGE.md) 或 [docs/deploy.html#s11](docs/deploy.html#s11)。

### Docker 镜像

仓库提供 [Dockerfile](Dockerfile)，可构建包含服务端与 CLI 的镜像：

```bash
docker build -t grovefs:local .
docker run grovefs:local --help
```

镜像默认以非 root 用户运行。容器内 FUSE 挂载仍需宿主机提供 `/dev/fuse` 并授予相应设备权限；生产部署建议按下面的三档拓扑运行服务。

### SQLite 分布式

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

生产环境请额外配置 token 或 API key、systemd 常驻单元和主备 HA。详见 [SQLite 分布式部署](docs/deploy.html#s12)。

### PostgreSQL 生产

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

PG 模式下视图名不得超过 25 字节；GroveFS 原生 `--role`/`--peer`/`--witness` 与 PG 后端互斥，高可用、备份和 PITR 交给 PostgreSQL。完整步骤见 [PostgreSQL 部署](docs/deploy.html#s13)。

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
grovefs umount -m /mnt/team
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

默认的跨客户端失效推送会让另一挂载中的新建、删除、重命名和追加及时可见；需要零 TTL、绕过页缓存的严格模式时，在挂载命令中加入 `--no-cache`。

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

先为 `meta-server` 配置 `--control-listen`，再启动独立 HTTP 网关：

```bash
grovefs web --control-server 127.0.0.1:50054 \
  --api-key-file /etc/grovefs/web-admin.key --listen 127.0.0.1:8787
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
  --data-servers 10.0.0.5:50100

# 通过控制面扫描孤儿对象，并以 JSON 输出
grovefs gc --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" --data-servers 10.0.0.5:50100 \
  --older-than 1h --json

# 重建引用账本，查看会话与驻留状态
grovefs refs --control-server 10.0.0.5:50111 \
  --api-key "$ADMIN_KEY" rebuild
grovefs view --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" \
  stats --view team --json

# 离线导出元数据树；真实字节需单独迁移
grovefs view --meta-dir /data/cluster export --view team --out team.jsonl
```

## 架构一图读懂

```text
 AI Agent / CLI / POSIX 应用
              |
        POSIX 系统调用
              |
       FUSE 挂载进程
         |            |
   元数据 RPC    数据 RPC
         |            |
    meta-server   data-server
         |            |
  SQLite / PG /    blocks/
  treedb 引擎      本地或条带存储
         ^
         | 签名 roster（仅挂载引导）
      manager
```

- **meta-server** 管理目录树、inode、锁、视图定义、密钥和审计。
- **data-server** 管理真实字节；多台 data-server 可由 manager 声明为条带成员。
- **manager** 只负责签发和验证部署拓扑，不代理文件读写。
- **客户端** 不保存权威元数据或字节；缓存只是可丢弃的加速层。

## 当前开发版聚焦

当前源码版本为 **Cargo 0.1.0**，master 重点能力包括：manager 统一挂载引导、五页 Web 管理台、远程治理面、多 meta-server 分片、PG 连接池弹性，以及实验性 treedb 后端。完整发布记录请以 [Releases](https://github.com/TechWander/GroveFS/releases) 和 [CHANGELOG.md](CHANGELOG.md) 为准；README 不复制完整变更历史。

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
