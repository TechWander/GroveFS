GroveFS · 用户视图 FUSE 文件系统

# 从零到专家手册

数据集中存一份，每个用户挂载后看到自己那棵目录树：树形可自定义，字节只存一份。 全手册 24 章，按「快速上手 → 会用视图与配置 → 懂原理 → 运维 → 深水区 → 附录 → PG 专项」线性编排，先会跑再懂原理最后会运维，编号连续不跳号；不必通读，按下面对号入座即可。

[English](docs.en.md)

- [**① 第一次接触**](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) *没碰过 FUSE / 对象存储：先建立心智模型，再在本机 5 分钟跑通、看清四类视图怎么建。* （走法：§1 → §2 → §7 → §8）
- [**② 要上生产**](#5-·-手把手部署（生产环境，从零到验收）-·-入门) *拓扑规划 → 部署清单 → 三机虚机实战 → 场景照抄 → 巡检备份：一条能逐条验收的上线路径。* （走法：§4 → §5 → §7 → §6 → §15 → §16）
- [**③ 要管视图与权限**](#8-·-视图创建与使用-·-入门) *建基视图、挂载、派生 / 别名 / fork、共享权限、显示透镜、配置生效。* （走法：§8 → §9 → §11 → §14）
- [**④ 要改代码 / 调优**](#17-·-架构与原理-·-专家) *三层 trait、线协议、HA fencing、性能方法论与实测地板。* （走法：§17 → §18 → §20 → §21）

- 语言 **Rust**
- FUSE **fuser 0.18** 多线程
- 元数据 **SQLite**(rusqlite bundled) 或 **PostgreSQL**(`--meta-store postgres://…`，多实例注册表+放置+`view move`)
- 传输 **自定义 TCP 帧**(非 NFS/gRPC)
- 全板 **47 个门控阶段**(build+unit+45 套件；每段以 `SUMMARY: pass=N fail=0` 判定；**bench** 只打吞吐、永不门控)

## 功能地图 · 全功能索引 · 查阅用

按「我要办的事」查入口：左列是任务，中间是 **CLI 命令**与等价的 **MCP 工具**，右列跳详细章节。每章都按同一套路写——**解决什么问题 → 完整命令与参数 → 真实回显 → 边界与坑**。

| 我要做什么 | 入口（CLI · MCP） | 详细 |
| --- | --- | --- |
| **先跑起来** |  |  |
| 本机 5 分钟看到效果（两个服务 + 一次挂载） | `grovefs view create` → 起 `data-server`/`meta-server` → `mount` → `umount` | [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) |
| 预建一棵自定义的目录骨架 | `view --meta-dir D create --view V --manifest M` | [§3](#3-·-用-manifest-预建目录层级-·-入门) |
| 把盘上已有的目录纳管进来（**零字节拷贝**） | `grovefs import --view V --source DIR` | [§14.1.1](#1411-存量大量数据进来：首选零拷贝-·-grovefs-import) / [§14.7](#147-存量数据零拷贝导入：-·-grovefs-import-·-，目录原地不动) |
| 长命令瘦身（环境变量 + 配置文件） | `GROVEFS_*` / `~/.config/grovefs/grovefs.conf` | [§9](#9-·-命令瘦身与配置-·-零基础可读)（写法与示例见 [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础)） |
| **上生产** |  |  |
| 多台机器共享同一棵视图 | `data-server` + `meta-server` | [§4](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门) / [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门) |
| 每台客户机不想抄两个集群坐标（挂载引导） | `manager define/serve/status` + `mount --manager` | [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址) |
| systemd 常驻、防火墙、逐条验收 | unit 模板 + `ufw/firewalld` + 验收清单 | [§5.4–§5.7](#5-·-手把手部署（生产环境，从零到验收）-·-入门) |
| 元数据换 PostgreSQL 后端 | 各处 `--meta-store postgres://…` | [§11.2](#11-·-共享视图与权限模型-·-进阶) / [§5.9](#5-·-手把手部署（生产环境，从零到验收）-·-入门) / [§6.4](#6-·-六个场景：照着抄即可-·-入门) |
| PG 连接数封顶：多实例扩容 / 把已存在视图搬到另一实例 | `--meta-store file:注册表` + `--pg-instance` / `view move` | [§24](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶) |
| 挂着但没人读写的视图白占 12 条 PG 连接 | `meta-server --pg-*-pool[-max]` + `--pg-pool-idle-secs`；单视图 `view pool` | [§24.1](#241-连接经济学：暖地板与保留上限，与三条解法) |
| **两档怎么选**，同一件事各档怎么写 | 五个硬指标对比 + 17 行命令大表 | [§4.1](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门) / [§22.1](#22-·-命令速查-·-全员速查) |
| 主备高可用与真 fencing | `meta-server --role/--peer/--sync-repl/--witness` | [§18](#18-·-高可用：meta-server-主备与-fencing-·-专家) / [§5.8](#5-·-手把手部署（生产环境，从零到验收）-·-入门) |
| 一台 meta-server 扛不住：把视图分到多个 meta-server 进程 | `meta-server --control-plane --shard-ring/--shard-id` · `view move --to-meta` | [§5.10](#510-多-meta-server-分片（一台-pg-控制面，n-个-meta-server-进程）) |
| 照着完整场景抄一遍（含终端实录） | 场景 A–F：本机最小集群 / 共享 / 权限 / PG / HA / 运维 | [§6](#6-·-六个场景：照着抄即可-·-入门) |
| 只用一种数据库，想要一整条从部署到验收的路径 | 按后端各走一条：部署 → 使用 → 运维 → 验收 | [§6.9](#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）) |
| **视图治理** |  |  |
| 让同一个视图对 A/B 显示不同形状（只影响本次挂载） | `mount --layout rules` | [§14.5](#145-显示透镜：-·-mount---layout-rulestxt) |
| 在服务端定义只读形状（所有客户端一致、热更新） | `view define` · MCP `define_derived_view` | [§14.6](#146-服务端派生视图：-·-grovefs-view-define-·--·-mount---view-派生名) |
| 换个对外名字，全树仍可写（**名字治理**） | `view alias`（`--retire` 无空档轮换） | [§14.8](#148-纯别名：名字治理：-·-grovefs-view-alias) |
| 独立目录树：结构随便整理，内容只读（**结构治理**） | `view fork` · MCP `fork_view` | [§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork) |
| 只装基视图的一小块，并顺手改名 | `view graft` · MCP `graft_view` | [§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork) |
| 看有哪些视图 / 某棵树实际长什么样 | `view list` · MCP `list_views` / `get_view` / `list_view_tree` | [§14.9](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp) |
| 换机器、换系统迁移单个视图 | `view export` + `view import` | [§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import) |
| 删一个定义 / 删整棵基视图并回收字节 | `view rm --name F` / `view rm --name F --base` | [§14.8.3](#1483-删整个基视图：连字节一起回收：-·-grovefs-view-rm---base) |
| 让智能体自己定制数据列表 | `grovefs mcp`（stdio JSON-RPC，**10 个工具**） | [§14.9](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp) |
| **权限与审计** |  |  |
| 给接口和挂载点上锁、逐调用方撤销 | `apikey create/list/secret/revoke/rotate/set-ro/calls/update` | [§14.9.1](#1491-给接口和挂载点上把锁：api-key-认证、scope-分区与调用审计-·-grovefs-apikey-·-) / [§11](#11-·-共享视图与权限模型-·-进阶) |
| 任意机器治理同一份元数据（用账号密钥代替数据库密码） | `meta-server --control-listen` + `view`/`apikey`/`refs --control-server --api-key` | [§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-) |
| 在浏览器里管视图与密钥，并给账号划一块基视图 | `grovefs web` + `web account`/`web grant` | [§14.9.3](#1493-浏览器里管视图与密钥、给账号划基视图：网页管理台-·-grovefs-web-·-) |
| 只读挂载 / 零缓存强一致 | `mount --ro` / `mount --no-cache` | [§12](#12-·-跨客户端一致性-·-进阶) |
| **数据面** |  |  |
| 多 data-server 条带（聚合容量 / 带宽） | manager 声明的多地址 data 集（`manager define --data A,B`），挂载从 roster 解析 | [§13.2](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) |
| 回收账本不一致 / 对象没人释放 | `refs rebuild`（两档同名：SQLite 直接跑；PG 加 `--meta-store postgres://…`（重算 `grovefs_refs.holders`）） | [§13.3](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) |
| 排查/回收孤儿对象(离线) | `gc --meta-dir D [--data-dir R] [--apply]` | [§13.3](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) / [§16.8](#168-容量与回收的实话--变更后回归) |
| 看清元数据到底存了什么（表 / 字段 / 索引 / 账本） | `sqlite3 meta/<view>/<view>.db`；`view export` 写出的 13 个键 | [§13.1.1](#1311-元数据库里到底存了什么：三张表--一本共享账本) |
| 备份、恢复、迁移 | 冷拷五步 / `pg_dump` / `view export` | [§13.4](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) / [§16.2–§16.3](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶) |
| 搬机器后确认字节拷全 / 换掉某台 data-server 的 IP | `gc` 比 `refs` 与 `matched`；`-o data=` 列表**原位替换**那一项 | [§13.1](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) / [§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import) / [§16.7](#167-故障处理速查表) |
| 快数磁盘用量（**比 `du -sh` 快 500–1000×**） | `grovefs du --view V (--meta-dir D \| --meta-server A --data-servers A \| --meta-store U --data-servers A) [--total]` | [§13.5](#135-磁盘用量快速统计（-·-grovefs-du-·-）) |
| **运维与排障** |  |  |
| 日志在哪、怎么看、出事往哪查 | 四类日志 + 症状路由表 | [§15](#15-·-运维与验证：日志--监控--排障--回归-·-进阶) / [§16.7](#167-故障处理速查表) |
| 性能观测与限速 | `--stats*` / `--bw-read` `--bw-write` / `--cache-ttl` | [§19](#19-·-鉴权--只读--性能机制-·-专家) / [§21](#21-·-性能调优方法论-·-专家) |
| 巡检、升级、凭证轮换、新增视图 | 日常五件事 + 轮换与回退流程 | [§16](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶) |
| 改完怎么验收 | `bash .build-bin/run_all.sh` 全板回归 | [§15.5](#15-·-运维与验证：日志--监控--排障--回归-·-进阶) / [§16.8](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶) |
| **专家** |  |  |
| 读代码：trait 扩展点与线协议 | `src/meta.rs` / `src/store.rs` / 帧格式表 | [§20](#20-·-内部机制与扩展开发-·-专家) |
| 接入一个新后端 | 契约测试 + 取舍清单 | [§20.3](#20-·-内部机制与扩展开发-·-专家) |
| 用数据做调优决策 | 五步闭环 + 旋钮清单 + 实测地板 | [§21](#21-·-性能调优方法论-·-专家) |

> **两个 `import` 别混**：顶层的 `grovefs import` 是「**把盘上目录纳管进来**」的数据入口（[§14.1.1](#1411-存量大量数据进来：首选零拷贝-·-grovefs-import) / [§14.7](#147-存量数据零拷贝导入：-·-grovefs-import-·-，目录原地不动)）；`grovefs view import` 是「**把 `view export` 导出的元数据 JSONL 装回去**」的迁移入口（[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)）。

> **命令行与 MCP 是同一套实现**：`view define / alias / fork / graft / rm` 与同名 MCP 工具共用参数语义和拒绝文案（**逐字节相同**），只有入口不同——人在终端敲 CLI，智能体走 MCP（[§14.9](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp)）。

## PART I · 快速上手 · 会跑会部署

先在本机 5 分钟跑通，再按形态上生产：本机最小集群 → 单个存储服务器 → 多个存储服务器（条带）→ HA；鉴权用共享 token 还是可撤销 API key；元数据后端用 SQLite 还是 PostgreSQL 各有写法。最后用三机虚机（gfs1 / gfs2 / gfs-client）把命令串起来完整走查一遍。

## 1 · 零基础预备知识 · 零基础

> **本章目标**五分钟后能用大白话解释：视图、对象、挂载、元数据分别是什么。**前置**无（从零开始）。**可跳过**已熟悉 Linux 存储栈的读者直接去 §10。

从未接触过 FUSE、对象存储或集群运维？花五分钟读完这一节再开始——本手册其余部分默认你已经建立下面六个心智模型。已经熟悉 Linux 存储栈的读者可直接跳到 [§10](#10-·-是什么：核心概念与四种视图-·-零基础可读)。

### 六个关键词，每个只要一句话

| 术语 | 一句话解释 | 在 GroveFS 里的对应物 |
| --- | --- | --- |
| **文件系统** | 把磁盘字节组织成“目录 + 文件 + 权限”的一套规则。 | 你 `mount` 出来、用 `ls/cat` 访问的那个目录就是它的入口。 |
| **挂载 mount** | 把一个文件系统“接到”某个空目录上，之后进出该目录的读写都交给它处理。 | `grovefs mount --view alice -m /mnt/alice --manager H:50055 --roster-key-file F`（两个服务坐标只从 manager 的签名 roster 解析，§4.2/§8.2）：此后 `/mnt/alice` 里的每个操作都会被 GroveFS 客户端拦截。 |
| **FUSE** | “用户态文件系统”机制：不用写内核模块，普通进程就能实现一个文件系统（内核把请求转发给它）。 | GroveFS 的挂载进程就是一个 FUSE 服务者（基于 Rust 的 `fuser` 库），所以安装只需一个二进制，不需要内核模块。 |
| **对象存储** | 不存“目录树”，只存一个个带唯一 key 的整块数据（对象），按 key 读写。 | `blocks/<桶>/<UUID>`：文件字节变成一个对象，目录树里只记这个 key（`data_ref`）。 |
| **元数据 metadata** | “描述数据的数据”：文件名、层级、大小、权限、时间——但不含文件内容本身。 | 每个视图一棵独立目录树，存 `meta/<view>/<view>.db`（SQLite）或 PG 的一个 schema。 |
| **视图 view** | GroveFS 的核心发明：一棵独立的目录树 + 它的权限门。名字随便取，和 Linux 用户名无关。 | `--view alice`：挂载哪个视图，就只看得见哪棵树；不同视图互不可见。 |

### GroveFS 到底解决了什么问题？（一个具体例子）

传统做法的痛点：把同一批观测数据给课题组 A、B 共用，要么各拷一份目录树（占双倍空间、改了不同步），要么共享同一棵目录（互相看得见对方的文件、删除互伤）。GroveFS 的答法是：**字节只存一份，目录树一人一棵**——A 和 B 各自 `mount --view` 自己的树，同一个文件可以被两棵树同时引用；A 删了自己的名字，只要 B 还引用着，字节就不会被真正回收（跨视图引用账本，见 §13.3）。再叠加“显示透镜”（§14.5）还能做到：同一棵树，给审阅者只看 docs/、给管理员看全树。

### 你需要（不需要）会什么

#### 需要

会登 Linux 终端、会 `cd/ls/mkdir/cp`、会复制粘贴命令。会一点 `sudo` 和 systemd 更好，但不是必须——§5 把每个 unit 文件都写全了照抄即可。

#### 不需要

不需要会写内核模块、不需要装 NFS/Lustre、不需要 PostgreSQL 经验（默认 SQLite 零外部依赖）、不需要懂 Rust（只使用不改代码时）。

#### 硬件最低要求

一台普通 Linux 机器（内核 ≥ 4.5，绝大多数发行版默认满足）即可跑通最小集群——两个服务与挂载同机；多机部署只需局域网内几台同构机器，无需特殊硬件。

### 术语对照表（新手速查）

| 手册里出现的说法 | 意思 |
| --- | --- |
| `--home` | 节点侧动词（`view create`/`gc`/`import`/`apikey`/`du`）与两个服务自己的默认存储根。挂载**不读它**——挂载的两个服务地址只从 `--manager` 的签名 roster 解析（[§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)），手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除。 |
| `data-server` / `meta-server` | 两个中心服务进程：前者管字节（对象存储），后者管目录树（元数据）。客户端挂载时**不指这两个地址**——只把 `mount --manager` 指向引导服务，由它解析出这对地址。 |
| 基视图 / 派生视图 / 别名 / fork | 视图的四个形态：独立存储树（可写）/ 只读显示透镜 / 换名的全树可写入口 / 只拷目录不拷字节的可组织副本（逐一见 §14）。 |
| token / API key | 两道服务端准入门：共享口令（简单粗）/ 可撤销、可审计、可绑定视图的逐调用方凭据（细）。见 §19。 |
| `EROFS` / `EACCES` … | Linux 错误码的口头说法：“只读文件系统”“权限不够”等。手册里每次出现都附大白话释义；完整处置表在 [§16.7](#167-故障处理速查表)。 |

> **下一步：**概念建立好了就去 [§10](#10-·-是什么：核心概念与四种视图-·-零基础可读) 看它的设计全貌，或者直接跳到 [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) 五分钟跑通第一个视图——跑通之后再回头补概念也完全来得及。

[← 返回**功能地图**](#功能地图-·-全功能索引-·-查阅用) · [下一章 →**§2 5 分钟跑通**](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础)

## 2 · 5 分钟跑通（三个服务 + 一次挂载） · 零基础

> **本章目标**10 分钟内在本机跑通第一个视图：建视图 → 起 manager 与两个服务 → 挂载 → 读写 → umount。**前置**§1 的六个关键词。**可跳过**已有环境、只想查命令写法的读者可直接用「日常操作速查」。

引导服务 manager、data-server、meta-server 三个服务进程（外加挂载进程共四个）都在本机跑、存储根只有一个目录，是最快的上手形状：`--meta-dir` 放目录树，`--data-dir` 放字节，同一个目录也行；拓扑由 manager 声明一次，客户机不抄地址。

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

> **没有 manager 引导就挂不上**：`mount` 的两个集群坐标只能从部署的 manager 解析——`--manager HOST:PORT --roster-key-file F`（或 env `GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE`）拉取签名 roster，一次解析出元数据服务（可为有序故障转移列表）与数据服务（可为分条成员全集）（[§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)）。手敲 `--meta-server`/`--data-servers` 已从 `mount` 移除；客户端本地不落任何权威数据，所以这条命令里没有 `--home`。

> **视图隔离**:/mnt/alice 与 /mnt/bob 是两棵独立的树,互不可见;层级(mkdir 嵌套目录)完全自定义。

### 日常操作速查（配好配置文件后的一行命令）

假设 `~/.config/grovefs/grovefs.conf` 已写 `GROVEFS_MANAGER` / `GROVEFS_ROSTER_KEY_FILE`（挂载引导）与 `GROVEFS_META_SERVER` / `GROVEFS_DATA_SERVERS`（du/gc 等节点侧动词）/ `GROVEFS_API_KEY` / `GROVEFS_META_STORE`，以下命令全部不带地址和凭据。这份文件写全就是下面这样（有密钥则 `chmod 600`；值均为示意坐标）：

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

> **没配配置文件时**：**挂载**只指引导服务 `--manager HOST:PORT --roster-key-file F`（或 env `GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE`，见 [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)）；**节点侧动词**（`du`/`gc`/`view` 等）才逐命令加 `--meta-server HOST:PORT --data-servers HOST:PORT --api-key ID:SECRET`（或对应 env）。`du` 还可用 `--meta-token`（元数据侧） / `--data-token`（数据侧）。

### 我现在该照哪条路线走？（部署形态定位表）

| 我的情况 | 选这个形态 | 要跑的步骤 | 跑通判定（看到这些就算成） |
| --- | --- | --- | --- |
| 一个人、一台机器，先试试 | 本机最小集群（四进程同机：manager + 两服务 + 挂载） | 本节 §2：view create → 起 manager 与两服务 → mount → 读写 | `ls /mnt/alice` 看到自己建的文件；`/mnt/bob` 看不到它们 |
| 团队几台机器共享同一批数据 | 中心集群（SQLite 后端，零外部依赖） | §5 手把手部署，或 §6 场景 A–C 照抄 | §5.7 验收清单逐条打勾；A 机写 B 机立即可见 |
| 要数据库级的 HA / 备份 / PITR，或元数据写并行 | 中心集群（PostgreSQL 后端） | §6.4 换库步骤（与自研 HA 互斥，交给 PG 自己） | `psql` 能数到 `grovefs_v_<hex>` schema 的行数 |
| 中心服务不能停 | HA 主备 meta-server | §5.8 / §6.5 主备切换演练 | 杀主后客户端不断挂、自切备继续读写 |
| 存量目录（TB 级）要纳管 | `grovefs import` 零拷贝登记 | §14.7（同盘硬链接直通，跨盘自动退化拷贝） | `ls` 见全部文件且 `blocks/` 没长出副本 |
| 智能体 / 自动化要改数据列表形状 | MCP 治理接口 | [§14.9](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp) 接线 + [§14.12](#1412-实操配方与最佳实践（可直接粘贴的完整帧与命令序列）) 帧级示例 | `tools/list` 见十工具；发布透镜后挂载见新形状 |

> **新手常见卡点（都有明确出路）：**① `/mnt/alice` 不是空目录也能挂（建议用空目录，非空挂载后旧内容被“盖住”不是丢失）；② 权限报错 `Permission denied` 挂不上 → 确认对 `/dev/fuse` 有读写权，或用 `sudo`；③ 命令越敲越长 → 用配置文件/env 瘦身（见下方 note）。

> **命令瘦身**：取值优先级恒为 **命令行 > env > 配置文件 > 默认值**；启动时自动读 `~/.config/grovefs/grovefs.conf`（`KEY=VALUE` 格式）。可配键全表、默认位置、systemd 写法见 [§9 命令瘦身与配置](#9-·-命令瘦身与配置-·-零基础可读)。

### 四个真实写法（裸敲 / env / 配置文件 / shell 函数）

| 场景 | 要点 | 最小可抄写法 |
| --- | --- | --- |
| 远程挂载（SQLite + API key） | 地址与 key 可被 env/配置文件接住；写进 `~/.config/grovefs/grovefs.conf` 后只剩 `mount --view main -m /mnt/main` 一行 | `export GROVEFS_META_SERVER=10.3.10.170:20053 GROVEFS_DATA_SERVERS=… GROVEFS_API_KEY=…:…` |
| 远程挂载（PostgreSQL 后端） | 控制面命令（`view define`/`apikey`/`mcp`）也必须接同一 URI，否则去改本地文件、表现为“改了不生效”；一行 `GROVEFS_META_STORE` 统一接住 | `export GROVEFS_META_STORE='postgres://user:pw@host:5432/db'` |
| 服务端启动（systemd） | `EnvironmentFile=/etc/default/grovefs` 供两个 unit 共享；密钥不进 unit 文本与 `ps`；`LimitNOFILE=65535` 必加（见 §5.4） | `ExecStart=… meta-server --meta-store "$GROVEFS_META_STORE"`（data-server 不读 PG，不用 `--meta-store`） |
| shell 函数封装 | 多视图机子把高频命令包一层 | `gfs-mount() { grovefs mount --view "$1" -m "/mnt/$1"; }` |

#### 优先级与坑位

| 层 | 何时使用 | 注意 |
| --- | --- | --- |
| 命令行 `--xxx` | 临时覆盖、脚本里一次性指不同视图 | 优先级最高，盖过 env 与配置文件 |
| `export GROVEFS_XXX` | 一个 shell 会话内固定地址、固定 key | 只对当前 shell 的子进程可见；新 tty 需重新 export |
| `~/.config/grovefs/grovefs.conf` | 个人机上面固定服务地址与 key | 自动加载；文件里有口令时 `chmod 600` 为硬契约 |
| `/etc/default/grovefs` 上 systemd `EnvironmentFile=` | 服务常驻部署（多机同配） | 与个人 `~/.config` 不互斥；systemd 不会自动读它，必须在 unit 里声明 |

> **不同数据库后端的写法差异（一张定位表）**：下面两个数据列分别对应两种后端；写方一栏都只写“需额外多写的东西”，相同部分不重复。

| 事项 | SQLite 后端 | PostgreSQL 后端 |
| --- | --- | --- |
| 服务端启动 | `meta-server --meta-dir /data/gfs` | `meta-server --meta-store postgres://…`（换芯：`--meta-dir` 换成 `--meta-store`；PG 下服务端本地不落权威数据，§5.9/§6.9/§7.3） |
| 控制面命令 | 默认写本地 `.layout` 定义（nested 落基视图目录，flat 在 `meta/views/`），无需额外参 | 必须带 `--meta-store URI` 或 `GROVEFS_META_STORE=URI`，否则写到本地文件而服务端看不到 |
| API-key 存储 | `meta/_control/api_keys.db`（`--meta-dir` 同级） | 共享表 `grovefs_control.api_keys`；`data-server --meta-dir` 可忽略 |
| 基视图删除 | `view rm --base` 可行（删 `meta/<V>/<V>.db`，按现存树重建 `refs.db`，回收无人持有的字节） | `view rm --base` 可行——**一个事务**里先销账（逐 key 减 `grovefs_refs.holders`，归零即删行）再 `DROP SCHEMA grovefs_v_<hex> CASCADE`，提交后按删除前读到的 `data_ref` 回收 `blocks/` 字节。PG 的 DDL 是事务性的，没有“树删了账还在”的中间态；裸 `DROP SCHEMA` 则相反：账本永远多计，且该视图的 ref 清单随 schema 一起消失（§13.3） |
| 备份 | 停机拷 `meta/<V>/<V>.db`；不停机用 `.backup`/`VACUUM INTO` | `pg_dump` / 流复制 / PITR；`backup_to_bytes` 故意报错 |
| HA 主备 | `--role standby --peer --sync-repl --witness` 可用 | 与自研 HA 互斥（PG 自己已有高可用方案） |
| du 命令 | `--meta-dir D --data-dir D`（本地） 或 `--meta-server HOST:20053 --data-servers HOST:20100`（远程） | `--meta-server HOST:20053 --data-servers HOST:20100`（与后端无关） 或运维机直连：`--meta-store URI --data-servers HOST:20100` |
| 视图名上限 | 无 25 字节上限（名字直接落文件名） | 上限 25 字节（schema 名要 hex） |

> **什么时候直接写 env、不靠配置文件**：一个临时机子只挂一次、写完就销毁的 CI 环境——写在 shell 里比多一个文件还直接；或者 systemd 单元里用 `Environment=` 逐行声明——不引入 `EnvironmentFile=`，unit 自包含好读。

[← 上一章**§1 预备知识**](#1-·-零基础预备知识-·-零基础) · [下一章 →**§3 预建目录层级**](#3-·-用-manifest-预建目录层级-·-入门)

## 3 · 用 manifest 预建目录层级 · 入门

> **本章目标**建视图时一次性铺好目录骨架（mkdir / touch 两种指令）。**前置**§2 已跑通一个视图。**可跳过**不需要预建骨架直接去 §4。

`view create --manifest` 在建视图时一次性铺好目录骨架。每行仅两种指令:`mkdir <path>` 或 `touch <path>`,行首 `#` 为注释。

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

挂载后即见预建层级;重复 mkdir/touch 幂等,不报错。

[← 上一章**§2 5 分钟跑通**](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) · [下一章 →**§4 生产拓扑**](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门)

## 4 · 生产拓扑：中心存储 + 多客户机 LAN 挂载 · 入门

> **本章目标**看懂两服务分工与多客户机远程挂载的拓扑。**前置**§2 已跑通最小集群。**可跳过**只想在一台机器上试可跳过；要部署直接去 §5。

真实场景:数据放中心集群,多台客户机经 LAN 挂载,同一用户跨机器看到同一份权威视图。拆成两个服务:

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

| 选项 | 作用 |
| --- | --- |
| `--manager host:port` + `--roster-key-file F` | 挂载**唯一**手写的坐标：两个服务地址由 manager 的签名 roster 解析（[§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)）；手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除。 |
| roster 解析出的 data 地址 | 文件 IO 走网络到 data-server,不碰客户机本地盘(非 NFS)；列表为多地址 → 启用跨 server 确定性条带(见 §13.2)，由 `manager define --data` 声明。 |
| roster 解析出的 meta 地址 | 视图由中心 meta-server 提供 → 多客户机挂同一用户 = 共享同一棵权威树；列表可为有序故障转移列表(主挂自动切备,见 §18)，由 `manager define --meta` 声明。 |

客户机本地**不留视图副本、也不落盘**：挂载的两个坐标只从 manager 的签名 roster 解析，远程挂载**不需要 `--home`**（传了也不写任何东西）——字节直连 data-server，视图树直连 meta-server，访问控制全部在服务端。

> **视图名不存在时直接拒绝**：名字必须已经有树或治理定义（派生/别名/fork 都算），否则握手直接拒绝，而且**服务端什么都不写**；拒绝原因带可读文本（客户端直接打印，服务端日志同一句），开了 `--require-api-key` 时还进 `apikey calls` 审计。建新视图要**先建后挂**：SQLite 用 `view create` / `view import`；PG 用 `view --meta-store postgres://… create` 建 schema（或从 dump 恢复）。这条规则没有开关。细节与实测输出见 USAGE §2。

### 4.1 选 SQLite / PG：先看五个硬指标

常见的误判是「SQLite 只差写不能并行」，而且容易把差距说大：**SQLite 的并发写吞吐比 PG 低约 4–6 倍**（单写者串行就到这个量级；早先「低两个数量级」是跨视图账本 `refs.db` 每个 op 一次 fsync 造成的，已在 §4.1.1 更正），而 PG 的写并行也仅限单个集群内不相交行上的写。真正的分界线是**可用性形态**与**规模上限**。

| 指标 | SQLite（默认） | PostgreSQL |
| --- | --- | --- |
| 写模型 | 单写者（`BEGIN IMMEDIATE` 互斥）；读走 WAL 可并行 | 每视图 8 写 + 4 读连接，不相交行并行提交，冲突由 SSI 透明重试 |
| 写吞吐（本仓库实测） | **767–1,109 ops/s**（N=1 1,109 / N=4 811 / N=8 767；并发写仍单写者串行） | **~4.6k ops/s**（N=4 峰值 5,202；N≥8 因重试略降；写连接缓存 prepared statement 后 N=1/4/8 为 3,048–3,118 / 4,784–5,202 / 4,518–4,680，`GROVEFS_PG_SYNC_COMMIT=off` 可再到 6.3k，代价见 §11） |
| 单事务上限 | 无硬闸门 | 无硬闸门 |
| 可用性 | 原生 HA：`--role/--peer/--witness` 主备 + 快照转发；单写者，切换有窗口 | 交给 PG（流复制 / PITR） |
| 视图规模 | 一视图一 `.db` 一引擎，约 10 + (读池−1)×~1.3 fd/视图（引擎读池暖地板 = `READ_POOL_SIZE = 1`、突发保留上限 `READ_POOL_RETAIN = 8`；`GROVEFS_SQLITE_READ_POOL` 抬暖地板），65535 下约四千视图 | 每视图默认 12 连接（暖地板 8 写 + 4 读；`--pg-*-pool`/`--pg-*-pool-max` 把地板与突发上限分开后，空闲视图只占地板，单视图可用 `grovefs view pool` 覆盖）；`--pg-pool-idle-secs` 收回地板以上、`--engine-idle-secs` 驱逐整台引擎后按活跃视图数计；活跃集仍超 `max_connections` 时上多实例注册表+放置（[§24.4](#244-多实例：实例注册表--视图放置)），容量随实例数线性增长 |

#### SQLite：默认

一台存储机 / 单中心、活跃视图几百、元数据几 GB 内。零依赖单二进制，单事务最大，主备 HA 按需加。

#### PostgreSQL：要并行写

需要 8 路并行写（~4.6k vs ~0.8–1.1k），或想把 HA / PITR / 备份外包给数据库。连接墙由 `--engine-idle-secs` 驱逐与 `--pg-*-pool[-max]`（地板/上限分离，§24.1）两道消解，活跃集仍超时上多实例注册表+放置（[§24](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶)）。

> **功能面上 SQLite 是超集**：20 项治理能力里 SQLite 全部可用——`fork`/`graft`、`export`/`import --as-fork`、`refs rebuild`、`rm --base`、远程 `gc`、`du`、`apikey`/审计全都能跑，连**原生 HA 也只有 SQLite 有**（PG 与 treedb 都拒绝）。它取代不了的是四条“形态”：可用性交给 PG 自身、视图规模靠连接池、空闲驱逐与多实例放置（[§24](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶)）、多机共享写、元数据独立扩容。逐项测得的对齐结果见 [§15](#15-·-运维与验证：日志--监控--排障--回归-·-进阶)，命令写法见 [§22.1 大表](#22-·-命令速查-·-全员速查)，三档各自的完整上手路径见 [§6.9](#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）)。

### 4.2 挂载引导：坐标在服务端声明一次，客户机只指一个地址

挂载要解析的两个坐标都是 **provisioning 事实**——元数据坐标是**有序故障转移列表**，数据坐标是**分条成员全集**（少一个地址的对象读不出来，所以它不是候选池）。既然是 operator 定的常量，就没必要在每台客户机上抄一遍：`manager` 把它们在服务端声明一次、签名分发，客户机只指 manager 一个地址。manager 是**引导服务，绝不在 IO 路径上**——一次挂载查一次、解析出两个地址列表后就与 meta-/data-server 直连，此后不再联系它。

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

| 要点 | 行为 |
| --- | --- |
| roster 内容 | operator **声明过的那一套**，不是「此刻活着的那一组」。心跳只影响两件事：`manager status` 上的一列，和 `serve --require-registered` 是否整刀拒掉这次 lookup——它是**预检门，不是滤镜**，开了也不会收缩 roster（交付半个条带成员集就等于交付一个读不出自己数据的客户端）。默认关：让半起的集群把挂载大声失败，而不是让客户端自己去超时发现缺口。 |
| 两把 key | `--join-key-file`（64 hex，`0600`）授权**注册**，只有 meta-/data-server 持有，客户端永不持有；`--roster-key-file` 签**应答**，manager 用来签、客户端用来验。**注册不是准入**：节点连不上 manager 时照常起服务，退避重连（按状态变化而不是按次打日志）。 |
| 防伪 | 一条注册只有在「该 role + 该 deployment 下已被 `define` 声明」的地址上才被接受，所以泄露 join key 也**无法把客户端引到攻击者的机器**——实测拒因逐字：`data address 10.0.0.7:50100 is not declared for deployment 'prod'; a registration can never ADD an address to a roster — correct --advertise-addr or declare it`。 |
| 验不过就拒挂 | `mount --manager` 缺 `--roster-key-file`、签名不符、roster 过期、版本不认识，一律退出非零且不落挂载点；不会「先挂上再警告」。 |
| 与手抄坐标的关系 | **替代，不是叠加**：手敲的 `--meta-server`/`--data-servers` 已从 `mount` 整体移除，`--manager` 是唯一的坐标来源（不存在「两者互斥」，只剩一条路）；roster 解析出的两个地址列表喂进与从前同一对值——故障转移与条带语义不变，后端构造走同一条路径。 |
| 故障边界与代价 | 杀掉 manager，已有挂载读写照旧（数据面从不经它），受影响的是**新**挂载，它们 fail-closed。拓扑上多一个需被「所有节点 + 所有客户端」可达的监听端口（与 meta/data 面分端口，跨机要单独放行），流量量级是每节点每 ~30s 一问一答 + 每次挂载一问一答；延迟代价 = 每次挂载 +1 次 TCP 往返 + 一次本地 HMAC-SHA256 验签，**IO 路径增量 0**。 |

> **读回这份拓扑不用挂载**：`manager status --server H:PORT --deployment N --join-key-file F` 逐地址给出 `registered` / `seen_secs_ago`（上一次心跳距今）/ `member_for_secs`（这个地址加入集群多久）/ `live_secs_left` / `member_id`——这是**诊断视图，不是路由输入**。声明存在 `<state-dir>/manager/deployments.json`，`serve` 每次请求前 stat 一次 mtime、变了才重读，所以 `define` 是一条独立的短命令（无需 daemon 侧凭据、无需重启），manager 重启也无需重新 define。HMAC 是对称的——能验签的客户端也能签，这条强度上限、以及全部否决项与残余风险见 `docs/adr/0001-manager.md`；端到端断言见 `.build-bin/test_manager.sh`（§0–§10）。逐参数写法见 [USAGE.md §4.2](../USAGE.md)。

[← 上一章**§3 预建目录层级**](#3-·-用-manifest-预建目录层级-·-入门) · [下一章 →**§5 手把手部署**](#5-·-手把手部署（生产环境，从零到验收）-·-入门)

## 5 · 手把手部署（生产环境，从零到验收） · 入门

> **本章目标**按清单从零部署到验收，逐条打勾。**前置**§4 拓扑。**可跳过**已有运行环境、想直接照抄场景 → §6 场景表挑一个。

预检 → 构建安装 → 规划 → token → systemd 常驻 → 客户端挂载 → 防火墙 → 验收；HA 与 PG 变体在后。与 [USAGE.md §13](../USAGE.md) 同步，示例 IP/路径按实际替换。

> **先看哪个？**本章是**按顺序打勾的标准清单**（适合已有 Linux 基础的人对照）；如果你想跟着终端一步步抄、连每步的预期输出都看到，直接跳到 [§6 完整案例](#6-·-六个场景：照着抄即可-·-入门)（六个场景 + 全程实录）。

### 5.0 部署前预检(每台节点)

```text
uname -r                                 # >= 4.5 才能多线程 clone_fd；低于则挂载自动退回单工作线程
ls -l /dev/fuse                            # 存在且可读写
which fusermount fusermount3 || true       # 非 root 的挂载与卸载走这个 setuid 助手；有 CAP_SYS_ADMIN 则直连 mount(2)，不需它
```

数据盘要求:`--home`(或 `blocks/` 根)所在文件系统要有真实容量——字节全部以对象形式落盘,**不要**把数据根建在 tmpfs 上。

### 5.1 构建并安装

```bash
cargo build --release
sudo install -m 755 target/release/grovefs /usr/local/bin/grovefs
grovefs --version
```

中心与客户机装**同一个二进制**,子命令决定角色。构建只需 Rust 工具链——**不需要 pkg-config、也不需要 libfuse 开发包**（实测 `PKG_CONFIG=/nonexistent cargo build --release` 全量构建通过，产物 `DT_NEEDED` 不含任何 fuse 库）；现行依赖图里没有 crate 查询 pkg-config，仓库里的 `.build-bin/pkg-config` shim 可留可删。

### 5.2 规划:节点、目录、端口

| 节点 | 角色 | 目录/端口 |
| --- | --- | --- |
| 中心 `10.0.0.5` | `data-server` | 数据根 `/data/cluster/blocks`,监听 `0.0.0.0:50100` |
| 中心 `10.0.0.5` | `meta-server` | `--meta-dir /data/cluster`(权威视图在其 `meta/` 下),监听 `0.0.0.0:50110` |
| 客户机 `10.0.0.21…` | `mount` | 远程挂载**不需要 `--home`**(本地什么都不落盘),挂载点 `/mnt/<view>` |
| 引导节点 `10.0.0.9`（**必需**，也可与中心同机） | `manager serve` | 状态根 `--state-dir /srv/mgr`（`manager/` 下两份 key + `deployments.json`）,监听 `0.0.0.0:50055`；挂载坐标只从它签发的 roster 解析，客户机不再手抄两个地址（[§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)） |

> **两个 `--listen` 缺省都是 127.0.0.1**(data 50052 / meta 50053):生产必须显式给 `0.0.0.0:<port>`,否则客户机连不上。

### 5.3 生成共享 token(强烈建议)

```bash
sudo mkdir -p /etc/grovefs
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
sudo chmod 600 /etc/grovefs/grovefs.env
```

同一个 `grovefs.env` 分发到每台节点(root-owned 0600);三方(两 server + 所有客户端)token 一致。空 token = LAN-trusted 无鉴权,仅限完全可信内网;帧协议不加密,TLS/隧道属未实现项。

### 5.4 中心节点:systemd 常驻三个服务

两个 server 都是前台阻塞式,SIGTERM 即干净退出,`Type=simple` 直接托管；manager 也是同一形态，它不在 IO 路径上，故同一个单元文件形状：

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

> **为什么必须加 `LimitNOFILE=65535`：**systemd 的 `DefaultLimitNOFILE` 是 **1024**（`/etc/systemd/system.conf` 里注释确认）。当客户端用 `cp -r` 往挂载点批量拷上万小文件时，FUSE 多线程（默认 `--threads 4`）并发派发写请求 → data-server 同时打开多个 block 文件 + 维护 TCP 连接 → 撞上 1024 即返回 **EMFILE（Too many open files）**。meta-server 同理（PG TCP 连接 + 并发 RPC 线程）。**修复只需这一行**：给两个 unit 的 `[Service]` 段加 `LimitNOFILE=65535`，然后 `daemon-reload + restart`。不需要改全局 `system.conf`（影响面太大）。验证：`cat /proc/<pid>/limits | grep open` 应显示 65535。挂载进程同理——若不走 systemd 而手动 `grovefs mount`，先 `ulimit -n 65535` 再挂。**并发挂载容量实测**（同一笔 fd 预算的另一面）：默认 1024 下，meta-server 约 **180** 个并发挂载即撞墙（≈5 fd/挂载：事件订阅 + 工作连接 + 线程相关句柄），data-server 约 **470** 个。**撞满处的失败形状**：起不了线程、开不了读连接都不向上抛——epoll 接管失败就退回每连接一线程，读路径降级成空结果并打一行 `meta engine: cannot open a read connection`。一帧内 panic 放大成整平面故障这条路另有闸：派发过 `guarded()`（一次 `catch_unwind`，panic 只断这一条连接），取锁过 `locked()`（带毒的锁照旧放行），接住的次数进 `store.info` 的 `framePanics`，推导与实测见 `docs/adr/0009-epoll-frame-isolation.md`。**循环线程自己那几格也包了闸**，按损伤范围分四层：按 fd 的一步（读帧、写队列 flush）炸了就把那一条连接收走，日志留 `loop step … connection dropped`；没有单一 fd 归属的一格（`accept`、超时裁决）只记一笔并放弃本轮，下一轮电平触发重做；脏队列那一格会把没排完的号码放回队列，应答不丢；最外层护住线程本身，退出时留下一行 `loop stopped for this port`。接住的次数进 `store.info` 的 `loopPanics`，与 `framePanics` 分两枚，因为两种 panic 的损伤面不同（一条连接的应答 vs 一条循环手上的全部连接）。这道闸的净代价中位 **Δ+0.002 ns/事件**（同一构建、200 万次交错对照，两臂同速），连接建立与稳态查询的三档 A/B 分辨不出；分层理由、顺序契约与否决项见 `docs/adr/0011-epoll-loop-panic-isolation.md`。**fd 预算花完时的新连接被取出来明确拒掉**：付掉一只预留 fd（`/dev/null`）换一次 `accept` 的机会，该 socket 挂 `SO_LINGER{1,0}` 后立即关闭 → 客户端拿到 `ECONNRESET`，而不是挂在「连上了但永远没人应答」上；已建立的连接继续正常应答，释放出 fd 即恢复接受。每一笔拒绝留一行 `fd limit reached, connection reset (refused #<n>; raise LimitNOFILE)`，累计次数进 `store.info` 的 `fdRefusals`（起不了线程是另一行诊断、另一个计数 `spawnRefusals`）；两个面（默认 epoll 与 `GROVEFS_META_THREADS=1`）必须是同一个形状。实测于 `RLIMIT_NOFILE=128`：epoll 面第 **85** 笔、线程面第 **46** 笔给 reset，两面各留 6 行拒绝诊断（序号与行数互证），释放后恢复。那只预留补不出时（预算紧到连一个 fd 都腾不出来）退化成只留一行 `accept failed ... (fd limit; raise LimitNOFILE)`——出现那行就是提醒真正的修法仍是 `LimitNOFILE`。手法、三次失效史与否决项见 `docs/adr/0010-fd-ceiling-refusal.md`。`LimitNOFILE=65535` 后四机实测 **1000 并发挂载全绿**（meta RSS 131 MB、负载 0.43、失效推送正常），按 5 fd/挂载外推下一墙约 **1.3 万**挂载；每挂载客户端内存 ≈ 6.5 MB。

### 5.5 客户机:模板挂载单元(一个 view 一个实例)

mount 单元带 `--foreground` 保持进程附着(`Type=exec` 要盯住服务进程本体),内置 SIGTERM 处理:`systemctl stop` 会自动 `fusermount -u` 干净卸载,不留死挂载。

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

> **视图先在哪建、客户端才能挂**：`grovefs mount --view alice` 只认**已存在**的视图，挂载从不替你立视图（名字不存在直接被拒）。所以每个 `grove-mount@alice` 启动前，`alice` 必须已在元数据后端建好——SQLite 部署在中心节点跑 `grovefs view --meta-dir /data/cluster create --view alice`（该命令直写 `/data/cluster/meta/alice/alice.db`，必须在能碰该文件系统的那台机器上执行，**不是**发给 meta-server 进程代建）；PG 部署把 `--meta-dir` 换为 `--meta-store postgres://…`，在任何连得上 PG 的机器上建皆可挂载单元本体的写法两档完全一样（客户端只面向 meta-server 的 TCP 坐标，不感知后端）。详见 [§14.0.1](#1401-哪些操作会生成「基视图」：正本的四条入口与三种假象)。

> **uid 两件事**(见 [§11.1](#11-·-共享视图与权限模型-·-进阶)):systemd 默认以 root 起挂载,上报 uid=**0**——无白名单约束时 root 放行即可访问;要其他用户也能访问挂点,加 `--o allow_other` 并在 `/etc/fuse.conf` 打开 `user_allow_other`。

> **两处「看起来是 POSIX 但不是」的边界(实测确证)**:① **权限位存储、显示、不强制**——`chmod`/`ls -l` 如实记录 `node.mode`,但挂载准入不看树内 mode:同 uid 对 `chmod 444` 的文件追加写仍 `rc=0` 且字节落盘;真正的访问控制是 token/API key、`--ro` 挂载、`allow_other` 可见性与本机 OS 权限,不要把 `chmod` 当视图内隔离手段。② **稀疏洞不省盘**——后端按完整对象存字节,`truncate -s 1M` 后 `st_blocks*512 == st_size`(`size=1048576 blocks=2048`,无洞);稀疏镜像文件不会少占网络/磁盘。均为设计取舍,见 USAGE.md §5.1。

> **换用可逐台撤销的凭据（API key）**：共享 token 要踢掉一台机，得轮换口令并断开所有人；API key 一把只属于一个挂载进程，`grovefs apikey revoke` 单踢一台。 **改动共三处**：① 两个 server 的 `ExecStart` 各加 `--require-api-key`（data-server 若元数据根不等于首个 `--data-dir`，另加 `--meta-dir` 指到元数据根，它要知道去哪查 key 注册表）；② 客户端挂载单元把 `--token ${GROVE_TOKEN}` 换成 `--api-key ${GROVE_API_KEY}`；③ 在中心节点给每台机铸一把 key：`grovefs apikey --meta-dir /data/cluster create --label <主机名> --for mount`，把输出的 `id:secret` 写进与服务端同一份 root-owned 0600 的 `grovefs.env`——密钥因而进不了 `ps` 可见的 unit 文本。 **被踢后的真实行为（实测）**：key 被撤销后，该挂载在首个服务端往返上打印服务端拒因，随即**干净自卸载并以退出码 0 结束**——这是一次有意的收手而不是崩溃，所以 `Restart=on-failure` **不会**重拉，unit 落 `inactive (dead)`；要察觉「被踢」，看 journal 里那行拒因，或给 unit 挂 `OnFailure=`/`ExecStopPost=` 告警。拿被撤销的 key 重新挂载则 fail-fast。若希望运维重铸新 key 后该机自动接回，改用 `Restart=always`。 **影响范围**：只影响被撤销的那一个挂载；服务端逐调用查同一份 key 注册表，其他主机的挂载全程不受波及。

#### 挂载多线程与服务端并发模型

| 组件 | 并发机制 | 可调参数 | 说明 |
| --- | --- | --- | --- |
| **客户端 FUSE 挂载** | fuser 0.18 `n_threads`：每线程独立 `/dev/fuse` fd（`clone_fd`，内核 4.5+），并发派发请求不串行 | `mount --threads N`（默认 4，0=单线程） | 小文件密集写（`cp -r` 万级）或分布式锁等待场景可调到 8–16；边际收益递减，用 `bench_threads.sh` 定拐点 |
| **data-server（数据面）** | **每连接一线程**（thread-per-connection）：客户端用连接池向同一服务发多路并发请求，每新建一条 TCP 连接即 spawn 一个处理线程 | 无独立 `--threads` 参数 | 并发度由**客户端连接池大小**（= mount `--threads` 产生的并发请求数）决定。**服务端 fd 预算**（`LimitNOFILE`）同时供 TCP 连接与对象句柄缓存使用：句柄缓存上限约为软限的 **3/4**（多个 `--data-dir` 之间均分，满了按最冷淘汰），因此**对象数增长不再积累占用 fd**；实际瓶颈在磁盘 IO 和网络带宽 |
| **meta-server（挂载面 + 治理面）** | **事件循环 + 有界 worker 池**：每个端口 `LOOPS = 2` 条 epoll 循环线程只做 accept / read / 帧切分 / 写队列 flush 与连接生命周期，攒出一个完整请求帧再交给 `GROVEFS_META_WORKERS` 条 worker（默认 8）去跑后端调用；一条连接同时最多一个在飞请求（帧协议每连接严格 FIFO、无 request id，`busy` 未清时新帧只排队） | `GROVEFS_META_WORKERS`（1–1024，默认 8）；`GROVEFS_META_THREADS=1` 或非 Linux 构建退回每连接一线程 | worker 数就是**同时在飞的后端调用数，与连接数无关**：挂上不写的挂载、还没到点的续租、订阅连接从「一条 OS 线程 + 8 MiB 栈」变成「一份缓冲区」，并发度仍由**客户端连接池大小**（= mount `--threads` 产生的并发请求数）决定。挂载面与治理面是不同的信任边界，**各起一组循环**，所以一个慢治理调用拖不住挂载面；`serve_runtime` 的启动横幅按端口报出真实形状（`meta-server: mount plane on epoll (2 loops, 8 backend workers; …)`）。服务端 **fd 预算**（`LimitNOFILE`）照旧同时供 TCP 连接与后端句柄使用；每一帧的派发过一层 **panic 隔离**（`guarded()`），一条连接的 panic 只断这一条连接、worker 接着取下一件事，接住过的次数就是 `store.info` 的 `framePanics`。这层闸的净代价实测 **4.70 ns/帧**（范围 4.10–5.20；同一构建内 `guarded` 12.43 对直调 7.73、n=2 000 000/趟），端到端 A/B（8 条连接各 20 万次属性查询）分辨不出：中位 8.214 µs/次 对 8.143 µs/次（+0.87%），而单趟抖动的 sd 就有 0.659 µs；4.70 ns 占一次 epoll 往返的 **0.06%**；推导与否决项见 `docs/adr/0009-epoll-frame-isolation.md` §4。循环线程本身（accept、读帧、帧切分、写队列 flush、超时裁决）另包一层按损伤范围分四层的 **循环级 panic 隔离**：按 fd 的一步炸了就 `retire` 那一条连接，无单一 fd 归属的一格记一笔并放弃本轮（下一轮重做），最外层护住线程本身；接住过的次数就是 `store.info` 的 `loopPanics`，净代价中位 **Δ+0.002 ns/事件**（同一构建、200 万次交错对照），端到端三档 A/B 分辨不出，见 `docs/adr/0011-epoll-loop-panic-isolation.md`。同一笔 **fd 预算花完**时是另一种失败：它发生在 `accept` 之前，所以新连接被**取出来明确拒掉**（付掉一只进程级预留 fd 换一次 `accept`，挂 `SO_LINGER{1,0}` 立即 RST），每笔留一行 `refused #<n>` 诊断，计数见 `store.info` 的 `fdRefusals`；连接建立成本的三档 A/B 参照列与手法失效的三轮实测见 `docs/adr/0010-fd-ceiling-refusal.md` |
| **PG 连接池**（meta-server → PG） | meta-server 内部为每个视图 schema 维护 PG 连接；读用只读池（默认暖地板 4 连接）；写走 SERIALIZABLE 池 + SSI 重试 | PG 端 `max_connections`（默认 100）；compose 可调；地板 `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_READ_POOL`（各 0–64）与保留上限 `GROVEFS_PG_*_POOL_MAX`（或 `meta-server --pg-*-pool[-max]`）调每视图池形状，`--pg-pool-idle-secs`（默认 60s）收回地板以上，`--engine-idle-secs`（默认 300s）回收整台引擎的池 | 单 mount 产生的 PG 连接远小于 100；多视图并行时看 PG `pg_stat_activity` 确认不超——卸载且静默后连接应自行回落，不回落即驱逐被关（`0`）。注意**突发峰值可以高于上限**（上限只定“留多少”，池空仍按需建连），容量按「地板 + 突发并发」算 |

**实操总结**：大批量拷贝出现 `Too many open files` → 先确认 data-server + meta-server + mount 进程三者的 `LimitNOFILE`（或 `ulimit -n`）≥65535；如果吞吐仍不够，把 `--threads` 从 4 调到 8。数据面（`data-server`）不需要特殊配置，它按连接起线程；挂载面/治理面（`meta-server`）的线程数不随连接数涨——每端口 2 条 epoll 循环加默认 8 条 worker，要改并发上限就设 `GROVEFS_META_WORKERS`（启动横幅会报出实际形状）。**这个数不是越大越好**：并发落在同一份存储上时，默认 8 实测比 32 快约 7 倍（同视图 128 连接：8.845 对 64.505 µs/请求），多出来的 worker 只是在同一份存储的锁上排更长的队。反过来，「每连接一线程」那一面只在低并发且每条连接互不共享存储时更快（1.5–2.8 倍），并发一发宽且落在同一份存储上就掉到 epoll 面的 10.6–18.2 倍耗时（同视图 128 连接：160.871 对 8.845 µs/请求），挂载侧同形（同一棵树 12 288 项、48 并发热扫：0.032 s 对 2.552 s，第二遍 0.033 对 2.668）。两列实测与推导见 `docs/adr/0009-epoll-frame-isolation.md` §4 ④⑤。

### 5.6 防火墙:只对内网段开两个端口

```bash
sudo ufw allow from 10.0.0.0/24 to any port 50100 proto tcp
sudo ufw allow from 10.0.0.0/24 to any port 50110 proto tcp
# 用了挂载引导（§4.2）就多一个：节点与客户端都要能达它，meta/data 面本身不依赖
sudo ufw allow from 10.0.0.0/24 to any port 50055 proto tcp
```

### 5.7 验收清单(逐条打勾)

- ① `systemctl is-active grove-manager grove-data-server grove-meta-server` 三个都 active;`ss -lntp` 三个端口(50055/50100/50110)都在听。
- ② `findmnt -T /mnt/alice` 显示 `grovefs:alice`(FUSE)。
- ③ 新视图开箱即用:先在中心 `grovefs view --meta-dir /data/cluster create --view carol`(视图只能显式建，直接挂会在 `M_OPEN` 被拒)，再 `systemctl start grove-mount@carol`；库落在 `/data/cluster/meta/carol/carol.db`。
- ④ 跨客户端实时可见:客户机 A `echo hi > /mnt/alice/from_a.txt` → 客户机 B 立即 `cat` 同内容,不等轮询。
- ⑤ 分布式锁跨机:A `flock -x /mnt/alice/lk -c 'sleep 30' &` → B 的 `flock` 阻塞到 A 退出。
- ⑥ 字节在中心不碰客户机盘:`find /data/cluster/blocks -type f | head` 见 UUID 对象随写入增长(`ls blocks` 列的是 256 个桶目录)。
- ⑦ 数据服务重启透明:`systemctl restart grove-data-server` 后客户机 IO 自动重连(resilience 证明)。
- ⑨ 挂载引导(§4.2，必需):`grovefs manager status --server <mgr>:50055 --join-key-file /srv/mgr/manager/join.key` 列出 define 声明的**全部**成员(roster 是声明集不是健康子集);杀 `grove-manager` 只让**新**挂载 fail-closed,已有挂载照旧。
- ⑧ 卸载干净:`systemctl stop grove-mount@alice` 后 `findmnt` 不再出现 grovefs。

### 5.8 HA 主备拓扑部署

要点:两台 meta-server 用**各自独立的 `--meta-dir`**(快照复制,不是共享盘!`blocks/` 才是共享的——roster 解析出的 data 地址在故障转移期间不变,始终指向同一组 data-server):

```text
# nodeA(10.0.0.5):primary;nodeB(10.0.0.6):standby —— 同样写成 systemd unit,只改 --meta-dir/--listen/--role/--peer
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111 --token $TOK
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110 --token $TOK
# 客户端故障转移列表;
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token $TOK -m /mnt/alice
```

> **为什么要 `--witness`**：只有一主一备两台节点时，若它们之间网络割裂，两半会各自认为自己是主、同时往同一批内容盘双写（CAP 硬边界，没有第三方就防不住脑裂）。`--witness` 指定 **奇数个（推荐 3）主备都访问得到的 `data-server` 作独立仲裁者**：每个仲裁者持久持有一个单调递增的 fence token（盘根 `.fence_token`，重启不清零）；自称为主的 meta-server 必须拿到严格多数派 `N/2+1` 个仲裁者的有界租约（默认 3s，其间 token 被它顶高）才能写；旧租约未到期别人抢不走，同一时刻至多一份活租约——这就把双写闭合。被 fence 的过期一方（及其旧客户端）的写帧被门控拒 `EROFS`，封帧会向权威重取 epoch 后自动重试一次。**宕掉少数**仲裁者仍能组多数续租、不冻写；失去多数才 fail-safe 冻结（宁停写不双写）。 **为什么必须与内容盘同节点部署**：除了元数据面 fence，写数据帧还带着 epoch 由 `data-server` 按 token 门控——但 token 只会被**在 `--witness` 列表里**的那次多数派投票顶高，列表外的盘恒为 0、数据面门控对它永不生效，只剩元数据面一道防线。所以规则是一句话：**客户机实际写入的每个 `data-server`，都要进 `--witness` 列表**，凑不够奇数就在别的机器上加纯仲裁实例。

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

> **验收走查（逐拍）**：① 杀主：`ssh nodeA systemctl stop grove-meta-server`；② 数秒内（旧租约 ≤3s 到期后才可抢占）看备侧日志：`ssh nodeB journalctl -u grove-meta-server -n5` 出现 `meta HA: promoted to primary at epoch N`；③ 客户机无感：roster 解析出的 `meta` 列表自动故障转移到 10.0.0.6:50111，`echo ok > /mnt/alice/probe.txt` 照常落盘；④ 旧主回来：`ssh nodeA systemctl start grove-meta-server`——仲裁者 token 已 ≥ 它的 epoch，claim 被 fence，自动降级为 standby，全程始终只有一主。机制推导与回归实证（`test_ha.sh` 段 9–11）见 [§18](#18-·-高可用：meta-server-主备与-fencing-·-专家)。

### 5.9 PostgreSQL 后端（只改 meta-server 一处；逐步演练见 · [§6.4](#6-·-六个场景：照着抄即可-·-入门) · ）

```bash
# 1) 建库并给连接角色建 schema 的权限(视图 schema 由 view --meta-store … create 显式建,无需预迁移)
createdb grovefs
psql -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grovefs;"
# 2) --meta-store 与 --role standby/--peer/--witness 互斥,同时给会启动即 fail-fast
$Y meta-server --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs --listen 0.0.0.0:50110 --token $TOK
```

PG 是一次**服务端换芯**：整套部署只改 meta-server 的启动行，客户端完全不感知。只想按 PG 从头走一整条（部署 → 使用 → 运维 → 验收）见 [§6.9.2](#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）)；换完了什么、没换什么，对着下表看：

| 东西 | SQLite（默认） | PostgreSQL（`--meta-store`） |
| --- | --- | --- |
| 客户端挂载命令 | **一字不变**（[§11.1/§11.2](#11-·-共享视图与权限模型-·-进阶)）——客户机不装 PG、不持连接串；凭据只存在于跑 meta-server 的那一台机上 |  |
| 视图树存哪 | 一 view 一个 `<meta-dir>/meta/<V>/<V>.db` 文件 | 一 view 一个 `grovefs_v_<hex(view)>` schema（如 `alice` → `grovefs_v_616c696365`），由 `view --meta-store … create` 显式建出 |
| 内容字节 | 不变——仍在 data-server 的 `blocks/` 里，与元数据后端选哪种完全无关 |  |
| 控制面（key / 视图定义 / 审计） | 本地 `api_keys.db` + 各视图的 `.layout` 定义（nested 落基视图目录，flat 在 `meta/views/`） | 共享 schema `grovefs_control.api_keys`/`view_defs`/`mcp_calls`，**本地不落任何控制面文件**（`control` 套件实证） |
| 高可用 | grovefs 自研快照主备（`--role`/`--peer`/`--witness`，§5.8） | 交给 PG 自身：流复制 / `pg_basebackup` / PITR（§16.3）。两套是**二选一**：`--meta-store` 与 `--role standby`/`--peer`/`--witness` 同时给，启动即 fail-fast |
| PG 连接占用 | 无此概念（每视图只是一个本地文件句柄） | 挂载中的视图默认各占 8 写 + 4 读连接（暖地板）；卸载静默后由 `meta-server --engine-idle-secs`（默认 300s）回收，下次访问自动重开——**常驻连接只跟“最近活跃视图数”成正比**，视图总数不再被 `max_connections/12` 封顶（`evict` 套件实测：6 视图 76 连接→回收后 4）；挂着但没人读写的视图连地板都占着，这一块由 `--pg-*-pool` 把地板调低、静默过 `--pg-pool-idle-secs` 自动收回（实测空闲 12→3 条、create-heavy 吞吐不变）；活跃集仍超时上多实例注册表+放置（[§24.4](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶)）。**控制面按进程计，不按表计**：一个 meta-server 对一个控制库常驻 1 条连接（视图定义 / 密钥 / 网页账号三家共用同一把池），分片放置按需至多 `SHARD_POOL_MAX = 2` 条、仅在真有挂载时——实测一台带分片环、无挂载的实例，该库空闲后端数 1，突发时该池保留至多 `CONTROL_POOL_SIZE = 4` 条；这个上限与文档的对账由 `pg_store::pool_tests` 的账目闸门钉住（`tests/control_pool.rs` 钉住三家 + 第四家消费者同一个数） |
| 备份 | 冷拷 `<V>.db` 或 `VACUUM INTO`，另备 `blocks/` | 单实例一次 `pg_dump` 覆盖视图树+锁+控制面；多实例逐实例各一份（控制面实例那份含放置表与控制面，跨库 fork 的树随所在分片那份）；`blocks/` 仍单独备（§16.2） |
| 引用计数账本 | 本地 `meta/_control/refs.db`（一节点一份） | 共享 schema `grovefs_refs`（`grovefs_refs.holders`） |
| 单视图元数据搬运（`view export` / `view import`） | 可用：树就是一个 `<V>.db` 文件，导出即读它 | **可用**：REPEATABLE READ 只读快照把 schema 导出成与 SQLite 档逐行同形的宿主无关 JSONL；导入单事务重建（失败整体回滚、新建 schema 一并 DROP），`--as-fork` 写 `fork <base>` 定义（`xfer` 套件 PG 档实证）。整库级备份另用 `pg_dump` / 逻辑复制（§16.2） |
| 尚未提供的操作 | —（本节命令全部可用） | `gc --apply`（就地形态）、原生 HA 均按“拒绝而非降级”给出点名文案。零拷贝 `import` 不在拒绝之列：它把节点写进 PG 的 `node` 表、字节仍硬链进执行机的 `--data-dir/blocks/`。**可用的**：`view fork`/`view graft`（`INSERT … SELECT` 跨 schema 整树复制 / 挑子集重发 id，同事务订账本；多实例档 `--pg-instance S` 改走源库快照 → 目标库逐行写，持有记回基视图所在实例）、`view export`/`view import`（REPEATABLE READ 只读快照导出宿主无关 JSONL；导入单事务 DELETE→INSERT→校验→抬序列→修账本，`--as-fork` 写 `fork <base>` 定义）、`view rm --base`（事务性销账 + `DROP SCHEMA` + 字节回收）、`refs rebuild`（按存活树重算 `grovefs_refs.holders`，多实例逐实例求和）、`view define/alias/rm --name`、`apikey`、`mcp`（§13.3；`forksrv`/`xfer` 套件 PG 档实证）；多实例注册表下另有 `view create --pg-instance` 钉住与 `view move` 搬家（[§24.4/§24.5](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶)） |

> **最容易踩的两个坑**：① **控制面必须指同一个 URI**——PG 部署下跑 `view`/`apikey`/`mcp` 若不带 `--meta-store postgres://…`（或 env `GROVEFS_META_STORE`，见 [§9.4](#94-能配哪些键（一张对照表）)），治理动作会写进一份服务端永不在看的本地文件：铸出来的 key Mount 不认、定义的透镜不成形。② **挂载不会替你建 schema**——PG 下基视图要显式 `grovefs view --meta-store <同一个 URI> create --view V`；schema 不存在时 `M_OPEN` 直接拒绝并提示这条命令。存量 SQLite 树的数据按 [§6.4](#6-·-六个场景：照着抄即可-·-入门) 的单向搬移步骤迁移。

### 5.10 多 meta-server 分片（一台 PG 控制面，N 个 meta-server 进程）

§5.8 让**一台** meta-server 有一主一备，§5.9 让**一台** meta-server 把 schema 摊到多个 PG 库；这一节解决第三根轴——**一个 meta-server 进程**本身扛不住：每视图常驻的树引擎与它的连接池、挂载握手与逐 op 的元数据服务、还有它自己磁盘上的 `meta/`。做法是把「哪个视图由哪个进程服务」记在控制面 PG 的 `grovefs_control.meta_placement` 一行里（读写按该库的 advisory lock 序列化），N 个进程各持一部分视图树，客户端仍只连一个入口：被连上的那台若不服务该视图，就在 `M_OPEN` 上回 `E_SHARD` 加上 home 地址，客户端重拨那一台。**放哪台是记录出来的，不是算出来的**。

> **先分清三个都叫「分片」的东西**：本页的**视图分片**分的是「谁服务这棵树」（多个 meta-server 进程）；[§24](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶) 的 **PG 多实例放置**分的是「这棵树的 schema 在哪个 PG 库里」（一个进程内部的多个库）；[§13](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) 的 **数据条带**（`ShardedBackend`，`--data-dir` 多成员）分的是**内容字节**。三者互不替代，可以叠加。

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

- **环文本就是分片身份**：`--shard-ring` 的每一项是另一个 `meta-server` 进程，表里存的是**名字**，地址只是它当前指向哪台——重排环、改端口都不动一个字节。单节点环（`--shard-ring m1=x`）不查任何表，行为与不写这个 flag 完全一致，所以可以先写进 unit 文件再加节点。`--shard-id` 说本进程是哪一项（名字、下标或它携带的地址），没给就用 `--advertise-addr` 找；都对不上就**启动失败**而不是猜。
- **一个环条目也可以是一对 HA 主备**（`m1=10.0.0.1:50053+10.0.0.2:50053`）：这就是 §5.8 与本节叠加的形状——`E_SHARD` 把整串 `a+b` 交给客户端，挂载既有的故障转移逻辑接管，分片不需要一套新的故障转移代码。
- **分片键是别名解析后的物理 base 视图名**：一个 base 套出的 lens / fork / alias 永远跟着同一棵树走，不会成为它的第二个放置。
- **没有 `--shard-total` 一致性哈希**，是有意的：加节点若会改判既有视图的归属，被点到的实例手里并没有那棵树——SQLite 后端下是一个打不开的挂载，共享后端下是一个空 schema 被当成视图建出来。扩容因此是一条运维动作，只发生在人点名的视图上。
- **治理动词跨实例只拒绝、不代办**：`--control-plane` 让**定义**从每台都可见，于是 `view_exists` 在远端也是真——不拦就会在同一个名字下建出第二棵树，而那是后面没有任何动词能修好的结果。所以非 home 实例上的 `view create` / `view rm --name V --base` 直接拒绝，并点名该找哪台。
- **`view move --to-meta` 在 TARGET 的控制端口上执行**：要为新家答复的那个进程才有权声明「这棵树我打得开」，它探测通过才写行。共享后端（PG / treedb）下这是一次**改行、零复制**；SQLite 树搬不动，当场拒绝并指向 `view export` / `view import`。行改写后旧实例在下一次清扫内丢掉这棵树，而**已建立的挂载会跟着走**：下一次 op 撞上 `E_SHARD` → 采纳新 home、清连接池、重握手并**重放那个 op**，不需要 remount。
- **treedb 作树后端时必须另给 `--control-plane`**：引擎不是控制面，放置表只能落在 PG。持有某视图的实例自然持有该引擎的连接——环条目就是进程，进程就是持连接者。

> **验收清单（逐条）**：① 两台启动横幅都出现 `sharded across 2 meta-servers`，且 `--shard-id` 各不一样；② `psql -c "SELECT * FROM grovefs_control.meta_placement"` 每个 base 视图一行、`meta` 列是环里的名字（实测回显 `va|m1|sqlite (local)` / `vb|m2|sqlite (local)`）；③ 对着**错的那台**建同名视图被拒（`view 'va' is placed on meta-server 'm1' (mount address 10.0.0.1:50053)`），拒因同时落审计；④ 客户端挂载不带任何分片参数就能挂到别人的视图（`E_SHARD` 跟跳，上限 3 跳、带环路检测）；⑤ 移动之后旧挂载的下一个 op 仍看得见数据（实测：搬运后 `readdir` 同时列出搬之前与搬之后建的目录）；⑥ `store.info` 的 `shard` 块给出 `self`/`addr`/`ring`/`backend`/`controlPlane`/`sweepMs`/`placementRows`/`orphanViews`/`homeMismatch`/`evictedTotal`/`lastEvictedAt`/`warmSessions`/`warmSessionCap`/`coldOpens`/`warmHits`/`shedSessions` 与每节点 `{name, addr, views, rows, here, lastUpdatedAt}`——`views` 按去重后的物理 base 树计数（一个 lens 与它的 base 是同一棵树），`rows` 仍是原始行数（派生行本身就是破损现场，不能折掉），指向环外节点的行进 `orphanViews` 而不进任何节点计数，`lastUpdatedAt` 按 instant 比较、发出表里的原文；`homeMismatch` 说出「表已点名对家、本进程还开着引擎」的视图名，一次搬家后到下一次清扫之间恰有一条是正常态；`evictedTotal`/`lastEvictedAt` 给的是清扫**已经做过**的事（本实例放手的树数与最后一次的时刻，从未发生就是 `0`/`null`），同一件事也打在驱逐那一行上，点名视图与目标实例。`warmSessions`/`warmSessionCap`/`coldOpens``warmHits`/`shedSessions` 这五枚说的是另一件事：放置表的读走**每进程两条暖会话**的池，并发超过两条的那次挂载是**当场新连、归还时关掉**（`shedSessions`）而不是留下一条连接，所以这条路径的连接数是部署的形状、不是流量的曲线；`warmSessions` 在任何时刻都不许超过 `warmSessionCap`。池里的会话在服务器上自报 `application_name = grovefs-shard`——`pg_stat_activity` 是唯一能回答「哪条道占着我的槽」的地方，而没名字的会话和别人的会话看起来一模一样。实测：六路并发挂载打两条上限的池，六次全部成功，服务器侧该名的后端数回到两台实例的预算内（`tests/shard_routing.rs::a_burst_above_the_warm_cap_is_served_without_growing_the_lane`，具体到某一次取用的是暖的还是新连的，本轮实跑读数 `warm=2/2 cold=4 hits=28 shed=2`——这四个数每次跑都会变，钉住的是前一句那个不变量）；策略本身由 `remote::meta::shard::tests` 三条单测钉住，因为「哪一次取用落在哪一半」是调度的问题，不能拿去断言。⑦ 同一视图上并发两次 `view move`（两个线程各打自己那台的控制口）之后表里**恰一行**，`(meta, store)` 属于同一个进程，落败那台的 `residentEngines` 在下一轮清扫内归零、在它上面挂载仍被指引到胜出那台；⑧ 把 `meta_placement` 的 `store` 列改成这台进程不服务的后端，环里每个入口的挂载都被拒（拒因点名那个后端与 `--meta-store` 这条修法，且跨重定向不改写），表一行没动，改回后挂载立刻恢复。⑨ 治理回包是**一个逻辑行**：终端之外没有第二次折行（`cli_style::width()` 在非 tty 时返回 `usize::MAX`，`ui::wrap` 原样透传），所以 `M_OPEN` 拒因、`view` 三动词的建议、`store.info` 与审计 detail 都按单行写，源码侧由 `msg_shape_tests::server_replies_are_single_line` 钉住，端到端侧由 `tests/shard_routing.rs` 的 `one_line` 逐条断言；CLI 自己的 flag 拒绝由 `tests/cli_msg_shape.rs` 起二进制读 stderr 钉住——量的是编译进去的字符串，两格的手折也测得到。非 home 实例的 `residentEngines` 不因别人的挂载而增长。实测代价（loopback、两台 meta-server + 一台本机 PostgreSQL，三轮连跑，`tests/shard_routing.rs` 打印）：自家视图挂载 **4.86 / 5.92 / 4.86 ms**，需要被指引一次的视图 **8.17 / 8.86 / 7.71 ms**——多一条主键读 + 一次额外握手，只在建立挂载时付一次；行改写后旧实例放手 **4.800 / 4.785 / 4.794 s**（贴着默认 `--shard-sweep-secs 5`=5000ms 的上界；同一个动作配 `--shard-sweep-secs 1` 实测 **0.783 / 0.810 / 0.799 s**——那个窗口是配置出来的，不是常量；配 `0` 启动直接拒绝，因为永不重读放置表就是双写），已建立挂载跟上这一跳 **60.8–63.5 ms**。

> **三个坑**：① **治理口不是挂载口**——环里存的是 `--listen`（挂载）地址，被拒时给出的提示指向的是该实例**自己的 `--control-listen` 端口**，别把横幅上那个挂载端口抄进 `--control-server`。② **控制面 PG 是「能否新建挂载」的故障域，不是「数据是否可读」的故障域**——PG 不可达时新的 `M_OPEN` 一律被拒（「哪台服务这个视图没有定论，拒绝猜」），**已建立的挂载继续服务**，清扫读不到表时保持现场不动。③ **环里少了一个名字不是自动顶上**——指向已退役实例的行是错误，要么人搬走，要么把那台加回环。

为什么路由是「指引」而不是「代理」、为什么归属必须落在 PG 而不是哈希环、八行组合矩阵（分片 × 单实例 / × HA / × PG 多实例 / × 共享 PG / × SQLite 树 / × treedb / × 无 PG 控制面）与故障域推导，见 `docs/adr/0006-view-sharding.md`。

[← 上一章**§4 生产拓扑**](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门) · [下一章 →**§6 六个场景**](#6-·-六个场景：照着抄即可-·-入门)

## 6 · 六个场景：照着抄即可 · 入门

> **本章目标**按 8.0 场景表挑一条路照抄并验收。**前置**§2 已跑通最小集群（或 §5 已部署）。**可跳过**已部署好、只查某个变体 → 8.0 表直接跳对应小节。

这一章是操作手册而不是原理说明：每条命令能直接贴，每步都给验收方法和失败原因。默认拓扑是三台机器（1 台存储 + 2 台客户端），本机全栈场景（两个服务与客户端同机）会明确标出只需 1 台。

```text
              存储服务器 192.168.1.10
   data-server :50100 → 字节存 /data/blocks/
   meta-server :50110 → 权威树存 /data/meta/share/share.db (默认 embedded SQLite,无需装数据库)
        ▲ 读写(客户端A)                    ▲ 只读(客户端B)
 客户端A 192.168.1.11 → /mnt/da     客户端B 192.168.1.12 → /mnt/db
        两台同 --view share → 同一棵树,A 写 B 秒可见
```

### 6.0 先选场景，再动手

| 场景 | 你要做的事 | 需要几台 | 去哪节 |
| --- | --- | --- | --- |
| A本机最小集群 | 一台机器上起两个服务再挂载，10 分钟跑通读写 | 1 台 | [§2 快速上手](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) |
| B中心共享 | 存储机 + 一写一读两客户端（含安装、systemd） | 3 台 | 8.1 → 8.2 |
| C权限管理 | token / 视图绑定 key / 只读 key / 撤销与审计 | 3 台 | 8.3 |
| D换数据库 | SQLite → PostgreSQL（含控制面） | 3 台 + 1 个 PG | 8.4 |
| E高可用 | 主备切换演练 | 4 台 | 8.5（原理见 §18） |
| F运行维护 | 巡检 / 备份 / 恢复 / 升级 | 任意 | 8.6（详表见 §16） |
| G按后端整条走 | 只用 SQLite 或只用 PG，从部署→使用→运维→验收一整条照抄 | 1–3 台（PG 档另加 1 个 PG） | [§6.9](#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）) |

全章统一约定，照抄时只换 IP 与路径：

| 记号 | 本案例取值 | 说明 |
| --- | --- | --- |
| 存储机 | `192.168.1.10` | 跑 `data-server` 与 `meta-server` |
| 客户端 A / B | `192.168.1.11` / `.12` | A 读写，B 只读 |
| `/data` | 存储机数据根 | 服务首次启动自动建 `blocks/` 与 `meta/` |
| `$TOK` | `/etc/grovefs/grovefs.env` 里的 `GROVE_TOKEN` | 三台一致；不设 = 内网免鉴权 |
| 端口 | data `50100` / meta `50110` | 默认只监听 `127.0.0.1:50052/50053`，跨机必须显式写 `0.0.0.0` |

**“数据库用 sqlite3”到底是什么意思？（不用装任何数据库）**

GroveFS 默认元数据引擎就是 SQLite，`rusqlite bundled` 把 SQLite 源码编进了 grovefs 二进制——进程内引擎，不是需要安装、启停、调优的数据库服务。权威树就是一个普通文件 `/data/meta/share/share.db`（加 WAL 伴生文件）。

**不要**给 `meta-server` 传 `--meta-store`（传了才切 PostgreSQL）；**有写活动时不要用 sqlite3 CLI 打开或裸拷该文件**，备份按 §16.2 的冷拷五步做（恢复看 §16.3）。

### 6.1 场景 B 基线：三机共享（装 → 起服务 → 常驻）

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

目录布局：`/data/blocks/` 存字节（UUID 对象、256 桶），`/data/meta/share/share.db` 存目录树（+WAL 伴生文件），`api_keys.db` 用过 `apikey create` 后才出现；目录项持 `data_ref` 指针关联字节。env 用 scp 分发到两台客户端（`chmod 600`），三处 token 一致。不传 `--meta-store` = embedded SQLite（一 view 一 .db）；`--meta-store postgres://…` = PG 后端（场景 D 见 §6.4）；不传 `--role/--peer/--witness` = 单权威节点（宕机 = 元数据面暂停、盘上数据不丢；要 HA 见 §5.8/§6.5）。

> **三个最易错参数**：① `data-server --data-dir` 指错 = 数据“找不回”（它决定 `blocks/` 落哪）；② `--listen` 缺省 `127.0.0.1:50052/50053` 只接本机，跨机必须写 `0.0.0.0:<port>`；③ 两个 `--token` 分别把守 `OP_OPEN`/`M_OPEN` 握手，不带对 = 连接即 `PermissionDenied` 不重试。逐参数全表见 §5.2。

### 6.2 客户端 A 读写 + B 只读并验收（场景 B ⑤⑥）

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

常驻用 §5.5 的模板 unit（`grove-mount@.service`，`%i`=视图名），B 的 ExecStart 多一个 `--ro`；`ExecStartPre=-/usr/bin/fusermount -u` 清死挂载（`fusermount3` 机子换命令名）。要其他用户也能访问挂点：`--o allow_other` + `/etc/fuse.conf` 开 `user_allow_other`。

> **挂载三坑**：① `-m` 是选项不是位置参数——裸写行尾路径实测报 `unexpected argument`；② `--view` 名字必须先建后挂；③ `--ro` 是**客户端侧声明**——B 机的人拿 token 重挂不带 `--ro` 就能写（token 只管准入、view 只管选树）。要服务端**硬只读**，看下一节。

### 6.3 权限三档 + 撤销演练（场景 C）

三档由弱到强，**选一档就够**；顺序永远是**先开服务端门 → 再铸 key → 最后换客户端**（反过来已有挂载重启后因无 key 连不上）。本节命令是 SQLite 档写法；PG 档把其中每个 `--meta-dir /data` 换为 `--meta-store <同一个 URI>`（或统一 `GROVEFS_META_STORE` env），其余参数原样——key 落点随之进 `grovefs_control.api_keys`（§22.1 “API key / 调用审计”行）。

| 档位 | 服务端怎么开 | 客户端怎么连 | 能拦住什么 |
| --- | --- | --- | --- |
| 1 · 共享 token | 两服务加 `--token $TOK` | `--token $TOK` | 没有口令的主机；**分不出谁是谁**，踢人只能轮换口令 |
| 2 · API key | 两服务加 `--require-api-key`（data 侧 `--meta-dir /data`） | `--api-key ID:SECRET` | 逐调用方可撤销、可审计；仍可开任意视图 |
| 3 · 绑定 + 只读 | 第 2 档 + 铸 key 时加 `--view share` / `--ro` | 同第 2 档 | 开别的视图握手即拒；只读 key 的写逐 op 被拒 |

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

**这一步最常见的四个坑**

- **全部挂载突然被拒**：`data-server --meta-dir` 指到了空库或错目录 → fail-closed（这是设计）。核对它与 `meta-server --meta-dir` 是同一个根。
- **撤销后 systemd 不重拉**：预期行为（干净收手、退出码 0）。想自动重试改成 `Restart=always`；要报警就挂 `OnFailure=`。
- **只读角色用不了 flock**：加锁类 op 归为写意图，只读 key 一律拒；需要共享锁做读协调就用一把读写 key。
- **撤销没有“立即”生效**：复证是 op 驱动的，边界是“撤销后的首个服务端往返”；纯内核缓存命中的读不会被打断。

> **正交的一道硬：数据面准入绑定 Data-Access Capability（防 rogue meta-server）**。上面三档都只回答「这个调用方能不能进门」，**不绑定「meta 面与 data 面是同一个可信服务端」**。因为 `data-server` 是扁平 KV、只认共享 token，手握合法 token 的攻击者可在任意位置自建一个**恶意 `meta-server`**（伪造自己的权威树/ACL），却把客户端指向**诚实的 `data-server`**，驱动其读写本不该碰的内容字节。闭合办法：给两服务配同一把共享 HMAC 密钥 `K`（`openssl rand -hex 32`），客户端无需配置——真 meta 在每次 `M_OPEN` 用 K 签一枚能力塞进回包，客户端在数据面 `OP_OPEN` 回放，开了 `--data-access-key` 的 data-server 用同一个 K 校验，rogue meta 没 K 签不出来、其挂载即便持正确 token 也被拒。 `meta-server … --data-access-key "$K" [--data-access-ttl 0]`；`data-server … --data-access-key "$K"`。**默认关闭 = 帧里无能力字段**（opt-in）；TTL 默认 `0`=永不过期（保重连），非零收紧重放窗口。**诚实边界**：它是「经真 meta 准入的证明」（通道绑定），**不是 per-view ACL**——能力不编码视图，「某调用方只能碰某棵视图」仍靠第 3 档的 `--view` 绑定 key。详见 USAGE §6.1.1。

### 6.4 换成 PostgreSQL（场景 D）

目标：客户端命令**一个字不改**，把元数据树与控制面从本地 SQLite 换成 PG。**这是二选一，不是叠加**——同一棵权威树只落一种后端。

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

**换库时必须知道的四件事**

- **旧 SQLite 视图不会自动搬进 PG**：切库后必须显式 `view --meta-store postgres://… create --view V` 建出 PG schema；旧树要保留就挂载旧库再 rsync 到 PG 视图，或重建。
- **fork / graft 在 PG 上可用**：`view fork` 用一条 `INSERT … SELECT` 在两个 schema 间整树复制（同事务订账本），多实例档加 `--pg-instance S` 时改走「源库快照 → 目标库单事务逐行写入」，持有记回基视图所在实例、放置行写 `ledger_instance`；`view graft` 挑子集重发 id——与 SQLite 同一契约（`forksrv` 套件 PG 档实证）；派生 / 别名 / MCP 治理同样可用。
- **`view export/import` 两档通用**：同一份宿主无关 JSONL 在 SQLite 文件树与 PG schema 间通用，跨后端搬运与回滚都走这对命令（[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)，`xfer` 套件两档实证）；整库级备份/迁移另可用 `pg_dump` / 逻辑复制（PG）。
- **控制面命令漏加 `--meta-store` 会“双写两处”**：它们会去改本地 `.layout` 定义（nested 落基视图目录，flat 在 `meta/views/`）与 `api_keys.db`，而服务端读 PG——表现为“改了不生效”。统一导出 `GROVEFS_META_STORE` 最稳。

### 6.5 主备切换演练（场景 E，可选）

```bash
# 两台 meta-server 各自独立 --meta-dir（快照复制，不共享盘）；客户端写故障转移列表
grovefs meta-server --meta-dir /data/nodeA --listen 192.168.1.10:50110 --role primary --peer 192.168.1.13:50110 --token "$TOK"
grovefs meta-server --meta-dir /data/nodeB --listen 192.168.1.13:50110 --role standby --peer 192.168.1.10:50110 --token "$TOK"
grovefs mount --view share -m /mnt/da --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK"
# 故障转移列表（两个 meta 地址）由 manager define --meta 声明，客户机只指 manager（§4.2）
# 演练：nodeA systemctl stop grove-meta-server → nodeB 日志 "meta HA: promoted to primary at epoch N"
# 客户端自动切备继续写；nodeA 修好后以 standby 起自动降级。RPO=0 加 --sync-repl；防脑裂配 3 个奇数 --witness
```

> **如实标注**：默认 async 的 RPO ≈ 500ms；严格两节点且不配 `--witness` 时无法防脑裂（CAP 硬边界）。配了 witness 就 fail-safe：仲裁多数派不可达时冻结写，恢复后自动解冻。机制推导与回归实证（`test_ha.sh` 段 9–11）见 [§18](#18-·-高可用：meta-server-主备与-fencing-·-专家)。**本节是 SQLite 独有形态**：原生主备只服务 embedded SQLite；PG 档的 HA 交给流复制/`pg_basebackup`/PITR（与 `--role/--peer/--witness` 互斥，同时给启动即拒；§5.9 表“高可用”行）。

### 6.6 日常运维三件事（场景 F）

```bash
# 巡检（每天 1 分钟）：进程 + 挂载 + 端口 + 磁盘 + HA 日志
systemctl is-active grove-data-server grove-meta-server; findmnt -t fuse | grep grovefs
ss -lntp | grep -E '50100|50110'; du -sh /data/blocks; df -h /data
journalctl -u grove-meta-server --since yesterday | grep -E 'promoted|demoted|fenced|fail-safe'
# 备份（每周；绝不在写活动时裸拷 share.db）：停机拷或用 .backup/VACUUM INTO；import 过的块必带 -H
sudo systemctl stop grove-meta-server; sudo cp -a /data/meta /backup/meta-$(date +%F); rsync -a -H /data/blocks/ /backup/blocks/
# 恢复（每季度演练）：拷回 → 起服务 → 抽查读写；升级逐台停挂载换二进制（不要 kill，会留死挂载）
```

PG 部署只备两样：`pg_dump` + `blocks/`（多实例逐实例各一份，见 8.4）；SQLite 档 HA 备机自动从主追平快照。恢复/升级/凭证轮换/故障速查的完整判据与命令见 [§16](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶)。

### 6.7 案例验收清单 + 回退

- ① 存储机两服务 `is-enabled`/`is-active` 双绿(开机自起 OK)。
- ② A 写 → B 秒读;B 写 → `EROFS`(用 `--ro` key 后即使去掉客户端 --ro 重挂也 `EPERM`)。
- ③ 字节在中心:`find /data/blocks -type f | head` 见 UUID 对象随写入增长(`ls /data/blocks` 列的是 256 个桶目录);`meta/share/share.db` 存在且变大(勿直接打开它)。
- ④ 中心 `systemctl restart grove-data-server` 后客户端 IO 自动重连(resilience)。
- ⑤ `systemctl stop grove-mount` 后 `findmnt` 无残留;回退 = 客户端 stop → 存储机 `disable --now`,/data 不删即完整备份([§16.2/14.3](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶))。

日常维护全部适用 [§16](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶);IP 对应:存储机=192.168.1.10,写端=192.168.1.11,只读端=192.168.1.12。

### 6.8 全程终端实录（真实实测输出，逐字未改）

**展开看五段实录（本机四进程等价拓扑：manager 15055 + meta-server 15110 + data-server 15100 + 两个客户端挂载，全在一台机器上；对应三机的 192.168.1.10:50055/50110/50100。重跑脚本 .build-bin/run_case_demo.sh，回显逐字一致——只有 token、key id/secret 与时间戳每次是新值）**

拍摄条件:grovefs 0.1.0 @ Ubuntu 20.04,**本机四进程等价拓扑**——manager、两个服务与两个客户端挂载全在一台机器上、只走 `127.0.0.1`。实录里的端口 `15055/15100/15110` 是本机沙箱的真实端口,对应你三机中的 `50055/50100/50110`,`/tmp/grove_case/…` 对应存储机的 `/data` 与客户端的 `/mnt/da|/mnt/db`。以下每一段都是真实终端回显(含中文报错);token 与 apikey 是一次性随机值,已作废,key 明文在实录里写作 `<id>:<secret>`。

#### ① 存储机:声明拓扑、起 manager、起两服务、显式建视图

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

#### ② 客户端 A:读写挂载 + 写文件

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

写完后回到**存储机**看副作用——两个文件就恰好两个对象(对象按 key 的 FNV-1a 哈希落进 256 个桶目录之一,桶名两位 hex),元数据在 `meta/<视图>/<视图>.db`(一棵物理树一个目录,见 [§13.1.1](#1311-元数据库里到底存了什么：三张表--一本共享账本)):

```text
$ find /tmp/grove_case/data/blocks -type f
/tmp/grove_case/data/blocks/40/9ee71f59-bf58-489a-b957-387f7ac04201
/tmp/grove_case/data/blocks/53/06c14bea-56c7-4f27-a64f-a00fea4ed0f7
$ ls /tmp/grove_case/data/meta
_control
share   # share/share.db(+WAL 伴生文件)是这棵树的元数据;_control/ 存钥匙/定义/账本等控制面库
```

#### ③ 客户端 B:只读挂载,读得到、写不进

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

#### ④ 跨客户端即时可见(实时失效推送,不是轮询)

```bash
# 客户端 A 上：
$ echo "round2-$(date +%s)" > /tmp/grove_case/mnt_da/round2.txt
# 客户端 B 上立即 cat，没刷任何东西：
$ cat /tmp/grove_case/mnt_db/round2.txt
round2-1795345375
```

#### ⑤ 存储机：视图绑定 / 只读 key 加固 + 干净收尾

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

实录里没拍的三件 systemd 相关事(`enable --now` 后的开机自起、崩溃自动拉起、重启后 token 从 env 注入)属标准 systemd 行为,本沙箱无 systemd 未实测——验收命令见 §6.7 清单①④⑤,在你的真机上跑一遍即验。

### 6.9 按后端完整实操路径（SQLite / PG / treedb 各自从头照做到验收）

换个视角：上面 §6.1–§6.3 按**场景**切、§6.4 只演换库那一步。这一节给**只用一种数据库的人一整条路径**——部署 → 使用 → 运维 → 验收，从头抄到尾，不必在选型/部署/切换/运维各章之间来回跳。示例沿用 §6 三机拓扑：存储机 `192.168.1.10`（同时跑 meta-server 与 data-server）、客户端 A `.11` 读写、B `.12` 只读，数据根 `/data`；PG 主机 `192.168.1.20`。IP/路径/口令按实际替换。

> **三档的分别**：SQLite 与 PG 之间只有 **2 处落点不同**——原生 HA、就地 `gc --data-dir` 只属于 SQLite；目录零拷贝入库 `grovefs import` 三档都吃，只是节点写进各自后端、字节仍硬链进执行机自己的 `--data-dir/blocks/`，所以它必须跑在持数据根的那台机上；其余命令**同名同参，只把寻址旋钮 `--meta-dir` 换成 `--meta-store <URI>`**（客户端挂载命令三档**逐字相同**）。实验性的 treedb 档另有两处形状不同：**落点是混合的**——树在引擎里、控制面在服务端本地 SQLite；而 `view`/`refs`/`gc` 带 `--meta-store treedb://…` 会被当场拒（只有 `meta-server` 驱动引擎），而 `grovefs mcp` 在 `--features treedb` 构建下直接吃这串 URI——定义留本地、树问引擎（`docs/mcp_treedb.md`），所以它的治理一律走服务端——即下文的远程治理面。逐命令对照见 [§22.1 大表](#22-·-命令速查-·-全员速查)，为什么选某档见 [§4.1](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门)，逐档存储分布见 [§8.3](#83-其他视图形态：派生--别名--fork--graft)。

#### 6.9.1 SQLite（默认档：中心存储机用本地 · <meta-dir>/meta/<view>/<view>.db · ，不装任何数据库服务）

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

#### 6.9.2 PostgreSQL 档（元数据进共享 schema，HA/备份交给 PG；客户端不装 PG、不持连接串）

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

> **最易踩两点（PG 档）**：① **控制面必须指同一个 URI**——跑 `view`/`apikey`/`refs`/`du` 若不带 `--meta-store postgres://…`（或 `GROVEFS_META_STORE`），治理会写进一份服务端永不在看的本地文件，表现为“铸的 key 不认、定义的透镜不成形、改了不生效”。② **挂载不会替你建 PG schema**——基视图要显式 `grovefs view --meta-store <同一个 URI> create --view V`；schema 不存在时 `M_OPEN` 直接拒绝并点名这条命令。SQLite 档对应的一条：不给 `--meta-store` 才是 SQLite，且**有写活动时不要用 sqlite3 CLI 打开或裸拷** `<view>.db`。

#### 6.9.3 treedb 档（实验性：需 · --features treedb · 构建；树进引擎，控制面留在服务端本地）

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

> **treedb 档最易踩两点**：① **不能拿 `--meta-store treedb://…` 去驱动离线命令**——`view`/`refs`/`gc` 会直接拒并点名这条：``grovefs view does not drive --meta-store treedb://…: only `grovefs meta-server --meta-store treedb://host:port` (an EXPERIMENTAL `--features treedb` build) serves that engine``，路径就是上面的 `--control-server` + admin 账号密钥（§14.9.2）。② **引擎回滚不回滚控制面**——PITR 回到某个 seq 之后，水位之后建的视图随引擎消失，但水位之前铸造的 key、之前建的定义还在本地库里，两半要按同一个时间点一起退（§12.3）。

[← 上一章**§5 手把手部署**](#5-·-手把手部署（生产环境，从零到验收）-·-入门) · [下一章 →**§7 VM 实战走查**](#7-·-三机虚机部署实战走查（gfs1--gfs2--gfs-client）-·-入门)

## 7 · 三机虚机部署实战走查（gfs1 / gfs2 / gfs-client） · 入门

把前四章的部署知识落到**一套固定拓扑**上从头走一遍：两台存储节点 `gfs1`/`gfs2` 提供 data-server，一台 `gfs-client` 跑 meta-server 并挂载。所有主机名、IP、端口、目录、单元名均取自本项目 `.build-bin/` 的真实部署脚本，照抄即可复现。先看导览表定位自己要哪种形态，再逐条落地。

### 7.0 部署形态统一导览（先看这张表）

| 你要的形态 | 最小命令骨架 | 元数据后端写法差异 | 详细 |
| --- | --- | --- | --- |
| ① 本机最小集群（四进程同机） | `grovefs view --meta-dir D create --view V` → 本机起 `data-server` + `meta-server` + `manager`（`define`/`serve`，两个服务 `--register-with`）→ `mount --view V -m MP --manager H:50055 --roster-key-file F` → `umount MP` | 与 ② 一字不差，只是进程坐在同一台机器上：SQLite 用 `--meta-dir`，PG 用 `--meta-store postgres://…` | [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) |
| ② 单个存储服务器 | 中心节点 `data-server` + `meta-server`，客户端 `mount --manager H:50055 --roster-key-file F` | SQLite：meta-server 用 `--meta-dir`；PG：`--meta-store postgres://…` | [§4](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门) / [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门) |
| ③ 多个存储服务器（条带） | 各存储节点起 `data-server`；`manager define --data gfs1:50100,gfs2:50100` 声明条带成员集，客户端 `mount --manager H:50055 --roster-key-file F` | 同 ②；条带只影响数据侧，元数据后端独立选择 | [§13.2](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) / 本 §7 |
| ④ 高可用主备 | meta-server 加 `--role/--peer/--witness`；`manager define --meta 主,备` 声明有序故障转移列表，客户端 `mount --manager H:50055 --roster-key-file F` | SQLite 自研 HA 与 PG **互斥**（PG 靠流复制） | [§18](#18-·-高可用：meta-server-主备与-fencing-·-专家) / [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门) |
| ⑤ 鉴权：共享 token | 三处 `--token T`（data/meta/mount 一致） | 与后端无关 | [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门) / 本 §7.4 |
| ⑥ 鉴权：API key | 服务端 `--require-api-key`，客户端 `--api-key ID:SECRET` | key 注册表 SQLite 落 `api_keys.db`，PG 落 `grovefs_control.api_keys` | [§11](#11-·-共享视图与权限模型-·-进阶) / [§19](#19-·-鉴权--只读--性能机制-·-专家) |

> **读法**：只想在一台机器上试就停在 [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础)（下表 ① 就是它的四进程版本）；要上生产按 §7.1→§7.6 逐条落地，每步都给了 SQLite 与 PG 两种写法。

### 7.1 拓扑与角色（真实值）

| 主机 | IP | 角色 | 监听 | 目录 | systemd 单元 |
| --- | --- | --- | --- | --- | --- |
| `gfs1` | 192.168.122.124 | data-server（存储节点） | `0.0.0.0:50100` | `--data-dir /data/gfs1/grove,/data/gfs2/grove` | `grovefs-data-server.service` |
| `gfs2` | 192.168.122.193 | data-server（存储节点） | `0.0.0.0:50100` | 同 gfs1（两节点共享同一条带根列表） | `grovefs-data-server.service` |
| `gfs-client` | 192.168.122.137 | meta-server + manager（挂载引导）+ 客户端挂载 | `0.0.0.0:50053` + `0.0.0.0:50055` | `--meta-dir ~/meta`（视图库 `~/meta/meta/<view>/<view>.db`）、manager 状态根 `--home ~/meta` | `grovefs-meta-server.service` + `grovefs-manager.service` + `grovefs-mount-<view>.service` |

> **条带根列表一经建立必须固定**：`--data-dir` 的根数量与顺序决定每个对象 key 落到哪个根；增删或调序会**重映射所有 key**，历史对象即定位失败。换机器/换 IP 用原位替换列表里的那一项，不要改数量（见 [§13](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶)）。

### 7.2 两台存储节点：起 data-server

```bash
# gfs1 与 gfs2 上各跑一份，命令完全相同（同一条带根列表）
grovefs data-server --listen 0.0.0.0:50100 \
  --data-dir /data/gfs1/grove,/data/gfs2/grove --token ${GROVEFS_TOKEN}
```

systemd 常驻见 [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门)；这里给本拓扑的关键行（token 从 `EnvironmentFile` 注入，不进 `argv`）：

```bash
# /etc/grovefs/cluster.env （root:root 0600，只存密钥，不写进可被 ps 看到的单元文本）
GROVEFS_TOKEN=（openssl rand -hex 16 生成）

# grovefs-data-server.service 的 ExecStart
ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 \
  --data-dir /data/gfs1/grove,/data/gfs2/grove --token ${GROVEFS_TOKEN}
```

### 7.3 gfs-client：起 meta-server（两种元数据后端）

```bash
# A) SQLite 后端（默认）：元数据落 ~/meta/meta/<view>/<view>.db
grovefs meta-server --meta-dir ~/meta --listen 0.0.0.0:50053 --token ${GROVEFS_TOKEN}

# B) PostgreSQL 后端：元数据落 PG，各视图是 grovefs_v_<hex> schema
grovefs meta-server --meta-store postgres://grovefs:pw@127.0.0.1:5432/grovefs \
  --listen 0.0.0.0:50053 --token ${GROVEFS_TOKEN}
```

> **后端差异只体现在 meta-server 与治理命令**：客户端挂载命令、data-server 命令在三档后端下**写法一致**——挂载只指 `--manager` 一个引导地址（元数据地址由 roster 解析），PG 连接串与 treedb 引擎地址都只出现在服务端 `--meta-store`，客户端不需要任何后端坐标。控制面（`view`/`apikey` 的 `--meta-dir` 或 `--meta-store`）必须指向**与服务端同一个**后端。

#### 7.3.1 挂载引导 manager（必需，同样跑在 gfs-client 上）

客户机的两个坐标只能从 manager 签发的 roster 解析，所以本拓扑也得把它起起来（命令形状与 [§5.4](#5-·-手把手部署（生产环境，从零到验收）-·-入门) 完全一致，只是换成本拓扑的地址）：

```bash
# gfs-client 上：先声明拓扑（条带 = data 列表写两个地址，顺序就是槽位），再 serve
grovefs --home ~/meta manager define --meta 127.0.0.1:50053 --data 192.168.122.124:50100,192.168.122.193:50100
grovefs --home ~/meta manager serve --listen 0.0.0.0:50055
# 首次 serve 在 ~/meta/manager/ 下铸 join.key 与 roster.key（都是 0600）：join.key 发给每个带 --register-with 的节点，roster.key 只读下发给每台要挂载的客户机
# 注册只影响 manager status 能否报出谁真的活着，不改变 roster 内容；声明里的 data 列表是完整成员集，宕一个就会把挂载拖失败
```

### 7.4 建视图，再选鉴权方式

**建 `alice` 基视图**（在 gfs-client 上跑——它能看到 `~/meta` 文件系统；PG 后端则任何连得上 `--meta-store` URI 的机器都行，见 [§8](#8-·-视图创建与使用-·-入门)）：

```bash
# SQLite 后端
grovefs view --meta-dir ~/meta create --view alice
# 期望回显：created BASE view 'alice' at ~/meta/meta/alice/alice.db

# PG 后端
grovefs view --meta-store postgres://grovefs:pw@127.0.0.1:5432/grovefs create --view alice
# 期望回显：created BASE view 'alice' in postgres://… (schema grovefs_v_<hex>)
```

| 鉴权 | 服务端（gfs1/gfs2/gfs-client）加什么 | 客户端挂载怎么写 | 适用 |
| --- | --- | --- | --- |
| 共享 token | data/meta 都带 `--token ${GROVEFS_TOKEN}` | `mount … --token ${GROVEFS_TOKEN}` | 一个集群一个口令，简单；轮换需重启所有挂载 |
| API key（可逐调用方撤销） | data/meta 都加 `--require-api-key`（data 侧另指 `--meta-dir` 到元数据根） | `mount … --api-key ID:SECRET` | 要能踢掉单台而不牵连他人；key 走 env 不进 argv |

```bash
# 铸造一把挂载用 key（gfs-client 上，指向与服务端一致的后端）
grovefs apikey --meta-dir ~/meta create --label gfs-client --for mount
# PG 后端把 --meta-dir ~/meta 换为 --meta-store <与服务端同一个 URI>（key 随之落 grovefs_control.api_keys）
# 之后挂载用 --api-key ID:SECRET 取代 --token；撤销：apikey revoke ID
```

### 7.5 客户端挂载（跨 gfs1+gfs2 条带）

```text
grovefs mount --view alice -m ~/mnt \
  --manager 192.168.122.137:50055 \
  --roster-key-file /etc/grovefs/roster.key \
  --token ${GROVEFS_TOKEN}     # 或 --api-key ID:SECRET；gfs1+gfs2 的条带成员集与元数据地址由 manager 声明、roster 解析
```

交互机可把挂载引导写进 `~/.config/grovefs/grovefs.conf`（`GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE`/`GROVEFS_TOKEN`），命令行只剩 `grovefs mount --view alice -m ~/mnt`；优先级与生效时机见 [§9](#9-·-命令瘦身与配置-·-零基础可读)。

### 7.6 验收（逐条）

```bash
ss -lntp | grep -E '50055|50100|50053'      # 三端口都在 LISTEN（引导/数据/元数据）
findmnt -T ~/mnt                      # 期望 grovefs:alice,FUSE
echo hi > ~/mnt/probe.txt && cat ~/mnt/probe.txt   # 写读通
```

> **与手册其它章的对应**：单元文件全文见 [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门)，端到端实录见 [§6](#6-·-六个场景：照着抄即可-·-入门)，条带/GC 原理见 [§13](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶)，HA 见 [§18](#18-·-高可用：meta-server-主备与-fencing-·-专家)，权限模型见 [§11](#11-·-共享视图与权限模型-·-进阶)。本 §7 只负责「用真实拓扑把命令串起来跑通」。

[← 上一章**§6 六个场景**](#6-·-六个场景：照着抄即可-·-入门) · [下一章 →**§8 视图创建与使用**](#8-·-视图创建与使用-·-入门)

## PART II · 会用视图与配置

部署只是把服务立起来，真正干活的是视图。这一部分教你建基视图、挂载（本地 / 远程）、造出派生 / 别名 / fork，以及配置到底按什么优先级、在什么时机生效。

## 8 · 视图创建与使用 · 入门

部署只是把服务立起来，真正干活的是视图。本章按**建 → 挂 → 变形 → 排错**四步走完所有日常动作，命令与回显均为当前版本写法；每种形态的深度细节以锚点链回对应章节，本节只保证「照着能跑通、知道为什么」。

### 8.1 建一棵基视图（正本）——只有三条命令会建它

基视图是唯一**能写内容、删名才真正回收字节**的物理树。判据只看 stdout 有没有 `BASE` 三个字母：**有就是建了正本，没有就不是**。

| 入口 | 命令 | 关键回显（逐字） |
| --- | --- | --- |
| 集群 / 显式一等动作 | `grovefs view --meta-dir D create --view team` PG 档换成 `--meta-store postgres://…`，其余参数原样（§22.1） | `created BASE view 'team' at …` |
| 零拷贝纳管盘上目录（视图缺失则顺带建） | `grovefs … import --view team --source DIR`（三档都能跑，条件是它要与字节同机——节点写进 `--meta-dir`/`--meta-store` 所指后端，字节硬链进执行机自己的 `--data-dir/blocks/`；远程形态见 [§14.7](#147-存量数据零拷贝导入：-·-grovefs-import-·-，目录原地不动)） | 首行 `created BASE view 'team' (target was absent); imported N object(s)` |
| 装回 `view export` 的 JSONL | `grovefs view --meta-dir D import --view team --in F`（同一份 JSONL 两档通用，换 `--meta-store` 即跨后端搬运，[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)） | `imported BASE view 'team' from F: N node(s), …` |

> **在哪台机器建**：这些命令直连元数据后端，**不经 meta-server 转发**。SQLite 下必须在 `--meta-dir`（或其回退 `--home`）所指文件系统那台机器上跑；PG 下任何能连 `--meta-store` URI 的机器都行。详见 [§14.0.1](#1401-哪些操作会生成「基视图」：正本的四条入口与三种假象)。

### 8.2 挂载视图（只指一个引导地址）

| 形态 | 写法 | 要点 |
| --- | --- | --- |
| 挂载（唯一形态） | `grovefs mount --view team -m /mnt/team --manager HOST:50055 --roster-key-file F [--deployment NAME] [--token T \| --api-key ID:SEC]` | 两个服务地址由 manager 的签名 roster 一次解析——元数据是有序故障转移列表、数据是分条成员全集，都不再由客户端手敲。客户端本地不落权威数据，**没有**不带引导的挂载；引导地址可回退到 env / 配置文件（见 [§9](#9-·-命令瘦身与配置-·-零基础可读)）。**服务端背后是哪种元数据后端，本句写法完全一样** |
| 缺引导 / 验签不过 | `grovefs mount --view team -m /mnt/team`（不给 `--manager`/`--roster-key-file`） | 退出非零并打印拒因：`--meta-server`/`--data-servers` 已从 `mount` 整体移除，坐标只有一个来源；roster 验不过（缺 key、签名不符、过期、版本不认识）同样拒挂、不落挂载点，不存在「先挂上再警告」（[§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)） |
| 只读 / 零缓存 | 加 `--ro` / `--no-cache` | 详见 [§12](#12-·-跨客户端一致性-·-进阶) |

卸载：`grovefs umount /mnt/team`。

### 8.3 其他视图形态：派生 / 别名 / fork / graft

四种视图 = 四种动词，`grovefs view --help` 末尾自带图例。四种动词在三档后端（SQLite / PostgreSQL / treedb）下**命令字面相同**，只换寻址旋钮（`--meta-dir` / `--meta-store postgres://…` / `--meta-store treedb://…`）；下表产出列写的是 SQLite 在 v3 `nested` 默认下的落点（新家族成员嵌在基视图目录里；`flat` 则是顶层 `meta/views/*.layout` + `meta/F/F.db`），PG 对应落点为：定义进 `grovefs_control.view_defs`，fork 树进 `grovefs_v_<hex>` schema（全表见 §22.1）。下表给「建 → 得到什么 → 与基视图的根本区别」：

| 种类 | 动词 | 产出 | 与基视图的区别 |
| --- | --- | --- | --- |
| 派生（lens） | `view define --base B --name lens_D --rules F` | 一份 `meta/B/lens_D.layout` 规则（nested；flat 下 `meta/views/lens_D.layout`；名必须 `lens_` 前缀） | 挂载**只读**、写回基 `B`；自己没有物理树，删定义不掉字节 |
| 别名 | `view alias --real R --name bias_A` | 一行 `alias R` 映射（名必须 `bias_` 前缀） | 只是给可写的 `R` 换个公开名；`R` 之后不可直挂 |
| fork | `view fork --base B --name F [--empty]` | 一棵独立 `meta/B/F/F.db`（nested 默认；flat `meta/F/F.db`；结构可写） | 内容 `EROFS`；字节所有权仍记在基视图名下；删名不回收字节 |
| graft（接枝） | `view graft --name F --src B --map plan.tsv` | 把既有条目零拷贝搬进 fork/基视图 | 不新建视图，只按一份计划搬运/改名 |

> **哪些形态有「实体」，三档各存哪里**：基视图与 fork 各有一棵自己的物理树（引擎里的 `node` 表）；派生（lens）与别名**没有实体**——一份 lens 只是「基视图 + 规则文本」，一个别名只是「名字 → 真实视图」，它们占的全部存储就是控制面里的一条定义。定义与控制面落在哪，随服务端的后端档位走，三种形状互不相同：

| 形态 | 有实体 | SQLite（默认，`--meta-dir D`） | PostgreSQL（`--meta-store <spec>`） | treedb（实验档，`--meta-store treedb://…`） |
| --- | --- | --- | --- | --- |
| 基视图 | 一棵物理树 | `D/meta/V/V.db` | schema `grovefs_v_<hex(V)>` | `treedb-server --dir` 里的一棵树 |
| fork | 一棵物理树（目录项拷自基） | `D/meta/<基>/F/F.db` + 同目录 `F.layout` | 另一个 `grovefs_v_<hex(F)>` schema，定义是 `view_defs` 一行 | 引擎里的一棵新树，种在**基所在的那个实例**上；定义仍是本地 `D/meta/<基>/F/F.layout`。这一档的 fork **建得出、列得出、删得掉、也挂得上**：`M_OPEN` 在这一档把 fork 名交给引擎逐台问（`physical_tree_exists` 的 treedb 分支走 `find_tree_home`），挂上后仍是结构写放行、内容写 `EROFS`（§14.9.2） |
| 派生 lens | 无——规则文本 | `D/meta/<基>/lens_D.layout` | `grovefs_control.view_defs` 一行 | 本地 `D/meta/<基>/lens_D.layout`，**不进引擎** |
| 纯别名 | 无——名字映射 | `D/meta/<真>/bias_A.layout` | `grovefs_control.view_defs` 一行 | 本地 `D/meta/<真>/bias_A.layout`，**不进引擎** |

> 同一张分布覆盖 apikey、网页账号与授权、调用审计：SQLite 与 treedb 档落在服务端本地 `<meta-dir>/meta/_control/{api_keys,web_accounts}.db`，PG 档落在 `grovefs_control.{api_keys,web_accounts,web_grants,mcp_calls}`（本地一份都不落）。**跨视图账本是唯一分档的一行**：SQLite 记在 `<meta-dir>/meta/_control/refs.db`，PG 记在共享表 `grovefs_refs.holders`，而 treedb 档没有本地账本——持有数由引擎逐 op 维护，那一档的 `_control/` 下根本不会出现 `refs.db`（`refs rebuild` 在该档被当场拒，[§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-)）。逐档细节见 [§6.9](#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）) 与 [§22.1](#22-·-命令速查-·-全员速查)。

深度实操：[§14.5](#145-显示透镜：-·-mount---layout-rulestxt) 显示透镜 / [§14.6](#146-服务端派生视图：-·-grovefs-view-define-·--·-mount---view-派生名) 派生 / [§14.8](#148-纯别名：名字治理：-·-grovefs-view-alias) 别名 / [§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork) fork+graft / [§14.9](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp) MCP 工具面。

### 8.4 常见错误入口（先在这里讲透）

| 误操作 | 实际会发生什么 |
| --- | --- |
| `mount --view ghost` 而 `ghost` 不存在 | 直接拒：`views are created explicitly; run … create/init first`——**挂载从不替你立视图** |
| 把 fork 当基视图删、期待回收字节 | 删 fork 只断结构，字节仍归基视图账本；要回收字节得 `view rm --name B --base`（[§14.8.3](#1483-删整个基视图：连字节一起回收：-·-grovefs-view-rm---base)） |
| 在客户端跑 `view create --meta-dir D` 想「远程建」 | SQLite 下 `--meta-dir` 是本地路径，不会连远端 meta-server——必须在能碰该文件系统的那台机器上跑（[§14.0.1](#1401-哪些操作会生成「基视图」：正本的四条入口与三种假象)） |
| 用 `fork`/`alias` 当安全边界藏数据 | 治理只改呈现：可见即可读、可读即可写回（fork 内容除外）；真正的访问控制是 token / API key / `--ro`（[§11](#11-·-共享视图与权限模型-·-进阶)） |

[← 上一章**§7 VM 实战走查**](#7-·-三机虚机部署实战走查（gfs1--gfs2--gfs-client）-·-入门) · [下一章 →**§9 命令瘦身与配置**](#9-·-命令瘦身与配置-·-零基础可读)

## 9 · 命令瘦身与配置 · 零基础可读

重复敲的长命令（中心地址、端口、token、API key）可以整体搬进一个 **配置文件**，日常只剩 `grovefs mount --view alice -m /mnt/alice` 一行。本节给出完整契约：**放哪、能不能指定、什么格式、按什么优先级生效、哪些键能用、哪些刻意不收**——逐条对应 `load_config_file()` 的实现。

### 9.1 取值链：一条恒定的优先级

每个旋钮的取值优先级**永远是**：

> **命令行 flag > 当前已导出的环境变量 > 配置文件 > 内置默认值**

机制上只有两步：**①** 程序 `main()` 的第一行、在 clap 解析参数**之前**，把配置文件逐行读进环境——但**只填「尚未设置」的键**（已在环境里的不覆盖，这就是「env 盖过文件」的来源）。**②** 各命令沿用既有的「flag 缺失时回退读 env」逻辑消费这些值。配置文件本身不直接对接命令，它只是**提前把值灌进环境**。

> **后台挂载也不丢**：`mount` 默认转后台会 re-exec 一个子进程，子进程**继承父进程环境**，文件里灌进去的值随之带过去，不会因为换进程而丢。

### 9.2 放哪、能不能指定（查找顺序）

| 顺序 | 位置 | 说明 |
| --- | --- | --- |
| ①（优先） | `$GROVEFS_CONFIG` 指向的路径 | 显式指定，须**非空**。指了但**读不到** → 打印 `warning: GROVEFS_CONFIG=… not readable; continuing with env/defaults` 后继续按 env/默认跑（**不致命**）。 |
| ②（默认） | `$HOME/.config/grovefs/grovefs.conf` | 没设 `$GROVEFS_CONFIG` 时的默认位置。**不存在 → 静默跳过**（属正常，不报警）。`$HOME` 未设 → 直接跳过整个加载。 |

> **只读一个文件，不叠加**：①②是「哪个存在用哪个」的择一关系，**不会**把用户级与项目级两份合并。要分环境用不同配置，就切 `$GROVEFS_CONFIG` 指向。

想用非默认位置，临时指定即可（一次性）：

```bash
GROVEFS_CONFIG=/etc/grovefs/prod.conf grovefs mount --view alice -m /mnt/alice
```

### 9.3 文件格式与解析规则（逐条）

`KEY=VALUE` 一行一个，规则都被 `config` 回归套件钉住：

| 写法 | 解析结果 |
| --- | --- |
| 空行、`#` 开头的整行 | 跳过（行尾空白也先裁掉） |
| `export KEY=VALUE` | `export` 前缀被剥掉——**同一份文件也能直接 `source` 进 shell**，与脚本共用 |
| `KEY="va lue"` / `KEY='va lue'` | 成对引号（长≥2）会剥掉，值里**可含空格**（路径、规则文本）；单/双引号都认 |
| 非 `GROVEFS_` 前缀的键 | 带 **文件名:行号** 的 `warning: … is not a GROVEFS_* knob; ignored`，然后忽略（不中断其余行） |
| 不含 `=` 的坏行 | 带 **文件名:行号** 的 `warning: …: not a KEY=VALUE line; ignored`，然后忽略 |

```bash
# ~/.config/grovefs/grovefs.conf —— 一份可 source、可当配置双用的例子
GROVEFS_META_SERVER=10.3.10.170:20053
GROVEFS_DATA_SERVERS=10.3.10.170:20100
GROVEFS_TOKEN=mysecret
GROVEFS_META_STORE=postgres://grovefs:pw@10.3.10.170:5432/grovefs
export GROVEFS_API_KEY=05b4b85d:fa2fe75     # id:secret，密钥不进 argv（ps/shell 历史看不到）
# GROVEFS_HOME 是节点侧动词与两个服务的默认存储根；挂载不读它
```

### 9.4 能配哪些键（一张对照表）

下表每一行都是「环境变量 ↔ 等价 flag ↔ 谁消费」，均来自源码中的实际回退点：

| 环境变量 | 等价 flag | 被哪些命令消费（生效范围） |
| --- | --- | --- |
| `GROVEFS_HOME` | `--home` | **全局默认存储根**：节点侧动词（`view create`/`gc`/`import`/`apikey`/`du`）与两个服务自己的回退（`base_dir()`）；`mount` **不读它** |
| `GROVEFS_META_SERVER` | `--meta-server` | `du`（节点侧取元数据）；**已不再驱动 `mount`**——挂载的元数据地址改由 roster 解析 |
| `GROVEFS_DATA_SERVERS` | `--data-servers` | `du` / `gc`（节点侧取字节）；**已不再驱动 `mount`**——挂载的数据地址改由 roster 解析 |
| `GROVEFS_STRIPE_BYTES` | `--stripe-bytes` | `mount`（跨 server 条带分块尺寸，默认 16MiB，仅在 roster 解析出的 data 列表为多地址时有意义；**非法值直接拒挂，不静默忽略**） |
| `GROVEFS_MEMBER_ID` | `data-server --member-id` | `data-server`（本节点在条带集群中的稳定身份 id；**非法值拒绝启动**，见 §13.2） |
| `GROVEFS_MANAGER` | `mount --manager` | `mount`（挂载**唯一**的坐标来源：引导服务地址，元数据/数据坐标全部由它的签名 roster 解析，见 [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)） |
| `GROVEFS_ROSTER_KEY_FILE` | `mount --roster-key-file` | `mount`（验 roster 签名的 key 文件；指了 manager 而缺它就拒挂） |
| `GROVEFS_DEPLOYMENT` | `--deployment` | `mount` / `meta-server` / `data-server`（属哪个 deployment，即 `manager define --name` 声明的名字；默认 `default`） |
| `GROVEFS_REGISTER_WITH` | `meta-server/data-server --register-with` | `meta-server` / `data-server`（向哪个 manager 注册自己） |
| `GROVEFS_JOIN_KEY_FILE` | `--join-key-file` | `meta-server` / `data-server`（授权注册的 join key 文件；客户端永不持有） |
| `GROVEFS_TOKEN` | `--token` / `--data-token` / `--meta-token` | `mount` / `data-server` / `meta-server` / `du`（共享准入口令） |
| `GROVEFS_API_KEY` | `--api-key` / `--data-api-key` / `--meta-api-key` | `mount` / `du`（可撤销 per-caller 凭据） |
| `GROVEFS_STORE_KEY` | —（无 flag，只认 env） | `apikey` / `meta-server` / `web`（解开库里 secret 可逆副本的 wrap 材料，64 hex；不设则退到 `<meta-dir>/meta/_control/store.key`；SQLite 档两处都没则首次使用时铸造一把；PG 档**后端隔离**——既不读也不写该 SQLite `store.key` 路径，wrap 材料只认 env `GROVEFS_STORE_KEY`（表共享，须全部署同一值），无此 env 即 show-once，见 `test_pg.sh` 第 10 节） |
| `GROVEFS_META_DIR` | `--meta-dir` | `meta-server`（元数据根）；`view` / `apikey` / `mcp` 不读它——控制面未显式给 `--meta-dir` 时锚点取 `--home`（其自身回退 `GROVEFS_HOME`） |
| `GROVEFS_META_STORE` | `--meta-store` | `view` / `apikey` / `mcp` / `meta-server` / `data-server` / `du`（PG 控制面寻址；未给 flag 时由本 env 回退，见 `resolve_store()`） |
| `GROVEFS_MCP_API_KEY` | ——（无同名 flag） | `grovefs mcp` 的 key 门专用变量 |
| `GROVEFS_STATS` | `--stats` | `mount`（=`1`/`true` 开启分阶段延迟遥测） |
| `GROVEFS_BW_READ` / `GROVEFS_BW_WRITE` | `--bw-read` / `--bw-write` | `mount`（带宽整形；**非法值直接拒挂，不静默忽略**） |

除了表中这些键，`load_config_file()` 对任何 `GROVEFS_` 前缀的键都只会“若不冲突则塑进环境”，但**只有被命令实际回退读取的那些才真正生效**——写了没人消费的键不会报错，但也没作用。

### 9.5 刻意不收的东西

- **`--view` / `-m`（挂载点）/ `--source` 没有 env 回退**——每次挂载都不同，写进文件（如 `GROVEFS_VIEW=alice`）虽不报错，但代码里没有任何地方读它。这些参数**必须留在命令行**。
- **密钥要配 `chmod 600`**：文件里有 token / API key 就锁好权限——与把 `GROVEFS_API_KEY` 放 env 同一契约；世界可读的密钥文件等于泄露。

> **别和另外两类文件混**：本节的 `grovefs.conf`（喂环境变量）、视图**规则文件** `*.layout`（显示透镜，见 [§14.6](#146-服务端派生视图：-·-grovefs-view-define-·--·-mount---view-派生名)）、以及 `view define --rules FILE`（规则内容）是三个不同东西，作用完全不同。

### 9.6 服务常驻部署里的写法

**systemd 不会自动读 `~/.config/grovefs/grovefs.conf`**（那是交互用户的回退）。常驻部署用 unit 的 `EnvironmentFile=` 指向一份集中文件，两个 unit 共享：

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

> **交互机 vs 常驻机各用各的**：个人机写 `~/.config/grovefs/grovefs.conf`；服务器写 `/etc/default/grovefs` 并在 unit 里 `EnvironmentFile=` 声明。两者不互斥，但后者 systemd **必须显式声明才会读**。

### 9.7 生效时机：什么时候读、什么时候每次重解析

配置文件只在**进程启动的最初一瞬**被读一次：`main()` 第一行 `load_config_file()` 抢在 clap 解析参数**之前**，把文件里的 `GROVEFS_*` 逐行灌进环境变量（只填尚未设置的键）。grovefs 每条命令都是新进程，所以文件改动在**下一条命令**即生效；但已在跑的守护进程**不热加载**。

| 配置项 | 读取 / 解析时机 | 改动后何时生效 |
| --- | --- | --- |
| 配置文件 `grovefs.conf` / `$GROVEFS_CONFIG` | 每次命令进程启动时读一次 | 改文件 → 下一条命令即生效；**不影响**已在跑的服务进程 |
| 已导出的环境变量 | 进程从父环境继承 | 改了要重启该进程 / 新开 shell；后台挂载的子进程沿用启动时的值 |
| `meta-server` / `data-server` 服务端坐标 | 服务端**启动时**绑定 `--listen/--token/--require-api-key/--meta-store` | 改服务端配置须**重启服务进程**（systemd restart） |
| `token` / `api-key` | 客户端握手时按当前值校验；key 注册表服务端**逐调用查表** | `apikey revoke` 后活挂载 ≤1s 封停（无需重启）；token 轮换需重启涉及进程 |

按命令面分：`token`/`api-key` 在 **mount** 每次执行时重新解析；`--meta-server`/`--data-servers` 只在 **du / gc** 每次执行时重新解析（flag 缺失则回退读 env；挂载的两个坐标改由 `--manager` 的 roster 解析，见 [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)）；**view / apikey / mcp** 控制面里 `--meta-dir` **没有** env 回退、必须显式给（缺省时锚点落 `--home`，其自身回退 `GROVEFS_HOME`），而 `--meta-store` 有回退键 `GROVEFS_META_STORE`（源码 `resolve_store()`，见 §9.4 表）——多集群部署时它是最需要警惕的全局键（见 [9.8](#98-一台客户机的多集群--多视图--多凭据)）；服务端侧坐标只在服务进程启动时读一次。优先级恒为 `flag > env > 配置文件 > 默认`（见 [9.1](#91-取值链：一条恒定的优先级)）。

> **回归来源**：上述行为由 `.build-bin/test_config.sh`（`config` 套件 37 断言）端到端钉住：优先级链、注释/`export`/引号值/非 `GROVEFS_*` 键忽略/坏行定位警告/读不到的显式 `$GROVEFS_CONFIG` 不致命、以及一台不带任何坐标纯由文件驱动的真 FUSE 挂载。

### 9.8 一台客户机的多集群 / 多视图 / 多凭据

配置文件与环境变量喂给命令的是**一套进程级全局坐标**：一条 grovefs 命令只读一份文件（§9.2 的择一关系），每个 `GROVEFS_*` 键只有一个值，**不存在按挂载点、视图名或凭据自动匹配**的机制。多集群共存的正确形态 = 每次执行时让命令**恰好看到那一个集群的那一套值**。

| 形态 | 写法 | 适用边界 |
| --- | --- | --- |
| 每集群一份 conf，逐次 `$GROVEFS_CONFIG` | `GROVEFS_CONFIG=~/grovefs-gfs.conf grovefs mount --view alice -m ~/mnt/alice` | 交互机主力形态；两条命令各读各的文件，地址与凭据互不可见，天然不串 |
| shell 函数封装 | `gmnt_gfs() { GROVEFS_CONFIG=~/grovefs-gfs.conf grovefs mount --view "$1" -m "$2"; }` | 同上，省掉每次的环境前缀；函数名即集群名 |
| systemd 每视图实例、各带 `EnvironmentFile=` | 模板 unit（[§5.4](#5-·-手把手部署（生产环境，从零到验收）-·-入门) 的 `grove-mount@.service`）里用 `EnvironmentFile=/etc/grovefs/%i.env`，每实例一份 0600 坐标文件 | 常驻多集群挂载；凭据按实例隔离，journal 可按实例审计 |
| 会话内 `export` | `export GROVEFS_MANAGER=…` | **仅限单集群会话**——多集群下它是下方串值陷阱的直接来源 |

> **串值陷阱（实测行为，不是假想）**：配置文件**只填尚未设置的键**（§9.1），所以 shell 里残留的 A 集群 export 会**静默压过** B 集群配置文件：先导过 `GROVEFS_MANAGER=<A 地址>`，再指 `GROVEFS_CONFIG=<B 的文件>` 执行 mount，解析回显仍是 `<A 地址>` 那一套集群。规避：常驻做法用**每集群 conf + 函数封装**而不是 export；切换集群前 `unset`，或用 `env -u GROVEFS_MANAGER -u GROVEFS_TOKEN grovefs …` 起命令；挂载回显的 `manager … resolved meta […] data […]` 与 `using remote metadata service at …` 是核对坐标的免费手段。

两份文件的示例（gfs 三机集群与 §9.3 的 10.3.10.170 集群并存于一台客户机，均 `chmod 600`）：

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

> **控制面在多集群下的隔离**：`view`/`apikey`/`mcp` 的 `--meta-dir` **没有 env 回退**（§9.4），逐集群显式给（gfs-client 上是 `--meta-dir ~/meta`）是防误改的第一道闸；`--meta-store` 则回退读全局的 `GROVEFS_META_STORE`——残留 export 会把治理命令指向**另一套 PG**，切集群前务必 unset 或走函数封装；`GROVEFS_HOME` 会经 `--home` 回退间接挪动控制面锚点，多集群机器上不要长期置它。

[← 上一章**§8 视图创建与使用**](#8-·-视图创建与使用-·-入门) · [下一章 →**§10 核心概念**](#10-·-是什么：核心概念与四种视图-·-零基础可读)

## PART III · 懂原理

会用之后再看机制：四种视图的模型、字节与元数据各存在哪、权限两层栈、跨客户端一致性。

## 10 · 是什么：核心概念与四种视图 · 零基础可读

> **本章目标**分清四种视图形态（正本/滤镜/门牌/复印册），并记住三条硬规则。**前置**§1 的六个关键词；会用 `ls/cat/mkdir`。**可跳过**只想快速跑通的读者看完「四种视图一张表」即可去 §2。

一句话：把「谁能看到什么（视图）」和「字节实际存在哪（对象）」拆开。每个用户一棵独立目录树，互不可见；字节统一落在物理块目录里，只存一份。

#### 视图 view

每个用户一棵独立目录树（层级自定义，互不可见）。SQLite 部署是 `<meta-dir>/meta/<view>/<view>.db`；PG 部署是一个 `grovefs_v_<hex>` schema。

#### 数据对象 object

文件的真实字节：`blocks/` 下一个 UUID 命名的对象（大文件可条带成多块）。目录项只存对象 key，不存字节。

#### 存储根 · --home

`blocks/` + `meta/` 的默认根：给节点侧动词和两个服务当回退（存储机一般点名自己的 `--meta-dir` / `--data-dir`）。**挂载不读它**——客户端本地零落盘，字节与目录树都只在服务端那两份目录里。

> **三句话记住：**

- 视图 = 目录树 + 指针，**字节永远在 `blocks/`**；删名字不等于删字节（最后一个引用才回收）。
- `--view` 是**任意标签**，不是 Linux 用户；两台机器挂同一个 `--view alice` = 看到同一棵树。
- 权限看 **token / API key**，不看系统 uid；隔离粒度是**整棵视图树**，不是单个路径。

>

**--view 到底是什么？（跟 Linux 用户名没关系）**

它不调 `getpwnam`、不校验 uid、不要求 `useradd`。`alice`、`team-a`、`u42`、`研究组` 都可以，只用作两处：① 库名/schema；② 挂载点上显示的 `grovefs:<view>` 标签。

树内可以 `mkdir`/`touch` 任意多个文件与目录、任意深度，与自家 home 无差异；`--manifest` 只是预建骨架的入口，不是路径数量上限。

鉴权不来自 Linux 身份，而来自**能访问存储根** + **服务端准入**（可选 `--token`，或可撤销的 `--require-api-key` + `mount --api-key`）。

### 四种视图：先分清「正本 / 滤镜 / 门牌 / 复印册」

写入数据**不会**创建基视图——写只是往已经存在的树里加节点。基视图由 `view create --view` 显式创建（`import` 目标不存在时也会建树）；**未知视图名直接拒绝**，`meta-server` 的 `M_OPEN` 与直连后端的节点侧命令同一条判据，**不存在**任何退回懒创建的开关。四种形态落盘对照表：

> **显式创建（必读）**：挂载一律经 `meta-server`，它的 `M_OPEN` 判据是——`meta/<名字>/<名字>.db`（PG 下是 `grovefs_v_<hex>` schema）不存在时直接拒绝，带可读原因，**从不**在挂载时创建空库。这条规则没有开关。

#### 基视图 = 正本

真实物理树 `meta/<V>/<V>.db`；数据归属的正本，能写内容、删名会真正回收字节。

#### 派生 = 只读滤镜

不建树，只写 `meta/<基>/<D>.layout`（nested 默认，落在基视图目录内；flat 下 `meta/views/<D>.layout`）＋（`base B` + 规则）；挂载只读，写回基视图。

#### 别名 = 门牌号

不建树，只写一行 `alias R`；挂载就是 R，全树可写，R 的真名暂时不能直挂。

#### fork = 复印册

复制目录项到 `meta/<基>/<F>/<F>.db`（nested 默认，嵌在基视图目录内；flat `meta/<F>/<F>.db`）；结构可改、内容只读，字节与基视图共用。

#### 四种形态一张表

|  | 基视图 | 派生视图 | 纯别名 | fork |
| --- | --- | --- | --- | --- |
| **本质** | 一棵真实物理树 | 基树 + 规则（不建树） | 名字 → 真实视图（不建树） | 一棵独立物理树（目录项从基树复制） |
| **创建命令** | `view create --view V` | `view define --name lens_D --base B --rules F` | `view alias --name bias_A --real R` | `view fork --name X --base B` |
| **新增文件**（nested 默认） | `meta/V/V.db` | `meta/B/lens_D.layout` | `meta/R/bias_A.layout` | `meta/B/F/F.db` + `meta/B/F/F.layout`（定义随树） |
| **改目录** | 可写 | 只读 | 可写 | 可写 |
| **写内容** | 可写 | `EROFS` | 可写 | `EROFS` |
| **删一个名字** | 摘基树的名字；账本归零才释放字节 | 删不了（走基） | 等同在真实视图上删 | 只摘 fork 自己的名字；基树不动 |
| **删除整个视图** | `view rm --base`：删树 + 回收无人持有字节 | `view rm --name`：只删定义 | `view rm --name`：只删定义，真名恢复 | `view rm --name`：删定义 + 自己的树 + 重建账本 |

#### 选型：我的场景该用哪个

| 场景 | 用哪个 | 具体效果 | 一条命令 |
| --- | --- | --- | --- |
| 团队共享一棵树，各自读写 | **基视图** | Alice 写文件 → Bob 下次访问立刻看到（同一棵树） | `grovefs view --meta-dir D create --view team` |
| 给审计员一个只读视图，隐藏 `/tmp` 和内部文档 | **派生视图** | 写一条规则 `hide /tmp`，他看不见，你照常可写 | `view define --name lens_audit --base team --rules hide.txt` |
| 公开数据集换个好记名字，不让外部看到内部真名 | **别名** | 外部挂 `bias_public`，内部 `raw-data-2024` 暂不可挂 | `view alias --name bias_public --real raw-data-2024` |
| 把摄取的乱目录重新整理成人能读的结构，不上传新文件 | **fork** | 复制目录树 → 任意改名/移动 → 内容字节共享不复制 | `view fork --name lab --base team` |
| 把基视图一小部分装进新结构并改名 | **fork + graft** | 建空 fork（基视图写在 `--base`）→ 按计划装入指定文件，逐条改名（`graft` 省略 `--src` 时继承该基） | `view fork --base team --empty --name lab` `view graft --name lab --map plan.tsv` |

> **三条硬规则：**① 派生挂载只读，`write`/`truncate` 回 `EROFS`；fork 结构操作放行、内容写回 `EROFS`。② 只有全局账本 `refs.db` 归零，对象才真正回收。③ 派生/别名/fork 都**不是安全边界**——能挂基名的人仍看到全树；硬隔离用独立视图 + token / API key。

#### 三个常见追问（别把「滤镜」当成「复制」）

| 追问 | 答案 | 从哪里能看出来 |
| --- | --- | --- |
| 派生是不是把基视图**复制**了一份？ | **不是。**只落一份 `.layout` 文本，不复制目录项、不复制字节。读目录时按规则在基树上实时算出形状。没自己的树，所以改不了。 | `view define` 后只有 `meta/B/lens_D.layout`（nested；flat 下 `meta/views/lens_D.layout`），无 `D` 的树库；`view list` 打的是 `view 'D' -> base 'B': …(read-only)`。 |
| 别名是不是就是基视图换了个名？ | **是。**同一棵树、同一份字节。唯一区别是名字治理：别名存在期间真名 `R` 被拒。 | 只在真视图目录下占一行 `meta/R/bias_A.layout`（nested；flat 下 `meta/views/bias_A.layout`）写 `alias R`；在 `A/` 里写的文件在 `R/` 里立刻看到（同一个 inode）。 |
| fork 是不是完整元数据，能改目录但删不掉底层数据？ | **前半对。**fork 有自己的可改目录树；内容写 `EROFS`。删名字只摘 fork 侧，基树不动；字节回收看账本归零。 | `view fork` 新建 `meta/B/F/F.db`（nested 默认，嵌基目录；flat `meta/F/F.db`）并在 `refs.db` 记账；`view rm` 删 fork 的树，基树不动。 |

**派生视图有必要吗？能不能用「别名 + 只读 API key」代替（选型深挖，可跳过）**

**只在你要「整棵树只读」时可以代替；只要你需要改形状，就不能。**两者管的是**两个正交维度**：key 管「能不能写」，派生管「看得见什么、在哪个路径」。

| 维度 | 别名 `A -> R` + 只读 key | 派生视图 `D over B` |
| --- | --- | --- |
| 挂载后看到的树 | **整棵树** | **规则留下的形状**（被排除的名字 `ls` 报 `ENOENT`） |
| 能否重组路径 | 不能（形状与 `R` 一致） | 能（`map`/`link`） |
| key 的粒度 | 只有「绑定视图 + ro/rw」两档 | 规则本身是**路径级** |
| 数量与名字 | 一个真实视图**只能有一个别名**，期间真名不能挂 | 数量不限，基视图照旧可挂 |
| 只读的性质 | **权限**：可原地 `set-ro` 热切换（服务端门禁双向热生效，各 ≤1s 复检窗；仅握手时 key 已 ro、内核已落只读的挂载解除需重挂） | **契约**：换 rw key 挂载仍 `EROFS` |

**结论：**只是「别让人写」→ 只读 key 足够（连别名都不需要）；还要「别让人看见全部」或「换个路径给他」→ 必须用派生（或独立视图）；两者可叠加。安全边界始终是 key/视图，`.layout` 只是呈现规则。

**fork 的四步账本实测：删名字 ≠ 删字节（完整表与时间语义对比在 §14.8.1）**

**要义：**fork 不复制字节，只多记一个持有者。基视图写入 → `holders=1`；`view fork` → `holders=2`；fork 里 `rm` → `holders=1`（**字节还在**，基视图仍能读）；基视图也 `rm` → 账本归零、对象真正回收。「fork+删行」能物化出同样的可见形状，但换来快照语义（基树变更不跟随、20,201 条目实测 fork 0.61s/3.5MB vs define 0.00s/47 字节）。选型：**冻结一份、跟基树脱钩 → fork；同一棵活树的多套只读视图 → 派生**。

#### 每条命令落什么盘（一句话版；全表见 · [§22](#22-·-命令速查-·-全员速查) · ）

四条主命令的落盘（nested 默认）：`view create`/`init` 建 `meta/V/V.db`（挂载缺库**直接拒**）；`view define`/`alias` 只在基视图目录里写一行 `meta/B/lens_D.layout`（flat 下集中到 `meta/views/X.layout`）；`view fork` 建 `meta/B/F/F.db` + 同目录 `meta/B/F/F.layout` + 记账；`view rm` 删定义/树并重算账本。字节永远只在 `blocks/<2hex>/<key>`（桶名 = `FNV-1a(key) % 256` 的两位小写十六进制，不是 key 的前缀），所有视图只存 `data_ref`。逐命令完整表见 [§22](#22-·-命令速查-·-全员速查)。

`view` 系命令的参数（`--name/--base/--real/--retire/--rules/--manifest/--data-dir` 等）全表见 [§22](#22-·-命令速查-·-全员速查) 命令速查。

规则文件的四个动词（`hide/only/map/link`）与 `mount --view X` 的选树解析顺序在 [§14.11](#1411-派生视图的四个指令：-·-hide-·--·-only-·--·-map-·--·-link-·-详解) 与 [§14.10](#1410-视图制作规则总表：四种形态、名字、定义文件与解析顺序)；想先跑一遍四种形态的完整命令，直接去 [§14.12 实操配方](#1412-实操配方与最佳实践（可直接粘贴的完整帧与命令序列）)。

**最容易踩的 8 个坑（点开）**

1. **写数据不会创建基视图。**新建树只能用 `init`/`view create`/`import`；挂载缺库直接拒绝，不会创建任何空树。
2. **派生视图只读，而且不是权限边界。**能挂基名的人仍看到全树；要隔离用独立视图 + token/API key。
3. **别名会把真实名锁住。**别名存在期间 `mount --view R` 被拒；删别名后真实名恢复（仅新挂载）。一个真实视图同时只能有一个别名，轮换用 `--retire` 一条命令完成。
4. **fork 只复制目录，不复制字节。**内容写 `EROFS`；删 fork 不影响基树；基树后来新增的文件不会自动出现在 fork；三档后端同一语义（SQLite 复制 `.db` 的行、PG 跨 schema `INSERT … SELECT`（多实例档 `--pg-instance` 改走源库快照 → 目标库逐行写入）、treedb 的新树种在基所在那个实例上）；treedb 档的 fork 树在引擎里，`M_OPEN` 也照引擎清单判定 fork 名（`find_tree_home`），所以三档挂上后是同一套语义；只有 `view graft` 在该档被拒（§14.9.2）。
5. **`--layout` 与发布的 `.layout` 定义文件是两回事。**前者只影响本次挂载、可写；后者是服务端命名定义、只读（nested 落基视图目录，flat 在 `meta/views/`）。本地同时给 `--view 派生名 --layout F` 时，显式 `--layout` 优先、已发布定义被绕过；若目标视图根本没创建，会直接报错。建议二选一。
6. **只有账本归零才真正回收字节。**删派生/别名只删定义；删 fork 只删自己的树；在任意视图里删名字，都要等 `refs.db` 没有其它持有者才释放对象。
7. **`view define` 可以先于基树存在。**它会提示 base tree missing，挂载时才强制；先 `view create` 再 define，少一次排错。
8. **拼错视图名会直接报错，不会长空树。**本地与服务端都拒绝未创建的视图名——这是唯一行为，没有开关。

**报错对照：**`EROFS` = 只读文件系统（派生挂载、fork 内容写）；`EPERM` = 操作不允许（向合成目录新建、服务端派生写门禁）。

#### 四种写意图在哪一步失败（open / write / fsync 时点对照）

同一句“写不进去”，四种形态报错的**步骤**不同。内容只读的挂载不再申请内核页缓存写回（writeback），追加/普通写的 `EROFS` **在首次 `write(2)` 即返回**，与截断类的 open 即拒同档；shell 的 `>>` 会当场报错退出，不再有假成功。唯一保留的例外是**经服务端（`meta-server`/`data-server`）挂载运行中的视图被 `apikey set-ro` 原地切换**（内核挂载标志无法中途改变）：失败要等服务端门禁在 fsync 往返时才可见；本机 `--home` 挂载没有服务端凭据门（准入由文件系统权限把关），`set-ro` 不影响已建挂载。下表逐形态标明失败时点，逐 `open` 探针回显见下方代码块。

| 形态 | 结构写 mkdir / rename / unlink | 内容写·截断类 open(`O_RDWR\|O_TRUNC`)、`truncate` | 内容写·追加/普通写 `O_WRONLY` / `O_APPEND` / `O_RDWR` 的 `write()` | shell `>>` 追加的观感 |
| --- | --- | --- | --- | --- |
| **基视图**（可写 key） | 放行 | 放行 | 放行 | rc=0，字节确实落盘 |
| **纯别名** A→R（底层可写） | 放行（同一棵树） | 放行 | 放行 | rc=0；写在 A 即写在 R（同一 inode） |
| **派生透镜** D over B | `EROFS`（挂载整树只读，`mkdir` 当场报错） | `EROFS` | `EROFS` | 写不过去；`>>` 也报错，无假成功 |
| **fork**（结构可写 / 内容只读） | 放行（整理目录自由） | `EROFS` **在 open 即拒**（`shell >` 截断 rc=1） | `EROFS` **在首次 `write(2)` 即返**（无页缓存缓冲；新建空文件后的第一个写同样当场拒） | rc=1 并报 `只读文件系统`，无假成功 |
| **只读 API key** | **重新挂载**时与派生透镜同路（`client_ro` → 内核 RO）：全部 open 即拒；**经服务端挂载被 `set-ro` 原地切换**时：写门禁在服务端，本地无内核标志可改（本机 `--home` 无凭据门，`set-ro` 不影响已建挂载） | 重挂：open 即拒；set-ro 切换：服务端拒，失败在 fsync 往返可见 | 同左两分支 | 重挂后无假成功；`set-ro` 切换瞬间已有挂载内 `>>` 仍可能 rc=0（≤ 复检窗口 + 脏页未刷），ro 生效/恢复各有 ≤1s 复检窗口（挂载内不重连） |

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

> **为什么截断类在 open 就拒、追加类在首次 write 就拒：**`O_TRUNC` 的截断是打开语义的一部分，元数据层可在 open 判定内容面只读直接回 `EROFS`；追加/普通写本是数据操作，而内容只读的挂载**不向内核申请 `WRITEBACK_CACHE`**，每个 `write(2)` 都是同步的 FUSE 写请求，文件系统层的只读门因此能在第一次写就把它拒回用户态（fork 挂载本就没有写吞吐可损失：所有写都会被拒）。可写基视图的挂载仍然启用 writeback 合并，顺序写吞吐不受影响。

四种形态的完整命令走读（建树→派生→fork→别名→清理）见 [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) 与 [§14.5](#145-显示透镜：-·-mount---layout-rulestxt)–[§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork) 各节案例。

### 常用参数速查

每项一句话说清「干什么 + 怎么写」，详细语义见各章节。

| 参数 | 干什么 | 怎么写 | 详见 |
| --- | --- | --- | --- |
| `--home DIR` | 节点侧动词与两个服务的默认存储根（`blocks/` + `meta/`）；**挂载不读它** | `grovefs --home /data/myfs view create --view team` | §2 / [§8.2](#82-挂载视图（只指一个引导地址）) |
| `--meta-dir DIR` | 服务端元数据根（`meta/` 所在） | `meta-server --meta-dir /data/cluster` | §5 |
| `--data-dir DIR` | data-server 实际落盘字节目录 | `data-server --data-dir /data/gfs` | §5 |
| `--view V` | 视图名（任意标签，与 Linux 用户无关） | `mount --view alice` | §10 |
| `-m DIR` | 本机挂载点 | `mount --view alice -m /mnt/alice` | §2 |
| `--meta-server` / `--data-servers`（已从 mount 移除） | 曾用于手敲两个服务地址；**现已从 `mount` 整体移除**，只余 `du`/`gc` 等节点侧动词读取 | 节点侧：`du --view X --meta-server H:20053 --data-servers H:20100 --total` | [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址) / §13.5 |
| `--stripe-bytes SIZE` | 条带分块尺寸（默认 16MiB，仅对 roster 解析出的多地址 data 列表有意义） | `mount --stripe-bytes 8M` | §13.2 |
| `--manager HOST:PORT` / `--roster-key-file F` | 挂载**唯一**手写的坐标：只指这一个引导地址，元数据/数据坐标由 manager 签发的 roster 一次解析（缺 key 即拒挂） | `mount --view alice --manager 10.0.0.9:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice` | [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址) |
| `--register-with HOST:PORT` / `--join-key-file F` | 节点向 manager 注册自己；`--advertise-addr` 报对外地址，`--deployment` 归入哪份声明 | `data-server … --register-with 10.0.0.9:50055 --join-key-file /etc/grovefs/join.key` | [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址) |
| `--token STR` | 共享准入口令（服务端 + 客户端同值） | `data-server --token xyz`；客户端 `mount --token xyz` | §5.3 |
| `--api-key ID:SECRET` | 可撤销 per-caller 凭据 | `mount --api-key 05b4:fa2f`（env `GROVEFS_API_KEY`） | §11.1 / §14.9.1 |
| `--meta-store URI` | PG 直连（控制面 + 元数据全走 PG） | `view --meta-store postgres://user:pw@host/db list` | §6.4 / §11.2 |
| `--ro` / `--no-cache` | 只读挂载 / 关闭全部客户端缓存 | `mount --view X -m /mnt/x --ro` | §12 |
| `--layout F` | 挂载时本地规则（仅本次，可写） | `mount --view X -m /mnt --layout my.rules` | §14.5 |
| `--stats` | 分阶段延迟遥测（p50/p90/p99） | `mount --view X -m /mnt --stats` | §19 |
| `--cache-ttl SEC` | 放大内核 attr/dentry 缓存 TTL（默认 2s） | `mount --cache-ttl 30` | §21 |
| `--bw-read / --bw-write RATE` | 客户端带宽整形（如 `50M`；`0`=不限） | `mount --bw-write 100M` | §19 |
| `--no-readdirplus` | 关闭 READDIRPLUS 提速回退（排障用） | `mount --no-readdirplus` | §21 |

[← 上一章**§9 命令瘦身与配置**](#9-·-命令瘦身与配置-·-零基础可读) · [下一章 →**§11 共享视图与权限**](#11-·-共享视图与权限模型-·-进阶)

## 11 · 共享视图与权限模型 · 进阶

> **本章目标**看懂两层权限栈（token 准入 + api-key 门），会铸「视图绑定 / 只读」key、原地热切换、轮换 secret、撤销。**前置**§6 场景 B 已跑通一个远程挂载。**可跳过**本机试用可以两道门都不开（它们都是服务端的可选项），只读「一图看懂」即可；key 铸造速查在 §14.9.1。

GroveFS 的权限栈只有两层——**令牌 = 集群准入，view 名 = 树选择**。`--view` 字符串本身不是身份：任何 uid 只要挂同一个 `--manager` 部署（roster 解析出同一个 meta-server）+ `--view alice` 都会落到 alice 的同一棵权威树上，看到彼此写入，多人共享一个视图开箱即用。

### 一图看懂：客户端(viewer) → 门控 → view → 存储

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

> **多机 LAN 共享一棵树需要 PG 吗？——不需要。**共享能力来自「同一个 `meta-server` + 同一个 `--view`」，与底层是 SQLite 还是 PG **无关**。默认 embedded SQLite（零外部依赖）就支撑多客户端挂载、写串行化、实时失效推送，已由 `metasrv`/`freshness`/`locks` 套件在纯 SQLite 上证明。**PG 只在服务端**：`--meta-store` 是 `meta-server` 独有的选项，客户端没有、也不感知。

**那什么时候该换 PG？（两者二选一，不是叠加）**

- **替代关系**：同一棵权威树只落在其中一种后端上。用 SQLite 就不需要装 PG；换 PG 后视图树不再落 `.db` 文件，控制面（视图定义 / 密钥 / 审计）也一并进 PG 的 `grovefs_control` schema，本地不留任何控制面文件。
- **PG 的增量价值**：把持久化 / HA / 备份 / PITR 交给成熟数据库，外加元数据**写并行**。
- **写并行（PG 独有，opt-in）**：SQLite 后端对同一 view 是**单写者**（一条权威连接 + 互斥锁，写串行）；换 `--meta-store postgres://…` 后写路径放宽为至多 8 连接的 **SERIALIZABLE 写池**（HopsFS 路线，事务基座交给 PostgreSQL 自带 SSI），不相交行上的并发写真正并行提交、冲突侧透明重试（详见 §11.2）。
- **写侧也缓存 prepared statement**：读池早就在缓存（每连接 ≤16 条），写连接现在对等（每连接 ≤32 条）；`postgres` 0.19 没有 `prepare_cached`，所以是自建的 per-connection 语句表，事务体 SQL 零改动。单连接一次事务 577–670µs → 316–330µs，台架写吞吐 N∈{1,4,8} 3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s（§6.2 的 PG 写吞吐行即这三档）。

### 11.1 多人共享同一 view（逐调用方差异化权限 = 视图绑定 / 只读 key）

多台机器、不同 OS 用户，都 `mount --view alice --manager … --roster-key-file …`，就落进同一棵树：元数据经 `meta-server` 集中（一棵 SQLite/PG 树，串行化写）、内容经 `data-server` 集中（一份 `blocks/`）；`ls` 或 `cat` 立刻跨端可见，实时失效推送保证收敛。

若需在同一棵共享树里区分职责（只读审阅者，或限制某调用方只能碰某棵视图），给每个角色铸一把**视图绑定 / 只读 API key**——在中心元数据根上铸造（`--meta-dir` 与 meta-server 同名同目录）：

```text
# rw 协作者：只能开 alice、可读写
$Y apikey --meta-dir /data/cluster create --label coworker --for mount --view alice
# 只读订阅者：只能开 alice、且写一律被服务端拒
$Y apikey --meta-dir /data/cluster create --label reader   --for mount --view alice --ro
$Y apikey --meta-dir /data/cluster list                                          # 查看 view / rw 列
$Y apikey --meta-dir /data/cluster set-ro --id <ID> --rw                         # 只读→读写，原地热切换（不带 --rw / 带 --ro 则切回只读）
$Y apikey --meta-dir /data/cluster revoke --id <ID>                              # 撤销（支持唯一前缀）
```

#### 两个维度：绑哪棵树 / 能不能写

- **视图绑定 `--view V`**：key 只能开 V，开别的视图在 `M_OPEN` 处即 `E_AUTH` 拒（携拒因原文）；省略 `--view` 则是可开任意视图的系统级 key。
- **只读 `--ro`**：每个写意图 op 在服务端**逐 op 动态重查**、回 `E_NOTPERM`（客户端 FUSE 侧落 `EPERM`，data 面内容写 `EROFS`，区别于 HA 备机的 `E_ROFS` 故障转移信号）；读照常放行，`M_OPEN` 回包并提示客户端只读挂载。**可原地切换**：`apikey set-ro --id <ID> --rw` 切回读写、不带 `--rw`（或 `--ro`）切回只读——服务端在每秒的活会话复验 tick 上重读凭据行的当前 `ro` 值（与 revoke 同一条路径），故已建立的挂载**无需重铸、无需重连**即在 ≤1s 内按新值放行/拒绝；唯一例外：握手时已落内核只读的挂载要解除 OS 层 cap 仍需重挂（服务端门禁已翻，但内核在到达服务端前就先拒写）。

#### 凭据存在哪、怎么收回

- **存放**：SQLite 部署是控制面库 `<meta-dir>/meta/_control/api_keys.db`（表 `api_keys(id, label, secret_hash, scope, view, ro, revoked_at, owner, note, expires_at, created_by, secret_hint, secret_enc)`）；PG 部署是 `grovefs_control.api_keys`，无本地文件（控制面随元数据后端走，见 §11.2）。鉴权只查 `secret_hash`（SHA-256 摘要）；`secret_enc` 是同一把凭据 `<id>:<secret>` 的**可逆密文副本**（`sbx1.<nonce>.<ct>.<mac>`，需 store key 才开得动，`apikey secret` 读的就是它），明文从不以可读形态入库，故只拿到 `api_keys.db` 仍结不出可用凭据；`secret_hint` 存的是**头 4 位 + 尾 4 位**指纹（不可逆推），所以「在列表里看到 key」与「拿到可用凭据」是两件事；`note`/`expires_at`/`created_by` 是三笔台账，期限由服务端在每次鉴权时比较（过期的 key 与吊销同等拒，且行仍列出）。
- **撤销**：`revoke` 只把行标记为 revoked（历史调用保留归属）；服务端每秒在有流量的连接上复证一次，被封挂载打印服务端拒因后**干净自卸载**（不留 `Transport endpoint is not connected`），其他 key 的挂载不受影响。
- **uid 只用作归属**：客户端上报 uid 默认 `geteuid()`、可 `mount --run-as-uid N` 覆盖，只记进锁仲裁与审计，**从不作为访问控制门**。

#### 两个必须知道的行为边界

- **加锁类 op 归写意图**：`flock`/`F_SETLK`（含锁续约）要写中心 `locks` 表，只读 key 对它们一律 `E_NOTPERM`→`EPERM`；只读角色若需共享锁做读协调，得改用一把读写 key。
- **撤销是 op 驱动**：封停边界是「撤销后的首个服务端往返」——完全由内核缓存回答的读不需往返、不会被打断（下一次往返即封）。

> **诚实边界**：TCP 客户端自报 uid 属 **advisory**（客户端可伪造），真正的集群准入由 `--token` / `--require-api-key` 把关，「谁能碰哪棵树、读写还是只读」由 key 的 `--view`/`--ro` 绑定在服务端硬强制。由 `mountkey` 套件 76 条断言证明（视图绑定 key 跨视图拒挂与审计归属 / 只读 key 服务端强制写拒 / `set-ro` 在活挂载上 rw↔ro 原地热切换·免重连）。

### 11.2 元数据后端可切换：SQLite ↔ PostgreSQL

仅指 `meta-server` 的权威存储；客户端看到的**线协议不变**。默认 embedded SQLite（一 view 一 `<home>/meta/<view>/<view>.db`），也可以整体换为 PostgreSQL（换芯步骤全貌见 [§5.9](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门)）：

- **二选一，不共存不叠加**：给了 `--meta-store postgres://…` 后视图树只进该后端，不再创建或打开任何视图 `.db`；`db-path` 里留下的 `.db` 只是换库前的旧副本，服务端不再读写它。
- **控制面跟随后端**：视图定义 / 密钥 / 审计全进共享 schema `grovefs_control`（`view_defs` / `api_keys` / `mcp_calls`），`grovefs view` / `apikey` / `mcp` / `data-server` 加 `--meta-store`（或 env `GROVEFS_META_STORE`）接同一 URI，本地不落任何控制面文件。

```text
# 默认（SQLite）
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110

# PostgreSQL：一 view 一个 schema grovefs_v_<hex(view)>，事务化 rename/unlink/lock
$Y meta-server --meta-store postgres://user:pw@10.0.0.9:5432/grovefs --listen 0.0.0.0:50110   # PG 下 --meta-dir 可省，服务端本地不落权威数据

# 客户端命令完全一致（仍 --manager host:port --view alice）
$Y mount --view alice \\
     --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- **中途换库是单向搬移**：单视图元数据用 `view export/import`（同一份宿主无关 JSONL 两档通用，`xfer` 套件两档实证，[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)）；整库级另走 `pg_dump`（PG）/ 冷拷 `.db`（SQLite）。不支持双写；换库步骤见 [§6.4](#6-·-六个场景：照着抄即可-·-入门)。
- **非 SQLite 档与自研 HA 互斥**：`--meta-store postgres://…` 或 `--meta-store treedb://…` + 任一 `--role standby / --peer / --witness` 在启动时直接 fail-fast，报错原文点名那个 scheme（`VACUUM INTO` 快照复制是 SQLite 特性）；PG 上 HA 请交给 PostgreSQL 自己的**流复制 / logical replication / PITR**——那本来就是比文件级快照更强的机制；treedb 档由**引擎自己的 WAL 与快照**恢复，原生快照转发在该档未实现，`meta-server` 单实例跑。
- **控制面随元数据后端走**：SQLite 部署下 key/审计落 `api_keys.db`、视图定义落 `<name>.layout`（v3 `nested` 默认嵌在各基视图目录 `meta/<基>/` 内；`flat` 才在顶层 `meta/views/*.layout`）；PG 部署下两者全进 `grovefs_control` schema——一次 `pg_dump` 覆盖树+锁+控制面，没有本地要单独冷拷的控制面文件（`control` 套件实证；见 §16.2）。
- 建表由服务端在 view 首次 `M_OPEN` 时幂等 `CREATE SCHEMA IF NOT EXISTS` + `CREATE TABLE IF NOT EXISTS` 完成，不需要预迁移脚本；根节点固定 id=1，`setval(pg_get_serial_sequence(...), MAX(id))` 对齐序列，`ROOT_INO` 语义与 SQLite 完全一致。
- **写并行（PG 独有，opt-in）**：默认 SQLite 后端对同一 view 是**单写者**（一条权威连接 + 互斥锁）；换 `--meta-store postgres://…` 后写路径改为至多 `PG_WRITE_POOL_SIZE = 8` 连接的 **SERIALIZABLE 写连接池**（HopsFS 路线，事务基座交给 PostgreSQL 自带 SSI）：不相交 `(parent_id, name)` 行上的并发写真正并行提交，读写重叠的一例由 SSI 中止并透明重试（200µs–25ms 指数退避、`SERIALIZATION_MAX_ATTEMPTS = 12`），`SQLSTATE 40001/40P01` 绝不外泄给 POSIX 调用方；`rename` 的环检查读、`unlink` 的引用计数 GC 读都并回同一事务。这是把「单权威写者」放宽为「单权威调度（serially equivalent）」，I1–I4 在任意 SSI 接受的调度下逐条不变。
- **多个 PG 实例：实例注册表 + 视图放置**（存储布局、schema 结构、路由与切换机制专项见 [§24.2–§24.5](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶)）：`--meta-store` 接受内联逗号列表（自动命名 `pg1..pgN`）或 `file:` 实例注册表（每行 `名字 = postgres://…` 或字段行 `名字 | 主机[:端口] | 账号 | 口令 | 库名`，首条 = 控制面；坏行带行号 fail-fast 拒绝启动），每个视图的 `grovefs_v_<hex>` schema 落在**恰好一个**实例上，落点由放置表 `grovefs_control.view_placement`（只存实例名，凭据不入库）说了算：`view create` 自动选放置数最少的实例、`--pg-instance` 显式钉住（网页管理台的新建基视图表单把同一个决定做成下拉：清单动态来自 `store.info` 的 `pgInstances`，默认「自动」=最少负载且点名当前落点、每项附已放置视图数，单实例/非 PG 档不显示；总览页另列出同一份账本的**实例视图分布**——创建下拉、总览账本、服务端放置器读的都是同一张 `view_placement` 表）、fork 默认跟随基视图（`view fork --pg-instance` 把树钉到分片，[§24.4](#244-多实例：实例注册表--视图放置)）、`view import` 自动放置、`view move` 事后搬家（[§24.5](#245-切换机制：把已存在的视图搬到另一实例（-·-view-move-·-）) 四步切换 snapshot→build→flip→retire）、`view rm` 忘记放置行。客户端不感知实例——meta-server 在 `M_OPEN` 时按解析序（单实例直传 → 放置行 → 扩容自愈 → 老哈希分片回退）选路，控制面不可达时**拒绝而非猜**（[§24.4](#244-多实例：实例注册表--视图放置)）。`view list` 跨实例合并、`refs rebuild` 逐实例重算后求和、服务端 `gc` 跨实例并集扫描。边界：①一个实例 = 一份独立的「元数据 + 内容」域（`grovefs_refs.holders` 每实例一本、SQL 事务跨不了库），所以**每个实例必须配自己的 data-server**；②fork 可跨实例（树落分片、账本持有记在基视图所在实例、路由写放置行），`graft` 的源与目标必须同实例（点名两个落点的错误，而不是连错服务器）；③给实例集合加机器**不影响**已放置视图的落点（放置行说了算），同集群建第二库不提升容量（`max_connections` 是 per cluster process）。取证 `test_pg.sh` 第 8 节 55 项断言（含 move 四步实测）+ `.build-bin/probe_pg_shard.sh`（哈希路由兼容层：两库 8 视图 schema「一个且仅一个」、同一 meta-server 服务两侧、跨分片不串账）+ 解析/放置 15 条单测（`shard_tests`）。
- **为什么没做 Redis**：Redis 的 K/V+TTL 模型与视图树（rename/unlink/hardlink/refcount GC 需事务、锁需行级仲裁）不同构——把 relational 语义硬塞进 Redis 等于在应用层重做一个 PG，收益为负。**GroveFS 只加 PG，不加 Redis**。

> 由 `test_pg.sh` 19 个断言证明（拒绝 PG+HA 组合、单客户端 CRUD/rename/hardlink/symlink、`docker exec psql` 直接数 `grovefs_v_<hex>` 行数、跨客户端 mount A/B 收敛、hardlink unlink 跨端可见）；**写并行**另由 `pg_ssi` Rust 套件（5 项：distinct-parents 并行、同名竞争唯一胜出、并发 rename、hardlink 双名并发 unlink 仅一次 GC、混合 create+rename 收敛）与 `pg_parallel` bash 套件（三挂载 45 并发 create 墙钟远低于串行等效、同名并发 mkdir 恰一次成功且 `node` 表恰一行、无序列化错误外泄）端到端证明；无 PG 主机上均自动 SKIP，不拉低 GREEN。

[← 上一章**§10 核心概念**](#10-·-是什么：核心概念与四种视图-·-零基础可读) · [下一章 →**§12 跨客户端一致性**](#12-·-跨客户端一致性-·-进阶)

## 12 · 跨客户端一致性 · 进阶

> **本章目标**知道「默认即新鲜」、什么时候才要 `--no-cache`；会用跨机 `flock` 锁。**前置**§11 的多客户端共享。**可跳过**只有一路客户端在用就不需要锁；语义与回收看本表即可。

| 模式 | 命令 | 行为 |
| --- | --- | --- |
| **实时失效推送**(默认,推荐) | 远程挂载（roster 解析出 meta-server） | 一客户端写成功后,meta-server 经事件总线向同用户其它订阅者广播失效(`inval_entry`+`inval_inode`),对端下次访问**即时可见**,无需轮询。 |
| `--no-cache` 强一致兜底 | 加 `--no-cache` | 关闭内核属性/dentry 缓存并 `FOPEN_DIRECT_IO` 直读,写立即可见。代价:零客户端缓存,往返更多。 |

> **失效须成对推送**:`inval_entry`(目录项)与 `inval_inode`(inode)要一起发,否则对端可能拿到陈旧属性。

> **增长型大文件靠「最后关闭补发权威失效」收敛**：可写基视图的挂载启用了内核 `WRITEBACK_CACHE`，对端的缓存 `i_size` **只随 `inval_inode` 推送刷新、不随 attr TTL 过期**。而流式写的 `mtime` 推送按约 1 次/秒逐 inode 限流(压制每写一次的元数据放大)，最后一次 `SETATTR(size)` 又因「后端长度已等于目标」被短路跳过——于是写尾若干字节落在最后一个被推送的中间长度之后。GroveFS 因此在 `release`(内核最后一次关闭)对「本次挂载真正写过」的 inode **无条件补发一次** `touch_mtime`，广播 `Event::Inode` 把已提交的最终长度发布出去，对端由此收敛到全量。只读打开不进脏集合、零额外 RPC；脏集合的查/插用**共享读锁守卫**(命中才升级独占锁)，流式写不会为此在挂载线程间额外串行化。实测：48 MiB `dd conv=fsync` 期间对端 50 ms 紧轮询稳定收敛到 `50331648` 且 md5 相符。

> **已知边界(writeback 异步 flush)**：`WRITEBACK_CACHE` 下内核**可能**在 `close` 返回之后才把残余脏页回写；这种「关闭后异步 flush」不再经过挂载层的 `release`，故其最终长度变更要等对端**下一次访问**或强一致兜底才可见。同步写模型(`dd conv=fsync`、写完即 `read` 的常规应用)不受影响。若需对任意异步回写也即时强一致，用 `--no-cache`(走 `FOPEN_DIRECT_IO`，无脏页缓存，写立即可见)。

> **默认即新鲜**：非 `--no-cache` 时 A 写成功 → B 下次访问即时可见，无需轮询（`freshness` 套件实测 <500 ms）。`--no-cache` 是针对 writeback 脏页与失效交错竞争窗口的更保守兑底，不是保新鲜的唯一通道。

> **分布式 advisory 锁**：`flock`/`fcntl F_SETLK` 经 meta-server `locks` 表集中仲裁，**跨进程、跨机生效**；主备切换后锁随快照存活。锁回收：进程崩溃 → FUSE release 即时删；daemon 整机崩溃 → lease（默认 15 s）过期被扫；持有者由心跳续约，永不超时。advisory 语义与 NFS/SMB 一致（非合作应用不阻塞）。**伸缩边界**：等锁占住 FUSE worker 线程，同挂载点多进程同时等锁时其他请求排队——等锁多的场景调大 `--threads`。

[← 上一章**§11 共享视图与权限**](#11-·-共享视图与权限模型-·-进阶) · [下一章 →**§13 数据处理与 GC**](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶)

## 13 · 数据处理：布局 / 条带 / GC / 备份迁移 · 进阶

> **本章目标**看懂字节怎么落盘（`blocks/` 256 桶）、条带编码、删除与真正回收（账本）、备份迁移边界。**前置**§17 架构与原理。**可跳过**只关心视图形状的读者跳 §14；备份清单直接查 §13.4。

这一章只讲字节那一半：对象落盘位置、多 server 条带、删除与真正回收的差别、备份迁移边界。视图形状在 [§17](#17-·-架构与原理-·-专家)、[§14](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶)。

### 13.1 物理布局

- **单对象**:`blocks/<2hex>/<key>`,一文件=一对象文件;对象按 key 哈希自动扇出进 256 个桶子目录,单层即止——单目录条目数不随总量增长,千万级对象下备份/遍历工具不退化；桶名是 key 的纯函数，启动时预建 256 个，热路径不做 mkdir。
- **key 命名**:写入时生成 UUID 作对象 key,存进视图 `data_ref` 字段。
- **条带编码**:`data_ref` = `s<N>:<stripe>[:<fp>]:<uuid>`（`<fp>` 是成员 id 集合的指纹，只在身份模式下出现；位置模式保持三字段），第 i 块 key = `{uuid}#{i}`,落在 `servers[i % N]`——启用了 `--member-id` 时槽位按成员 id 排序后的**身份**确定（列表顺序无关），未启用时是**列表下标，不是地址**。key 里编码 `N`、条带大小与（身份模式的）成员集合指纹，所以某台成员换 IP、换端口、换机器，只要在 `-o data=` 列表的**原位替换那一项**就能自动识别：元数据不用改，已写对象不用 rebal（读完全自描述；轮转放置 `i % N` 只决定新写入对象落哪台）。身份模式下列表以任意顺序列出同一批机器都正确读写，集合换人则被指纹检出并拒挂。未配 `--member-id` 时三种错配后果不同：**数量不符会被明确拒绝**（报 `laid out across N servers but this mount has M; refusing to remap`）；**顺序错位会被 stat 检出**——每个非空条带对象的 `{uuid}#0` 必定在成员 0，若在别的成员上就被报为“服务器对、顺序不对”而不出数（否则整棵树会被读成一堆 0 字节的空文件）。`read` 路径本身仍只按分块定位，不做这层回溯。**无 `s` 前缀 = 单对象**（未启用条带的存储形态，对任意长度的列表都落在成员 0）。
- **元数据布局 v3：一棵树一个目录 + 家族归属**：每棵物理基视图树自成一个目录 `meta/<view>/<view>.db`，控制面集中在 `meta/_control/`（账本/密钥/账号库），`.xfer/` 是 export/import 的服务端暂存区——**目录名就是类型**，点开头与 `_` 开头的目录永不被当视图枚举。在此 v2 形态之上，本版报的布局是 **v3**：一个基视图的**新建**家族成员（fork 的树、派生/别名的 `.layout`）默认**落进基视图自己的目录**（`nested`：fork 落 `meta/<基>/<fork>/<fork>.db`、定义落 `meta/<基>/<name>.layout`），目录结构直接显出「从属于谁」；`grouped` 把它们收进 `meta/<基>/forks/`、`meta/<基>/views/` 子目录隔离；`flat` 回到 v2 顶层平铺（`meta/views/*.layout`）。策略记在 `meta/.family`（`flat`|`nested`|`grouped`，缺省 `nested`），**只决定新建往哪落、读取一律扫描**（旧布局照读、混放共存）。起服务 `meta-server --family-layout …` 定调，随时改 `grovefs layout --meta-dir D set-family …`（免重启）。老的 **v1 扁平**形态（`meta/` 下平铺 `team.db`/`refs.db`）**没有命令读它**：形态用 `grovefs layout --meta-dir D show` 查（报 v1 还是 v3 与 `family mode`），迁移用 `grovefs layout --meta-dir D migrate`（离线，先 `--dry-run` 看计划，见 [§16.4](#164-升级与滚动变更)）。为什么**种类必须写进名字**而不是只写进路径（一个名字有五种落点、读取一律扫描），以及 CLI / MCP / 控制台 `def.put` **三个写入口共用同一句拒绝文案**的契约与被否方案，见 `docs/adr/0007-def-name-prefix.md`。

#### 13.1.1 元数据库里到底存了什么：三张表 + 一本共享账本

每个物理视图是一棵独立 SQLite 库 `meta/<V>/<V>.db`（PG 后端换成 schema `grovefs_v_<hex>`，表名列名相同，整型升 BIGINT/BIGSERIAL）。三张业务表：`node`（目录树）、`ctrl`（HA 纪元）、`locks`（锁租约）；跨视图引用计数在同级 `meta/_control/refs.db`。**一句话记法：名字在 node，字节在 blocks/，归属计数在 refs.db，身份是 ino。**下面每个字段都写清「是什么 · 谁写 · 何时变」，`view export` JSONL 即：首行头 + 一行一个节点。

**① `node`：一行 = 父目录下的一个名字，不是「一个文件」。**硬链接 = 两行不同 `name`、同一个 `ino`、同一个 `data_ref`；目录 = `is_dir=1` 且 `data_ref` 为空；符号链接 = `link_target` 非空且 `data_ref` 为空。

| 字段 | 类型 / 约束 | 含义 | 谁写 · 何时变 |
| --- | --- | --- | --- |
| `id` | INTEGER PRIMARY KEY（PG `BIGSERIAL`） | 行号：这一行在库内的身份，**根固定为 `1`**；别的行通过 `parent_id` 指向它 | INSERT 时分配；rename、改属性都不动它 |
| `ino` | INTEGER，可空（老库在打开时回填 `ino=id`） | **GroveFS 自己的 inode 号，就是内核看到的 `st_ino`**；**硬链接共享同一个 ino**。新名字的 ino 起手等于自己的 `id`；`view fork` 与 `view export+import` 连号原样复制，所以基树里的硬链接在 fork 里仍是硬链接；`view graft` 会重新分配号，但**源里共用一个 ino 的几个名字接进来仍共用一个新 ino**（硬链接关系保住）。`getattr`/`setattr` 全按它查行，**rename 不改它**；**`st_ino` 随库走、迁机器也不变，但 `st_dev` 是 FUSE 每次挂载新分配的**——按 `(dev, ino)` 二元组去重的备份/同步工具在重挂或迁库后要重建映射，只按 ino 查（`find -inum`、`stat -c %i`）不受影响 | create 在同一事务里 `UPDATE node SET ino=id`；`ln` 复用源 ino。之后永不改变 |
| `parent_id` | INTEGER，可空 | 父目录的 `id`；**根为 NULL** | `rename`/`mv` 换目录时改它（同时刷 `ctime`） |
| `name` | TEXT NOT NULL | 这一项在父目录里的名字，**单段、不含 `/`**；**根的名字是一个 `/`** | create / rename；与 `parent_id` 组成唯一键 |
| `is_dir` | INTEGER NOT NULL | `0` = 非目录，`1` = 目录。FUSE 的 `FileType` 由它与 `link_target` 还原——**没有单独的「类型」列** | 创建时定，之后只读 |
| `data_ref` | TEXT，可空 | **内容对象的 key**：对象文件落在 `blocks/<2hex>/<key>`（桶名 = `FNV-1a(key) % 256` 的两位小写十六进制，与 key 前缀无关）；条带大文件写成 `s<N>:<stripe_bytes>:<uuid>`，第 i 块 `{uuid}#{i}`。**目录与符号链接为空**；普通文件在创建/导入时就分配 key（0 字节也有 key，指向一个空对象） | 写入/导入时生成。多行（硬链接）与多视图（fork/graft）可共享同一 key，能不能删字节由 `refs.db` 决定（§13.3） |
| `link_target` | TEXT，可空 | **仅符号链接**：链接指向的原始字符串，可以是相对路径、绝对路径，也可以悬空；符号链接的 `mode` 恒为 `0777`、`data_ref` 为空，`st_size` 取目标串长度 | FUSE `symlink()` 写入；目标改名不追踪（POSIX 语义） |
| `mode` | INTEGER NOT NULL | **只有权限位，不含文件类型位**：`0755`=493、`0664`=436。类型看 `is_dir`/`link_target` | `chmod`（同时刷 `ctime`） |
| `uid` / `gid` | INTEGER NOT NULL | 数字形式的属主 / 属组；**不存用户名**，跨机迁移要保证 uid/gid 映射一致 | `chown`（同时刷 `ctime`） |
| `mtime` / `atime` / `ctime` | INTEGER NOT NULL | **Unix 秒**（不是纳秒、不是毫秒）：内容修改 / 访问 / 元数据变更。三个时间都按 `ino` 更新，所以**一个硬链接被写，所有名字的时间戳一起变**。**`atime` 不会因读而自动刷新**（读不写库，避免每次读都落盘），只有 `touch -a`/`utimensat` 显式设它 | 写刷 `mtime+ctime`；`touch -a` 刷 `atime+ctime`；rename/chmod/chown 只刷 `ctime` |
| `UNIQUE(parent_id, name)` | 唯一约束 | 同一目录下不允许重名；并发 `create` 同名只有一胜，另一个拿到 `EEXIST` | 数据库强制，不靠应用层先查后写 |

每个字段是怎么被用到的，还能从索引看出来——**索引就是读路径的清单**：

| 索引 | 键 | 为什么存在 |
| --- | --- | --- |
| `idx_node_ino` | `(ino)` | **最热的读路径**：`getattr`/`setattr`/`open` 全按 `ino` 找行，没有它就是全表扫 |
| `idx_node_parent` | `(parent_id)` | `readdir` 列子项 |
| `idx_node_parent_kind` | `(parent_id, is_dir)` | 目录的 `nlink = 2 + 子目录数`，本质是一个按 `is_dir` 过滤的 `COUNT`；把 `is_dir` 放进键才是 index-only（10 万子项 9.6 ms → 0.02 ms），而 `ls -l` 每屏都会走一次 |
| `idx_node_dataref` | `(data_ref)` | 反查「还有哪些名字挂着这个对象」：unlink 判断本视图最后一个名字是否离开、硬链接计数、`refs` 记账 |

**② `ctrl`：`(k, v)` 键值表，今天只有一个键。**

| k | v | 含义 |
| --- | --- | --- |
| `epoch` | 整数，HA 纪元 | 主备每接管一次 +1；data-server 用它做 fencing，拒收旧主的写意图帧。缺行或值为 `0` = 这个视图从未启用 HA。**`view fork` 与 `view export/import` 有意不复制 `ctrl`**（新视图是新纪元）；整目录冷拷会把 epoch 带过去，所以迁移后旧主必须先停（§13.4） |

> **别把它当 inode 计数器**：新 inode 不走游标分配，就是自己那行的 `id`（硬链接复用源的 ino）。`ctrl` 里没有 inode 游标，删掉这一行也不会影响创建。

**③ `locks`：一行 = 一个字节区间上的一个锁租约**（POSIX `fcntl` 锁与 BSD `flock` 都落在这里）。

| 字段 | 含义 |
| --- | --- |
| `id` | 自增行号（PG `BIGSERIAL`） |
| `ino` | 锁住哪个 inode（= `node.ino`）。**按 inode 而不是按名字加锁**：给一个硬链接加锁，另一个名字看到同一把锁 |
| `owner` | 内核给的锁 owner（打开描述符的身份）。**同一 owner 的区间重叠算「转换」，不同 owner 重叠才判冲突**；`release` 时按它精确摘除 |
| `sid` | 挂载会话 id：**每个守护进程自己生成**（时钟+pid+计数器混淆，非零），盖在它授出的每一把锁上；后台心跳按它批量续约；`0` = 不参与续约的旧行，到期自然消失 |
| `l_start` / `l_end` | 字节区间两端（**闭区间**）：内核给的 `l_start`/`l_len` 到这里已是 `start`/`end`（`l_len=0` 的「到文件尾」= `u64::MAX`，入库时钳成 `i64::MAX`） |
| `pid` | 持锁进程 pid，**只用于诊断与 `F_GETLK` 回给客户端**——判活不看它 |
| `ltype` | `0` = 读锁 `F_RDLCK`、`1` = 写锁 `F_WRLCK`、`2` = 解锁 `F_UNLCK`（与 wire 码一致，跨版本稳定） |
| `expires_at` | **租约到期（Unix 秒）**，默认 15 s（`GROVEFS_LOCK_LEASE_SECS` 可调）。每次加锁/解锁事务开头先清过期行，守护进程每 `lease/3`（默认 5 s）按 `sid` 续一次。**正常退出与 `SIGKILL` 都由内核 `release` 摘行；守护进程自己崩溃才靠租约到期回收**——所以锁最多卡一个租约，不会永久卡死 |

**④ `meta/_control/refs.db`：跨视图的对象持有账本**，只有一张表 `holders(data_ref TEXT PRIMARY KEY, holders INTEGER NOT NULL)`。

| 字段 | 含义 |
| --- | --- |
| `data_ref` | 对象 key，与 `node.data_ref` 同值 |
| `holders` | **有多少个视图还挂着这个名字**（不是「多少个名字」）：某视图里这个 key 的第一个名字出现时 +1，最后一个名字摘除时 −1，**只有归零才真正删字节**。账本在视图库之外，所以删除节点与记账必须在同一个 `IMMEDIATE` 事务里提交（§13.3） |

> **账本宁高估、不低估**：把 `meta/x/x.db` 拿 `rm` 掉、或换 `--home`，视图内的名字不见了但账本还记着——结果只是对象多留（不会误删）。`grovefs refs --meta-dir D rebuild` 按现存视图树重算即可归位。

**三张表的 .schema 原样输出（真实，可对照你自己的库）**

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

`ino` 是 `node` 表的显式列（建表 DDL 就包含它，没有迁移补列）。**写 SQL 时别依赖列位置，一律写列名**。

**另外两个本地库（可选控制面，不属于视图树）**：`meta/_control/api_keys.db` 里 `api_keys`（`id`=随机 id 不是明文 key、`label`、`owner`=所属账号、`secret_hash`=摘要、`created_at`、`last_used_at`、`revoked_at`、`scope`=`any|mcp|mount|admin`、`view`=绑定的真实视图名、`ro`=只读位、`note`=备注、`expires_at`=有效期（NULL 即永不过期）、`created_by`=铸造它的账号、`secret_hint`=`头4…尾4` 指纹）与 `mcp_calls`（`ts`、`key_id`、`key_label`、`method`、`tool`、`ok`、`detail`）；PG 后端这两张表落在 `grovefs_control`（列名只有两处差异：绑定的视图叫 `view_name`、`ro` 是 `BOOLEAN`，另加一个 `seq` 身份列用于审计排序），视图定义另存 `view_defs(name, definition, updated_at)`（`name`=定义槽名即 `.layout` 文件名、`definition`=整份 `.layout` 正文、`updated_at`=改定义的时间；热重载的变更票据取 PG 行版本（`SELECT xmin::text`，每次 UPDATE 必变、内容相同的重读不变），所以改完下一轮探测就生效）（§11.1）。

**⑤ 自己查一屏（真实输出）**。元数据库就是普通 SQLite，**只读查询随时安全**（WAL 允许并发读）；**不要手写**——写路径带着唯一键、账本事务与时间戳规则，绕过它们等于自造不一致。先在测试根上纳管两个文件：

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

读法：根是 `id=ino=1`、`parent_id` 空、名字是 `/`、权限 `0755`（493）；`docs` 是目录所以 `ref` 空，`a.md` 的 `parent_id=4` 指向 `docs`；两个文件的 `mode` 在本机 `umask 002` 下是 `0664`（436），`ref` 是对象 key 的前 8 个字符。`id` 是本行身份、`ino` 是内核看到的 inode：两者在这里相等，是因为新名字的 ino 就取自自己的行号。**可逐列对上**：`id/ino/parent_id/name/is_dir/mode` 与三个计数是可复现的；`ref` 与账本里的 key 是写入时现生成的随机 UUID，你跑出来是另一串十六进制（长度与位置一致）。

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

`ctrl` 空 = 没启用 HA；`locks` 空 = 当前没进程持有锁（锁是随用随建的租约，不是常驻表）。账本里两个 key 各被 **1 个视图**持有，就是 `team` 自己——此时任何人删这两个文件都删不掉字节，除非 `team` 先摘名字。

### 13.2 多 data-server 条带(聚合容量/带宽)

```text
# 条带成员集 10.0.0.5:50100,10.0.0.6:50100 与元数据 10.0.0.5:50110 由 manager define --data/--meta 声明
$Y mount --view alice \
     --manager 10.0.0.9:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- 文件 ≥ 分块尺寸才拆块；分块尺寸由 `--stripe-bytes`（env `GROVEFS_STRIPE_BYTES`）配置，默认 **16 MiB**——它逐对象记进 `data_ref`，改配置只影响此后新建的对象，旧对象按各自记录的尺寸继续可读，同一集群可混用不同的值。小文件自然只落 chunk0(单节点)。
- 条带读写内部复用分块并行 IO 原语。
- roster 解析出**单地址** data 列表就是未启用条带：整对象落那一台，key 不带 `s` 前缀（此时给 `--stripe-bytes` 会如实提示无效）。
- **成员身份 `--member-id`（消除顺序隐患）**：每台 data-server 以唯一的 `--member-id N`（或 `GROVEFS_MEMBER_ID`）启动后，条带放置按**成员身份排序**而非 `manager define --data` 声明的列表顺序——以任意顺序列出同一批机器都正确读写，换机器/换 IP 原位替换即可；每台成员机保持唯一 id 且集合不变，集合变了（哪怕台数不变）会被指纹检出并拒挂，而不是静默读错块。同一 key 空间里混用身份/位置两种模式会被拒挂。不配 id 时保持按列表下标的历史位置模式，调整声明的列表顺序会静默错路由既有对象（§13.1）。

> **诚实:**条带的价值是把大文件摊到多节点的**聚合容量**。单条已饱和链路(loopback/单网卡)上实测**无吞吐增益**,须真独立链路才能测出收益——无实测数字不声称收益。

### 13.3 删除 / GC

`unlink` 后视图解除引用,后端据 key 尽力删全部分块;条带 `remove` 展开删所有 chunk,**幂等**(残留块可被 GC 清)。

**跨视图共享对象的引用账本 `refs`**：一个 `data_ref` 命名唯一一个底层对象，却可能被多个物理视图同时挂着名字（`view fork` 与 `view export/import --as-fork` 复制同一批 `data_ref`、派生视图/别名共享基视图字节；而 `grovefs import` 把同一源文件导进两个视图时各得一个**独立 key**——两处 `blocks/` 都是源文件的硬链接，字节仍是同一 inode、零额外占用，但账本按 key 分别计数）。视图内引用计数看不见别的视图，单看它会误删他视图仍在引用的对象。故记账落在 `<base>/meta/_control/refs.db`（PG 后端落共享表 `grovefs_refs.holders`）：每个视图 ATTACH 该账本，holder 计数与节点增删进**同一个 IMMEDIATE 事务**（`BEGIN IMMEDIATE` 在事务开始就取到 `refs.db` 与视图 db 的写锁，中间态不会被其它写者看见；`refs.db` 本身与视图 db 一样跑 `journal_mode=WAL`，见下方性能与崩溃窗口两条）。物理删除的准确规则是“**该视图内此 key 的最后一个名字被摘除、且全局账本再无其它视图持有**”——只有此时才 `backend.remove`。视图 db 被 out-of-band 删除（`rm meta/x/x.db`、新 `--home`）只会让账本**高估**、对象多留不误删；`grovefs refs --meta-dir D rebuild` 按现存视图树重算 holder 归位（SQLite 档重写的是 `meta/_control/refs.db`）；PG 档是**同一条命令**（`refs --meta-store postgres://… rebuild`）：逐实例枚举 `grovefs_v_*` schema（多实例注册表时各实例账本各自重算——同库 fork 记同库，跨库 fork 的持有记回基视图所在实例（放置行 `ledger_instance`），所以重算时跨库 fork 的行只计入账本所在实例、替它在树所在库写的行被清掉；全局口径仍是逐实例重算后求和）、逐树取 `SELECT DISTINCT data_ref`、按“还有几棵树命名它”重写 `grovefs_refs.holders`，删掉没有任何树认领的行；两档口径见 §22.1）。一棵树读失败就整体中止，所以方向永远是“多留字节”而不是少算。**只有基视图（`grovefs view create` 显式创建的物理树）的删除才真正回收底层字节**，派生视图/别名只读挂载、其删除从不物理 GC。无账本行的键即该视图私有（空账本不需要任何初始化步骤）。对账本高估留下的残留页（没有任何树命名、账本也不再记账），离线审计/回收用 `grovefs gc`（§16.8）。

> **为什么 `LEDGER_SERIAL` 不是吞吐墙（实测）**：账本写天然被串行化——`BEGIN IMMEDIATE` 会一次取到所有 ATTACH 库（含共享 `refs.db`）的写锁，所以无论多个视图、多个引擎还是多个进程，真正排队的位置在 SQLite 里；进程内 `LEDGER_SERIAL` 只是把加锁顺序固定下来（防死锁 + 公平排队），**不是额外瓶颈**。实测（release、同机多视图并发、`cargo test --release --test meta_ledger -- --ignored --nocapture` 可复跑）：1/2/4/8 视图并发 create **1416 / 1397 / 1274 / 1264 ops/s**、rename **9.5–12.1k**、unlink **1.2–1.5k**——**几乎不随视图数下降**（8 视图仅比单视图低 11%）；临时**去掉** `LEDGER_SERIAL` 反而更差（8 视图 create **1264 → 1018 ops/s**、rename **11.3k → 6.3k**，因为 SQLite 的 busy 退避轮询取代了公平排队）；临时把账本三函数改成 no-op 则 unlink 升到 **~10k/s**——说明成本在「共享账本文件自己的提交」，不在进程锁。因此：**不拆锁、不分片**（分片后一个事务要同时改多个账本时仍回到全锁，动态 ATTACH 又会让崩溃窗口与重建更难），改为把账本降到与视图 db 同一档：`refs.db` 也跑 WAL，8 视图 create/unlink 从 **1264 / 1213** 升到 **~2.5k / ~1.7k ops/s**（三次复跑 2513–2585 / 1686–1717），计数语义不变（仍一视图一行、仍与节点行同事务提交）。

> **崩溃窗口（诚实边界）**：视图 db 与 `refs.db` 都在 WAL 下，而 SQLite 明确规定——主库处于 WAL 时，跨 ATTACH 库的事务只保证**单库原子**、**不保证作为集合原子**（WAL 不能参与 master journal；`strace` 实测同一事务的双库提交没有主日志文件，只有各库自己的日志/帧）。所以进程恰好在两个库提交之间被杀（或掉电丢 WAL 尾部），理论上可能落到「node 行已提交、holder 行未提交」：账本少计 1，该视图再摘最后一个名字时会把仍被别视图引用的 blob 判为可释放。反方向（只多计）是安全的：对象多留、`grovefs gc` 可回收。这个窗口没有任何锁能消除，只能改布局（账本与树同库：PG 后端就是 `grovefs_refs` 共享表 + 单 schema，天然单库原子）；修复入口是 `grovefs refs rebuild`（按现存树重算 holder，能修计数，修不回已被删的字节）。日常 `SIGKILL`/重启路径不会触发它（提交是一次 `sqlite3_step`，不存在应用层可中断点），故本轮按“记录限制”处理，不做架构改动。

### 13.4 备份与迁移

- **数据对象**:`blocks/` 就是普通文件目录,可直接 `rsync -a -H`/文件系统快照备份。
- **视图库**:SQLite——`meta-server` 与节点侧动词共用同一个落点 `<meta-dir>/meta/<view>/<view>.db`(`--meta-dir` 的回退是 `--home`)。**勿在有写活动时裸拷 DB 文件**;不能停机就 `sqlite3 <db> ".backup"`/`VACUUM INTO` 做一致性快照;HA 模式由 meta-server 用备份 API 复制(见 §18)。PG 后端时 `backup_to_bytes` 有意返回错误,交给 PG 自己的流复制/PITR。
- **元数据不绑定硬件**:`node` 行只存 `data_ref`(对象 key),对象路径 `blocks/<FNV1a(key)%256 两hex>/<key>` 是 key 的纯函数;没有绝对路径、设备号、主机名或宿主 inode。换机器/换系统只要把 `blocks/` + `meta/` 一起带走即可用(详见 §14.8.2)。按视图迁移的实测规模:5052 节点的视图 `export` 0.19s/1.16 MB、`import` 0.56s(含账本重建)，与数据量无关。
- **拓扑边界**(数据分布、非硬件绑定):多盘 `--data-dir` 的数量与顺序要一致(等盘克隆原位顶替不影响定位,增删/调序才重映射;或合并成单 root);条带 `s<N>:` 要保留 N 个成员——配了 `--member-id` 时顺序无关但集合不可变，未配时顺序也是布局的一部分;整目录冷拷会把 HA `epoch` 带过去,旧主必须先停;PG 后端用 `pg_dump`/逻辑复制。

### 13.5 磁盘用量快速统计（ · grovefs du · ）

**问题**：系统 `du -sh` 对 FUSE 目录每个条目发一次 `getattr`，串行无批，1.5 万文件要 20–30s。`grovefs du` 绕开 FUSE，直接一次 SQL 拿树结构 + 一次 `OP_BATCH_LEN` 批量拿大小，实测 15k 文件 **50–100 ms**（快 500–1000×）。

#### 三种取元数据的入口

| 入口 | 写法 | 适合场景 |
| --- | --- | --- |
| **元数据服务 RPC**（推荐） | `--meta-server HOST:20053` + `--data-servers HOST:20100` | 客户端机不能直连 PG（防火墙 / 安全）；du 用与服务端准入同一把 api-key 通吃（`--api-key`）。**服务端背后是哪种后端，本句写法一样** |
| **直连 PG** | `--meta-store postgres://…` + `--data-servers HOST:20100` | 运维机与 PG 同网，无 API-key 也能跑 |
| **直读本地 SQLite** | `--meta-dir D`（同一存储根的回退写法是 `--home D`） | 运维机就坐在元数据那台机器上：`meta/<view>/<view>.db` 与 `blocks/` 都在本机，不起服务也能出数 |

> **字节来源的判定**：先看 `--data-servers`（含 `GROVEFS_DATA_SERVERS`），再看 `--data-dir`，最后退回**树所在的 store root**——本地 SQLite 部署的 `meta/` 与 `blocks/` 同在一个根下，所以 `--meta-dir`/`--home` 一个参数就够。经 `--meta-server`/`--meta-store` 取树时本机没有对应的字节，两个地址都没给就直接拒绝统计：`no data source to measure: pass --data-servers <host:port> … or --data-dir <dir holding blocks/>`。部分对象不在选中的根里（多盘放置、事后搬盘）时照常出数，但在 stderr 报 `warning: N of M object(s) are not in the data source and count as 0 bytes`——少算了多少要看得见。这句警告只给服务端明确回答 `ENOENT` 的对象：超时、拒连、读失败、`EIO` 都是“没人回答”而不是“字节不在”，一律报错不出数。地址列表的台数与对象 `s<N>` 布局不符（包括同一棵树里混有扩容前后的两代布局）在任何探测之前就按方向拒绝：少了提示“把整列表一次给全”，多了提示“只按写入时那 N 个地址、原顺序给”，绝不把布局错配说成对象丢失。但条带对象**分块真丢**与整对象丢失不同：`du` 的诊断扫描走严格长度，二分停在首个缺失分块后会多探一块——若其后仍有存在的分块，说明对象是**损坏**而非截短，单独报 `warning: N of M object(s) are damaged striped objects and are excluded from the total (their true size is unknown)`，不可确认的字节不计入总数；首分块缺失而后续分块存在也同样判损坏，不再给出错位的极小总值；尾块丢失仍按 EOF 静默短报（那是止于末尾，不是洞）。挂载侧的 `len` 保持普通路径：读丢失对象依旧 `stat size` 变短/变 0 而不报 `EIO`（属已知缺陷，与 du 不同路，详见下方“会不会出声”表）。`du` 是只读命令，不会为了测量去创建 `blocks/`。

#### 对象丢失 / 数据源不对时，各命令会不会出声（运维查阅矩阵）

“字节不在了”不是一个单一事件，不同命令对它的反响不同。下表逐情形标明“会 / 不会出声”，以便运维知道该拿哪个命令去探。未出声的挂载读丢失属**当前版本已知缺陷（未实现、诚实标注）**。

| 情形 | 命令 / 路径 | 会出声吗 | 具体表现（逐字回显关键词） |
| --- | --- | --- | --- |
| 整个对象不在选中的根里（多盘放置、事后搬盘） | `du --data-dir R` / `du --data-servers A` | **会** | stderr：`warning: N of M object(s) are not in the data source and count as 0 bytes (…)`；总数偏小但可见 |
| 数据源根本没给（经 `--meta-server`/`--meta-store` 取树、无本机字节） | `du` | **会（拒统计）** | `no data source to measure: pass --data-servers <host:port> … or --data-dir <dir holding blocks/>`，不出数 |
| 地址列表台数与对象 `s<N>` 布局不符（少给 / 倒序 / 混两代） | `du --data-servers` | **会（拒统计）** | 探测前按方向拒绝（如 `this tree was written across N data-servers but --data-servers names M …`）；绝不把布局错配说成对象丢失 |
| 条带对象的**中间分块**真丢 | `du` | **会（判损坏）** | stderr：`warning: N of M object(s) are damaged striped objects and are excluded from the total (their true size is unknown); first: … has a gap at chunk #K …`；损坏字节不计入总数，不再静默短报 |
| 条带对象的**首分块**真丢（后续分块仍在） | `du` | **会（判损坏）** | 同上进 `damaged` 告警（`missing its leading chunk #0 but a later chunk is present`），不再给 `55B` 这种错位的极小总值 |
| 条带对象的**中间分块**真丢，经挂载读取 | 挂载内 `read` / `stat` | **不会（当前缺陷）** | `stat size` 截短到首个缺失分块的偏移（如 40 MiB 对象报 16 MiB），整文件读 rc=0 且内容纯为缺口前缀（与存活首分块字节一致），缺口后存活分块亦不可见，不报 `EIO`；仅 `du` 判损坏 |
| 读一个对象已丢的文件（fd 缓存已清 / 重挂后） | 挂载内 `read` / `stat` | **不会（当前缺陷）** | `stat size=0`、整文件读 rc=0 空内容，不报 `EIO`；需靠 `du` 的 warning 或离线 `gc` 发现 |
| 对象被外部 `mv`/`rm`，但挂载进程已建立 | 挂载内旧 fd | **不会（且不可观察）** | data-server 按 key 长期缓存原始 fd，旧 inode 仍可读写；统计上“无变化”是假象，要清缓存/重启后才可测 |
| `view rm --base` 时数据根打不开 | `view rm --base` | **会（拒后出声）** | 元数据树已删、字节未收时：`error: cannot open data root <路径> …` 并给出离线 `gc` 回收提示（把“树已删”与“字节未收”分开陈述） |
| 条带对象全在远端、本机无 `blocks/` | `gc --meta-dir D`（审计） | **会（不误报为空）** | ``objects: 0 local block(s) — N striped layout(s) … which gc does not audit (use \`grovefs du\` for their bytes)``；不会邀请对 0 字节重跑 `--apply` |

> **一句话选型：**要“发现字节丢了”用 `du`（整对象不在数据源、列表不符、条带分块损坏都会出声；但挂载读丢失仍静默——属未实现项）；要“回收无人引用的页”用离线 `gc`；要“把账本归位”用 `refs rebuild`。挂载读本身不担当完整性校验。

#### 命令例（与真实回显）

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

> **配置文件对应的 du 用法**：`GROVEFS_META_SERVER` → `--meta-server`，`GROVEFS_DATA_SERVERS` → `--data-servers`，`GROVEFS_TOKEN` → `--meta-token`/`--data-token`，`GROVEFS_API_KEY` → `--data-api-key`/`--meta-api-key`。写了配置文件后，常用命令就变成 `grovefs du --view X --total`。

#### 参数表

| 参数 | 默认 | 作用 |
| --- | --- | --- |
| `--view V` | ——（必填） | 要统计的视图名（基视图名或别名均可） |
| `--meta-server HOST:PORT` | `GROVEFS_META_SERVER` | 元数据服务地址；走 `M_TREE_DUMP` RPC，无需直连 PG |
| `--meta-store URI` | `GROVEFS_META_STORE` | PG 直连 URI（`postgres://user:pw@host/db`） |
| `--meta-dir DIR` | `--home` 的 store root（`du` 不读 `GROVEFS_META_DIR`，见 §9.4） | 本地 SQLite 元数据根（`meta/<view>/<view>.db` 在此下） |
| `--data-servers HOST:PORT` | `GROVEFS_DATA_SERVERS` | data-server 地址，一次批量 RPC `OP_BATCH_LEN` 拿大小 |
| `--data-dir DIR` | `--meta-dir`/`--home` 的 store root | 直读形态：`blocks/` 所在目录，逐个 `stat()`；字节来源优先级为 `--data-servers` > `--data-dir` > store root |
| `--meta-token STR` | `GROVEFS_TOKEN` | meta-server 的共享 token（开了 `--token` 时必带） |
| `--meta-api-key K` | `GROVEFS_API_KEY` | meta-server 的 API key（`id:secret`，开了 `--require-api-key` 时必带） |
| `--api-key K` | `GROVEFS_API_KEY` | data-server 的 API key（`id:secret`） |
| `--token STR` | `GROVEFS_TOKEN` | data-server 的共享 token |
| `--path P` | `/` | 只统计视图内这个子树（`P` 以 `/` 开头） |
| `--depth N` | 无穷 | 展开到 N 层；`0`=只当前根；`1`=加一级子目录 |
| `--total` | 关 | 一行总量（等价于 `--depth 0`） |
| `-b` / `--bytes` | 关 | 字节数输出（人类不读、机器好排序） |

> **为什么不走 FUSE 而直接接后端**：FUSE 上每个 `stat` 都要经“内核态 ↔ 用户态 ↔ TCP ↔ PG”一整套，一个来回 1.5 ms；15k 个就 22 s。`grovefs du` 把“目录树结构”（一次 SQL）与“内容字节数”（一次 batch RPC）拆开拿，各自都只一个来回，客户端内存里拼回子树累加。 **同一个 `data_ref` 被多视图共享时，本命令只在当前视图内累加**，不跨视图去重（与 `du` 语义一致）。

> **与 `du -sh` 的字段对齐**：输出“字节数 TAB 路径”，可直接接 `sort`/`awk`/入 `columns`；与 `du` 历史脚本兼容。不带 `--bytes` 时自动上人类单位（`B/K/M/G/T`）。

[← 上一章**§12 跨客户端一致性**](#12-·-跨客户端一致性-·-进阶) · [下一章 →**§14 定制与显示**](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶)

## 14 · 定制与显示：透镜 / 派生 / 别名 / fork / MCP · 进阶

> **本章目标**按「想做什么」选对手段：改形状（透镜 / 派生）、换名（别名）、整理目录（fork）、交智能体（MCP）、搬存量（import）。**前置**§10 四种视图的概念 + §6 一个跑通的场景。**可跳过**查参数可直接跳 §14.10 / §14.11 / §14.12；fork 端到端实操在 §14.8.1。

四种手段各有分工：客户端透镜（临时、可写）、服务端派生（集中、只读）、纯别名（换名）、fork（独立整理）。先看 [12.0 三问速览](#140-视图三问速览怎么定制--元数据存哪--权限怎么管)，再按意图跳转。

[**① 只想改显示形状**客户端 `--layout` 透镜（临时、可写） vs 服务端 `view define` 派生（集中、只读）](#145-显示透镜：-·-mount---layout-rulestxt) [**② 只想换个名字**纯别名 + `--retire` 原子轮换；真实名被锁住的行为与边界](#148-纯别名：名字治理：-·-grovefs-view-alias) [**③ 想把目录重新整理**fork 不复制字节；用一份计划文本把乱结构重排成人能读的目录（端到端实操 + 三种导入）](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork) [**④ 想交给智能体**MCP 10 个工具与 CLI 同一套实现；API key 门控与调用审计](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp) [**⑤ 想把存量数据搬进来**零拷贝 `import`、`view export/import` 迁移、`view rm --base` 回收](#1411-存量大量数据进来：首选零拷贝-·-grovefs-import) [**⑥ 想查硬规则**四种形态的落盘 / 命名校验 / 定义文件 / 解析顺序，以及四个动词的完整语义](#1410-视图制作规则总表：四种形态、名字、定义文件与解析顺序)

### 14.0 视图三问速览:怎么定制 / 元数据存哪 / 权限怎么管

三条主题各给一屏地图，每条指向详章——新人部署前先读这屏，零基础先看 [§10](#四种视图：先分清「正本--滤镜--门牌--复印册」)。

#### ① 如何定制视图:规则透镜,只改呈现不搬字节

定制的唯一素材是**基视图的真实显示路径**（先查再写：挂载后 `find`，或 MCP `list_view_tree`；不要照源目录结构猜）。规则一行一个动词（`#` 注释）：`hide <src>` 剪子树、`only <src>` 白名单、`map <src> <dst>` 把条目**搬**到虚拟显示路径（父目录自动合成）、`link <src> <dst>` 同一批条目**再加**一个名字。四个入口共用同一副 `LayoutMeta` 透镜，只差规则从哪来：

| 入口 | 规则来源 | 生效范围 | 写语义 |
| --- | --- | --- | --- |
| `mount --layout F` | 客户端本地文件 | 只影响这个挂载 | 全树可写,写落真实条目 |
| `grovefs view define` | 服务端定义 `meta/B/lens_D.layout`（nested；flat `meta/views/lens_D.layout`） | 所有挂 `--view D` 的客户端 | 派生挂载只读,写回基视图 |
| `grovefs view fork` | 独立元数据树 `meta/B/X/X.db`（nested 默认，嵌基目录；flat `meta/X/X.db`） | 单独一棵可组织的树 | 结构可写、内容 `EROFS`、字节共享 |
| `grovefs view alias` | `alias <R>` 一行 | 公开名 1:1 治理 | 全树可写,真实名拒挂 |

定制出的形状**可以和基视图完全不一样**:`<src>` 端被基树钉死,`<dst>` 端随你发明;想让自定义树成为视图全貌,配一条 `only <新树根>`。透镜做不到的只有凭空造内容——每个渲染条目都是基树条目的换名/镜像/裁剪加合成目录,字节永不复制。热生效:经 `meta-server` 的挂载 ≤2s 自动换形,本地 `--home` 裸挂载挂载时解析一次。详章 §14.5–§14.8.1、MCP 面 §14.9 与 `skills/grovefs-mcp/`；制作规则总表 [§14.10](#1410-视图制作规则总表：四种形态、名字、定义文件与解析顺序)、四动词逐条详解 [§14.11](#1411-派生视图的四个指令：-·-hide-·--·-only-·--·-map-·--·-link-·-详解)。

#### ② 视图元数据如何存储:一 view 一引擎,控制面跟随后端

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

名字解析链:`mount --view X` → `M_OPEN(X)` → 服务端查 `meta/views/X.layout`——首行 `base`(派生)则打开其基物理树并套上透镜、只读挂载;首行 `alias` 则直接落到真实树的同名入口、全树可写且真实名拒挂;首行 `fork` 则打开它自己的 `meta/X/X.db`;无定义则 X 就是物理视图。树与字节各走一半:`data_ref` 是两者唯一连接点(条带对象编码 `s<N>:<stripe>:<uuid>`)。SQLite 与 PG（`grovefs_v_<hex(view)>` 一 view 一 schema + 共享表 `grovefs_refs.holders`）是**二选一**替代;控制面同样跟随后端——`--meta-store postgres://…` 下视图定义/key/审计全进 `grovefs_control` schema(`view_defs`/`api_keys`/`mcp_calls`),本地不落任何控制面文件。详章 §13.1 物理布局 / §13.3 删除与账本 / §13.4 备份清单 / §11.2 后端选型;USAGE §3.0 一屏解剖。

#### ③ 权限如何管理:两层栈 + 一把可撤销的钥匙

| 层 | 机制 | 谁强制 | 粒度与语义 |
| --- | --- | --- | --- |
| 1 | token(共享口令) | 服务端握手 | 集群准入,不匹配 `E_AUTH`;客户端自报 uid 属 advisory,不参与准入 |
| 2 | `--view` 名 | 服务端路由 | 树选择,**不是身份**:任何 uid 挂同名 view 即落同一棵树 |
| 3 | API key(`--require-api-key`) | 服务端逐 op | 逐调用方:`scope` 分平面(`mcp\|mount\|any\|admin`)、`--view V` 绑定拒开它树、`--ro` 拒写(meta 面 `E_NOTPERM`/data 面 `EROFS`/锁 `EPERM`)、可撤销(活挂载 ≤1s 封停)、全量审计 |
| ✗ | 显示治理(派生/别名/fork) | —— | **不是安全边界**:只改呈现,可见即可读、可读即可写回(fork 内容除外) |

M_OPEN/OP_OPEN 按序过门:① token → ② key 门(scope/撤销/绑定) → ③ ro 写门 → ④ view 名→引擎缓存。治理面 `grovefs mcp --require-api-key` 共用同一份注册表(SQLite:`api_keys.db`;PG:`grovefs_control.api_keys`;MCP 加 `--meta-store` 即接 PG，treedb 档见 `docs/mcp_treedb.md`),`tools/call`/`resources/read` 全部落审计。详章 §11 共享视图与权限模型 / §19 鉴权 / §14.9.1 key 门与审计;USAGE §17.5.1 十步演练、§4.1 绑定/只读实测。

### 14.0.1 哪些操作会生成「基视图」：正本的四条入口与三种假象

「基视图（正本）」是唯一**能写内容、删名才真正回收字节**的物理树 `meta/<V>/<V>.db`。新人最常见的困惑是分不清哪条命令会立出一棵基视图——尤其 `fork` 也会生成 `meta/<F>/<F>.db`，但它**不是基视图**。判据只看一件事：**删除语义归谁**。

| 命令 | 生成什么 | 是不是基视图 |
| --- | --- | --- |
| `grovefs view --meta-dir D create --view V` | 空基树 `D/meta/V/V.db`（PG 档换 `--meta-store`，落 `grovefs_v_<hex>` schema） | **✅ 是**——建正本的显式一等动作，也是唯一的常规入口 |
| `view create --view V --manifest M` | 带目录骨架的基树 | **✅ 是**——`--manifest` 只决定初始层级，不改变性质（[§3](#3-·-用-manifest-预建目录层级-·-入门)） |
| `grovefs import --view V --source DIR` | 视图不存在时**顺带建**一棵基树，再把盘上目录零拷贝纳管 | **✅ 是**——建树判据与 `view create` 同一条（`` its meta DB is created if absent, like `view create` ``）；目标若是派生名则拒绝（[§14.7](#147-存量数据零拷贝导入：-·-grovefs-import-·-，目录原地不动)） |
| `grovefs view --meta-dir D import --view V --in F` | 把 `view export` 的 JSONL 装成**新的基树**（保留 id/inode/硬链接）——SQLite 档是 `D/meta/V/V.db` | **✅ 是**（默认）——但加 `--as-fork B` 时装成 fork，**不是**基视图（[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)） |
| **下面几种容易被误当成「建了基视图」，其实没有** |  |  |
| `grovefs view --meta-dir D fork --base B --name F` | 确实生成 `meta/B/F/F.db`（nested 默认，嵌基目录；flat `meta/F/F.db`）一棵**独立元数据树** | **❌ 不是基视图**——结构可写、内容 `EROFS`、字节与 `B` 共享、删除不拥有物理 GC；且必须先有基 `B`（[§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork)） |
| `grovefs view --meta-dir D define --base B --name lens_D --rules F` | 不建树，只写 `meta/B/lens_D.layout`（nested；flat `meta/views/lens_D.layout`） | **❌ 派生滤镜**——挂载只读，写回 `B`（[§14.6](#146-服务端派生视图：-·-grovefs-view-define-·--·-mount---view-派生名)） |
| `grovefs view --meta-dir D alias --real R --name bias_A` | 不建树，一行 `alias R` | **❌ 别名**——只是把可写的 `R` 换个公开名（[§14.8](#148-纯别名：名字治理：-·-grovefs-view-alias)） |
| `grovefs mount --view V -m MP --manager H:PORT --roster-key-file F` | 什么都不建 | **❌**——`V` 不存在直接报错 `views are created explicitly, so unknown names are refused instead of becoming an empty tree`；挂载从不替你立视图 |

#### 三问定命令：数据在哪儿 / 元数据后端是哪种 / 要不要骨架

选哪个入口，只由三个当下就能答上来的问题决定；三问覆盖四条入口的全部边界，没有第二套流程。

| 一问 · 起点数据在哪 | 二问 · 元数据后端是哪种 | 三问 · 初始形状 | 对应命令 |
| --- | --- | --- | --- |
| 什么都没有，先立空树 | SQLite（元数据是那台机器上的 `meta/V/V.db`） | 空根 / 带目录骨架 | `grovefs view --meta-dir D create --view V [--manifest M]`（骨架写法见 [§3](#3-·-用-manifest-预建目录层级-·-入门)；同一存储根也可写成 `--home D`） |
| 什么都没有，先立空树 | PostgreSQL | 空根 / 骨架 | `grovefs view --meta-store postgres://… create --view V [--manifest M]`——schema 随之落 PG，任何连得上该 URI 的机器都能跑 |
| 盘上已有一棵目录，想零拷贝纳管 | 三档都行（`--meta-dir`、`--meta-store postgres://…`、`--meta-store treedb://…`），但必须跑在**持数据根的那台机**上 | 沿用盘上形状 | `grovefs … import --view V --source DIR`——视图不存在则顺带建；已存在则只追加不重建（[§14.7](#147-存量数据零拷贝导入：-·-grovefs-import-·-，目录原地不动)） |
| 另一台机器 `view export` 出的 JSONL 想装回来 | 目标端存储根（本地元数据根，或 PG 连接串） | 沿用导出形状 | `grovefs view --meta-dir D import --view V --in F`——保留 id/inode/硬链接（[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)）；`--as-fork B` 换装成 fork 而非 base |

> **不在这三问里的情形**——`fork`/`define`/`alias` 都不是「建基视图」的动作，它们必须先有一棵已存在的基视图作为 `--base B`/`--real R`；`graft` 只是往已有的 fork/base 里搬条目。三问里没有「起点什么都没有 + 想要 fork/alias/派生」这一格，因为那种东西本来就建不出来。

#### 回显即证据：四条入口逐字打出 · BASE · ，一眼辨真伪

不用记忆哪条命令建正本——跑一次，看 stdout 有没有 `BASE` 三个字母即可。**有 → 立了基视图；没有 → 动的不是基视图**。下表把四种会建基视图的入口 + 两条**反向对照**（`--as-fork` 明确不加 `BASE`）逐字列出，全部取自当前版本真实回显，非示例伪码。

| 命令（示意） | 关键回显（逐字，含 `BASE` 即视为主正本） |
| --- | --- |
| `grovefs view --meta-dir D create --view team`（本地 SQLite） | `created BASE view 'team' at D/meta/team/team.db` |
| `grovefs view --meta-store postgres://… create --view team`（PG） | `created BASE view 'team' in postgres://… (schema grovefs_v_<hex>)` |
| `grovefs --home H import --view team --source /data/x`（视图原本不存在） | 首行：`created BASE view 'team' (target was absent); imported N object(s)` 次行：既有统计 `imported into view 'team' under …: … object(s) …`——目标已存在则首行不出现，不会误报 |
| `grovefs view --meta-dir D import --view b2 --in team.exp` | `imported BASE view 'b2' from team.exp: N node(s), M blob reference(s); cross-view ledger adjusted` |
| **反向对照：不是建基视图的两例，回显里就没有 `BASE`** |  |
| `grovefs view --meta-dir D import --view lab --in team.exp --as-fork team` | `imported view 'lab' from team.exp: N node(s), …`（不加 `BASE`） 紧接 ``note: recorded `fork team` — mounts of 'lab' are structure-writable, content read-only (EROFS)``——明示这是 fork 不是正本 |
| `grovefs view --meta-dir D fork --base team --name lab --empty` | `forked view 'lab' from base 'team' as an EMPTY tree: root only, nothing copied`——种类词 `forked` 自带，无 `BASE` |

> **看回显就知道**：任何会建基视图的命令都在输出里显式打出 `BASE`——`view create` 打 `created BASE view`、`view import` 打 `imported BASE view`、顶层 `import` 顺带建库时先打 `created BASE view … (target was absent)`；反之 `forked / defined derived / defined pure alias / --as-fork` 的回显里**就是没有** `BASE`。且 `grovefs view --help` 末尾自带「四种视图 → 动词」图例。判据统一成一条：**跑一次，回显含 BASE 即立了正本，不含即动的不是正本**。

> **一句话判据**：只有**基视图**的删名会在跨视图账本 `refs.db` 归零时真正回收对象。`fork` 虽有自己的一棵 `meta/B/F/F.db`（nested，嵌基目录；flat `meta/F/F.db`），但字节所有权仍记在基视图名下——它 reshape / 复制目录项，不 own 物理回收。故「有没有一棵 `.db`」≠「是不是基视图」；要看删除会不会掉字节。

> **MCP 不建基视图**：治理工具只做 `define / alias / fork / graft / remove` 等 reshape；立基视图需要文件系统落盘，是 `view create` / `import` 的 CLI 专属动作。

#### 在哪台机器执行：命令直连元数据后端，不经 meta-server 转发

建基视图不是一条“发给 `meta-server` 进程代建”的远程 RPC——`meta-server` 只服务挂载/FUSE 读写，MCP 治理工具也只 `define/alias/fork/graft/rm`，都不建正本。`view create`/`import`/`view import` 都是**直接对元数据后端动手**的：能不能在任意机器跑，取决于元数据后端是哪种。

| 元数据后端 | 基视图实体 | 在哪台机器跑建视图命令 |
| --- | --- | --- |
| SQLite（本地文件，默认） | `meta/<V>/<V>.db` 一个文件 | **必须**在 `--meta-dir`/`--home` 所指文件系统所在的那台机器（集群里通常是元数据/控制节点）上执行；客户端那台无法远程让它建 |
| PostgreSQL（`--meta-store postgres://…`） | PG 里的 `grovefs_v_<hex>` schema | **任意**能连上该 PG URI 的机器都可执行——它连的是共享 PG，不要求坐在元数据服务器上 |

- **顶层 `import --source DIR`**：除元数据落点外字节也有落点——它把 `DIR` 零拷贝/硬链进数据根 `blocks/`，故跑 import 的机器要同时能碰元数据后端、且 `--source DIR` 与数据根可达。
- **客户端只挂载不建视图**：远程客户端用 `--manager`（经签名 roster 解析坐标）挂载既有视图；建视图这一步要么在元数据节点本地做（SQLite），要么在有 PG 可达的机器上做（PG）。

> **一句话**：**SQLite 部署 → 去元数据那台机器建；PG 部署 → 哪台连得上 PG 就在哪建**。两者都是 CLI 直连后端，而非让 meta-server 代建。

#### 最小创建示例（形式与 §2 / §14.7 一致）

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

### 14.1 服务端两个各自独立的目录旋钮

| 旋钮 | 存什么 | 能放哪 |
| --- | --- | --- |
| `data-server --data-dir DIR` | 数据基目录:自动建 `<root>/blocks/` 与 256 个桶,字节按 key 哈希存入 `blocks/<2hex>/<key>`;可逗号分隔多路径做多盘自动放置(整对象按 key 哈希选一条盘;落盘位置现场重算、不记录盘序号,故等盘克隆原位顶替照常定位;根列表须固定,增删盘或调序会重映射所有 key) | 任意路径/挂载点,不存在自动建 |
| `meta-server --meta-dir DIR` | 权威视图树 `<meta-dir>/meta/<view>/<view>.db`(+`_control/` 控制面;SQLite 后端形态,PG 后端下树与控制面 全进 PG) | 任意路径,可与对象盘不同盘 |

```bash
# 对象盘改指大盘(/mnt/bigdisk)：改 unit 的 --data-dir，并声明挂载依赖：
# ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /mnt/bigdisk --token ${GROVE_TOKEN}
# [Unit] 加： Requires=mnt-bigdisk.mount / After=mnt-bigdisk.mount
sudo systemctl daemon-reload && sudo systemctl restart grove-data-server

# 搬迁已有对象目录(安全：key 只是 UUID 不含路径)：停客户端写→停服务→rsync→改 --data-dir→拉起
rsync -a /data/blocks/ /mnt/bigdisk/blocks/
```

**例外——条带文件**：条带布局自描述在 `data_ref`(`s<N>:<stripe>[:<fp>]:<uuid>`)——配了 `--member-id` 时 chunk i 落哪台由成员**身份**决定，列表顺序随便排，已写条带文件照常找回；未配时由 roster 解析出的 data 列表**顺序**(`servers[i%N]`，即 `manager define --data` 声明的顺序)决定，多地址顺序一变，已写条带文件找不回分块。两种模式下**台数**都必须保持一致（单地址无此问题）。**多盘聚合**：`--data-dir /data,/mnt/d2,...` 逗号分隔多根，整对象按哈希自动放置，statfs 聚合容量；落盘位置是 key 哈希 mod 根数现场重算，根列表与对象本身都不记录盘序号，故坏盘用等尺寸克隆盘**原位顶替**（同路径、同一位置、根数不变）照常定位；但根列表须**固定**（增删盘或调换顺序会重映射所有 key，放置层不报错、只静默 ENOENT），扩容宜一次性配齐，或在 OS 层用 LVM/mdadm 合成单文件系统再挂单路径。**无 per-directory 配额/存储分层**（未实现）。

#### 14.1.1 存量大量数据进来：首选零拷贝 · grovefs import

**首选——原地登记不搬家**(同文件系统,§14.7):字节零复制、秒级完成、时间戳/权限保真。需要重组数据、PG 后端、或想让大文件享受条带时,走**备选——经 FUSE 写路径灌入**:

```bash
# 首选：在存储机一条命令登记整棵已存在的目录树（不读内容、不占额外盘）
grovefs import --meta-dir /data/cluster --view legacy --source /data/legacy --prefix /legacy
# 备选：在任一台已挂载客户端分批灌入（层级随写自动成型）
rsync -a /srv/legacy/ /mnt/da/imported/
# 经挂载写入的回调是 1 MiB 一段，够不到 ≥4MiB 的分片写阈值（§21）；多地址且 ≥16MiB 自动条带（条带按偏移分配，与回调尺寸无关）——导入无需特殊调优
ls /data/blocks | head && find /mnt/da/imported -maxdepth 2 | head   # 抽验
```

取舍：import 零拷贝但导入对象是单文件（不走条带）、向在线挂载靠 TTL 收敛；rsync 灌入多一份字节但可条带、即时推送。经 FUSE 写入的吞吐上限在帧链路与中心盘，TB 级存量低峰分批；百万级文件会让 view.db 相应增长，属正常。**远程直连导入未实现**：`grovefs import` 只收 `--meta-dir`/`--data-dir` 本地路径，不接受 `--meta-server`/`--data-servers` 远程地址——它直接写权威树，零拷贝靠源与 `blocks/` 同盘硬链接，远程协议里没有“批量提交整棵树”的对应操作；跨机批量走上面的 rsync 备选路，或在存储机上执行 import。

### 14.2 显示机制一览：想看到什么形状，就选哪条路

| 机制 | 效果 | 适用 |
| --- | --- | --- |
| **不同 `--view` = 不同树** | 完全独立层级，互不可见 | A/B 看根本不同的东西 |
| **同 `--view` = 同一棵树** | 字节一份，所有挂载点同一棵权威树(实时同步)；B 只读用 `--ro`/只读 key | A/B 共享同一批数据 |
| **`mount --layout` 显示透镜(§14.5)** | 同一棵树，每个挂载点自行 hide/only/map/link：部分显示、重组路径，字节不动 | 定制显示形状，不需两份数据 |
| **服务端派生视图(§14.6)** | 同一套透镜规则**命名后集中存在服务端**（`nested` 默认落基目录 `meta/<基>/<名>.layout`；`flat` `meta/views/`），客户端只 `mount --view <派生名>`：同名跨机同形、可按名配只读 key；**派生(虚拟)视图挂载一律只读**(写走基名) | 团队共享显示契约、免分发规则文件；只读分发形状 |
| **服务端纯别名(§14.8)** | 公开名 1:1 映射物理视图(`alias <真实名>`，无规则)：别名挂载**全树可写**，真实名从此**不是挂载入口**(猜出来也挂不进) | 名字治理：对外名自由轮换、存储身份不外露(泄露时 `--retire` 一条命令原子轮换：旧名失效、真实名全程拒挂)；与形状治理(派生)正交互补 |
| **服务端 fork 视图(§14.8.1)** | 把基视图的目录项**复制**成独立元数据树(`nested` 默认落基目录 `meta/<基>/<名>/<名>.db`；`flat` `meta/<名>/<名>.db`，保留 inode/硬链接)，内容字节共享不拷贝：**结构可写**(mkdir/rename/unlink/chmod…)，**内容写 EROFS**(不上传)，删名字只影响本视图；复制发生在建 fork 的一瞬间，**基树之后的新增/改名不会进来**(时间点快照) | 需要一个可自由整理、但**不伤基视图**的副本树(实验分组、归档整理)，且基树内容已定稿；要活跟随基树改用派生视图；比“拆两个 view 灌两遍”省字节 |
| **树内多入口：硬链+软链** | 同一份字节摆出多种组织(按年/按类/快捷入口) | 同 view 内多视图目录 |
| **单视图元数据导出/导入(§14.8.2)** | 把一棵视图树写成**宿主无关**的 JSONL(id/inode/硬链接/权限/属主/时间全保留，不含字节)，在另一个存储根重建并**原子安装**；字节另拷 `blocks/` | 换机器/换系统/换目录迁移，或只搬其中一棵基视图；实测 5052 节点导出 0.19s、导入 0.56s |

```text
cd /mnt/da
mkdir -p by_year/2026 by_type/docs
ln imported/report.pdf by_year/2026/report.pdf   # 硬链接：两个名字指同一对象，字节只存一份
ln -s by_year recent                              # 软链接：目录快捷入口(只是路径字符串)
rm imported/report.pdf                             # 安全：硬链接还在，对象不会被删
```

GC 语义：对象只在**最后一个引用它的目录项**消失时才删，并发硬链不误删不泄漏。软链接不占引用、真删目标后悬空；**别拿软链接指另一个 view 的路径**（另一棵树在该挂载点不可见）。

#### 只想看到一部分：三条路

- **显示透镜 / 派生视图**（字节零复制，**不是硬安全边界**）：可写形状用客户端 `--layout`（§14.5），只读分发形状用服务端派生（§14.6）；拦住 B 直挂基名的是 token / key。
- **同 view + 目录约定**：B 只进 `by_public/` 这类发布目录——简单，但约定不是强制。
- **拆两个 view + 灌两遍**：公开部分单独一 view 配只读 key——硬隔离真只读，代价是字节多一份。要真安全隔离选这条。

**未实现(诚实标注)**：子树挂载 `--subpath`/`--prefix`(`--layout only/hide` 是显示裁剪，不是路径 chroot)；跨 view 硬链接(link 只在树内；跨视图共享字节用 **fork 视图**——独立元数据树、内容共享，§14.8.1)；导入后源目录的持续自动同步(watcher/定时重扫)——`grovefs import` 是手动幂等增量命令；**远程直连导入**（`grovefs import` 经 `--meta-server`/`--data-servers` 向远端集群批量导入）——只在存储机执行，跨机走挂载点 rsync（§14.1.1）；**splice/zero-copy 读回**——fuser 0.18 回复面只有 `writev`、`ReplyData` 只收 `&[u8]`，无 `splice`/`sendfile`/`vmsplice` 入口，要做需 fork fuser；实测收益上限仅本机 warm 大块读（~6%），cold 受盘速主导、远程/条带不受益，不够覆盖 fork+页缓存一致性的复杂度与风险；per-directory 强制权限（现有机制的粒度是 view × 调用方凭据；`--layout` 可做目录级显示裁剪但不构成强制隔离）。

### 14.5 显示透镜： · mount --layout rules.txt

同一棵存储树、同一份字节，不同客户端挂载时各自套一层显示规则(源路径 = 存储树坐标，`#` 注释，绝对路径)：

| 规则 | 效果 | 典型用途 |
| --- | --- | --- |
| `hide <src>` | 源位置隐藏整棵子树 | 屏蔽 private 目录 |
| `only <src>` | 白名单：只显示这些子树(祖先目录自动放行，白名单外不可写) | 客户端只暴露 /docs |
| `map <src> <dst>` | 重组：源位消失，条目出现在 dst，中间目录自动合成 | /data/raw 摆进 /team/raw |
| `link <src> <dst>` | 别名：两处同时可见、同一 inode(不复制字节、不增引用) | 快捷入口 /proj/mylib |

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

**机制**：`LayoutMeta` 装饰器包在 `MetaProvider`（本地 MetaEngine 或远程 RemoteMeta）外层，只做显示坐标↔源坐标的翻译——**真实条目保持真实 inode**，数据 IO/锁/条带/GC/失效推送全部直通；合成脚手架目录用虚拟 inode。经透镜删除作用于源条目；`map`/`link` 子树内部仍按源路径接受 `hide`/`only` 过滤。**守卫**：向纯合成目录创建返回 `EPERM`，撞已显示名返回 `EEXIST`，规则文件非法则挂载直接 fail-fast。**边界**：透镜不落盘、不改服务端状态，可与 `--ro` / 视图绑定 / 只读 key 组合；客户端自备的 `--layout` 透镜保持可写（它是物理视图上的本地显示定制，非服务端治理形状）。共享 meta-server 时合成目录条目的失效按源路径广播、可能不命中透镜坐标，建议配 `--no-cache`。四个动词完整语义与坐标约定见 [§14.11](#1411-派生视图的四个指令：-·-hide-·--·-only-·--·-map-·--·-link-·-详解)；`layout` 套件 83 项断言（2026-12-02 实跑 `pass=83 fail=0`）回归覆盖派生挂载只读、别名轮换与热换形。

### 14.6 服务端派生视图： · grovefs view define · + · mount --view <派生名>

§14.5 的透镜规则由各客户端自备；想把形状**集中管理在服务端**（团队共享一个显示契约、按名授权），用派生视图：`grovefs view define` 把规则写进基视图目录的 `<meta-dir>/meta/<基>/lens_<name>.layout`（nested 默认；flat 下写 meta 根的 `meta/views/lens_<name>.layout`；**派生名必须带 `lens_` 前缀**，名字本身就声明了它的种类与家族；首行 `base <物理视图>`，余行即 §14.5 四动词，逐条语义见 [§14.11](#1411-派生视图的四个指令：-·-hide-·--·-only-·--·-map-·--·-link-·-详解)。本节四条命令两档字面相同，只换寻址旋钮：SQLite 用 `--meta-dir`，PG 换 `--meta-store <URI>`（§22.1）；PG 后端下同一份定义落 `grovefs_control.view_defs`，不写本地 `.layout`；treedb 档不吃离线 `--meta-store`，同一个动词走 [§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-) 的 `--control-server`，定义仍落服务端本地的 `meta/<基>/lens_<name>.layout`），客户端只 `mount --view <派生名>`，**不需本地规则文件**。派生（虚拟）视图**一律只读挂载**——形状集中治理、只分发不修改，写入只属于原（基名）视图；要可写的自定义形状用 §14.5 客户端自备的 `--layout` 透镜：

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D create --view V [--manifest F]` | V=新**基视图**(物理树)名，F=可选种子清单 | 显式创建物理树 `D/meta/V/V.db`；**只有基视图的删除才真正回收底层字节**(跨视图引用账本归零才物理 GC，§13.3)；派生视图/别名只 reshape/rename，从不参与物理删除 |
| `grovefs view --meta-dir D define --name lens_V --base B --rules F` | D=meta 根(同 meta-server 的 `--meta-dir`)，V=派生名，B=物理视图名，F=规则文件 | 写入/替换基目录 `D/meta/B/V.layout`（nested 默认；flat `D/meta/views/V.layout`）；`V` 的挂载**只读**(写走 `B`)；对 `meta-server`，已挂载连接 ≤2s 内**热换形**(免重挂) |
| `grovefs view --meta-dir D list` | — | 列出全部派生视图及其 base/规则计数 |
| `grovefs view --meta-dir D rm --name V` | V=派生名 | 只删定义，**不动任何数据** |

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

凭据按名限制：要某调用方只能读这棵派生视图，铸一把

--view lens_docsonly --ro

的 key（写永远走基名，派生挂载本就一律只读）。

### 14.7 存量数据零拷贝导入： · grovefs import · ，目录原地不动

服务端已有一批数据（如 `/data/legacy`）想让客户端按视图获取时，不必先灌一遍：`grovefs import` 把**已存在的本地目录树**登记进视图，字节原地不动——同文件系统下对象就是源文件的硬链接（零额外字节，两路径同一 inode、双向实时可见），跨设备自动退化为流式拷贝：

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

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs import --view V --source DIR` | V=目标视图(不存在则建)，DIR=已存在源目录 | 整棵树镜像进视图(默认前缀 `/<DIR名>`)：目录建节点、文件硬链接进 `blocks/` 并登记；mtime/atime/权限/属主保真 |
| `... --prefix P` | P=视图内目标目录 | 镜像到指定前缀下，不存在自动建 |
| `... --meta-dir D [--data-dir R]` | D=meta 根，R=存储根(默认 D) | meta-server 部署下在**存储机**执行，直写该部署的权威 SQLite 树 `meta/V/V.db` 与 `R/blocks/`；已挂载客户端靠 TTL(≤2s)收敛 |
| `... --meta-store URI`(或 `GROVEFS_META_STORE`) | URI=`postgres://…` | **拒绝**：import 的产物只能是本地 SQLite 树(`meta/<view>/<view>.db`+`blocks/`)，在 PG 部署下写下去就是服务端读不到的影子树；字节走挂载点灌入(§14.1.1)，报文本直接点名这条替代路径；已有目录要整批进集群走三步——本地 `import` 暂存 → `view export` → `view --meta-store postgres://… import`（[§14.8.2](#1482-单视图元数据导出导入：换机器、换系统迁移：-·-grovefs-view-export--import)） |
| `... --dry-run` | — | 只报告将导入多少目录/文件，**连视图 db 都不创建** |

语义要点(`import` 套件 38 断言)：**重跑即增量**(已有名字跳过、新文件补登)；**GC 只摘链接**(源路径永不因视图操作被删)；导入条目与原生写入完全同权(读写/锁/快照/失效推送全适用)，能被 §14.6 派生视图 `map`/`link` 组成任意虚拟目录形状——该形状挂载**只读**(写走导入的原视图，经双播推送穿透到虚拟形状可见；套件第 6 节实证：`map /legacy/photos /album` 后客户端 `mount --view albumview` 直达导入字节、经虚拟目录写被 `EROFS` 拒)；`grovefs import` 也拒绝以派生名为目标(否则写出无人可读的影子 `<view>.db`)。回归：`run_all.sh` 的 `import` 套件。

### 14.8 纯别名：名字治理： · grovefs view alias

§14.6 的派生视图治理“长什么样”；**纯别名**治理“叫什么”：名字就是别名，映射值才是真实名。别名名必须带 `bias_` 前缀，定义同放基视图目录 `<meta-dir>/meta/<真实名>/bias_<name>.layout`（nested；flat 下 `meta/views/bias_<name>.layout`；PG 后端落 `grovefs_control.view_defs`——命令同样只换寻址旋钮，SQLite / PG 两档字面相同；treedb 档不发离线 `--meta-store`，同一个动词走 [§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-) 的 `--control-server`，定义仍落服务端本地），首行 `alias <真实视图>`、**不带任何规则行**。与派生视图恰成正反两面：**别名挂载全树可写**(它就是真实视图的原形)，而**真实名从此不是挂载入口**——本地(`--home`)与 `meta-server` 都拒挂被治理的真实名：公开名与存储身份解耦，对外名字可自由轮换，猜出真实名也挂不进来：

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D alias --name bias_A --real R` | A=公开名，R=物理视图名 | 写入/替换真视图目录 `D/meta/R/bias_A.layout`（nested 默认；flat `D/meta/views/bias_A.layout`；内容仅 `alias R`）；挂 `A`=全树**可写**；`R` 从此**不可直挂**(本地与服务端均拒) |
| 挂载 | 无任何额外参数 | `mount --view A` 即得真实视图全树；远程在 `M_OPEN` 服务端解析，视图绑定 / 只读 key 按物理视图名生效(解析在 `M_OPEN`)，一把 `--view R` 的 key 对别名与基名同时可用 |
| `grovefs view --meta-dir D rm --name A` | — | 删别名，真实名对**新**挂载恢复可挂(已建立连接不受影响) |
| `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A` | A2=新公开名，A=被泄露的旧别名 | **原子轮换**：先写 `A2` 再删 `A`，真实名 `R` 全程被治理、**无裸露窗口**；旧名 `A` 立即失效(挂它被硬拒：`no tree and no definition`，不会当场长出一棵空树)；视图绑定 / 只读 key 按物理名 `R` 签发故不受轮换影响，合法用户改用 `bias_A2` 重挂即可 |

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

公开名泄露后，**一条 `--retire` 命令原子轮换**(先写新名再删旧名，真实名全程不可直挂、无裸露窗口；视图绑定 / 只读 key 按名签发，不随真实名轮换)：

```bash
$ grovefs view --meta-dir $BASE alias --name bias_teamwork2 --real team --retire bias_teamwork   # 'bias_teamwork' 已泄露，换成 'bias_teamwork2'
rotated public name for real view 'team': 'bias_teamwork' -> 'bias_teamwork2' (gapless — 'team' stayed governed throughout, 'bias_teamwork' no longer resolves)

$ grovefs view --meta-dir $BASE list
alias 'bias_teamwork2' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
$ grovefs mount --view bias_teamwork -m /mnt/leak --manager ... --roster-key-file ...   # 拿旧泄露名再挂：硬拒，不再解析到真实树
error: view 'bias_teamwork' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree
```

守卫(`alias` 命令处 fail-fast，`layout` 套件第 10/11 节 29 条断言)：拒非 `bias_` 前缀的名字、拒 `name == real`、拒遮蔽物理 `<name>.db`、拒目标是派生视图、拒**别名链**；一个真实视图同时只允许一个对外名（`--retire` 在同一条命令内先写后删，不受此约束卡住）。本地(`--home`)同契约：直挂被治理真实名回 `"view 'R' is governed by an alias"`。实现事实：别名解析**单跳**、每 `M_OPEN` 重扫整个 `meta/`（nested 定义嵌在各基目录、flat 在 `views/`），已建立连接不受定义增删/轮换影响；被轮换掉的旧名不再解析到任何一棵树（`M_OPEN` 对一个既无树又无定义的名字直接拒绝，不会当场长出一棵空的），故泄露只是止损、不泄数据；定义文件是普通文件，HA 备机随整个 `meta/`（含控制面库）手工同步。如实标注：拒因**随协议回传**（远端拒挂真实名时客户端打印与服务端逐字节相同的原文；对老服务端 payload 为空、客户端退回通用文案）。**轮换是名字治理(泄露止损)而非安全边界**——硬边界仍是 token+可撤销 api-key。

### 14.8.1 fork 视图：独立元数据树，结构可写、内容只读： · grovefs view fork

派生视图是只读的「显示透镜」，别名是全树可写的「公开名」；两者之间还缺一档真实需求：**能整理目录树、但不能上传内容，且删掉自己的名字绝不伤基视图**。`grovefs view fork` 就是这一档——把基视图的目录项**复制**成一份独立元数据树(`nested` 默认落基视图目录 `<meta-dir>/meta/<基>/<name>/<name>.db`；`flat` 在顶层 `<meta-dir>/meta/<name>/<name>.db`，保留 inode 与硬链接)，内容字节一个不拷、经跨视图账本共享；定义仅一行 `fork <基视图>`。命令两档字面相同（换 `--meta-store` 即指 PG），落点随后端：fork 树进 `grovefs_v_<hex>` schema（§22.1）：

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D fork --name V --base B` | V=新 fork 名，B=本地 SQLite 物理基视图名 | 建 fork 树 `D/meta/B/V/V.db`（nested 默认；flat `D/meta/V/V.db`，复制 B 的目录项)并写定义 `D/meta/B/V.layout`（nested；flat `D/meta/views/V.layout`，内容仅 `fork B`)；此后两边各自演化，基视图之后新增的名字不会注入已建 fork |
| 挂载 | `mount --view V` | 独立树：**结构可写**(mkdir/rename/unlink/symlink/link/chmod/空对象 create)，**内容写一律 EROFS**(write/truncate)；这条契约由 `M_OPEN` 第 3 个标志字节从服务端带给客户端，挂载前先据此拒绝写内容 |
| `grovefs view --meta-dir D rm --name V` | — | 删定义 + 该 fork 自己的树 db（nested `meta/B/V/V.db`；flat `meta/V/V.db`，+WAL/SHM)，并 `refs rebuild` 重算账本；基视图与其字节不受影响 |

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

语义与守卫：`view fork` 拒 `name == base`、拒目标名已有定义/物理 db、拒基名本身有定义(派生/别名/fork 不能当基)、拒基视图没有树（SQLite 一个 `meta/<base>/<base>.db`、PG 一个 `grovefs_v_<hex>` schema——`has_physical` 按后端口径回答，两档都能 fork/graft）；`alias` 拒指向 fork(发 key 用 `apikey create --view lab`)。**结构可写、内容只读**；删名字只摘 fork 自己的 `node` 行，字节由跨视图账本判定、最后一个持有者摘名才回收。**诚实边界**：内容写门是**客户端门**，绕过 FUSE 直连 data-server 仍能写字节——硬边界是服务端 token+API key(§19)。回归：`fork` 套件 76 条断言(创建/守卫/接枝/`view list`/`apikey list --view`/双路径挂载/删除隔离/账本)。

#### 删名字 ≠ 删字节：fork 账本四步实测（完整表）

| # | 操作 | `refs.db` 账本 | 字节 |
| --- | --- | --- | --- |
| 1 | 基视图 `team` 写文件 `/doc/a.md` | `holders=1`（`team` 里第一个名字出现时 +1） | `blocks/<2hex>/<key>` 存在 |
| 2 | `view fork --name lab --base team` | `holders=2`（fork 复制 `data_ref`，多记一个持有者） | 同一对象，**没复制** |
| 3 | fork 里 `rm /doc/a.md` | `holders=1`（fork 最后一个名字摘除 −1） | **还在**——基视图仍能读 |
| 4 | 基视图也 `rm /doc/a.md` | 归零 → 真正回收 | `blocks/` 里对象删除 |

```text
$ sqlite3 meta/_control/refs.db "SELECT substr(data_ref,1,8) AS ref, holders FROM holders ORDER BY ref;"
ref         holders
----------  -------
4f2c9a10    2        # fork 之后：两个视图各挂一个名字
4f2c9a10    1        # fork 里 rm 之后：只剩基视图
```

时间语义对比：`fork` 是**冻结快照**(20,201 条目实测 0.61s / 3.5MB)，基树之后的新增/改名不会进来；派生 `.layout` 是同一棵活树的多套只读视图(define 0.00s / 47 字节)。**选型：冻结一份、跟基树脱钩 → fork；活跟随、不要多份目录 → 派生。**账本机制全解在 §13.3。

#### 定制 fork 视图：从建到删的七个动作

fork 能定制的只有两样：**树**(复制来的目录项，可任意整理)和**名字**(视图名、挂载点、key 绑定)；内容字节永远只读、与基视图共享。按一次真实整理走一遍：

| # | 动作 | 命令 | 结果 / 判据 |
| --- | --- | --- | --- |
| 1 | 选基与命名 | `view list` 确认基是**裸基视图**(没有派生/别名/fork 定义) | fork 只复制本地 SQLite 树；PG 基、派生名、别名、另一个 fork 都会被拒；名字不能等于基名，也不能撞已有 db |
| 2 | 建树 | `grovefs view --meta-dir D fork --name X --base B` | 100,002 条实测 **0.65s**；产出 fork 树 `meta/B/F/F.db`（nested；flat `meta/F/F.db`）(**12 MB**) + 同目录定义 `meta/B/F/F.layout`（nested；flat `meta/F/F.layout`；旧版曾是 `meta/views/F.layout`）(13 B，内容只有 `fork B`) |
| 3 | 挂载 | `grovefs mount --view F -m /mnt/F --manager H:PORT --roster-key-file F` | 日志出现 `fork view 'F' of base 'B': independent tree — structure writable, content read-only (EROFS)` |
| 4 | 整理骨架 | `mkdir`/`mv`/`ln -s`/`rm`/`chmod`/`chown`/`touch`(空文件) | 只改 fork 自己的树（`meta/B/F/F.db` nested；flat `meta/F/F.db`）；`B` 的目录项与字节分毫不动 |
| 5 | 决定怎么「藏」 | 在 fork 里 `rm`(永久，改树)或挂载时叠 `--layout`(只影响本次挂载，不改树) | 删行后审计上看不出「藏过」；`--layout` 可让同一个 fork 在不同客户端呈现不同形状 |
| 6 | 发凭据 | `grovefs apikey --meta-dir D create --label team-a --view F [--ro]` | key 只对 F 生效；即使 rw，内容写仍 `EROFS`(只有结构可写) |
| 7 | 换代 / 删除 | 新快照 fork 到 `F2` → 切挂载 → `view rm --name F` | `rm` 删 F 自己的树 + 定义并 `refs rebuild`；共享字节按账本回收(§14.7) |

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

| 想做的事 | fork 上的做法 | 边界 |
| --- | --- | --- |
| 复制一份可自由整理的目录册 | `view fork` | 只复制目录项；字节共享，不复制 |
| 隐藏某些名字 | 在 fork 里 `rm` | 基树不受影响；但「藏过」这件事审计上看不出来 |
| 让不同团队看到不同形状 | 同一 fork 多挂载点各配 `--layout`；或再 fork 一份 | `--layout` 是客户端显示层，**不是安全边界** |
| 跟随基树的新增/改名 | **不支持**；重新 fork(蓝绿换名) | fork 是**时间点快照** |
| 在 fork 里上传新文件 | `touch` 空文件放行；写内容 `EROFS` | 内容门是客户端门，硬边界仍是服务端 token/key |
| 删掉 fork 连带回收字节 | `view rm --name F` | 只有账本归零的字节才真正回收；`--base` 对 fork 会被拒 |

**四个常见坑**：① `view rm --name F --base` 会被「名字被定义治理」拒掉——fork 不是基视图，删它**只能**不带 `--base`；② 重建快照会丢掉 fork 侧的全部整理，所以换代用新名字 `F2` 再切挂载点，不要原地 `rm` 后重建；③ 每个 fork 都是一份完整目录册(100k 条目 12 MB)，N 个视角就是 N × 12 MB，不是几十字节；④ 别手改 `meta/B/F/F.db`（nested，嵌基目录；flat `meta/F/F.db`）——账本 `refs.db` 只在 `fork`/`rm`/`import` 时成套更新，手改出的 `data_ref` 没有 holder 记录，回收判定与 `view export` 的引用计数都会与实际不符。

**两个深挖：为什么 fork 不跟随基树 / 视图身份就是名字（可跳过）**

**「让 fork 跟随基树写入」今天不能，也没有这个入口。**fork 的 `node` 行没有「这行来自基树哪一行」的回指、没有变更序号；要跟随就得在基树每次 create/rename/unlink 时产出增量写进 fork，再解决冲突——那是一套新的同步协议。今天三条现成路径：① 要快照、要能整理 → fork，基树变了就重新 `view fork`(100k **0.65s / 12 MB**)，蓝绿换名保住 fork 侧的整理；② 要活跟随、不要独立树 → 派生 `.layout`(只读、目录不能整理)；③ 在另一台机器上重建 fork → `view export` + `import --as-fork B`(§14.8.2)，同样是一次性快照。**选型判据是时间语义**：冻结一份、跟基树脱钩 → fork；同一棵活树的多套只读视图 → 派生。

**视图的身份就是名字**(SQLite 是树文件的 `<名>.db` 名——`nested` 下它在基目录内 `meta/<基>/<名>/<名>.db`，`flat` 下在顶层 `meta/<名>/<名>.db`；PG 是 schema 名)，**没有独立 UUID**。fork 的 `F.layout` 里的 `fork B` 只是一个名字引用；挂载 fork 时读的**只有它自己那棵树的 db**，运行期不回查基树。所以：① 基树在文件层被改名/移走，已建 fork **照常挂载、内容不变**(自包含快照)；② 受支持的改对外名方式是**别名轮换**(`view alias --retire`)，不要手 `mv meta/<基>/`；③ 依赖守卫按名字工作——只要还有定义引用 B，`view rm --name B --base` 就拒删；④ 账本按对象计数、与视图名无关，偏差可用 `grovefs refs --meta-dir D rebuild` 重算。

#### 选择性接枝：只装你要的那部分，并顺手改名（ · view fork --empty · + · view graft · ）

`fork` 默认是**全量快照**；真正交付一份整理好的视图时，更常见的是**只要基视图里的一小部分，而且要改名**（`data/4f2c-9a10.fits` → `M31_2025.fits`）。两个动作组合即可，仍然**不复制字节**：① 建一棵**空 fork**（CLI `view fork --empty`，MCP `fork_view` 的 `seed:false`）——只建出 fork 自己树的根行（`meta/B/F/F.db` nested；flat `meta/F/F.db`），定义与挂载语义跟全量 fork 完全一致；② 用**接枝**（CLI `view graft --map PLAN|-`，MCP `graft_view` 的 `map` 传同一份文本）把点名的条目接进目标视图的任意目录，逐条改名。

**目标可以是 fork，也可以是裸基视图**——判据只有一条：**它得拥有自己的 `node` 表**。派生透镜与纯别名只是别人的显示层，按角色拒（原文见下表）。默认 `--src` 取 fork 定义里记的基名；目标是**基视图**时没有可推断的来源，必须显式 `--src`。计划文本的行形态逐条说透（无 TAB 保留完整相对路径 / 有 TAB 改名 / 行尾 `#` 算进文件名等）在下方 [端到端实操](#端到端实操：把一棵「机器名」乱树，重排成人能读的目录（计划文本怎么写--三种导入）)的「行形态」表。

```text
# 只有「整行以 # 开头」才是注释；行尾 # 不是注释(会被当成文件名的一部分!)
src/docs/2026/a.md	notes/A.md
src/docs/2026/readme.md	src/docs/2026/README.md
src/calib
src/data/4f2c.fits	by_target/M31.fits
```

**实跑（回显逐字）**：准备一棵基视图（`import` 造出 `/src` 前缀）与一棵空 fork，然后一次接枝—— 4 行计划回显 `13 entries (8 directories)`，因为**父目录是替你补建的**（`/src`、`/src/docs`、`/src/docs/2026`、`/notes`、`/by_target`、`/src/calib` 整棵子树 = 8 个目录；文件 5 个）。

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

| 情形 | 拒绝原文（逐字） |
| --- | --- |
| 目标已存在同名（未加 `--skip-existing`） | `error: 'A.md' already exists in the destination — rename it in the plan or pass --skip-existing` |
| 目标名不存在 | `error: no tree for graft destination 'ghost' in /tmp/gv (local files) — create it first (…)` |
| 目标/源是派生透镜 | `error: graft destination 'lens' is a derived lens: it renders another tree read-only and owns no nodes — use a base view or a fork` |
| 目标/源是纯别名 | `error: graft destination 'bias_pub' is an alias of 'team' — use 'team' (an alias has no tree of its own)` |
| 计划为空（只有注释/空行） | `error: empty graft plan — one '<src>' or '<src>TAB<dst>' line per entry (blank lines and '#' comments are ignored)` |
| 源路径在当前源视图里不存在 | `error: 'src/docs/nope.md' does not exist in view 'team'`（整份计划**一行不落**） |

**规则**：路径相对各自视图的根，`..` 直接拒（计划是数据，不许越界）；**整份计划一个事务**—— 任一行坏则一行不落。**字节零复制**：接进来的名字与源视图指向同一个对象，`refs.db` 多记一个 holder，两边各自删名字、最后一个持有者才回收（[四步账本实测](#删名字-≠-删字节：fork-账本四步实测（完整表）)）；源里共用 inode 的名字接进来仍是同一个 inode（号会换成新分配的）。**能/不能**：一次调用一个 `--src`（多个源就多次调用，各自原子）；不能借接枝改字节（目标是 fork 时内容仍 `EROFS`，接进基视图则基视图照常可写）；派生/别名不能当源或目标；两档后端同一条路（PG 跨 schema，各自在自己的事务里完成）；treedb 档**不接**接枝，它报「no source tree `<meta-dir>/meta/<B>/<B>.db` — a graft copies names out of a LOCAL SQLite view」。

#### 端到端实操：把一棵「机器名」乱树，重排成人能读的目录（计划文本怎么写 + 三种导入）

接枝最常见的用途不是「照搬」，是**换个形状**。摄取/上传留下的目录往往是 **UUID 文件名 + 按日期分桶 + raw/calib 混放**，交付却要求 **按观测目标分组、人类可读名**——两者**结构完全不同**。fork 的「空树 + 接枝」正是为这个而生：**一个字节都不复制**，按一份文本计划把点名的条目搬到新位置、逐条改名，缺的父目录替你补建。下面是一棵 `team` 基视图从乱到整的完整闭环（回显逐字，取自真实一次跑）。

| ① 起点：机器摄取的原始形状（`team`） | ② 目标：交付要的形状（`lab`） |
| --- | --- |
| `/calib`<br>`/calib/bias.fits`<br>`/calib/darks/d001.fits`<br>`/calib/darks/d002.fits`<br>`/raw/2025-06/4f2c9a10-1111.fits # UUID 名`<br>`/raw/2025-06/7b1d3300-2222.fits # 看不出是哪个目标`<br>`/raw/2025-06/c0ffee00-3333.fits`<br>`/raw/a-notes.md`<br>`/README.txt` | `/images/M31_2025-06.fits # 改名 + 按目标归组`<br>`/images/M33_2025-06.fits`<br>`/images/NGC4565_2025-06.fits`<br>`/docs/NOTES.md # 笔记挪进 docs/`<br>`/calib/… # 整棵标定子树原样带走`<br>`/README.txt # 顶层文件留在根` |

**③ 三步做完**：建一棵**空 fork**（只要根，全量 `fork` 会把整棵基树拷进来，重排场景不需要）→ 写**计划文本** → 一次**接枝**。计划里 `src` 与 `dst` 之间用 **TAB** 分隔（下面用 → 示意，实际文件里是 TAB）：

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

**核对结果**：挂上 `lab` 就能看到新结构已经成型，且 `cat` 读得到内容（字节仍是基视图的同一份），写内容仍 `EROFS`。回显里的 `12 entries (4 directories)` = 5 个改名/留在顶层的文件 + `calib` 整棵子树（3 文件 + 2 目录）+ 为 `images/`、`docs/` 补建的 2 个父目录（共 8 文件 + 4 目录）；`8 shared object(s)` 就是这 8 个文件各自引用的对象——没有一个字节被复制。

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

##### 计划文本：行形态逐条说透（「怎么定义文本」的完整答案）

一份计划就是纯文本，**一行一个条目**，只有**第一个 TAB** 参与切分（所以名字里可以有空格）；空行、以 `#` 开头的整行是注释被忽略——但**行尾的 `#` 不是注释**，会被当成文件名的一部分。路径都**相对各自视图的根**，前导/尾随的 `/` 与 `.` 可省，`..` 直接拒，根本身不能当条目：

| 行写法 | 落点 | 什么时候用 |
| --- | --- | --- |
| `src`（整行无 TAB） | 目标里**保留同名完整相对路径**（**不是 basename**）：源是目录就**连整棵子树**原样带进来；是文件/软链就只带它自己 | 「这棵子树我不改形状，整块搬走」——如上面的 `calib` |
| `src dst`（有 TAB） | 落在 `dst`（相对计划 `--dest` 前缀或目标根）；**改名的唯一手段就是换 basename**，`dst` 可带目录，缺的父目录自动建（0755） | 「这个文件改名并放进 `images/`」——重排的主力 |
| `src`（TAB 后空 / 行尾 TAB） | 等价无 TAB：`dst` 一侧为空就回退用 `src`（不改名） | 手改计划时某行不想改名，把 TAB 右边留空即可 |
| `dst`（TAB 前空 / 行首 TAB） | **直接拒**：左边空 = 源路径空 `line 1: empty path — the root itself cannot be grafted, name an entry inside it` | 接枝的必须是根里点名的一个条目，不能接根本身 |
| 行首 `# …` / 空行 | 忽略 | 给计划分段、写说明；生成器脚本可借注释跳过条目 |
| 行尾 `… # x` | `# x` **算进文件名** | 提醒：别在行尾写「注释」，那不生效 |

##### 导入：三种把计划喂进去的方式（同一份解析器，无第二套代码）

| 方式 | 写法 | 适合 |
| --- | --- | --- |
| **计划文件** | `graft --name lab --map plan.tsv` | 人在编辑器里手写、评审、复用的一份整理方案 |
| **标准输入 / 管道** | `graft --name lab --map -`（`--map -` 读 stdin） | 外部程序**现算**计划直接灌，不落中间文件；下面两例如用 `find` 批量挑、用映射表换名 |
| **MCP 工具** | `graft_view {"name":"lab","map":"src\tdst\ncalib"}`（`map` 传**计划文本本身**，`\t`=TAB、`\n` 分行） | 智能体侧，与 CLI **逐字节同实现、同文案**（[§14.9](#149-智能体定制数据列表：mcp-接口：-·-grovefs-mcp)） |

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

##### 增量整理与幂等重跑（ · --dest · 前缀 + · --skip-existing · ）

`--dest D` 给**每一行**的落点再套一层 `D/`（只改「放哪」，不改名字）；`--skip-existing` 把冲突从「拒掉整份计划」变成「**已存在的目录合并、同名文件跳过**」，于是一份整理脚本可以反复跑、只补新条目——这就是「今天先搭骨架、明天再加几块」的增量做法：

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

##### 形状配方速查（照着改一行就行）

| 想要的效果 | 计划里怎么写 |
| --- | --- |
| 拍平（丢掉中间的日期桶） | `raw/2025-06/4f2c9a10-1111.fits images/M31_2025-06.fits`（`dst` 不带 `raw/…` 即可） |
| UUID → 人类名（改名归组） | 一行一条 `旧全路径 新全路径`；用映射表 + `--map -` 批量生成 |
| 整棵子树原样带走、不改名 | 只写目录的 `src`（无 TAB），如 `calib`——连子树带进来、保留相对路径 |
| 按类型分箱 | 各写一行 `src\tdocs/NOTES.md`、`src\timages/M31.fits`…… 同一目录可来自不同源 |
| 把同一对象接成多个名字 | 同一个 `src` 写两行、各给不同 `dst`（账本会多记持有者） |
| 多个来源视图 | 一次调用只有一个 `--src`；要并多个源就**多次 graft**，各自原子 |
| 目标是裸基视图（反向接枝/汇入） | 显式 `--src 源视图`（基视图无定义、推断不出来源，省略会拒）；此时内容照常可写 |

> **硬边界（上面已列，这里收口）：**源和目标都必须**拥有自己的 `node` 表**——只有 fork 或裸基视图能当，派生透镜/纯别名按角色拒；接枝**只搬名字不搬字节**，目标是 fork 时内容仍 `EROFS`；**整份计划一个事务**，任一行坏（路径不存在、越界 `..`、非法名、重名）则一行不落；**两档后端均可用**（SQLite/PG 各在自己的写事务里完成），**treedb 档拒绝**——源树按本地 SQLite 找，找不到就报「no source tree … — a graft copies names out of a LOCAL SQLite view」。逐字拒绝文案见本节上方守卫表。

### 14.8.2 单视图元数据导出/导入：换机器、换系统迁移： · grovefs view export / import

GroveFS 的元数据**不绑定硬件**：`node` 行只存 `data_ref`(对象 key)，对象路径 `blocks/<FNV1a(key)%256 两hex>/<key>` 是 key 的纯函数；没有绝对路径、设备号、主机名或宿主 inode，GroveFS 自己的 `ino` 也在 DB 里。所以整库搬到另一台机器可直接用——前提是**元数据与内容字节一起走**。按视图、跨机器、可选择性迁移时用 `view export` / `view import`：

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D export --view V --out F [--force]` | D=源存储根，V=**物理基视图或 fork** 名，F=输出文件 | 写表头(format/version/kind/定义原文/节点与 blob 计数) + 每行一个 node(id/inode/名字/is_dir/data_ref/link_target/mode/uid/gid/三个时间)；**不含字节**；`--force` 才覆盖已存在的 F；挂载中也可导出(只读快照)；虚拟名(别名/派生)无自己的树，直接拒绝 |
| `grovefs view --meta-dir D import --view V --in F [--replace] [--as-fork B]` | D=目标存储根，V=新基视图名，F=上面导出的文件，B=目标机上已存在的裸基视图 | 在 `D/meta/V/V.db` 重建整棵树(保留 id/inode/硬链接/权限/属主/符号链接)，完成后重建 `refs.db` 账本；已有树必须 `--replace`；`--as-fork B` 额外写入 `fork B` 定义(恢复“结构可写、内容 EROFS”) |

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

**导入是原子的**：先在 `D/meta/.V.import-<pid>-<时间>` 建临时树，全部行与校验通过、WAL 合并后才 `rename` 到 `D/meta/V/V.db`——坏文件/悬挂父节点/计数不符/失败的 `--replace` 都不会破坏旧树。**守卫**：输出已存在需 `--force`；目标已有定义槽先 `view rm`；表头 format/version 不符、根不是 `id=1` 的目录、悬挂父节点、表头计数与正文不符均整单拒绝；`--as-fork` 要求基视图在目标机已存在且本身无定义。

**跨后端搬运：同一对命令，两档互搬（SQLite ⇄ PG，`xfer` 套件两档实证）**（不新建工具）：一棵 SQLite 树导出的 JSONL 正是 PG schema 导入的输入，反向同理——`view --meta-store postgres://… import` 在库里**开出这个名字的 schema**；export 则把 schema 写成同一格式的 JSONL。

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

**往返不重写任何行**：导入后再从同一个存储导出的 dump 与源 dump **逐行相同**（`diff` 判据）——id/inode/硬链接/mode/属主/三个时间/symlink 文本都是原值带过去的，而不是被重新分配；导入时两个分配器水位抬到导出最大值（PG 的 `setval`），迁移后新建节点的 id 严格大于导入侧的最大 id，不撞号；跨视图字节账本在同一事务里随导入与 `--replace` 更新，被拒的 dump 整体不生效。迁移窗口内**源存储不被写入**，原树仍在，回滚就是这对命令反向跑一遍。**零拷贝性质不跨越搬运**：`import` 的「源文件与视图共享同一个 inode」只属于本地存储，搬进服务端后视图读的是部署自己的对象，两侧编辑互不可见（`import` 套件按这点做负向断言，而不是回避它）。PG 档同样走这对命令：导入是单事务 DELETE→INSERT→校验→抬序列→修账本（REPEATABLE READ 快照导出）；整库级备份另走 `pg_dump`（PG）/ 冷拷 `.db`（SQLite），那是整库不是按视图搬运。

**迁移的拓扑约束**(数据分布，不是硬件绑定)：多盘 `--data-dir` 的数量与顺序要一致(等盘克隆原位顶替不影响定位——落盘位置是 key 哈希 mod 根数现场重算、列表与对象都不记录盘序号;增删盘或调序才会重映射;或合并成单 root)；条带 `s<N>:` 要保留 N 个 data-server(数量不符才会被拒；配了 `--member-id` 时顺序无关但集合不可变)——**换机器 / 换 IP 本身不是约束**：条带成员按列表**下标**寻址（`i % N`），原位替掉 `-o data=` 里那一项即可自动识别，已写对象不需 rebal，详 §13.1；顺序错位不会被报出来，只会缺文件；整目录拷会把 HA `epoch` 带过去，旧主必须先停(`export/import` 与 `fork` 有意不复制 `ctrl`/`locks`)；PG 后端用 `pg_dump`/逻辑复制；`view export/import` 两档通用（SQLite 树 / PG schema，上一段）；整目录冷拷不能裸拷运行中的 SQLite(WAL)，用停写或 `.backup`/`VACUUM INTO`。**多个基视图**：可建任意多个基视图(`view create --view A`)，各自一棵 `meta/A/A.db`，树/字节/权限/删除互不影响，`view list` 全部列出；迁移可按视图进行，key 也可按视图分别绑定。回归：`migrate` 套件 74 条断言(挂载中导出/宿主无关性/虚拟名与覆盖守卫/跨绝对路径导入/硬链接与权限保真/原子替换/损坏输入拒绝/`--as-fork` 账本共享/多基视图独立)。

**拷完怎么确认没漏**：对象是 `blocks/<2hex>/<key>` 下只增不改的文件，key 是 UUID（**不是内容哈希，也不按内容去重**），所以拷贝不用重算任何东西，但也没有「哈希不符自动发现」这层保护——漏拷只能主动比。① **数量比**：树上引用的键数（`sqlite3 D/meta/team/team.db 'SELECT COUNT(DISTINCT data_ref) FROM node WHERE data_ref IS NOT NULL;'`）对 `grovefs gc --meta-dir D --data-dir R` 输出里的 `matched`——**`matched` 小于 `refs` 就是缺对象**（漏拷、或 `--data-dir` 列表不对的典型症状）；② **落点抽查**：取一个 `data_ref`，按 §13.1 的纯函数算出桶名，确认文件在；③ 用 `rsync -a` 保住 mtime：`gc --older-than` 靠对象 mtime 判「新对象宽限」，时间戳全变成「刚刚」只会让回收保守（不误删，但判据失真）；用过 `import` 的存储必带 `-H`（导入的对象与源文件是硬链接，解开会变双份字节）。

**规模实测**(集群档:本机回环上的 `meta-server` + `data-server`、默认 IO，`bash .build-bin/perf_migrate_scale.sh` 可复跑)：迁移一棵 5,052 节点、含 5,000 个对象的视图——`export` **0.07s** 产出 1,161,499 B JSONL(是视图库 1,056,768 B 的 **1.10 倍**，约 230 B/节点)，字节那一半 `rsync -a -H blocks/` 落位 0.1s；`import` 到另一个绝对路径的存储根 **0.53s**(含跨视图账本重建)；起服务挂载后 **0.22s** 枚举完 5,000 个文件，内容逐字节一致、权限与属主保留(`664 uid=1005`)。同一批文件当初注册进源视图(零拷贝导入)花 **1.2s**——逐对象的存储开销完全不在导出/导入路径上。**迁移代价由命名空间大小决定，不由数据量决定**。

### 14.8.3 删整个基视图：连字节一起回收： · grovefs view rm --base

一条命令把一个**物理基视图**从头到尾删掉——元数据树消失、跨视图账本重建、且**没有任何其他视图仍持有的内容字节从 `blocks/` 被回收**。派生/别名/fork 只是 reshape 或换名，它们的 `view rm`(不带 `--base`)只删定义、从不动数据；只有基视图是唯一会真正 GC 的类型。`--base` 把「我要连这棵树的字节一起放手」显式说出来，避免误删：

| 命令 | 效果 |
| --- | --- |
| `grovefs view --meta-dir D rm --name V --base [--data-dir R]` | 删 `D/meta/V/V.db`(+WAL/SHM) → `refs rebuild` 重算 holder → 对 V 树里**无其它视图持有**的 blob 逐个 `backend.remove`；`--data-dir` 指向真正存放 `blocks/` 的根(默认元数据根 `D`，与 `import --data-dir` 同一约定，用于 meta-server/data-server 分家部署)；回显如实给出 freed/held/not-found/failed 计数 |

```bash
# 先 umount 该名的所有挂载，再删整棵基视图（无其他视图共享时字节全回收）
$ grovefs view --meta-dir .home rm --name alice --base
removed base view 'alice': 2 node(s) gone, 2 blob reference(s) dropped, 2 object(s) freed from .home/blocks, 0 still held by other views
# 字节在远端 data-server 的根上时，用 --data-dir 指明那个（离线的）数据根
$ grovefs view --meta-dir metaA rm --name rview --base --data-dir dataA
removed base view 'rview': … 1 object(s) freed from dataA/blocks, …
```

**四重守卫**（任一命中即拒，树分毫不删）：① 名字被定义治理（是派生/别名/fork 的定义槽）——先跑不带 `--base` 的 `view rm` 删定义；② 仍有别名/透镜/fork **定义**经此基解析（否则删基会让那棵挂载悬空），报 `view 'lens1' is governed by a definition over base 'alice' — remove it first`；③ 本机 `/proc/mounts` 里有 `grovefs:<V>` 活挂载，报 `view 'alice' is mounted here at … — unmount it first`（**其他机器**对同一 meta-server 的挂载本机看不到，须自行先停）；④ **PG 档走同一条命令**（`view --meta-store postgres://… rm --base`）：基树是一个 schema，`remove_view` 在**一个事务**里逐 key 减 `grovefs_refs.holders`（归零即删行）再 `DROP SCHEMA … CASCADE`，提交后按 `unbooked_refs` 回收字节。绕过 CLI 手工 `DROP SCHEMA` 留下的账本行能靠 `refs rebuild` 归位，但 ref 清单随 schema 消失、字节从此没有记录可回收（§13.3）。

**PG 档为什么可以“一条命令到底”**：PostgreSQL 的 DDL 是事务性的，所以“销账 + 删树”能一次提交，崩溃也不会落到“树删了、账还在”；SQLite 档做不到，才有了“删 db 再 `refs rebuild`”的两步。e2e 见 `.bneck/pg_view_teardown.sh`（**44 条断言**，真 FUSE 挂载 + 真 data-server + 真 PG：写入后 schema/账本/字节三方对账 → 事务性删除 → 二次删除被拒 → out-of-band drop 后 `refs rebuild` 的两种方向 → 残留恰好等于不可回收的那一部分），以及 `test_pg.sh`/`test_pg_parallel.sh` 末尾的自清场。

**最后一个命名者死才释放**：fork 的 blob 引用来自基视图自己的 key，账本 hold>1，删基时那些仍被 fork 命名的字节**一个都不能动**（经 fork 的新挂载验证）；只有当基与所有依赖定义都消失、账本再无持有者时字节才真正回收。条带 key `s<N>:<stripe>:<uuid>` 活在 data-server 上，普通本地根无法回收——诚实计入 failed 并跳过，绝不半删。**MCP 边界**：`remove_view` 是控制面 only（等价不带 `--base` 的 `view rm`），**删整基视图只经 CLI**——接口从不碰数据字节。回归：`viewrm` 套件 42 条断言（种树/挂载守卫/多重守卫/共享字节删失/最后命名者死后回收/分家根 `--data-dir`/删后重挂空树语义）。

**绕过 CLI 手工 `rm meta/<V>/<V>.db` 会怎样**（唯一能让“基先没、依赖还在”成立的路径）：守卫在命令里，不在文件系统里，所以硬删留下的是**悬空引用**而不是损坏——① 依赖它的 fork **照常可挂可用**：解析 fork 只查它自己的树（自己的树缺了才会被拒，报 `fork view 'X' has no tree … removed out-of-band?`），`view list` 仍显示 `fork 'lab' of base 'team'`，只是那个基名不再有树；② 需要基树的操作**明确失败**：`view graft` 不带 `--src` 时取定义里的基名，报 `no tree for graft source 'team' … create it first`（显式给 `--src` 就能继续用）；③ **字节不会误删**：仍被 fork 命名的对象不是孤儿，但**只有那棵死树独占**的键会被账本高估（没跑过 unlink 减 hold）——`refs rebuild` 按现存树重算后，它们才变成可回收孤儿（`gc --apply`，§16.8）；④ fork 之后仍能正常 `view rm`（删 fork 不依赖基：先删定义 → 删自己的 db → 重建账本）。一句话：硬删的代价是“悬空引用 + 一次 `refs rebuild`”；要连字节一起干净收尾，就按 `view rm --base` 的倒序（先删依赖定义，再删基）。

### 14.9 智能体定制数据列表：MCP 接口： · grovefs mcp

treedb 档（`--features treedb` 构建）下 `grovefs mcp --meta-store treedb://…` 直接可用：定义面/密钥面可走本地控制目录，也可用 `--control-plane postgres://…` 指到共享 PG；形态 4 这类树散在多节点 SQLite 上的 meta-server ring 改用 `--control-server host:port --api-key …` 挂到任一 ring 成员控制口治理整环。逐工具边界与六形态示例见 `docs/mcp_treedb.md`。

§14.6/§14.8/§14.8.1 的视图治理同时是一套 **MCP(Model Context Protocol)工具**：`grovefs mcp` 在 stdio 上说换行分隔的 JSON-RPC 2.0，任何 MCP 客户端(Claude Desktop、IDE 智能体等)把它当子进程拉起，智能体即可**通过接口自动定制数据列表的形状**——查视图、**探查某视图真实呈现的目录清单并按绝对显示路径写规则**(`list_view_tree` 经已发布透镜渲染、还能不落盘预览一副待发布规则的形状)、用**内联规则文本**发布只读派生透镜、轮换公开名、删定义、**发布前把整副定义走完全部治理守卫做干跑校验**(`validate_definition`，不写盘)；规则以文本随行，智能体**不需要碰任何文件**。十个工具与 `grovefs view` 子命令共用**同一套库函数**(`grovefs::mcp`)：一个契约、两个入口，校验/拒绝文案/落盘动作逐字节相同。

| 工具 | 参数 | 效果(与 CLI 同校验同文案) |
| --- | --- | --- |
| `list_views` | 可选 `db_path` | 结构化 JSON：物理视图列表(含未定义的裸基视图) + 已治理定义(name/kind(derived\|alias\|fork)/real_view/规则计数)，智能体可直接行动；等价 `grovefs view list` |
| `define_derived_view` | `name`/`base`/`rules`(内联文本) | 写入基视图目录 `<meta-dir>/meta/<基>/<name>.layout`（nested 默认；flat `<meta-dir>/meta/views/<name>.layout`），等价 `grovefs view define`；`mount --view name` 即得只读形状 |
| `alias_view` | `name`/`real`/可选 `retire` | 发布纯公开名 / `--retire` 无空轮换，等价 `grovefs view alias`(全树可写、真实名拒挂) |
| `fork_view` | `name`/`base`/可选 `seed` | 把基视图目录项复制成独立元数据树(结构可写、内容 EROFS，字节共享)，等价 `grovefs view fork`；`seed:false` 只建空树根（`view fork --empty`），随后用 `graft_view` 装入挑选过的子集 |
| `graft_view` | `name`/`map`；可选 `src`/`dest`/`skip_existing` | **接枝**：按计划文本（`<src>` 或 `<src>[TAB]<dst>` 一行一条，源为目录则连整棵子树）把别的视图的条目接进目标视图（基视图或 fork）的任意目录并逐条改名；缺的目录自动建、装得下一个事务就整份计划一个事务、字节零复制（账本多记一个 holder）；`src` 缺省取 fork 定义里的基名 |
| `remove_view` | `name` | 删定义(不动数据；删 fork 时连同其自己的元数据树并重建账本)，等价 `grovefs view rm` |
| `preview_rules` | `rules`(内联文本) | 干跑校验四动词规则、**不写盘**——非法动词在落地前被抓住 |
| `validate_definition` | `name`/`base`/`rules` | **发布前干跑**：把整副定义走完 `define_derived_view` 的全部治理守卫(非法名、名与基同名、遮蔽物理 db、覆盖纯别名、规则语法)，拒绝时回与真实发布逐字节相同的文案、接受时回 JSON 判定(`accepted`/计数/`would_replace_existing_definition`/`base_view_db_present`)，**绝不写盘** |
| `list_view_tree` | `view` 或 `base`+`rules`；可选 `path`/`depth`/`max`/`db_path` | **只读探查**：以只读方式打开本地 `<meta-dir>/meta/<view>/<view>.db`、经与挂载同一副 `LayoutMeta` 透镜渲染真实目录清单(不挂载、不读对象字节)，返回带绝对显示路径的 JSON；也可 `base`+`rules` 不落盘预览一副待发布形状；按 `path`/`depth`/`max` 收窄大树的遍历。远端/PG 后端的树不在此遍历；回包里的 `size` 是元数据字段而非字节数(目录 `4096`、文件 `0`、软链为 target 长度)，需真实字节请挂载后 `stat` |
| `get_view` | `name` | 读回**单个**定义的原始 `definition` 文本与规则计数，供“读—改—写”迭代；未知名报错而非静默 |

同一治理再以 MCP 其余常用方法面二次暴露，复用**完全相同的渲染器**：**资源**(`resources/list`/`resources/templates/list`/`resources/read` 把视图与手册作为可附着上下文——`grovefs://guide` 原样回分节操作手册、`grovefs://views` 回与 `list_views` 相同的快照、`grovefs://view/<name>/definition` 与 `/tree`；树模板带查询参数 `{?path,depth,max}`，与 `list_view_tree` 的参数同义，大树可一次只附一个子树、被界剪断时仍报 `truncated:true`)；**提示**(`prompts/list`/`prompts/get` 两副 playbook：`reshape-view` 取 `base`/`goal`、`rotate-alias` 取 `real`/`new`/`old`)；**补全**(`completion/complete` 按 `ref` 角色感知：`reshape-view.base`/`rotate-alias.real` 只给物理视图，`rotate-alias.new`/`old` 只给别名，其余给全部视图名)；**日志**(`logging/setLevel` 设阈值后按严重度推送 `notifications/message`，`data` 带方法与被操作对象，如 `tools/call list_views ok`)。**工具元数据**：每个工具带 `title` 与 `annotations`(`readOnlyHint` 标出 `list_views`/`preview_rules`/`validate_definition`/`list_view_tree`/`get_view` 五个纯读工具，`destructiveHint` 只给 `alias_view`/`remove_view`，客户端据此决定能否自动放行)，四个回 JSON 的工具带 `outputSchema` 且结果同时给 `structuredContent`，客户端无需再剥 `content[0].text`；`initialize` 的 `instructions` 分七节(Discover/Reshape/Curate/Validate before publishing/Golden order/Beyond tools/Mechanics)，智能体照做即可。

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

**控制面 only**：不挂载、不读不写数据；默认信任能启动此进程的调用方，要接多个调用方时用 `grovefs mcp --require-api-key` 可选地给接口上 API key 门（见下）。**语义**：全部治理守卫照常适用（派生挂载只读、别名期间真实名拒挂、`--retire` 先写后删；改定义**热生效仍只在 `meta-server` 入口**，本地 `--home` 挂载仅在挂载时解析一次）。**协议**：治理失败回在结果内（`isError: true` + CLI 原文，智能体可见不崩），只有协议层错误才走 JSON-RPC error；通知（无 id）一律不作答；非法帧回 `-32700` 后继续服务。**协商**：`protocolVersion` 按 `2025-06-18`/`2025-03-26`/`2024-11-05` 取交集，不认识的版本回 `2025-06-18` 而非原样复读；`arguments` 也接受 JSON 字符串；缺参错误附 `(tool 'x' requires: …)`、工具名打错附 `did you mean '…'?` 与 `available:` 全清单，智能体重试一次即可自纠。**探查**：`list_view_tree`/`get_view` 是纯元数据只读，`validate_definition` 是发布前干跑、绝不写盘。回归：`mcp` 套件 78 断言（握手与协议协商/十工具元数据/换形/干跑/接枝拒绝/资源与 `guide`·`views`·树下钻/角色感知补全/错误建议/与 CLI 逐字节同文案）。接线手册分发在 `skills/grovefs-mcp/`（`SKILL.md` 工作流·`reference.md` 方法面·`examples.md` 真实回显，附 `mcp_call.py` 零依赖客户端与 `smoke.sh` 自检）。

### 14.9.1 给接口和挂载点上把锁：API key 认证、scope 分区与调用审计( · grovefs apikey · )

同一个服务常常要面对**多个不同调用方**——智能体把一个 `grovefs mcp` front 出去,多台客户机经 LAN 挂同一个 `meta-server`——此时需要可撤销的凭据与归属审计。`grovefs apikey` 铸造 API key(**鉴权只认 SHA-256 摘要**,明文在 `create`/`rotate` 时回显、同时库里留一份**可逆密文副本**——只拿到 `api_keys.db` 仍换不出可用凭据；但反过来，`api_keys.db` 连同那把独立的 store key 一起泄露就等于全部凭据泄露),并给每个 key 打 **scope**与 **owner**：`--for mcp`(只开治理接口)、`--for mount`(只开 `--require-api-key` 的 meta/data 服务端)、`--for admin`(只开治理端口 `meta-server --control-listen`，同时放行 mount+mcp——顶替数据库密码的账号凭据，见 [§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-))、`--for any`(**默认**,仅 mount+mcp；`any` 不会升格为 `admin`，未记或不可解析 scope 的行按这一档鉴权)。`--owner <账号>` 把 key 归到一个人/ 服务名下(一账号可持多把，账号内轮换、逐设备撤销靠它；`--for admin` 必填)。两处入口共用同一份注册表（SQLite 部署：`<meta-dir>/meta/_control/api_keys.db`；PG 部署：`grovefs_control.api_keys`），靠 scope 隔离：挂载凭据重放不到治理 API,智能体 key 也开不了数据面。

#### 挂载 key 的两个访问维度

挂载 key 还可带**两个访问控制维度**：`--view V` 把凭据**绑定单一物理视图** V(开别的视图握手处即 `E_AUTH` 拒;省略则系统级 key 可开任意视图)；`--ro` 标为**只读**(服务端 meta 面逐写意图 op 拒 `E_NOTPERM`、data 面内容写拒 `EROFS`，并在 `M_OPEN` 回包提示客户端只读挂载)。

#### 三处入口：治理面 / 挂载面 / 审计面

**治理面**：`grovefs mcp --require-api-key` 对所有**读写治理状态的方法**设门——`tools/list`、`tools/call`、`resources/list`、`resources/templates/list`、`resources/read`、`completion/complete`(`initialize` / `ping` / `prompts/*` / `logging/*` 始终开放,好让客户端完成握手并出示 key)。**挂载面**：`meta-server --require-api-key` 卡 `M_OPEN`、`data-server --require-api-key` 卡 `OP_OPEN`(`--meta-dir` 指到元数据根,默认取首个 `--data-dir`),客户端以 `mount --api-key <ID:SECRET>` 呈现(或导出 `GROVEFS_API_KEY` 使密钥不进 argv)。

**审计面**：每一次 `tools/call`、`resources/read` 与每一次挂载连接(含被拒的)都追加进同一张表(时间、key、平面 `method`、工具 `tool`、成败、详情),`grovefs apikey calls` 回读。这张表**不会自己长到天边**：每个治理调用、每次 MCP 工具调用、每次挂载握手各一行，所以一个住在控制台里的部署即使没人读也在攒它——`meta-server --audit-retention 90d`（须配 `--control-listen`，后台按窗口 1/24、夹在 5min..1h 扫，且**开机先扫一刀再睡**；开着控制口就有窗口——不给 flag 是 90d，`never` 才是全部保留）或手动 `grovefs apikey purge --before 90d [--dry-run]`；改窗口与 purge 都是治理口上的 SUPERUSER 动词，而控制台**审计页**带一块保留窗口面板——超管能在页面上改窗口（`audit.retention.set`，免重启）与一键立即清理（`apikey purge`，先 dry-run 预览），被这张表记录的普通账号看不到这些控件（§14.9.2）。撤销只是把行标记为 revoked(历史调用仍保留归属),撤销后的 key 立即鉴不上,**且已建立的挂载也被封停**。控制面状态跟随元数据后端：SQLite 部署落 `api_keys.db`，PG 部署与视图定义一起进 `grovefs_control`（`grovefs apikey`/`mcp` 加 `--meta-store` 或 env `GROVEFS_META_STORE` 接同一 URI）。

#### 九个子命令

九个子命令：`create --label L [--for any|mcp|mount|admin] [--owner ACCOUNT] [--view V] [--ro] [--note TEXT] [--ttl DUR]`(`--note` 入库备注，上限 500 字符、超限拒而不截断；`--ttl` 只认 `s|m|h|d` 后缀与 `never`，服务端算成 `expires_at`，拼错不静默放宽) / `list [--view V] [--label SUB] [--owner SUB] [--scope S] [--note SUB]`(列为 `id / key / owner / label / scope / view / rw / created / last_used / expires ∣ revoked ∣ note`，其中 `key` 是入库的**头4…尾4 指纹**、不是密文；过期的行前缀 `EXPIRED` 但仍列出（审计归属不丢）；带 `--view` 时只列能开该视图的 key，纯别名也匹配绑定到真实名的 key；`--label/--owner/--note` 为大小写不敏感子串，`--scope` 为精确档 `any|mcp|mount|admin`，五个条件同向可叠加) / `revoke --id ID`(支持精确 id 或唯一前缀) / `rotate --id ID`(为**同一个 id** 重铸 secret：id、label、scope、视图绑定、owner 与历史审计全部保留，只换 `secret_hash` 一列并重算 `secret_hint`，新明文再打印一次并同时更新库里那份密文副本——而对**库里没有副本**的行（铸造时手上没有可用的 store key），rotate 仍是「secret 丢了」的唯一正解（明文本身从不入库，入库的永远是密文）；revoked id 拒旋，revoke 是终态) / `secret --id ID`(把 `create`/`rotate` 打印过的那条 `id:secret` 从库里读回来。库中那一列 `secret_enc` 是 `sbx1.<nonce>.<ct>.<mac>` 信封（HMAC-CTR + encrypt-then-MAC，零新依赖），开它需要 wrap 材料：env `GROVEFS_STORE_KEY`(64 hex)优先，否则 `<meta-dir>/meta/_control/store.key`（首次铸 key 时以 0600 `create_new` 原子创建，撞车的一方读赢家的那份）。四种结果各说各话：有副本有材料→打印凭据；那一行没存过副本→*never stored*（只能 rotate）；副本在但材料换了→*unopenable*（MAC 不过就拒，不猜）；副本与摘要不一致→*stale* 而拒（绝不交出一个鉴权路径不认的串）。没有 wrap 材料时铸的 key 就根本不写副本，**绝不退化存明文**。经 `--control-server` 或控制台的读在服务端审计落 `apikey.secret` 一行并带 `key=<id>`；**本地直连库的那一次读不记账**——能打开那个文件的进程本来就看得到整个文件) / `set-ro --id ID [--rw|--ro]`(原地翻转活跃 key 的只读标志：默认与 `--ro` 置只读、`--rw` 恢复读写；只动写权限不改存活/鉴权，已建立挂载 ≤1s 热生效免重连；revoked id 拒翻) / `update --id ID [--note TEXT] [--ttl DUR]`(只改备注与期限两笔台账：id/绑定/归属/审计一律不碰；`--note ""` 清空备注、`--ttl never` 清除期限；两个 flag 都不给则直接拒而非空转；**它也是过期 key 的唯一恢复路径**：给一把已过期的 key 一个新期限就重新鉴得上；revoked id 拒改——吊销是终态) / `calls --limit N`(默认 20,倒序)、`purge --before DUR [--dry-run]`(删掉早于这个窗口的审计行并报出删了几行，报数时连同“开始删时有多少行”一起报；`--dry-run` 只数不删，这是毁历史之前该先问的那一句)。这张表不会自己长到天边：开着 `--control-listen` 就默认带 90d 窗口，换窗口给 `meta-server --audit-retention 90d`(须 `--control-listen`)，把 `never` 说出口才是全部保留；改窗口与 purge 都是治理口上的 SUPERUSER 动词，控制台**审计页**提供设窗口与立即清理（dry-run 预览先行）。无法自定义握手的客户端,可由运维方导出 `GROVEFS_MCP_API_KEY='<id>:<secret>'` **预鉴权整个治理服务进程**(挂载侧对应 `GROVEFS_API_KEY`)。

#### 诚实边界与回归

诚实边界：这把 key 认证的是**入口的调用方**——它让某个调用方能(或不能)发治理写命令、能(或不能)开某棵视图树，并把每次准入归咎到具体 key，但不改变治理语义本身；视图绑定/只读维度由服务端逐 op 强制(§11.1)，且只读↔读写可 `set-ro` 原地翻转、在 ≤1s 复验 tick 热生效(免重铸免重连)；活连接复证是 **op 驱动**的(有流量才查)，故封停边界是“撤销后的首个服务端往返”；`--token` 与 `--require-api-key` 可同时存在，两道都得过。不开 `--require-api-key` 时，服务行为与不设门完全一致(只是照样落审计)。副本那一层的边界也要说清：它把「谁能在铸造之后重新拿到明文」从**记得的人**换成了**能拿到 store key 的人**——摘要仍是鉴权的唯一权威（`secret` 结尾会拿读回的明文重算摘要比对，对不上就直接拒），但拿到注册表数据库 + wrap 材料的攻击者不再需要任何碰撞。因此这份副本是一个**运维便利**，而不是一道新的安全边界：默认布局下 `store.key` 与 `api_keys.db` 同住 `<meta-dir>/meta/`，一次 `meta/` 的冷拷就同时拿到两者（要避开这一点只能把材料接在库外：用 env `GROVEFS_STORE_KEY`，它优先于文件，且不会被 `meta/` 的备份带走）。反过来，只备走 `api_keys.db` 而丢了材料，副本就永远开不动了——这些行会停在 *unopenable*。回归：`apikey` 套件 61 条断言(铸造/列表/盘上无明文但有 `sbx1` 信封与 0600 `store.key`/`secret` 读回与 `create` 打印逐字节相同、未知 id 拒、rotate 后读回跟随新 secret/无 key 拒/调用归属/撤销即失效且行保留/env 预鉴权/默认不设门回归/`set-ro` 原地翻转/短格式 16+32 hex/长格式 key 照样鉴上/`rotate` 保 id 换 secret 且旧 secret 鉴不上/`list --label·--scope` 过滤/`--note·--ttl` 入账与回显/key 列只出指纹且盘上无明文/`list --note` 子串过滤/`update` 改备注与期限(`--ttl never` 清期限、无 flag 拒绝)/过期行标 `EXPIRED` 且门以 `-32001` 拒/同 key 靠新 `--ttl` 复活/revoked id 拒 `update`)与 `mountkey` 套件 76 条断言(scope 铸造与 typo 拒绝/六类拒因入协议/argv 不泄密/连接审计到具体 key/scope 双向隔离/撤销封停活挂载且无脏 endpoint/token 与 key 双门 AND/视图绑定 key 跨视图拒挂/只读 key 服务端强制写拒/`set-ro` 在同一活挂载 rw↔ro 免重连)。下列回显取自真实运行：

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

### 14.9.2 任意机器治理同一份元数据：远程治理面( · --control-listen · / · --control-server · )

治理命令(`view create/define/alias/list/rm`、`fork`/`graft`、`export`/`import`、`apikey`、`refs rebuild`、`gc`)必须能读写**元数据存储本身**。SQLite 的树是 `<meta-dir>/meta/<view>/<view>.db`，只有持盘主机上的进程够得着；PG 虽然任何能连库的机器都能管，代价是把 `postgres://user:pw@…` 发给每台管理机——一个共享密码，说不清是谁在改，也没法只撤一个人。远程治理面把这两件事拆开：`meta-server --control-listen HOST:PORT` 再开一个**只跑治理动词**的监听，治理命令用 `--control-server HOST:PORT --api-key '<id>:<secret>'` 指过来，由本来就持有存储的进程代做真实操作。管理机上没有数据库 URI、也不必能访问 `<meta-dir>`，三档后端（SQLite / PostgreSQL / treedb）走同一条路——只是这条路背后的**存储分布**逐档不同（[§6.9](#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）)）：SQLite 的树与定义都在 `<meta-dir>` 下，PG 的树与整层控制面都在库里，treedb 只把树交给引擎、定义与密钥留在服务端本地 SQLite。

#### 凭据是账号密钥，不是数据库密码

凭据用 [§14.9.1](#1491-给接口和挂载点上把锁：api-key-认证、scope-分区与调用审计-·-grovefs-apikey-·-) 的 `--for admin --owner <账号>` 铸造：一把 key 归一个账号，一个账号可持多把，**逐把铸造、逐把撤销**，每次调用按账号落审计。`admin` scope 同时放行 mount/mcp；反过来 `any`/`mount`/`mcp` 的 key 在治理口一律被拒(`any` 不会升格成管理员)。第一个管理员 key 必须在持盘主机上铸造——治理口不给自己铸管理员，否则这道门就白设了。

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

#### 管理机：只拿账号密钥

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

#### 拒因原文（退出码 1）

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

#### 覆盖范围：哪些动词过网、哪些必须留在持盘主机

| 经治理口（任意机器） | 必须在持盘主机（`--meta-dir` / `--meta-store`） |
| --- | --- |
| `view create`（含 `--manifest` 文本） / `define` / `alias` / `list` / `rm`（删定义、`--base` 删整棵树） | `view scan`（清点本机 `meta/` 文件或集群子空间） |
| `view fork`（整树复制，含 `--empty`） / `graft`（挑选子集 + 改名/`--dest`） | `view lease`（本机部署的写者租约：读出/释放/围栏） |
| `view export` / `import`（分片上下行；本机只有 `--out` 与输入文件） | `mount` / `umount`（挂载点在本机） |
| `apikey create` / `list` / `rotate` / `revoke` / `set-ro` / `calls` / `update` / `purge` | `gc --data-dir R`（就地扫本机 `blocks/` 的 SQLite 专用形态） |
| `refs rebuild` | `du --meta-dir`（本机树文件） |
| `gc --data-servers … [--apply]`（服务端读自己的树，字节向 data-server 枚举） |  |

每条治理动词在服务端对应一个 op 名——`apikey calls` 审计行的 `tool` 列、网页网关路由表里的名字，都是它：

| CLI | 服务端 op | 说明 |
| --- | --- | --- |
| `view create --view V [--manifest F]` | `view.create` | 建基视图（物理树）；PG 多实例档可加 `--pg-instance NAME` 钉住落点 |
| `view define --name lens_D --base B --rules F` | `def.put` | 写一份 lens 定义（同名重写即换形） |
| `view alias --name bias_A --real R` | `def.put` | 写一份别名定义（同名重写即换指） |
| `view fork --name F --base B [--empty]` | `fork.create` | 整树复制建 fork（`--empty` 只建根） |
| `view graft --name F --map PLAN [--src S --dest D] [--skip-existing]` | `fork.graft` | 按计划接枝；**只走 CLI**，网页网关不路由它 |
| `view rm --name N` / `view rm --name V --base` | `def.remove` / `fork.drop` / `view.rm_base` | 删定义；fork 名另删它自己的树；`--base` 是个修饰位（不带值），指到它才拆整棵基树 |
| `view list` | `def.list` + `physical.list` | 读侧：定义与物理树各问一次再合并 |

**语义与边界**：治理口背后是同一个 `ControlStore`，名字非法、已存在、被别名/透镜/fork 治理等拒因与本地逐字节相同，只是执行进程换了；端口只认 `admin`，没有匿名模式，`meta/_control/api_keys.db`（PG 档是 `grovefs_control.api_keys`）为空时所有人都进不来；新连接每次调用现查现鉴，`apikey revoke` 之后下一个动词就回 `this api key has been revoked`，已被钉住的连接按 `KEY_RECHECK`（1 秒）复核，所以一条活会话最多多跑一秒就收到同一句话并当场结束；帧协议仍是一请求一响应、没有可延长的租约，但客户端可带 `"pin": true` 让服务端把**凭据**钉在这条 socket 上（后续请求不带 key、不重认证，省掉 TCP 建连与认证的两次查询；服务端 512 请求或静默 300s 解钉，客户端空闲 60s 主动重开），而 `"pinned"` 字段的有无就是能力协商，所以新旧两端可任意混搭——**钉住的是凭据不是身份**，每条 op 仍照自带账号归属与判定，审计一行不少；`grovefs web` 默认走常驻连接池，`GROVEFS_GATEWAY_CTL_PIN=0` 退回一请求一连接（同一二进制里做 A/B，也是运维的 kill switch）；审计台账不会自己长到天边（每个治理调用/MCP 工具调用/挂载握手各一行），开着 `--control-listen` 就默认带 90d 窗口，`meta-server --audit-retention 90d` 换窗口、`never` 才是全部保留，按窗口 1/24（5min..1h）在后台扫且**开机先扫一刀再睡**，`apikey purge --before 90d [--dry-run]` 手动跑同一刀——改窗口与 purge 都是 SUPERUSER 动词，控制台**审计页**带保留窗口面板（设窗口、立即清理，dry-run 预览先行）；服务端只比对 SHA-256 摘要；治理口与挂载口是两个端口，可分别设防火墙（治理口只对内网开），`--control-listen` 绑定失败会让 `meta-server` 启动即失败；不给 `--control-listen` 的 `meta-server` 行为不变，治理命令不带 `--control-server` 就仍然直接改本机 / 本 URI 的存储。**命令形状三档相同，能力面逐动词不同**：`fork`/`graft`/`export`/`import`/`gc` 都由持有存储的 `meta-server` 执行，后端是 SQLite 文件、PG 的 `grovefs_v_<hex>` schema 还是 treedb 引擎都不改变命令形状；差别除了存储分布还有动词覆盖——treedb 档跑通 `create`/`fork`/`define`/`alias`/`list`/`rm`/`apikey`/审计，而 `graft` 报「no source tree … — a graft copies names out of a LOCAL SQLite view」，`view export`/`view import` 报「view export/import is not implemented for a treedb store — treedb snapshots its own directory (`treedb snapshot`), which is the durable dump of these trees」，`gc` 报「gc audit is not implemented for a treedb store — it would report every object as garbage, which is worse than refusing」，`refs rebuild` 报「`refs rebuild` has nothing to do for a treedb store: holder counts are maintained inside the engine, never in a separate ledger」。该档的树只有视图树与 fork 树进引擎（新树按负载落位，fork 的新树种在基所在那个实例上），而 `M_OPEN` 判定 fork 名在这一档问的也是引擎（`physical_tree_exists` 的 treedb 分支逐台 `find_tree_home`），所以该档的 fork 挂得上，挂上后结构写放行、内容写 `EROFS`。存储分布仍是老样子：`StoreKind::Treedb` 的控制面地址是 `None`，所以定义、apikey、网页账号仍走服务端的本地文件控制面。回归：`ctlplane` 套件（`view stats` 从控制面答逐视图（kind/family/instance/sessions，`--json` 原样透传，本地 `--meta-dir` 模式点名要 `--control-server`）/启动横幅/首把 admin key 必须在主机铸造/远程 create·define·alias·list·rm·refs·apikey 全套且管理机无落盘/第二个 home 仍为空（证明树只在服务端）/`--for any`·`--for mount` 与垃圾 key 被拒/远程撤销后立即失效/不带 key 与本地 flag 混用两类拒绝/远程删树后守卫仍生效/审计保留期：`apikey purge` 的 dry-run 只数不删、实删报数并报出开始时的行数、`--before never` 与非法时长被拒、非 admin key 被拒、非超管账号直接走 socket 也进不了 `apikey.purge`，`--audit-retention` 的两类拒绝（缺 `--control-listen`、时长读不出）加上 `never` 被放行为显式全保留、默认 90d 也报进 `store.info`与 `store.info` 上报的 `auditRetention`/钉住连接两臂形状见 `web` 套件（默认臂至少留 1 条活连接、`GROVEFS_GATEWAY_CTL_PIN=0` 臂留 0 条，而两臂对同一个 op 的回答逐字节相同）/PG 档同套断言）；fork/graft 与 export/import 的远程路径分别由 `forksrv`、`xfer` 套件覆盖（两档后端 × 本地/远程），远程 gc 由 `gcremote` 覆盖；分片离线治理由 `shard_gov` 覆盖（两实例环 + PG 控制面、视图跨环：`du --meta-server` 对 home 报数、对 peer 拒绝并点名 home——审计动词拒而不跟跳（ADR-0012）；`gc` 扫描的 `views` 字段自证本实例范围；`refs rebuild` 点名自己的账本；非 home 控制口的 `view rm --base` 拒绝并指路；无 PG 整段 SKIP）。

### 14.9.3 浏览器里管视图与密钥、给账号划基视图：网页管理台( · grovefs web · )

[§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-) 让任意一台机器都能治理同一份元数据，但入口仍是终端：动词要记、key 要带、拒因要读。高频的三件事——看视图、发密钥、给同事划一块地方——在浏览器里点更省事；而“**这个账号管这块地方，包括它派生出的 fork、别名和这块地方的密钥**”这种归属，一把共享的 admin key 说不清，终端里也没有对应的形状。`grovefs web` 补的就是这块：一个**独立子命令**的 HTTP 网关，前面接浏览器，后面接治理口；它**不新增一套治理逻辑**——“谁能碰哪棵树”的判定仍然只在服务端一处。**页面形状跟随部署形状**:PG 多实例注册表下,新建基视图的表单给出目标实例下拉(清单动态来自 `store.info` 的 `pgInstances`,默认「自动」即最少负载),单实例或非 PG 档不渲染这一行。

#### 第一个管理员只能由持有存储的进程放（安装期）

治理入口若能自己铸管理员，这道门就白设了，所以 bootstrap 挂在 `meta-server` 上而不是 `web` 上：两面 flag 只在账号表**为空**时生效——unit 文件反复读同一个 flag 的重启是幂等的，而换一个 `--admin-user` 会拒绝启动而不是悄悄多塞一个管理员。口令只有 `--admin-password-file`，没有 `--admin-password`：argv 对本机所有进程可见，还会落进 shell history。账号表住在持有存储的那一侧，三档各自的位置与定义、密钥同构：SQLite 与 treedb 档是 `<meta-dir>/meta/_control/web_accounts.db`（账号与授权是同一库里的两张表），PG 档是 `grovefs_control.web_accounts` / `web_grants` 两张表。播种完成后，建普通账号与划基视图授权都转给管理员——网页 **Accounts** 页或 `web account create` / `grant add` 都行，两面安装期 flag 不再参与。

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

#### 建号、划地方：授权的对象是基视图，不是叶子

下面三条可以在页面“Accounts”页里点，也可以 headless 跑（CI、跳板机、无浏览器主机）。`grant add` 给的是**基视图**：此后这棵基树下新长出的 fork、改的别名、加的透镜全部自动在授权范围内，不必逐名追加——这正是“给一块地方”与“给一个名字”的区别（一个 `lens`/`alias`/`fork` 名在服务端沿定义链 ≤ 4 跳归一到它的基视图）。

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

#### 登录后能做什么

会话是 `gfs_sid` 一个 `HttpOnly; SameSite=Strict` 的 cookie，写操作还要带 `X-GroveFS-CSRF`（登录响应里给），并且 `Origin` 必须等于 `Host`。单页应用五页（前端源码在 `console/`〔Vue 3 + TypeScript + Vite〕，构建产物提交在 `src/webui/`，安装期 `include_str!` 进二进制：页面运行时不碰 CDN、不带 node_modules，离线主机也打得开，`cargo build` 也不需要 node 工具链——改前端才跑 `npm ci && npm run build`，见 `console/README.md`），**同一套 ACL 在不同账号身上显示不同的东西**：

| 页 | admin | user（被授了 `main`） |
| --- | --- | --- |
| 总览 | 八个部署数（后端、当前身份、基视图、定义、账号、在线密钥、挂载会话、打开的树）按**每行 4 个、共两行**网格排列，过期密钥非零时该卡转琥珀色；下方「本部署」事实表给出后端+describe 行、元数据根、服务端角色、命名空间（基视图/定义拆开）、凭据（live/expired 拆开）、账号数、活动量 | 只见自己的 actor/role/bases 与自己治理的基视图数，部署级数字一律不给 |
| 视图 | 全部视图 | 列表只回自己那棵及它的派生；可建透镜/别名、建与删 fork、看每棵的 stats；选中一棵基视图时，右侧除现有信息外还给出**谱系面板**——它的别名/透镜/fork 与逐层向下的子名字 |
| 密钥 | 全部 key，可铸任意 scope。列含 **key 指纹（头4…尾4）/owner/备注/有效期/铸造者**，可按状态片（all/live/expiring/expired/revoked）、scope、视图与关键字四个维度过滤；每行可开**详情抽屉**，把每个动作的后果写明（轮换只换 secret、吊销是终态、改备注与期限走 `apikey.update`）；备注与期限就地可改 | 只见自己的与该视图的；可铸 `--for mount`/`--for mcp` 且**必须绑视图**，可 set-ro、可轮换 secret（rotate，id 与绑定不变）、可改自己 key 的备注与期限、可撤销自己的 |
| 账号与授权 | 建号、改口令、升降角色、停用/删除、加/撤基视图授权；顶部搜索框 + 角色/状态过滤，每行带“N 把 key · M 把 live”计数片（点它跳到密钥页并按该账号过滤） | 建号表单直接不渲染（它任何时刻都建不了号），页面改成“你的账号 + 改自己的口令” |
| 审计 | 最近调用逐行，`detail` 带 `account=<人>@<ip>`；可按**时间窗、平面、事件类型、成败、关键字**五个维度检索 | 只看得到自己那些行 |

五页共用**一套设计系统**（同一字号阶梯与间距令牌、卡片化的面板与表格、抽屉与可折叠详情行），而不各写各的样式；表格由一份列描述生成（`tableNode(cols, rows, …)`），后续要显示更多字段只需加一列描述、不动渲染器；界面文案全部过词典，中/英一键切换。密钥页把「列表直接显示 key」落实为**显示入库的指纹**：明文在铸造/轮换的回包里给出，同时以可逆密文在库里留一份副本——有这份副本的行多一个 **Reveal（读出）**动词，库里没有副本的行不供这个动词、只说「从未存过、要用的话请 rotate」；对话框的三种文案（只此一份 / 存了副本 / 已读出）各自说各自的真话。这条取舍在页面上写给用户看，而不是让他自己猜。

```text
# bob 登录，在自己那棵上干活（下面是真实回显，不是拼的）
{ "ok": true, "account": "bob", "role": "user", "bases": ["main"], "csrf": "…" }
{ "ok": true, "result": null }                     # def.put {name:"team", text:"base main\nhide /secret\n"}
{ "ok": true, "result": { "blobs": 0, "definition": "fork main\n", "nodes": 1 } }   # fork.create base=main
{ "ok": true, "result": { "name": "main", "kind": "base", "tree": true, "forkTree": true,
              "family": ["lab", "team"], "keys": 1, "sessions": 0 } }               # view.stats
{ "ok": true, "id": "22e14911182f4d4a", "scope": "mount", "owner": "bob" }  # apikey.create
```

#### 越界时回的是服务端的原句（不是网关编的）

```json
{ "ok": false, "error": "account 'bob' is not an administrator, and 'view.create' is not per-view governance: a new base view picks a storage home (PG instance / data root), which is a deployment decision — an admin must run it (or grant you the base view it acts on)" }
{ "ok": false, "error": "account 'bob' may mint `--for mount` or `--for mcp` keys, not `--for admin`: those scopes govern the whole deployment, and only an administrator may hand that out" }
{ "ok": false, "error": "'gc.scan' is not available from the console: it stays an operator CLI command, where its dry-run report and confirmations are part of calling it" }

# 撤权不必等会话过期：服务端每请求重读主体，grant rm 后下一次调用就撞墙
$ … grant rm --account bob --base main
bob no longer governs 'main'.
{ "ok": false, "error": "account 'bob' is not delegated base view 'main' (the name 'main' resolves to it) — an admin grants it with `grant bob main`" }
```

#### 拒因原文（网关自己那一层，退出码 1）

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

> **安全模型，说白：**网关手里持着一把 `admin` scope 的 key，能读到它配置的人已经治理得了整个部署——所以它默认只听 `127.0.0.1`，**登录不产生能力，只限制并归属能力**：一个会话只能以一个账号的身份行动，而每一次调用都以 `account@ip` 落审计。在这个前提下，网关只做四件事：**翻译**（会话 → 账号、点击 → op）、**减法**（路由白名单写死在 `src/web.rs::ALLOWED_OPS`，条数随版本涨、不抄进散文，`gc.scan`/`gc.apply`/`refs.rebuild`/`view.rm_base`/`fork.graft` 不过路由，而白名单里每一个名字都有一条单测盯着它在服务端有 ACL 规则，两份清单漂移就红）、**网页该有的头**（CSP `default-src 'none'`、`nosniff`、`DENY`、`no-store`）、**限速与防枚举**（“无此账号”与“口令错”回复逐字节相同且做了耗时补齐；同一客户端 IP 在 15 分钟内错满 5 次就 429，基础 30s、每多错一次翻倍，**即使那次口令是对的**）。口令用 PBKDF2-HMAC-SHA256 21 万轮存**在服务端**，网关从设计上就拿不到密码库；`web` 是 `native` 之上的默认 feature，`--no-default-features --features remote-only` 的纯客户端不携带它。

> **回归**：`web` 套件 201 条断言（安装期 bootstrap 四种 flag 组合与被拒的启动不开端口/网关启动前五类拒绝/安全头与匿名不可达/两条错登录回复字节相同/CSRF·Origin·白名单逐动词/headless 建号与授权/`bob` 的正向能力与越权拒因逐条/经页面路由 `apikey.rotate` 轮换自己 key 的 secret（id 不变、新明文只在回包与**属主可开的密文副本**里、库中两个明文都搜不到）与跨账号拒旋/`store.info` 带出 `pgInstances` 键（SQLite 档 null、多实例档为实例账本：名字+放置数+控制面标记）/`backendLayout` 随快照给出，总览页由此在 SQLite 档才称「元数据根」、PG/treedb 档改称「本机锚点」/路由白名单**计数断言**（网关路由的 op 数与 `src/web.rs` 的白名单逐一对上，`apikey.update` 与 `apikey.secret` 在内、`fork.graft` 不在内——服务端 ACL 与控制台路由脱节（多一个 op 没人接），会在这里报错而不是变成浏览器里一个坏按钮）/密钥页的台账：备注与**服务端算出的**期限随回包给出、铸造者入库，列表只给头尾指纹、且服务端存的指纹等于创建时那次明文打印的头 4 尾 4（任何列表都不含明文）/过期是服务端判定、随行返回，新的 ttl 是文档化的恢复路径，拼错的 ttl 被拒而不是悄悄变成永不过期，跨账号改台账被拒、`update` 拒绝 revoked 行/撤权与 disable 的下一次调用即失效/审计归属不串行/export→import 三态/最后一把 admin 三态保护/第 6 次登录 429 与 `retryAfter`/重启 bootstrap 幂等与换名拒绝）；账号与授权存储的两档后端（含 PG）由 `cargo test --lib` 的 `webauth`/`meta` 单测覆盖。部署形态（systemd 第三单元 + nginx 反代终止 TLS）见 [deploy.md](deploy.md) 与 USAGE §11.4。

### 14.10 视图制作规则总表：四种形态、名字、定义文件与解析顺序

这一节把「做一个视图」涉及的硬规则收在一处：四种形态各自落什么盘、名字怎么校验、定义文件怎么写、每条命令产生什么副作用、挂载时按什么顺序解析。下一节 [§14.11](#1411-派生视图的四个指令：-·-hide-·--·-only-·--·-map-·--·-link-·-详解) 专讲派生视图支持的四个指令。规则与拒绝文案以 `src/layout.rs` / `src/mcp.rs` 的校验顺序为准，可直接对照报错排查。

#### ① 四种形态（对照表见 · [§10](#四种视图：先分清「正本--滤镜--门牌--复印册」) · ，这里只留三点硬规则）

- **选型一句话**：同一棵活树的多套只读形状 → 派生；公开名可轮换且全树可写 → 别名；要独立目录册（可整理、可选装入子集）→ fork（`--empty` + 接枝）；只改本次挂载 → `--layout`。
- **PG 后端**：定义落 `grovefs_control.view_defs`，本地不生成 `.layout`；**PG fork 复制的是 `grovefs_v_<hex>` schema**——跨 schema 复制、单事务、账本记账，没有本地 `.db` 可拄不代表没有出口。
- **派生不是安全边界**：能挂基名的人仍看到全树；隔离靠独立视图 + token/API key（[§11](#11-·-共享视图与权限模型-·-进阶)）。

#### ② 名字规则：一个名字 = 一个安全路径元素 = 一个槽位

视图名同时用作文件名（物理树 `meta/<V>/<V>.db`；定义文件 `nested` 默认落基目录 `meta/<基>/<V>.layout`、`flat` 在顶层 `meta/views/<V>.layout`）和存储键，所以只允许**单个路径分量**：非空、不是 `.`/`..`、不含 `/`、不含 `\`、不含任何空白字符。基名、派生名、别名、fork 名、`--retire` 的旧名都走同一条校验。名字的槽位互斥：**要么是一棵物理树，要么是一条定义**，不能既是又是：

| 命令 | 会拒绝什么（拒绝文案节选） |
| --- | --- |
| `view define` | 非法名 `invalid view name '...' (must be one safe path element)`；非 `lens_` 前缀 `invalid derived view name 'X' — derived (lens) views are named 'lens_<name>' so the definition file states its kind and family (try 'lens_X')`（这条守卫先判，所以无前缀的名字撞不到后面的名=基）；名=基 `derived view name must differ from its base`；名字已是物理树 `'X' already names a physical view db — pick another name`；原名是别名/fork `'X' is a pure alias — remove it first ...` / `'X' is a fork ...` |
| `view alias` | 非 `bias_` 前缀 `invalid alias name 'pub' — pure aliases are named 'bias_<alias>' … (try 'bias_pub')`（先判）；名=真实名 `alias name must differ from the real view name`；目标必须是**物理视图**：链式 `alias target 'R' is itself an alias (-> 'S') — chains are not supported`、派生 `... is a derived (virtual) view — aliases map onto a physical view only`、fork `... is a fork ...`；一个真实视图只能有一个别名 `real view 'R' is already governed by alias 'A' — ...` |
| `view fork` | 名=基 `fork name must differ from its base`；名字已有定义或物理树；基被治理 `base 'B' is governed by a definition (alias/derived/fork) — fork the physical base tree instead`；基没有树 ``no physical base tree for 'B' in ... — `fork` copies a physical view tree; create the base first ...``（同一条守卫，`has_physical` 按档回答：SQLite 找 `meta/<基>/<基>.db`、PG 查路由到的那个实例里的 schema、treedb 问引擎放置到哪个实例） |
| `view graft` / MCP `graft_view` | 目标必须是 fork（或显式 `--src`/MCP `src` 的基视图）`'X' is a base view — pass --src to name the view its entries come from`；不能自己接自己 `a view cannot graft from its own tree — pick another source`；空计划 `empty graft plan — one '<src>' or '<src>TAB<dst>' line per entry ...` |
| `view rm` | 没有定义 `no view definition 'X' in ...`；`--base` 另有四重守卫（[§14.8.3](#1483-删整个基视图：连字节一起回收：-·-grovefs-view-rm---base)） |

#### ③ 定义文件：三种形态，互斥

定义文件就是一个 `<name>.layout` 文本——v3 `nested` 默认落进其基视图自己的目录 `meta/<基>/<name>.layout`（`grouped` 收进 `meta/<基>/views/`；`flat` 才在顶层 `meta/views/<name>.layout`；PG 下是 `view_defs` 里的一行文本）。内容只允许下列三种形态之一，**不能混写**：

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

| 规则 | 细节与拒绝原文 |
| --- | --- |
| `base` 可出现在任意行 | 扫描整份文件，其余行才交给规则解析；重复出现 `line N: duplicate 'base' directive`，缺名字 `'base' needs a view name`，多写 `'base' takes exactly one view name`，非法名 `invalid base view name '...'` |
| 三者只能有一个 | ``definition has both `alias` and `fork` lines``、``... both `alias` and `base` lines``、``... both `fork` and `base` lines``、``view definition needs a `base <view>`, `alias <view>` or `fork <view>` line`` |
| 别名/fork 不带规则行 | `` `alias` definitions carry no rule lines (use `base` for a shaped view) ``；`` `fork` definitions carry no rule lines (a fork is an independent tree, not a lens) `` |
| 注释与空行 | `#` 开头整行注释、空行忽略；**行内 `#` 不是注释**（会被当作多余参数或路径字符） |
| MCP 的内联规则不接受 `base` | `define_derived_view` 的 `base` 是独立参数；规则文本里再写 `base` 会报 `line N: unknown layout verb 'base'`（一个定义只有一处基名来源） |

接枝计划是另一种文本格式，别和规则文件混用：一行一条 `<src>` 或 `<src>TAB<dst>`，只按**第一个 TAB** 切分（名字里可以有空格），空行与 `#` 注释忽略，`..` 直接拒，根本身不能接枝（详表见 [§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork)）。

#### ④ 每条命令落什么、什么时候生效

| 命令 | 写入什么 | 何时生效 |
| --- | --- | --- |
| `view create --view V` | `meta/V/V.db`（物理树，可带 `--manifest` 预铺骨架） | 立即可挂 |
| `view define --name lens_D --base B --rules F` | `meta/B/lens_D.layout`（`nested` 默认落基目录；`flat` `meta/views/lens_D.layout`；整副替换，不是增量）；重复定义会先提示 `already defined — replacing it` | 经 `meta-server`：已挂连接 ≤2s 热换形（免重挂）；不服务的直连读法下次打开生效 |
| `view fork --name X --base B [--empty]` | `meta/B/F/F.db`（`nested` 默认；`flat` `meta/F/F.db`——全量复制行，或 `--empty` 只有根行）+ 同目录 `meta/B/F/F.layout`（`nested`；`flat` `meta/F/F.layout`，内容 `fork B`）。先建树后写定义：写定义失败会回滚新树 | 新挂载；已挂载的 fork 不跟随基树变化 |
| `view graft --name F --map PLAN\|-`（MCP `graft_view`） | 只往 fork 自己的树（`nested` `meta/B/F/F.db`；`flat` `meta/F/F.db`）插行（整份计划一个事务）；不复制字节，`refs.db` 多记 holder | 新挂载 / 重挂可见；已挂载连接靠 TTL 收敛 |
| `view alias --name bias_A --real R [--retire bias_OLD]` | `meta/R/bias_A.layout`（`nested` 默认落真实视图目录；`flat` `meta/views/bias_A.layout`，内容 `alias R`）；`--retire` 先写新名再删旧名（零窗口） | 本地：下次解析；服务端：下次 `M_OPEN` |
| `view rm --name X` | 只删定义（`nested` `meta/<基>/X.layout`；`flat` `meta/views/X.layout`）；`X` 是 fork 时连同其树（`nested` `meta/<基>/X/X.db`；`flat` `meta/X/X.db`）删除并重建账本 | 新挂载立即拒绝；已挂载的 fork 保留已解析的名字直到重挂 |
| `view rm --name V --base` | 删 `meta/V/V.db` + 无其它持有者的字节（[§14.8.3](#1483-删整个基视图：连字节一起回收：-·-grovefs-view-rm---base)） | 立即 |
| `mount --layout F` | 不写任何文件；规则只活在这个挂载的内存里 | 本次挂载 |

**入口两处，一套实现**：`fork --empty` 与 `view graft` 连接 MCP 的 `fork_view`（`seed:false`）与 `graft_view`，落到同一套库函数（`grovefs::mcp::{fork_view_seeded, graft_view}`）——参数形态见本表，拒绝文案逐字节一致。CLI 侧 `--map -` 直接读 stdin，外部程序生成的计划可以整份管道喂进来；其余各行（`create`/`define`/`fork`/`alias`/`rm`/`export`/`import`）同样都是现有 CLI。

#### ⑤ 挂载时怎么解析：单跳、先定义后裸树

下列路径以 `flat` 形态书写；v3 `nested` 默认下同一份定义落基视图目录 `meta/<基>/X.layout`、fork 树落 `meta/<基>/X/X.db`——服务端按名**扫描整个 `meta/`** 命中两者，所以下面的判定逻辑与布局无关。

1. `meta/views/X.layout` 是 `alias R` → 换成真实视图 `R`；`R` 从此不能按真名新挂。
2. 是 `fork B` → 打开 `X` 自己的 `meta/X/X.db`；运行期不回查 `B`。
3. 是 `base B` + 规则 → 打开 `meta/B/B.db`，套只读透镜。
4. 没有 `X.layout` → `X` 自己就是基视图，直接打开 `meta/X/X.db`。
5. `meta/X/X.db` 不存在 → **直接拒绝**；挂载不会创建空树。

- **单跳**：别名不能再指向别名；有定义的名字不能当 fork 的基。
- **基必须是物理树**：`base` 指向派生/别名/fork 名时，`define` 可能成功（只给 `base tree missing` 提示），但挂载会因找不到 `meta/<base>/<base>.db` 被拒——先 `view create` 再 define，少一次排错。
- **派生不能套派生**：解析只做一层，`base` 是派生名时没有可打开的物理树。
- **本地 vs 服务端**：服务端扫描整个 `<meta-dir>/meta/`（nested 定义在基目录、flat 在 `meta/views/`），客户端 `--home` 同样扫 `<home>/meta/`；本地解析一次，服务端热生效 ≤2s。

#### ⑥ 能力矩阵（结构/内容两维的对仗版见 · [§10 四视图对照表](#四种视图：先分清「正本--滤镜--门牌--复印册」) · ）

| 形态 | 建/删/改名（结构） | 写内容字节 | 改「形状」 | 字节回收 |
| --- | --- | --- | --- | --- |
| BASE | ✓ | ✓ | —（它自己就是形状） | 摘名 + 账本归零才回收 |
| DERIVED | ✗ | ✗（`EROFS`） | 改 `.layout`（服务端热生效） | 从不参与 |
| ALIAS | ✓（写的就是真实树） | ✓ | ✗（形状固定为真实树） | 从不参与 |
| FORK | ✓（只改自己的 `F.db`） | ✗（`EROFS`） | ✓（整理自己的树；`graft` 装入子集） | 删定义/删名后按账本回收 |
| 客户端 `--layout` | 按底层视图的规则 | 按底层视图的规则 | ✓（只影响本次挂载） | 不参与 |

#### ⑦ 制作之前：探查 → 干跑 → 发布

1. **探查真实路径**：挂载基视图 `find`，或 MCP `list_view_tree`（不挂载、只读元数据）。不要照源机器目录猜——`import` 会把源目录整体放到 `/<目录名>` 下。
2. **干跑规则**：`preview_rules` 只验语法；`validate_definition` 把整副定义的全部治理守卫跑一遍（不写盘，拒绝文案与真实发布逐字节相同）。
3. **发布并验收**：`define` / `fork` + `graft` 之后新挂一次，`ls`/`find` 对照预期；改过的定义经 `meta-server` 在已挂连接上 ≤2s 热换形，无需重挂。

> **七个常见误判**：① 规则里写的是**基视图显示路径**，不是宿主机的文件路径；② **解析不校验源路径存在**，写错不报错、只是不出现；③ 派生挂载**只读**，写入去基名；④ `map`/`link` 的 `<dst>` 是**显示坐标**，不是源路径；⑤ 规则按**路径文本**匹配，不跟随源树改名——源条目改名后规则指空；⑥ 同一个 `<dst>` 只能被一条 `map`/`link` 使用；⑦ 规则路径**不能含空格**（按空白分词），名字含空格请改用 fork + 接枝计划（TAB 分隔）。

### 14.11 派生视图的四个指令： · hide · / · only · / · map · / · link · 详解

四个指令只做三件事：**剪**（`hide`）、**留**（`only`）、**搬**与**再给一个名字**（`map` / `link`）。它们只决定「看见什么、在哪儿看见」，不复制字节、不改源树结构、也不构成安全边界。四个入口（客户端 `--layout`、服务端派生视图、fork 上叠的 `--layout`、MCP 内联规则）共用同一副规则引擎（`src/layout.rs` 的 `LayoutRules` / `LayoutMeta`），语义完全一致。

| 指令 | 一行语义 | 源位 | 目标位 | 可写透镜下，写落在哪 |
| --- | --- | --- | --- | --- |
| `hide <src>` | 剪掉一棵子树 | 消失 | — | 看不见即不可写 |
| `only <src>` | 白名单，只留点名的子树 | 只留白名单 | — | 白名单外 `EPERM` |
| `map <src> <dst>` | 搬走：源位消失，目标位出现 | 消失 | 出现（父目录自动合成） | 落回源条目 |
| `link <src> <dst>` | 同一个源条目，两处显示 | 保留 | 再显示一遍 | 两处写的是同一条源行 |

#### ① 语法与解析：一行一条，按空白分词

```text
# 整行注释；空行忽略；动词必须小写
hide /photos/private
only /docs
only /photos/public
map /data/raw /team/raw
link /docs/2026 /latest
```

| 规则 | 说明 / 拒绝原文 |
| --- | --- |
| 一行一条 | 行首行尾空白忽略；`#` 开头整行注释；**行内 `#` 不是注释**（会变成多余参数或路径字符） |
| 空白分词 | 路径里**不能含空格**（含空格的名字无法用规则表达）；TAB 与连续空格等价 |
| 绝对路径 | 必须以 `/` 开头，否则 `path must start with '/': 'x'` |
| 禁止 `.`/`..` | `'.'/'..' not allowed in rule path: '/a/../b'`；规则不能越出视图根 |
| 规范化 | `//` 折叠、尾随 `/` 去掉；`/` 本身合法（`only /` 等于全显示） |
| 参数个数 | `hide`/`only` 恰一个路径；`map`/`link` 恰两个（否则 `'hide' takes exactly one path` / `'map' takes exactly two paths`） |
| 同路径 / 目标唯一 | `src` 与 `dst` 相同 → `'map': src and dst are the same (/x)`；同一个 `<dst>` 出现在两条规则里 → `destination '/x' used by two rules`（显示树必须无歧义） |
| 未知动词 | `line N: unknown layout verb 'bogus'`；`base` 不是规则动词（见 §14.10 ③） |
| 报错行号与存在性 | 多数错误带 `line N:`，但「不是绝对路径」「含 `.`/`..`」「缺路径」是**不带行号**的裸文案；解析阶段**不校验 `<src>` 存在性**——写错通常不报错、只是那块内容不出现 |
| 顺序无关 | 规则按集合语义生效；书写顺序不影响结果（唯一例外：同一 `dst` 的冲突在解析期就失败） |

#### ② 匹配模型：按路径分量，不是通配符

- **没有 glob / 正则 / 通配符**：`/a` 匹配 `/a` 本身与它的整棵子树（按路径分量判祖先），但不会匹配 `/ab`；要处理多个路径就写多行。
- **坐标有两套**：`hide`/`only` 只看**源坐标**（基视图里的绝对路径）；`map`/`link` 的 `<src>` 是源坐标、`<dst>` 是**显示坐标**（可以是别的规则搬出来的位置，也可以是纯合成目录下面）。
- **规则按路径文本匹配，不绑定 inode**：源树里把 `/a` 改名成 `/b`，写 `map /a ...` 的规则就指空（条目不再显示）；改名后要把规则一起改。
- **显示树 = 源树过滤 + 规则叶子 + 合成目录**：源子项要先通过过滤（`hide` 剪掉、`only` 白名单外、`map` 的源位被摘走）才渲染；规则叶子与合成目录先生成，再与源子项按名字去重（**规则优先**）。

```text
源坐标（基树）                        规则                                 显示树
/photos/private       ── hide /photos/private ──▶   （整棵不见）
/data/raw             ── map /data/raw /team/raw ─▶  /team/raw（/data/raw 消失，/team 合成）
/docs/2026            ── link /docs/2026 /latest ─▶  /docs/2026 与 /latest 两处（同一条目录项）
only /docs            ── 白名单 ──▶                 只留 /docs；/photos、/data 等一律不出现
```

#### ③ · hide · ：从显示树里剪掉一棵子树

- **语义**：该路径及其全部后代在显示树中消失，**源数据、字节、其它视图都不受影响**（写父目录即隐藏整棵子树，不需要逐条列子项）。
- **只过滤真实源条目**：纯合成目录不在源树里，`hide` 对它无效；要剪搬走后的子树必须写**源路径**。
- **与 `map`/`link` 同源路径**：规则叶子先生成、条目本身仍出现，但子树按源坐标被剪空——结果是一个空目录（实测 `hide /a` + `map /a /x/a` 显示空的 `/x/a`）。
- **典型用途**：屏蔽 `/photos/private`、隐藏大目录、给不同客户端裁剪同一棵树。

```bash
# 实测（基线：/a/1.txt、/a/sub/2.txt、/b/3.txt）
only /a
hide /a/sub
# 显示：/a  /a/1.txt        （hide 胜出，且只剪子树）
```

#### ④ · only · ：白名单，只显示点名的子树

- **语义**：只显示 `only` 点名的子树；**沿途祖先目录自动放行**（否则路径走不到），但祖先目录里白名单之外的同级条目仍然不可见。`only /` 等于全显示；多条 `only` 是并集。
- **只过滤源坐标**：`map`/`link` 的 `<dst>` 与合成父目录**不受 `only` 裁剪**（实测 `only /b` + `map /a /x/a` 仍显示 `/x/a` 整棵）；`link` 的源位也总保留（`only /a` + `link /a /c` 显示两处；想「只留一处」用 `map`）。
- **写语义**：可写透镜里白名单外（含仅放行的祖先）新建 `EPERM`，白名单内正常；但可写性按源路径判——`map`/`link` 搬进来的源子树即使不在 `only` 里也放行。
- **与 `hide`**：同路径时 `hide` 优先；`only` 只是「允许出现」，不放行被 `hide` 剪掉的东西。
- **典型用途**：客户端只暴露 `/docs`；服务端派生视图只发一个项目目录。

```bash
only /a/sub
# 显示：/a  /a/sub  /a/sub/2.txt   （/a 是放行的祖先；/a/1.txt 不在白名单，仍不显示）
```

#### ⑤ · map · ：搬走——源位消失，目标位出现

- **语义**：条目（连同整棵子树）从 `<src>` 消失、在 `<dst>` 出现；中间目录自动合成；**字节不复制、不新增引用**，搬的只是显示位置。
- **坐标**：`<src>` 写源坐标、`<dst>` 写显示坐标；搬走的子树内部还能再搬（二级 `map`）。
- **目标冲突**：`<dst>` 撞真实条目时**规则优先**、真实条目被遮蔽（实测 `map /a /b` 后 `/b` 显示 `/a` 的内容）；同一 `<dst>` 只能被一条规则使用，解析期就拒。
- **可写透镜下**：经 `<dst>` 的创建/删除/改名都翻译回源条目；`..` 留在透镜内（回到 `<dst>` 的父目录）；脚手架名被规则占用报 `EEXIST`、纯合成目录里不能建。改名陷阱：规则按路径文本匹配，源目录改名后规则就指空。

```text
map /docs/2026 /archive/2026   # /archive 自动合成；/docs/2026 原位置不再出现
map /docs/2025 /archive/2025   # 多行独立；每条 dst 必须不同
```

#### ⑥ · link · ：同一个源条目，两处显示

- **语义**：`<src>` 保留，同时在 `<dst>` 再显示一遍（目录也能 link，看到整棵子树）；两处指向**同一条源目录项**（同一 inode），不复制字节、不新增引用（`refs.db` 不变）。
- **与 `ln` 的真硬链接不同**：`ln` 会在元数据树里**新插一行**，删一处另一处还在；`link` 规则**不建行**，两处是同一行的两个显示位——**任一处删除/改名，另一处同步变化**。
- **目标冲突 / 不适合做隔离**：`<dst>` 撞真实条目时规则优先；两处同源、删一处等于两处都删——要「搬走」用 `map`，要独立树用 fork。
- **`..` 回到源父目录**：`link` 保留源身份（不改写名字/父目录），在 `<dst>` 里 `cd ..` 会落到**源父目录**——路径解析走真实坐标。
- **典型用途**：快速入口（`link /projects/2026 /latest`）、把同一目录挂到两个业务前缀下。

#### ⑦ 合成目录：规则凭空造出来的目录

- **谁生成 / 属性**：`map`/`link` 的 `<dst>` 路径上每一级不存在的父目录；虚拟 inode（从 `i64::MAX` 往下发，实测 `map /raw /archive/raw` 后 `/archive` 的 inode 是 `9223372036854775807`）、`0755`、`nlink 2`、`size 4096`、属主 = 挂载进程、时间 = 透镜创建时刻。
- **能列、能 cd、能 stat；不能改**：向纯合成目录创建、删/改名脚手架目录都 `EPERM`；虚拟父目录下未存在的名字 `ENOENT`。
- **名字被规则占用 / 能复用真实目录**：在规则已使用的显示名上创建/改名返回 `EEXIST`（否则新条目会被规则叶子遮住）；`<dst>` 的某级父目录在源树里真实存在且未被过滤时直接复用真实属性，不合成。
- **共享 meta-server 的失效边界**：合成目录下条目的失效推送按源路径广播，可能不命中透镜坐标；要强一致用 `--no-cache`（同 §14.5）。

#### ⑧ 写语义：可写透镜里，规则怎么翻译

先分清哪棵树：**服务端派生挂载一律 `EROFS`**，下面的 `EPERM`/`EEXIST`/`ENOENT` 不会出现；它们适用于**客户端 `--layout`** 叠在可写基视图（或可结构写的 fork）上的场景。

| 操作 | 结果 | 原因 |
| --- | --- | --- |
| 在白名单内 / 搬进来的子树里创建 | ✓ 落到源目录 | 源路径可写（`only` 内或 `map`/`link` 的源子树） |
| 在纯合成目录里创建 | `EPERM` | 没有源锚点，条目无处存放 |
| 创建/改名到规则已占用的显示名 | `EEXIST` | 新条目会被规则叶子遮住 |
| 在 `only` 的放行祖先里创建（白名单外） | `EPERM` | 新名字永远不会出现在用户看的地方 |
| 经 `map` 目标删除 / 改名 | ✓ 改源条目 | 显示坐标翻译回源坐标 |
| 删除/改名合成脚手架目录 | `EPERM` | 它随规则来去，没有源行 |
| 虚拟父目录下操作不存在的名字 | `ENOENT` | 规则背后没有这个条目 |

#### ⑨ 组合优先级与实测矩阵

**优先级速记**：① 规则叶子/合成目录先于同名源子项（`lookup` 顺序：规则叶子 → 合成目录 → 源子项）；② `hide` 先于 `only`；③ `map` 从源位摘走、`link` 不摘；④ 规则叶子本身不受 `hide`/`only` 影响，但它的子树按**源坐标**过滤；⑤ `<dst>` 冲突时规则优先、真实条目让位；⑥ 同名 `<dst>` 在解析期就拒。

| 规则组合 | 显示结果（基线：`/a/1.txt`、`/a/sub/2.txt`、`/b/3.txt`） | 说明 |
| --- | --- | --- |
| `only /a` + `hide /a/sub` | `/a` `/a/1.txt` | `hide` 先于 `only`，只剪子树 |
| `only /a/sub` | `/a` `/a/sub` `/a/sub/2.txt` | 祖先放行，兄弟条目不放行 |
| `map /a /x/a` + `hide /a/sub` | `/b` `/b/3.txt` `/x` `/x/a` `/x/a/1.txt` | `hide` 用源坐标，在搬走的子树里照样生效 |
| `map /a /x/a` + `hide /x/a/sub` | `/x/a/sub` `/x/a/sub/2.txt` 仍在 | `hide` 写 `dst` 坐标对搬走的子树无效 |
| `only /b` + `map /a /x/a` | `/b` `/b/3.txt` `/x` `/x/a` … | `map` 的 `dst` 不受 `only` 裁剪 |
| `hide /a` + `map /a /x/a` | `/x` `/x/a` | 叶子在、子树空（`hide` 与 `map` 各自生效） |
| `map /a /b`（`dst` 撞真实 `/b`） | `/b` `/b/1.txt` `/b/sub` `/b/sub/2.txt` | 规则优先，真实 `/b` 被遮蔽 |
| `link /a /b`（`dst` 撞真实 `/b`） | `/a` 整棵 + `/b` 整棵 | `dst` 规则优先，`src` 仍保留 |
| `only /a` + `link /a /c` | `/a` 整棵 + `/c` 整棵 | `link` 的源位不被 `only` 裁掉 |
| `map /a /x/a` + `map /a/sub /y` | `/x/a/1.txt` + `/y/2.txt` | 嵌套搬移：`src` 用源坐标，子项从搬走的父目录里消失 |
| `map /a /x/a` + `map /a/sub /x/a/sub2` | `/x/a/1.txt` + `/x/a/sub2/2.txt` | `dst` 可写在搬走的父目录内部 |
| `hide /a` + `link /a /b` | `/b`（空） | 叶子在、子树被 `hide` 剪空 |
| `only /` | 整棵树 | 全显示 |

#### ⑩ 排错清单：写了规则没效果，先查这八条

| 现象 | 最可能的原因 / 处理 |
| --- | --- |
| 规则完全没反应 | `<src>` 不是基视图的显示路径（先用 `list_view_tree`/`find` 查）；`import` 进来的树在 `/<目录名>` 前缀下；解析不校验存在性，所以不会报错 |
| `only` 之后目标目录还在 | 特性：`only` 只过滤源坐标，`map`/`link` 的 `dst` 与合成目录不受裁剪 |
| `hide` 对搬走的子树无效 | `hide` 必须写**源坐标**；写 `dst` 是空操作 |
| 以为只留一处，结果两处都在 | `link` 不摘源位；要搬走请用 `map` |
| 报错带 `line N:` | 按行号修；注意「不是绝对路径 / 含 `..` / 缺路径」三类不带行号 |
| 名字里有空格，规则写不出来 | 规则按空白分词，无法表达；改用 fork + 接枝计划（只按第一个 TAB 切分） |
| 改了定义，已挂载没变 | 本地 `--home` 挂载在挂载时解析一次，要重挂；经 `meta-server` 的挂载 ≤2s 热生效 |
| 在派生挂载里写文件报 `EROFS` | 设计如此：派生一律只读，写入回基视图；要可写形状用 `--layout`（本地）或 fork（结构） |

#### ⑪ 诚实边界：规则不是万能的

- **不是安全边界**：能挂基名的人绕过透镜就看到全树；隔离靠独立视图 + token/API key（[§11](#11-·-共享视图与权限模型-·-进阶)）。
- **不能凭空造内容 / 没有通配符**：每个渲染条目都来自基树条目（或合成目录），要「新树 + 挑选子集 + 改名」用 fork（`--empty`）+ 接枝（[§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork)），仍然零字节复制；多路径写多行、路径不能含空格、`.`/`..` 一律拒。
- **只做单层解析、不改源树**：派生不能当另一个派生的基、别名不能指向别名；四指令只影响显示，源树结构与字节分毫不动（可写透镜下的写操作除外，那是在改源条目）。

### 14.12 实操配方与最佳实践（可直接粘贴的完整帧与命令序列）

前面各节把“能做什么”讲全了；这一节按“一次真实接线”的顺序把最小可复制序列给齐——MCP 帧级示例、常用文件操作最佳实践、选型速查表。自底向上读到这里的读者，每段都应该能直接跑通。

> **两档口径先说在前面**：本节所有治理/运维命令字面相同，只换寻址旋钮——SQLite 用 `--meta-dir`，PG 换 `--meta-store postgres://…`；仅一处例外按档拒绝：就地 `gc --data-dir` 是 SQLite 独有形态；零拷贝 `import --source` 三档都能跑，但字节仍落执行机本地的 `--data-dir/blocks/`（§22.1）。

#### 配方一：手工当一次 MCP 客户端（看智能体实际说什么、收到什么）

`grovefs mcp` 在 stdio 上说**换行分隔的 JSON-RPC 2.0**：一行一帧，stdin 进、stdout 出。没有 MCP 客户端时，一个终端就能模拟智能体的完整链路（下面的帧与 `.build-bin/test_mcp.sh` 断言所用逐字节相同；`jq -c` 列已做缩排便于阅读）：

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

> **接线的两条约定：**① 给智能体配置只需一行：`"grovefs": {"command":"grovefs","args":["mcp","--meta-dir","/data/cluster"]}`，客户端作为子进程拉起，无注册/发现步骤；② 上了 `--require-api-key` 后，`apiKey` 放在 `initialize` 的 params 里（或运维导出 `GROVEFS_MCP_API_KEY` 预鉴权整个服务进程），未鉴权前的 `tools/list`/`tools/call` 回 `-32001`（拒因原文），`initialize`/`ping` 始终开放以便客户端完成握手出示 key。零依赖的 stdio 客户端参考实现随仓库分发在 `skills/grovefs-mcp/scripts/mcp_call.py`，全链路自检 `smoke.sh`。

#### MCP 使用最佳实践

- **固定节奏：探查 → 干跑 → 发布**：`list_view_tree` 拿真实显示路径（不要猜）→ `preview_rules` 验规则文本 → `validate_definition` 把整副定义的全部治理守卫跑一遍（不写盘，拒绝文案与真实发布逐字节相同）→ 最后才 `define_derived_view`。这样错规则永远不会落到生产名上。
- **读—改—写用 `get_view`**：改已发布透镜前先把 `definition` 原文读回再改，不要凭记忆重写（`define` 是整副替换不是增量）。
- **热生效看入口**：对活的 `meta-server` 改定义，已挂载客户端 ≤2s 自动换形免重挂；本地 `--home` 挂载只在挂载时解析一次，改完要重挂。
- **写永远去基名视图**：派生名挂载一律 EROFS（硬契约）；要“可组织的自定义形状”选 fork（结构可写、内容只读），要“全树可写的公开名”选 alias。
- **控制面 only 是特性不是缺陷**：MCP 不挂载、不碰字节；智能体需要读内容时走正常挂载链路，两者权限各自独立。

#### 配方二：核心功能的日常最佳实践

| 要做的操作 | 推荐做法 | 避免 / 原因 |
| --- | --- | --- |
| 改挂载点里的文件 | `vim`/`sed -i`/rsync 照常——rename/替换式写都走完整 POSIX 事务（unlink+create 同 key 新引用） | 无需特殊规避；硬链接数、引用计数在 rename 替换下保持正确（posix/edge 套件钉住） |
| 大文件批量写入 | 直接顺序写即可（不需手动切文件，块划分客户端自己完成）。要诚实的是「快」从哪里来：分块并行那两条阈值（读 ≥1MiB、写 ≥4MiB）是**单次后端调用**尺度的，而挂载上的调用尺寸由内核定——本机实测一条挂载 READ 恒为 128 KiB（`dd bs` 加到 4 MiB 也不变）、写回调 1 MiB，`io.remote.chunked` 始终为 0，所以挂载上的大文件走的是单请求路径，吞吐由内核 readahead 与 `--threads` 决定 | 别指望「把 `dd bs` 调到 ≥1MiB」能触发分片并发——那个尺寸进不了后端；阈值是内置常量，也不可调。真要让大文件读变快：多 data-server 条带（按偏移分配，挂载写也吃得到）、就近部署、改链路 |
| 存量目录纳管 | 首选 `grovefs import`（同盘硬链接零拷贝，重跑增量）；跨盘走拷贝。PG / treedb 后端也能直接跑（节点写进各自后端、字节仍硬链进本机 `--data-dir/blocks/`），条件是它跑在**持数据根的那台机**上；字节不在本机就走挂载点 rsync 灌入（§14.7），或本地 `import` 暂存后经 `view export`/`view --meta-store postgres://… import` 三步入库（§14.8.2） | 不要手拷进 `blocks/`：目录树不认识无 `data_ref` 的对象，且破坏桶布局 |
| 多人共享一棵树 | 都指**同一个 manager 部署**（roster 解析出同一 meta）+ 同一 `--view` 即开箱共享；职责分工用视图绑定/只读 key（`apikey create --for mount --view V [--ro]`） | 不要靠“各自建本地副本”同步——分叉正是中心权威要消除的 |
| 公开展示一个数据集 | 基视图承接写入，对外只发派生名/别名；公开名泄露用 `alias --retire` 原子轮换 | 透镜是显示层不是安全边界：硬隔离靠独立 view + token/key |
| 备份 | `blocks/` 用 `rsync -a -H`；SQLite 停写或 `.backup`/`VACUUM INTO`；PG 交给 `pg_dump`/流复制；按视图迁移用 `view export/import` + 另拷 `blocks/` | 勿在有写活动时裸拷 `.db`（WAL 不一致）；勿把 HA 的 `epoch` 随整目录拷给旧主 |
| 并发协调（多机防互踩） | 直接用 `flock`/`fcntl` advisory 锁，跨进程跨机经 meta-server 集中仲裁 | 不要依赖非合作应用（cp/dd）自带互斥——advisory 语义与 NFS 一致，需调用方主动加锁 |

#### 配方三：关键能力一表选型（进阶决策速查）

| 决策点 | A 档 | B 档 | 分界线 |
| --- | --- | --- | --- |
| 元数据后端 | SQLite（默认） | PostgreSQL `--meta-store` | 要数据库级 HA/PITR 或元数据**写并行**才上 PG（同台架实测 ~4.6k vs ~0.8–1.1k ops/s，差 4–6 倍）——见 [§22.1 大表](#22-·-命令速查-·-全员速查) |
| 准入门 | `--token` 共享口令 | `--require-api-key` 逐调用方 | 区分“是谁在访”、要审计、要单独踢人 → key；否则 token 足够 |
| 自定义形状 | 客户端 `--layout` 透镜 | 服务端 `view define` 派生 | 自家机器临时看看（可直写真实条目） vs 集中治理分发（只读） |
| 一致性 | 默认实时失效推送 | `--no-cache` 零缓存 | 默认推送已保证 A 写 B 见（freshness 套件 <500ms）；极端 writeback 竞争窗口要绝除才 strict |
| HA | async（RPO≈500ms） | `--sync-repl`（RPO=0） | 丢最后半秒不可接受才付同步 RTT 代价；防脑裂必须配 `--witness` 仲裁 |
| 数据分布 | 单 data 地址（roster 解析）/单 `--data-dir` | `manager define --data A,B` 逗号列表条带 / 多盘 | 要多节点**聚合容量**才条带；单链路无吞吐增益（§13.2 实测诚实） |

[← 上一章**§13 数据处理与 GC**](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶) · [下一章 →**§15 运维与验证**](#15-·-运维与验证：日志--监控--排障--回归-·-进阶)

## PART IV · 运维

日常看什么、出事往哪查、备份怎么恢复、凭证怎么轮换、改完怎么验收。

## 15 · 运维与验证：日志 / 监控 / 排障 / 回归 · 进阶

> **本章目标**知道四类日志在哪、`--stats` 怎么定位慢点、症状怎么路由到处置章节、回归怎么跑。**前置**§5/§6 已部署一套（或 §2 的本机最小集群）。**可跳过**只想查命令的读者直接看症状路由表 §15.4 与 §16.7。

### 15.1 挂载生命周期：卸载、后台进程与日志去向

```text
$Y umount --mountpoint /mnt/alice     # 卸载(后台挂载进程随之退出)
fusermount -u /mnt/alice              # 等价(前台挂载则 Ctrl-C 即卸载)
ps aux | grep grovefs                  # 查看在跑的 server / mount
```

> **挂载默认转后台**:`mount` 自我 re-exec 成独立会话进程,等挂载点在 `/proc/mounts` 真正生效才返回(脚本免 sleep 轮询),终端只打一行摘要(含 pid 与日志路径);后台进程输出追加进 `--log-file`(默认 `$TMPDIR/grovefs-mount-<挂载点>.log`,`--log-file /dev/null` 完全静音),`grovefs umount -m MP` 卸载并终止它。`--foreground` 保留传统终端附着式(systemd `Type=exec` unit、调试必备)。内核实现备注:session 仍走 `Session::notifier() + run()` 阻塞式,**不要**用 `spawn + BackgroundSession::join()` 当阻塞等待——`join()` 会立即卸载。

> **卸载不被在途 I/O 卡死(懒卸载兜底)**：后台挂载进程收到 SIGTERM/SIGINT(含 `grovefs umount`、**凭据被吊销时的自卸**)时,**直接走 `fusermount -u -z`(`MNT_DETACH` 懒卸载)并带 2 s 有界超时**,不先试普通 `fusermount -u`——因为 busy 挂载点上普通 `-u` 的 `umount(2)` 会**在内核里无限阻塞**(排水等请求 ⇄ 忙目录上的反向失效 ⇄ 新请求排队——吊销正好落在活流量上时就这么锁死了自己的拆卸)。若懒卸载也报错/超时,一个**独立 watchdog 每 500 ms 重试 `-u -z`、最多 30 次(≈15 s)**,逐次查 `/proc/mounts` 直到挂点消失。懒卸载不阻塞于 busy 引用,最后一个打开者走后内核中止残留请求,挂点终会落下;万一都不成功则继续提供服务(报错的可恢复,死端点不可)。效果:带流量吊销也能在 20 s 内干净自卸。

> **挂载客户端退出/断网后，服务端资源会自动释放**：一条挂载在 meta-server 侧登记为一个订阅会话，它把视图引擎（PG 后端 ≈ 写地板 + 读地板，默认 8 写 + 4 读连接）钉住不被空闲驱逐。三条退出路径的释放时效（四机实测）：**① 正常卸载 / 进程被 kill**：内核 FIN/RST 立刻送达，会话移除、连接线程退出，**秒级**释放；最后一条会话断开后引擎按 `--engine-idle-secs`（默认 300 s，本册部署示例用 8 s）被驱逐，PG 连接随之上交。**② 客户端断网/断电/挂起（无 FIN/RST 的半开连接）**：所有长连接（事件订阅、复用工作连接、data 池、主备 peer、控制面）均启用 **TCP keepalive（60 s 空闲后每 10 s 探测、连续 6 次失败即断连 ≈ 2 分钟检出）**，内核主动断开后阻塞中的读返回超时错误，走与①完全相同的清理链；实测双向 DROP 断网后 **151 s** 服务端连接、线程、订阅表、引擎全部释放，data-server 侧同步释放池连接。**③ 客户端自愈**：挂载进程本侧也靠 keepalive 检出死链，事件订阅线程自动退避重连，网络恢复后失效推送**毫秒级恢复收敛**（实测覆盖写 9 ms 可见）。版本边界：不带 keepalive 的二进制在路径②会无限期钉住引擎并泄漏线程/fd——客户端与服务端必须同版本，按 §5.4 模板升级。平台客户端（同级 `grovefs-client` 仓库，不自建 socket、复用同一连接层）：**macOS** 构建（`remote-only,fuse-bridge`）带完整本地 keepalive；**Windows WinFsp** 构建（`remote-only`，按设计不依赖 libc）本地不设探测，但半开连接的**服务端侧释放**由服务端 accept 上的 keepalive 保证，与客户端平台无关。

### 15.2 日志管理：四类日志、去向与采集命令

先搞清楚“日志在哪”，故障排查才能有的放矢。GroveFS 没有集中日志服务，但四类输出的去向都是确定的：

| 日志类 | 去向 | 怎么看 |
| --- | --- | --- |
| **后台挂载进程**(默认形态) | `--log-file`，缺省 `$TMPDIR/grovefs-mount-<挂载点>.log`（追加式）；`--log-file /dev/null` 完全静音 | `tail -f /tmp/grovefs-mount-mnt-alice.log`；挂载时终端只打一行摘要（含 pid 与日志路径） |
| **前台服务与挂载**(`--foreground`/systemd) | stderr，由 journald 收集 | `journalctl -u grove-meta-server -f`；等级由 `RUST_LOG` 控制（tracing 环境变量过滤，默认 `warn`，常规运维建议 `info`，unit 里加 `Environment=RUST_LOG=info`；`debug` 仅排障时短开，帧级量大） |
| **凭据调用审计**(谁在何时开了哪扇门) | 控制面库：`<meta-dir>/meta/_control/api_keys.db`；PG 后端 `grovefs_control.mcp_calls` | `grovefs apikey calls --limit 20`（挂载连接与治理调用同表，含被拒的及拒因） |
| **遥测报告**(opt-in) | 卸载/退出时 stderr；`--stats-file` 可加周期落盘 | 见 §15.3 |

日志关键字→处置的对照表在 [§16.1](#161-日常巡检与日志关键字)（每日巡检）与 [§16.7](#167-故障处理速查表)（故障速查）；两条最常用的：`access refused by the server … unmounting`（凭据被撤销，挂载干净自卸，属预期行为）与 `meta HA: promotion refused/deferred`（仲裁拒绝双主，正常）。

### 15.3 性能监控：用实测数据代替猜测

- **即时体检（opt-in 遥测）**：挂载时加 `--stats`，长驻采样加 `--stats-interval 60 --stats-file /var/log/grovefs-alice-stats.log`；运行中 `cat <挂载点>/.grove-stats` 即当前报告（仅开启时存在此控制节点）。报告按 `[op]`/`[io]`/`[meta]`/`[counters]` 四节分组，每行给出一个阶段的 `ops/p50/p90/p99/max/mean/total_s/bytes`（µs）；阶段命名即定位：`read.backend_total` 慢→数据面/网络，`meta.create` 慢→元数据库，`io.remote.pool_wait` 慢→连接池不够，`db.pg_ssi_retry` 高→PG 序列化冲突。完整字段清单与真实回显见 [§19](#19-·-鉴权--只读--性能机制-·-专家) 与 [USAGE.md §6.1](../USAGE.md)；端到端验收由 `.build-bin/test_stats.sh` 证明。
- **内核协商看得见**：每次挂载（无论是否 `--stats`）都会无条件打印 `grovefs FUSE caps granted: …`，逐位列出本机内核实际授予的能力位（`ASYNC_READ`/`BIG_WRITES`/`WRITEBACK`/`ATOMIC_O_TRUNC`/`READDIRPLUS`…）——新老内核行为差异先查这里，不会静默按最优假设跑。
- **系统层健康判断**：没有集中 metrics 接口（未实现，诚实标注）；判据是：进程 active + 端口在听 + `findmnt` 在挂 + 日志无新增异常行 + `df`（经 `statvfs` 聚合真实容量）无异常增长。
- **A/B 基准**：`.build-bin/` 下的 `bench.sh`/`bench_threads.sh`/`bench_striping.sh`/`bench_remote.sh`/`bench_locks.sh` 可复跑（同一套件也可用 `SKIP_BENCH=1 run_all.sh` 跳过）；调优方法论与实测地板见 [§21](#21-·-性能调优方法论-·-专家)。

### 15.4 出事了往哪查？（症状路由）

| 症状 | 第一步看 | 深入章节 |
| --- | --- | --- |
| 挂载命令直接报错挂不上 | 拒因原文（token/key/视图名/端口四类） | [§16.7](#167-故障处理速查表)；凭据类 [§14.9.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶) |
| 挂上了但看不到对方写的文件 | 两端日志有无 `invalidation listener stopped`；token 是否换过 | [§12](#12-·-跨客户端一致性-·-进阶)；极端竞争窗兼容方案 `--no-cache` |
| 慢（ls/读写） | `--stats` 定位到阶段，再看协商 caps | §15.3；调优路线 [§21](#21-·-性能调优方法论-·-专家) |
| 服务重启后客户端断连/卡住 | 有故障转移列表则自切；否则重挂即可恢复 | [§16.3](#163-恢复与节点修复三流程) 三流程；[§18](#18-·-高可用：meta-server-主备与-fencing-·-专家) |
| 磁盘没长但对象目录变大 | 跨视图账本高估（out-of-band 删库） | [§13.3](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶)：`refs --meta-dir D rebuild`；PG 档加 `--meta-store postgres://…` 跑同一条（按存活树重算 `grovefs_refs.holders`） |
| 改完代码/配置要验收 | `run_all.sh` 全板 GREEN | §15.5；维护变更后回归 [§16.8](#168-容量与回收的实话--变更后回归) |

### 15.5 回归验证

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

`build` 段门控的不只是编译:`cargo clippy … -- -D warnings` 按 **feature 面全跑一遍** —— 默认面(`native,web`)走 `--all-targets`(lib + 二进制 + 全部集成测试),`native`、`native,web`、`remote-only`、`remote-only,fuse-bridge` 四面走 `--lib`(那几面的集成测试是原生专用、根本链不动,属已知接缝而不是 lint 结论),`treedb` 面在 `FEATURES_TREEDB=1` 时同样走 `--all-targets`。**只跑一个面不够**:一个 feature 面究竟编译哪些代码是随面变化的,只在二进制面或只在客户端面炸的 lint 从另一个面看完全隐形;没编 `treedb` 的板子也不会为一个从未构建的依赖报红。

#### 两引擎完备性矩阵：同一串治理序列，两个后端各跑一遍

`bash .bneck/engine_matrix.sh` 把**同一串治理命令**分别在 SQLite / PostgreSQL 上执行，**20 项能力**并排成一张表：**OK**=这一档能用，**REFUSED**=这一档设计上不支持（引拒绝原文），**ERROR**=缺口。`gc` 占两行——`--data-dir` 的就地形态与 `--data-servers` 的远程形态——因为前者天然只能落在 SQLite，后者两档都走同一张表；`du` 也占两行：能测量，与“名字根本不存在时怎么回答”。这是**无 FUSE** 的纯治理序列，所以 `graft` 的源是一份手写 seed dump（`data_ref` 为空，只量树搬运），字节与账本那条路归 `forksrv`/`xfer`。跑完再核对两个存储是否真的空了——`rmbase` 是表里的一行而不是收尾细节，删不掉的引擎、跑完漏 schema 的套件都算缺口，要在这张表里现形。最近一次：20 行全部 OK/REFUSED，**无 ERROR**，`TEARDOWN CLEAN`（sqlite 树文件 0、pg schema 与账本回到**基线**——库是共用的，所以量的是“没多出来”）。

> **这张表回答“能不能跑”，不回答“怎么写”**：同一件事在两档的命令形态、以及“只有一档能做”的 2 处，见 [§22.1 大表](#22-·-命令速查-·-全员速查)；为什么选某一档见 [§4.1](#4-·-生产拓扑：中心存储--多客户机-lan-挂载-·-入门)。

| 能力 | SQLite | PostgreSQL |
| --- | --- | --- |
| `view create`（建基树） | OK | OK |
| `view define`（服务端派生透镜） | OK | OK |
| `view alias`（纯别名） | OK | OK |
| `view fork`（独立元数据树） | OK | OK |
| `view list`（定义 + 裸基视图） | OK | OK |
| `view export`（元数据 dump） | OK | OK |
| `view import`（dump → 树） | OK | OK |
| `view import --as-fork`（dump → fork） | OK | OK |
| `view import`（手写 seed dump） | OK | OK |
| `grovefs import`（目录→视图，零拷贝） | OK | OK |
| `view graft`（挑选子树接到另一棵树） | OK | OK |
| `refs rebuild`（跨视图账本重算） | OK | OK |
| `gc --data-dir …`（就地扫本机 `blocks/`） | OK | REFUSED |
| `gc --data-servers …`（经 data-server 枚举孤儿，含 `--apply`） | OK | OK |
| `du`（字节总量：树来自后端、字节问 data-server） | OK | OK |
| `du --view <不存在的名字>`（no-tree 守卫） | REFUSED | REFUSED |
| `apikey list`（凭据登记册） | OK | OK |
| `apikey calls`（MCP 调用审计） | OK | OK |
| 原生 HA（`--role standby`） | OK | REFUSED |
| `view rm --base`（连字节一起拆树） | OK | OK |

`apikey`/`audit` 两行的“OK”是**同两条命令、两个落点**：SQLite 写 `<meta-dir>/meta/_control/api_keys.db`，PG 写 `grovefs_control` schema；`du`/`dumiss` 的树也分别来自这两处（字节统一向 data-server 问）。

剩下的 REFUSED 分成两种形状，都是**设计边界**而非缺口，每条都有“为什么”和替代做法（§13.3 逐行写全）：**跑在本地数据根上的运维面**（`gc --data-dir` 就地扫页文件）天然依赖“树与字节同机”，PG 部署的字节归 data-server 所有，对应形态是远程 `gc --data-servers`（两档均 OK）；**后端专属的运维面**是原生 HA（SQLite 文件快照转发）。目录零拷贝入库 `grovefs import` 不在拒绝之列（矩阵里两档均 OK）：它要的是“跑在持数据根的那台机上”，而不是“必须是 SQLite”——节点写进各自后端，字节仍硬链进本机 `--data-dir/blocks/`；字节不在本机时走挂载点 `rsync` 或“本地 `import` → `view export` → `view import`”三步（§14.7/§14.8.2）。两档共同拥有的是**控制面 + 树 + 账本 + 基视图拆除 + fork/graft + export/import/`--as-fork` + 目录零拷贝入库 + 远程 gc + du + apikey/审计**，也就是一个元数据引擎至少要有的那一部分（`forksrv`/`xfer`/`gcremote` 三份 e2e 逐档断言）。跨机专项另有 `.bneck/pg_view_teardown.sh`（PG 事务性删除与账本双向修复，44 pass）。

> **`du` 对“名字不存在”的回答，两档同一句拒绝文案**：不存在的视图名被显式拒绝、不与“真的空视图”混淆（矩阵 `dumiss` 行钉住），并且都在**一个键也不写**的前提下得出：``error: no tree for view 'mxnone' in <store> — `grovefs view create --view mxnone` makes one, and `grovefs view list` shows the names that exist``。测量工具不能把“拼错的名字”报成“空”。

#### 各专项套件证明什么

全板 47 个门控阶段（build + unit + 45 套件；`bench` 仅参考不门控）；其中实验性后端占六段 —— `treedb` 是形状自检 76 条（离线接入面拒绝、实例注册表落点、`fork` 的建树／挂载／内容门／删除，外加 `rmdir` 的三臂：空目录删得掉、非空目录拒 `ENOTEMPTY`、整树随 `rm -r` 一起走），`treedb_balance` 是双实例放置与负载均衡 52 条，`govcheck_treedb` 是治理动词逐格重放 21 条，`govtime_treedb` 是治理时钟窗口 3 条 + 2 条如实 SKIP，`locks_treedb` 是记录锁逐格拒绝 6 条 + 9 条如实 SKIP，`treedbmatrix` 把 `posix`+`e2e` 的断言矩阵在 `--meta-store treedb://` 上逐标签重放 51 条（= 51 OK + 0 SKIP + 0 FAIL，硬链接在这个后端成真 —— 引擎 v0.5.0 起 `Op::Link`，接入侧 `link_node` 已透传，故**按实测三元组** `pass=51 fail=0 skip=0` 门控，三元组一动即红真跑需 `FEATURES_TREEDB=1`），六段在默认构建整段 SELF-SKIP；下面这十五个专项套件各自钉住一类契约（点开看断言明细）。

**断言明细：透镜 83 / fork 76 / viewrm 42 / gc 42 / migrate 74 / import 38 / mcp 78 / apikey 61 / mountkey 76 / web 201 / config 37 / pg 77 / control 16 / bwlimit 17 / client 60**

`layout` 套件显示透镜 e2e 83 断言(hide/only/map/link+直通写删+脚手架守卫+服务端派生视图含派生挂载只读〔远程/本地〕+纯别名〔全树可写/真实名拒挂·远程与本地·链与派生目标守卫·删别名恢复基名可挂·原子轮换 `--retire` 零窗口〕,见 [§14.5/§14.6/§14.8](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶));`fork` 套件独立元数据树 e2e 76 断言(创建/守卫/`--empty` 空种子 + `view graft` 接枝〔stdin 计划·改名·目录子树·同名整批拒绝·`--skip-existing`〕/裸基视图列出/`apikey list --view` 过滤/本地与 `meta-server` 双路径挂载〔结构写放行、内容 `EROFS`、截断拒绝〕/删除隔离与账本/`view rm` 删树重建账本,见 [§14.8.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶));`viewrm` 套件整基视图删除 e2e 42 断言(四重守卫/共享字节删失/最后命名者死才释放/分家根 `--data-dir`/删后重挂空树,见 [§14.8.3](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶));`gc` 套件离线孤儿对象审计/回收 e2e 42 断言(干净库只扫描/out-of-band 删树的页先计为账本持有不删/`refs rebuild` 后转孤儿/年龄门保住新页/`--older-than 0 --apply` 真的 unlink/bucket 布局外的散文件只报告不删/本库活挂载拒 `--apply` 而他库同名视图不拦/零交集 `--data-dir` 拒删与 `--force` 只越过该门/PG 与非法时长拒/`--json` 字段形状,见 [§16.8](#168-容量与回收的实话--变更后回归));`bwlimit` 套件内容带宽整形 e2e 17 断言(`--bw-read 8M` 下 24MiB 顺序读/写被钉在 ≥1.4s 下限而同一视图的不限速挂载显著更快/限速后字节逐字节完好/`GROVEFS_BW_READ` env 回退/`--bw-read 0`=不限/非法速率解析即拒/只读挂载上 `--bw-write` 空转,见 [§19](#19-·-鉴权--只读--性能机制-·-专家));`migrate` 套件元数据迁移 e2e 74 断言(`view export` 宿主无关 JSONL〔无绝对路径/主机名/blocks 路径〕/跨绝对路径导入后 id·inode·硬链接·mode·属主·符号链接保真/账本重建/原子替换〔失败不伤旧树〕/`--as-fork` 恢复 fork 语义并共享字节/多基视图独立,见 [§14.8.2](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶));`import` 套件零拷贝导入 e2e 38 断言(硬链接直通/mtime 保真/GC 不伤源/增量重跑/派生视图组合〔只读〕,见 §14.7);`mcp` 套件智能体治理接口 e2e 78 断言(握手/工具发现(含 instructions 点名十工具)/内联规则定制数据列表/路径探查与形状预览/发布前干跑校验〔治理守卫全跑·不写盘〕/别名无空轮换/`fork_view` 建独立树/空 fork `seed:false` + `graft_view` 接枝改名/接枝守卫面 11 条拒绝原文（自接·空计划·`..`·根路径·基视图缺 `src`·目标/源为派生或别名·无名树·非法名·重名回滚·`skip_existing` 跳过）/资源面 `grovefs://guide`·`grovefs://views`·单视图 definition 与带 `?path/&depth/&max=` 的树下钻（与工具回包逐字节相同）/两副提示剧本/角色感知补全/工具 annotations 与 outputSchema/协议版本协商与缺参、错名自纠文案/与 CLI 逐字节同文案/通知不作答与非法帧恢复,见 [§14.9](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶));`apikey` 套件 MCP 接口 API key 认证与调用审计 e2e 61 断言(铸造/列表/盘上无明文但有 `sbx1` 信封与 0600 `store.key`/`secret` 读回逐字节等于 `create` 打印·未知 id 拒·rotate 后跟随新 secret/无 key 拒·错 secret 拒·对 key 放行/调用归属/撤销即失效且行保留/短 id 前缀撤销/env 预鉴权/`list --view` 过滤/默认不设门回归/`set-ro` 原地 ro↔rw 翻转·翻转后仍鉴权·未知 id 报错/短格式 16+32 hex·长格式 key 照样鉴上·`rotate` 保 id 换 secret 且旧 secret 立即拒·`list --label·--owner·--scope` 过滤/`create --note·--ttl` 回显备注与服务端算出的期限·`list` 随行带出两者·key 列是**入库的**头尾指纹而非 secret（明文不落盘，指纹本身入库，读取时不反推）·`list --note` 子串过滤且不误伤/`update` 只改备注与期限两笔台账（清空备注、`--ttl never` 撤期限、两个 flag 都不给直接拒）/过期限的 key 列成 `EXPIRED` 且在任何门上都不再鉴上·给一个新的 `--ttl` 是同一把 key 的复活路径·`update` 拒绝 revoked id,见 [§14.9.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶));`web` 套件网页管理台 e2e 201 断言(安装期 `--admin-user`+`--admin-password-file` 仅在账号表为空时播第一任管理员、缺一面或空口令文件均拒启动且端口未开/网关**启动前**就拒（无 `--control-server`、无凭据、凭据无效、可路由地址不带 `--allow-insecure-http`）与 `--session-ttl 0` 拒绝/SPA 与安全头、无匿名能力/两种错登录回复逐字节相同/CSRF·Origin·op 白名单（`gc.scan`·`gc.apply`·`refs.rebuild`·`view.rm_base`·`fork.graft` 不过路由、`login` 不是可路由 op）/headless 建号与授权、口令太短与等于账号名均拒、`api_keys`/`refs`/`web_accounts` 三个控制面库不得被任何枚举器当成视图/被授权账号**走页面路径**管得住自己的基视图与 family（fork 在 `view.stats` 的 family 里只出现一次）且只给自己的视图铸 key、经页面路由 `apikey.rotate` 轮换自己 key 的 secret（id 不变、新明文只在回包与**属主可开的密文副本**里、库中两个明文都搜不到）而跨账号拒旋、部署级动词被拒/撤权**下一个调用**即失效/审计以 `account@ip` 到人/两条路由的 export·import 往返/disable 与最后一位管理员守卫/登录限速按客户端 IP：第 6 次即使口令对也 429 并带 `retryAfter`/同一个安装 flag 重启既不二次播种也不锁死自己，而换一个 `--admin-user` 则拒绝启动且不开治理口/钉住连接的两臂形状（默认臂对治理口至少留 1 条活连接、`GROVEFS_GATEWAY_CTL_PIN=0` 臂留 0 条，而两臂对同一个 op 的回答逐字节相同） / `store.info` 带出 `pgInstances` 键（SQLite 档 null、多实例档为实例账本：名字+放置数+控制面标记）与 `backendLayout`（总览页的锚点标签随后端改称）/下发 bundle 实含跨页跳转串（key↔视图、审计↔实体）两档词典,见 [§14.9.3](#1493-浏览器里管视图与密钥、给账号划基视图：网页管理台-·-grovefs-web-·-));`mountkey` 套件可撤销挂载凭据 e2e 76 断言(scope 铸造与 typo 拒绝/六类拒因入协议/准入与 env 回退(argv 不泄密)/连接审计到具体 key 与视图/scope 双向隔离/撤销封停活挂载且无脏 endpoint/其他 key 不受波及/token 与 key 双门 AND/数据面独立门/故障转移携带凭据/不设门默认路径无回归/视图绑定 key 跨视图拒挂与审计归属/只读 key 服务端强制写拒/`set-ro` 在同一活挂载 rw→ro 拒写·ro→rw 放行·免重连免重挂·revoked 不回活,见 [§14.9.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶) 与 [§19](#19-·-鉴权--只读--性能机制-·-专家));`config` 套件命令瘦身 e2e 37 断言(自动加载的 `KEY=VALUE` 配置文件与 env 回退:flag > env > 文件 > 默认值优先级链(GROVEFS_HOME / GROVEFS_MANAGER / GROVEFS_ROSTER_KEY_FILE / GROVEFS_DEPLOYMENT / GROVEFS_TOKEN / GROVEFS_META_DIR)/解析边界(注释·`export` 前缀·引号值·非 `GROVEFS_*` 键警告后忽略·坏行定位警告·读不到的显式 `$GROVEFS_CONFIG` 不致命)/一台命令行不带任何坐标、纯由文件驱动的带 token 门真实 FUSE 挂载,见 §2);`pg` 套件 PostgreSQL 后端 e2e 77 断言（单视图 CRUD/rename/hardlink/跨客户端收敛之外，第 8 节钉住多实例注册表与切换机制：启动横幅报两实例、自动放置落 main、`--pg-instance team` 落 team 库、跨实例挂载经**同一** meta-server 读写、rm 后 schema 与放置行同清、未知实例名拒绝；`view move` 四步实测——main→team 切换且源 schema 消失、already-lives 拒绝并点名状态、搬回成功、`--keep-source` 残留 schema=1、rollback 复用副本只切行、搬家后挂载写读全通；末尾一段用 `view rm --base` 把本次建的树拆掉并断言 schema 与账本都归零；第 10 节 18 条钉后端隔离守卫：无 env 时 PG 运行既不读也不写本地 `store.key`（show-once、库里无副本）、跨节点同一 env 材料可读回且始终不落 `store.key` 文件、无 env 的 `secret` 拒绝只点名 env、换 env 报材料分歧而不再指 SQLite 目录、`rotate` re-wrap）——若主机上无可达 PG 则自动 SKIP、不拉低 GREEN;`control` 套件控制面统一 e2e 16 断言(`view define`/`alias` 落 `grovefs_control.view_defs` 且本地无 `.layout`/`apikey` 落 `grovefs_control.api_keys` 且本地无 `api_keys.db`/PG meta-server 经 `M_OPEN` 从 PG 解析派生透镜挂载/PG 里 redefine 后新挂载热换形/PG 铸 key 门控挂载〔无 key 拒、带 key 过〕——同样无 PG 自动 SKIP);`client` 套件平台客户端 e2e 60 断言(同级 `grovefs-client` 仓库的预编译 `grovefs-mac` 挂本内核 `meta-server`+`data-server`:SQLite 档挂载读写·字节落在 data-server 而非客户端主机·getattr 尺寸·内核挂载读回客户端写入(同树两客户端)、**多兆对象上过板**——由内核挂载先种一枚 8 MiB、客户端挂载**冷读**回来（整文件 md5·2 MiB 应用块·跨 MiB 边界的非对齐窗口·getattr 报 8388608；本套件以前景象只有几字节，大对象在这枚发布产物里从未被验证过），并如实记下这条尺度边界：挂载递给后端的请求尺寸由内核定（本机实测读 128 KiB、写回调 1 MiB），所以这些读走的仍是单请求路径，分片路径由 `tests/remote_roundtrip.rs` 门住（口径见 [§21](#21-·-性能调优方法论-·-专家)）、未知视图按 explicit-view 文案拒挂、`--token` 门无 key 拒挂带 key 放行、`--data-access-key`（DAC）门的两段式反证：当代客户端从 `M_OPEN` 拿到能力回放、内容仍落在设闸的 data-server，**同一枚二进制**在未设闸的配对上照样挂得上（这条功能基线是下一半的前提——没有它，“设闸配对拒了它”什么也证明不了，一个古老到本就无法对话当代内核的客户端会被读成“闸门生效”直到永远），而按内容探针当场选出的旧代客户端（`dist/` 历史里第一枚不含 `view-definition tail` 的构建，不靠时间戳不靠文件名）在设闸配对上被 data-server 拒挂、挂不上时拒因必点名 Data-Access Capability、PG 档同一串命令再跑一遍并显式 `view rm --base` 收树;其中 H 段 16 条钉 `--manager` 挂载引导:命令行里一个坐标都不给只给 manager 地址就挂上、bootstrap 行点名问的是哪个 manager 并打印 roster 解析出的两个坐标、写读回环且字节落在 roster 那台 data-server、与显式坐标同时给按冲突拒、缺 `--roster-key-file` 拒挂并点名该 flag、验不过签的 roster 拒挂、key 形态不对在**问 manager 之前**就拒、manager 不可达时拒因里带上它的地址、`GROVEFS_MANAGER`/`GROVEFS_ROSTER_KEY_FILE` 无 flag 兜底、**多成员 data roster 客户端拒挂而同一份 roster 内核 `grovefs mount` 挂得上**(客户端 `remote-only` 链不到条带后端,替它挑一个成员等于换一个布局);无同级检出/无二进制/无 `fusermount` 自动 SKIP,PG 臂无 PG 自动跳过,被测二进制没有 `--manager` 这个 flag 时 H 段整段 SELF-SKIP,同级检出里找不到早于 DAC 的 `dist/` 构建（或那枚构建连未设闸的配对也挂不上）时该半段反证如实报 SKIP 而不是当成通过)。

[← 上一章**§14 定制与显示**](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶) · [下一章 →**§16 维护手册**](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶)

## 16 · 维护手册：巡检 / 备份恢复 / 升级 / 凭证轮换 / 故障处理 · 进阶

> **本章目标**每天 30 秒巡检、知道该备份什么、出事按三流程恢复、换二进制/轮换凭证/加新树、症状→动作速查。**前置**§5/§6 已部署一套（或 §2 的本机最小集群）。**可跳过**想抄命令去 §6.6；要完整判据与边界看这里。

这一章按“想做什么 → 照哪一小节”组织：每天例行看什么在 14.1，备哪些东西在 14.2，出事怎么恢复在 14.3，换二进制在 14.4，收/换凭据在 14.5，加一棵新树在 14.6，症状→动作在 14.7，改完怎么验收在 14.8。

> **和 §6.6 的分工**：[§6.6](#6-·-六个场景：照着抄即可-·-入门) 是跟着 §5/§6 那套三机拓扑（`/data` + `/mnt/da`）走的**可粘贴命令版**；本章是同一批操作的**完整判据与边界说明**，命令里的路径按你的部署替换即可。想抄命令去 §6.6，想知道“这样算不算健康、丢了会怎样”看这里。

### 16.1 日常巡检与日志关键字

**每天 30 秒一轮**（存储机 + 每台客户端各跑一遍；路径端口按你的部署替换）：

```bash
systemctl is-active grove-data-server grove-meta-server     # 客户端改查 grove-mount@<视图>
findmnt -t fuse | grep grovefs                              # 挂点在位，且没有 ro（除非本就该只读）
ss -lntp | grep -E '50100|50110'                            # 两个端口都在听
du -sh /data/cluster/blocks; df -h /data/cluster             # 每周同一天记一行，看斜率；判据见下
journalctl -u grove-meta-server --since yesterday | grep -E 'meta HA|sync-repl|fenced|promotion'
grovefs apikey --meta-dir /data/cluster list                  # 仅在开了 --require-api-key 时：last_used 是否在动、有无意外 revoked
```

- 四个“在位”同时成立才算健康：**进程 active + 端口在听 + 挂点在位 + 上表关键字无新增异常行**（无集中 metrics 接口，未实现，别去找）。
- 日志等级：`RUST_LOG` 控制 tracing 过滤（默认 `warn`），常规运维建议 `info`（unit 里加 `Environment=RUST_LOG=info`）。
- 输出落处：后台挂载（默认形态）打 `--log-file` 或 `$TMPDIR/grovefs-mount-<挂载点>.log`；只有前台挂载（`--foreground`／systemd 单元）才进终端或 journal——在 journal 里搜不到挂载日志，先确认它是不是后台形态。
- 容量怎么判（把上面的 `du` 变成可比数字，三条）：

  - **记斜率而不是记大小**：每周同一天追一行带日期的读数，增长斜率对不上业务增量才叫异常；“比预期大”本身不是判据。

    ```bash
echo "$(date +%F) $(du -sh /data/cluster/blocks | cut -f1)" >> /var/log/grovefs_capacity.log
```

  - **除一遍逻辑量**：`blocks/` 是物理字节，挂载里看到的是逻辑字节，两者同量级才是正常（逻辑量从挂载点求，元数据本身就是权威的）：

    ```bash
find /mnt/da -type f -printf '%s\n' | awk '{t+=$1} END{printf "logical %.2f GiB\n", t/1073741824}'
```

  - **比值 > 1 只有两个成因**：该删的没删（去视图里确认文件真 unlink 了），或 import/fork 的共享字节还被别的视图持着（`grovefs view --meta-dir D list` 看还有谁在引用，归零才物理回收，§13.3）。**最常见的第三种其实是事故**：绕过挂载直接 `rm meta/<view>/<view>.db` 不会触发后端删除，对象会永远留在 `blocks/` 里（离线审计/回收用 `grovefs gc`，[§16.8](#168-容量与回收的实话--变更后回归)）。

- 只想看某台机在用什么：`grovefs apikey --meta-dir D calls --limit 20` 直接回读归属到 key 的挂载连接与治理调用。

| 日志关键字(源码 eprintln 为准) | 含义 | 处置 |
| --- | --- | --- |
| `meta sync-repl: ... degraded to async for this op` | 备不可达/ACK 超时,该笔写 RPO 回落 ~500ms(诚实降级,不谎报 0) | 查备机/网络;持续出现则修备或接受 async RPO |
| `meta HA: promoted to primary at epoch N` | standby 提升成功 | 确认旧主已停/将降级,事后排查主失联原因 |
| `meta HA: peer HOST is not answering heartbeats (原因); replication is idle from here on …` | async 复制的 tick 联系不上备机:`connect failed: …` 是连不上(被 kill/端口没监听),`the connection stayed open and said nothing for 2s` 是连上了却毫不回话(分区/半开);复制自此停摆,本机若被提升会丢掉最后一次快照之后的全部数据 | 查备机存活与网络;同一原因每 20s 复述一次,对端回话即止(计数见 `ha peer heartbeat failures`) |
| `meta HA: demoted to standby (peer epoch N / a quorum ... holds ...)` | 对端/仲裁持更高 epoch,自降级 | 正常收敛;双侧频发则查网络抖动 |
| `meta HA: cannot form lease quorum ... fail-safe self-demote` | witness 多数派不可达超宽限(3s),**写冻结**(fail-safe) | 预期保护非故障:恢复仲裁可达即自动解冻 |
| `meta HA: promotion refused/deferred` | 提升被否(对端持更高 token 或前任租约尚活) | 正常:绝不双主;两半都拒升则查 witness 多数派 |
| `invalidation listener stopped: token rejected` | 客户端失效推送通道被 token 拒(中心 token 换了) | 用新 token 重启对应 grove-mount@ 实例 |

#### 只读快查（记不住命令时用）

- 存储机 `is-active` 双绿、客户端 unit active → 服务没死。
- `findmnt` 无行 → 根本没挂上（或有死挂载残留，见 14.7 第一行）。
- journal 里 `promoted`/`demoted` 偶发是收敛，频发是网络抖动；出现 `fail-safe` 且写全 `EROFS` 是仲裁不可达，不是元数据坏了。

### 16.2 备份什么

| 件 | 位置 | 方式 |
| --- | --- | --- |
| 数据对象 | `<中心>/blocks/` | 普通目录,`rsync -a`/文件系统快照直接备;用过 `grovefs import`(§14.7)后部分对象是与源目录共享的硬链接——`rsync -a -H`/`cp -a` 保留链接免内容翻倍,源目录也应进同一备份 |
| 权威视图 | `<meta-dir>/meta/<view>/<view>.db`(含 WAL)；PG 落 `grovefs_v_<hex>` schema（多实例部署逐实例各落一些，放置分布查 `grovefs_control.view_placement`，[§24.6](#246-多实例运维：巡检--备份--回收)） | **勿在有写活动时裸拷**;流程见 14.3；PG 下树在库里，随逐实例 `pg_dump` 走（多实例每实例一份，见 16.3 与 [§24.6](#246-多实例运维：巡检--备份--回收)） |
| 视图定义(派生/别名/fork) | SQLite:`nested` 默认嵌在基目录 `<meta-dir>/meta/<基>/*.layout`（`flat` 才在 `<meta-dir>/meta/views/*.layout`）;PG:`grovefs_control.view_defs` | SQLite:普通文本文件,随整个 `meta/`（含控制面目录 `meta/_control/`）一起拷(HA 备机也需手工同步,见 §14.6/§14.8);PG:随库复制/入 dump,无手工同步 |
| token | `/etc/grovefs/grovefs.env` | 单独加密保存(丢失 = 所有客户端挂不上) |
| API key 注册表与审计 | SQLite:`<meta-dir>/meta/_control/api_keys.db`(含 `-wal`；用过 `apikey create` 才存在)/ PG:`grovefs_control.api_keys`+`mcp_calls` | SQLite 随 `meta/` 一起**冷拷**(先停写)。开了 `--require-api-key` 时它是准入的唯一依据——丢了 = 一切 key 鉴不上、历史审计断档。**切勿单独删除 `-wal`**(会连带删掉尚未 checkpoint 的 key 行与审计行)；PG 模式下它在 `grovefs_control` 里,随 `pg_dump` 走,无独立文件要备 |

#### 停机冷拷五步（SQLite 部署，唯一无损默认路径）

1. 停写：客户端先 `umount`（否则页缓存里还有未落盘的写），再 `systemctl stop grove-meta-server`。

   ```bash
sudo systemctl stop grove-meta-server
```

2. 整颗元数据根拷走（`meta/` 一起走：`<view>/<view>.db`+WAL、`_control/` 下各库+WAL（WAL/SHM 与 .db 同拷或先停机 checkpoint）、`views/*.layout`）：

   ```bash
sudo cp -a /data/cluster/meta /backup/meta-$(date +%F)
```

3. 数据对象另拷（key 是 UUID、只增不改，不依赖周围内容，所以这一半可以热拷；**但也没有内容哈希式的自动纠错**，拷全靠 `rsync -a -H`，验漏见 §14.8.2）：

   ```bash
rsync -a -H /data/cluster/blocks/ /backup/blocks/   # 用过 import 必带 -H，见上表
```

4. 凭据单独加密保存：`/etc/grovefs/grovefs.env`（token / key 明文只在这里）。
5. 起回服务并抽查：`systemctl start grove-meta-server` → `ls` / `cat` 一个已知文件 → 写一个探针文件再读回来。

   ```bash
sudo systemctl start grove-meta-server
sudo sh -c 'echo probe > /mnt/da/probe.txt' && cat /mnt/db/probe.txt
```

> **不能停写时**：`sqlite3 /data/meta/share/share.db ".backup /backup/share.db"`（或 `VACUUM INTO`）走 SQLite 自己的在线备份，不要 `cp` 热拷主库文件。PG 部署无这一步：树与控制面全在库里，`pg_dump` 一条命令覆盖（见 14.3）。

### 16.3 恢复与节点修复三流程

- **一台存储机(元数据根与数据根同一个目录)**:先 `umount` 停写、停 `meta-server` 与 `data-server`,再 `cp -a`/`rsync` 整个存储根;恢复 = 拷回原位 → 起两个服务 → 客户端重挂 → `ls`/`cat` 抽查。二进制不在备份范围——重装 `grovefs` 即可。**分家部署要各自拷**:两个根是两条独立命令的产物(`meta-server --meta-dir` 与 `data-server --data-dir`),少拷一个都恢复不出来——`meta/` 里没有字节,`blocks/` 里没有名字。
- **SQLite + 自研 HA**:备机坏了 → 修好后直接 `systemctl start`,它从主继续收 ~500ms 快照追平,无需手工灌数据;主机坏了 → 备自动提升,旧主修好 `start` 后见高 epoch **自动降级**,配 `--witness` 时带旧快照重启也会被仲裁挡在 standby(`test_ha.sh` 段 9 证明)。两半全丢需重建:从归档快照恢复 `<meta-dir>/meta/`,且 epoch 重置的前提是**所有 data-server 同时换新**(否则残留 `.fence_token` 会挡住写——fail-safe 的正确行为,非损坏)。standby 的实时快照是**复制体不是归档备份**,仍建议定期对主/备任一侧做异地归档快照。
- **PostgreSQL 后端**:视图树备份完全交给 PG 工具链(`pg_dump`/`pg_basebackup` + WAL 归档/PITR)；**多实例部署逐实例各做一份**（控制面实例那份同时覆盖放置表与控制面，[§24.6](#246-多实例运维：巡检--备份--回收)）；GroveFS 侧只备 `blocks/` + env 文件。`--meta-store` 模式下自研快照备份 API 有意返回错误(设计如此)。

#### 恢复后的验收（三种流程都适用）

- 先抽查再引流：`ls` 一已知目录、`cat` 一已知文件、写一个探针文件并从**另一台**客户端读回来（只有一台就本地读写各自确认）。
- 跨视图硬链接没被拆散：同一源文件导入过的两个视图里，改一边另一边可见（import/fork 共享字节，§14.7/§14.8.1）。
- 控制面也在：用了 key 的部署补跑 `grovefs apikey --meta-dir D list`（PG 把 `--meta-dir D` 换 `--meta-store <URI>`），能列出旧 key = `api_keys.db` 完整；派生/别名补跑 `grovefs view --meta-dir D list`。
- HA 部署恢复后先确认角色：`journalctl -u grove-meta-server` 里应是 `promoted to primary` 只有一侧，另一侧是 standby 在追快照；两侧都自称主立即停写排查。
- epoch 重置重建的那次：必须**所有 data-server 同时换新**，否则残留 `.fence_token` 会挡住写——那是 fail-safe 的正确行为，不是数据坏了（§18）。

### 16.4 升级与滚动变更

三种形态的共同点：数据全在 `--home`／`--meta-dir`／`blocks/` 里，**换二进制不动数据**；不同点只在要不要接受中断。

- **客户端二进制**(单台无中断):`systemctl stop grove-mount@alice` → 替换 `/usr/local/bin/grovefs` → `start`。直接 kill 不行——死挂载要 `fusermount -u` 手工清。
- **中心 server(无 HA)**:替换二进制 → `systemctl restart grove-data-server grove-meta-server`,接受秒级 IO 暂停。客户机挂载进程**不需要**跟着重启——远程链路对 server 重启透明(resilience 套件:连接池整体丢弃后有限退避重连)。
- **HA 滚动升级**:先升级并拉起 standby → stop primary(≤3s `PROMOTE_TIMEOUT` 内备提升,客户端自动切地址)→ 升级旧主并以 standby 拉起(自动降级回初始形态)。切换窗口内在途/首次的写往返可能失败(`EIO` 或门禁路径的 `EROFS`/`EPERM`,实测状态相关),调用方应带重试;写不中断的承诺只对切换完成后的新主成立。混版未经验证,同一次大版本升级请中心与客户机保持同版。
- **元数据布局换代（v1 扁平 → 一树一目录，本版报 v3）**：老存储根（`meta/` 下平铺 `team.db`/`refs.db`）没有命令读它，换了新二进制后每个要读视图树的命令都会拒绝并指名迁移动词。`grovefs layout --meta-dir D show` 看形态、`grovefs layout --meta-dir D migrate` 迁（先 `--dry-run` 看计划）。迁移要求该存储根无活挂载、本机无 grovefs 进程（两道静默门），逐文件先 checkpoint 折叠 WAL 再搬进 `meta/<view>/<view>.db` 与 `meta/_control/`；账本只记内容 key 不记路径，所以不重写。**migrate 只把旧的 v1 扁平树拉成一树一目录，不动已有家族成员文件的位置**；v3 的家族摆放（新建 fork/派生/别名往哪落）由 `nested`/`grouped`/`flat` 策略单独控，`grovefs layout --meta-dir D set-family <MODE>` 随时改（免重启，详见 §13.1）。HA 备机与手工同步整个 `meta/` 的机器要**各自**迁一遍。

> **两条硬规则**：① 升级后必跑 `bash .build-bin/run_all.sh` 统一验收（见 14.8）；② **混版未经验证**，同一次大版本升级请中心与客户机保持同版。

#### 升级前快查

- 先备份再动手（14.2 的冷拷五步）：升级失败换回原二进制即可，数据不动。
- 客户端滚动时一台一台来：单台 `stop` → 换二进制 → `start`，其余客户机全程无感。
- 真被 kill 了（没走 `systemctl stop`）：先 `fusermount -u` 清死挂载再重挂，否则 `findmnt` 一直挂着一个探不到的点。
- 升级后先验证 errno 语义没有回退：`run_all.sh` 里 `posix`/`edge`/`errors` 三套 errno 不过，就别往生产放。

### 16.5 凭证轮换：token 与 API key

先认清分工：**token 是整份共享口令**（拿到它的主机都能挂，也分不出“是谁挂的”），**API key 是逐调用方凭据**（可列表、可审计、可撤销，撤销能封停**已建立**的挂载）。原理见 [§19](#19-·-鉴权--只读--性能机制-·-专家)、命令见 [§14.9.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶)、逐步演练见 [§6.3](#6-·-六个场景：照着抄即可-·-入门)。

#### 轮换共享 token（某台机“知道得太多”时）

1. 存储机重新生成，落在 root-owned 0600 的 env 里：

   ```bash
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
sudo chmod 600 /etc/grovefs/grovefs.env
```

2. 存储机重启两个服务读新 token（`EnvironmentFile` 不会热重读）：

   ```bash
sudo systemctl restart grove-data-server grove-meta-server
```

3. 把同一份 env 分发到每台客户端（`scp` 后 `chmod 600`，三处 token 必须一致）。
4. 逐台重启挂载 unit：

   ```bash
sudo systemctl restart grove-mount@share
```

5. 抽查：新 token 能读写；`journalctl -u grove-meta-server` 无 `invalidation listener stopped: token rejected`（有这行 = 还有一台拿旧 token，回去补第 4 步）。

> **两条代价**：旧 token 没有“局部失效”机制——轮换就是全量断开重启，**所有未换新 token 的客户机都挂不上**；而且存储机一 `restart`，客户端那条失效推送通道也会断线重连，拿旧 token 重连会被拒并触发干净自卸载（日志就是 `invalidation listener stopped: token rejected`）——所以第 3/4 步要紧接着做完。想要“只踢一台、别人无感”，请用下面的 key 重铸。

#### 重铸 / 撤销逐调用方 key

1. 铸造（`--meta-dir` 与 meta-server 的 `--meta-dir` 同一个元数据根；PG 部署改传 `--meta-store <URI>` 或 env `GROVEFS_META_STORE`，key 随之落 `grovefs_control.api_keys`）：

   ```bash
sudo grovefs apikey --meta-dir /data create --label A-rw --for mount --view share
sudo grovefs apikey --meta-dir /data create --label B-ro --for mount --view share --ro
sudo grovefs apikey --meta-dir /data list   # 核对 scope / view / rw 列
```

   明文在 `create`/`rotate` 的回包里给出（库里只存鉴权用的 SHA-256 与一份需要 store key 才开得动的可逆密文），写不进 `ps` 可见的 unit 文本——落在同一份 root-owned 0600 的 `grovefs.env`，客户端用 `--api-key ${GROVE_API_KEY}`（或 env `GROVEFS_API_KEY`）；事后要重新拿它就 `apikey secret --id`。

2. 客户端换凭据并重启 unit：

   ```bash
sudo systemctl restart grove-mount@share
```

3. 撤销旧 key（支持 id 唯一前缀）：

   ```bash
sudo grovefs apikey --meta-dir /data revoke --id <旧 key id>
```

4. 验收“确实断掉了”：被踢的挂载在**首个服务端往返**上打印拒因、干净自卸载并退出码 0，unit 落 `inactive (dead)`；拿被撤销的 key 重挂则 fail-fast。其他主机全程不受波及。

   ```bash
sudo grovefs apikey --meta-dir /data calls --limit 8
```

- 备份里得带上控制面库：SQLite 是 `meta/_control/api_keys.db`（含 `-wal`，切勿单独删），PG 随 `pg_dump` 走。
- `revoke` 只标记行，**历史调用仍保留归属**；丢了明文没有查询接口，只能重铸一把。
- 复证是 **op 驱动**的：封停边界是“首个服务端往返”，不是毫秒级即时。
- unit 要区分“被踢”与“自己挂了”：退出码 0 不会被 `Restart=on-failure` 重拉；希望被踢后自动重试就改 `Restart=always`，并靠 journal 里那行拒因认人。
- 公开名泄露止损另有工具：`grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A` 先写后删零窗口（§14.8）；但**改名不是安全边界**，硬边界仍是 token + 可撤销 key。
- 这一整套（铸造/隔离/撤销封停活挂载/视图绑定/只读/`set-ro` 原地热切换/secret 丢失后 `rotate` 保 id 重铸/备注·有效期·铸造者三笔台账与过期即失效、`update` 就地改台账）有回归守着：`run_all.sh apikey mountkey`（56 + 76 条断言）。

### 16.6 新增一棵树：新视图、配 key、上别名

核心判据就一句：**未知视图名直接拒绝，不会给你一棵空树**；建树必须先显式 `view create`（SQLite）或 `view --meta-store postgres://… create`（PG），再挂载（§11.2 注与 §5 权限清单）。没有开关可以退回懒创建。

1. 建物理树（只有基视图的删除才真正回收底层字节）：

   ```bash
sudo grovefs view --meta-dir /data create --view carol
```

2. 直挂即见一棵空树；PG 后端没有离线 `init`，schema 由 `view --meta-store … create` 显式建出（或从 dump 恢复，§11.2）。
3. 新视图要配凭据（`--view` 绑定单棵树，跨视图握手即 `E_AUTH` 拒）：

   ```bash
sudo grovefs apikey --meta-dir /data create --label C-rw --for mount --view carol
```

4. 对外只给形状而不给全树，先定义再挂（名字必须已有树或定义）：

   ```bash
sudo grovefs view --meta-dir /data define --name lens_docsonly --base carol --rules docsonly.rules
sudo grovefs view --meta-dir /data alias  --name bias_teamwork --real carol
sudo grovefs view --meta-dir /data list
```

   派生（虚拟）视图挂载**一律只读**，写走基名；纯别名挂载全树可写，但真实名从此不可直挂（§14.6/§14.8）。对 `meta-server`，redefine 后已挂载连接 ≤2s 热换形，本地 `--home` 挂载需重挂。

5. 新树立刻进备份范围：`meta/<view>/<view>.db` 随 `meta/` 整体拷（14.2）；SQLite 部署下定义与 fork 树都是普通文件，随整个 `meta/`（nested 嵌在各基目录内，flat 在 `meta/views/`）同步到 HA 备机（PG 无此手工步骤——定义在库里）。
6. 给了只读客户端则补一条验收：读正常、写一律 `EPERM`（这是权限不是故障，也区别于 `EROFS`，14.7）。

### 16.7 故障处理速查表

三步定位法：**先分边界**（挂载/网络/服务/凭据）→ **再看拒因原文**（随握手逐字节回传，不要猜）→ **最后才动数据**。下表每一行都是“第一反应”，不是根因结论。

| 症状 | 第一反应 | 解释 |
| --- | --- | --- |
| `ls` 报 `Transport endpoint is not connected` | `fusermount -u /mnt/x`(或 `grovefs umount -m /mnt/x`)后重启 mount 服务 | 挂载 daemon 死了/被 kill,留下死挂载点 |
| 挂载即报 `Permission denied` | 看错误里的**拒因原文**(随握手逐字节回传)：`meta-server rejected the access token` / `no api key presented` / `unknown api key id` / `invalid api key secret` / `malformed api key` / `scoped to 'mcp', not 'mount'` / `this api key has been revoked` | `OP_OPEN`/`M_OPEN` 握手不过不重试,fail-fast;前者比对 token,后者查 `grovefs apikey list` 的 scope/revoked 列与 `apikey calls` 的归属行 |
| 挂载用着用着自己卸了(日志 `access refused by the server … — unmounting this view`) | `grovefs apikey calls` 看那把 key 是否刚被 revoke | 预期行为:服务端每秒复证活连接,撤销后首个往返即封停该挂载(§19),避免留一个还能读的服务端已不认的视图;退出码 0(有意的收手、不是崩溃),所以 `Restart=on-failure` 不会重拉 |
| 写全部 `EPERM`、读正常 | `grovefs apikey list` 查该 key 是否 `--ro` | 写门逐 op 重查即时生效;**这是权限不是故障**,故意区别于 `EROFS`。另一来源:旧/改造客户端挂着派生(虚拟)视图名写(服务端派生只读门禁同样回 `EPERM`,§14.6) |
| 挂基名被拒 `"view 'R' is governed by an alias"`(本地与远端同原文,§14.8) | `grovefs view list` 查该真实名是否被纯别名治理 | 预期行为:别名是其唯一挂载入口;要恢复基名直挂,`grovefs view rm --name <别名>`(仅影响新挂载) |
| 远程挂载写全部 `EROFS` | `journalctl -u grove-meta-server` 看 fenced/写冻结/角色;`findmnt` 看挂载行是否带 `ro` | 三种正常情形:① 该节点是 standby(只读等提升);② witness 多数派不可达触发 fail-safe 写冻结——修仲裁可达性,宁停写不双写;③ 挂的是**派生(虚拟)视图名**(只读契约,§14.6)——改挂基名写 |
| `flock` 看似被占住,持有者机器已整机崩溃 | 等 ≤15s(`LOCK_LEASE_SECS`)lease 过期自动扫 | 无 `release` 信号时 lease 是唯一兜底;正常进程崩溃是即时回收 |
| data-server 重启后客户机 IO 卡一下又好了 | 无需动作 | 连接池整体丢弃后有限退避重连(resilience 证明) |
| `allow_other` 不生效/非 root 看不到挂点 | 查 `/etc/fuse.conf` 的 `user_allow_other`;查 fusermount SUID 位 | FUSE 惯例限制,与 GroveFS 无关 |
| `--meta-store postgres://…` 加 `--peer` 启动即退 | 去掉 HA 参数 | PG 与自研快照 HA 互斥是设计决定;高可用用 PG 流复制 |
| 大文件没看到条带分块 | 确认文件 ≥16MiB 且 manager 声明了多地址 data 列表（`manager define --data A,B`） | 小文件自然只落 chunk0,是设计不是 bug |
| 磁盘写满 | 先扩 `blocks/` 所在盘；事后用 14.1 的三条容量判据查“是业务量还是没回收” | 容量治理没有 magic:对象只增删不压缩,长期靠 `du` 斜率 + 物理/逻辑比值定位 |
| 条带挂载换了一台 data-server 的 IP 后，**一部分文件读失败**（其余正常） | 核对 `-o data=` 列表的**位置**而不是内容：把新地址放回**原位**，不要重排、不要插到最前 | 成员是按 `i % N` 的**列表下标**寻址的，key 里不含地址；`check_layout` 只比数量，所以**错位不会被报出来**，只表现为接手那台缺它被派到的 `{uuid}#{i}`（§13.1） |
| 迁移后想确认 `blocks/` 拷全了没 | `grovefs gc --meta-dir D --data-dir R`，比输出里的 `refs` 与 `matched` | `matched < refs` = 有键没有对象（漏拷或 `--data-dir` 列表不对）。对象名是 UUID 而非内容哈希，**读侧没有校验环节**，只能主动比（§14.8.2） |
| 手工 `rm meta/<V>/<V>.db` 后，`view list` 里的 fork 还写着不存在的基 | `grovefs refs --meta-dir D rebuild`；此后需要基树的 `view graft` 显式给 `--src` | 守卫在 CLI 里，不在文件系统里：硬删只造**悬空引用**，fork 自己的树完好、共享字节不会被误删，独占键会因账本高估而暂时收不掉（§14.8.3） |
| 任何要读视图树的命令报 `still uses the flat pre-v2 metadata layout` | `grovefs layout --meta-dir D show` 看形态、`grovefs layout --meta-dir D migrate` 迁 | 老存储根还是 v1 扁平布局，没有命令读它（[§16.4](#164-升级与滚动变更)）；迁移前先停该存储上的挂载与本机 grovefs 进程 |

### 16.8 容量与回收的实话 + 变更后回归

#### 容量：没有 magic，只有四条事实

- `unlink`(最后一个链接消失)时后端据 key 尽力删除对象/全部分 块,幂等。**没有任何存活视图树命名、账本也不再记账的页**(孤儿)由离线命令 `grovefs gc --meta-dir D [--data-dir R]` 审计:默认只扫描,列出最大的孤儿、账本仍持有的键(先 `refs rebuild`)与被跳过的非对象项;`--apply` 才真删,且只删比 `--older-than`(默认 `24h`;硬链接 `import` 会继承源文件旧 mtime,年龄门是硬约束)更老的页,永不删账本仍持有的键,并要求本存储无活挂载、本机无 grovefs 进程;任何视图树读不开就整体中止,`--data-dir` 与所有树零交集时拒绝(`--force` 可越过),PG 部署直接拒绝。`--json` 输出机器可读报告;e2e 见 `gc` 套件(42 条断言)。
- 回收只走挂载：**绕过它直接 `rm meta/<view>/<view>.db` 不会触发后端删除**，`blocks/` 里的对象会永远留着（账本只会高估不会误删，所以它只会占空间不会丢数据）。
- 跨视图共享对象靠 `<base>/meta/_control/refs.db`（PG：`grovefs_refs.holders`）记账：**out-of-band 删 view db、或崩溃落在两库提交之间**都可能让账本偏差（多计则字节多留、少计则可能误回收，后者只在崩溃窗口出现，§13.3）；view db 被 out-of-band 删过可用 `grovefs refs --meta-dir D rebuild` 重算归位（SQLite 专用，§13.3）；PG 下越界删过 schema 时，用 `grovefs refs --meta-store postgres://… rebuild` 按存活树重算（多计的行删掉；被误删的 `holders` 行也能从树恢复）。
- 只有**基视图**的删除会真正回收底层字节——用 `grovefs view rm --name V --base`（删 `meta/V/V.db`+WAL/SHM、`refs rebuild` 重建账本、回收零其他视图持有的字节，字节根由 `--data-dir` 指定；受治名/活挂载均拒绝，PG 档走同一条命令（§14.8.3））；派生视图/别名只 reshape，`view rm` 它们的定义（不带 `--base`）从不动数据。

#### 改完跑什么：变更类型 → 最小回归集

- 任何升级/配置变更后跑全板：`bash .build-bin/run_all.sh`（或 `SKIP_BENCH=1` 纯功能），GREEN 判定见 [§15](#15-·-运维与验证：日志--监控--排障--回归-·-进阶)。
- 只改了一小块时点名快跑：`run_all.sh metasrv ha locks`——HA/仲裁改动加 `ha`，锁语义加 `locks`，透镜/别名加 `layout fork`，凭据加 `apikey mountkey`，控制面落库加 `control`，PG 后端加 `pg pg_parallel`（无可达 PG 自动 SKIP、不拉低 GREEN）。
- 改完凭据/权限配置后补一次手工验收：挂上、写、撤销、确认被踢的 unit 落 `inactive (dead)`（§6.3）。
- 改完备份策略后补一次恢复演练：从归档拷回→抽查读写（§6.6），没演练过的备份等于没备份。

[← 上一章**§15 运维与验证**](#15-·-运维与验证：日志--监控--排障--回归-·-进阶) · [下一章 →**§17 架构与原理**](#17-·-架构与原理-·-专家)

## PART V · 深水区

架构三层 trait、HA 与 fencing、鉴权与性能机制、线协议、调优方法论与实测地板。目标是改得动、调得动，并且说得出依据。

## 17 · 架构与原理 · 专家

> **本章目标**看懂三层 trait 架构：一次写请求怎么从挂载点走到磁盘/服务端。**前置**§10 的四种视图概念。**可跳过**零基础读者可先去 §2 跑通再回看；只想查概念直接去 §10。

三层解耦,全走 trait 抽象:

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

### 为什么这样设计

- **trait 接缝可插拔**:本地/远程/条带对上层透明,切换只是换个实现。
- **中心 MetaServer**:同一用户在多客户机共享**一份权威视图**,不再各存各的副本导致分叉。
- **事件总线 + Notifier**:写成功后向订阅者推送失效,解决"默认缓存下内容新鲜度"。
- **fuser 0.18 多线程**:每线程独立 `/dev/fuse` fd(`clone_fd`),请求并发派发不串行。
- **元数据读并行 + 目录分页 + READDIRPLUS**:每个视图引擎在写连接之外再留暖读连接池(**服务端每个视图引擎:暖地板 `READ_POOL_SIZE = 1`、突发保留上限 `READ_POOL_RETAIN = 8`**;env `GROVEFS_SQLITE_READ_POOL` 抬暖地板 0–16、`0` 完全关池;PG 对等暖地板 `PG_READ_POOL_SIZE = 4` / `GROVEFS_PG_READ_POOL`;挂载进程里没有引擎,客户端 `--threads` 与这条池无关)服务 `lookup`/`getattr`/`readdir`,读不必排在写锁后面;PG 的每条只读连接还缓存自己的 prepared statement(每连接 ≤ 16 条:lookup/getattr/两个 readdir 页/锁探测/epoch 读),不再每次读都发 unnamed 语句让 PG 重解析重规划——收益量法见 §24.1 的 `bench_pg_conc.sh` 写路径对照(同一架、同一 op 序列、对照组为无缓存构建的读数);目录列举按 `readdir_page` 下推成 SQL 页,**每 32 行记一个 keyset 游标**(内核在回复缓冲填满处续读的偏移量对不上页边界),回复缓冲按几何块（READDIRPLUS 32→1024、普通 READDIR 128→1024）填充,一次内核请求付 `O(缓冲)` 而非 `O(整棵目录)`;默认协商 `FUSE_DO_READDIRPLUS`(内核 ≥4.6)让属性随目录项一次带回。写侧:SQLite 仍串行在同一权威连接,PG 走 SERIALIZABLE 写池并行(见 §11.2)。

**实测：5001 条目录的 ls -l 本地 2.56s、远端 2.29s；10 万条目录 1 秒级**

- **本地**：同一份 5001 条目录、同一挂载点、每趟新挂载实测 `ls -l` **2.56s**（`--no-readdirplus` 只留分页时 5.22s，两份输出排序后逐字节相同）。
- **10 万条**：含 10,002 个条目的目录 `ls -f` 基视图 **131ms**、100 规则派生 **105ms**（`ls -l` 162ms）；含 100,002 个条目的目录 `ls -f` 基视图 **1.19s**、fork **1.19s**、100 规则派生 **1.01s**（2s 内重读 **0.12s**）。
- **本地 100k 的三个关键点**：① 续读用每 32 行的 keyset 游标，OFFSET 只做无游标回落；② 列表 SQL 带恒真的 `name>''` 把计划钉在 `UNIQUE(parent_id,name)`（否则退到前缀索引 + 临时 B 树排序，单页 13–55ms）；③ 目录 nlink 走覆盖索引 `idx_node_parent_kind(parent_id,is_dir)`，100k 子项 **0.02ms**。
- **远端**：新 `M_READDIRP` 帧把 `offset/limit` 下推到服务端，同一 5001 条目录经 `meta-server`+`data-server` 实测 **2.29s**（`--no-readdirplus` 只留分页时 4.22s，两份输出逐字节相同）。
- **覆盖范围**：本地 SQLite/PG 与对接 SQLite/PG `meta-server` 的远端挂载都启用；`LayoutMeta` 派生/透镜也覆写 `readdir_page`（每父目录物化一份形状、4 目录 / 40 万行 / TTL 2s，超出上限仍逐缓冲现算）；只剩不含该能力位的老服务端走每缓冲一次全量列表、不协商 PLUS。

### 一次写请求的完整路径（数据面 / 元数据面各走一半）

```text
app write()/close()
   ├─ 数据面   → RemoteBackend ─TCP帧→ data-server → blocks/<2hex>/<key>（UUID、256 桶自动扇出）
   │                                    单次调用 ≥4MiB 才分片并发（挂载递不到，§21）；大文件按偏移跨多 data-server 条带
   └─ 元数据面 → RemoteMeta   ─TCP帧→ meta-server → 权威视图树（默认 SQLite，或 PostgreSQL）
          create / rename / setattr / touch_mtime …
          └─ 写成功 → 事件总线推 inval_entry+inval_inode → 对端下次访问即时可见
```

- **谁持有权威**：`meta-server` 是**单一权威串行点**——同一 view 的一棵树只由这一个进程落到存储引擎（SQLite 一 view 一棵独立树目录 `meta/<view>/<view>.db`，PG 一 view 一 schema），所有客户端经 TCP 帧汇聚到它。**有意为之**（杜绝各存副本导致的视图分叉），不是疏漏。
- **客户端从不直接碰存储**：既不开 `.db` 文件、也不持 PG 连接串，只说 GroveFS 线协议；后端是 SQLite 还是 PG 对客户端**完全透明**、命令一字不变。

[← 上一章**§16 维护手册**](#16-·-维护手册：巡检--备份恢复--升级--凭证轮换--故障处理-·-进阶) · [下一章 →**§18 高可用**](#18-·-高可用：meta-server-主备与-fencing-·-专家)

## 18 · 高可用：meta-server 主备与 fencing · 专家

> **本章目标**看懂主备快照复制、自动提升/降级、fencing 防双写；`manager define --meta 主,备` 声明有序故障转移列表、客户端从 roster 解析即受益。**前置**§5 部署过中心集群。**可跳过**中心服务能接受分钟级停机就不需要 HA；演练命令在 §6.5。

两台 meta-server，各自一份 `--meta-dir`，靠快照复制保持一致：主写、备跟，主挂后自动提升、旧主回来自动降级。operator 只需在 `manager define --meta 主,备` 里声明这个有序故障转移列表，客户机照常用 `--manager` 挂载、从 roster 解析到同一列表即受益——不需要额外组件，也不需要 PG。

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

#### 两节点怎么配

- 两节点必须用**各自独立的 `--meta-dir`**(各存一份视图副本,节点间靠快照复制)。
- primary 每 ~500ms 推快照 + 心跳 epoch;standby 心跳超时后提升并 epoch+1,旧主恢复发现更高 epoch 自动降级。
- `--sync-repl`(opt-in,默认关闭):写 op 返回客户端前同步推快照并等备 fsync + 原子 rename 的 ACK,把 **RPO 从 ~500ms 降到 0**;代价为多一个控制通道 RTT + 一次 `VACUUM INTO` fsync。备不可达/超时时**诚实降级为 async 并打 warn**(不谎报 0)。降级有三道预算:推送槽(全局唯一,横跨整个快照往返)最多等 `SYNC_PUSH_SLOT_WAIT`=200ms,连不上备机最多等 `SYNC_PUSH_CONNECT`=1s(备机端口被**过滤**时裸 connect 会走内核 SYN 重传序列,分钟级),备机写成域名时名字解析最多等 `DNS_RESOLVE_BUDGET`=500ms(全进程同时最多 `DNS_MAX_INFLIGHT`=2 次解析在飞,坐满即刻按不可达回绝,不会为每笔写各起一条不可中断的解析线程;IP 字面量不进解析器、不占这两席),三条超预算都是该 op 降级 async + warn + 计一次 `ha sync-repl pushes degraded`(解析的两条分支另计一次 `ha peer name lookups stalled`)。由 `test_ha.sh` 段 7(RPO=0)/段 8(分区降级)/段 13(a)(对端连上却毫不回话时,该笔写仍有界返回)证明。
- `--witness <addr[,addr...]>`(opt-in,默认关闭):用主备都能访问的一个或多个共享 `data-server` 作**独立仲裁者集合**(逗号分隔,推荐奇数 N;N=1 即单仲裁者、只要求 1 个仲裁者)。权威需**严格多数派** `quorum_size(N)=N/2+1` 个仲裁者同时授予——每个仲裁者都是下述相同的 `Fence` 租约节点,meta 侧对全列表并发 fan-out 并按多数派判决(`witness_quorum`)。

**展开：租约怎么续、数据面怎么一起门控、以及部署前提**

- **为什么不会双主**：**多数派交叠**保证正确:两个多数派集合必交于≥一个仲裁者,该仲裁者只把 token 顶高给第一个 claimer(第二个见 `prev==我` 只算续约不算顶高),故同值碰撞天然只有一主。每个仲裁者维护单调 `fence` token(`OP_FENCE` 的 `fetch_max` CAS 回传**折入前的值 `prev`**):claim 赢当且仅当 `prev < 我的 epoch`,`prev >= 我` 则被 fence(对端胜出或同值碰撞)——用 `prev` 而非折后 max 正是为了在仲裁者恢复时区分同值碰撞、绝不双主。在任 primary 每 tick 向多数派 **续一份有界租约(lease,默认 3s)**(多数报 `prev>我`则自降级);每个仲裁者**拒绝重叠租约**——同一时刻至多一份活租约,故**多数活租约本身即独占权威的证明**,写请求由**本地租约有效性**直接放行(不再每写一个仲裁 RTT,仅每续租一次,摊薄到整个窗口),被 fence 的过期主在租约到点后的下一次复证即拒绝;提升方亦**非重叠**——须待前任租约到期才可抢占(`prev>=candidate` 同值碰撞/对端更高,或前任租约尚活,则拒绝/延后,旧主可证明地已停)。**数据面同遭门控**:元数据面复证拦不住内容字节(`write()` 先落 backend、再 debounced touch meta),故客户端把其实时 epoch 贴到每个**写意图数据帧**(create/write/truncate/remove/fsync),作为 witness 的 data-server 对 `epoch < token` 的帧直接回 `EROFS`,过期主无法绕过元数据面静默写入内容;被封帧会向权威重取 epoch 并自动重试一次(自愈)。更关键的是 data-server 把「epoch 校验 + 落盘」与「仲裁 claim」用读写锁**线性化**(**升主** claim 取独占会等在途写排空;续约 `sent == cur` 不动 token,走共享门、不排空),而 witness 与存储同在一节点,故过期写的字节不可能与新主写交叠——**内容撕裂写在仲裁节点上被真正闭合**(不是“有界窗口”)。**写路径上的仲裁开销有界**:租约失效后的同步复证只对全列表 fan-out 一次、**多数派到齐即返回**(不等最慢那台,预算 `WITNESS_PROBE_TIMEOUT`=1s),并发写**单飞**共享这一判决(等待上限 `PROOF_JOIN_WAIT`=1250ms,超时即视为“本轮无新鲜证明”放行,与仲裁器报错同一判词);计数见 `ha arbiter proofs joined` / `ha writes without a fresh proof`。这些调用各自的预算、超限后的降级与实测数字见 `docs/adr/0005-write-path-blocking-budget.md`。
- **部署前提**：该数据面门控只对被 quorum 顶高过 token 的 data-server（即 `--witness` 列表内的节点）生效，故须把 witness 与客户端实际写入的内容盘**同节点部署**；若内容盘在 witness 集合之外，它的 token 恒为 0、数据面 gate 不生效，仅剩元数据面 fence 兜底（不会双主，但少了内容层的第二道防线）。

#### 配了 witness 之后：冻结写，而不是盲写

- **FAIL-SAFE**:配置了 witness 却**组不到租约多数派**连续 >宽限(3s)时,节点放弃写权限——primary 自降级、standby 拒绝提升(**写冻结**,宁牺牲可用也不冒双写;瞬时仲裁错误不误伤单写,持续故障才由宽限兼底)。
- **相比单仲裁的可用性提升**:宕掉**少数**仲裁者仍能组多数续租、**不冻结写**,且少数仲裁者的 `.fence_token` 盘丢也不会复活过期主(多数仍保单调 token);唯**失去多数**才 fail-safe 冻结。每个仲裁者各自持久化 token 到 `<root>/.fence_token`,其重启不清零。由此双写窗口被**租约安全余量**(`WITNESS_LEASE_SLACK`=500ms)界定——对端只能在我方租约到点后取 token,而我方提前该余量停止信任本地缓存租约(而非 peer-only 的不封顶)。由 `test_ha.sh` 段 9（过期主重启被挡成 standby + token 持久化）、段 10（杀单 witness → 自降级 → 恢复后恰好一主）、段 11（3 仲裁者宕 1 仍续租不冻、宕 2 破多数才 fail-safe）、段 13(c)（对端是分区而非宕机时，降级只能靠仲裁证据）证明。
- **分区 ≠ 宕机**（2026-11-28 由 `test_ha.sh` 段 13 的黑洞 socket 实测钉住）：分区的形状是**握手成功、帧已写出、回话永不到**，与被 kill 的 `Connection refused` 是两套代码——后者在 `connect_bounded` 里就失败（一帧都发不出），前者只能由**读超时**把线程放回来（`SYNC_REPL_ACK_TIMEOUT`=2s、`CONTROL_TIMEOUT`=2s），故 kill 类用例覆盖不到它。实测：对端进黑洞后 `--sync-repl` 的一笔写 **4.11s** 返回（=两个写意图 op × 2s ACK 超时），备机提升 **2.80s** 完成，都不拖成分钟级；无 witness 时“沉默的对端”与“死亡的对端”证据上不可区分，备机照升、旧主永不得知且照写（段 13(b) 把该窗口钉成断言），配 witness 后同一场地旧主**仅凭仲裁证据**自降级、写被 `E_ROFS` 回绝而读仍服务、全程一主（段 13(c)）。async 复制的 tick 失败不再被 `Err(_) => continue` 吞掉：每次计一次 `ha peer heartbeat failures`，首刻打 `meta HA: peer … is not answering heartbeats (<原因>)`，之后每 `PEER_QUIET_REPEAT`=20s 复述，恢复即打恢复行；两种传输形状文案互斥（`connect failed: …` 与 `the connection stayed open and said nothing for 2s`），段 13(b)/(d) 双向钉住，节流由 `peer_quiet_tests` 三条单测脱离墙钟钉住。

> **诚实标注：**

- **RPO**：默认 async **RPO ≈ 500ms**，极端故障下最后 <500ms 的写可能丢失；加 `--sync-repl` 可降到 0。
- **没有第三仲裁者就防不住脑裂**：严格两节点、不配 `--witness` 时双写窗口**不封顶**（CAP 硬边界），且黑洞 socket 实测（`test_ha.sh` 段 13(b)）确认：对端被**分区**与被 **kill** 在无仲裁者时不可判别，备机照升、旧主照写；配了即 fail-safe——仲裁者**多数派不可达**时**冻结写**而非盲写/盲升，双写窗口收敛到**租约安全余量内**并保证收敛单主（段 13(c)：旧主全程没收到对端一个字，仅凭仲裁证据降级）。
- **代价**：每续租一次向仲裁列表 fan-out；witness 须与内容盘同节点（见上）。（N=1 即单仲裁者，多数派为 1）

>

[← 上一章**§17 架构与原理**](#17-·-架构与原理-·-专家) · [下一章 →**§19 鉴权 / 只读 / 性能**](#19-·-鉴权--只读--性能机制-·-专家)

## 19 · 鉴权 / 只读 / 性能机制 · 专家

> **本章目标**看懂 token 双面鉴权、只读/拒绝语义的差别、带宽整形与遥测；配出分平面门禁。**前置**§11 的权限模型。**可跳过**日常使用只需查 token 写法与 `--bw-*` 参数表；底层机制可按需回看。

### Token 双面鉴权

中心 server 若裸监听 LAN,任何同网段主机都能按 key 读写对象/打开他人视图。加共享口令(同时覆盖数据面 `OP_OPEN` 与元数据面 `M_OPEN`):

```text
$Y data-server     --listen 0.0.0.0:50100 --data-dir /data/cluster --token s3cr3t
$Y meta-server --meta-dir ... --listen 0.0.0.0:50110 --token s3cr3t
$Y mount --view alice --manager ... --roster-key-file ... --token s3cr3t -m /mnt/alice
```

token 不匹配 → 连接时直接 PermissionDenied,不重试。空 token(默认)= LAN-trusted 无鉴权,仅限可信内网。key 的视图绑定 / 只读（`--view`/`--ro`，见 [§14.9.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶)）见 [§11](#11-·-共享视图与权限模型-·-进阶)。

### 可撤销的 per-caller 凭据(API key 门)

token 是一份共享口令——拿到它的主机都能挂,也分不出“是谁挂的”,要踢一个调用方只能轮换 token 并断全部人。同一入口可改用 `grovefs apikey` 铸造的 key(`--for mount` 只开挂载/数据入口,鉴权只认 SHA-256、明文另存一份可逆副本),逐调用方可审计、可撤销；再叠 `--view V` 可把 key **绑定单一视图**（开其它视图握手即 `E_AUTH` 拒），`--ro` 则服务端**逐写意图 op 强制只读**（meta 面 `E_NOTPERM`、data 面内容写 `EROFS`）——这两个维度把“谁能碰哪棵树、读写还是只读”收进凭据本身在服务端逐 op 强制：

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

与 token 的两处关键差异：① **拒因逐字节随握手回客户端**(缺失 key/未知 id/密文不符/格式不符(缺冒号)/scope 不符/已撤销各自成文),且服务端**每秒复证活连接**——撤销后该挂载在首个服务端往返上被打断、打印服务端原文并**干净自卸载**(不留下 `Transport endpoint is not connected`),其他 key 的挂载不受影响；② 挂载连接与治理调用同表可审计。`--token` 与 `--require-api-key` 可同时开(两道都得过)；不开时行为与不设门完全一致(仍落审计)。两面门都是 **opt-in**；`data-server --meta-dir` 缺省取它的**首个 `--data-dir`**(同机部署免参,分盘部署必须指对——指向空 key 库则 fail-closed、所有挂载被拒)。详细回显与诚实边界见 [§14.9.1](#14-·-定制与显示：透镜--派生--别名--fork--mcp-·-进阶) 与 [USAGE.md §17.5.1/§4](../USAGE.md)。

#### data-server --meta-dir · 到底何时才需要（由后端决定，别记成“必带”）

`--meta-dir` 是 **data-server 独有**的选项，且只在开了 `--require-api-key` 时才生效，作用是告诉它“去哪儿读那份 key 注册表”。**它是否真被用到，完全由控制面后端决定**——源码 `ApiKeyStore::open_for(kbase, store)` 里 `store` 优先于 `kbase`（`store` 取显式 `--meta-store`，否则回退 env `GROVEFS_META_STORE`）：

| 后端情形 | key 从哪里读 | `--meta-dir` |
| --- | --- | --- |
| **PostgreSQL**（`--meta-store postgres://…` 或 `GROVEFS_META_STORE` 指向 PG） | 共享表 `grovefs_control.api_keys`，与 `meta-server` 用的同一份注册表 | **忽略、无需带**（带了也不看，key 不落本地文件） |
| **SQLite**，且 key 库就在本节点**首个 `--data-dir`** 下（同机共置） | `<首个 --data-dir>/meta/_control/api_keys.db` | **省略**（缺省即取首个 `--data-dir`） |
| **SQLite**，且 key 库在**别处**（控制面与数据分盘/分机，或多 `--data-dir` 时 key 不在第一个） | `<meta-dir>/meta/_control/api_keys.db` | **必须显式指对**；指到空 key 库则 fail-closed、所有挂载被拒 |

对照：`meta-server` 没有这道“另指一处去找 key 库”的麻烦——它的控制面根就是自己的 `--meta-dir`（SQLite）或 `--meta-store`（PG 下 `--meta-store` 就是控制面根，`--meta-dir` 可省，§22.1）。口诀:**用 PG 就省,SQLite 共置也省,只有 SQLite 分盘才写**。

### 只读挂载

```text
$Y mount --view alice --mountpoint /mnt/alice_ro --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --ro
```

所有写操作返回 `EROFS`(内核 `MS_RDONLY` + 文件系统侧守卫双保险)。适合分发/归档视图。

### 性能旋钮

| 项 | 说明 |
| --- | --- |
| `--threads N`(默认 4) | FUSE 并发派发工作线程,每线程独立 `/dev/fuse` fd(`clone_fd`,Linux 4.5+)。`0`=单线程(遗留/AB 对照)。 |
| 分块并行 IO | 客户端读 ≥1MiB 按 1MiB 切片并发;写 ≥4MiB 分片并发(零协议改动)。**两枚阈值都是单次后端调用尺度**：本机（5.4 + fuser 0.18）实测挂载上的 READ 恒为 128 KiB、WRITE 回调 1 MiB（给挂载加 `--stats`、读 `.grove-stats` 观测，在内核挂载那侧取的数——客户端 shell 没有 `--stats`，但链的是同一份 `src/remote/client.rs`：`io.remote.chunked` 始终 0），所以挂载上的大文件流式读写不走这条路径，它的并发来自内核 readahead 与 `--threads`；这条路径服务的是直接把多兆整段交给 `StorageBackend` 的调用方，由 `tests/remote_roundtrip.rs` 门住。 |
| `--o allow_other` | 额外 fuser 挂载选项透传。 |
| touch 去抖 | 元数据 mtime 只有 epoch **秒**精度,所以 `write()` 只在「当前秒 ≠ 该 inode 记着的秒」时才写一次 `mtime/ctime`;新建文件把创建那一秒直接记入(同秒首次写不再 touch);close 时内核回填的 `SETATTR` 走同一条口径——回填的 mtime 落在已存同一秒就不落库、回填的 size 相等就不 ftruncate,所以「建→写→关」的小文件只付一次 create 事务。 |
| 元数据读连接池 | 每视图一池暖读连接（SQLite 暖地板 `READ_POOL_SIZE = 1`、突发保留上限 `READ_POOL_RETAIN = 8`，env `GROVEFS_SQLITE_READ_POOL` 抬地板 0–16；PG 暖地板 `PG_READ_POOL_SIZE = 4`，env `GROVEFS_PG_READ_POOL` / 天花板 `GROVEFS_PG_READ_POOL_MAX`）服务 `lookup`/`getattr`/`readdir`，读不必排写入锁，冷突发时按需开、用完归还；写侧 SQLite 单连接、PG 走 8 连接写池（`GROVEFS_PG_WRITE_POOL` 可调；两条都是**暖地板**，突发保留上限另由 `GROVEFS_PG_*_POOL_MAX` 定，§24.1）。这条池长在**服务端存储引擎**上，与客户端 `--threads` 无关。 |
| 目录分页 + READDIRPLUS | `readdir` 下推成 SQL 页 + 每 32 行一个 keyset 游标（任意续读偏移不再付 OFFSET 扫描），属性随目录项一次带回；`--no-readdirplus` 可关做 A/B。 |
| 分阶段延迟遥测 `--stats` | 把一次 op 内部各阶段的墙钟延迟汇成 p50/p90/p99/max，**默认关闭、零成本**，仅排障时开。 |
| PG 提交耐久 `GROVEFS_PG_SYNC_COMMIT=off` | 写连接会话级 `SET synchronous_commit = off`，COMMIT 返回时不等本地 WAL 落盘。同台架两轮对照（`bench_pg_conc.sh`，N∈{1,4,8}、T=8、6s，写语句缓存已在位）：**3,305 / 5,225 / 4,284 → 3,194 / 6,142 / 4,180 ops/s**——稳定结论只有一个：**N=4（写池打满）+18%**，N=1/N=8 落在单点拖动内（−3% / −2%，早期两轮对照同为 N=4 独赢 +29%）。代价：**崩溃可丢最近若干已提交事务**，且配了 `synchronous_standby_names` 时也不再等备机确认（RPO=0 必须留默认 `on`）；SSI、账本、治理不变量均不变。 |
| 远端建名的往返 | `M_CREATE`/`M_SYMLINK` 把刚提交的行内联进回包（`create_node_with_attr`），客户端直接填 FUSE 回复，一次 create 只付 `LOOKUP` + `M_CREATE` 两个往返。实测同一远端挂载点 1500 次顺序 create：`remeta.rpc` 每 create **2.003**，**0.360–0.407ms/op**；老服务端回包不带行时客户端自动回落一次 `M_GETATTR`。 |
| PG 写语句缓存 | 写路径与读路径对等缓存 prepared statement：每个 PG 写连接 ≤32 条（`WRITE_STMT_CACHE_CAP`，覆盖 `INSERT` / 按名 `lookup` / `DELETE` / `rename` / 四种 `setattr` / 锁 op 与三条账本语句）。`postgres` 0.19 没有 `prepare_cached`，缓存是自建的：`WriteTx` 用固有方法遮蔽 `Transaction::query/execute`，**事务体内的 SQL 一字未改**即命中；语句在 `COMMIT`/`ROLLBACK` 后仍存活，只有 DDL 改了结果类型才报 `0A000`，那条即被驱逐并回落一次 unnamed。实测单连接一次事务 **577–670µs → 316–330µs**（−45%），FUSE 台架 N∈{1,4,8} 写吞吐 **3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s**（N=8 +30–36%）。 |
| 写语句缓存（SQLite） | 引擎把 `create` 的「本视图是否已有该 key」`COUNT`/`INSERT`/`ino` 回填、`unlink` 的查行/删行/引用计数、账本 `holders` 的增减都缓存到连接上（`prepare_cached`），同一段 SQL 不再每行现场解析。引擎级微基准（同一事务、同一批语句，N=1200）：单条 create **83µs/行**、组 3 **38µs/行**、组 8 **25µs/行**。删除侧同一条路：单线程 `rm` 2000 个小文件 **3,013 文件/s**（`meta.unlink` p50 **101µs**、mean 126µs），并行收益来自**提交在服务端重叠**（见下一条）。 |
| 并行删除 | 挂载上没有客户端组提交（客户端不持有权威树，也无从把 N 个请求折成一笔事务），并行删除的收益来自**提交在服务端重叠**：SQLite 的写仍串行在同一权威连接上，但 WAL 让并发提交的 fsync 互相重叠，每 op 也不必再等别人那一笔；字节回收（`backend.remove`）本来就在 data-server 那个进程里做。同一挂载点、`--threads 16`、每线程一个父目录、每线程 400 个文件（python 驱动，`.build-bin/probe_unlink_cluster.sh`）：T=1 **2,082** / T=2 **4,270** / T=4 **5,062** / T=8 **5,120** / T=16 **5,767** 文件/s。批事务作为引擎能力仍然成立：同一事务删 N 行（N=2400）批 1/2/4/8/16 是 **53.9 / 30.0 / 18.7 / 13.2 / 10.8 µs/行**。 |
| 控制台流量的服务端成本：常驻控制连接 `GROVEFS_GATEWAY_CTL_PIN` | `grovefs web` 到治理口默认持一条钉住凭据的常驻连接（请求带 `"pin": true`，回包用 `"pinned"` 表态可复用；服务端 512 请求或静默 300s 解钉，客户端空闲 60s 重开），省掉每 op 的 TCP 建连与认证的两次查询（`api_keys` SELECT + `last_used_at` UPDATE）。四机 PG 档同机两臂交错实测：`def.list` p50 4.00→2.30ms、服务端 CPU/op 833→417µs（−50%），P=16/32 吞吐 +18%/+25%、P=32 p50 83→26ms，而 P≤8 的差值压在轮间散布内；审计行数两臂相同、op 回答逐字节相同（钉住的是凭据不是身份）。`=0` 退回一请求一连接（让 A/B 在同一二进制里做，也是 kill switch）。代价：被钉住的会话按 ≤1s 的 `KEY_RECHECK` 复验，故 revoke 到一条活会话最迟晚一秒；`rotate` 的新 secret 到下次重连才生效。 |
| 一次 create 的成本构成 | 集群档（本机回环上的 `meta-server` + `data-server`）、N=2000、同一 fresh 视图三臂对照（`--stats` 在客户端采样，读到的是端到端往返）：**建一个只命名不写字节的文件 0.281ms/op**（3,560 ops/s，`meta.create` p50 127µs、`remeta.rpc` p50 86µs）、**`mkdir` 0.211ms**（4,741 ops/s，`meta.create` p50 117µs）、**`utime` 0.391ms**（2,561 ops/s，`meta.setattr` p50 109µs）。前两条每 op 两个 RPC（`M_CREATE` 回包内联刚提交的行，省掉补一次 `M_GETATTR`），`utime` 四个（`lookup` + 两次 `getattr` + `M_SETTIMES`）——所以 `mkdir → utime` 的差主要是**往返次数**，而 `file − mkdir ≈ 70µs` 才是 data_ref 命名 + 跨视图账本那笔服务端工作。**create 不碰数据面**：名字落库即返回，后端对象由首次 `write`/`truncate` 现开（各自的 `O_CREAT`）——「只建不写」的创建（`touch`、空文件树 `cp -r`）既不付一次 open/close、也不占一个缓存 fd。语义不变量不变：未写过的文件 `getattr`/`read` 都是 0 字节（对象不存在**就是**空文件）、`fsync` 成功、`unlink` 只删名字（账本里没有对象可回收）。故障面也更干净：`data-server` 不可达时 `touch` 照样成功（名字只过元数据面），第一个真正跨数据面的 op 才报错（`fsync` 得 `EIO`）；没 `fsync` 的写本就停在页缓存，应用侧本来看不到这次故障。同一挂载点上「只建不写」的并发曲线（每线程一个父目录、`--threads 16`，files/s）：T=1 **3,201** / T=2 **6,329** / T=4 **8,683** / T=8 **4,846** / T=16 **4,640**——T≤4 是提交重叠的净收益，T≥8 起单写连接与 RPC 线程排队把增益抵掉。**SQL 不是大头**：同卷 raw SQLite 每次提交 WAL+NORMAL **p50 46µs**（均值 404µs，尾刺来自周期 checkpoint 的 fsync）、`synchronous=OFF` p50 30µs、`FULL` **16.7ms**、`journal_mode=DELETE` **20.5ms**，同一段代码放 tmpfs 上全部塌到 ~26µs。所以这一档**不提供 `synchronous=OFF` 之类的降耐久旋钮**（能快 3–7×，但代价是提交返回后仍可能回滚）；要更快就换介质或换后端。脚本：`probe_sqlite_create_breakdown.sh`、`probe_wal_modes.sh`。 |

**展开：读池 / 分页 / 遥测的取值与边界**

- **读池**：SQLite 引擎持一池暖读连接按 WAL 读事务读已提交数据，自己的写立刻可见（`reads_through_the_pool_observe_committed_writes` 断言），池被借空时每次读临时开、读完归还（归还数封顶）；**宽度是服务端引擎自己的暖地板**——SQLite 暖 1 条（`READ_POOL_SIZE = 1`，一条空闲读连接约 3 个 fd）、突发按需保留至 8 条（`READ_POOL_RETAIN = 8`，实测收益在 ~8 个并发读者之后压平）；HA 备机/只读引擎不预开池，首次读按需建立并归还。这条池长在**服务端存储引擎**上（以及把库嵌进自己进程的调用方）——挂载进程里没有引擎，客户端拿到的是 `M_READDIRP`/`M_GETATTR` 那类把 `offset/limit` 下推给服务端的结果，因此它与客户端 `--threads` 无关；`meta-server` 的并发 RPC 处理器各走自己后端的池、互不等待。集群台上量过：把服务端暖读地板从 1 抬到 8，「只建不写」的并发曲线形状不变（同臂 3,213 / 6,344 / 4,864 / 6,101 / 4,337 files/s），因为瓶颈在单写连接与 RPC 排队，不在读池。`GROVEFS_SQLITE_READ_POOL`（0–16）抬的是**暖连接地板**，保留天花板取 `max(地板, READ_POOL_RETAIN = 8)`；`0` 完全关池（fd 最省，适合上千个不活跃的视图）。`PgEngine` 持对等的 `PG_READ_POOL_SIZE = 4` 只读**暖地板**（`GROVEFS_PG_READ_POOL`，突发保留上限 `GROVEFS_PG_READ_POOL_MAX` 默认 = 地板、静默过 `--pg-pool-idle-secs` 收回，§24.1；取不到时回退写连接以如实暴露故障），且每条读连接缓存自己 的 prepared statement（每连接 ≤ 16 条：lookup/getattr/两个 readdir 页/锁探测/epoch 读）——PG 的 `Client::query` 默认每次发 unnamed 语句要重解析重规划 ，缓存后收益由 `bench_pg_conc.sh` 在写路径上量到（同一架、同一 op 序列，对照组是无缓存构建的读数，见 §24.1 与 USAGE §8）；PG 写侧经 `PG_WRITE_POOL_SIZE = 8`（`GROVEFS_PG_WRITE_POOL`）的 SERIALIZABLE 写 池并行提交、SSI 冲突透明重试（见 §11.2）。fd 规划公式「活跃视图数 × (fd/视图) ≤ `RLIMIT_NOFILE`」按暖地板算：`READ_POOL_SIZE = 1` 时每视图约 10 个 fd，抬地板要连同它一起算。
- **分页**：`readdir_page(parent, offset, limit)` 在 SQLite 与 PG 都下推成 SQL 页；内核在回复缓冲填满处续读，偏移量与我们的页边界对不上，所以每 32 行记一个游标（`(parent,n) -> 第 n-1 行的名字`），任意续读先用 `name > 游标 ORDER BY name LIMIT n` 定位、再在内存丢掉不足 32 行的前缀；任何名字变更（create/unlink/rename/link）立即清空游标。列表 SQL 都带恒真的 `name>''` 把计划钉在 `UNIQUE(parent_id,name)`；目录 nlink 的 `COUNT` 走覆盖索引 `(parent_id,is_dir)`。FUSE 回调按几何块（READDIRPLUS 32→1024、普通 READDIR 128→1024）流式填缓冲；`FUSE_DO_READDIRPLUS` 与普通能力位分属不同的 all-or-nothing 组，内核不支持则自然回退。两者由 `supports_paged_readdir()` 门控：本地 SQLite/PG、能分页的 `meta-server` 远端挂载（`M_READDIRP` 帧）与 `LayoutMeta` 派生/透镜（物化形状后切片）都吃两者；只剩老服务端每缓冲取一次全量列表且不协商 PLUS。
- **遥测**：分段为 `op_total` / key 解析 / 后端 IO / 分片扇出 / 元数据 DB / 远程 RPC——是排障工具而非吞吐测量。关闭态每个埋点仅一次 relaxed 原子读即短路（连 `Instant::now()` 都不调用、不加锁、不分配），直方图按 worker 线程分片。开关 `--stats` / `--stats-file <路径>` / `--stats-interval <秒>` / env `GROVEFS_STATS=1`；只读控制节点 `<mnt>/.grove-stats` 仅在开启时出现（`cat` 即当前报告），退出时经 `stderr` 打印最终报告。端到端见 `.build-bin/test_stats.sh`；**已知延后项**：errno（失败 op）计数需扩 counter 注册表，本轮未做。

### 加速与内核自适应（新内核走快路、老内核自动降级）

| 项 | 说明 |
| --- | --- |
| 后台 WAL checkpoint | 每个可写视图引擎起一条后台 `wal_checkpoint(PASSIVE)` 线程（每 1s，~30s 一次 `TRUNCATE`），写连接 `wal_autocheckpoint=0`——把提交里的同步 checkpoint 停顿移出写热路径；随引擎 `Drop` 关停，只读/备机引擎不启动。实测（同一 3000 文件建目录）：`meta.create` total **0.38s**、max **33ms**；`lookup` p50 17µs、`getattr` p50 36µs。 |
| `--cache-ttl <秒>` 读缓存 TTL | 把内核 attr/dentry 缓存 TTL 从默认 2s 放大，适合读多/不可变树（天文“数据不落地”一次性流读）。安全边界：跨端新鲜度仍由默认 `notify` 实时失效推送保证，且新内核（≥ 3.15）协商到 `FUSE_AUTO_INVAL_DATA`（size/mtime 变则丢陈旧页数据）；`--no-cache` 恒把 TTL 钉为 0。能力位按各自组协商，`AUTO_INVAL_DATA` 单独成组→老内核只丢此位不伤其余。见 `run_all.sh` `freshness`/`disp_fresh`。 |
| `--bw-read <速率>` / `--bw-write <速率>` 内容带宽整形 | 给本次挂载的内容读、写各上一道客户端 GCRA 令牌槽，按实际交付字节铺开互不重叠的时间槽（长跑速率精确等于上限；单个大于 1 秒额度的 op 最多提前 1 秒放行）：读在回复前、写在落盘后，超额 op 只睡到自己的时间槽，绝不丢字节/截断，写侧延迟天然形成背压。语法支持 `K`/`M`/`G`（1024 进制）与纯字节数，`0`/缺省 = 不限（热路径仅一次 `rate == 0` 分支）；env 回退 `GROVEFS_BW_READ`/`GROVEFS_BW_WRITE`，非法速率在解析处即拒。`--stats` 的 `bytes read`/`bytes written` 可核对实际吞吐（整形开启时 `op_total` 含蓄意等待、`backend_total` 不含）。诚实边界：客户端自限速，不是隔离——绕开 FUSE 直连 data-server、或多挂载同视图各自拿满额度；服务端也无法把内容寻址的字节归到某棵视图上。见 `run_all.sh` `bwlimit`。 |
| 内核自适应大块 IO | `max_write`/`max_readahead` 申请 4MiB，由 fuser 与内核按 `FUSE_MAX_MAX_PAGES` 各自截断：老内核（5.4）自动降到页上限，6.x+ 更大块=更少往返。能力位在 `INIT` 阶段**逐位**申请（`add_capabilities` 每组 all-or-nothing，逐位使内核缺某一位时只掉那一位、不连累其余）：大 `PARALLEL_DIROPS`、`WRITEBACK_CACHE`、`MAX_PAGES` 等均能力协商，`ATOMIC_O_TRUNC` 命中时 `O_TRUNC` 截断在 `open` 内完成、省掉一次 `FUSE_SETATTR` 往返（实测 `O_WRONLY\|O_TRUNC` 从 5.4 的 131µs/op 降到 84µs/op）。每次挂载日志都无条件打印 `grovefs FUSE caps granted: …` 显示本机实际授予位（`clone_fd` 依赖的 `FUSE_DEV_IOC_CLONE` 是 4.5+，低于则退回单工作线程）。大块读写已贴近底层地板，实测 FUSE 每 op 仅加 ~50–70µs。 |

> 这些加速均为排障/调优观测，**不构成吞吐或可扩展性声明**（与论文边界一致）；上表数字是本机单进程 `--stats` 实测分布，存在 run-to-run 抖动但机制可归因。远程/PG 后端瓶颈是网络 RTT，须另用 `bench_remote.sh` 量测。

> **真实回显**(本地 SQLite 挂载加 `--stats`,做了若干读写 / mkdir / readdir 后 `cat <mnt>/.grove-stats` 的 `[op]` 节选,单位 µs;`[data-io]`/`[meta]`/`[counters]` 同形,完整清单见 `USAGE.md` §6.1):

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

[← 上一章**§18 高可用**](#18-·-高可用：meta-server-主备与-fencing-·-专家) · [下一章 →**§20 内部机制与扩展**](#20-·-内部机制与扩展开发-·-专家)

## 20 · 内部机制与扩展开发 · 专家

> **本章目标**接新后端/新客户端：三层 trait 扩展点、线协议帧格式、库复用面。**前置**§17 架构 + Rust 基础；纯使用不看本章。**可跳过**不改代码的读者整章可跳；符号名以 `src/` 当前代码为准。

面向要改代码接新后端、读懂线协议、或把 GroveFS 当库复用的读者。本节所有签名、常量、帧格式以 `src/` 当前代码为准（行数会随演进变动，以符号名为锁定点）；接线后跑 [§15.5](#15-·-运维与验证：日志--监控--排障--回归-·-进阶) 全板回归验收。

### 20.1 三层 Trait 扩展点：接口面与全部实现点

| 抽象 | 定义处 | 方法面 | 现有实现（接新后端时照抄的样板） |
| --- | --- | --- | --- |
| `MetaProvider` | `src/meta.rs` | 22 方法：`lookup/getattr/readdir` · `create_node/create_symlink/link_node/unlink/rename` · `set_mode/set_uid_gid/set_times/touch_mtime` · 锁面 `lock_op/get_lock/release_locks_of_owner/renew_locks` · `fence_handle/fetch_fence_epoch`；带默认实现的扩展点 `readdir_page`/`supports_paged_readdir`/`display_targets`/`flush_listing` | `MetaEngine`（SQLite，每视图一库）、`PgEngine`（PG，每视图一 schema）、`MetaStore` enum（运行期择 Sql/Pg）、`RemoteMeta`（客户端→meta-server）、`LayoutMeta`（治理装饰器） |
| `StorageBackend` | `src/backend/mod.rs` | 10 方法：`new_key/create/read/write/len/fsync/truncate/remove/import_at/statvfs`；必须 `Send + Sync`（fuser 线程池并发调）；`new_key` 是条带等自描述 key 的接入点——后端必须能解析自己产出的一切 key | `LocalBackend`（`blocks/<2hex>/<key>`，256 桶扇出）、`RemoteBackend`（TCP 帧→data-server，连接池）、`ShardedBackend`（多 data-server 确定性条带）、`PlacementBackend`（多盘放置） |
| 治理装饰器 `LayoutMeta` | `src/layout.rs` | 包住任意 `MetaProvider`：源路径翻译、**不物化目录项**；覆写 `display_targets` 补合成坐标，并覆写 `readdir_page` 把渲染结果按父目录物化切片(4 目录 / 40 万行 / TTL 2s，超出上限逐缓冲现算)——派生/透镜因此也吃分页与 READDIRPLUS。物化即缓存，**必须被失效推送一并 flush**：对端改基树的事件不经过这副透镜(只有本挂载自己的写/换形会走 `invalidate`)，所以推送路径在丢内核条目的同时调用 `flush_listing(坐标)`；客户端自备透镜由 `run_event_stream` 补，服务端渲染的派生视图由 `broadcast_derived_display` 补——`tests/layout.rs` 钉住接口语义，`disp_fresh` 套件端到端钉住 <500ms 收敛 | 运行在 FUSE 之上、权威引擎之下；服务端派生视图与客户端 `--layout` 共用同一实现 |
| 控制面 `ControlStore` | `src/control.rs` | 视图定义/密钥/审计的双后端抽象：SQLite 文件（`<name>.layout`，nested 嵌基目录、flat 在 `meta/views/` + `api_keys.db`）与 PG `grovefs_control` schema 同契约 | `grovefs view`/`apikey`/`mcp`/`data-server` 经 `--meta-store`/`GROVEFS_META_STORE` 接同一 URI |

接线点工厂：`backend::open_local(root)` 一类的启动选择把 CLI 参数映射成 `Box<dyn StorageBackend>`/`Box<dyn MetaProvider>`，上层 `GroveFS`（fs_impl）只见 trait 对象——这就是本地/远程/条带对上层透明的机制本体。

### 20.2 线协议：自定义 TCP 帧的完整格式

设计目标（LAN、高吞吐、零 NFS）：定长头 + 变长体、全大端整数；帧固定**一次 `writev`** 写出（9B/20B 头与 body/data 同一次系统调用，bulk payload 直接从调用方缓冲进内核，**不先拼进临时 `Vec`**——每字节只为帧构建多拷贝一次，就是热路径上的净损耗）；读方向对称：响应载荷用 `recv_response_into` 直接落进调用方的目标缓冲——chunked read 的每个 1 MiB 片直接写进结果 `Vec` 的最终位置，**没有逐片 `Vec`、也没有拼接拷贝**（峰值内存减半，实测见 [§21.3](#21-·-性能调优方法论-·-专家)）；一连接一问一答、每条连接同时最多一个在飞请求，并发靠客户端连接池；服务端 data-server 按连接起线程，meta-server 的挂载面与治理面各由 2 条 epoll 循环收帧、交给 `GROVEFS_META_WORKERS`（默认 8）条 worker 执行，从而让同步的 `StorageBackend` trait 能被 fuser 工作线程直接驱动；整个传输隔离在 `src/remote/proto.rs`，换 gRPC/HTTP2 只碰这一层（升级已做 GO 评估，有意延后）。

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

| 面 | 操作码（均定义于代码，值为 u8） |
| --- | --- |
| **数据面**（`proto.rs`，客户端↔data-server） | `OP_CREATE=1 OP_READ=2 OP_WRITE=3 OP_LEN=4 OP_FSYNC=5 OP_TRUNC=6 OP_REMOVE=7 OP_STATFS=8 OP_OPEN=9 OP_FENCE=10`；`OP_OPEN` 是 TCP accept 后强制首帧（body 递 token，可选再递 `<id>:<secret>`；拒时把拒因原文放进响应 payload 回客户端）；`OP_FENCE` 为 HA 仲裁 claim（递 epoch、回折入前的 prev）；**写意图五帧**（create/write/trunc/remove/fsync，`is_data_write`）body 带头部 `[u64 epoch]` 前缀供 witness 门控，读与握手帧不带 |
| **元数据面**（`remote/meta.rs`，客户端↔meta-server） | `M_OPEN=16 M_LOOKUP=17 M_GETATTR=18 M_READDIR=19 M_CREATE=20 M_SYMLINK=21 M_LINK=22 M_UNLINK=23 M_RENAME=24 M_SETMODE=25 M_SETUIDGID=26 M_SETTIMES=27 M_TOUCH=28 M_SUBSCRIBE=29 M_PING=30 M_PUSH=31 M_FORWARD=32 M_SETLK=33 M_GETLK=34 M_RELEASE_LOCKS=35 M_RENEW=36 M_READDIRP=37`；`M_OPEN` 回包携带解析后的视图身份与标志字节（派生只读/fork 内容门/别名治理…）；`M_SUBSCRIBE` 是实时失效推送的长连接订阅通道；`M_PUSH/M_FORWARD` 为 HA 快照复制/写转发内部帧，客户端不发 |

> **扩展规则（改协议前必读）**：新能力一律走 opt-in 协商而非版本号大改：`M_READDIRP` 只在 `M_OPEN` ack 报出分页能力时才启用；`OP_OPEN` 的 api-key 字段只在服务端要求时才需呈现；条带 key 靠 `s<N>:` 前缀自描述，无前缀 = 单对象；身份模式在 `<stripe>` 后多一段集合指纹（按分段数区分，解码无歧义）。客户端与服务端需同版本（或同为三字节时代）：`M_OPEN` ack 固定携三个能力字节，新客户端严格校验三字节齐全、缺任一（对端为只发两字节的早期代）直接报错，不兜底。实测：三个字节都齐的同代部署任意方向都握手一致、读写都通；唯一需提醒的是“两字节时代的旧客户端连当代服务端”会宽容解析而忽略第三个字节（内容只读），挂 **fork 视图**时不会在 FUSE 层给出内容只读的 `EROFS`（服务端不 gate 字节流）——升级顺序先把服务/存储端升到三字节代。帧格式变更的回归门：Rust 集成测试 `tests/proto.rs`、`tests/remote_roundtrip.rs` 与 bash 板 `remote/resilience` 套件。

### 20.3 接入一个新后端：步骤、契约测试与取舍

1. **选层**：只换字节存储（如 S3/MinIO）→ 实现 `StorageBackend`；换目录树引擎 → 实现 `MetaProvider`（注意锁面与 `fence_handle` 也在树引擎职责内，必须原子）；两者都换则两层分别实现、互相独立。
2. **实现必选契约**：`Send + Sync`；`read` 到 EOF 返短读、`write` 超 EOF 自动延伸；`remove` 幂等（残留块可被 GC 清）；`statvfs` 报真实容量供 `df`；若用 `new_key` 自描述格式，必须能解自己产生的所有 key。
3. **接线**：在 `backend::open_local` 同款工厂函数里按 CLI 选项返回新实现的 `Box<dyn …>`；上层 `GroveFS`、`LayoutMeta`、MCP 全部零改动。
4. **能力声明**：能 store 内分页的 `MetaProvider` 才覆写 `supports_paged_readdir()=true`（同时覆写 `readdir_page`），否则维持默认（全量列表、不协商 READDIRPLUS）；写新透镜类装饰器时补 `display_targets` 失效坐标，若要吃分页还得覆写 `readdir_page`（现有 `LayoutMeta` 已这么做：按父目录物化形状后切片）；**一旦自己缓存了列表，就必须同时覆写 `flush_listing` 并被失效推送调用**，否则缓存会把推送失效压回 TTL 量级（`disp_fresh` 就是这条契约的门）。
5. **验收**：先跑对应契约测试样板（数据面：`tests/stripe_probe.rs`/`remote_roundtrip`；元数据面：`tests/meta.rs`/`meta_roundtrip.rs`/`fanout_scale.rs`），再 `bash .build-bin/run_all.sh` 全板 GREEN（含 posix/e2e/edge 端到端）；性能新声明必须附 [§21](#21-·-性能调优方法论-·-专家) 的可复跑基准，无实测不声称。

#### 已知的架构取舍（接手前值得知道“为什么不做成另一种”）

- **单权威串行点而非分布式共识**：同 view 一棵树只由一个 meta-server 进程落库，客户端汇聚到它——杜绝副本分叉；写扩展在单节点内用 PG 写池并行（§11.2），**跨节点多权威有意未做**（复杂度/收益比不划算，HA 用主备+fencing 解决可用性而非写扩展）；单权威下的多 PG 实例放置是正式支持面（§24：注册表 + 放置表 + `view move`），每个视图仍是单写者。
- **无 Redis 缓存层**：视图树需事务（rename/unlink/refcount）与行级仲裁（锁），K/V+TTL 模型不同构，硬塞等于应用层重做 PG（取舍记录见 §11.2）。
- **传输层刻意极薄**：一问一答无连接内多路复用，靠连接池横向并发；这让同步 trait 直接可用，代价是长尾连接开销——升级 gRPC 的闸门已验 GO，属有意延后而非技术债遗漏。
- **MCP 手写 JSON-RPC 未引框架 crate**：只实现常用方法面（声明能力内不含资源订阅与 listChanged），换行分隔帧便于 bash 断言逐字节验文案。

[← 上一章**§19 鉴权 / 只读 / 性能**](#19-·-鉴权--只读--性能机制-·-专家) · [下一章 →**§21 调优方法论**](#21-·-性能调优方法论-·-专家)

## 21 · 性能调优方法论 · 专家

> **本章目标**掌握「先测后调、单变量、必复测」五步闭环与旋钮表，用实测数字替代猜测。**前置**§15.3 的 `--stats` 遥测。**可跳过**不调优的读者只需记住一句：无实测数字不做收益声称。

原则只有一条：**先测后调，调完必复测，无实测数字不做收益声称**（与 [§23](#23-·-诚实标注的边界-·-全员必读) 的诚实边界同源）。本节给“症状→旋钮→验证”的完整回路和已有实测地板。

### 21.1 调优回路：五步闭环

1. **基线**：未动的挂载/服务先跑一遍目标负载，留 `--stats-file` 报告作对照（差异方向比绝对值可靠：回环实测存在 run-to-run 抖动）。
2. **定位**：看报告四节（`[op]`/`[io]`/`[meta]`/`[counters]`）里哪个阶段占住 `total_s`，再对照 [§15.3](#15-·-运维与验证：日志--监控--排障--回归-·-进阶) 的阶段→子系统映射；同步看每次挂载日志里的 `grovefs FUSE caps granted` 确认本机内核给了哪些快路。
3. **单变量**：一次只拧一个旋钮（下表），重跑同一负载；`--stats-file` 输出是 diff 友好格式，适合 A/B 机判。
4. **验证**：收益方向与预期一致且可归因到机制才采纳；存疑时跑 `.build-bin/bench*.sh` 同定负载复现（`bench_threads.sh` 把 `--threads 0` 当遗留单线程对照组、`bench_striping.sh` 验条带聚合、`bench_remote.sh` 量网络链路）。
5. **回归**：任何改变默认行为的调优（如放大 TTL、关 READDIRPLUS）都要重跑相关专项套件（freshness/disp_fresh 验新鲜度契约不被调优破坏）。

### 21.2 旋钮清单：症状 → 动作 → 代价

| 症状 | 旋钮 | 机制与代价 |
| --- | --- | --- |
| 元数据往返多、小 IO 频繁 | `--threads N`（默认 4） | 每线程独立 `/dev/fuse` fd（clone_fd，内核 4.5+）并发派发；等锁场景尤其要调大（同步轮询等锁会占住一个 worker）。代价：线程数×栈内存，边际收益递减，用 bench_threads 定拐点 |
| 大树反复 `ls`（读多/不可变） | `--cache-ttl <秒>`（默认 2） | 放大内核 attr/dentry TTL，砍重复 LOOKUP/GETATTR；新鲜度仍由失效推送 + AUTO_INVAL_DATA（≥3.15）兜底。代价：对端可见延迟上界变大；`--no-cache` 钉 0 |
| 拷大数据/跑备份时给某挂载限速 | `--bw-read` / `--bw-write <速率>` | 客户端 GCRA 令牌槽按交付字节排程，超额只延迟不丢字节；`0`=不限。诚实边界：自限速而非隔离（多挂载/原始协议客户端绕得过） |
| 跨端可见性极端竞争窗不可接受 | `--no-cache` | DIRECT_IO + 零 TTL 全旁路内核缓存；代价：往返显著变多，只兜底不用作默认 |
| A/B 排障 | `--no-readdirplus` | 退普通 READDIR+逐条 LOOKUP，仅 A/B 调试；派生/透镜挂载本就不协商，此开关空操作 |
| 单 data-server 容量/带宽吃满 | `manager define --data a,b,c` 条带 | ≥16MiB 文件按 16MiB 块轮落多节点，聚合容量线性扩展；**诚实**：单条已饱和链路实测无吞吐增益，须真独立链路才声称收益 |
| 元数据写串行成瓶颈（多客户端同 view 重写） | `--meta-store postgres://…` | 单写连接放宽为至多 8 连接的 SERIALIZABLE 写池，不相交行真并行，SSI 冲突透明重试；代价：引入 PG 运维，且与自研 HA 互斥 |
| 网络 RTT 主导远程读 | 内核 readahead + `--threads`（内置）+ 链路本身；多库则靠条带扇出 | 分片并发（读 ≥1MiB / 写 ≥4MiB，≤ 8 并行片，零协议改动）只服务直接递大块给后端的调用方：本机实测挂载 READ 只递到 128 KiB、写回调 1 MiB，`io.remote.chunked` 始终为 0，所以挂载上的读靠不上它。挂载读的再快只能改链路/就近部署（或把内容条带摊到多台 data-server），软件层已贴地板 |

### 21.3 已有实测地板与数字（可复跑，非声称）

- **FUSE 自身开销**：大块读写每 op 仅加 ~50–70µs（已贴底层地板，§19 实测）。
- **readdir 实测**：5001 条目录 `ls -l` 本地 **2.56s**（`--no-readdirplus` 只留分页 5.22s）；远程经 `M_READDIRP` 同目录 **2.29s**（只留分页 4.22s，两份输出排序后逐字节相同，§17）。keyset 游标 + 计划钉死 + 目录 nlink 覆盖索引把同一机制推到 10 万级：含 10,002 个条目的目录 `ls -f` 131ms；含 100,002 个条目的目录 `ls -f` 1.19s（fork 1.19s、100 规则派生 1.01s / 2s 内重读 0.12s）。
- **后台 WAL checkpoint**：3000 文件建目录 `meta.create` total 0.38s、max 33ms；`lookup` p50 17µs（§19）。
- **元数据写地板（多客户端并发，`cargo test --release --test meta_ledger -- --ignored --nocapture` 可复跑）**：1/2/4/8 个视图各自并发 create（每视图 200 次，release）：**1416 / 1397 / 1274 / 1264 ops/s**（即每次 **0.7–0.8ms**；下文切 WAL 后降到 ≈0.39ms）、rename **9.5–12.1k**、unlink **1.2–1.5k**，**几乎不随视图数下降**——账本写本身被 `BEGIN IMMEDIATE` 串行化，`LEDGER_SERIAL` 不是额外墙（去掉反而更差）；把 `refs.db` 从默认 rollback journal 改成 WAL 后，8 视图 create/unlink **1264/1213 → 2513–2585/1686–1717**、1 视图 **1416/1405 → 2565–2654/2585–2714**（三次复跑区间；同步口径：仍是单写者、仍与节点行同事务）。剩余空间参考：临时把账本写改成 no-op 时 create **~10.5k/s**，即「共享账本的提交」仍是元数据写的主成本，详见 [§13.3](#13-·-数据处理：布局--条带--gc--备份迁移-·-进阶)。
- **chunked read 去拼接拷贝（`cargo test --release --test chunked_read_bench -- --ignored --nocapture` 可复跑，每轮独立进程）**：读同一个 256 MiB 对象，**峰值 RSS 527 → 271 MiB**（旧路径 = 逐片 `Vec` 256 MiB + 拼接目标 256 MiB，新路径只有目标缓冲）；回环 page-cache 下 **40ms**（旧路径 185ms，其中含逐片重入公共分发 ≈ 23ms 与拼接拷贝 ≈ 120ms），字节校验和严格相等。
- **元数据迁移规模**：集群档实测——5,052 节点视图 `export` **0.07s** 产出 1,161,499 B、`import` **0.53s**（含账本重建），起服务挂载后 **0.22s** 枚举完 5,000 个文件，与数据量无关；`bash .build-bin/perf_migrate_scale.sh` 可复跑（§14.8.2）。
- **数据面 CPU 地板（单 data-server 进程，回环 + page cache，`bash .bneck/probe_ds_cpu.sh` 可复跑）**：写 1 客户端/8 流 **1.04 → 0.92** CPU-s/GiB、4 客户端/32 流 **1.28 → 1.07**；读 1 客户端/8 流 **0.40 → 0.32**、3 客户端/24 流 **1.04 → 0.89**（同机先后两次构建对照：帧改 `writev` + 客户端写负载不再复制 payload）。换算：约 1 核支撑 1 GiB/s 写、读的每字节成本更低——`CPU` 不是第一道墙，**先撞 fd 预算与网卡，其次才是 CPU**。fd 侧另有回归探针 `bash .bneck/probe_fd_emfile.sh <二进制>`：`ulimit -n 512` 下 2 万对象全程 fd 稳定在 ~170，无 EMFILE。
- **新鲜度上界**：默认推送失效下 A 写 B 见 <500ms（freshness 套件 100 行追加/截断/反读三类场景实测，§12）。
- **未做声称的领域**：全部验证在 127.0.0.1 回环完成，真实多机/fio 级基准未跑——拓环境后数字需重测才可写入结论（§23）。

> **反模式提醒**：把 `--stats` 报告当吞吐声明（它是分段延迟排障工具）；在回环上声称条带收益；用放大 TTL 代替失效推送去“优化”多写场景（新鲜度窗口会拉长到 TTL）；盲目加 `--threads` 而不看拐点。每一条都对应 §23 的诚实边界，套件与 bench 脚本是它们的可验证反驳/证实通道。

[← 上一章**§20 内部机制与扩展**](#20-·-内部机制与扩展开发-·-专家) · [下一章 →**§22 命令速查**](#22-·-命令速查-·-全员速查)

## APPENDIX · 速查与边界

命令速查与工程诚信边界：查阅用，不必通读。

## 22 · 命令速查 · 全员速查

### 22.1 一张大表：同一件事，SQLite 与 PG 怎么写（treedb 档见表下注）

中间两列是**能在这一档直接跑的命令**（省掉共同的凭据参数），最后一列只标“只有一档能做”与“落点不同”。功能面是否对齐由 [§15](#15-·-运维与验证：日志--监控--排障--回归-·-进阶) 的 20 行矩阵测量，这里回答的是**怎么写、去哪跑**。

| 要办的事 | SQLite（默认） | PostgreSQL | 只有一档能做 / 落点不同 |
| --- | --- | --- | --- |
| 建基视图（物理树） | `view --meta-dir D create --view V` | `view --meta-store postgres://… create --view V`（多实例注册表可加 `--pg-instance NAME` 钉住，§24.4） | 只换树所在的存储 |
| 预建目录层级 | `view create --view V --manifest M`（或 `init --manifest M`） | 建树后 `view import --view V --in dump` | manifest 是本地 seed；远程库只能装 dump |
| 派生透镜 | `view --meta-dir D define --name lens_V --base B --rules F` | `view --meta-store postgres://… define …` | 定义落点：SQLite `nested` 默认 `meta/<基>/V.layout`（`flat` `meta/views/*.layout`）/ PG `grovefs_control.view_defs` |
| 纯别名 | `view --meta-dir D alias --name bias_A --real R` | 同左，换 `--meta-store` | 同上（两档定义各落自己的控制面存储） |
| fork（独立元数据树） | `view --meta-dir D fork --name X --base B` | `view --meta-store postgres://… fork …` | 两档都是单事务整树复制（同事务订账本）；多实例档可加 `--pg-instance S` 把树钉到分片，账本持有仍记基视图所在实例（§24.4） |
| 接枝 graft | `view --meta-dir D graft --name F --src B --map PLAN` | `view --meta-store postgres://… graft …` | 装得下一个事务就一个事务 |
| 导出元数据 | `view --meta-dir D export --view V --out F` | `view --meta-store postgres://… export …` | JSONL 格式两档一致（不含字节） |
| 导入元数据 | `view --meta-dir D import --view V --in F [--as-fork B]` | `view --meta-store postgres://… import …` | 同一份 JSONL 两档通用，无需为某一档再拆 dump |
| 重建跨视图账本 | `refs --meta-dir D rebuild` | `refs --meta-store postgres://… rebuild` | 都是读树重算，静止时跑；PG 多实例逐实例重算后求和（§24.4） |
| 把已存在视图搬到另一实例 | —（每视图本来就只有一个家） | `view --meta-store file:REG move --view V --pg-instance NAME [--keep-source]` | **仅多实例 PG 档**：四步切换 snapshot→build→flip→retire，回退与守卫见 [§24.5](#245-切换机制：把已存在的视图搬到另一实例（-·-view-move-·-）) |
| 删基视图（连字节） | `view --meta-dir D rm --name V --base --data-dir R` | `view --meta-store postgres://… rm --base …` | PG：销账 + `DROP SCHEMA` 一个事务 |
| 扫孤儿对象 | `gc --meta-dir D --data-dir R [--apply]` | `gc --control-server H:P --data-servers A [--apply]` | 就地 `--data-dir` 形态**只有 SQLite**（树与字节同机） |
| 用量统计 | `du --meta-dir D --data-servers A --total` | `du --meta-store postgres://… --data-servers A --total` | 名字不存在时两档同一句 `no tree for view …` |
| API key / 调用审计 | `apikey --meta-dir D list\|calls` | `apikey --meta-store postgres://… list\|calls` | 落点：`api_keys.db` / `grovefs_control` |
| 原生 HA | `meta-server --role primary --peer ADDR [--witness W]` | —（交给 PG 流复制 / PITR） | **仅 SQLite**；PG 与 `--role/--peer` 互斥 |
| 纳管盘上目录 | `grovefs import --view V --source DIR` | `grovefs import --meta-store postgres://… --view V --source DIR --data-dir R` | 三档都能跑，但都要求**执行机持着数据根**：节点写进各自后端，字节一律硬链进本机 `--data-dir/blocks/` |
| 起元数据服务 | `meta-server --meta-dir D --listen …` | `meta-server --meta-store postgres://… --listen …`（PG 下 `--meta-dir` 可省，服务端本地不落权威数据） | 客户端与挂载命令两档完全一样 |

> **只有 2 处不一样**：两处“只能 SQLite”（原生 HA、就地 `gc`）。目录纳管 `grovefs import` 三档都能跑，但字节始终落执行机的 `--data-dir/blocks/`，所以它跟就地 `gc` 一样只在持数据根的那台机上跑。其余命令都是**同一个名字、同一套参数，只换 `--meta-store`**；定义/key/审计两档各落自己的控制面存储（SQLite 本地文件、PG `grovefs_control`），同一条纪律。

> **treedb 档这一列怎么写**（实验性，需 `--features treedb` 构建）：寻址旋钮是 `meta-server --meta-store treedb://host:port[,host:port]`，而**离线命令不吃它**——`view`/`mcp`/`refs`/`du`/`gc` 带这个 URI 当场拒（只有 `meta-server` 驱动引擎），所以本表左两列在 treedb 档合并成一列：**全部治理走 `--control-server H:P --api-key '<id>:<secret>'`**（§14.9.2），形状与 PG 档远程臂逐字相同。落点则与 SQLite 档近似同构、但不完全：lens/别名/fork 定义与服务端本地控制面文件同在 `<meta-dir>`（`meta/<基>/*.layout` 与 `meta/_control/{api_keys,web_accounts}.db`）——**那一档没有本地 `refs.db`**，持有数由引擎逐 op 维护；锁的形状也不同：`lock_op` 直接回 `EPERM`（`treedb locks are per-inode, not per byte-range; POSIX record locks are not served here`，`flock` 在该档可见地失败），引擎账本的 `bytes` 恒为 0（size 权威在数据面），容量规划问 `du --view V --meta-server H:P --data-servers A`（离线 `du --meta-store treedb://…` 与 `view`/`refs` 同一句点名拒绝）而不是问引擎，**只有树**住在引擎 `treedb-server --dir` 的目录里；基视图与 fork 有物理树、派生与别名没有实体（§8.3）；treedb 档的 fork **建得出、列得出、删得掉、也挂得上**（挂载后结构写放行、内容 `EROFS`），`graft`/`view export`/`view import`/`gc`/`refs rebuild` 在该档各引原文拒绝（§14.9.2）。这一档**有实例注册表**（`<meta-dir>/treedb_instances.conf`，每行 `name = host:port`，网页控制台的 **Storage** 页增删改（`storage.*`，admin），启动时把 `--meta-store` 的 serving 地址收养进来、其余行只是台账），但**没有放置表**——新树只在 `--meta-store` 那组地址里挑最闲的可写引擎，`view move` / `--pg-instance` 属 PG，也拒绝 `--role standby / --peer / --witness`；就地 `gc --data-dir` 不可用（`gc` 带 `treedb://` 被当场拒），回收走 `gc --data-servers`；目录零拷贝入库反而可跑——`grovefs import --meta-store treedb://… --source DIR` 把节点经引擎的 POSIX 元数据 ops 写进该名被放置的那个实例，字节仍硬链进执行机的 `--data-dir/blocks/`。

### 22.2 常用命令速查（按任务）

| 目的 | 命令 |
| --- | --- |
| 挂载（唯一的挂载形态） | `grovefs mount --view U -m MP --manager H:PORT --roster-key-file F [--deployment NAME] [--token T] [--api-key ID:SECRET] [--ro] [--no-cache] [--threads N] [--run-as-uid N] [--layout F] [--stats [--stats-file F] [--stats-interval S]] [--foreground\|--log-file F]`(默认转后台,挂载点就绪即返回；两个坐标只从 manager 的签名 roster 解析——不给 `--manager`/`GROVEFS_MANAGER` 或 `--roster-key-file` 就 fail-closed 拒挂；手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除，见 [§4.2](#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址)) |
| 显示规则文件 | 每行 `hide <src>` / `only <src>` / `map <src> <dst>` / `link <src> <dst>`(`#` 注释，绝对路径，见 §14.5) |
| 创建基视图(物理树) | `grovefs view --meta-dir D create --view V [--manifest F]`(显式立一棵真实存储树；PG 换 `--meta-store postgres://…`（多实例注册表可加 `--pg-instance NAME` 钉住，[§24.4](#244-多实例：实例注册表--视图放置)），其余参数原样，§22.1；**只有基视图的删除才真正回收底层字节**——跨视图引用账本归零才物理 GC，见 §13.3/§14.6) |
| 视图搬家(多实例 PG) | `grovefs view --meta-store file:REG move --view V --pg-instance NAME [--keep-source]`(四步切换 snapshot→build→flip→retire；回退、守卫、扩容流程见 [§24.5](#245-切换机制：把已存在的视图搬到另一实例（-·-view-move-·-）)) |
| 单视图连接池旋钮(PG) | `grovefs view --meta-store postgres://… pool --view V [--write FLOOR[:MAX]] [--read FLOOR[:MAX]] [--idle-secs N] [--inherit]`(不带旗标即查看；声明落在该视图自己 schema 的 `ctrl` 表，随 `view move` 迁移，下一次引擎 open 生效，见 [§24.1](#241-连接经济学：暖地板与保留上限，与三条解法)) |
| 定义派生视图 | `grovefs view --meta-dir D define --name lens_V --base B --rules F`(存于 `D/meta/B/V.layout`（nested 默认，嵌基目录；`flat` `D/meta/views/V.layout`；PG 落 `grovefs_control.view_defs`），`mount --view V` 即得形状，虚拟视图挂载只读、写走基名 `B`，见 §14.6) |
| 定义纯别名 | `grovefs view --meta-dir D alias --name bias_A --real R`(公开名 1:1 映射真实视图：`A` 全树可写，`R` 不可直挂，见 §14.8) |
| 泄露后轮换公开名 | `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A`(先写后删零窗口：`A` 失效、`R` 全程不可直挂，见 §14.8) |
| 创建 fork 视图(可整理、不可上传) | `grovefs view --meta-dir D fork --name V --base B`(把基视图目录项复制成独立元数据树；结构可写、内容 EROFS，字节经账本共享；`rm` 连自己的树一并删并重建账本；PG 多实例可加 `--pg-instance S` 落分片，账本持有仍记基视图所在实例，[§24.4](#244-多实例：实例注册表--视图放置)；见 [§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork)) |
| 只交付基视图的一小部分并改名(空 fork + 接枝) | MCP `fork_view {"name":"F","base":"B","seed":false}` 只建空树根 → `graft_view {"name":"F","map":"<src>⇥<dst>"}` 按计划装入任意目录、逐条改名(源为目录则连整棵子树)；字节零复制、装得下一个事务就整份计划一个事务。CLI 形态 `view fork --empty` / `view graft --map PLAN\|-` 与 MCP 工具同参数、同文案；动作细节见 [§14.8.1](#1481-fork-视图：独立元数据树，结构可写、内容只读：-·-grovefs-view-fork) |
| 导出/导入单视图元数据(迁移) | `grovefs view --meta-dir D export --view V --out F [--force]`(宿主无关 JSONL，不含字节) / `grovefs view --meta-dir D import --view V --in F [--replace] [--as-fork B]`(原子替换，保留 id/inode/硬链接/权限；字节另拷 `blocks/`，见 §14.8.2) |
| 列出/删除视图定义 | `grovefs view --meta-dir D list` / `grovefs view --meta-dir D rm --name V`(派生/别名/fork 同目录同命令；派生与别名只删定义，fork 连自己的元数据树一并删，另列出未定义的裸基视图，见 §14.8.1) |
| 删整个基视图(连字节回收) | `grovefs view --meta-dir D rm --name V --base [--data-dir R]`(删 `meta/V/V.db`+WAL/SHM、`refs rebuild` 重建账本、回收零其他视图持有的字节;受治名/依赖定义/本机活挂载均拒绝，PG 档走同一条命令（销账 + `DROP SCHEMA` + 字节回收），见 §14.8.3) |
| 智能体接口(MCP) | `grovefs mcp --meta-dir D [--require-api-key]`(stdio JSON-RPC：由 MCP 客户端作为子进程拉起，提供治理八工具 `list_views`/`define_derived_view`/`alias_view`/`fork_view`/`graft_view`/`remove_view`/`preview_rules`/`validate_definition` + 只读探查两工具 `list_view_tree`/`get_view`，规则内联文本；与 `grovefs view` 同校验同文案，控制面 only；同一治理另经 `resources/*`/`prompts/*`/`completion/complete`/`logging/setLevel` 常用方法面暴露；`--require-api-key` 可选地为**读写治理状态的方法**上 API key 门并记录调用审计，见 §14.9/§14.9.1) |
| API key 与调用审计(含视图绑定/只读) | `grovefs apikey --meta-dir D create --label L [--for any\|mcp\|mount\|admin] [--owner ACCT] [--view V] [--ro] [--note TEXT] [--ttl DUR]` / `list [--view V] [--label S] [--owner S] [--scope S] [--note S]` / `revoke --id ID`(支持唯一前缀) / `rotate --id ID`(同一 id 重铸 secret，绑定与审计全留) / `secret --id ID`(从库里读回已存的副本，需 wrap 材料) / `set-ro --id ID [--rw\|--ro]` / `calls --limit N`(默认 20) / `update --id ID [--note TEXT] [--ttl DUR]` / `purge --before DUR [--dry-run]`：铸造/列表/读回/撤销/轮换/翻只读/回读审计/改台账/按龄清审计，鉴权只认 SHA-256 摘要、明文在 `create`/`rotate` 回显一次并以可逆密文存留一份、`list` 的 key 列是入库的头尾指纹（不是运行时从明文算的），带 scope/view/rw/created/last_used/expires/revoked/note 列并可按 label/owner/scope/view/note 过滤，过期的行单列标 `EXPIRED`（行仍列出、鉴权已拒）；`--view` 绑定单一视图、`--ro` 服务端强制只读、`--ttl` 的期限由服务端在每次鉴权时比较（`update --ttl` 是过期 key 的恢复路径，对 revoked id 拒改）；配合 `grovefs mcp --require-api-key` 门住读写治理状态的方法，或 `meta-server`/`data-server --require-api-key` 门住挂载入口；每次调用与每次挂载连接都落控制面（SQLite:`meta/_control/api_keys.db`；PG:`grovefs_control`），撤销封停活挂载，见 §14.9.1 |
| 跨视图引用账本重建 | `grovefs refs --meta-dir D rebuild`：按现存视图树重算 `meta/_control/refs.db` 的 holder 计数(§13.3)，归位被 out-of-band 删库(`rm meta/x/x.db`、新 `--home`)遗留的高估；两档都支持，健康库无需重建：PG 用 `grovefs refs --meta-store postgres://… rebuild`（重写 `grovefs_refs.holders`），都是读树重算、静止时跑（§13.3/§16.8） |
| 排查/回收孤儿对象(离线) | `grovefs gc --meta-dir D [--data-dir R] [--apply] [--older-than 24h] [--json]`：默认只扫描(最大的孤儿 / 账本仍持有的键 / 被跳过的项)；`--apply` 要求本存储无活挂载、本机无 grovefs 进程；永不删账本仍持有的键(先 `refs rebuild`)；就地形态是 SQLite 独有（PG 拒绝、报文本点名替代路径），远程形态 `gc --control-server … --data-servers …` 两档通吃，见 [§16.8](#168-容量与回收的实话--变更后回归) |
| 导入存量目录 | `grovefs import --view V --source DIR [--prefix P] [--data-dir R] [--meta-store URI] [--dry-run]`(同盘硬链接零拷贝，重跑增量；在存储机执行；三档都吃——节点写进 `--meta-dir`/`--meta-store` 所指后端，字节硬链进本机 `--data-dir/blocks/`，细节见 [§14.7](#147-存量数据零拷贝导入：-·-grovefs-import-·-，目录原地不动)) |
| 卸载 | `grovefs umount -m MP` |
| 数据服务 | `grovefs data-server --listen IP:PORT --data-dir DIR [--token T] [--require-api-key [--meta-dir D]]`(`--meta-dir` 默认取首个 `--data-dir`) |
| 元数据服务(默认 SQLite) | `grovefs meta-server --meta-dir D --listen IP:PORT [--token T] [--require-api-key] [--role primary\|standby --peer ADDR [--sync-repl] [--witness ADDR[,ADDR...]]]` |
| 元数据服务(PostgreSQL 后端) | `grovefs meta-server --meta-store postgres://user:pw@host:5432/dbname --listen IP:PORT`（PG 下 `--meta-dir` 可省；与 `--role standby / --peer / --witness` 互斥） |
| 开远程治理口(任意机器管同一份元数据) | `grovefs meta-server --meta-dir D --listen IP:PORT --control-listen IP:PORT [--meta-store URI]`(第二个端口只跑治理动词、只认 `admin` key、逐调用审计；首把 admin key 在持盘主机 `apikey create --label L --for admin --owner ACCT` 铸造，见 [§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-)) |
| 起网页管理台(账号 + 基视图授权) | 安装期播种：`meta-server … --control-listen H:P --admin-user A --admin-password-file F`（仅账号表为空时生效）；起服务：`grovefs web --control-server H:P --api-key-file K [--listen 127.0.0.1:8787]`；headless：`web account create\\|list\\|passwd\\|role\\|disable\\|enable\\|rm`、`web grant add\\|rm\\|list`（见 [§14.9.3](#1493-浏览器里管视图与密钥、给账号划基视图：网页管理台-·-grovefs-web-·-)） |
| 远程治理(发账号密钥、不发数据库密码) | `grovefs view --control-server H:P --api-key ID:SECRET create\|define\|alias\|list\|rm\|fork\|graft\|export\|import` / `apikey --control-server … list\|create\|revoke\|rotate\|set-ro\|calls\|update\|purge` / `refs --control-server … rebuild` / `gc --control-server … --data-servers …`(env `GROVEFS_CONTROL_KEY` 可代 `--api-key`；只有 `scan`/`lease` 仍须在持盘主机，见 [§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-)) |

### view 系参数全表（兑现 §10 的指针）

| 参数 | 干什么 | 用于 | 详见 |
| --- | --- | --- | --- |
| `--meta-dir D` | 控制面/元数据根 | 所有 `view`/`apikey`/`mcp`/`refs` 子命令(env `GROVEFS_META_DIR`) | §5 |
| `--meta-store URI` | PG 直连(控制面随元数据后端)，形如 `postgres://…` | `view`/`apikey`/`mcp`/`meta-server`/`refs`/`du` | §11.2 / §22.1 |
| `--control-server HOST:PORT` | 改走远程治理口(`meta-server --control-listen`)，本地不碰存储；与 `--meta-dir`/`--meta-store` 互斥 | `view`/`apikey`/`refs` | §14.9.2 |
| `--api-key ID:SECRET`(治理) | 治理口的 `admin` scope 账号密钥(env `GROVEFS_CONTROL_KEY`，再回退 `GROVEFS_API_KEY`) | 配 `--control-server` | §14.9.2 |
| `--view V` | 建树名 / 导出对象 | `create`、`export` | §14.5 / §14.8.2 |
| `--manifest F` | 种子清单(`name⇥content`) | `create`(同 `init --manifest`) | §3 |
| `--name V` | 受治名(派生/fork/别名/删除目标) | `define`、`fork`、`alias`、`rm`、`graft` | §14.6–§14.8 |
| `--base B` | 物理基树名 | `define`、`fork` | §14.6 |
| `--empty` | fork 只建空根，等 `graft` 填 | `fork` | §14.8.1 |
| `--rules F` | 规则文件(`hide/only/map/link`) | `define` | §14.6 / §14.11 |
| `--real R` | 别名指向的真实视图 | `alias` | §14.8 |
| `--retire bias_A` | 先写后删轮换旧别名(零窗口) | `alias` | §14.8 |
| `--map F\|-` | 接枝计划文件(`-` = stdin) | `graft` | §14.8.1 |
| `--src V` / `--dest D` / `--skip-existing` | 取条目来源(默认 fork 的基)/无 TAB 行的目标目录 / 跳过已存在名 | `graft` | §14.8.1 |
| `--out F` / `--force` | 导出文件 / 覆盖 | `export` | §14.8.2 |
| `--pg-instance NAME` | 多实例 PG 档：`create` 钉住放置实例；`move` 指定目标实例 | `create`、`move` | [§24.4](#244-多实例：实例注册表--视图放置) / [§24.5](#245-切换机制：把已存在的视图搬到另一实例（-·-view-move-·-）) |
| `--keep-source` | move 切换后保留源 schema 作回滚点（反向 move 幂等复用副本） | `move` | [§24.5](#245-切换机制：把已存在的视图搬到另一实例（-·-view-move-·-）) |
| `--in F` / `--replace` / `--as-fork B` | 导入文件 / 替换旧树 / 记为 fork | `import` | §14.8.2 |
| `--base`（rm）/ `--data-dir R` | 删整棵基树 + 回收无人持有字节 | `rm` | §14.8.3 |

### 按功能分组 · 学习 / 练习清单

上面是全参数速查表；这份按「功能角色」重组，方便从零练手。每条都可在 [§2](#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础)（本机 5 分钟）或 [§5](#5-·-手把手部署（生产环境，从零到验收）-·-入门)（三机 systemd）里直接跑；配好 [§9](#9-·-命令瘦身与配置-·-零基础可读) 的环境变量 / 配置文件后，长命令能缩成一行（如 `grovefs du --view alice`）。

| 功能 | 命令 | 一句话作用 |
| --- | --- | --- |
| **① 两个守护进程 —— 数据面 / 元数据面** |  |  |
| 起数据服务 | `grovefs data-server --data-dir DIR[,DIR] --listen IP:PORT [--token T]` | 把本地磁盘当对象存储对外服务；逗号列表 = 多盘条带 |
| 起元数据服务 | `grovefs meta-server --meta-dir D --listen IP:PORT [--token T] [--role primary\|standby --peer ADDR [--sync-repl] [--witness ADDR]]` | 供多个经 `--manager` 解析坐标挂载的客户端共享的中心元数据；原生主备 HA 仅 SQLite——`--role/--peer/--witness` 与 `--meta-store`（PG）互斥，那两档把可用性交给自己系统（§5.8/§5.9） |
| **② 跑起来 —— 建视图 → 挂载 → 卸载** |  |  |
| 挂载 | `grovefs mount --view V -m MP --manager H:PORT --roster-key-file F [--deployment N] [--ro] [--no-cache] [--cache-ttl S] [--run-as-uid N] [--threads N] [--layout F] [--stats] [--foreground]` | 把视图挂到本机目录；两个坐标只从 manager 的签名 roster 解析，缺 `--manager`/`--roster-key-file` 直接 fail-closed 拒挂（手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除，§4.2） |
| 卸载 | `grovefs umount -m MP` | 卸载一个挂载点 |
| **③ 视图治理 —— 正本 / 滤镜 / 门牌 / 复印册（都走 `view`，`--meta-dir` 须放子命令**之前**；PG 把 `--meta-dir D` 换 `--meta-store <URI>`，命令字面两档相同，§22.1）** |  |  |
| 建基视图（正本） | `grovefs view --meta-dir D create --view V [--manifest F]` | 立一棵真实存储树；**只有基视图的删除才真正回收字节** |
| 列视图 | `grovefs view --meta-dir D list` | 列出 base / lens / fork / alias 各形态与其读写性 |
| fork（复印册） | `grovefs view --meta-dir D fork --base B --name N` | 独立元数据树 + 内容字节共享：结构可写、内容只读（EROFS） |
| define（滤镜 lens） | `grovefs view --meta-dir D define --base B --name lens_N --rules F` | 服务端定义只读形状（`hide/only/map/link`），挂载即得该形状 |
| alias（门牌） | `grovefs view --meta-dir D alias --real R --name bias_A [--retire bias_OLD]` | 公开名全树可写、真实名不可直挂；`--retire` 零窗口轮换 |
| graft（接枝） | `grovefs view --meta-dir D graft --name N --src S [--dest DIR] --map PLAN\|-` | 向 fork 装入条目并改名 / 换目录，装得下一个事务就一个事务（超出按预算分批）、零字节复制 |
| 导出 / 导入（迁移） | `view --meta-dir D export --view V --out F` / `import --view V --in F [--as-fork B]` | 单视图元数据 JSONL（宿主无关，不含字节；字节另拷 `blocks/`） |
| 删视图 | `grovefs view --meta-dir D rm --name N [--base] [--data-dir R]` | 删定义；`--base` 连整棵基树并回收无人持有的字节 |
| **④ 用量与运维（免 FUSE，直连后端）** |  |  |
| 用量 | `grovefs du --view V [--total]` | 子树字节汇总，输出兼容 `du`；跨节点条带下也准确；直连形态两档：PG 用 `--meta-store <URI>` + `--data-servers`，或统一走 `--meta-server`（§13.5） |
| 离线 GC | `grovefs gc --meta-dir D [--data-dir R] [--apply] [--older-than 24h]` | 审计 / 回收孤儿对象（默认只扫描，永不删账本仍持有的键）；就地形态 SQLite 独有，远程形态两档通吃（§16.8） |
| 账本重建 | `grovefs refs --meta-dir D rebuild` | 视图库被外部 `rm` 后重算跨视图引用计数；PG 用 `refs --meta-store <URI> rebuild`（§13.3） |
| 纳管存量目录 | `grovefs import --view V --source DIR [--data-dir R] [--dry-run]` | 把盘上已有目录零拷贝纳入某视图（同盘硬链接）；三档都吃，但字节落本机 `--data-dir/blocks/`，所以跑在持数据根的机上（§14.7） |
| **⑤ 权限与智能体接口** |  |  |
| API key | `grovefs apikey --meta-dir D create --label L [--for any\|mcp\|mount\|admin] [--owner ACCT] [--view V] [--ro]` / `list [--view V] [--label S] [--owner S] [--scope S]` / `revoke --id ID` / `rotate --id ID` / `set-ro --id ID` / `calls --limit N` | 铸造 / 列表（可过滤）/ 撤销 / 轮换 secret（保 id 与绑定）/ 只读翻转 / 审计；`--view` 绑定单视图、`--ro` 服务端强制只读；寻址旋钮随后端（`--meta-dir` ↔ `--meta-store <URI>`，§14.9.1） |
| MCP（供智能体） | `grovefs mcp --meta-dir D [--require-api-key]` | stdio JSON-RPC 暴露视图治理，与 `grovefs view` 同校验同文案；PG 换 `--meta-store <URI>`（§14.9），treedb 档由 `--features treedb` 构建直接吃 `treedb://`（`docs/mcp_treedb.md`） |
| **⑥ 环境变量 / 配置文件（填默认、不覆盖显式 flag，详见 [§9](#9-·-命令瘦身与配置-·-零基础可读)）** |  |  |
| 客户端默认值 | `GROVEFS_META_SERVER` · `GROVEFS_DATA_SERVERS` · `GROVEFS_META_DIR` · `GROVEFS_META_STORE` · `GROVEFS_TOKEN` | 写在 `~/.config/grovefs/grovefs.conf`（0600）或 env；`mount`/`du` 的地址回退到它们 |
| 无 env 回退者 | `grovefs view` · `grovefs apikey` | 控制面必须显式给 `--meta-dir`（或 `--home`）；交互可用 shell 助手注入 |

> **建议练手顺序**：① 本机最小集群 `view create`→起两服务→`mount`→`du`→`umount` 建手感 → ② 用 `mount --ro/--no-cache/--cache-ttl` 体会缓存与一致性 → ③ `view fork / define / alias` 三种治理的差异（结构可写 / 只读形状 / 全树可写改名）→ ④ `du / gc / refs rebuild` 运维 → ⑤ `apikey / mcp` 权限与智能体接入。

[← 上一章**§21 调优方法论**](#21-·-性能调优方法论-·-专家) · [下一章 →**§23 诚实边界**](#23-·-诚实标注的边界-·-全员必读)

## 23 · 诚实标注的边界 · 全员必读

以下为本项目遵循“工程诚信”原则明确标注的限制，而非隐藏假设。每一条都对应代码里的实现或明确的未实现项。

#### 传输、HA 与验证

- **传输协议**：当前为自定义 TCP 帧，非 gRPC。gRPC(tonic/prost)已过 go/no-go 闸门评估（GO，tonic 0.14 免 protoc），但完整集成**有意延后**——独立可弃的末位项，现协议已正确且被测。
- **HA**：RPO ≈ 500ms（async；`--sync-repl` 可降到 0）。真 fencing 依赖第三方仲裁：`--witness` 多数派仲裁且 **fail-safe**——仲裁多数派不可达时冻结写而非盲升，primary 持有界租约，双写窗口收敛到租约安全余量内；仅严格两节点**不配 witness** 时仍无法防脑裂、窗口不封顶（CAP 硬边界，黑洞 socket 段 13(b) 实测）；**分区 ≠ 宕机**：写路径与提升都有读超时兜底（实测 4.11s / 2.80s），async tick 失败不再静默（`ha peer heartbeat failures` + 首刻告警 + 20s 节流）。详见 §18。
- **条带**：单条饱和链路无吞吐增益，价值在多节点聚合容量；真实多机链路须重测后才可声称收益。
- **验证环境**：全部在 127.0.0.1 回环(模拟 LAN)验证，尚未做真实多机与 fio 级基准。

#### 权限与身份

- **uid 归属**：客户端上报 uid 属 **advisory**（可伪造或 `--run-as-uid` 覆盖），只记进锁仲裁与审计，**从不作为访问控制门**；集群准入由 `--token`／`--require-api-key` 把关，树选择与读写由 key 的 `--view`/`--ro` 服务端逐 op 强制（只读 key 连 `flock` 也拒——锁 op 归写意图）。

#### 显示与视图治理

- **显示透镜 `--layout`**：是**显示层定制而非安全边界**——直挂同一 view 仍见全树，硬隔离用独立 view + token / 视图绑定 key；向纯合成目录创建/重命名进入返回 `EPERM`、撞透镜已显示名返回 `EEXIST`、`only` 白名单外不可写；symlink 目标文本不改写；共享 meta-server 下合成目录条目失效推送可能不命中透镜坐标(建议 `--no-cache`)；规则限同一 view 内部重排，不支持跨 view 引用。
- **服务端派生视图 `grovefs view`**：**一律只读挂载（硬契约）**——形状集中治理、只分发不修改，写只属于基名视图。三层强制：`M_OPEN` 协商内核 RO → 客户端 `EROFS`；服务端逐 op 门禁回 `E_NOTPERM`；本地 `--home` 挂载同判。需要**可写**的自定义形状，用客户端自备的 `mount --layout` 透镜（§14.5，直写真实条目）。**不是安全边界**：直挂基名仍见全树。其余：`define` 替换**热生效**（≤2s 免重挂）；`view rm` 不热作用（已挂者保持旧形状到重挂）；换形时旧虚拟 ino 的合成路径/fd 可能落回 `ENOENT`，真实条目 inode 稳定；不嵌套、不得与基同名、不得遮蔽物理 db。控制面：SQLite 落 `<name>.layout`（nested 嵌基目录、flat 在 `meta/views/`），PG 随 `grovefs_control.view_defs` 复制（无本地文件）。详见 §14.6。
- **服务端纯别名 `grovefs view alias`**：与派生视图的正反面——别名挂载全树**可写**，真实名被治理后**不可直挂**（本地与服务端均拒）。单跳解析、每 `M_OPEN` 重扫整个 `meta/`（nested 定义嵌在真视图目录、flat 在 `views/`）；拒别名链/派生目标/一真实名多别名；`import` 拒别名目标；删别名仅影响**新**挂载。改名不是安全机制，硬边界仍是 token + 可撤销 api-key。详见 §14.8。
- **fork 视图 `grovefs view fork`**：**复制目录项**（保留 ino/硬链接）成独立元数据树，字节经跨视图账本共享；**结构写放行、内容写 `EROFS`**——但这是**客户端门**（绕过 FUSE 直连 data-server 的 raw 协议仍可写字节，硬边界仍是 token + API key）。基必须是**同一存储里的物理视图**（SQLite 本地 `meta/<base>/<base>.db`、PG 的一个 `grovefs_v_<hex>` schema——`fork`/`graft` 两档同契约，各在自己的存储里整树复制；treedb 档把 fork 树种在引擎里，`M_OPEN` 也向引擎逐台问名（`find_tree_home`），所以该档 fork 一样挂得上、语义同另两档；被拒的只有 `graft`）；`alias` 拒指向 fork；`import` 拒 fork 目标；`view rm` 删 fork 的树并 `refs rebuild`，已挂载的 fork 保持已解析的名字到重挂。由 `fork` 套件 76 条断言证明（含 `--empty` 与 `view graft`）。详见 §14.8.1。
- **元数据导出/导入 `grovefs view export / import`**：只搬 **元数据树**，内容字节需另拷 `blocks/`；导出是宿主无关 JSONL（无绝对路径/设备号/主机名/宿主 inode），可跨机器、也可跨后端（SQLite 文件树 ⇄ PG schema）迁移。导入先建临时树再原子 `rename`（SQLite 档），PG 档整体在一个事务里写入、被拒的 dump 不留半成品；完成后更新跨视图字节账本，保留 id/inode(硬链接)/mode/uid/gid/时间/symlink 文本，并把分配器水位抬到导出最大值。**边界**：虚拟名(别名/派生)无自己的树，拒绝导出（导其物理基）；**treedb 档整档拒绝**导出与导入——引擎自己的 `treedb snapshot` 就是这些树的持久转储（[§14.9.2](#1492-任意机器治理同一份元数据：远程治理面-·---control-listen-·--·---control-server-·-)）；`--as-fork` 两档均由服务端记录 `fork <base>` 定义（`xfer` 套件两档实证）；跨库 fork 的 dump 只带树的名字空间：在目标存储 `import --as-fork B` 回放成同库 fork（账本家在导入实例），不回放 `ledger_instance`；整库级备份另用 `pg_dump`/逻辑复制（PG）；多盘 `--data-dir` 与条带 `s<N>:` 属**数据分布**——目标机需保留相同 root 数量/顺序或相同 data-server 数量/顺序，否则会映射错/明确拒绝；整目录冷拷会把 HA `epoch` 带过去，旧主必须先停。由 `migrate` 套件 74 条断言与 `xfer` 套件 96 条断言（含双向 `diff` 判据）证明。

#### 智能体接口与凭据

- **智能体接口 `grovefs mcp`**：把视图治理以 MCP 工具暴露，与 `grovefs view` 共用同一套库函数（**一个契约、两个入口**，校验/拒因文案/落盘动作逐字节相同），智能体做不出 CLI 做不出的事、也绕不过任何守卫。**控制面 only**：不挂载、不读不写数据；默认信任能启动此进程的调用方，跨网准入仍由 token / API key 负责（可用 `--require-api-key` 设门）。已覆盖 2025-06-18 协议的常用方法面（手写 JSON-RPC，未引框架 crate）；客户端通知一律静默；读面复用同一套渲染器，与工具逐字节一致。**未做**：资源订阅与各面 `listChanged` 推送（均声明 `false`）。详见 §14.9。
- **可撤销凭据 `grovefs apikey` + `--require-api-key`**：它是**入口门**而不是隔离墙——认证“哪个调用方开了哪扇门”（scope 分隔 `mcp`/`mount`，每次连接/调用归属到具体 key），但不改变治理语义本身；“谁能碰哪棵树、读写还是只读”由 `--view`/`--ro` 在服务端逐 op 强制。复证是 **op 驱动**，撤销封停边界是“首个服务端往返”。两面门都是 **opt-in**；`--token` 与它可叠加（两道都得过）；`data-server --meta-dir` 默认取首个 `--data-dir`，分盘部署必须指对（指空 fail-closed）。鉴权只认 `secret_hash`（SHA-256），库里另存一份要 store key 才开得动的可逆副本，`apikey secret --id ID` 读回它；副本开不动的旧行用 `apikey rotate` 重铸（同一 id、绑定不变），要立即封杀用 `revoke`。详见 §14.9.1 与 [§6.8 撤销演练](#6-·-六个场景：照着抄即可-·-入门)。

#### 数据导入与后端

- **零拷贝导入 `grovefs import`**：硬链接要求源与 `blocks/` 同文件系统（跨盘自动退化为独立拷贝并如实计数）；外部工具以 **rename/替换写**更新源文件（vim 默认行为）时，视图侧保持旧 inode 的最后内容，需对新内容重跑 import（已有名字跳过，可换 `--prefix` 强制重登记）；symlink/特殊文件有意跳过；单文件不走 ≥16MiB 跨 server 条带；meta-server 部署下直写权威 db 文件，须在存储机执行、已挂载靠 TTL（≤2s）收敛；**PG 后端不支持**（走挂载点 rsync 灌入）。详见 §14.7。
- **PostgreSQL 后端与 HA 互斥**：`--meta-store postgres://…` 下自研 HA(`--role standby / --peer / --witness`)启动时 fail-fast、`backup_to_bytes` 报错——高可用请交给 PG 自带的**流复制 / logical replication / PITR**。凭据与控制面状态(key/审计/视图定义)随 `--meta-store` 全进 `grovefs_control` schema，一次 `pg_dump` 即覆盖，无需单独冷备。
- **元数据读并行 / 目录分页的作用范围**：只读连接池与 SQL 分页长在**两个存储引擎**（SQLite `MetaEngine` / PG `PgEngine`），前者宽度跟挂载派发走（本地 `--threads`，内嵌默认 1）、后者 4 条只读连接且各自缓存 prepared statement（两者均可用 `GROVEFS_SQLITE_READ_POOL` / `GROVEFS_PG_READ_POOL` 调）。本地 `--home` 吃满分页与 PLUS；`meta-server` 的并发处理器吃各自后端的池，`M_READDIRP` 帧把分页下推到服务端。`LayoutMeta` 派生/透镜也覆写 `readdir_page`（每父目录物化一份形状、4 目录 / 40 万行 / TTL 2s），仍走 trait 默认实现的只剩对接**老 `meta-server`** 的挂载。元数据**写**并行已覆盖 PG（SERIALIZABLE 写池，见 §11.2）；**跨节点多权威**未做；单权威下的**多 PG 实例放置**（实例注册表 + 放置表 + `view move` 切换）是正式面（[§24](#24-postgresql-专项：连接经济学-·-存储布局-·-多实例放置-·-切换机制-·-进阶)），但一个视图的树仍只落在一个实例上——不做视图级复制/双活。

> 凡未实测数字处,文档不做收益声称;凡有限制处,均在代码注释与本节明示。

> **文档口径:只陈述当前版本的行为。**不记录已移除的参数/环境变量/开关(提及它们的名字,就等于给旧行为招魂);不做版本前后对比,不引用历史基线数字;不写「新增了 / 现已支持 / 与旧版一致 / 退回旧行为」这类变更叙述——演变史归 git 提交记录,手册只管现在怎么用。两类内容不在此列,应照常保留:① 当前版本内的真实回退语义(跨设备导入退化为独立拷贝、对接不含某能力位的老服务端时退回全量列表);② 本节的「未实现(诚实标注)」负空间清单。

[← 上一章**§22 命令速查**](#22-·-命令速查-·-全员速查) · [回到 →**功能地图**](#功能地图-·-全功能索引-·-查阅用)

## 24 PostgreSQL 专项：连接经济学 · 存储布局 · 多实例放置 · 切换机制 · 进阶

> **本章目标**把 PG 档独有的四件事一次讲透：连接从哪来、字节放哪里（含一棵树在库里的形状）、多实例怎么放、已存在视图怎么搬。**前置**§5.9 已换芯或正打算换。**可跳过**SQLite 档没有连接经济学也没有实例概念，整章可跳；换芯步骤本身在 §5.9/§6.4。

PG 内容散在各章（§4.1 选型、§5.9 换芯对照、§6.4/§6.9.2 实操、§11.2 语义、§13.3 账本、§16.2–§16.3 备份），本章把它们收拢成一条 PG 主线，并写清这一档独有的三件大事——**存储布局与视图 schema 结构**（谁存什么、存在哪里）、**多实例放置**（解决连接数封顶）与**切换机制**（把已存在视图搬到另一实例）。客户端全程不感知：挂载命令逐字不变，实例拓扑是 meta-server 背后的私事。

### 24.1 连接经济学：暖地板与保留上限，与三条解法

PG 后端每棵**活跃**视图在 meta-server 里常驻一套引擎池：**8 条 SERIALIZABLE 写连接**（SSI 透明重试，§11.2）+ **4 条只读连接**（各缓存 ≤16 条 prepared statement）。写路径对等地缓存 ≤32 条（`WRITE_STMT_CACHE_CAP`，代码内置无开关）——`tokio-postgres` 没有 `prepare_cached`，缓存自建于 `WriteConn`/`WriteTx`，事务体内 SQL 一字不改即命中。实测（`bench_pg_conc.sh`，默认 `sync_commit=on`）：FUSE 台架写吞吐 N=1/4/8 为 **3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s**，对照无缓存构建 2,556–2,577 / 4,131–4,200 / 3,350–3,497，即 **+18–21% / +15–24% / +30–36%**；叠加 `GROVEFS_PG_SYNC_COMMIT=off` 在 N=4 稳定再到 6,142（+18%）。池宽用 `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_READ_POOL` 调——这两个是下面的**暖地板**，不是池上限。

**这 8 + 4 是「暖地板」，不是「池上限」**：地板是引擎 open 时预填、**永不回收**的那几条——回收它们等于把同一 session 的 prepared statement 一起扔掉，下次再付 connect + `SERIALIZABLE` pragma + 重解析（上面那组 577µs → 316µs 的差值就是这个成本）。地板之上另有一条**保留上限**（RETAIN ceiling）：突发时池空会按需临时建连，归还时最多留到上限、超出即关；静默过 `--pg-pool-idle-secs`（默认 60，`0` 关闭）后，回收线程从**最久未用的一端**把高出地板的连接逐个摘掉，遇到窗口内的连接就停（滞回，不会摘掉刚用过的）。四个旋钮 `--pg-write-pool`/`--pg-write-pool-max`/`--pg-read-pool`/`--pg-read-pool-max` 外加窗口 `--pg-pool-idle-secs`（同名 env `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_WRITE_POOL_MAX`/`GROVEFS_PG_READ_POOL`/`GROVEFS_PG_READ_POOL_MAX`/`GROVEFS_PG_POOL_IDLE_SECS`），**上限默认 = 地板**：什么都不设就一个活跃视图恒 `PG_WARM_PER_VIEW = 12` 条（`PG_WRITE_POOL_SIZE = 8` + `PG_READ_POOL_SIZE = 4`，两个数与这条合计都由 `pg_store::pool_tests` 与文档对账），`test_pg.sh` 第 9 节把这一句当断言钉住。单个视图可用 `grovefs view pool --view V --write 1:4 --read 1:2 --idle-secs 5` 覆盖，声明写在该视图自己 schema 的 `ctrl` 表里（随 `view move` 迁移，无凭据入库），视图下一次引擎 open 生效（挂载会话钉住引擎，不会从活挂载脚下抢连接）。

**实测：地板降到 3 条不拿吞吐去换**（`.build-bin/probe_pool_floor.sh`，本台机器、同一 PG、每配置 2–3 轮；连接数用 `pg_stat_activity` 只数该探测专用的新建库并减基线）：

| 配置（写地板:上限 / 读地板:上限） | create-heavy（4 挂载 × 8 线程，8s） | 突发峰值连接 | burst 后保留 | 窗口过后 |
| --- | --- | --- | --- | --- |
| `default` 8:8 / 4:4 | 3,842–4,000 ops/s | 30–31 | 12 | 12 |
| `elastic` 2:8 / 1:4 | 3,827–3,991 ops/s | 31–33 | 12 | **3** |
| `tight` 2:2 / 1:1（直接调小池） | 2,056–2,064 ops/s（**−47%**） | 13 | 3 | 3 |

`elastic` 与 `default` 的差值在轮间抖动内（两轮互有高低），也就是说空闲视图从 12 条降到 3 条没有可测的吞吐代价；`tight` 用同样的 3 条地板却掉近一半，因为突发里每一次超出都要重付建连与重解析——这就是「地板/上限分离」相对「调小池」的净收益。稳态负载（1 挂载 × 2 线程，三轮，含一个只把读地板补回 4 条的对照）客户端 `remeta.rpc` 分位互在噪声内：p50 273–324µs、p99 1,318–1,580µs。

**空闲驱逐把“视图总数 × 12”变成“最近活跃 × 地板”**：`meta-server --engine-idle-secs N`（默认 300，`0` 关闭）在视图最后一个挂载会话结束且静默 N 秒后回收整台引擎，连接随之关闭，下次访问自动重开、客户端无感；挂载中的视图永不被驱逐（会话计数钉住引擎）。实测（`evict` 套件）：6 视图 76 连接 → 卸载静默后回落到 4。两层各自解一个缺口：驱逐管不到「挂着但没人读写」的视图，地板/上限分离管得到。

#### 解法一：空闲驱逐（默认已生效）

常驻连接只跟“最近 N 分钟活跃视图数”成正比。适合活跃集稳定在个位数到几十的部署。

#### 解法二：地板/上限分离（ · --pg-*-pool[-max] · ）

活跃集大但并发不高（典型：fork 多的舰队，内容写被 `EROFS` 挡住）——把地板调到真实并发度，突发仍能爬回上限，实测不付吞吐。单视图可用 `grovefs view pool` 点名。

#### 解法三：多实例放置（§24.4）

活跃视图真的很多、单个 PG 集群 `max_connections` 仍然封顶时，把不同视图放到不同**独立 PG 进程/主机**上，容量随实例数线性增长。

> **容量公式与两个常见误判**：单实例容量 ≈ `(max_connections − 运维余量) / (写地板 + 读地板)` 棵同时存活视图（默认档即 `/ 12`），多实例 = 逐实例求和。两个误判：① **同一个 PG 集群里再建第二个数据库不提升容量**——`max_connections` 是 per cluster process 的；真实扩容是独立 PG 进程 / 独立主机。② **上限不是并发闸门**：突发峰值实测 31–33 条连接远超上限 12，因为 32 个在途写线程在池空时各自临时建连——容量要按「地板 + 突发并发」算，不是按上限算。

### 24.2 存储布局全貌：哪个实例存什么、存在哪里

谈路由与搬家之前，先把「记录到底在哪」钉死。PG 档**只有元数据入库**：内容字节永远躺在各 `data-server` 的 `blocks/` 目录里（§13）——一个视图被放到哪个实例，不决定它的字节在哪，那是数据面的另一条轴。一份 `--meta-store` spec 经 `expand_store_spec` 解析成有序实例清单 `PgBook`（`src/pg_store.rs`），注册表**首条即控制面**（`PgBook::control()`）。四类落点：

| 落点 | schema / 表 | 存什么 | 谁读写 |
| --- | --- | --- | --- |
| **控制面实例** （注册表首条） | `grovefs_control.view_defs` | 派生视图 / 别名 / fork 定义（SQLite 档的 `<name>.layout`——nested 嵌基目录、flat 在 `meta/views/`——的等价物） | `view define/alias/rm --name` 写；meta-server 每次 `M_OPEN` 读 |
| `grovefs_control.api_keys` | 逐调用方可撤销凭据（scope、TTL、撤销、铸造者、备注与密钥指纹） | `apikey` 系命令铸造；meta- 与 data-server 的门都查这同一本 |  |
| `grovefs_control.mcp_calls` | 治理面审计流水 | 每个治理 op 落一行；`apikey calls` / 网页台账读 |  |
| `grovefs_control.view_placement` | 放置表：视图名 → 实例**名**，外加可空列 `ledger_instance`（跨实例 fork 的账本家 = 基视图所在实例；NULL = 账本与树同居一实例）（URI 与凭据绝不入库） | `view create` / `--pg-instance` / `view fork --pg-instance` / `view move` / `rm` 写，引擎 open 读（§24.4） |  |
| `grovefs_control.web_accounts` / `web_grants` | 网页管理台账号与基视图授权 | `grovefs web` 网关（[§14.9.3](#1493-浏览器里管视图与密钥、给账号划基视图：网页管理台-·-grovefs-web-·-)） |  |
| **每一个 PG 实例**（含控制面） | `grovefs_refs.holders` | 跨视图共享字节账本（`data_ref → holders` 计数，镜像 SQLite 的 `<meta>/refs.db`）——**每实例各一本**：SQL 事务跨不了库，但每条共享都有唯一的记账家——同库 fork 记同库，跨库 fork 的持有记回基视图所在实例（放置行 `ledger_instance` 指路，`graft` 拒绝跨实例对），所以每本账对它能看到的所有共享都是完备的，且与树写同事务 | `refs rebuild` 逐实例重算后求和（跨库 fork 只计入账本所在实例）；`gc` 跨实例并集扫描后才判孤儿 |
| **视图所在实例** | `grovefs_v_<hex>` schema（内部结构见 §24.3） | 该视图一棵树：节点 / ctrl / POSIX 锁；一棵树恰好落一个实例 | meta-server 为该视图开的引擎池（§24.1） |
| **data-server（不在 PG 里）** | `<data-dir>/blocks/` | 内容字节（数据面权威），逐 data-server 单独存放 | data-server 直接 IO；备份走 `rsync` 不走 `pg_dump` |

```text
# 一张图（三实例注册表，main 为首 = 控制面）
meta-server --meta-store file:/etc/grovefs/instances.conf
 ├─ main   grovefs_control.*（定义/凭据/审计/放置/网页账号）+ grovefs_refs.holders + grovefs_v_*（落在 main 的树）
 ├─ team1  grovefs_refs.holders + grovefs_v_*（落在 team1 的树）
 └─ team2  grovefs_refs.holders + grovefs_v_*（落在 team2 的树）
data-server×N  blocks/ 内容字节——从不进 PG
客户端          只见 meta-server 一个地址（实例拓扑是服务端私事）
```

三条推论：**① 备份按落点拆**——`pg_dump` 每实例一份，控制面实例那份同时覆盖全部控制表与它承载的树（§24.6）；**② 控制面只有一份权威记录**——除首条外的实例装再多，`view_placement`/`api_keys` 也只此一本，不存在跨实例协商，搬动控制面没有自动工具（§24.7）；**③ 每实例必须配自己的 data-server**——账本与字节分在两个进程里，每条共享只记在一个实例的账上（跨库 fork 记回基视图所在实例）、`graft` 拒绝跨实例对，正是为了让每本账都完备、可独立回收。

### 24.3 视图在 PG 里的存储结构：一棵物理树一个 schema

PG 档的映射照抄 SQLite 的文件布局（`pg_store.rs` 模块头注释）：一个 `<home>/meta/<view>/<view>.db` 文件 ⇄ 一个 `grovefs_v_<hex(view)>` schema；`INTEGER PRIMARY KEY`（rowid）⇄ `BIGSERIAL PRIMARY KEY`，每视图自己的序列让 `id`/`ino` 保持和「一视图一文件」模型一样小。DDL 由 `ensure_schema` 在引擎 open 时幂等建立，一个 schema 里就三张表：

| 表 | 形状 | 作用与索引 |
| --- | --- | --- |
| `node` | `id`（BIGSERIAL PK）、`parent_id`、`name`、`is_dir`、`data_ref`、`link_target`、`mode`、`uid`/`gid`、`mtime`/`atime`/`ctime`、`ino`；`UNIQUE(parent_id, name)` | 文件系统节点元数据。四条索引：`node_parent(parent_id)`、`node_parent_kind(parent_id, is_dir)`（目录 nlink 的 `COUNT` 留在索引里不回表）、`node_dataref(data_ref)`（删名销账/graft 按键找行）、`node_ino(ino)`（getattr 主路径）。根行钉死 `id=1`（`crate::meta::ROOT_INO` 恒真）；显式插 id 后对齐 BIGSERIAL 序列，下一条默认 id 从 `max(id)+1` 起 |
| `ctrl` | `(k TEXT PK, v BIGINT)` | 视图级键值：一是 `epoch`（HA 的 API 兼容位——PG 档启动即拒自研 HA，这里是死路径），二是五条连接池声明 `POOL_CTRL_KEYS`：`pg_write_warm`/`pg_write_max`/`pg_read_warm`/`pg_read_max`/`pg_pool_idle_secs`（`grovefs view pool` 写、下一次引擎 open 读，§24.1）。键值与树同 schema，所以 `view move` 的快照把它们一起搬走，零额外表、也不碰控制面 |
| `locks` | `id`、`ino`、`owner`、`sid`、`l_start`/`l_end`、`pid`、`ltype`、`expires_at` | POSIX 记录锁（含会话 `sid` 与过期时间）。索引 `locks_ino(ino,l_start,l_end)`（冲突探测）、`locks_owner`/`locks_sid`（按持有者/会话批量释放）、`locks_expire`（过期回收） |

#### schema 名的由来与注入安全性

- `schema_for(view)` = `grovefs_v_` + 视图名**原始字节的 lowercase hex**。hex 把字符集收敛到 `[0-9a-f]`：标识符永远不需要引号，也无法用引号、点、空格伪造出一个 schema 名——视图名从不直接拼进 SQL，注入面在编码这一步就被掐掉；
- PG 标识符 63 字节上限：`grovefs_v_` 占 10 字节、hex 每字节省 2 字节，于是视图名 **≤ 25 字节**；超长名在 open 时点名拒绝，不做静默截断（截断会让两个名字混进同一棵树）；
- 少数面向操作台的查询（读写 `ctrl` 的键）统一过 `quoted_schema()` 加双引号——不是当下必需（hex 名可证无需引号），是把引用规则钉死，单测 `quoted_schema_wraps_for_the_sql_interpolation` 守着；
- schema 名是不可逆的 hex，视图原名只存在放置表 `view_placement.view`（TEXT 主键）与控制面里——巡检时按名找库要经同一解析序反查（§24.4），或按 hex 前缀 `\dn grovefs_v_*` 数树（§24.6）。

**只有物理树才有 schema，也只有物理树付连接成本**：基视图与 fork 各持一棵树、各占一个 schema、各付一套池（§24.1 的计费口径是「活跃**物理树** × 地板」，不是视图名数）；派生视图的定义在 `grovefs_control.view_defs`、纯别名解析到真名——两者都不开引擎，挂载它们复用基树的池，连接成本为 0。

### 24.4 多实例：实例注册表 + 视图放置

多实例的答案是**把不同视图放到不同实例上**（一个视图的树永远只落在一个实例上，不复制）。spec 的解析入口是 `pg_store.rs::expand_store_spec` → `PgBook`；`is_pg_store` 统一识别 `postgres://`/`postgresql://`/`file:` 三种形态（旧代码里逐处 `starts_with("postgres://")` 的判定已全部换成它）。`--meta-store` 两种写法：

```bash
# 形态 A：内联逗号列表——自动命名 pg1..pgN，名字只在列表顺序不变时稳定，适合不再增长的小集合
$Y meta-server --meta-store 'postgres://…/db1,postgres://…/db2' --listen 0.0.0.0:50110

# 形态 B：file: 实例注册表（推荐）——/etc/grovefs/instances.conf，每行 `名字 = postgres://…` 或字段行 `名字 | 主机[:端口] | 账号 | 口令 | 库名`；# 注释；第一条 = 控制面
# main  = postgres://grove:pw@10.0.0.1:5433/grovefs
# team1 | 10.0.0.2:5433 | grove | pw | grovefs          （省端口即 5432；口令里的 @ : / % 按 RFC3986 转义）
$Y meta-server --meta-store file:/etc/grovefs/instances.conf --listen 0.0.0.0:50110
# 启动横幅：N PG instance(s) [main, team1] — control plane on 'main'  （只有名字，没有 URI）
```

注册表把凭据留在文件里（不进 argv、不进 journal、不进库——放置表只存**名字**）；字段行与 URI 行等价：裸 `host[:port]`（不写 `postgres://`，裸 IPv6 加 `[]`）、省略端口即 5432、口令百分号编码，任何坏行都在**行号**上报错并拒绝启动；注册表读不了 = fail-fast 拒绝启动，绝不静默降级。

#### 放置：一棵树落一个实例，落点由放置表说了算

- **自动放置**：`view create` 选**放置数最少**的实例（并列取注册表顺序）——代码 `place_new_view` 拿 `placement_counts`（对放置表 `GROUP BY instance`）取最小者，贪婪地把新视图摊平到整个实例集。
- **显式钉住**：`view create --pg-instance team1`——操作者点名的实例赢过任何陈旧放置行（`write_placement` 覆盖式写）；`view move` 是另一个改写放置行的入口，见 §24.5。
- **fork 默认跟随基视图**（`place_with_home`：家由被复制的基树决定，`DO NOTHING` 保留既有行——同名重建到别处会留下没人引的 schema）；**`view fork --pg-instance S`** 把树钉到分片 S——`fork_tree_off_instance` 源库快照 → 目标库单事务建树 → 持有记回基视图所在实例 → 放置行写 `(S, ledger_instance=基视图所在实例)`，失败 `DROP` 新建 schema、放置行不动；`view import` 自动放置、`view rm --base` 忘记放置行（schema 与放置行同清；`forget_view_placement` 是 best-effort，树已删完，控制面临时不可达只会偏斜后续均衡，不算错）。
- 放置表 `grovefs_control.view_placement`（`view TEXT PK / instance TEXT / updated_at TEXT / ledger_instance TEXT NULL`）在控制面实例上，写/删与控制面 DDL 用同一把 advisory lock 序列化；只存实例名，凭据不入库；`ledger_instance` 只有跨实例 fork 才非空，值 = 基视图所在实例名，引擎 unlink/rename/link 据此把持有记回那本账（`ledger_home`）。部署内每台 meta-server 与 CLI 需用同一构建并认识 `ledger_instance` 列——不认识它的成员会把这棵 fork 的持有记进分片自己的账本，删除路径据此判 freed；缩容/回滚前先删跨库 fork 再 `refs rebuild`。放置行只存实例名：改注册表里的名字前先处理引用（`ledger_home` 找不到名字时硬报错，不静默退化）。跨库 fork 的账本记账按视图池化连接（最多 4 条空闲，`pg_stat_activity` 里 `application_name='grovefs-ledger'`）：逐 blob 记账复用同一条会话，服务端断开的空闲会话下次换新，释放不重试——回复丢失时宁可让持有暂留（`refs rebuild` 可清），不误放仍被引用的字节。

#### 挂载怎么找到对库：客户端永远只连 meta-server

客户端不感知实例——meta-server 在 `M_OPEN` 时把视图解析到实例，由**服务端**向各实例扇出 PG 连接（“都经一个服务的负载”只是元数据 RPC，本来就是轻量路径；PG 连接不是经它中转的，是它替你选路）。解析入口 `resolve_view_home`（引擎 open 经 `resolve_view_uri` 调它），四层顺序：

1. **单实例直传**：一个 URI 原样透传，零额外查询——单实例部署为这套机制付的运行时代价恰好是 0。
2. **放置行**：`view_placement` 说了算（`lookup_placement`）；行里点了注册表没定义的实例名 = 报错点名两边，不猜。
3. **扩容自愈**：无行但 schema 在控制面实例上 = 单实例升注册表前的旧视图，pin 回原库一次（顺手写下一行放置）——`lookup_placement` 在同一事务里顺带探 `information_schema.schemata`，不多打一个往返。
4. **FNV-1a 哈希回退**：兼容更老的哈希分片部署（`.build-bin/probe_pg_shard.sh`）——`view_hash` 对**展开后**的实例清单取模，与老 `route_store` 对同一逗号列表产生一致映射。

> **控制面不可达时拒绝而非猜**——猜错库会种下没人再找得到的 schema。给实例集合加一台机器**不影响**已放置视图的落点（放置行说了算），只影响新视图的均衡。放置为什么要压在哈希之上（`pg_store.rs` 模块头注释）：纯哈希按名字一对一、加实例会把所有旧视图重映射——那是数据搬家不是拨开关；有了放置行，扩容只影响新视图，老视图要动得走明面上的 `view move`。

#### 语义不变量（多实例下全部成立）

- `view list` **跨实例合并**；
- `refs --meta-store … rebuild` **逐实例重算后求和**（单实例行为不变）；
- 服务端 `gc`（`gc.scan`/`gc.apply`）**跨实例并集扫描**——所有实例的账本与树都数完才判孤儿；
- `du`、`view export`/`import` 按解析到的实例直连该库；
- **fork 可以跨实例，graft 不行**：`view fork --pg-instance` 走「源库快照 → 目标库逐行写入」，持有记回基视图所在实例；`graft` 只在一个库内复制名字，跨实例对（以及跨库 fork 与它的基）会点名两个落点拒绝，而不是连错服务器。

#### 边界（刻意如此）

- **一个实例 = 一份独立的「元数据 + 内容」域**：`grovefs_refs.holders` 账本在每个实例里各有一本（SQL 事务跨不了库），但每条共享都有唯一的记账家——同库 fork 记同库，跨库 fork 的持有记回基视图所在实例（放置行 `ledger_instance` 指路），`graft` 拒绝跨实例对——所以每本账对它能看到的所有共享都是完备的（与树写同事务），每实例因此**必须配自己的 data-server**；
- 派生/别名与基同实例；跨库 fork 的持有记在基视图所在实例，基视图的删除与持有归零仍同库同事务判定——“基视图删文件后引用失效”的问题不存在；
- 容量公式见 §24.1：同集群建第二库无益，真扩容 = 独立进程/主机。

### 24.5 切换机制：把已存在的视图搬到另一实例（ · view move · ）

放置只在创建时自动选，事后调整用这条命令（代码：`pg_store.rs::move_view` → `PgMoveReport`；建树复用 `import_into`——与 `view import` 同一条不碰放置的通路）：

```text
$Y view --meta-store file:/etc/grovefs/instances.conf move --view V --pg-instance team1
$Y view --meta-store file:/etc/grovefs/instances.conf move --view V --pg-instance team1 --keep-source   # 源留作回滚点
```

#### 四步切换：snapshot → build → flip → retire

1. **snapshot**：对源 schema 做 `REPEATABLE READ` 快照导出（挂载仍在写也不撕裂）；
2. **build**：在目标实例建副本，并按 dump 头部行数自验——**不触碰放置**，失败时没有任何观察得到的变化；
3. **flip（唯一原子切换点）**：改写放置行，与控制面 DDL 同一把 advisory lock；此步失败会把刚建的副本 `DROP SCHEMA CASCADE` 回滚，重试安全；
4. **retire**：默认退役源（schema + 它的账本持有，一个事务）——除非 `--keep-source`。

顺序上刻意**先建树后切行**：反过来先切行的话，建树失败会让活视图解析到空目标；先建树则任何失败都不影响在线视图。全程 **metadata only**：内容字节留在各自 data 域不动（gc 跨实例并集扫描账本，源域字节不会判孤儿）；挂载客户端无感，下次 `M_OPEN` 自动路由到新家。

#### 回退：--keep-source + 反向 move（幂等复用副本）

`--keep-source` 留下的源 schema 就是回滚点——对同一视图**反向 move** 回原实例即可。反向 move 识别到目标已有同名 schema **且行数匹配**时跳过建树直接切行（幂等复用），所以回滚不复制数据、只动一次放置行。确认稳定后想清理残源：再来一次不带 `--keep-source` 的 move，或直接 `view rm --base`（源 schema 已无放置行指向，不会双活）。

#### 守卫与边界

- 视图挂载中拒绝（先卸载本机挂载；其他机器上挂载的要自己静默）；
- 必须在存储机上跑（带 `--control-server` 拒绝）；SQLite 档拒绝（每视图本来就只有一个家）；
- alias/derived 拒绝（它们不拥有树）；
- **同库 fork 可以搬，但基视图不跟随**——搬家后的 fork 与基视图分属两实例，后续 `graft` 这一对会被跨实例拒绝（§24.4 边界①的推论，搬家前想清楚）；
- **跨库 fork（`--pg-instance`）本身不可搬**——树与账本分署两实例，`view move` 点名拒绝（`ledger_home` 有值即拒）；要换落点就 `view rm` 后重新 fork，它的基视图也被同一条依赖挡住（`off_instance_forks`）。

#### 扩容全流程（五步串起来）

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

### 24.6 多实例运维：巡检 / 备份 / 回收

```bash
# 巡检：每实例各看 schema 数与放置分布（放置表在控制面实例上）
psql "postgres://…@main/grovefs" -c "SELECT instance, count(*) FROM grovefs_control.view_placement GROUP BY instance ORDER BY 2;"
psql "postgres://…@main/grovefs" -c '\dn grovefs_v_*'          # 逐实例跑一遍；目标分布与放置表一致
# 备份：每实例一份 pg_dump（控制面实例那份同时覆盖放置表与控制面）；blocks/ 仍逐 data-server 单独 rsync
pg_dump --format=custom "postgres://…@main/grovefs" > grovefs-main.dump
pg_dump --format=custom "postgres://…@team1/grovefs" > grovefs-team1.dump
# 回收/账本：命令不变，行为已跨实例——refs rebuild 逐实例求和；服务端 gc 跨实例并集扫描
```

`du`、`view export`/`import`、`apikey` 等治理命令照旧带 `--meta-store <spec>`（注册表串或 file: 路径），解析到哪个实例就直连哪个库；远程 `gc --control-server` 形态两档通吃、多实例下自动并集扫描。

### 24.7 诚实边界与取证

- **控制面本身的切换没有工具**：注册表首条实例承载控制面（`grovefs_control.*` + 放置表）；要把它挪到另一台机器，须手工 `pg_dump -t 'grovefs_control.*'` 迁表 + 改注册表首行。罕见操作刻意不自动化——风险窗口大，宁人审。
- **PG 与自研 HA 互斥**（`--role/--peer/--witness` 同给启动即 fail-fast）；PG 档可用性交给 PG 自身流复制 / PITR（§16.3）。
- **同集群建第二个库不提升容量**（§24.1）；**每个实例必须配自己的 data-server**（§24.4 边界①）。
- **fork 搬家的后续影响**：同库 fork 可搬但 base 不跟随，此后该对 `graft` 被跨实例拒绝——先搬 fork 还是先搬 base，决定了这对视图还能不能再接枝；`--pg-instance` 建的跨库 fork 不可搬、其基视图也不可搬（要换落点：删掉 fork 重建）。
- **老哈希分片部署的兼容口径**：没有注册表、没有放置行的部署仍可读（解析序第 4 层回退），但新部署一律建议 file: 注册表——哈希落点改不了、搬不走，注册表+放置才是可运维形态。

> **取证**：哈希路由机制 `.build-bin/probe_pg_shard.sh`（两库 8 视图：schema「一个且仅一个」、同一 meta-server 服务两侧、跨分片不串账）；注册表与放置 + 切换机制 `test_pg.sh` 第 8 节 **55 项断言**（横幅报两实例、自动放置落 main、`--pg-instance team` 落 team 库、跨实例挂载经**同一** meta-server 读写成功、rm 后 schema 与放置行同清、未知实例名拒绝；move 四步实测——main→team 切换且源 schema 消失、already-lives 拒绝并点名状态、搬回成功、`--keep-source` 残留 schema=1、rollback 复用副本只切行、搬家后挂载写读全通）；解析/放置纯逻辑 15 条单测（`shard_tests`）；跨库 fork（路由两列、树只在分片、账本只在基视图所在库、`refs rebuild` 只计账本侧、graft/move 护栏）另见 `tests/fork_shard.rs` 7 条实库集成测试（连不上两个真库时自跳过）。

> **真实四机部署复核**：上述注册表/放置/切换/move 另在真实四机拓扑端到端跑过——**gfs1+gfs2** 双 data-server（条带 `stripe=16777216`）、**gfs-client** 客户端多挂载、**gfs-fdb4** 元数据端跑 **3 个 docker PG 实例**（5433/5434/5435，`--meta-store file:` 注册表）。逐项绿：`view list` 跨实例合并、`refs rebuild` 逐实例求和、服务端 `gc` 跨实例并集扫描、move 四步（snapshot→build→flip→retire）+ `--keep-source` 留回滚点 + 幂等回退、`--engine-idle-secs` 空闲驱逐、`apikey` scope/revoke/rotate/update/set-ro/calls 治理（`--ttl` 的到期与 `revoke` 走**同一条**复检路径切断在跑的挂载，但说的是各自的理由——过期的那句直接递 `apikey update --id … --ttl`）、以及跨挂载并发读写与失效推送（含 [§12](#12-·-跨客户端一致性-·-进阶) 的最后关闭权威失效，大文件写中 50 ms 紧轮询稳定收敛）。挂载语义套件 23/23 全绿。网页管理台在同一拓扑上另跑两套真机断言：`.build-bin/fdb4_console_read.sh` 49 条（登录/会话/白名单计数与 `src/web.rs` 现算的条数对账、静态资源逐字节 = 构建产物、总览八卡与打码后的连接串、密钥台账的指纹/备注/期限/铸造者、基视图谱系、两条入口的审计都能归到人）与 `.build-bin/fdb4_keys.sh` 34 条（页面上铸 key → 改台账 → 短期限在真挂载上封停与用 --ttl 复活 → 在跑的挂载被到期自动拆掉且理由说的是到期 → revoke 是终态）。常驻控制连接也在同一拓扑上取了真机证据：`.build-bin/probe_gov_pool.sh` 12/12（空闲期网关到治理口恰 1 条连接；60 次串行 op 期间 `api_keys` 写 **+1**（对照构建 +60）而 `mcp_calls` 精确 **+60**；活会话中途 revoke 拿到握手原句）与 `probe_gov_actor.sh` 14/14（同一串 5 个请求走“1 条连接 5 请求”与“5 条连接各 1 请求”判决逐字相同；一条连接上出现 3 个不同账号时审计归因逐行跟着请求走）。至于“网页管理台会不会抢走元数据服务能力”，答案是量出来的（`probe_mount_contention.sh`，挂载只跑纯元数据 syscall，控制台 16 并发满速只读）：挂载元数据吞吐 **232 → 160 ops/s（−31%）**，p50 **2.5 → 4.1ms**，p99 基本不变；代价落在 **meta-server CPU**（同一段挂载负载之上 +321 → +1174 tick），PG 活动连接恒为 25 没被挤动——洪水强度不是客户端自报，而是从服务端审计数出来的（每枪 3707–3759 个 op，≈137 ops/s）。

[← 上一章**§23 诚实边界**](#23-·-诚实标注的边界-·-全员必读) · [回到 →**功能地图**](#功能地图-·-全功能索引-·-查阅用)

GroveFS · 用户视图 FUSE 文件系统 · 从零到专家手册 | 参数以

grovefs <sub> --help

实测输出为准 | 阅读路线：§1–§7 快速上手 → §8–§9 会用视图与配置 → §10–§14 懂原理 → §15–§16 运维 → §17–§21 深水区 → §22–§23 速查与边界 → §24 PG 专项。

单文件自包含 Markdown，可直接在 GitHub 上阅读或离线分发。

↑

