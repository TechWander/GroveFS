# GroveFS 使用说明

> 用户视图 FUSE 文件系统:物理数据集中存放在硬盘,不同用户挂载各自看到独立的文件列表,
> 列表支持自定义文件夹层级,彻底脱离 NFS。本文件说明**如何使用**与**如何处理数据**。

---

## 功能索引:按「我要做什么」找入口

一张表覆盖全部能力。左列是**你要办的事**,右列是入口(CLI 与 MCP 工具),末列是详细章节——每个章节都按同一套路写:**它解决什么问题 → 完整命令与参数 → 真实回显 → 边界与坑**。

| 我要做的事 | 入口 | 详细 |
| --- | --- | --- |
| 本机 5 分钟看到效果(起两个服务再挂) | `meta-server` + `data-server` → `view create` → `mount` | §2、§15.1 |
| 把盘上已有的目录纳管进来(**零字节拷贝**) | `grovefs import --view V --source DIR` | §3.3、§14.2 |
| 让同一个视图对 A/B 显示不同形状(只影响本次挂载) | `mount --layout rules` | §3.1 |
| 在服务端定义只读形状(所有客户端一致,热更新) | `view define` · MCP `define_derived_view` | §3.2 |
| 换个对外名字,全树仍可写(名字治理) | `view alias`(`--retire` 无空档轮换) | §3.4 |
| 独立目录树:随便整理,内容只读(结构治理) | `view fork` · MCP `fork_view` | §3.4.1 |
| 只装基视图的一小块,并顺手改名 | `view graft` · MCP `graft_view` | §3.4.1「选择性接枝」 |
| 看有哪些视图 / 某棵树实际长什么样 | `view list` · MCP `list_views` / `get_view` / `list_view_tree` | §3.2、§3.5 |
| 换机器/换系统迁移单个视图 | `view export` + `view import` | §3.4.2 |
| 删一个定义 / 删整棵基视图并回收字节 | `view rm --name F` / `view rm --name F --base` | §3.4.3、§5.3 |
| 排查/回收孤儿对象(离线) | `gc --meta-dir D [--data-dir R] [--apply]` | §12.6 |
| 让智能体自己定制数据列表 | `grovefs mcp`(stdio JSON-RPC) | §3.5 |
| 给接口和挂载点加锁、逐调用方撤销 | `apikey create/list/rotate/revoke/set-ro/calls/update/purge` | §3.5.1、§6 |
| 只读挂载 / 零缓存强一致 | `mount --ro` / `--no-cache` | §7 |
| 性能观测与限速(分阶段延迟 / 带宽 / 缓存 TTL) | `mount --stats*` / `--bw-read|--bw-write` / `--cache-ttl` | §8 |
| 多台机器共享同一棵视图 | `data-server` + `meta-server` | §4、§11 |
| 客户机不再每台抄两个坐标(挂载引导) | `manager define/serve/status` + `mount --manager` | §4.2 |
| 元数据换 PostgreSQL 后端 | 各处 `--meta-store postgres://…` | §4.1、§6.2、§15.3 |
| PG 连接数封顶了：多实例扩容 / 把已存在视图搬到另一实例 | `--meta-store file:注册表` + `--pg-instance` / `view move` | §6.2 |
| 挂着但没人读写的视图白占 12 条 PG 连接 | `meta-server --pg-write-pool`/`--pg-read-pool`(暖地板) + 各自 `-max`(突发上限) + `--pg-pool-idle-secs`；单视图用 `grovefs view pool` 覆盖 | §6.2 |
| 任意机器治理同一份元数据(不发数据库密码) | `meta-server --control-listen` + `view`/`apikey`/`refs --control-server --api-key` | §3.5.2 |
| 在浏览器里管视图与密钥,并给账号划基视图(可建号/授权) | `grovefs web` + `web account` / `web grant` | §3.5.3 |
| 主备高可用与真 fencing | `meta-server --role/--peer/--ha-peer-key/--sync-repl/--witness` | §5.5、§11.8 |
| 一台 meta-server 扛不住:把视图分到多个 meta-server 进程 | `meta-server --control-plane` + `--shard-ring/--shard-id` · `view move --to-meta` | §5.6 |
| 回收账本不一致 / 审计谁在调用 | `refs rebuild` / `apikey calls` | §5.3、§3.5.1 |
| 长命令瘦身(环境变量 + 配置文件) | `GROVEFS_*` / `~/.config/grovefs/grovefs.conf` | §1.1、§15.15 |

> **两个 `import` 别混**:顶层的 `grovefs import` 是「**把目录纳管进来**」(数据入口,§3.3);`grovefs view import` 是「**把 `view export` 导出的元数据 JSONL 装回去**」(迁移入口,§3.4.2)。
>
> **命令行与 MCP 是同一套实现**:`view define/alias/fork/graft/rm` 与对应 MCP 工具共用参数语义与拒绝文案(逐字节相同),只有入口不同——人在终端用 CLI,智能体用 MCP。

---

## 0. 核心概念(先理解这三点)

| 概念 | 说明 |
|------|------|
| **视图(view)** | 每个用户一棵独立的目录树(含自定义层级),存放在 `meta-server` 那台机器上的一个 SQLite 库里:`<meta-dir>/meta/<view>/<view>.db`(换 PG 后端则是一个 `grovefs_v_<hex>` schema)。不同用户互不可见。 |
| **数据对象(object)** | 文件的真实字节。一个文件 = `blocks/` 下的一个对象文件,以 UUID 命名(或条带化的多个分块);对象按 key 哈希自动分布在 256 个桶子目录里。视图里的目录项指向对象 key。 |
| **基目录(存储根)** | 两个服务各自的根:`meta-server --meta-dir` 放每棵物理视图树(基视图 `meta/<view>/<view>.db`)、`meta/_control/`(控制面:账本/密钥/账号库),v3 `nested` 默认下 fork 的树与派生/别名定义落进基视图目录(`meta/<基>/…`;`flat` 则用顶层 `meta/views/*.layout`);`data-server --data-dir` 放 `blocks/`(内容对象)。全局 `--home` 是这两者的**默认值**——同机部署给一个 `--home` 就够,meta 与 data 分家时用 `--meta-dir`/`--data-dir` 点名。默认 `$GROVEFS_HOME` 或 `~/.grovefs`。**挂载从不读写任何存储根**:客户端不落盘,树与字节都在服务端那一侧。 |

数据与视图**天然分离**:视图只是"目录树 + 指针",字节永远在 `blocks/`。

### 0.1 术语对照(新手速查)

| 文档里的说法 | 意思 |
| --- | --- |
| `--home` | 全局默认**存储根**,只有节点侧动词(`view create`/`gc`/`import`/`apikey`/`du`)与两个服务自己读它(未点名 `--meta-dir`/`--data-dir` 时落到这里);它与挂载无关——一次挂载的两个坐标只由 manager 的签名 roster 解析(§4.2),手敲地址已从 `mount` 移除 |
| data-server / meta-server | 两个中心服务进程:前者管字节(对象存储),后者管目录树(元数据);客户机不指这两个地址,只指 `mount --manager`,由 roster 解析出它们 |
| 基视图 / 派生视图 / 别名 / fork | 视图四形态:独立存储树(可写)/ 规则定义在服务端的只读显示透镜 / 换名的全树可写入口 / 只拷目录不拷字节的独立树(小白先看 §3.0 的类比与对照表;操作细节 §3.4–§3.4.1) |
| token / API key | token 是集群准入门(一串共享口令);API key 是逐调用方、可撤销、可绑定视图/只读的凭据(§3.5.1) |
| 治理面 / 挂载面 | 治理面 = `grovefs mcp` 的视图定义管理接口;挂载面 = FUSE 客户端到 meta/data 的连接——两门独立,scope 互不相通(§6) |

> 还没建立"FUSE/挂载/对象存储"心智模型的读者,完整手册 docs/docs.md 的「§0 零基础预备知识」(六个关键词、需要/不需要会什么、硬件最低要求)建议先读。

### 常用参数:先说它管什么,再看怎么写

> 下面命令里 `--home`、`--meta-dir` 这类是**参数写法**(照抄用);它们各自管的东西以**实际含义**为准:

| 它管什么(实际含义) | 命令行写法 |
| --- | --- |
| **默认存储根** — 节点侧动词与两个服务未点名根目录时的落盘处(`blocks/` + `meta/`);挂载不读它 | `--home <目录>` |
| **服务端元数据根** — `meta-server` 那台机器上放权威视图库、视图定义、API key 的总目录 | `--meta-dir <目录>` |
| **数据落盘位置** — `data-server` 实际写字节的存储根(默认同元数据根) | `--data-dir <目录>` |
| **要被纳管的已有目录** — 本就躺在盘上、想变成一个视图的那批数据 | `--source <目录>` |
| **挂载点** — 本机用来访问这棵树的目录 | `-m <目录>`(即 `--mountpoint`) |
| **挂载引导地址** — 客户机唯一手写的服务坐标(主机:端口),两个服务地址由它的签名 roster 解析 | `mount --manager <地址>` + `--roster-key-file <文件>` |
| **视图名** — 给一棵逻辑树起的任意标签(与 Linux 用户名无关) | `--view <名>` |
| **集群准入口令** — 服务端设的共享密钥,客户端挂载时递上(数据面与元数据面各设一份) | 服务端 `--token <串>` + 客户端 `--token <串>` |
| **可撤销的接入凭据** — 服务端改按 per-caller API key 放行(`grovefs apikey create --for mount` 铸造);可列表、可审计到具体调用方、可撤销,且撤销能封停**已建立**的挂载;`--view V` 把 key **绑定单一视图**(开别的视图握手即拒),`--ro` 服务端强制只读(逐写意图 op 拒) | 服务端 `--require-api-key` + 客户端 `mount --api-key <ID:SECRET>`(或 env `GROVEFS_API_KEY`) |
| **账号密钥(治理凭据)** — 用 `--for admin --owner <账号>` 铸出的 key 顶替数据库密码:拿到它的人可以从**任意**能连到治理口的机器管同一份元数据,真实读写由 `meta-server` 代做;一个账号可持多把,逐把铸造、逐把撤销 | 服务端 `--control-listen <地址>` + 客户端 `--control-server <地址> --api-key <ID:SECRET>`(或 env `GROVEFS_CONTROL_KEY`) |
| **以指定身份挂载** — 锁仲裁与审计按此 uid 记属主 | `--run-as-uid <uid>` |
| **只读 / 零缓存强一致** — 挂载为只读 / 关闭客户端缓存 | `--ro` / `--no-cache` |
| **目录列举提速的回退开关** — 关掉 READDIRPLUS（随目录项一并带回属性），退回普通 READDIR + 逐条 `LOOKUP`，仅供 A/B 性能排障；分页不受影响（是否协商 PLUS 看 `M_OPEN` ack 第 2 个字节——服务端**活引擎**报的 `supports_paged_readdir()`，当前每种引擎都在自己存储里分页，含派生/透镜） | `--no-readdirplus` |
| **分阶段延迟遥测** — opt-in 记录读/写/元数据各阶段耗时(离线聚合 p50/p90/p99/max 排障定位瓶颈；退出打印 + 周期落盘 + 隐藏节点 `.grove-stats`；非吞吐声明) | `--stats` / `--stats-file <路径>` / `--stats-interval <秒>` / `GROVEFS_STATS=1`(详见 §8.1) |
| **读缓存 TTL 调优** — 放大内核 attr/dentry 缓存 TTL(默认 2s),对读多/不可变树削减重复 LOOKUP/GETATTR;跨端新鲜度仍靠默认失效推送 + 新内核 `AUTO_INVAL_DATA` 兜底,`--no-cache` 强制归 0 | `--cache-ttl <秒>`(详见 §8.2) |
| **挂载级内容带宽整形** — 给本次挂载的内容读/写各上一道 GCRA 令牌槽(按字节铺开互不重叠的时间槽,长跑速率精确等于上限,超额只睡眠不丢字节;写侧延迟即背压),`0`=不限 | `--bw-read <速率>` / `--bw-write <速率>`(如 `50M`;env `GROVEFS_BW_READ`/`GROVEFS_BW_WRITE`;详见 §8.2) |

### 关于 `--view` 与路径容量

- **`--view` 与 Linux 用户名无关**——只是视图命名空间的**任意标签**。二进制不调 `getpwnam`、不校验 uid、也不要求 `useradd`。`alice`、`team-a`、`u42`、`研究组` 都能当作用户名——只要它是目标文件系统的合法文件名。它的作用只有两个:① 让服务端定位 `meta/<view>/<view>.db` 那棵树;② 在 FUSE mount 上打 `grovefs:<view>` 标签供 `mount`/`findmnt` 展示。**鉴权全部在服务端**——`--token` / `--require-api-key` 两道门,与 Linux 用户无关,也与「谁能读到存储根」无关。
- **一个用户一棵树、树内路径完全自主**——挂载后,在该 mountpoint 下可以 `mkdir`/`touch` **任意多个**文件与目录、**任意深度**、任意层级,与在自己 home 里操作无差异。不同用户隔离的粒度是「整棵视图树」,不是单个路径。manifest 只是预建骨架的便捷入口,不是路径数量的上限;挂载后随时可 `mkdir -p a/b/c/d/...`。

---

## 1. 环境准备

```bash
# 依赖:只需 Rust 工具链(edition 2021);不需要 libfuse 开发包,也不需要 pkg-config
# (FUSE 客户端是纯 Rust 的 fuser;非 root 挂载时靠发行版的 setuid 助手 fusermount/fusermount3)
# export PKG_CONFIG="$PWD/.build-bin/pkg-config"   # 现行依赖图无人查 pkg-config,删掉也照样构得成
export LC_ALL=C LANG=C
cargo build --release                                       # 产物:target/release/grovefs
```

可执行文件子命令:`mount` / `umount` / `data-server` / `meta-server` / `manager`(挂载引导)/ `view` / `mcp` / `apikey` / `web` / `refs` / `gc` / `import` / `du`。建视图的入口只有 `view create`(§3.0),`mount` 从不建库。

### 1.1 命令简写:环境变量与自动加载的配置文件

重复敲的长命令可以整体瘦身。每个旋钮的取值优先级恒为:
**命令行参数 > 当前环境变量 > 配置文件 > 内置默认值**。

| 旋钮(env) | 顶替的参数 | 说明 |
| --- | --- | --- |
| `GROVEFS_HOME` | `--home` | 默认存储根(节点侧动词与服务端;挂载不读) |
| `GROVEFS_META_SERVER` | `du --meta-server`(节点侧动词) | 元数据服务地址;**不再驱动 `mount`**——挂载的两个坐标只从 §4.2 manager 的签名 roster 解析 |
| `GROVEFS_DATA_SERVERS` | `du`/`gc --control-server` 的 `--data-servers`(节点侧动词) | 数据服务地址;**同样不再驱动 `mount`**(同上) |
| `GROVEFS_MANAGER` | `mount --manager` | 挂载引导服务的地址,`mount` **唯一**的坐标来源——由它解析出元数据/数据两个服务(§4.2);手敲 `--meta-server`/`--data-servers` 已从 `mount` 移除 |
| `GROVEFS_ROSTER_KEY_FILE` | `mount --roster-key-file` | 验 roster 签名的 key(64 hex 文件);`--manager` 缺它即拒挂 |
| `GROVEFS_REGISTER_WITH` | `meta-server/data-server --register-with` | 节点向哪个 manager 注册(§4.2) |
| `GROVEFS_JOIN_KEY_FILE` | `meta-server/data-server --join-key-file` | 授权注册的 join key 文件(客户端永不持有) |
| `GROVEFS_DEPLOYMENT` | `mount --deployment`、`--deployment`(服务端) | 属哪个 deployment(`manager define --name`;默认 `default`) |
| `GROVEFS_STRIPE_BYTES` | `mount --stripe-bytes` | 跨 server 条带的分块尺寸(默认 16MiB;只在 roster 解析出的 data 列表为多地址时生效,非法值拒绝启动) |
| `GROVEFS_MEMBER_ID` | `data-server --member-id` | 本 data-server 在条带集群中的稳定身份 id(每个成员唯一的 64 位整数;非法值拒绝启动;不给则该节点按历史位置模式参与条带) |
| `GROVEFS_TOKEN` | `mount --token`、`meta-server/data-server --token` | 集群准入口令 |
| `GROVEFS_DATA_ACCESS_KEY` | `meta-server --data-access-key`、`data-server --data-access-key` | 数据面准入绑定(Data-Access Capability)的共享 HMAC 密钥(hex,`openssl rand -hex 32`);两服务必须同值,`mount` 无需设(能力由 meta-server 在 `M_OPEN` 回包签发、客户端自动回放到数据面);§6.1.1 |
| `GROVEFS_META_DIR` | `meta-server --meta-dir` | 服务端元数据根(优先级:`--meta-dir` 参数 > 本 env > `--home` > `~/.grovefs`) |
| `GROVEFS_META_STORE` | `--meta-store`(`view`/`apikey`/`mcp`/`meta-server`/`data-server`/`du`/`import`) | 非 SQLite 后端寻址;未给 flag 时由本 env 回退(源码 `resolve_store()`)。`import` 吃同一个旋钮:给 `postgres://…`/`treedb://…` 时节点写进该档的树,字节仍硬链进执行机的 `--data-dir/blocks/`(§15.10) |
| `GROVEFS_API_KEY` | `mount --api-key` | 已有的 per-caller 凭据 env |
| `GROVEFS_MCP_API_KEY` | MCP `initialize` 握手 | 服务端整体预认证 |
| `GROVEFS_CONTROL_KEY` | `--api-key`(配合 `--control-server`) | 治理端口的管理员 key(`<id>:<secret>`);未设时回退 `GROVEFS_API_KEY`,两者都让密钥不进 argv |
| `GROVEFS_STATS` | `--stats` | `1/true` 开启遥测 |
| `GROVEFS_SQLITE_READ_POOL` | —（内部调优） | SQLite 每视图**暖读连接地板**，范围 0–16；默认 `READ_POOL_SIZE = 1`（一条空闲读连接约 3 个 fd），突发保留上限取 `max(地板, READ_POOL_RETAIN = 8)`——env 抬地板、天花板跟着抬，`0` 为完全惰性（每次读开/关）。它属于**服务端**的每个视图引擎和把库嵌进自己进程的调用方：挂载进程里没有引擎，客户端拿到的是 `M_READDIRP` 那类把 `offset/limit` 下推给服务端的帧。实测口径见 §8「一次 create 到底花在哪」：把服务端暖读地板从 1 抬到 8 不改变建文件并发曲线的形状，瓶颈在写侧 |
| `GROVEFS_PG_WRITE_POOL` | `meta-server --pg-write-pool` | PG 每视图写连接的**暖地板**（WARM floor）：引擎 open 时预填、**永不被回收**——每条连接带着自己 session 的 prepared statement（实测写事务 577µs → 316µs，回收它等于把它重付一遍）。默认 8、范围 0–64；池空仍按需临时建连 |
| `GROVEFS_PG_WRITE_POOL_MAX` | `meta-server --pg-write-pool-max` | 写连接的**保留上限**（RETAIN ceiling）：突发时按需建的连接，归还时最多留到这么多，静默过 `GROVEFS_PG_POOL_IDLE_SECS` 再被收回地板。默认（不设或 `0`）= 地板，高出一律归还即关。**它不是并发闸门**：上限之内的并发照样能临时建出更多连接，硬顶始终是 PG `max_connections` |
| `GROVEFS_PG_READ_POOL` | `meta-server --pg-read-pool` | PG 每视图读连接的暖地板，默认 4、范围 0–64（口径同上两条） |
| `GROVEFS_PG_READ_POOL_MAX` | `meta-server --pg-read-pool-max` | PG 读连接保留上限，默认 = 地板 |
| `GROVEFS_PG_POOL_IDLE_SECS` | `meta-server --pg-pool-idle-secs` | 高出地板的连接空闲多少秒后收回（默认 60，`0` 关闭回收）。视图级可用 `grovefs view pool --idle-secs` 覆盖（§6.2） |
| `GROVEFS_PG_SYNC_COMMIT` | —（内部调优） | PG 写连接会话级 `SET synchronous_commit`；默认 `on`（PG 默认），`off`/`false`/`0`/`async` 时 COMMIT 返回不再等本地 WAL 落盘。同台架（写语句缓存已在位）N=4 写路径 5,225 → 6,142 ops/s（+18%），N=1/N=8 在抖动内，代价是崩溃可丢最近若干已提交事务、配同步备机时也放弃等待确认（RPO=0 必须留 `on`） |
| `GROVEFS_META_WORKERS` | —（`meta-server` 内部调优） | 挂载面/治理面**各自一档** worker 数 = 同时在飞的后端调用上限，默认 8、合法范围 1–1024（解析不出或越界都按未设处理）；每端口另有 2 条 epoll 循环只收帧、从不下场处理请求，所以这个数与连接数无关。启动横幅按端口报出实际形状。**这个数不是越大越好**：并发落在同一份存储上时，默认 8 实测比 32 快约 7 倍（同视图 128 连接：8.845 对 64.505 µs/请求），多出来的 worker 只是在同一份存储的锁上排更长的队，推导与数据见 `docs/adr/0009-epoll-frame-isolation.md` §4 ④⑤ |
| `GROVEFS_META_THREADS` | —（`meta-server` 内部调优） | 设 `1` 让两面退回「每连接一线程」的形状（同台架上做 A/B 的出口，也是非 Linux 构建的默认形状）；其余取值等同未设。两个方向都实测过：低并发和每连接各挂自己的视图时线程面快 1.5–2.8 倍；并发变宽且落在同一份存储上时反过来慢 10.6–18.2 倍（同视图 128 连接：160.871 对 8.845 µs/请求），真实挂载同形（同一树 12 288 项、48 并发热扫：0.032 s 对 2.552 s），见 `docs/adr/0009-epoll-frame-isolation.md` §4 ④⑤ |
| `GROVEFS_GATEWAY_CTL_PIN` | —（`grovefs web` 专用） | 网关到治理口的连接形状。默认（不设，或任何非 `0` 值）用**常驻控制连接池**：一条 socket 钉住 admin 凭据，省下每 op 的 TCP 建连与认证那两次查询；设 `0` 退回「一请求一连接」。开关存在的理由是它让 A/B 能在**同一部署、同一二进制**里做，也是运维的 kill switch。实测（四机 PG 档、同机两臂交错）：串行 p50 −19…−43%、服务端 CPU/op −10…−50%；并发只在 P=16/32 出真收益（+18%/+25%，P=32 p50 26ms vs 83ms），P≤8 的差值压在轮间散布里。两臂审计行数相同、op 回答逐字节相同（§3.5.2） |
| `GROVEFS_CONTROL_PLANE` | `meta-server --control-plane` | 分片环共享的控制面地址(PG 连接串)。分片那三枚 flag 各有 env 槽,为的是「一次声明、每机不同」:fleet 把本项写进**共享的 systemd unit drop-in**,每台实例的命令行只给 `--shard-id`(§5.6) |
| `GROVEFS_SHARD_RING` | `meta-server --shard-ring` | 环文本 `m1=HOST:PORT,m2=HOST:PORT`——环里每台必须**逐字一致**,存的地址是各自的 `--listen`(挂载口),不是 `--control-listen`(治理口)(§5.6) |
| `GROVEFS_SHARD_ID` | `meta-server --shard-id` | 本进程在环里的名字;放置表按它判定「这棵树归我服务」,启动横幅的 `this instance is 'm1'` 报的就是它(§5.6) |
| `GROVEFS_SHARD_SWEEP_SECS` | `meta-server --shard-sweep-secs` | 被降级的实例多久重读一次放置表,默认 5;它**等于**「两个实例同时握着一棵已搬走的树」的窗口长度,`0` 一律启动拒绝(§5.6) |
| `GROVEFS_TREEDB_CONNS` | —(`--features treedb` 档内部调优) | 每棵引擎树打开的连接数,默认 `4`、合法范围 1–64(越界与读不出都按未设处理)。它在树 open 时定死,不随突发涨落、静默后也不缩回——那一档没有 PG 那样的池概念 |
| `GROVEFS_XFER_CHUNK` | —(远程治理传输内部调优) | `view export`/`view import` 走治理口时一条 transfer 消息的载荷,默认 4 MiB、夹在 1 MiB..64 MiB 之间;服务端按同一上限收口,客户端调大不会超过它。调小它的两个理由:链路预算紧、或要把多块切分路径逼出来(60 B 与 4 MiB 窗口回同样的行,`xfer` 套件钉住) |
| `GROVEFS_LOCK_LEASE_SECS` | —(内部调优) | 分布式 advisory 锁的租约秒数,默认 15(`src/meta.rs` 的 `LOCK_LEASE_SECS`)。持锁挂载每 `lease/3` 续一次,健康的持有者碰不到到期线,它只兜「守护进程自己崩了、`release` 没跑成」那一种情况——锁最多卡一个租约。首读即缓存,改完要重启进程 |
| `GROVEFS_ASCII` | —(CLI 输出) | 非空且不等于 `0` 时,CLI 的框线/对勾退化成纯 ASCII,与「终端不是 UTF-8 locale」时同一形状(重定向进文件的输出本来就走 ASCII)。颜色不受它管,那一路是 `NO_COLOR`/`CLICOLOR=0`/`TERM=dumb`/`FORCE_COLOR` |
| `GROVEFS_COLUMNS` | —(CLI 输出) | 强制 CLI 的换行宽度(单元格数,小于 20 视为未设)。不设时依次读 `COLUMNS`、问终端 ioctl;输出进管道或重定向时按无限宽处理、不折行——所以 §5.6 验收第 ⑪ 条「把治理回包经管道读回必须是一行」的形状靠这条保证 |

在以上 env 之上,grovefs 启动时还会**自动加载一个 `KEY=VALUE` 配置文件**填入尚未设置的变量——这样连 export 都不用每次敲:

```bash
# 查找顺序: $GROVEFS_CONFIG 指定路径 > $HOME/.config/grovefs/grovefs.conf
# (只认 GROVEFS_* 键,其余行提示后忽略)
cat > ~/.config/grovefs/grovefs.conf <<'EOF'
GROVEFS_MANAGER=192.168.1.10:50055
GROVEFS_ROSTER_KEY_FILE=/etc/grovefs/roster.key
GROVEFS_TOKEN=s3cret            # 文件里有口令就 chmod 600(与 env 里放口令同一契约)
EOF
chmod 600 ~/.config/grovefs/grovefs.conf

# 之前: grovefs mount --view alice -m /mnt/alice \
#         --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token s3cret
# 之后: 只剩"这次挂哪个视图到哪儿"(坐标从 GROVEFS_MANAGER 的签名 roster 解析)
grovefs mount --view alice -m /mnt/alice
```

格式细节:支持 `#` 注释、空行、可选 `export ` 前缀(同一文件可兼作 shell 脚本)、单/双引号包裹的值;非 `GROVEFS_*` 键与缺 `=` 的行会打一行带文件名:行号的警告后被忽略;显式指定的 `$GROVEFS_CONFIG` 读不到时警告后继续(不致命)。后台挂载的 re-exec 子进程继承环境,简写同样生效。`--view`/`-m` 刻意不收录——每次挂载都不同,写进默认值是错的。

多集群注意:这些值是一套**进程级全局坐标**,一条命令只读一份文件,不按挂载点/视图自动匹配。切集群用逐次 `GROVEFS_CONFIG=~/grovefs-B.conf grovefs …`(每集群一份文件、`chmod 600`),不要常驻 export——已导出的同名变量会**静默压过**另一集群的配置文件(文件只填尚未设置的键);挂载回显 `using remote metadata service at …` 可核对坐标。控制面的 `--meta-dir` 没有 env 回退、逐集群显式给;`GROVEFS_META_STORE` 是全局键,残留 export 会把治理命令指向另一套 PG,切集群前 unset。

回归覆盖:`bash .build-bin/run_all.sh config`(37 条断言:优先级链、解析边界、纯由文件驱动的真实 FUSE 挂载、以及第 7 节 —— 任何来源都没给坐标时的硬拒:退出码 1、逐字文案、不留下任何挂载点;外加挂载横幅与「挂载不碰 `--home`」这条零足迹契约)。

---

## 2. 快速上手:本机最小集群

一棵视图**永远由两个服务提供**:`meta-server` 管树、`data-server` 管字节;而挂载**只从
`manager` 的签名 roster 拿到这两个坐标**,不再手敲 IP:PORT。最小的集群就是在本机回环上
把 `manager` + 这两个服务起起来——同一个存储根 `BASE`,`meta/` 落每视图一棵树、`blocks/`
落内容对象(换成两台机器命令一字不改,只是地址不同)。为什么挂载没有「本机单盘」退路、
坐标又为什么只能经 manager 引导,见 `docs/adr/0001-manager.md` 与 `docs/adr/0002-no-local-mount.md`。

```bash
Y=./target/release/grovefs
BASE=/data/myfs                       # 存储根:两个服务共用

# 1) 声明拓扑并起 manager(首次 serve 会签发 join.key / roster.key 到 $BASE/manager/)
$Y --home $BASE manager define --meta 127.0.0.1:50053 --data 127.0.0.1:50100
$Y --home $BASE manager serve --listen 127.0.0.1:50055 &

# 2) 两个服务向 manager 上报自己活着(同一存储根 = 最小集群)
$Y meta-server --meta-dir $BASE --listen 127.0.0.1:50053 --advertise-addr 127.0.0.1:50053 --register-with 127.0.0.1:50055 --join-key-file $BASE/manager/join.key &
$Y data-server --data-dir $BASE --listen 127.0.0.1:50100 --advertise-addr 127.0.0.1:50100 --member-id 0 --register-with 127.0.0.1:50055 --join-key-file $BASE/manager/join.key &

# 3) 显式建两个视图(唯一的建视图入口)
$Y view --meta-dir $BASE create --view alice
$Y view --meta-dir $BASE create --view bob

# 4) 挂载:两个坐标只从 manager 的签名 roster 解析(默认转后台:挂载点就绪即返回;要前台显示加 --foreground,Ctrl-C 即卸载)
$Y mount --view alice --mountpoint /mnt/alice --manager 127.0.0.1:50055 --roster-key-file $BASE/manager/roster.key
$Y mount --view bob   --mountpoint /mnt/bob   --manager 127.0.0.1:50055 --roster-key-file $BASE/manager/roster.key

# 5) 像普通目录一样读写
mkdir -p /mnt/alice/projects/2026
echo "年度报告" > /mnt/alice/projects/2026/报告.txt
ls /mnt/bob                                      # bob 看不到 alice 的文件

# 6) 卸载
$Y umount --mountpoint /mnt/alice
fusermount -u /mnt/alice                          # 等价
```

**视图隔离**:`/mnt/alice` 与 `/mnt/bob` 是两棵独立的树,互不可见。层级(mkdir 的嵌套目录)完全自定义。

**坐标不手敲**:客户机从不写服务地址,挂载只给 `--manager HOST:PORT --roster-key-file F`,
由 manager 的签名 roster 解析出那两个坐标(§4.2)。roster 只在挂载那一刻被读一次,不在 IO
路径上;`mount` 已不再接受手敲的 `--meta-server`/`--data-servers`——这是**替代**,不是叠加。

**不给引导会怎样**:`mount` 拿不到 `--manager`(或 `GROVEFS_MANAGER`)就当场退出,不做任何"退而求其次"。逐字回显:

```text
$ grovefs mount --view team -m /mnt/team
error: a mount resolves its cluster coordinates from the deployment's manager: there is no longer a way to name a metadata or data service by hand. Pass --manager HOST:PORT --roster-key-file PATH (or the GROVEFS_MANAGER / GROVEFS_ROSTER_KEY_FILE env knobs) to fetch the deployment's SIGNED roster and dial the meta- and data-servers it declares. Directly naming the addresses was removed on purpose: one --home holding a view's tree AND its bytes would make every client an authoritative store, and hand-typed lists let two mounts of one view dial different (or half a) cluster; a manager declaring the topology once and every client verifying the same signature is what keeps them consistent. Start the services with --register-with the manager, then `grovefs manager define`/`serve` it. --home stays the store root of the node-side verbs (view create, gc, import, apikey, du) and of the servers themselves, never of a mount.
```

`GROVEFS_MANAGER` / `GROVEFS_ROSTER_KEY_FILE`(或 §1.1 配置文件里的同名键)同样满足这条要求。roster 解析出的元数据列表可含故障转移项、数据列表可含条带成员(§4、§5.5),语义与手敲时一致,只是值只能来自签名 roster。挂载为什么没有本地退路(动机、否决的方案、换来的代价)见 `docs/adr/0002-no-local-mount.md`,坐标为什么只能经 manager 见 `docs/adr/0001-manager.md`。

---

## 3. 视图定制与治理:manifest、透镜、派生、别名、fork

`view create --manifest` 可在创建视图时一次性铺好目录骨架。manifest 每行只支持两种指令,路径**相对视图根**——`mkdir projects` 与 `mkdir /projects` 是同一个目录:

```text
# 这是注释,行首 # 会被忽略
mkdir projects
mkdir projects/2026
touch projects/2026/README.txt
```

```bash
$Y view --meta-dir $BASE create --view alice --manifest ./seed.txt
created BASE view 'alice' at /data/myfs/meta/alice/alice.db
applied seed manifest ./seed.txt
  deletes in a base view free the underlying object once no other view references it;
  reshape it with `view define` or publish it under a name with `view alias`.
$Y view --meta-dir $BASE create --view alice --manifest ./seed.txt   # 重跑同一条命令
error: view 'alice' already exists — remove it first (`grovefs view rm --name alice --base`) or choose a different name
```

两条边界要说清:① `view create` **拒绝重名**,所以"重复执行不报错"说的是**播种器**而不是这条命令——同一段清单再灌一次时,已有的名字逐个跳过、只补新名(单测 `seed_manifest_takes_relative_and_absolute_paths_alike` 钉住这一点,第二次跑计数为 `0/0`);② `touch` 开的空对象落在**与元数据同根的 `blocks/`** 里,这是 `view create` 与 `meta-server` 对这条命令共同的假设——`data-server` 用另一个 `--data-dir` 时那些对象它看不见,那种部署只用 `mkdir` 行铺骨架、字节经挂载写。PG 后端下 `--manifest` 整体被拒(`seeds a SQLite db file; under --meta-store postgres://… mount the view and write the files instead`),它不产本地库。

挂载后即可看到预建的层级。

### 3.0 四种视图一张表看懂(小白版)

> 这一节只回答三件事:**四种视图分别是什么、每条命令会生成哪些文件/表、参数怎么填**。
> §3.1–§3.4.1 是操作细节;第一次接触建议先读完这一节,再照 §3.2/§3.4 的例子做。

> **显式创建(必读)**:`meta-server` 在 `M_OPEN` 上只有一条规则——`meta/<名字>/<名字>.db`(PG 下是 `grovefs_v_<hex>` schema)不存在时直接拒绝,带可读原因,**从不**在挂载时创建空库;这条规则没有开关。服务端启动就把契约打在日志里(`.build-bin/test_*.sh` 的多个套件断言这行原文):
>
> ```text
> meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition (`grovefs view --meta-dir <dir> create --view <name>`); no empty tree is ever auto-created
> ```

**先纠正一个最常见的误解:写入数据不等于创建基视图。** 往挂载点里 `mkdir`/`echo` 只是往**已经存在**的树里加节点;而 `mount --view <名字>` 撞上服务端没有这棵树时,握手就被拒,而且服务端什么都不写:

```text
$ grovefs mount --view nosuch -m /mnt/nosuch --manager 127.0.0.1:50055 --roster-key-file ~/roster.key
error: view 'nosuch' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree; create it first: `grovefs view --meta-dir <meta-dir> create --view nosuch` (or seed a tree with `grovefs view import`)
```

建基视图的入口只有 `view create --view`(它会先检查名字没有被派生/别名/fork 占用),以及 `import --view V --source DIR` / `view import`(目标不存在时建树)。

#### 1. 一句话类比

| 形态 | 类比 | 一句话记住 |
| --- | --- | --- |
| **基视图**(base) | 仓库正本 | 数据归属的正本;能写内容、删名会回收字节 |
| **派生视图**(derived) | 正本上的只读滤镜 | 规则存在控制面(SQLite 本地基视图目录 `meta/<基>/lens_D.layout`、nested 默认;flat 在 `meta/views/`;PG `grovefs_control.view_defs`;treedb 档仍在服务端本地 `.layout`),挂出来只读;数据仍是基视图那份;名必须 `lens_` 前缀 |
| **纯别名**(alias) | 门牌号 | 给正本换一个公开名字,挂出来就是正本,全树可写;名必须 `bias_` 前缀,定义落 `meta/<真>/bias_A.layout` |
| **fork** | 复印的目录册 | 目录项复制一份、可随意整理;字节仍共用,内容写不进去 |

#### 2. 四种形态一张表

| | 基视图 | 派生视图 | 纯别名 | fork |
| --- | --- | --- | --- | --- |
| **本质** | 一棵真实物理树 | 基树 + 规则(不建树) | 名字 → 真实视图(不建树) | 一棵独立物理树(目录项从基树复制) |
| **创建命令** | `view create --view V` | `view define --name lens_D --base B --rules F` | `view alias --name bias_A --real R` | `view fork --name F --base B` |
| **新增文件** | `meta/V/V.db` | `meta/B/lens_D.layout` | `meta/R/bias_A.layout` | `meta/B/F/F.db` + `meta/B/F/F.layout`(定义随树) |
| **挂载后能改目录** | 能 | 不能(只读) | 能 | 能 |
| **挂载后能写内容** | 能 | 不能(`EROFS`) | 能 | 不能(`EROFS`) |
| **删一个名字时** | 摘基树的名字;账本归零才释放字节 | 派生挂载只读,删不了(走基) | 等同在真实视图上删;账本归零才释放 | 只摘 fork 自己的名字;基树不动;账本归零才释放 |
| **删除整个视图时** | `view rm --base`:删树 + 回收无人持有字节 | `view rm --name`:只删定义 | `view rm --name`:只删定义,真名恢复可挂 | `view rm --name`:删定义 + 自己的树 + 重建账本 |
| **典型用途** | 真正存数据 | 团队共享一份只读形状 | 隐藏存储真名/换公开名 | 在基数据上做可整理的独立分支 |

**选型一句话**:要存/改内容 → 基视图;只想只读地改形状 → 派生;只想换公开名 → 别名;想独立整理目录但不上传 → fork。

> 「新增文件」那行是 **v3 家族布局**的 `nested` 默认落点:派生 `lens_D`、别名 `bias_A` 的定义写进**基视图自己的目录**(`meta/B/`、`meta/R/`)里,名字自带 `lens_`/`bias_` 前缀,文件名即知用途与归属;fork `F` 的定义则和自己的树同在 `meta/B/F/`。想让基目录更清爽就切 `grouped`(落 `meta/B/forks/F/F.db`、`meta/B/views/lens_D.layout`);要回到 v2 的顶层平铺就切 `flat`(`meta/F/F.db` + `meta/views/*.layout`)。三种模式用 `grovefs layout set-family flat|nested|grouped` 或 `meta-server --family-layout` 选定,记在 `meta/.family`(缺省 `nested`)——**只管新建往哪落,读取一律扫描**,所以旧布局存量照读、混放共存(§4、§12.4)。前缀是治理规则,**仅对新建生效**:无前缀的 `view define`/`view alias` 会被拒绝并提示写法,存量旧名照读照用。为什么种类必须写进名字而不是只写进路径、三个写入口(CLI / MCP / 控制台 `def.put`)为什么共用同一句拒绝文案、以及被否的方案,见 `docs/adr/0007-def-name-prefix.md`。

> **哪些形态有“实体”,三档后端各存哪里**:基视图与 fork 各有一棵自己的物理树(引擎里的 `node` 表);派生(lens)与别名**没有实体**——一份 lens 只是「基视图 + 规则文本」,一个别名只是「名字 → 真实视图」,它们占的全部存储就是控制面里的一条定义。定义与控制面落在哪,随服务端的后端档位走,三种形状互不相同:

| 形态 | 有实体 | SQLite(默认,`--meta-dir D`) | PostgreSQL(`--meta-store <spec>`) | treedb(实验档,`--meta-store treedb://…`) |
| --- | --- | --- | --- | --- |
| **基视图** | 一棵物理树 | `D/meta/V/V.db` | schema `grovefs_v_<hex(V)>` | `treedb-server --dir` 里的一棵树 |
| **fork** | 一棵物理树(目录项拷自基) | `D/meta/<基>/F/F.db` + 同目录 `F.layout` | 另一个 `grovefs_v_<hex(F)>` schema,定义是 `view_defs` 一行 | 引擎里的一棵新树,种在**基所在的那个实例**上;定义仍是本地 `D/meta/<基>/F/F.layout` |
| **派生 lens** | 无——规则文本 | `D/meta/<基>/lens_D.layout` | `grovefs_control.view_defs` 一行 | 本地 `D/meta/<基>/lens_D.layout`,**不进引擎** |
| **纯别名** | 无——名字映射 | `D/meta/<真>/bias_A.layout` | `grovefs_control.view_defs` 一行 | 本地 `D/meta/<真>/bias_A.layout`,**不进引擎** |

> 同一张分布表覆盖 apikey、网页账号与授权、调用审计:SQLite 与 treedb 档落在服务端本地 `<meta-dir>/meta/_control/{api_keys,web_accounts}.db`,PG 档落在 `grovefs_control.{api_keys,web_accounts,web_grants,mcp_calls}`(本地一份都不落)。**跨视图账本是唯一分档的一行**:SQLite 记在 `<meta-dir>/meta/_control/refs.db`,PG 记在共享表 `grovefs_refs.holders`,而 treedb 档没有本地账本——持有数由引擎逐 op 维护,那一档的 `_control/` 下根本不会出现 `refs.db`(`refs rebuild` 在该档被当场拒,§15.9)。逐档细节见 §5.0。

> “能不能写内容”是硬契约:派生挂载在客户端就是只读挂载;fork 的结构操作放行,`write`/`truncate` 由客户端回 `EROFS`。服务端对派生名的写意图另有 `EPERM` 门禁,绕过客户端也写不进去。**派生/别名/fork 都不是安全边界**——能挂基名的人仍看到全树;硬隔离用独立视图 + token/API key(§6)。

**写不进去时,在哪一步报错**(运维排错速查;逐 `open` 探针回显与成因见 docs/docs.md §12):

| 形态 | 结构写<br>mkdir/rename/unlink | 内容写·截断类<br>`O_TRUNC`/`truncate` | 内容写·追加/普通写<br>`O_WRONLY`/`O_APPEND` 的 `write()` | shell `>>` 追加观感 |
| --- | --- | --- | --- | --- |
| **基视图**(可写 key) | 放行 | 放行 | 放行 | rc=0,确实落盘 |
| **纯别名** A→R(底层可写) | 放行(同一棵树) | 放行 | 放行 | rc=0,写 A 即写 R |
| **派生透镜** D over B | `EROFS`(整树只读) | `EROFS` | `EROFS` | 写不过去,`>>` 也报错 |
| **fork**(结构可写/内容只读) | 放行 | `EROFS` **在 open 即拒**(`>` rc=1) | `EROFS` **在首次 `write(2)` 即返**(新建空文件后的第一个写同样当场拒) | rc=1 报“只读文件系统”,无假成功 |
| **只读 key** | 重挂:同派生透镜整树拒;`apikey set-ro` 原地切换:服务端门禁拒,失败在 fsync 往返可见 | 同左两分支 | 同左两分支 | 重挂后无假成功;仅 `set-ro` 切换瞬间已有挂载内 `>>` 仍可能 rc=0(ro 生效/恢复各有 ≤1s 复检窗口) |

> ⚠ 内容只读的挂载不启用页缓存写回,**首次 `write(2)` 即返 `EROFS`**,shell `>>` 的 rc 可靠。唯一例外:**经服务端(meta/data-server)挂载运行中的视图被 `apikey set-ro` 原地切换**——内核挂载标志无法中途改变,切换瞬间的追加写仍可能 rc=0 而字节未落盘(失败在 fsync 往返时可见,≤1s 复检窗口);要确认这类切换已生效,重新挂载后观察 open 即拒即可。每一次挂载都经服务端,所以 `set-ro` 对每一次挂载都成立——不存在“客户端自己管准入”的形态。

#### 2.1 三个常见追问(别把“滤镜”当成“复制”)

| 追问 | 答案 | 从哪里能看出来 |
| --- | --- | --- |
| 派生视图是不是把基视图**复制**了一份,只是对用户只读？ | **不是复制。** 派生只落一份 `.layout` 文本(`base B` + 规则),不复制任何目录项、不复制字节。每次读目录时,服务端按规则在基树上**实时算出**显示形状。 | `view define` 不建 `meta/B/lens_D.db`;目录里只有 `meta/B/lens_D.layout`(nested);`view list` 打的是 `view 'lens_D' -> base 'B': 1 hide, 1 only, 1 reloc rule(s) (read-only)` 而不是“一棵树”;改规则后经服务端 ≤2s 换形。代价是目录也不能改、内容写 `EROFS`——因为它本来就没有自己的目录项可改。 |
| 别名是不是就是基视图,只是换了个名字？ | **是。** 别名没有自己的元数据;解析时把名字换成真实视图 `R`,之后读目录、建目录、写文件、删文件全部落在 `R` 的**同一棵树、同一份字节**上。 | 别名只占 `meta/R/bias_A.layout` 一行 `alias R`(nested;flat 下在 `meta/views/bias_A.layout`),没有 `meta/A/A.db`;`view alias` 后写 `bias_A/` 里的文件,在 `R/` 里立刻看得到(同一个 inode)。唯一区别是**名字治理**:别名存在期间 `mount --view R` 被拒,一个真实视图同时只能有一个别名(`--retire` 轮换)。 |
| fork 是不是一份完整元数据,能改目录但删不掉底层数据？ | **前半句对;后半句要分清“删名字”与“删字节”。** fork 复制基树的 `node` 行(目录项,含 inode/硬链接关系),所以有自己完整、可改的目录树;内容写 `EROFS`。在 fork 里删名字只摘 fork 自己的目录项,基树不动;字节是否回收看 `refs.db` 账本——没有任何视图再持有该对象时才真正删除。 | `view fork` 会新建 `meta/B/F/F.db` 与同目录的 `meta/B/F/F.layout`(nested)并在 `refs.db` 记账;`rm --name F` 删的是 fork 自己的树 + 定义,基树与仍被持有的字节不动;基树后来新增的文件不会自动出现在 fork。 |

#### 2.2 派生视图有必要吗？能不能用「别名 + 只读 API key」代替

**只在你要「整棵树只读」时可以代替;只要你需要改形状,就不能。** 两者管的是**两个正交维度**:key 管「能不能写」,派生管「看得见什么、在哪个路径」。

| 维度 | 别名 `A -> R` + 只读 key | 派生视图 `D over B` |
| --- | --- | --- |
| 挂载后看到的树 | **整棵树**(实测 `ls` 出 `docs raw secret`) | **规则留下的形状**(同一份数据,实测只有 `docs`) |
| 被排除的名字 | 看得见、读得到,只是写不了 | **名字不存在**,`ls` 报 `ENOENT`,连存在性都不泄露 |
| 能否重组路径 | 不能(形状与 `R` 完全一致) | 能(`map`/`link` 把 `/raw` 挂到 `/archive/raw`) |
| key 的粒度 | 只有「绑定某个视图 + ro/rw」两档(`apikey create --view`,没有路径参数) | 规则本身是**路径级**的,可以精确到子目录 |
| 数量与名字 | 一个真实视图**只能有一个别名**,且别名存在期间真名不能挂(第二个别名被拒,原文:`one public name per real view`,轮换用 `--retire`) | 数量不限,每个派生各占一个名字,基视图照旧可挂 |
| 只读的性质 | **权限**:经服务端挂载时可原地 `set-ro` 热切换(双向热生效;仅握手时已落内核只读的挂载解除需重挂,见下) | **契约**:换成无限制 rw key 挂载,`mkdir` 仍是 `EROFS` |
| 分发成本 | 要发密钥、要轮换/吊销 | 服务端一份文本,改一行 ≤2s 生效,不用发东西 |

实测的只读 key 热切换方向(重要——切换靠服务端活会话复验 tick,而每一次挂载都经服务端,所以下面每条对任何挂载都成立):**rw → ro 是热生效的**(挂载中 `set-ro` 后 `mkdir` 变 `EPERM`,不用重挂);**以 rw key 建立的挂载被 `set-ro` 后再 `--rw` 切回,恢复写同样热生效**——本机实测(`.build-bin/repro_setro_resume.sh`):切换后复检窗内仍有至多一个 tick 的残留拒绝(`EROFS`),tick 过后同一挂载直接 `write+fsync ok`,无需重挂,失败的写尝试不留字节。**只有握手时 key 已是 ro、内核已落只读的挂载**,`set-ro --rw` 改不了内核标志、`mkdir` 仍 `EROFS`,必须重挂(或直接用 rw key 重挂)。命令输出里「no reconnect, no remount」对服务端门禁的双向切换成立,对内核只读的解除不成立。

**结论**:对外分享只有两种诉求时——
- 只是「别让人写」→ 只读 key 足够,连别名都不需要(直接把 ro key 发给对方挂 `R`);
- 还要「别让人看见全部」或「换个路径给他」→ 必须用派生(或独立视图);
- 两者可以叠加:派生给形状,key 给权限。**安全边界始终是 key/视图,`.layout` 只是呈现规则。**

#### 2.3 fork 的四步账本实测:删名字 ≠ 删字节

一份 `hello world`(账本 `holders=1`),`fork` 后的走向:

| 步骤 | `refs.db` | `blocks/<bucket>/<key>` | 基视图还能读吗 |
| --- | --- | --- | --- |
| 基视图写入 `big.bin` | `holders=1` | 在 | 能 |
| `view fork --name exp --base team` | `holders=2` | 在(字节没复制) | 能 |
| 在 fork 里 `rm big.bin` | `holders=1` | **还在** | 能(`cat` 仍是 `hello world`) |
| 基视图也 `rm big.bin` | 行消失(`0`) | **回收**,桶目录空 | 不能 |

两点容易被忽略:`fork` 的「可写」只到结构层——`mkdir`/`rename`/`unlink` 放行,**连它自己 `touch` 出来的空文件也写不进内容**(`EROFS`);而且块路径不是 `data_ref` 的前缀,是 `FNV-1a(key) % 256` 的桶(`blocks/b4/<key>`),按 key 前缀去找会以为「块丢了」。

#### 2.4 能不能用「fork + 删行」代替派生,不要 `.layout`

**能物化出同样的可见形状,但换来的是快照语义。** 在 fork 里删掉行,被删的名字在该视图里就真的不存在了(`ENOENT`),基树不动——这条今天就能用,不需要任何新机制。问题不在「能不能藏」,在「之后怎么活」:

| | fork + 删行 | 派生(`.layout`) |
| --- | --- | --- |
| 可见形状 | 删行 = 隐藏,物化在 `meta/B/F/F.db`(nested) | 规则算出,不落行 |
| 基树新增/改名/改属性 | **不跟随**(复制发生在一瞬间,要重新 fork) | **立刻跟随**(每次 readdir 现算) |
| 成本(20,201 个条目实测) | `fork` 0.61s、**20,201 行 / 3.5 MB** | `define` 0.00s、**47 字节** |
| 成本(100,002 个条目实测) | `fork` **0.65s**、`meta/B/F/F.db`(**12 MB**,nested)+ 定义 13 字节 | `define` 0.00s、100 条规则 **2.9 KB** |
| 改一次「藏哪些」 | 重新 fork,或手改行(改完就和规则脱节) | 改一行,服务端 ≤2s 生效 |
| 只读保证 | 结构默认可写,要另加一个标志才只读 | 天然只读(换 rw key 也 `EROFS`) |
| 能否看出「藏了什么」 | 看不出来——行没了,审计无法区分「藏了」与「从来没有」 | `view list` 直接报 `1 hide, 1 only, …` |
| 多个外部视角 | N 份拷贝 × N 行 | N 份文本 × 几十字节 |

按实测外推(100,002 条 → 12 MB、0.65s,约 125 B/行):1000 万条目的视图,**每多一个「fork 当透镜」就多约 1.25 GB 元数据、约 65 秒复制**;派生 100 条规则才 2.9 KB。

> 想要「定义也是一行表」:PG 后端本来就是 `grovefs_control.view_defs` 的一行(SQLite 侧用文本文件,是为了能直接手改、能 `git diff`、不需要 schema 迁移)。

**「让 fork 跟随基树写入」能不能靠往 fork 追加元数据实现?今天不能,也没有这个入口。** fork 的 `node` 行只有自己的 `id/parent_id/name/ino/data_ref`,没有「这行来自基树哪一行」的回指,也没有变更序号;要跟随就得在基树每次 create/rename/unlink 时产出增量、写进 fork,再解决冲突(基树改名 vs fork 已把该条目整理到别处)——那是一套新的同步协议,不是「追几行元数据」。今天有三条现成路径:

- **要快照、要能整理** → fork;基树变了就重新 `view fork`(100k 0.65s / 12 MB)。重建会丢掉 fork 侧的整理,所以用「蓝绿」:fork 到新名 `F2` → 挂载验证 → 客户端切过去 → `view rm --name F`。
- **要活跟随、不要独立树** → 派生(`.layout`):基树一变,下次读目录就是新形状;代价是挂载只读、目录不能整理。
- **在别的机器上重建 fork** → `view export` + `view import --as-fork B`(§3.4.2),同样是一次性快照。

**选型**:需要「冻结一份、跟基树脱钩」→ fork(想藏就删行);需要「同一棵活树的多套只读视图」→ 派生。两者是**时间语义**不同(快照 vs 规则),不是同一个功能的两种写法。

#### 3. 每条命令会生成/改动什么

> 路径以 SQLite 存储根 `D` 为例,并**按 v3 家族布局的 `nested` 默认落点显示**——派生/别名的定义落进基视图自己的目录(`meta/B/`、`meta/R/`),fork 的定义与树同目录随行(`meta/B/X/X.layout`);`flat`(顶层 `meta/views/`+`meta/F/`)与 `grouped`(`meta/B/forks/`、`meta/B/views/`)见本节末与 §12.4。**读取一律扫描**,所以下表任一行描述的三种布局存量都能被解析。PG 后端没有本地 `.db`/`.layout` 文件,对应物见本节末尾。命名约定:派生视图名必须 `lens_` 前缀、纯别名名必须 `bias_` 前缀(文件名即知用途与归属),fork 名不限。

| 命令 | 生成/改动 | 不动什么 |
| --- | --- | --- |
| `grovefs view --meta-dir D create --view V [--manifest F]` | 新建 `D/meta/V/V.db`(内含 `node`/`ctrl`/`locks` 三张表);`--manifest` 再往树里写目录/空文件节点 | 不改其它视图 |
| `grovefs mount --view V --manager MGR --roster-key-file KEY`(唯一的挂载形态) | 服务端**扫描**解析 `V`:命中 `V` 的定义(别名换名、派生套只读透镜、fork 开自己的树,nested 下在 `D/meta/<基>/V.layout`、flat 下在 `D/meta/views/V.layout`),否则打开 `V` 的树(基视图 `D/meta/V/V.db`、fork `D/meta/<基>/V/V.db`);都扫不到 → **直接拒绝**并提示先 `view create`。客户端不落盘 | 不改已有树 |
| `grovefs view --meta-dir D define --name lens_X --base B --rules F` | 写/覆盖 `D/meta/B/lens_X.layout`(nested;flat 下 `D/meta/views/lens_X.layout`),正文含 `base B` 一行,其余行是规则;名字必须 `lens_` 前缀 | 不建 `lens_X.db`,不复制/移动任何内容 |
| `grovefs view --meta-dir D alias --name bias_A --real R [--retire bias_OLD]` | 写/覆盖 `D/meta/R/bias_A.layout`(nested;仅一行 `alias R`);名字必须 `bias_` 前缀;`--retire` 再删旧别名定义 | 不建 `bias_A.db`;`R` 的数据不动 |
| `grovefs view --meta-dir D fork --name X --base B` | 新建 `D/meta/B/X/X.db`(nested;复制 B 的 `node` 行,保留 inode/硬链接);写 `D/meta/B/X/X.layout`(仅一行 `fork B`,与 fork 自己的树同目录);在 `D/meta/_control/refs.db` 登记共享字节 | 不复制字节;不改 B 的树 |
| `grovefs view --meta-dir D rm --name X` | 删扫描命中的 `X` 定义;若 X 是 fork,再删其树 `D/meta/B/X/X.db`(+WAL/SHM)并重建 `refs.db` | 派生/别名不动数据;fork 不动基树与仍被持有的字节 |
| `grovefs view --meta-dir D rm --name V --base` | 删 `D/meta/V/V.db`(+WAL/SHM),重建 `refs.db`,从 `--data-dir`(默认 `D`)回收**无人再持有**的对象 | 别的视图仍持有的字节保留 |
| `grovefs mount … --layout F` | 规则文件不落盘;客户端把 `F` 包在**已解析**的 provider 外面,与已发布的派生定义**叠加**(实测见 §3.0 坑 5) | 不改服务端状态;只影响本次挂载 |
| `grovefs view --meta-dir D export/import --view V` | 导出:一个 JSONL 文件;导入:新建 `D/meta/V/V.db`(`--meta-store postgres://…` 下导入在库里开出该视图的 schema,§15.9) | 不搬字节(字节要另拷 `blocks/` 或交给 data-server 的数据根) |

几条容易忽略的规则:

- **定义只是文本槽**:`view define/alias/fork` 写的是一份 `.layout` 文本(派生/别名 nested 默认落在基视图目录 `meta/<基>/<名字>.layout`,名字带 `lens_`/`bias_` 前缀;fork 的定义与自己的树同目录 `meta/<基>/<名字>/<名字>.layout`;flat 落 `meta/views/<名字>.layout`),只有 fork 会额外新建一棵树目录(nested `meta/<基>/<名字>/<名字>.db`;flat `meta/<名字>/<名字>.db`)。
- **定义可以先于基树存在**:`view define` 允许 base 还没建(会提示),但**挂载时**服务端强制 base 必须已创建,否则派生名拒挂。建议顺序仍是“先 `view create` 基视图,再 define”。
- **删定义不热作用**:`view rm --name` 后,新挂载立即看不到定义;已经挂着的派生/别名连接会保持旧解析,直到重挂(或服务端缓存被 HA/快照事件清掉)。
- **删基视图有四道守卫**:名字本身不能还被定义治理;不能有别的派生/别名/fork 指向它;本机不能还挂着;PG 里的树也必须**用同一条命令**删(`view --meta-store postgres://… rm --base`)——销账与 `DROP SCHEMA` 在同一事务里完成(§15.8),绕过 CLI 手工 `DROP SCHEMA` 只会留下永远多计的账本行。

#### 4. 落盘结果:文件与表

一次 `view create` + `view define` + `view alias` + `view fork` 之后(v3 `nested` 默认布局),存储根大致长这样:

```text
D/
├─ blocks/<2hex>/<key>         # 所有视图共享的文件字节(key 是 UUID,不是内容哈希)
└─ meta/
   ├─ team/                    # 基视图 team:一棵树一个目录
   │  ├─ team.db               # node + ctrl + locks(+ -wal/-shm 随 checkpoint 出没)
   │  ├─ lab/                  # fork lab:从属于 team,树与定义同在 fork 自己的目录(nested 默认)
   │  │  ├─ lab.db             # 自己的 node + ctrl + locks
   │  │  └─ lab.layout         # fork team
   │  ├─ lens_docsonly.layout  # base team + only /docs
   │  └─ bias_public.layout    # alias team
   ├─ _control/                # 控制面:不是树(目录名是保留视图名,永不被当树枚举)
   │  ├─ refs.db               # 跨视图持有账本:谁还在引用哪个 key
   │  ├─ api_keys.db           # 可选:API key/审计
   │  └─ store.key             # 开 api_keys.db 那份密文副本的密钥(0600)
   └─ views/                   # flat 家族布局才用的顶层定义槽(nested 下通常为空)
```

`ls meta/` 列出的是各**基**视图目录加控制面:`_control/`、`views/` 与点开头的 `.xfer/`(export/import 的服务端暂存区,用到才出现)都不是树,也当不了视图名。`nested` 默认下,fork 的树与派生/别名定义就嵌在基视图目录内部(上图 `meta/team/` 下);`grouped` 把它们再收进 `meta/team/forks/`、`meta/team/views/`;`flat` 则回到顶层 `meta/lab/lab.db` + `meta/views/*.layout`。

三个 `.layout` 的正文分别长这样(纯文本,不是 SQLite 库):

```text
# meta/team/lens_docsonly.layout
base team
only /docs

# meta/team/bias_public.layout
alias team

# meta/team/lab/lab.layout
fork team
```

| 落盘物 | 是什么 | 谁生成/维护 |
| --- | --- | --- |
| `meta/<基>/<fork>/<fork>.db`(nested;flat 下 `meta/<fork>/<fork>.db`) | SQLite 库;`node` 表就是目录树(每行一个名字),`ctrl` 键值表(今天只有 HA `epoch`),`locks` 锁租约 | `view create`/`view fork`/`view import` |
| `meta/<基>/<name>.layout`(nested;flat 下 `meta/views/<name>.layout`) | **纯文本**定义,不是数据库;三种互斥形态:`base B`+规则 / `alias R` / `fork B` | `view define`/`alias`/`fork`;`view rm` 删除 |
| `meta/_control/refs.db` | 共享字节账本;删名字时判断“是否还有别的视图持有” | 每次增删自动记账;`refs rebuild` 可重算 |
| `blocks/<2hex>/<key>` | 文件真实字节;所有视图只存 key | 写入/导入时生成;回收时删除 |
| `meta/_control/api_keys.db` | 可选控制面:key 摘要与调用审计 | `apikey` 命令 / `mcp --require-api-key` |

`node` 表一行包含:`id`、`ino`、`parent_id`、`name`、`is_dir`、`data_ref`(指向 blocks 的 key)、`link_target`、`mode/uid/gid`、`mtime/atime/ctime`,并对 `(parent_id, name)` 唯一。`ctrl` 是 `(k, v)` 键值表,今天只放 HA 的 `epoch`(**不是 inode 计数器**——新 inode 不走游标分配,= 自己那行的 `id`);`locks` 是 POSIX/BSD 锁租约。`refs.db` 只有一张 `holders(data_ref TEXT PRIMARY KEY, holders INTEGER)`,记每个对象被多少个视图持有。`api_keys.db`(可选)含 `api_keys` 与 `mcp_calls` 两张表:前者是 `id, label, secret_hash, created_at, last_used_at, revoked_at, scope, view, ro, owner, note, expires_at, created_by, secret_hint, secret_enc`——摘要之外另存三笔台账(备注/有效期/铸造者)、一段头尾指纹与一列**可逆密文副本** `secret_enc`(无 wrap 材料时该列为 NULL);库里仍无明文;后者是调用审计。PG 档列名相同(`view_name`/`ro BOOLEAN`,另多一个 `seq` 身份列)。旧库就地升级:`apikey` 打开注册表时按需 `ALTER TABLE … ADD COLUMN`,不重写任何一行。**视图之间的差别不在表结构,而在“这个名字有没有自己的 `.db`”**。

**PG 后端(`--meta-store postgres://…`)的对应关系**

| SQLite 落盘物 | PG 对应物 |
| --- | --- |
| `meta/<view>/<view>.db` | 一个 schema `grovefs_v_<hex(view)>`(内含同构 `node`/`ctrl`/`locks`) |
| `meta/<基>/<名>.layout`(`nested` 默认,落基目录内;`flat` 在 `meta/views/<name>.layout`) | `grovefs_control.view_defs` 表的一行 |
| `meta/_control/refs.db` | 共享表 `grovefs_refs.holders` |
| `meta/_control/api_keys.db` | `grovefs_control.api_keys` + `mcp_calls` |

PG 下 `view define/alias/rm --name` 照常可用(写 `view_defs`);`view --meta-store postgres://… create` 会显式建出该视图的 schema(`grovefs_v_<hex>`),`view --meta-store postgres://… rm --base` 在一个事务里销账(逐 key 减 `grovefs_refs.holders`)并 `DROP SCHEMA … CASCADE`,提交后按删除前读到的 `data_ref` 回收 `blocks/` 字节(§15.8);`view fork` 同样可用(复制的是 `grovefs_v_<hex>` schema,单个事务);目录零拷贝 `grovefs import --meta-store postgres://…` 也可用——节点写进该 schema 的 `node` 表,字节仍硬链进执行机自己的 `--data-dir/blocks/`(§15.10)。

> **PG 建库入口**:`grovefs view --meta-store postgres://… --meta-dir D create --view V` 会显式建出该视图的 `grovefs_v_<hex>` schema 和根行。挂载不会建 schema——schema 不存在时 `M_OPEN` 直接拒绝并提示这条命令;已有的 schema 也可以从 dump 恢复。

#### 5. 参数怎么填

| 参数 | 用在哪 | 含义 |
| --- | --- | --- |
| `--meta-dir D` | `view`/`apikey`/`mcp`/`refs`/`import`,以及 `meta-server` | 元数据根:下面有 `meta/`;与 `meta-server --meta-dir` 指向同一个目录 |
| `--home D` | 全局参数(放在子命令前) | 默认**存储根**:未点名 `--meta-dir`/`--data-dir` 时落到这里。只有节点侧动词(`view`/`gc`/`import`/`apikey`/`du`)与两个服务自己读它,**与挂载无关**(§0) |
| `--meta-store postgres://…` | `view`/`apikey`/`mcp`/`meta-server`/`import` | 控制面改走 PG:`view_defs`/`api_keys`/`mcp_calls`;本地不落 `.layout`。`import` 同样吃这个 URI:节点写进 PG 的 `grovefs_v_<hex>` schema,字节仍硬链进执行机的 `--data-dir/blocks/`,所以它要在持数据根的那台机上跑(§15.10) |
| `--view V` | `view create`/`mount`/`import`/`du` | 视图名(一个安全路径元素) |
| `--name X` | `view define/fork/alias/rm` | 新定义的名字(派生名/fork 名/别名/要删的名字) |
| `--base B` | `view define/fork` | 被引用的**物理基视图**名 |
| `--real R` | `view alias` | 别名指向的真实物理视图名 |
| `--retire bias_OLD` | `view alias` | 原子轮换:创建新别名后删除同一真实视图的旧别名 |
| `--rules F` | `view define` | 规则文件路径(纯文本,一行一个动词) |
| `--manifest F` | `view create` | 种子清单(`mkdir`/`touch` 行,路径相对视图根),建树时预铺骨架 |
| `--data-dir D` | `view rm --base`/`import`/`du` | `blocks/` 所在根;默认取元数据根(与 `--meta-dir`/`--home` 同一路径),meta 与 data 分家时才需点名;删基视图从这里回收字节,`du` 从这里量字节 |
| `--layout F` | `mount` | 本次挂载的客户端规则文件;只影响这个挂载、可写;与已发布的派生定义**叠加**成两层透镜(实测见 §3.0 坑 5) |

**规则文件(`--rules` / `--layout`)的四个动词**

| 写法 | 参数 | 效果 | 初学者注意 |
| --- | --- | --- | --- |
| `hide /a/b` | 一个源路径 | 这棵子树在本视图完全看不到 | 只影响显示;源数据还在 |
| `only /a` | 一个源路径,一行一个 | 只显示这些子树;沿途祖先目录自动放行 | 需要多个就写多行;白名单外不可写 |
| `map /a/b /x/y` | 源路径 + 目标路径 | 条目从源位置消失,出现在目标位置;中间目录自动合成 | 源位置是基树里的真实路径;合成目录不能往里新建 |
| `link /a/b /x/y` | 源路径 + 目标路径 | 两处都可见,同一个 inode | 不复制字节;删任意一处只摘该名字 |

- 所有路径都是**视图内绝对路径**(以 `/` 开头),`<src>` 通常必须是**基视图里真实存在的路径**;`<dst>` 可以是你发明的新路径。
- 规则一行一条,`#` 开头是注释,空行忽略;同一个 `<dst>` 不能出现在两条 `map`/`link` 里。
- 解析阶段**不校验源路径是否存在**:写错通常不会报错,只是那块内容不出现。写规则前先查基树——挂载后 `find`,或 MCP `list_view_tree`;不要照源目录猜(`import` 会加前缀)。
- **没有规则时派生与基视图逐条一致**:`.layout` 里只有 `base B` 一行时,`find` 输出与基视图的 diff 为空(实测)——「一致」是特例,不是默认约束;一旦写了 `hide`/`only`/`map`,形状就不再相同。
- **合成目录的 inode 来自保留高位**:`map`/`link` 的中间目录在基树里不存在,按 `i64::MAX` 往下发(实测 `map /raw /archive/raw` 后 `/archive` 的 inode 是 `9223372036854775807`);`only` 的祖先目录都是基树里真实存在的目录,只是「放行」,属性不变。
- **`..` 的行为按动词不同**:`map` 的叶子会改写自己报告的名字/父目录,`..` 留在透镜内;`link` 保留源身份,`..` 回到**源父目录**(同一个 inode 两个名字,路径解析走真实坐标)。

#### 6. `mount --view X` 到底选了哪棵树

按顺序判断,命中即停(路径以 `flat` 形态书写;`nested` 默认下别名/派生定义落基视图目录 `meta/<基>/bias_A.layout`、`meta/<基>/lens_D.layout`,fork 的定义与树同目录落 `meta/<基>/X/X.layout`+`X/X.db`,服务端**按名扫描整个 `meta/`** 命中两者，所以下面的逻辑与布局无关):

1. `meta/views/X.layout` 是 `alias R` 一行 → 换成真实视图 `R`,后续按 `R` 解析;`X` 不是独立树,`R` 从此不能按真名新挂。
2. 是 `fork B` 一行 → 打开 `X` 自己的 `meta/X/X.db`(建 fork 时复制的那棵),与 `B` 此后的变化无关。
3. 是 `base B` + 规则行 → 打开 `meta/B/B.db`,把后面的规则套成只读透镜。
4. 没有 `X.layout` → `X` 自己就是基视图,直接打开 `meta/X/X.db`。
5. `meta/X/X.db` 也不存在 → **直接拒绝**(exit=1),绝不回退成一棵空树:
   `error: view 'X' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree; create it first: \`grovefs view --meta-dir <dir> create --view X\` (or seed a tree with \`grovefs view import\`)`

> 解析**只发生在服务端**:它扫描整个 `<meta-dir>/meta/`(nested 定义在基目录、flat 在 `meta/views/`,PG 后端读 `grovefs_control.view_defs`),客户端本地没有任何视图命名空间。规则两边都只做**单跳**:别名不能再指向别名,有定义的名字不能当 fork 的基;服务端还拒绝“派生套派生”,且派生挂载时 base 必须已存在。
#### 7. 最容易踩的坑

1. **写数据不会创建基视图。** 新建树只能用 `view create`(或 `import` 顺带建);挂载缺库直接拒绝,不会创建任何空树。
2. **派生视图只读,而且不是权限边界。** 能挂基名的人仍能看到全树;要隔离用独立视图 + token/API key,不要靠“藏几个目录”。
3. **别名会把真实名锁住。** 别名存在期间,`mount --view R` 会被拒;新挂载用别名。删别名后真实名恢复可挂(仅新挂载)。一个真实视图同时只能有一个别名,轮换用 `--retire` 一条命令完成。
4. **fork 只复制目录,不复制字节。** 内容写 `EROFS`;删 fork 不影响基树;基树后来新增的文件不会自动出现在 fork;三档后端都能建 fork,而且都是同一个动词(由持有存储的进程复制:SQLite 抄文件行、PG 跨 schema、treedb 走引擎侧 `copy_tree` 把新树种在基所在的那个实例上,各自按预算提交——装得下一个事务就是一个,否则自动分批);treedb 档的 fork 树建得出、`view list` 列得出、`view rm` 删得掉,但 `M_OPEN` 在这一档把 fork 名交给引擎逐台问(`physical_tree_exists` 的 treedb 分支走 `find_tree_home`),所以它挂得上,挂载后与另两档同语义:结构写放行、内容写 `EROFS`、删名不碰基(§15.9)。
5. **`--layout` 与 `meta/views/*.layout` 是两回事,而且会叠加。** 前者只影响本次挂载——客户端把它包在**已解析**的树外面、可写;后者是服务端命名定义、只读。实测同一份数据:挂 `docsonly`(定义 `only /docs`)看到 `docs/{a.md,keep.md}`;再叠 `--layout`(规则 `hide /docs/keep.md`)两层同时生效,看到 `docs/{a.md}` 且仍只读——挂载日志连着打两行(`derived view 'lens_docsonly' over base 'team': read-only lens` + `layout overlay client.rules: 1 hide, 0 only, 0 reloc rule(s)`)。想让客户端自己说了算,就挂基名 + `--layout`(实测:根列出 `data docs photos`,可写)。
6. **只有账本归零才真正回收字节。** 删派生/别名只删定义;删 fork 只删自己的树;在任意视图里删名字,都要等 `refs.db` 里没有其它视图持有才释放对象。
7. **`view define` 可以先于基树存在。** 它会提示 base tree missing;挂载时才强制。先 `view create` 再 define,能少一次排错。
8. **拼错视图名会直接报错,不会长空树。** 服务端拒绝没有树也没有定义的名字(原文见上一节第 6 步),被 `--retire` 轮换掉的旧别名同样如此——这是唯一行为,没有开关。

**报错对照**:`EROFS` = 只读文件系统(派生挂载、fork 内容写);`EPERM` = 操作不允许(向合成目录新建、服务端派生写门禁)。

#### 8. 从零走一遍(照抄即可)

下面每一行回显都是本轮 release 实跑产物(`.bneck/probe_walkthrough.sh`,视图名与路径换成你自己的):

```bash
Y=./target/release/grovefs
D=/data/myfs                     # manager、meta-server 与 data-server 共用的存储根
GFS=(--home $D)                  # 节点侧动词(view/gc/import…)的存储根 shorthand
MOUNT=(--manager 127.0.0.1:50055 --roster-key-file $D/manager/roster.key)   # 挂载坐标只从 manager 解析

# ⓪ 起三个服务(一次即可;跨机部署见 §10):先声明拓扑再让两个服务向 manager 注册
$Y --home $D manager define --meta 127.0.0.1:50053 --data 127.0.0.1:50100
$Y --home $D manager serve --listen 127.0.0.1:50055 &
$Y meta-server --meta-dir $D --listen 127.0.0.1:50053 --register-with 127.0.0.1:50055 --join-key-file $D/manager/join.key &
$Y data-server --data-dir $D --listen 127.0.0.1:50100 --register-with 127.0.0.1:50055 --join-key-file $D/manager/join.key &

# ① 建基视图(真正存数据的那棵),挂上写数据
$Y view --meta-dir $D create --view team
created BASE view 'team' at /data/myfs/meta/team/team.db
  deletes in a base view free the underlying object once no other view references it;
  reshape it with `view define` or publish it under a name with `view alias`.
$Y mount --view team -m /mnt/team "${MOUNT[@]}" &
mounting view 'team' at /mnt/team (fully remote: no local store)
mkdir -p /mnt/team/docs /mnt/team/raw
echo "hello" > /mnt/team/docs/a.md

# ② 派生:只读,只显示 /docs
printf 'only /docs\n' > docsonly.rules
$Y view --meta-dir $D define --name lens_docsonly --base team --rules docsonly.rules
defined derived view 'lens_docsonly' over base 'team': 0 hide, 1 only, 0 reloc rule(s)
note: mounts of 'lens_docsonly' are read-only (virtual shape) — write to base view 'team'
$Y mount --view lens_docsonly -m /mnt/docsonly "${MOUNT[@]}" &
derived view 'lens_docsonly' over base 'team': read-only lens
note: derived (virtual) views mount read-only — write to base view 'team'
mounting view 'lens_docsonly' at /mnt/docsonly (fully remote: no local store, read-only)
ls /mnt/docsonly                  # docs
echo x > /mnt/docsonly/docs/b.md  # EROFS(内容写一律拒)

# ③ fork:独立目录树,结构可改、内容只读
$Y view --meta-dir $D fork --name lab --base team
forked view 'lab' from base 'team': 4 entries, 1 shared object(s)
note: 'lab' is an independent metadata tree — mkdir/rename/unlink are writable, content writes (write/truncate) are refused with EROFS; deletes remove only this view's names and never touch 'team'
note: content bytes are SHARED with 'team' (cross-view ledger): the object is freed only when no view holds a name for it anymore
$Y mount --view lab -m /mnt/lab "${MOUNT[@]}" &
fork view 'lab' of base 'team': independent tree — structure writable, content read-only (EROFS)
mounting view 'lab' at /mnt/lab (fully remote: no local store)
mkdir /mnt/lab/review                        # 可以
mv /mnt/lab/docs/a.md /mnt/lab/review/a.md   # 可以
echo x > /mnt/lab/new.md                     # EROFS(内容写一律拒)

# ④ 别名:公开名,全树可写;此后 team 不能再按真名新挂
$Y view --meta-dir $D alias --name bias_public --real team
defined pure alias 'bias_public' -> real view 'team'
note: 'team' is no longer a mount entry point while this definition exists (the meta-server refuses a mount of the real name); alias mounts show the FULL tree and are WRITABLE
$Y mount --view bias_public -m /mnt/bias_public "${MOUNT[@]}" &
alias view 'bias_public' resolves to real view 'team' (full tree, writable)
mounting view 'bias_public' at /mnt/bias_public (fully remote: no local store)
echo hi > /mnt/bias_public/docs/c.md              # 可以,写的就是 team
$Y mount --view team -m /mnt/x "${MOUNT[@]}"   # 真名已被治理,拒绝新挂
error: view 'team' is governed by an alias — mount the alias name instead (`grovefs view list` shows it)

# ⑤ 看清单与落盘
$Y view --meta-dir $D list
view 'lens_docsonly' -> base 'team': 0 hide, 1 only, 0 reloc rule(s) (read-only)
fork 'lab' of base 'team' (independent tree: structure writable, content refused EROFS; deletes touch only this view)
alias 'bias_public' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
base view 'team' -> own tree meta/team/team.db (read-write; deletes free a shared object only when no view holds it)
view keys: `grovefs apikey --meta-dir /data/myfs list [--view NAME]` (add --view to see only that view's keys)
ls $D/meta $D/meta/team $D/meta/views   # v3 nested 默认
  meta: _control team views
  team: lens_docsonly.layout  lab  lab.layout  bias_public.layout  team.db   # fork 树在 team/lab/lab.db
  views: (空——`nested` 下家族成员文件都落在基目录内;只有 `flat` 才填 meta/views/)
```

> `base view 'team'` 会一直在清单里——它是存储身份;别名存在期间**新挂载**必须用 `bias_public`,删别名后 `team` 才恢复可挂。

清理顺序(先删定义,再删基树):

```bash
$Y view --meta-dir $D rm --name lens_docsonly       # 只删定义;team 的数据不动
$Y view --meta-dir $D rm --name lab            # 删 fork 自己的树;team 与共享字节不动
$Y view --meta-dir $D rm --name bias_public         # 删别名;team 恢复可挂(仅新挂载)
$Y view --meta-dir $D rm --name team --base --data-dir $D   # 连树带无人持有的字节一起回收
```

### 3.1 每客户端显示定制:`mount --layout`(同一份数据,不同形状)

manifest 定的是**存储树**的形状;`--layout` 定的是**某个挂载点看到**的形状——数据不动,只改显示。规则文件每行一条动词(`#` 注释,路径均为绝对路径,源路径指存储树):

| 规则 | 参数释义 | 效果 |
| --- | --- | --- |
| `hide <src>` | 源路径 | 该子树在本挂载点整个隐藏 |
| `only <src>` | 白名单源路径,可多条 | 只显示这些子树(到达它们的祖先目录自动放行,但白名单外不可写) |
| `map <src> <dst>` | 源路径 + 显示路径 | 重组:源位置消失,条目出现在 `<dst>`,中间目录自动合成 |
| `link <src> <dst>` | 源路径 + 别名路径 | 别名:两处同时可见、同一 inode,不复制字节 |

```bash
$ cat lens.txt
hide /photos/private
map /data/raw /team/raw
$Y mount --view alice -m /mnt/alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --layout lens.txt
layout overlay lens.txt: 1 hide, 0 only, 1 reloc rule(s)
mounting view 'alice' at /mnt/alice (fully remote: no local store)

$ ls /mnt/alice            # 本客户端: data docs photos team
data  docs  photos  team
$ ls /mnt/alice/photos     # private 已隐藏
public
$ echo hi > /mnt/alice/team/raw/note.txt   # 写直通源对象,无透镜的其它挂载立即可见
$ mkdir /mnt/alice/team    # 透镜合成的脚手架名已占用
mkdir: 无法创建目录 “/mnt/alice/team”: 文件已存在
```

要点(都有测试断言背书):透镜只作用于显示层,**真实条目保持真实 inode**,读写/锁/条带/GC 全部直通;经透镜 `rm` 删的是源条目;其它客户端、其它挂载完全不受影响(透镜不落盘、不改服务端状态)。它是**显示定制不是安全边界**——硬隔离请用独立 view + token / 视图绑定 key(§6.1)。限制:向纯合成目录创建返回 `EPERM`;symlink 目标文本不改写;共享 meta-server 下挂合成目录的条目失效推送可能不命中透镜坐标,建议配 `--no-cache`;非法规则文件挂载直接 fail-fast。

### 3.2 服务端派生视图:形状集中定义在服务端(`grovefs view`)

§3.1 的透镜规则由各客户端自备;想把同一套形状**命名后存到服务端**(团队共享一个显示契约、按名授权),用派生视图:`grovefs view define` 把规则写进基视图目录 `<meta-dir>/meta/<基>/<name>.layout`(v3 `nested` 默认;`flat` 家族布局则落顶层 `<meta-dir>/meta/views/<name>.layout`;由 `base <物理视图>` 一行 + 余下的规则行组成,就是 §3.1 的四个动词;`view --meta-store postgres://…` 时写进 PG 的 `grovefs_control.view_defs` 表,本地不落文件),客户端只需 `mount --view <派生名>`,**不需带本地规则文件**。派生(虚拟)视图**一律只读挂载**——形状集中治理、只分发不修改,写入只属于原(基名)视图;要可写的自定义形状用 §3.1 客户端自备的 `--layout` 透镜。同一个定义槽还放另外两种定义——**纯别名**(治理"叫什么",§3.4,`grovefs view alias`)与 **fork 视图**(独立元数据树:结构可写、内容只读,§3.4.1,`grovefs view fork`):

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D create --view V [--manifest F]` | V=新**基视图**(物理树)名,F=可选种子清单 | 显式创建一棵**物理树** `D/meta/V/V.db`(建树的唯一入口);**只有基视图的删除才真正回收底层字节**(跨视图引用账本归零才物理 GC,§5.3);派生视图/别名只 reshape/rename,从不参与物理删除 |
| `grovefs view --meta-dir D define --name lens_V --base B --rules F` | D=meta 根(同 meta-server 的 `--meta-dir`),V=派生名(必须 `lens_` 前缀),B=物理视图名,F=规则文件 | 写入/替换 `D/meta/B/lens_V.layout`(nested 默认;flat 下 `D/meta/views/lens_V.layout`;PG 后端 `--meta-store`:改 `grovefs_control.view_defs` 行);`lens_V` 的挂载**只读**(写走 `B`);每一次挂载都经服务端,所以已挂载连接 ≤2s 内**热换形**(免重挂)对所有挂载成立 |
| `grovefs view --meta-dir D list` | — | 列出全部视图定义:派生视图(base/规则计数)、纯别名(→ 真实视图)与 fork(→ 基视图),以及**未定义的裸基视图**(→ 自己的 `meta/<名>/<名>.db`),§3.4/§3.4.1 |
| `grovefs view --meta-dir D rm --name V` | V=派生名、别名或 fork 名 | 只删定义,**不动任何数据**;例外:`rm --name <fork>` 连同该 fork 自己的 `meta/<名>/<名>.db`(+WAL/SHM)一并删除并 `refs rebuild` 重算账本(基视图与字节不受影响);删别名后基名恢复可挂(仅新挂载) |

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

$ grovefs mount --view lens_docsonly --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/lens &   # 只给派生名,客户端不带任何规则文件
manager 10.0.0.5:50055: deployment 'default' epoch 1 resolved meta [10.0.0.5:50110] data [10.0.0.5:50100] (signature verified, valid for 300s more)
using remote metadata service at 10.0.0.5:50110
derived view 'lens_docsonly' over base 'team': read-only lens
note: derived (virtual) views mount read-only — write to base view 'team'
using remote data service at 10.0.0.5:50100
mounting view 'lens_docsonly' at /mnt/lens (fully remote: no local store, read-only)
$ ls /mnt/lens                       # 只有 docs;基名 team 挂出来仍是全树,且可写
docs
$ echo x > /mnt/lens/docs/new.md     # 经虚拟视图的写一律拒绝(EROFS)
```

语义与守卫(第 9 节 e2e 验证):define 拒绝非 `lens_` 前缀的名字、拒绝 `name == base`、拒绝 base 本身是派生视图(不嵌套)、拒绝遮蔽物理 `<name>.db`、非法规则 fail-fast;**虚拟视图一律只读(硬契约)**——写只属于原(基名)视图,三层强制:`meta-server` 在 `M_OPEN` 握手回包里带派生标志,客户端直接落内核只读挂载(写/`flock` 写锁即时 `EROFS`、零往返);服务端另对派生名的写意图 op 加独立权威门禁(回 `E_NOTPERM`→`EPERM`,有意不用 `E_ROFS` 以免被误读为 HA 故障转移信号),旧/伪造客户端绕不过;客户端的只读标志来自 `M_OPEN` ack,不来自命令行。**改定义热生效**——`meta-server` 每次分发 op 前检查定义版本(SQLite 看文件 mtime、PG 看 `xmin`),替换后已建立的挂载在客户端 TTL(≤2s)内自动切新形状、不需重挂(实测 ≤5s 断言,见第 9 节;换形后只读契约不变),`view rm` 则不热作用(已挂载者保持旧形状到重挂,避免正在用的树被抽掉);同名多客户端由服务端**同一份定义**渲染,虚拟 inode 跨机一致;共享 meta-server 下派生订阅者同时注册进自身名与 base 名两个桶、写双播,基侧写在非 `--no-cache` 下也能对派生挂载即时可见;要按名限制某调用方只能读这棵派生视图,铸一把 `--view lens_docsonly --ro` 的 key(写永远走基名,派生挂载本就一律只读)。解析只发生在服务端:`mount --view <派生名>` 由 `M_OPEN` 带回定义形状,客户端本地没有任何 `meta/views/` 可读;再给 `--layout` 就是**在上面叠一层客户端透镜**(实测见 §3.0 坑 5),不是二选一。注意:SQLite 档 `grovefs view` 操作服务端本地文件,需在 meta-server 所在机器执行,HA 部署下要把整个 `meta/`（定义与 fork 树嵌在各基视图目录内，连同控制面目录 `meta/_control/`）手工同步到备机;PG 档定义在共享存储(`grovefs_control`),带同一 `--meta-store` 从任意可达节点治理即可、无本地文件要同步(§6.2);它同样**不是安全边界**,直挂基名仍见全树(能拦住的是 token / key,不是形状)。

### 3.3 存量数据零拷贝导入(`grovefs import`):目录原地不动,客户端连接即得

服务端已经有一批现成数据(如 `/data/legacy`)想让客户端按视图获取时,不必先灌一遍:`grovefs import` 把**已存在的本地目录树**登记进视图,字节原地不动——同文件系统下对象就是源文件的硬链接(零额外字节、两路径同一 inode 双向实时可见),跨设备自动退化为流式拷贝:

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs import --view V --source DIR` | V=目标视图(不存在则创建),DIR=已存在的源目录 | 整棵树镜像进视图(默认前缀 `/<DIR名>`):目录建节点、文件硬链接进 `blocks/` 并登记;mtime/atime/权限/属主保真 |
| `grovefs import ... --prefix P` | P=视图内目标目录(如 `/legacy`) | 镜像到指定前缀下,`P` 不存在自动建 |
| `grovefs import ... --meta-dir D [--data-dir R]` | D=meta 根,R=存储根(默认 D) | meta-server 部署下在**存储机**执行,直写该部署的权威 SQLite 树 `meta/V/V.db` 与 `R/blocks/`;已挂载客户端靠 TTL(≤2s)收敛 |
| `grovefs import ... --meta-store URI`(或 `GROVEFS_META_STORE`) | URI=`postgres://…` 或 `treedb://host:port` | 节点写进那一档的树(PG:该视图 schema 的 `node` 表;treedb:放置实例上的引擎树),**字节仍只落在执行机 `--data-dir` 下的 `blocks/`**;字节本来不在那台机器上时才走挂载点灌入(§14.2) |
| `grovefs import ... --since N` | N=unix 秒 | 增量导入的**剪枝水位线**:`mtime` 早于 N 且视图里已存在的源目录整棵跳过、不再下探。新增或改名必定抬高父目录 `mtime`,所以这道剪枝剪不掉任何新增。不给时默认取**上一次成功导入**(按 view+source+prefix 一组)存下的水位线 |
| `grovefs import ... --full` | — | 忽略已存的水位线、重扫整棵源树。它只放开**遍历**——「视图里已有这个名字就跳过」那条规则照旧生效,已有文件不会被重导。源目录被外部工具以 rename/替换方式改过、或改了 `mtime` 语义拿不准时用它 |
| `grovefs import ... --dry-run` | — | 只报告将导入多少目录/文件,**连视图 db 都不创建** |

```bash
$ grovefs --home /data/cluster import --view legacy --source /data/legacy --dry-run
dry run: view 'legacy' under /legacy would mirror 3 dir(s) and 2 file(s) (symlinks/special files and names already in the view are skipped on the real run)
$ grovefs --home /data/cluster import --view legacy --source /data/legacy
created BASE view 'legacy' (target was absent); imported 2 object(s)
imported into view 'legacy' under /legacy: 3 dir(s), 2 object(s) (2 hardlinked zero-copy, 0 copied), 0 skipped, 0 failed
$ grovefs mount --view legacy --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/da &   # 客户端连接即得
$ echo "new" > /mnt/da/legacy/docs/quarter.txt   # 经挂载写 → 源路径同 inode 同步可见
$ cat /data/legacy/docs/quarter.txt
new
$ rm /mnt/da/legacy/photos/2026/y.jpg            # 视图里删名字 → 只摘 blocks/ 链接,源文件毫发无损
```

语义要点(`import` 套件 38 条断言):**重跑即增量**(已有名字跳过、新文件补登);**GC 只摘链接**(源路径永不因视图操作被删);导入后的条目与原生写入完全同权(读写/锁/快照/失效推送全适用),并能被 §3.2 派生视图 `map`/`link` 组成任意虚拟目录形状——该形状挂载**只读**(写走导入的原视图,经双播推送穿透到虚拟形状可见);`grovefs import` 也拒绝以派生名为目标(否则写出无人可读的影子 `<view>.db`)。注意三个实现事实:硬链接要求源与 `blocks/` 同盘(跨盘自动发拷贝并如实计数);外部工具以 **rename/替换写**更新源文件(vim 默认行为)时,视图侧看到的是旧 inode 的最后内容,需对新内容重跑 import;symlink/特殊文件有意跳过。`import` 三档后端都吃同一个 `--meta-store` 旋钮:不给它时节点写进本地 `meta/<view>/<view>.db`,`--meta-store postgres://…`(含 `GROVEFS_META_STORE` 回退)写进该视图 schema 的 `node` 表,`--meta-store treedb://host:port` 经引擎的 POSIX 元数据 ops 写进该名字放置到的那个实例;三种写法下**字节都只落执行机 `--data-dir` 的 `blocks/`**,与 `--meta-store` 指向谁无关(`import` 套件实证)。字节不在执行机上时才改走挂载点灌入(§14.2)。同一旋钮下 `view fork` 也在三档都能建(§3.1),`view graft` 则只认 SQLite/PG 两档的树(§15.9)。

---

### 3.4 纯别名:名字治理(`grovefs view alias`)

§3.2 的派生视图治理"长什么样"(一个视图对外呈现哪棵树);**纯别名**治理"叫什么"——把存储真实名藏到服务端,对外只发公开名:名字就是别名,映射值才是真实名。定义文件同放基视图目录 `<meta-dir>/meta/<真实视图>/<name>.layout`(nested 默认;flat 下才统一放 `<meta-dir>/meta/views/<name>.layout`),形态互斥:首行 `alias <真实视图>`、**不带任何规则行**。与派生视图的正反面:**别名可写**(它就是真实视图,全树原形),且**真实名从此不是挂载入口**——`meta-server` 拒挂被治理的真实名(公开名与存储身份解耦,对外名字可以自由轮换,猜出真实名也挂不进来):

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D alias --name bias_A --real R` | A=公开名(必须 `bias_` 前缀),R=物理视图名 | 写入/替换 `D/meta/R/bias_A.layout`(nested 默认;flat 下 `D/meta/views/bias_A.layout`;内容仅 `alias R`;PG 后端 `--meta-store`:`grovefs_control.view_defs` 行);挂 `bias_A`=全树**可写**;`R` 从此**不可直挂**(服务端拒,原文见下) |
| 挂载 | 无任何额外参数 | `mount --view A` 即得真实视图全树;远程在 `M_OPEN` 服务端解析(别名解析先于准入判定,别名与基名走同一道门) |
| `grovefs view --meta-dir D rm --name A` | — | 删别名,真实名对新挂载恢复可挂(已建立连接不受影响) |
| `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A` | bias_A2=新公开名,bias_A=被泄露的旧别名 | **原子轮换**:先写 `A2` 再删 `A`,真实名 `R` 全程被治理、**无裸露窗口**(不会出现两步之间 `R` 短暂可直挂的空档);旧名 `A` 立即失效:挂它被**硬拒**(`error: view 'A' does not exist on this meta-server …`),既不落到真实树,也不会新建一个空视图;合法用户改用 `A2` 重挂即可 |

```
$ grovefs view --meta-dir $BASE alias --name bias_teamwork --real team
defined pure alias 'bias_teamwork' -> real view 'team'
note: 'team' is no longer a mount entry point while this definition exists (the meta-server refuses a mount of the real name); alias mounts show the FULL tree and are WRITABLE
$ grovefs view --meta-dir $BASE list
view 'lens_docsonly' -> base 'team': 0 hide, 1 only, 0 reloc rule(s) (read-only)
alias 'bias_teamwork' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
$ grovefs mount --view bias_teamwork -m /mnt/work --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key
mounting view 'bias_teamwork' at /mnt/work (fully remote: no local store)
$ ls /mnt/work
docs photos
$ echo hello > /mnt/work/docs/2026/new.md   # 别名挂载可写,写入即真实树
$ ls /mnt_docs/docs/2026                    # 同一写经另一路派生名(lens_docsonly)挂载穿透可见
a.md new.md
$ grovefs mount --view team -m /mnt/t --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key
error: view 'team' is governed by an alias — mount the alias name instead (`grovefs view list` shows it)   # 直挂被治理的真实名:服务端拒挂(exit=1)
$ findmnt /mnt/work | tail -1
/mnt/work grovefs:bias_teamwork fuse rw,nosuid,nodev,relatime   # 别名可写;派生名的挂载行是 ro
```

公开名泄露后**一条命令原子轮换**(旧名即刻失效、真实名全程不可直挂、授权不动):

```
$ grovefs view --meta-dir $BASE alias --name bias_teamwork2 --real team --retire bias_teamwork   # 'bias_teamwork' 已泄露,换成 'bias_teamwork2'
rotated public name for real view 'team': 'bias_teamwork' -> 'bias_teamwork2' (gapless — 'team' stayed governed throughout, 'bias_teamwork' no longer resolves)
note: legitimate users just remount under 'bias_teamwork2'
note: 'team' is no longer a mount entry point while this definition exists (the meta-server refuses a mount of the real name); alias mounts show the FULL tree and are WRITABLE
$ grovefs view --meta-dir $BASE list
alias 'bias_teamwork2' -> real view 'team' (full tree, writable; 'team' not mountable by its own name)
$ grovefs mount --view bias_teamwork -m /mnt/leak --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key   # 拿旧泄露名再挂
error: view 'bias_teamwork' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree; create it first: `grovefs view --meta-dir $BASE create --view bias_teamwork` (or seed a tree with `grovefs view import`)   # exit=1
$ ls /mnt/leak          # 空:根本没挂上,旧名不会新建一个空视图去够到真实树
$ grovefs mount --view team -m /mnt/probe --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key        # 猜真实名同样被拒(全程治理)
error: view 'team' is governed by an alias — mount the alias name instead (`grovefs view list` shows it)
```

守卫(`alias` 命令处 fail-fast,layout 套件第 10/11 节 29 条断言):拒绝非 `bias_` 前缀的名字、拒绝 `name == real`、拒绝遮蔽物理 `<name>.db`、拒绝目标是派生视图(别名只映射物理视图)、拒绝**别名链**(`--real` 指向另一个别名)、一个真实视图同时只允许一个对外名(`--retire` 轮换在同一条命令内先写后删,不受此约束卡住);`--retire` 还拒绝指向派生视图或不存在的别名(不会误删形状定义)。别名解析只发生在服务端 `M_OPEN`:命中定义时回包带别名种类,客户端打印 `alias view 'A' resolves to real view 'R' (full tree, writable)`;直挂被治理的真实名回 `error: view 'R' is governed by an alias — mount the alias name instead`;`grovefs import --view A` 拒绝以别名为目标(别名不是存储身份,写出无人可读的影子 db)。实现事实:别名解析单跳、每 `M_OPEN` 重读定义(SQLite 全扫 `meta/` 目录——定义嵌在各基视图目录(nested)或顶层 `views/`(flat)——挂载罕见事件,小目录全读比维护失效协议便宜;PG 读共享存储里的同一份别名表);轮换/`rm` 只影响**新**挂载(已建立的旧名连接持续到老连接断开,与只读门同语义);被轮换掉的旧名从此**没有任何解析**——`M_OPEN` 直接拒(原文见上),既不泄露真实树,也不会顺手新建一个空视图,故泄露无害。拒因**逐字节入协议**(`M_OPEN` 应答的 data 段带服务端原文),客户端原样打印,所以上面两处 `view 'team' is governed by an alias …` 与那条 `does not exist on this meta-server …` 都是真实运行输出;同样精确的还有 token 不符、api key 缺失/无效/超范围/已撤销、视图绑定 key 拒开其它视图这些拒因(对接**老服务端**时 data 段为空,客户端才退回通用文案)。SQLite 档定义与 fork 树都是普通文件,HA 备机随整个 `meta/`(含各基目录里的定义与控制面 `meta/_control/`)手工同步,`grovefs view`/`import` 在存储机执行(操作服务端本地文件);PG 档别名在共享存储(`grovefs_control`),带同一 `--meta-store` 从任意可达节点治理、无本地文件要同步(§6.2)。**轮换是名字治理(泄露止损),不是安全边界**:硬隔离仍靠 token+key——轮换只让旧的公开名不再通向真实树,并不能撤销一个已持有 token 者的既有访问。

### 3.4.1 fork 视图:独立元数据树,结构可写、内容只读(`grovefs view fork`)

派生视图是只读的「显示透镜」,别名是全树可写的「公开名」;两者之间还缺一档真实需求:**能整理目录树、但不能上传内容,且删掉自己的名字绝不伤基视图**。`grovefs view fork` 就是这一档——把基视图的目录项**复制**成一份独立元数据树(SQLite 下 v3 `nested` 默认落 `<meta-dir>/meta/<基>/<name>/<name>.db`——树目录就嵌在基目录里,显出从属;`flat` 下才是顶层 `<meta-dir>/meta/<name>/<name>.db`;PG 是新的 `grovefs_v_<hex>` schema),保留 inode 与硬链接,内容字节一个不拷、经跨视图账本共享;定义仅一行 `fork <基视图>`:

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D fork --name V --base B` | V=新 fork 名,B=本地 SQLite 物理基视图名 | 建 `D/meta/B/V/V.db`(nested 默认;复制 B 的目录项)并写同目录的 `D/meta/B/V/V.layout`(内容仅 `fork B`;flat 下才是顶层 `D/meta/V/V.db` + `D/meta/views/V.layout`);此后两边各自演化,基视图之后新增的名字不会注入已建 fork |
| `… fork --name V --base B --empty`(MCP:`fork_view` 传 `seed:false`) | `--empty`=只建根、不复制目录项 | 仍写 `fork B` 定义、挂载语义完全一致,但树里只有根行;随后用「接枝」(`graft`,下一小节)按需装入挑选过的子集——字节依旧零复制 |
| `… fork --name V --base B --pg-instance S`(PG 多实例档,`--meta-store file:…`) | S=实例注册表里的名字;省略即落基视图所在实例 | 树的整棵复制改走「源库快照 → 目标库单事务逐行写入」,`data_ref` 的持有数记回**基视图所在实例**的账本,放置表写 `V → S` 与 `ledger_instance = 基视图所在实例` 两行;挂载解析与另两档一致(§6.2) |

```bash
$ grovefs view --meta-dir $BASE fork --name lab --base team
forked view 'lab' from base 'team': 7 entries, 4 shared object(s)
note: 'lab' is an independent metadata tree — mkdir/rename/unlink are writable, content writes (write/truncate) are refused with EROFS; deletes remove only this view's names and never touch 'team'
note: content bytes are SHARED with 'team' (cross-view ledger): the object is freed only when no view holds a name for it anymore
$ grovefs view --meta-dir $BASE list
fork 'lab' of base 'team' (independent tree: structure writable, content refused EROFS; deletes touch only this view)
base view 'team' -> own tree meta/team/team.db (read-write; deletes free a shared object only when no view holds it)
view keys: `grovefs apikey --meta-dir $BASE list [--view NAME]` (add --view to see only that view's keys)
$ grovefs mount --view lab -m /mnt/lab --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key &
fork view 'lab' of base 'team': independent tree — structure writable, content read-only (EROFS)
mounting view 'lab' at /mnt/lab (fully remote: no local store)
$ mkdir /mnt/lab/docs/2026/review      # 组织目录树:放行
$ mv /mnt/lab/docs/2026/a1.md /mnt/lab/docs/2026/review/a1.md   # 改名:放行(只改 fork 自己的元数据)
$ echo x > /mnt/lab/docs/2026/new.md   # 上传字节:拒绝(EROFS)
$ ls /mnt/lab/docs/2026                # a2.md a3.md new.md review
                                       # 名字建出来了(create 放行),但 new.md 是 0 字节
$ grovefs view --meta-dir $BASE rm --name lab
removed fork view 'lab' of base 'team' (its own metadata tree is gone; content bytes stay while any view — including 'team' — still holds a name for them)
note: a live mount of a removed fork keeps its already-resolved names until it remounts; new mounts are refused
$ ls $BASE/meta $BASE/meta/views       # 只剩 team/ 与 _control/,views/ 已空——基树分毫未动
$ grovefs mount --view team -m /mnt/team --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key
$ ls /mnt/team/docs/2026               # a1.md a2.md a3.md —— fork 里的整理与新建名字都不在这里
```

语义与守卫:`view fork` 拒绝 `name == base`、拒绝目标名已有定义或已有物理 db、拒绝基名本身有定义(派生/别名/fork 不能当基)、拒绝基名在该 store 里没有物理树(同一条守卫,“树在哪”按档各自回答:SQLite 找 `meta/<base>/<base>.db`、PG 找路由到的那个实例里的 `grovefs_v_<hex>` schema、treedb 问引擎里放置到哪个实例装着它,拒因里的 store 描述由 store 自己填);`alias` 拒绝指向 fork(fork 是树身份,不是公开名——给它发 key 用 `apikey create --view lab`),`import` 拒绝 fork 目标。**结构面可写、内容面只读**:`mkdir`/`rename`/`unlink`/`symlink`/`link`/`chmod`/空对象 `create` 放行,`write`/`truncate` 一律 `EROFS`;fork 身份由 `M_OPEN` 回包第 3 个标志字节告知客户端,内容写门装在客户端 FUSE 层——每一次挂载都经服务端,所以这一判对所有挂载一致。删除只摘 fork 自己的 `node` 行:共享对象由跨视图账本判定,只有**最后一个持有视图**摘名后才真正回收;`view rm --name <fork>` 删定义 + 自己那棵 `<name>.db`(+WAL/SHM)并 `refs rebuild` 重算账本,基视图与字节分毫不动。诚实边界:内容写门是**客户端门**,绕过 FUSE 直连 data-server 的 raw 协议客户端仍能写字节——硬边界仍是服务端 token+API key(§6)。可见性:`view list` 同时列出定义槽(派生/别名/fork)与**裸基视图**(无定义的物理树);`apikey list --view V` 只列能开 V 的 key(纯别名也匹配绑定到真实名的 key),并汇总未绑定 key 数。e2e 见 `fork`/`forksrv` 套件(含 `--empty` 空种子与 `view graft` 接枝;断言数以 `.build-bin/run_all.sh` 当轮板报为准)。

**多实例 PG:fork 落分片(`view fork --pg-instance NAME`)**——整树复制仍在**一个**实例内完成,但树与账本可以分家:源树读自基视图所在实例(RepeatableRead 快照),目录项经网络逐行搬进目标实例新建的 `grovefs_v_<hex>` schema(单事务,失败即 `DROP SCHEMA` 回滚,放置行不动),每个 `data_ref` 的持有数记回**基视图所在实例**的 `grovefs_refs.holders`(账本单实例、从不拆分),最后在主库放置表写两样:`view_placement.instance`(树的家)与可空列 `ledger_instance`(账本的家)。挂载与另两档一致:客户端只连 meta-server,服务端 `M_OPEN` 先查放置行把 fork 解析到目标实例,此后 unlink/rename/link 的记账全部回主库——目标实例的账本里不会出现这个 fork 的任何一行。守卫:跨库 fork 不可 `graft`(接枝只在一个库内复制名字)、不可 `view move`(树挪走账本就断),其**基视图也不可 `move`**(持有会留在不再被删除路径咨询的实例上)——三条都点名 fork 拒绝;`--empty` 与 `--pg-instance` 同用被拒(空 fork 靠 `graft` 填充,而 graft 不出库)。`refs rebuild` 的口径随之:跨库 fork 的持有计入**账本所在实例**、不计入树所在实例,替它在树所在库里写的行会被清掉。部署内所有 meta-server 与 CLI 需用同一构建并认识放置表的 `ledger_instance` 列——不认识它的成员会把这棵 fork 的持有记进分片自己的账本,删除路径据此判 freed;缩容/回滚前先删跨库 fork 再 `refs rebuild`。放置行只存实例名:改注册表里的名字前先处理引用(`ledger_home` 找不到名字时硬报错,不静默退化)。跨库 fork 的账本记账按视图池化连接(最多保留 4 条空闲会话,`pg_stat_activity` 里以 `application_name='grovefs-ledger'` 可见):逐 blob 记账不再各开一条连接;被服务端掐断的空闲会话在下一次记账时换新,而释放不重试——回复丢失时宁可让持有暂留(`refs rebuild` 可清),也不冒误放仍被引用字节的风险。实测见 `fork_shard` 套件(连不上两个真库时自跳过)。

#### 定制 fork 视图:从建到删的七个动作

fork 能定制的只有两样:**树**(复制来的目录项,可任意整理)和**名字**(视图名、挂载点、key 绑定);内容字节永远只读、与基视图共享。按一次真实整理走一遍:

| # | 动作 | 命令 | 结果 / 判据 |
| --- | --- | --- | --- |
| 1 | 选基与命名 | `view list` 确认基是**裸基视图**(没有派生/别名/fork 定义) | fork 复制的是**该 store 里的物理树**(SQLite 文件行 / PG schema);派生名、别名、另一个 fork 都会被拒;名字不能等于基名,也不能撞已有 db |
| 2 | 建树 | `grovefs view --meta-dir D fork --name X --base B` | 100,002 条实测 **0.65s**;产出 fork 树 `meta/B/X/X.db`(nested;flat `meta/X/X.db`)(**12 MB**)+ 同目录定义 `meta/B/X/X.layout`(nested;flat `meta/X/X.layout`;旧版曾是 `meta/views/X.layout`)(13 B,内容只有 `fork B`) |
| 3 | 挂载 | `grovefs mount --view X -m /mnt/X --manager MGR --roster-key-file KEY` | 日志出现 `fork view 'X' of base 'B': independent tree — structure writable, content read-only (EROFS)` |
| 4 | 整理骨架 | `mkdir`/`mv`/`ln -s`/`rm`/`chmod`/`chown`/`touch`(空文件) | 只改 fork 自己的树(`meta/B/X/X.db` nested;flat `meta/X/X.db`);`B` 的目录项与字节分毫不动 |
| 5 | 决定怎么「藏」 | 在 fork 里 `rm`(永久,改树) 或挂载时叠 `--layout`(只影响本次挂载,不改树) | 删行后审计上看不出「藏过」;`--layout` 可让同一个 fork 在不同客户端呈现不同形状 |
| 6 | 发凭据 | `grovefs apikey --meta-dir D create --label team-a --view F [--ro]` | key 只对 F 生效;即使 rw,内容写仍 `EROFS`(只有结构可写) |
| 7 | 换代 / 删除 | 新快照 fork 到 `F2` → 切挂载 → `view rm --name F` | `rm` 删 F 自己的树 + 定义并 `refs rebuild`;共享字节按账本回收(§2.3) |

一次完整的整理(第 4–5 步)可以照抄:

```bash
# 4) 重排骨架:归档、分组、软链、清理
mkdir -p /mnt/F/archive/2025
mv /mnt/F/raw/*.log /mnt/F/archive/2025/     # 改名/移动:只动 fork 的 node 行
ln -s archive/2025 /mnt/F/latest             # 符号链接:放行(目标文本不改写)
rm -rf /mnt/F/tmp                            # 删名字:只影响 F,基树照旧
# 5) 只想改「这次挂载看到什么」而不动 fork 的树:叠一层客户端规则
printf 'hide /tmp\nonly /archive\n' > hide-tmp.layout
grovefs mount --view F -m /mnt/F2 --manager MGR --roster-key-file KEY --layout hide-tmp.layout
```

**能做到 / 做不到(一张表划清)**:

| 想做的事 | fork 上的做法 | 边界 |
| --- | --- | --- |
| 复制一份可自由整理的目录册 | `view fork` | 只复制目录项;字节共享,不复制 |
| 隐藏某些名字 | 在 fork 里 `rm` | 基树不受影响;但「藏过」这件事审计上看不出来 |
| 让不同团队看到不同形状 | 同一 fork 多挂载点各配 `--layout`;或再 fork 一份 | `--layout` 是客户端显示层,**不是安全边界** |
| 跟随基树的新增/改名 | **不支持**;重新 fork(蓝绿换名) | fork 是**时间点快照**(§2.4) |
| 在 fork 里上传新文件 | `touch` 空文件放行;写内容 `EROFS` | 内容门是客户端门,硬边界仍是服务端 token/key |
| 基视图在 PG 上 | `view fork` 同样可用 | PG 跨 schema `INSERT … SELECT`;字节经共享账本,与 SQLite 同契约(`forksrv` 实证)。多实例档加 `--pg-instance S` 时整树复制改走「源库快照 → 目标库逐行写入」,持有仍记回基视图所在实例(§6.2);`graft` 与 `view move` 对这类 fork 拒绝。treedb 档走引擎侧 `copy_tree`,种在基所在的那个实例上;该档下 `view list` 按引擎清单列出这棵 fork,`view rm` 也按引擎落点删它,`M_OPEN` 同样把 fork 名交给引擎逐台问(`find_tree_home`),所以挂载与另两档同语义——结构写放行、内容写 `EROFS`;`view graft` 报「no source tree <meta-dir>/meta/<B>/<B>.db — a graft copies names out of a LOCAL SQLite view」(§15.9) |
| 把 fork 当公开名/别名 | 不行,`alias` 拒绝指向 fork | fork 是树身份;要公开名用 `apikey create --view F` |
| 迁到另一台机器 | `view export --view F` + `import --as-fork B` | 字节另行 `rsync blocks/`(§3.4.2) |
| 删掉 fork 连带回收字节 | `view rm --name F` | 只有账本归零的字节才真正回收;`--base` 对 fork 会被拒 |

**四个常见坑**:① `view rm --name F --base` 会被「名字被定义治理」拒掉——fork 不是基视图,删它**只能**不带 `--base`;② 重建快照会丢掉 fork 侧的全部整理,所以换代用新名字 `F2` 再切挂载点,不要原地 `rm` 后重建;③ 每个 fork 都是一份完整目录册(100k 条目 12 MB),N 个视角就是 N × 12 MB,不是几十字节;④ 别手改 fork 的树(`meta/B/F/F.db` nested;flat `meta/F/F.db`)——账本 `refs.db` 只在 `fork`/`rm`/`import` 时成套更新,手改出的 `data_ref` 没有 holder 记录,回收判定与 `view export` 的引用计数都会与实际不符。

**关于「基视图的身份」:视图的身份就是名字**(SQLite 是树文件的 `<名>.db` 名——`nested` 下它在基目录内 `meta/<基>/<名>/<名>.db`,`flat` 下在顶层 `meta/<名>/<名>.db`;PG 是 schema 名),**没有独立 UUID**。fork 的 `F.layout` 里的 `fork B` 只是一个名字引用,用于 `view list` 展示、`view rm --base` 的依赖守卫和挂载提示;挂载 fork 时读的**只有它自己那棵树的 db**,运行期不回查基树。由此:

- 基树在文件层被改名/移走,已建的 fork **照常挂载、内容不变**(它是自包含快照);变的是 `fork B` 这行定义指向了一个不存在的名字,`view list` 不再列出 B 的树。
- 受支持的「改对外名」方式是**别名轮换**(`view alias --retire <旧名>`):真实名不动,fork/派生/别名照常;不要手 `mv meta/<基>/`。
- 依赖守卫按名字工作:只要还有 `fork B`/`base B`/`alias B` 引用 B,`view rm --name B --base` 就拒删。
- 跨视图账本 `refs.db` 是**按对象计数**(`holders(data_ref, holders)`)、与视图名无关,改名不会算错引用;真出了偏差用 `grovefs refs --meta-dir D rebuild` 重算。

#### 选择性接枝:只装你要的那部分,并顺手改名(`graft`)

整份 fork 是「全量快照」;而真正交付一份整理好的视图时,常见的是**只要基视图里的一小部分,而且要改名**(`data/4f2c-9a10.fits` → `M31_2025.fits`)。两个动作组合即可,仍然**不复制字节**:

1. **空 fork**:`fork_view` 传 `seed:false`(CLI 形态 `view fork --empty`)——只建出 fork 自己树的根(`meta/B/F/F.db` nested;flat `meta/F/F.db`),不搬 10 万行目录项。
2. **接枝**:把一份**计划**(纯文本,一行一个条目)喂给 `graft_view`(CLI 形态 `view graft --map PLAN`,文件或 `-` 读 stdin),按需把基视图的条目接进 F 的任意目录,并逐条改名。

**目标可以是 fork,也可以是裸基视图**——判据只有一条:**它得拥有自己的 `node` 表**。派生透镜和纯别名只是别人的显示层,会被按角色拒掉(拒绝原文见下文)。

计划格式(外部程序生成最方便,也可直接管道喂):

```text
# 只有「整行以 # 开头」才是注释;行尾 # 不是注释(会被当成文件名的一部分!)
src/data/4f2c-9a10.fits	by_target/M31_2025.fits
src/docs/readme.md	src/docs/README.md
src/calib
```

四条语义(每条都对应一次实测):

| 写法 | 落点 | 说明 |
| --- | --- | --- |
| `源`(无 TAB) | 目标视图里的**同一个完整相对路径** | **不是 basename**:`src/docs/readme.md` 不会变成 `/readme.md`,而是在目标里重建 `src/docs/` 两级父目录 |
| `源<TAB>目标` | 就是「目标」 | **改名的唯一手段**:TAB 右边 basename 不同就是改名,可带目录(缺的父目录自动建,0755) |
| `--dest D` | 上面两种落点**都**再套一层 `D/` | 给每一行加前缀(**有 TAB 的行也加**);只影响「放哪」,不改名字 |
| `--skip-existing` | 已存在的同名条目**原地跳过** | 已存在的目录**合并**、同名文件**跳过**,其余照搬;不带它时任何冲突都**拒掉整份计划** |

- 路径都相对各自视图的根:前导/尾随 `/` 与 `.` 可省,**`..` 直接拒**(计划是数据,不许越界)。
- **源是目录 → 连整棵子树一起搬**(名字保持);源是文件/符号链接 → 只搬它自己。
- 计数里的 `entries` **包含自动补建的父目录**:计划 4 行也可能回显 `13 entries (8 directories)`(见下文实测),不是虚报。
- 整份计划一个事务落地:任何一行出错(路径打错、目标已存在、目标角色不对)**一行都不落**。
- 字节零复制:接进来的名字与源视图指向**同一个对象**,`refs.db` 多记一个 holder;两边各自删名字,最后一个持有者才真回收(§2.3)。硬链接关系也保留:源里共用 inode 的两个名字接进来仍是同一个 inode(`nlink=2`)。

#### 接枝实跑:五种形态 + 拒绝原文(回显逐字)

准备一棵基视图(用 `import` 造出一个 `/src` 前缀)和一棵空 fork:

```text
$ grovefs import --meta-dir /tmp/gv --view team --source /tmp/gv/src
created BASE view 'team' (target was absent); imported 6 object(s)
imported into view 'team' under /src: 6 dir(s), 6 object(s) (6 hardlinked zero-copy, 0 copied), 0 skipped, 0 failed

$ grovefs view --meta-dir /tmp/gv fork --name lab --base team --empty
forked view 'lab' from base 'team' as an EMPTY tree: root only, nothing copied
note: place the subset you want with `grovefs view graft --name lab --src team --map plan.tsv` (or the `graft_view` tool, same implementation) — a directory source brings its subtree; each destination basename is the rename
note: 'lab' has the same fork semantics — structure writable, content writes (write/truncate) refused with EROFS, bytes shared through the cross-view ledger
```

**形态①:改名 + 搬子树 + 默认 `--src`(取 fork 定义里的基名)**

```text
$ cat plan.tsv
# 注释行:整行以 # 开头才被忽略(行尾 # 不是注释)
src/docs/2026/a.md	notes/A.md
src/docs/2026/readme.md	src/docs/2026/README.md
src/calib
src/data/4f2c.fits	by_target/M31.fits

$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --map /tmp/gv/plan.tsv
grafted 13 entries (8 directories) from 'team' into 'lab' at /: 5 shared object(s), 0 skipped
note: bytes were not copied — every grafted name holds the same object as its source; the object is freed only when no view names it anymore
note: content stays read-only in a fork (EROFS); re-running the same plan with --skip-existing merges into what is already there
```

4 行计划为何是 13 条?——**父目录是替你补建的**:`/src`、`/src/docs`、`/src/docs/2026`(3 个)、`/notes`(1)、`/by_target`(1)、`/src/calib` 整棵子树(`calib`+`x`+`y` = 3)= **8 个目录**;文件 5 个(`A.md`、`README.md`、`c1.txt`、`c2.txt`、`M31.fits`)。用 MCP 的 `list_view_tree` 可直接核对(路径是元数据,不碰字节):

```text
$ printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"doc","version":"1"},"capabilities":{}}}' \
             '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_view_tree","arguments":{"view":"lab","depth":9}}}' \
  | grovefs mcp --meta-dir /tmp/gv
 /by_target/M31.fits
 /notes/A.md
 /src/calib/x/c1.txt
 /src/calib/y/c2.txt
 /src/docs/2026/README.md          # 只列文件;dirs=8 files=5
```

注意 `/src/docs/2026/b.md` 不在里面——计划没点它,接枝**只搬点名的条目**(这正是它与整份 fork 的区别)。

**形态②:重跑冲突 → `--skip-existing` 幂等合并**

```text
$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --map /tmp/gv/plan.tsv
error: 'A.md' already exists in the destination — rename it in the plan or pass --skip-existing
$ echo $?
1

$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --map /tmp/gv/plan.tsv --skip-existing
grafted 0 entries (0 directories) from 'team' into 'lab' at /: 0 shared object(s), 5 skipped
```

→ 布置脚本可以**无脑重跑**:冲突只跳那一条,其余照搬,退出码 0。

**形态③:`--dest` 是前缀(有 TAB 的行也加),而「无 TAB 行保留完整相对路径」**

```text
$ cat plan2.tsv
src/docs/2026/b.md
src/docs/2026/b.md	custom/kept.md

$ grovefs view --meta-dir /tmp/gv graft --name lab --src team --dest staging --map /tmp/gv/plan2.tsv
grafted 7 entries (5 directories) from 'team' into 'lab' at /staging: 1 shared object(s), 0 skipped

$ grovefs mcp ... list_view_tree {"view":"lab"}        # 实测落点
 /staging
 /staging/custom
 /staging/custom/kept.md
 /staging/src
 /staging/src/docs
 /staging/src/docs/2026
 /staging/src/docs/2026/b.md
```

两行都吃了 `--dest staging`:第 1 行(无 TAB)落点 = `staging/` + **源完整路径** `src/docs/2026/b.md`;第 2 行(有 TAB)落点 = `staging/` + 计划里写的 `custom/kept.md`。**想让同一份数据换个名字,只能靠 TAB 列**。

**形态④ `--map -`:外部程序生成计划,整份管道喂**

```text
$ printf 'src/data/4f2c.fits\tvia_stdin.fits\n' | grovefs view --meta-dir /tmp/gv graft --name lab --src team --map -
grafted 1 entry (0 directories) from 'team' into 'lab' at /: 1 shared object(s), 0 skipped
```

生成的脚本可以直接 `... | grovefs view graft --name F --map -`,不必先落盘。

**形态⑤:目标是裸基视图(反向接枝)——必须显式 `--src`**

基视图没有可推断的「来源基名」,省略 `--src` 会被直接拒;给了 `--src lab` 就能把 fork 里整理好的名字搬回基视图:

```text
$ printf 'src/docs/2026/b.md\n' | grovefs view --meta-dir /tmp/gv graft --name team --map -
error: 'team' is a base view — pass --src to name the view its entries come from

$ printf 'notes/A.md\tfrom_lab/A.md\n' | grovefs view --meta-dir /tmp/gv graft --name team --src lab --map -
grafted 2 entries (1 directory) from 'lab' into 'team' at /: 1 shared object(s), 0 skipped
note: bytes were not copied — every grafted name holds the same object as its source; the object is freed only when no view names it anymore
note: the destination is a base view — content stays writable there; re-running the same plan with --skip-existing merges into what is already there
```

注意最后一条 note 会**根据目标类型变**:目标 `fork` 说内容只读(EROFS),目标 `base` 说内容可写——同一个工具不会对你号错脉。

**拒绝原文(全部实测,拿去对日志用)**

| 情形 | 拒绝原文(逐字) |
| --- | --- |
| 目标已存在同名(未加 `--skip-existing`) | `error: 'A.md' already exists in the destination — rename it in the plan or pass --skip-existing` |
| 目标名不存在 | `error: no tree for graft destination 'ghost' in /tmp/gv (local files) — create it first (…)` |
| 目标/源是派生透镜 | `error: graft destination 'lens' is a derived lens: it renders another tree read-only and owns no nodes — use a base view or a fork` |
| 目标/源是纯别名 | `error: graft destination 'bias_pub' is an alias of 'team' — use 'team' (an alias has no tree of its own)` |
| 计划为空(只有注释/空行) | `error: empty graft plan — one '<src>' or '<src>TAB<dst>' line per entry (blank lines and '#' comments are ignored)` |
| 源路径在当前源视图里不存在 | `error: 'src/docs/nope.md' does not exist in view 'team'`(整份计划**一行不落**) |

**同一个能力的 MCP 入口**(`graft_view` 的 `map` 直接传计划文本,`\t` 是 TAB):

```text
[graft_view] {"name":"lab2","map":"src/docs/2026/a.md\tby_target/M31_a.md\nsrc/calib"}
← grafted 8 entries (5 directories) from 'team' into 'lab2' at /: 3 shared object(s), 0 skipped
  note: bytes were not copied — every grafted name holds the same object as its source; the object is freed only when no view names it anymore
  note: content stays read-only in a fork (EROFS); re-running the same plan with --skip-existing merges into what is already there
```

**能/不能**

| 想做的事 | 能不能 | 边界 |
| --- | --- | --- |
| 接不同源视图(甚至另一个 fork)的条目 | **能** | 一次调用一个 `--src`;多个源就多次调用,各自原子 |
| 把同一对象接成多个名字 | **能** | 硬链接语义:同一 `data_ref`,账本多记 holder |
| 靠接枝上传/修改字节 | **不能** | 目标若是 fork,内容仍 `EROFS`;直接接进基视图则基视图照常可写 |
| 拿派生/别名当源或目标 | **不能** | 它们没有自己的 `node` 表,按角色拒(上表原文) |
| PG 后端 | **不能**(与 fork 同因) | 权威树在 PG,没有可读的 `meta/<名>/<名>.db` |

CLI(`grovefs view graft --name F --map PLAN|-`)与 MCP(`graft_view`)共用同一实现:参数语义与拒绝文案逐字节相同,只有入口不同。

### 3.4.2 单视图元数据导出/导入:换机器、换系统迁移(`grovefs view export / import`)

GroveFS 的元数据**不绑定硬件**:`node` 行只存 `data_ref`(对象 key),对象路径是 key 的纯函数(`blocks/<FNV1a(key)%256 两hex>/<key>`),没有绝对路径、设备号、主机名或宿主 inode;GroveFS 自己的 `ino` 也在 DB 里。所以整库/整目录搬到另一台机器可直接用——前提是**元数据与内容字节一起走**。想按视图、跨机器、可选择性迁移时,用 `view export` 把一棵树写成宿主无关 JSONL,再在目标存储根 `view import`:

| 命令 | 参数释义 | 效果 |
| --- | --- | --- |
| `grovefs view --meta-dir D export --view V --out F [--force]` | D=源存储根,V=**物理基视图或 fork** 名,F=输出文件 | 写表头(format/version/kind/定义原文/节点与 blob 计数)+每行一个 node(id/inode/名字/is_dir/data_ref/link_target/mode/uid/gid/三个时间);**不含字节**;`--force` 才覆盖已存在的 F;挂载中也可导出(只读快照) |
| `grovefs view --meta-dir D import --view V --in F [--replace] [--as-fork B]` | D=目标存储根,V=新基视图名,F=上面导出的文件,B=目标机上已存在的裸基视图 | 在 `D/meta/V/V.db` 重建整棵树(保留 id/inode/硬链接/权限/属主/符号链接),完成后重建 `refs.db` 账本;已有树必须 `--replace`;`--as-fork B` 额外写入 `fork B` 定义(恢复“结构可写、内容 EROFS”) |

```bash
# 源机(挂载中也可;停写后更稳)
$ grovefs view --meta-dir /data/src export --view team --out /tmp/team.jsonl
exported view 'team' metadata: 42 node(s), 37 blob reference(s) -> /tmp/team.jsonl
note: metadata only — copy the store's `blocks/` tree (the whole data root) as well
# 只拷内容字节(元数据已在上面的 JSONL 里)
$ rsync -a -H /data/src/blocks/ /data/dst/blocks/
# 目标机
$ grovefs view --meta-dir /data/dst import --view team --in /tmp/team.jsonl
imported BASE view 'team' from /tmp/team.jsonl: 42 node(s), 37 blob reference(s); cross-view ledger adjusted
$ grovefs mount --view team -m /mnt/team --manager 10.0.0.7:50055 --roster-key-file /etc/grovefs/roster.key   # 硬链接仍是同一 inode,权限/时间原样
```

**同一对命令也跨后端**（SQLite ⇄ PostgreSQL，不需要第三个工具）：一棵 SQLite 树导出的 JSONL 正是 PG 侧 `view import` 的输入，反向同理——`view --meta-store postgres://… import` 在库里**开出这个视图的 schema**（`view create` 之外仅有的建树入口），`view --meta-store postgres://… export` 把一个 schema 写成同一格式的 JSONL。字节仍各走各的对象存储（`rsync -a` 数据根，或让 data-server 直接服务同一批对象）：

```bash
S=/data/sqlite-store; C=/data/cluster; PG=postgres://grove@10.0.0.9:5432/grovefs
grovefs view --meta-dir $S export --view team --out /tmp/team.jsonl
rsync -a -H $S/blocks/ $C/blocks/                        # 内容字节另走,元数据已在 JSONL 里
grovefs view --meta-store $PG import --view team --in /tmp/team.jsonl
# 回滚方向:同一份 PG dump 再搬回一棵 SQLite 树
grovefs view --meta-store $PG export --view team --out /tmp/team2.jsonl
grovefs view --meta-dir $S import --view team_rolledback --in /tmp/team2.jsonl
```

往返不重写任何行:导入后从目标存储再导出的 dump 与源 dump **逐行相同**(`diff` 判据),所以 id/ino/硬链接/mode/属主/三个时间/symlink 文本都是原值带过去的,而不是被重新分配;导入时分配器水位抬到导出最大值(SQLite 的两个自增水位、PG 的 `setval`),迁移后新建的节点 id 严格大于导入侧的最大 id,不会撞号。共享字节账本(SQLite 是 `meta/_control/refs.db`、PG 是 `grovefs_refs.holders`)在同一事务里随导入/`--replace` 更新,失败则整体不生效——一棵树要么原样、要么完整是新树(单事务语义)。迁移窗口内**源存储不被写入**,原树仍在,回滚就是同一对命令反向跑一遍。整库级备份另有各自的路子:SQLite 拷文件树,PG 走 `pg_dump`/逻辑复制(§15.7)。

e2e:`migrate` 套件把这条链在两棵本地 SQLite 树之间逐条断言(74 条),`xfer` 套件在 SQLite/PG 两档各跑一遍本地与远程形态(96 条);跨档对拷(上面的 SQLite dump → PG schema → 再导出 → 落回 SQLite)按本节命令在本机跑过,两次 `diff` 都逐行相同。

**导入的原子性**:先在 `D/meta/.V.import-<pid>-<时间>` 建临时树,全部行与校验通过、WAL 合并后才 `rename` 到 `D/meta/V/V.db`——坏文件/悬挂父节点/计数不符/失败的 `--replace` 都不会破坏旧树(旧树要么原样、要么完整换成新树,没有中间态)。

**守卫**:虚拟名(别名/派生)没有自己的树,`export` 直接拒绝并提示导出其物理基;输出文件已存在需 `--force`;导入目标已有定义槽先 `view rm`;表头 format/version 不符、根节点不是 `id=1` 的目录、悬挂父节点、表头计数与正文不符均整单拒绝;`--as-fork` 要求基视图在**目标机上**已存在、且基名本身没有定义;跨库 fork 的 dump 只带树的名字空间:在目标存储 `import --as-fork B` 回放成同库 fork(账本家在导入实例),不回放 `ledger_instance`。

**迁移的拓扑约束(数据分布,不是硬件绑定)**:

- 多盘 `--data-dir`:对象按 `FNV1a(key) % root 数量` 选盘,目标机 root **数量与顺序要一致**;也可合并成单 root(把各盘 `blocks/` 合并)。
- 跨 server 条带(`s<N>:`)：第 i 块在 `servers[i % N]`。配了 `--member-id` 时按**成员身份**寻址：`--data-servers` 顺序无关（任意顺序列出同一批机器都正确读写），但必须保持 **N 个成员且集合不变**——换掉任意一台（即使保持台数）会被成员集合指纹检出并拒挂，而不是静默错读别人的块。未配 `--member-id` 的位置模式按客户端列表**下标**寻址，此时**顺序本身就是布局的一部分**，列表调序会静默错路由既有对象（读写一个既有对象前没有任何握手能发现调序）——这是位置模式的固有隐患，要根治就给每台 data-server 配唯一 `--member-id`。**换机器 / 换 IP 本身不是约束**：身份模式下在 `-o data=` 里原位替换那一项（保持 id 不变）就能自动识别，元数据不改、已写对象不需 `rebal`（轮转放置 `i % N` 只决定新写入对象落哪台）。台数不符直接被拒（报 `laid out across N servers but this mount has M; refusing to remap`）。
- HA `epoch`(每个视图的 `ctrl` 表):整目录拷贝会带过去,迁移后旧主必须停;`view export/import` 与 `view fork` 有意不复制 `ctrl` 与 `locks`。
- PG 后端不能用文件拷贝,整库级备份用 `pg_dump`/逻辑复制;但 `view export/import` 在 SQLite/PG 两档通用（treedb 档整档拒绝:引擎自己的 `treedb snapshot` 就是这些树的持久转储,§15.9）——PG 的树在 schema 里,导出走 REPEATABLE READ 只读快照、导入单事务重建(§15.9,`xfer` 套件 PG 档实证)。
- `uid/gid` 是数值元数据(advisory),按数字保留;symlink 目标文本是用户数据,原样保留。
- 整目录冷拷时先停所有挂载与 `meta-server`;不能停机就 `sqlite3 <db> ".backup"` / `VACUUM INTO`,**不要裸拷运行中的 DB**(WAL)。
- **`st_ino` 随库走、迁机器不变**(`node.ino` 是 GroveFS 自己的编号),但 **`st_dev` 是 FUSE 每次挂载新分配的**:按 `(dev, ino)` 二元组去重的备份/同步工具在重挂或迁库后要重建映射,只按 ino 查(`find -inum`、`stat -c %i`)不受影响。
- **拷完怎么确认没漏**:对象名是 UUID 而非内容哈希,读侧没有校验环节,漏拷只能主动比——树上引用的键数(`sqlite3 D/meta/V/V.db 'SELECT COUNT(DISTINCT data_ref) FROM node WHERE data_ref IS NOT NULL;'`)对 `grovefs gc --meta-dir D --data-dir R` 输出里的 `matched`,`matched < refs` 就是有键没有对象。用 `rsync -a` 保 mtime(`gc --older-than` 靠它判新对象宽限),用过 `import` 的存储必带 `-H`(导入对象与源文件是硬链接)。

**多个基视图**:可建任意多个基视图(`view create --view A`,建树只有这一个入口),各自一棵 `meta/A/A.db`,树、字节、权限、删除互不影响;`view list` 会列出全部裸基视图。`view export/import` 按视图进行,迁移时可以只搬其中一棵,也可以给不同基视图绑定不同 key(`apikey create --view A`)。

e2e 见 `migrate` 套件(74 条断言)。断言覆盖:挂载中导出/宿主无关性/虚拟名与覆盖守卫/跨绝对路径导入/硬链接与权限保真/原子替换/损坏输入拒绝/`--as-fork` 账本共享/多基视图独立(`fork`/`--as-fork` 两档同契约,见 §15.9)。

**规模实测**(集群档:本机回环上的 `meta-server` + `data-server`,默认 IO,`bash .build-bin/perf_migrate_scale.sh` 可复跑):迁移一棵 5052 节点、5000 个对象的视图——`export` **0.07s** 产出 1,161,499 B JSONL(是视图库 1,056,768 B 的 **1.10 倍**,约 230 B/节点);`import` 到新存储路径 **0.53s**(含跨视图账本调整);起服务挂载后 **0.22s** 枚举完 5000 个文件,内容逐字节一致、权限与属主保留(`664 uid=1005`)。同一批文件当初注册进源视图(零拷贝导入)花 **1.2s**——那部分逐对象的存储开销完全不在导出/导入路径上。**迁移代价由命名空间大小决定,不由数据量决定**;字节另走 `rsync -a -H blocks/`(台架上 0.1s)。

### 3.4.3 删整个基视图:连字节一起回收(`grovefs view rm --base`)

不带 `--base` 的 `view rm` 只删**定义槽**(派生/别名/fork),从不动数据;要连一棵**物理基视图**从头到尾删掉——元数据树消失、跨视图账本重建、**无任何其他视图仍持有的内容字节从 `blocks/` 被回收**——用 `--base` 把这件事显式说出来(避免误删):

| 命令 | 效果 |
| --- | --- |
| `grovefs view --meta-dir D rm --name V --base [--data-dir R]` | 删 `D/meta/V/V.db`(+WAL/SHM)→ `refs rebuild` 按现存树重算 holder → 对 V 树里**无其它视图持有**的 blob 逐个 `backend.remove`;`--data-dir` 指向真正存放 `blocks/` 的根(默认元数据根 `D`,与 `import --data-dir` 同一约定,用于 meta-server/data-server 分家部署);回显如实给出 freed/held/not-found/failed 计数 |

```
$ grovefs view --meta-dir .home rm --name alice --base
removed base view 'alice': 2 node(s) gone, 2 blob reference(s) dropped, 2 object(s) freed from .home/blocks, 0 still held by other views
```

**四重守卫**(任一命中即拒,树分毫不删):① 该名字被定义治理(是派生/别名/fork 的定义槽)——先跑不带 `--base` 的 `view rm` 删定义;② 仍有别名/透镜/fork **定义**经此基解析(否则删基会让那棵挂载悬空),报 `view 'lens1' is governed by a definition over base 'alice' — remove it first`;③ 本机 `/proc/mounts` 里有 `grovefs:<V>` 活挂载,报 `view 'alice' is mounted here at …  — unmount it first`(**其他机器**对同一 meta-server 的挂载本机看不到,须自行先停);④ **PG 档走同一条命令**(`view --meta-store postgres://… rm --base`):基树是一个 schema,`remove_view` 在一个事务里逐 key 减 `grovefs_refs.holders`(归零即 DELETE)、再 `DROP SCHEMA … CASCADE`,提交之后才按返回的 `unbooked_refs` 逐个回收 `blocks/` 字节——没有 SQLite 档“先删 db 再重建账本”的中间窗口。**绕过 CLI 手工 `DROP SCHEMA` 不算删除**:账本是无 view 列的全局表,裸 drop 只删树不销账;更要紧的是该视图订过哪些对象**只有那个 schema 知道**,ref 清单随 schema 一起消失,字节从此没有记录可回收(§15.8 的 E 段实测)。

**最后一个命名者死才释放**:fork 的 blob 引用来自基视图自己的 key、账本 hold>1,删基时那些仍被 fork 命名的字节**一个都不能动**;只有当基与所有依赖定义都消失、账本再无持有者时字节才真正回收。条带 key `s<N>:<stripe>[:<fp>]:<uuid>` 活在 data-server 上,普通本地根无法回收——诚实计入 failed 并跳过,绝不半删。**MCP 边界**:`remove_view` 是控制面 only(等价不带 `--base` 的 `view rm`),删整基视图只经 CLI——接口从不碰数据字节。

e2e 见 `viewrm` 套件(42 条断言:种树/挂载守卫/多重守卫/共享字节删失/最后命名者死后回收/分家根 `--data-dir`/删后重挂空树语义);PG 档的同一序列见 `.bneck/pg_view_teardown.sh`(44 条断言:真 FUSE 挂载写入 → schema/账本/字节三方对账 → 事务性删除 → 二次删除被拒 → out-of-band drop 后 `refs rebuild` 的两种方向 → 残留恰好等于不可回收的那部分)。

### 3.5 智能体定制数据列表:MCP 接口(`grovefs mcp`)

视图治理(§3.2/§3.4/§3.4.1)同时是一套 **MCP(Model Context Protocol)工具**。`grovefs mcp` 在 stdio 上说换行分隔的 JSON-RPC 2.0(实现 2025-06-18 协议的常用方法面:生命周期 `initialize`/`ping`、工具 `tools/list`/`tools/call`、资源 `resources/list`/`resources/templates/list`/`resources/read`、提示 `prompts/list`/`prompts/get`、补全 `completion/complete`、日志 `logging/setLevel` 与服务端 `notifications/message`;客户端通知一律静默不作答),任何 MCP 客户端(Claude Desktop、IDE 智能体等)把它当子进程拉起,智能体即可**通过接口自动定制数据列表**:查视图、**列出某视图真实呈现的目录清单**(派生视图经其透镜渲染,还能不落盘地预览一副待发布规则会长成啥样)、用内联规则文本发布只读派生透镜(四动词同 `--layout`,规则以文本随行、不落文件)、轮换公开名、删定义、**发布前把整副定义走完全部治理守卫做干跑校验(不写盘)**。与 `grovefs view` 子命令共用同一套库函数(`grovefs::mcp`)——校验、拒绝文案、落盘动作逐字节相同,一个契约、两个入口,智能体做不出 CLI 做不出的事,也绕不过任何守卫。**探查只读**:`list_view_tree`/`get_view` 以只读方式打开本地 `<meta-dir>/meta/<view>/<view>.db`、经与挂载同一副 `LayoutMeta` 透镜渲染目录清单(不挂载、不读对象字节;远端/PG 后端的树不在此遍历);回包里的 `size` 是元数据字段而非字节数(目录 `4096`、文件 `0`、软链为 target 长度),需真实字节请挂载后 `stat`。**控制面 only**:不挂载、不写数据。默认信任能启动此进程的调用方(= 已持有存储根的操作系统级权限),跨网鉴权仍由服务端 token / API key 负责;当它被 front 给多个不同调用方时,可用 `grovefs mcp --require-api-key` **可选地**为接口上 API key 门(见 §3.5.1)。下面全部回显取自真实运行:

```
# 1) 存储机:建一个物理视图(智能体稍后要在它的树上定制列表)
$ grovefs view --meta-dir $HOME_DIR create --view team --manifest team.manifest
created BASE view 'team' at /data/xy/grovefs/.demomcp/home/meta/team/team.db
applied seed manifest team.manifest

# 2) MCP 客户端配置里登记 stdio 服务器(以通用 mcpServers 写法为例):
#    "grovefs": { "command": "grovefs", "args": ["mcp", "--meta-dir", "/data/xy/grovefs/.demomcp/home"] }
$ grovefs mcp --meta-dir $HOME_DIR       # 客户端实际这样拉起:stdin 进帧、stdout 出帧

# 3) 智能体侧 tools/call 与工具结果文本(原样回显):
[list_views]   {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_views","arguments":{}}}
{
  "db_path": "/data/xy/grovefs/.demomcp/home",
  "defined": [],
  "physical": [
    "team"
  ]
}
[preview_rules] "rules": "bog /x"                    # 先发后落:非法动词在发布前被抓住
bad layout rules: line 1: unknown layout verb 'bog'
[define_derived_view] {"name":"lens_release","base":"team","rules":"# public release: no private photos\nhide /photos/private"}
defined derived view 'lens_release' over base 'team': 1 hide, 0 only, 0 reloc rule(s)
note: mounts of 'lens_release' are read-only (virtual shape) — write to base view 'team'
[define_derived_view] {"name":"release","base":"team",...}                     # 名没带 lens_ 前缀
isError → invalid derived view name 'release' — derived (lens) views are named 'lens_<name>' so the definition file states its kind and family (try 'lens_release')      # 与 CLI 逐字节同文案(治理失败按 MCP 惯例回在结果内；前缀守卫过后才轮到 name == base 等其余守卫)
[list_views] 再次                                    # 结构化 JSON 回执,字段: name/kind/real_view/规则计数
view 'lens_release' -> base 'team': 1 hide, 0 only, 0 reloc rule(s) (read-only)   # CLI 对照:`grovefs view list` 同文案

# 4) 用户侧:直接挂智能体定的名(无 --layout、无本地规则文件)
$ grovefs mount --view lens_release -m /mnt/release --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key &
derived view 'lens_release' over base 'team': read-only lens
note: derived (virtual) views mount read-only — write to base view 'team'
mounting view 'lens_release' at /mnt/release (fully remote: no local store, read-only)

$ ls /mnt/release
docs  photos

# 5) 探查与预览(只读元数据,不挂载、不碰数据字节):
[list_view_tree] {"view":"team"}              # 先摸清真实路径:智能体据此写规则而非猜
{"kind":"physical","rendered_from":"team","dir_count":4,"file_count":3,"truncated":false,"entries":[
  {"path":"/docs","kind":"dir"},{"path":"/docs/2026","kind":"dir"},{"path":"/docs/2026/b.md","kind":"file"},
  {"path":"/docs/a.md","kind":"file"},{"path":"/photos","kind":"dir"},{"path":"/photos/private","kind":"dir"},
  {"path":"/photos/private/x.jpg","kind":"file"}]}
[list_view_tree] {"view":"lens_release"}           # 经已发布透镜渲染:显示路径 /docs /docs/2026 /docs/2026/b.md /docs/a.md /photos(/photos/private 被规则剪除,与挂载所见一致)
[list_view_tree] {"base":"team","rules":"only /docs"}   # 不落盘预览一副待发布规则:仅 /docs 子树呈现,不写任何 .layout
[validate_definition] {"name":"lens_release","base":"team","rules":"hide /photos/private"}   # 发布前干跑:把 name+base+rules 走完整套治理守卫,不写盘,回显确切判定
{"accepted":true,"dry_run":true,"kind":"derived","hide":1,"only":0,"reloc":0,"would_replace_existing_definition":false,"base_view_db_present":true,"note":""}
[get_view] {"name":"lens_release"}                 # 读回单个透镜原始规则,供“读—改—写”迭代
{"kind":"derived","base":"team","hide":1,"only":0,"reloc":0,"definition":"base team\nhide /photos/private","mount":"read-only (virtual shape; writes go to the base view)"}
```

十个工具与参数:治理八个——`list_views`(可选 `db_path`)、`define_derived_view`(`name`/`base`/`rules`,后者为内联规则文本)、`alias_view`(`name`/`real`/可选 `retire` 原子轮换)、`fork_view`(`name`/`base`,可选 `seed`——`false` 只建一个空树根,把“拷不拷目录项”交给调用方;把基视图目录项复制成独立元数据树——结构可写、内容 EROFS；多实例 PG 档另可选 `instance`(树落该实例,持有仍记基视图所在实例)、`graft_view`(`name`/`map` 计划文本,可选 `src`(缺省取 fork 定义的基名)/`dest`/`skip_existing`——把别的视图里点名的条目(源为目录则连整棵子树)接进目标视图的任意位置,逐条改名,字节零复制、整份计划一个事务),`remove_view`(`name`,删 fork 时连同其自己的树)、`preview_rules`(`rules`,干跑校验动词语法不写盘)、`validate_definition`(`name`/`base`/`rules`,发布前把整副定义走完 define 的全部治理守卫——非法名、名与基同名、遮蔽物理 db、覆盖纯别名、规则语法——拒绝时回与真实发布逐字节相同的文案、接受时回 JSON 判定,绝不写盘);只读探查两个——`list_view_tree`(`view` 或 `base`+`rules` 模拟,可选 `path`/`depth`/`max`/`db_path`;渲染挂载实际所见的路径清单,可经已发布透镜或不落盘模拟一副规则)、`get_view`(`name`,返回单个定义的原始 `definition` 文本与计数)。同一套治理再以 MCP 其余常用方法面二次暴露,复用**完全相同的渲染器**,故资源/提示/补全与工具结果逐字节一致:**资源** `resources/list`/`resources/templates/list`/`resources/read` 把视图与手册作为可附着上下文——`grovefs://guide` 原样回分节操作手册、`grovefs://views` 回与 `list_views` 相同的快照、`grovefs://view/<name>/definition`(原样治理文本)与 `/tree`(挂载实见的清单,模板带 `{?path,depth,max}`,与 `list_view_tree` 的参数同义——大树可一次只附一个子树,被界剪断时 `truncated:true`);**提示** `prompts/list`/`prompts/get` 提供两副参数化治理剧本(`reshape-view` 取 `base`/`goal`、`rotate-alias` 取 `real`/`new`/`old`);**补全** `completion/complete` 按 `ref` 角色感知(`reshape-view.base` / `rotate-alias.real` 只给物理视图,`rotate-alias.new`/`old` 只给别名,其余给全部视图名);**日志** `logging/setLevel` 设会话阈值后,服务端在每次应答调用后按严重度(成功 `info`、失败 `warning`)推送 `notifications/message`,`data` 带方法与被操作对象(如 `tools/call list_views ok`)。面向运行时的元数据:每个工具带 `title` 与 `annotations`(`readOnlyHint` 标出 `list_views`/`preview_rules`/`validate_definition`/`list_view_tree`/`get_view`,`destructiveHint` 只给 `alias_view`/`remove_view`);四个回 JSON 的工具带 `outputSchema`,结果同时给 `structuredContent`;`initialize` 的 `instructions` 分七节(Discover/Reshape/Curate/Validate before publishing/Golden order/Beyond tools/Mechanics),客户端注入上下文即可照做。协议细节补一条:按 `2025-06-18`/`2025-03-26`/`2024-11-05` 协商,不认识的版本回 `2025-06-18`;`arguments` 也接受 JSON 字符串;缺参附 `(tool 'x' requires: …)`、工具名打错附 `did you mean '…'?` 与 `available:` 清单。语义:全部治理守卫照常适用(派生挂载只读、别名期间真实名拒挂、`--retire` 先写后删、fork 结构写放行/内容 EROFS;改定义的热生效发生在 `meta-server` 一侧,挂载在 `M_OPEN` 解析一次)。协议细节:通知(无 id)一律不作答;非法帧回 `-32700` 后继续服务;缺参与未知工具按 MCP 惯例回 `isError` 而非协议错误。`db_path` 默认取 `grovefs mcp --meta-dir`(回退 `--home`),也可逐调用覆盖。e2e 见 `mcp` 套件(78 条断言:握手能力面声明与协议协商/发现(`instructions` 逐个点名十工具且分节、`title`+`annotations`+`outputSchema`)/内联规则换形/路径探查与形状预览/发布前干跑校验/别名轮换/空 fork `seed:false` + `graft_view` 接枝/接枝守卫面 11 条拒绝原文(自接·空计划·`..`·根路径·基视图缺 `src`·目标或源为派生/别名·无名树·非法名·重名整批回滚·`skip_existing` 跳过)/CLI 同文案/资源枚举与读取(含 `grovefs://guide`、`grovefs://views`、树查询参数下钻与 `max` 截断)/提示实例化/按 `ref` 角色感知的视图名补全/`structuredContent` 与文本一致/未知工具建议与缺参提示/日志阈值→通知且 `data` 带工具名/协议错误路径)。智能体侧的接线手册（英文，便于国际化部署）已随仓库沉淀为一个项目 skill(`skills/grovefs-mcp/`):`SKILL.md`(拉起方式、十工具参数表、黄金工作流、逐个确切拒绝文案表、硬边界)、`reference.md`(完整方法面/鉴权门矩阵/错误码/落盘效果/CLI 对照)、`examples.md`(真实回显),并附两个脚本:`scripts/mcp_call.py`(零依赖 stdio JSON-RPC 客户端,回包分开 stdout/stderr,退出码 0 成功 / 2 协议错误 / 3 工具拒绝 / 4 传输问题)与 `scripts/smoke.sh`(在 `mktemp -d` 的临时存储根上跑完全链路并逐条断言,不碰真实数据)。

### 3.5.1 给接口和挂载点上把锁:API key 认证、scope 分区与调用审计(`grovefs apikey`)

同一个服务端常常要面对**多个不同调用方**——智能体运行时把一个 `grovefs mcp` 服务 front 出去,多台客户机经 LAN 挂同一个 `meta-server`——此时需要可撤销的凭据与归属审计。`grovefs apikey` 铸造 API key(**鉴权只认 SHA-256 摘要**,明文在 `create`/`rotate` 回显、库里同时留一份需 store key 才开得动的可逆密文副本,故只拿到 `api_keys.db` 仍换不出可用凭据),并给每个 key 打 **scope**(`--for admin` 是顶替数据库密码的治理端口凭据,见 §3.5.2)与 **owner**(`--owner <账号>`,`--for admin` 必填):`--for mcp`(只开治理接口)、`--for mount`(只开 `--require-api-key` 的 meta/data 服务端)、`--for admin`(只开治理端口 `meta-server --control-listen`,同时放行 mount+mcp)、`--for any`(**默认**,仅 mount+mcp——`any` 不会升格为 `admin`;未记或不可解析 scope 的行按这一档鉴权)。两处入口共用同一份注册表(`<meta-dir>/meta/_control/api_keys.db`),靠 scope 隔离:挂载凭据重放不到治理 API,智能体 key 也开不了数据面。挂载 key 还可带**两个访问控制维度**:`--view V` 把凭据**绑定到单一物理视图** V——用它 `M_OPEN` 别的视图在握手处即被 `E_AUTH` 拒(省略 `--view` 的是系统级 key,可开任意视图);`--ro` 标为**只读**——服务端在 meta 面对其逐写意图 op 拒 `E_NOTPERM`、data 面内容写拒 `EROFS`,并在 `M_OPEN` 回包提示客户端只读挂载(「只读」由服务端强制,不靠客户端自觉 `-o ro`);只读/读写**可原地切换**——`apikey set-ro --id <ID> --rw` 把只读 key 切回读写、不带 `--rw`(或带 `--ro`)切回只读,活挂载在下一次秒级复验 tick 就按新值放行/拒绝,无需重铸、无需重连(唯一例外:握手时已落内核只读的挂载要解除 OS 层caps仍需重挂,详见 3.5.1 的 set-ro 段;且切换只对经服务端的挂载成立,本机 `--home` 挂载无服务端凭据门、不受影响)。**治理面门**:`grovefs mcp --require-api-key` 据此对所有**读写治理状态的方法**设门——`tools/list`、`tools/call`、`resources/list`、`resources/templates/list`、`resources/read`、`completion/complete`(`initialize` / `ping` / `prompts/*` / `logging/*` 始终开放,好让客户端完成握手、取静态剧本、并控制服务端详谈程度)。**挂载面门**:`meta-server --require-api-key` 卡 `M_OPEN`、`data-server --require-api-key` 卡 `OP_OPEN`,客户端以 `mount --api-key <ID:SECRET>` 呈现(不便写命令行时可导出 `GROVEFS_API_KEY='<ID:SECRET>'`,密钥随即不落 argv);**开启顺序很重要**: 服务端**不写** `--require-api-key` 就完全**不校验** key(客户端带一个瞎编的 key 也照挂,实测 `MOUNTED`);写了则是 **fail-closed**——`api_keys.db` 里没有可用 key 时**所有人(包括你)都进不来**,所以先把 key 铸好、再带 flag 重启;**审计面**:每一次 `tools/call`、`resources/read`,以及每一次挂载连接(含被拒的)都追加进同一张审计表(时间、key、平面 method、工具 tool、成败、详情),`grovefs apikey calls` 回读。撤销只把行标记为 revoked(历史调用仍保留归属),撤销后的 key 立即鉴不上,**且已建立的挂载也会被封停**(见下)。存储是一处独立的本地 SQLite(`<meta-dir>/meta/_control/api_keys.db`):控制面状态。新铸造的 key 为短格式 `<16位hex id>:<32位hex secret>`(共 49 字符;secret 为 122 位随机,离线爆破与在线重放都仍不可行),长格式 key 照常验证——校验只比摘要、不看长度;`apikey rotate` 在 secret 丢失后为**同一 id** 重新铸一把新 secret(标签/范围/视图绑定/审计历史全保留,新明文同样只在回包里给一次,但库里那份副本随之更新;对**库里没有副本**的行(铸造时手上没有可用的 store key),rotate 仍是唯一出路)。**每把 key 另有三笔台账随它入库**:`--note TEXT` 的备注、`--ttl DUR` 由服务端换算出的绝对 `expires_at`(时长单位只认 `s`/`m`/`h`/`d`,拼错直接拒,不会静默铸出一把永不过期的 key)、`created_by` 记下铸造它的账号,外加一列 `secret_hint`——头 4 + `…` + 尾 4 的指纹,不可逆推。`list` 的 key 列显示的就是这段入库指纹,所以「在列表里看到 key」与「拿到可用凭据」仍是两件事(要重新拿到明文用 `apikey secret --id`;库里没有副本的行只能 `rotate`)。下列回显取自真实运行:

```
# 1) 铸造一个 key(回显全文并在库里落一份可逆副本;scope 默认 any)
$ grovefs apikey --meta-dir $HOME_DIR create --label claude-desktop
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id <id>` reads it back):
  id:    01fcf6bb65a742c4
  owner: <none>
  label: claude-desktop
  scope: any
  view:  <any>
  rw:    rw (read-write)
  expires: never (set one with --ttl, or `apikey update --ttl`)
  key:   01fcf6bb65a742c4:49d5f536592d49c090ddb10624f05c7e

Present it to a `--require-api-key` server as
  grovefs mount --manager HOST:PORT --roster-key-file F --api-key '01fcf6bb65a742c4:49d5f536592d49c090ddb10624f05c7e' -m /mnt/x
(or export GROVEFS_API_KEY='01fcf6bb65a742c4:49d5f536592d49c090ddb10624f05c7e' so it stays out of the command line).
Scope it to one entrance with `--for mount` / `--for mcp` to keep a mount
credential out of the governance API (and vice versa); `--for admin` is the
governance credential and is never implied by `any`.
Revoke later with: grovefs apikey --meta-dir $HOME_DIR revoke --id 01fcf6bb65a742c4

# 1b) 备注与有效期一起入账:三笔台账(备注/有效期/铸造者)都随 key 落库,期限由服务端算
$ grovefs apikey --meta-dir $HOME_DIR create --label nightly --for mount --note "staging box, hand over end of March" --ttl 30d
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id <id>` reads it back):
  id:    be55fdb6147a4f79
  owner: <none>
  label: nightly
  scope: mount
  view:  <any>
  rw:    rw (read-write)
  note:  staging box, hand over end of March
  expires: 2026-12-18T15:10:06.069199511+00:00
  key:   be55fdb6147a4f79:0d4fb3aff1584c74b10630148e42eb4e

# 2) 铸造一个只能挂载的 key;scope 写错直接拒绝(打错一个词不会静默放宽权限)
$ grovefs apikey --meta-dir $HOME_DIR create --label laptop-alice --for mount
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id <id>` reads it back):
  id:    18c4bb4091764ad6
  owner: <none>
  label: laptop-alice
  scope: mount
  view:  <any>
  rw:    rw (read-write)
  expires: never (set one with --ttl, or `apikey update --ttl`)
  key:   18c4bb4091764ad6:3d6997d607be4cf7ba0024a85afedbe6
$ grovefs apikey --meta-dir $HOME_DIR create --label x --for both
error: unknown api key scope 'both' (expected any|mcp|mount|admin)      # exit=1

# 2b) 视图绑定 + 只读的 key(访问控制维度)
$ grovefs apikey --meta-dir $HOME_DIR create --label reader --for mount --view alice --ro
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id <id>` reads it back):
  id:    a026316b216946dc
  owner: <none>
  label: reader
  scope: mount
  view:  alice
  rw:    ro (read-only)
  expires: never (set one with --ttl, or `apikey update --ttl`)
  key:   a026316b216946dc:4611085b2d714a519af0a762acad76c6
$ grovefs mount --view bob -m /mnt/b --manager HOST:PORT --roster-key-file F --api-key "$READER_KEY"   # 拿它去挂别的视图
error: permission denied: this api key is bound to view 'alice', not 'bob'    # M_OPEN 处 E_AUTH
$ mkdir /mnt/a/should_fail                                                          # alice 的只读 key 挂载
mkdir: 无法创建目录 “/mnt/a/should_fail”: 只读文件系统                        # 据握手标志落内核只读;服务端另逐写拒 E_NOTPERM/EROFS

# 2c) 原地切换只读/读写(热生效,不重铸不重连)
$ grovefs apikey --meta-dir $HOME_DIR set-ro --id a026 --rw
apikey: id='a026316b216946dc' (label 'reader') is now rw (read-write)
  a LIVE mount presenting this key resumes admitting writes on its next re-check window (≤1s) — no reconnect, no remount.
$ grovefs apikey --meta-dir $HOME_DIR set-ro --id a026            # 切回只读(默认方向)
apikey: id='a026316b216946dc' (label 'reader') is now ro (read-only)
  a LIVE mount presenting this key starts refusing writes on its next re-check window (≤1s) — no reconnect, no remount; its reads keep flowing.
# 前缀歧义/已撤销/未知 id 与 revoke 同样处理:歧义前缀报错、revoked 行不回活、未知 id 报错(exit=1)。

# 2d) secret 丢了不换身份:rotate 为同一 id 重铸 secret(绑定/归属/审计/台账全保留,新明文再展示一次)
$ grovefs apikey --meta-dir $HOME_DIR rotate --id a026
apikey rotated (the new credential's copy is stored — `grovefs apikey secret --id <id>` reads it back):
  id:    a026316b216946dc
  owner: <none>
  label: reader
  scope: mount
  view:  alice
  key:   a026316b216946dc:942266559f824286b450b4e8a67ad04c

  the id and every binding are unchanged — only the secret was replaced;
  the OLD secret fails its next handshake, and a live mount established on it
  stays open until it reconnects — `apikey revoke` is the kill-now verb.
# 已撤销的 id 拒绝 rotate(revoke 是终态,轮换不复活);要立刻封杀用 revoke。列表里的指纹同步换成新 secret 的头尾。

# 2e) 事后要交接:secret 从库里那份可逆副本读回完整凭据(与 create/rotate 当时打印的逐字节相同)
$ grovefs apikey --meta-dir $HOME_DIR secret --id a026
apikey secret — the stored copy of this credential:
  id:    a026316b216946dc
  owner: <none>
  label: reader
  scope: mount
  view:  alice
  key:   a026316b216946dc:942266559f824286b450b4e8a67ad04c

  authentication still runs on the stored digest; this copy is for
  handover.
  a direct read of the local store is NOT audited — whoever can
  open that file already owns it; a read through a meta-server
  (`--control-server`) is, and shows in `apikey calls`.
# 经服务端(`--control-server`)或控制台读时,只有那一行的属主(或超级账号)读得回,跨账号被拒;
# 本地直连库如上面这一条则由文件权限说了算(所以它不落审计)。库里没存副本的行报 never stored,
# 副本在但 store key 换了报 unopenable,副本与摘要不一致报 stale —— 三种都拒而不猜。

# 3) 列表:直接显示 key 指纹(头4…尾4,库里存的那一段,读取时不反推),绝不落明文;台账随行带出
$ grovefs apikey --meta-dir $HOME_DIR list
#   id                 key          owner            label            scope   view         rw   created                   last_used                 expires / revoked / note
1   9622e52b060e41d8   772a…636e    -                agent            mcp     <any>        rw   2026-11-18T15:10:06.161151695+00:00 -                         never
2   b381a1693c9b4165   1c5f…1d10    -                lab-agent        any     lab          rw   2026-11-18T15:10:06.124367225+00:00 -                         never
3   be55fdb6147a4f79   0d4f…eb4e    -                nightly          mount   <any>        rw   2026-11-18T15:10:06.069303270+00:00 -                         expires 2026-12-18T15:10:06.069199511+00:00 | note: staging box, hand over end of March
4   a026316b216946dc   9422…d04c    -                reader           mount   alice        ro   2026-11-18T15:10:06.032809367+00:00 2026-11-18T15:10:11.311280050+00:00 never
5   18c4bb4091764ad6   3d69…dbe6    -                laptop-alice     mount   <any>        rw   2026-11-18T15:10:05.984742303+00:00 2026-11-18T15:10:11.259186132+00:00 never
6   01fcf6bb65a742c4   49d5…5c7e    -                claude-desktop   any     <any>        rw   2026-11-18T15:10:05.965729039+00:00 -                         never

# 3b) 按视图过滤:只列能开 lab 的 key(纯别名也匹配绑定到真实名的 key),并提示系统级 key 数
$ grovefs apikey --meta-dir $HOME_DIR list --view lab
#   id                 key          owner            label            scope   view         rw   created                   last_used                 expires / revoked / note
1   b381a1693c9b4165   1c5f…1d10    -                lab-agent        any     lab          rw   2026-11-18T15:10:06.124367225+00:00 -                         never
1 bound key(s) for view 'lab' of 6 total
  note: 4 unbound key(s) admit every view too — plain `apikey list` shows them

# 3c) 凭据多了直接检索:`--label/--owner/--note` 大小写不敏感子串,`--scope` 精确到一档入口
$ grovefs apikey --meta-dir $HOME_DIR list --label alice --scope mount
#   id                 key          owner            label            scope   view         rw   created                   last_used                 expires / revoked / note
1   18c4bb4091764ad6   3d69…dbe6    -                laptop-alice     mount   <any>        rw   2026-11-18T15:10:05.984742303+00:00 2026-11-18T15:10:11.259186132+00:00 never
$ grovefs apikey --meta-dir $HOME_DIR list --note staging
#   id                 key          owner            label            scope   view         rw   created                   last_used                 expires / revoked / note
1   be55fdb6147a4f79   0d4f…eb4e    -                nightly          mount   <any>        rw   2026-11-18T15:10:06.069303270+00:00 -                         expires 2026-12-18T15:10:06.069199511+00:00 | note: staging box, hand over end of March

# 3d) 台账就地可改:`update` 只动备注与期限两笔,其余(身份/绑定/审计)一概不碰
$ grovefs apikey --meta-dir $HOME_DIR update --id be55 --note "handed to ops" --ttl never
apikey updated: id='be55fdb6147a4f79' (label 'nightly')
  note:    handed to ops
  expires: never
$ grovefs apikey --meta-dir $HOME_DIR update --id be55 --ttl "3 weeks"     # 时长只认 s/m/h/d 四个单位
error: bad ttl '3 weeks': expected a count and a unit, like 45m, 24h or 7d   # exit=1
$ grovefs apikey --meta-dir $HOME_DIR update --id be55                      # 两个 flag 都不给:拒,而不是空转一次
error: nothing to update: pass --note TEXT and/or --ttl DUR (`--ttl never` removes a deadline)   # exit=1
# 期限由服务端判:过了 expires 的 key 在 list 里标 EXPIRED(行仍列出)、每一次鉴权都被拒;
# 给它一个新的 --ttl 就是唯一恢复路径(同一把 key 重新鉴上);revoked 行拒改——吊销是终态。

# 4) 服务端开门时自报门槛;不开门的默认路径行为与从前逐字节一致
$ grovefs meta-server --meta-dir $HOME_DIR --listen 127.0.0.1:15310 --require-api-key
meta-server listening on 127.0.0.1:15310 (base $HOME_DIR, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: api-key auth REQUIRED (present `mount --api-key`, minted by `grovefs apikey create --for mount|any`); a revoke closes live mounts on their next op
meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition (`grovefs view --meta-dir <dir> create --view <name>`); no empty tree is ever auto-created
$ grovefs data-server --listen 127.0.0.1:15311 --data-dir /data/cluster --require-api-key --meta-dir $HOME_DIR
data-server: api-key auth REQUIRED (present `mount --api-key`, minted by `grovefs apikey create --for mount|any`); a revoke closes live connections on the next op

# 5) 客户端拿各种坏凭据去挂:拒因逐字节的原文回到本地 stderr(退出码 1,不留脏挂载)
$ grovefs mount --view alice -m /mnt/a --manager HOST:PORT --roster-key-file F                      # 不带 key
error: no api key presented: this server requires one (pass `mount --api-key ID:SECRET` or export GROVEFS_API_KEY; mint with `grovefs apikey create --for mount`)
$ grovefs mount --view alice -m /mnt/a --manager HOST:PORT --roster-key-file F --api-key "18c4bb40...:deadbeef"
error: authentication failed: invalid api key secret
$ grovefs mount --view alice -m /mnt/a --manager HOST:PORT --roster-key-file F --api-key "0000000000000000:whatever"
error: authentication failed: unknown api key id
$ grovefs mount --view alice -m /mnt/a --manager HOST:PORT --roster-key-file F --api-key "no-colon-here"
error: malformed api key (expected '<id>:<secret>')
$ grovefs mount --view alice -m /mnt/a --manager HOST:PORT --roster-key-file F --api-key "$MCP_KEY"   # 拿治理 key 来挂
error: authentication failed: this api key is scoped to 'mcp', not 'mount'
#   反方向同样被拒:把 mount key 塞进 MCP initialize 的 apiKey,tools/list 回 -32001,
#   且这条跨入口尝试同样被审计成 scope 拒因。

# 6) 挂载连接与治理调用同表审计(method 分平面、tool 分握手;被拒的也入账)
$ grovefs apikey --meta-dir $HOME_DIR calls --limit 8
last 8 call(s), newest first:
ts                        key_id                             method       tool                   ok   detail
2026-11-18T15:10:11.569517381+00:00 -                                  meta         M_OPEN                 no   view='alice': authentication failed: this api key is scoped to 'mcp', not 'mount'
2026-11-18T15:10:11.535856955+00:00 -                                  meta         M_OPEN                 no   view='alice': malformed api key (expected '<id>:<secret>')
2026-11-18T15:10:11.502511379+00:00 -                                  meta         M_OPEN                 no   view='alice': authentication failed: unknown api key id
2026-11-18T15:10:11.485540205+00:00 -                                  meta         M_OPEN                 no   view='alice': authentication failed: invalid api key secret
2026-11-18T15:10:11.462438861+00:00 -                                  meta         M_OPEN                 no   view='alice': no api key presented: this server requires one (pass `mount --api-key ID:SECRET` or export GROVEFS_API_KEY; mint with `grovefs apikey create --for mount`)
2026-11-18T15:10:11.344410213+00:00 a026316b216946dc                   meta         M_OPEN                 no   view='bob': key bound to view 'alice'
2026-11-18T15:10:11.335343137+00:00 a026316b216946dc                   meta         M_OPEN                 yes  view='bob' uid=1005
2026-11-18T15:10:11.276881451+00:00 18c4bb4091764ad6                   data         OP_OPEN                yes

# 7) 撤销一行输出说清两面契约;历史调用仍保留归属
$ grovefs apikey --meta-dir $HOME_DIR revoke --id 18c4bb4091764ad6
apikey: revoked id='18c4bb4091764ad6' (label 'laptop-alice'); it can no longer authenticate, past calls keep attribution
  a LIVE mount presenting this key is refused on its next op (within the 1s re-check window) and unmounts itself;
  a `grovefs mcp` session in flight keeps its identity until it reconnects.

# 8) 封停活挂载:实测撤销后一次写的遭遇(无需运维介入)
$ printf 'late' > /mnt/a/new.txt
bash: /mnt/a/new.txt: 输入/输出错误        # EIO:后台复验 tick 先落地,daemon 正在自卸载
$ cat /tmp/grovefs-mount--mnt-a.log        # 分离挂载的日志默认落 $TMPDIR,按挂载点命名(`--log-file` 可指定)
manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:15310] data [127.0.0.1:15311] (signature verified, valid for 300s more)
using remote metadata service at 127.0.0.1:15310
using remote data service at 127.0.0.1:15311
grovefs: access refused by the server (authentication failed: this api key has been revoked) — unmounting this view
received termination signal, unmounting cleanly...
$ ls /mnt/a                            # 干净的空目录——不是 "Transport endpoint is not connected"
.  ..
#   errno 取决于写与自卸载谁先到:那趟写正是复验的载体时拿到服务端的拒因、报 权限不够(EACCES),
#   复验先落地则报 输入/输出错误(EIO);两者都不是假成功(套件钉的是 rc≠0)。
#   同期另一个 key 的挂载照旧读写(逐调用方撤销,不像轮换一份共享 token 那样断全部人);
#   拿被撤销的 key 重挂则 fail-closed:"authentication failed: this api key has been revoked"。

# 9) 治理面门的形状:门只卡状态方法面——不带 apiKey 的 initialize 照常应答,随后 tools/list 被拒
$ grovefs mcp --meta-dir $HOME_DIR --require-api-key      # 客户端 initialize 不带 apiKey
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"grovefs"},...}}   # initialize 应答(门只卡状态方法面)
{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"message":"authentication required: present a valid apiKey in the initialize params (or export GROVEFS_MCP_API_KEY for the server)"}}

# 10) 客户端 initialize 携带 "apiKey":"<id>:<secret>"(且 scope 不是 mount)→ 该会话鉴权通过,工具面放行:
[tools/call define_derived_view {"name":"lens_release","base":"team","rules":"hide /photos/private"}]
defined derived view 'lens_release' over base 'team': 1 hide, 0 only, 0 reloc rule(s)
```

九个子命令:`create --label L [--for any|mcp|mount|admin] [--owner ACCOUNT] [--view V] [--ro] [--note TEXT] [--ttl DUR]`(铸造并回显 `<id>:<secret>`,短格式 49 字符;回显只此一次,库里则另存一份 `secret` 能读回的密文副本;`--view`/`--ro` 只对 mount/any scope 有意义,`--owner` 对 admin 必填;`--note` 是随行入库的备注,`--ttl` 由服务端换算成绝对的 `expires_at`(时长单位只认 `s`/`m`/`h`/`d`,拼错直接拒))、`list [--view V] [--label S] [--owner S] [--scope P] [--note S]`(列序 id/key/owner/label/scope/view/rw/created/last_used,最后一列合写 `expires / revoked / note`,过了期限的行标 `EXPIRED`——行仍列出、鉴权已被服务端拒;key 列显示的是入库的头4…尾4 指纹,列表里既无明文也无密文;带 `--view` 时只列能开该视图的 key,纯别名也匹配绑定到真实名的 key,并附一句还有几把系统级 key 不受绑定限制;`--label`/`--owner`/`--note` 大小写不敏感子串,`--scope` 精确到一档入口)、`revoke --id ID`(支持精确 id 或唯一前缀)、`secret --id ID`(把回显过的那条凭据从库里读回:盘上是 `sbx1.<nonce>.<ct>.<mac>` 信封,开它需 env `GROVEFS_STORE_KEY` 或 `<meta-dir>/meta/_control/store.key`;旧行没存过副本、材料换了开不动、与摘要对不上——三种情形各报各的,均不降级为明文;PG 档后端隔离,运行时既不读也不写 `<meta-dir>/meta/_control/store.key`,wrap 只认 env `GROVEFS_STORE_KEY`(全部署同一值);无此 env 即 show-once,`secret`/`rotate` re-wrap 前须先导出同一 env(取证 `test_pg.sh` 第 10 节);经治理口的读落 `apikey.secret` 审计行,本地直读不落账)、`rotate --id ID`(精确 id 或唯一前缀;为活跃 key 的同一 id 重铸 secret 并回显新 key,库里那份副本随之换成新的,旧 secret 下一次握手失效,已建立会话到重连前不受影响,revoked id 拒旋——轮换替换凭据,revoke 封杀凭据;列表里的 key 指纹随之换成新 secret 的头尾)、`set-ro --id ID [--rw|--ro]`(原地翻转活跃 key 的只读标志:默认与 `--ro` 置只读、`--rw` 恢复读写;只动写权限不改存活/鉴权,经服务端建立的已建立挂载 ≤1s 热生效免重连——本机 `--home` 挂载无服务端凭据门,不受切换影响;revoked id 拒翻)、`update --id ID [--note TEXT] [--ttl DUR]`(只改备注与期限这两笔台账,身份/绑定/审计一概不碰:`--note ""` 清空备注、`--ttl never` 撤掉期限;两个 flag 都不给直接被拒,而不是空转一次;**它也是过期 key 的唯一恢复路径**——给一把 `EXPIRED` 的 key 一个新的 `--ttl`,同一把 key 就重新鉴上;revoked id 拒改,吊销是终态)、`calls --limit N`(默认 20,倒序回读审计)、`purge --before DUR [--dry-run]`(删掉早于这个窗口的审计行并报出删了几行,报数时连同“开始删时有多少行”一起报;`--dry-run` 只数不删,这是毁历史之前该先问的那一句)。这张表不会自己长到天边:服务端开着 `--control-listen` 就默认带 90d 窗口,换窗口给 `meta-server --audit-retention 90d`(须 `--control-listen`),把 `never` 说出口才是全部保留;改窗口与 purge 都是治理口上的 SUPERUSER 动词,控制台**审计页**带一块保留窗口面板(设窗口 + 立即清理,dry-run 预览先行,§3.5.2)。无法自定义握手的 MCP 客户端,可由运维方导出 `GROVEFS_MCP_API_KEY='<id>:<secret>'` **预鉴权整个服务进程**(`grovefs mcp` 启动即以该 key 建立身份,客户端 initialize 无须再带);挂载侧对应的环境变量是 `GROVEFS_API_KEY`(不传 `--api-key` 时生效,让密钥不进命令行)。`data-server` 的 key 库路径由 `--meta-dir <元数据根>` 指定,**默认取本节点首个 `--data-dir`**——同机部署无需额外参数,数据盘与元数据根分开部署时必须指对(指到一个没铸造过 key 的目录时 fail-closed,一个也不放)。诚实边界:这把 key 认证的是**入口的调用方**——它让某个调用方能(或不能)发治理写命令、能(或不能)开某棵视图树,并把每次准入归咎到具体 key,但不改变治理语义本身;视图绑定/只读维度由服务端强制;活连接复证是 **op 驱动**的(有流量才查),故撤销的封停边界是“该挂载撤销后的首个服务端往返”——一次完全由内核缓存回答的读不需要往返,因此不会被打断(下一次往返即封);`--token` 与 `--require-api-key` 可同时存在,两者都得过。不开 `--require-api-key` 时,服务行为与不设门完全一致(只是照样落审计)。e2e 见 `apikey` 套件(61 条断言:铸造/列表/盘上无明文但有 `sbx1` 信封与 0600 `store.key`/`secret` 读回逐字节等于 `create` 打印·未知 id 拒·rotate 后跟随新 secret/无 key 拒·错 secret 拒·对 key 放行/调用归属/撤销即失效且行保留/短 id 前缀撤销/env 预鉴权/`list --view` 过滤/默认不设门回归/`set-ro` 原地 ro↔rw 翻转·翻转后仍鉴权/短格式 16+32 hex/`rotate` 前缀轮换保 id·旧 secret 拒·新 secret 鉴·盘上仍无明文·revoked 拒旋/`list --label·--scope·--note` 过滤/`create --note·--ttl` 回显备注与服务端算出的期限·`list` 随行带出两者·key 列是入库的头尾指纹而明文不落盘·指纹本身入库(读取时不反推)·`update` 清空备注与 `--ttl never` 撤期限·两个 flag 都不给即拒·过期行标 `EXPIRED` 且任何门都拒·新 `--ttl` 让同一把 key 重新鉴上·`update` 拒 revoked id)与 `mountkey` 套件(76 条断言:scope 铸造与 typo 拒绝/六类拒因入协议/准入与 env 回退(argv 不泄密)/连接审计到具体 key 与视图/scope 双向隔离/撤销封停活挂载且无脏 endpoint/其他 key 不受波及/token 与 key 双门 AND/数据面独立门/故障转移携带凭据/不设门默认路径无回归/视图绑定 key 跨视图拒挂与审计归属/只读 key 服务端强制写拒/`set-ro` 在同一活挂载 rw→ro 拒写·ro→rw 放行·免重连)。

### 3.5.2 任意机器管同一份元数据:远程治理面(`--control-listen` / `--control-server`)

治理命令(`view create/define/alias/list/rm`、`fork`/`graft`、`export`/`import`、`apikey`、`refs rebuild`、`gc`)必须能读写**元数据存储本身**。SQLite 后端的树是 `<meta-dir>/meta/<view>/<view>.db`,只有持盘主机上的进程够得着;PG 后端虽然任何能连库的机器都能管,但代价是把 `postgres://user:pw@…` 发给每台管理机——一个共享密码,既说不清是谁在改,也没法只撤一个人。

远程治理面把这两件事拆开:`meta-server --control-listen HOST:PORT` 再开一个**只跑治理动词** 的监听,治理命令用 `--control-server HOST:PORT --api-key '<id>:<secret>'` 指过来,由那个本来就持有存储的进程代做真实操作。管理机上没有数据库 URI、不必能访问 `<meta-dir>`,SQLite 与 PG 走同一条路。凭据是**账号密钥**(§3.5.1 的 `--for admin --owner <账号>`):一账号可持多把,逐把铸造、逐把撤销,每次调用落到审计。

启动(持盘主机;治理口与挂载口是两个端口,可分别设防火墙):

```bash
$ grovefs meta-server --meta-dir /srv/gfs --listen 0.0.0.0:50110 --control-listen 0.0.0.0:50111
meta-server listening on 0.0.0.0:50110 (base /srv/gfs, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition (`grovefs view --meta-dir <dir> create --view <name>`); no empty tree is ever auto-created
meta-server: CONTROL plane listening on 0.0.0.0:50111 (admin-scope api keys only; every call is audited as method=control — mint with `grovefs apikey create --for admin --owner <account>` on this host)
```

第一个管理员 key 在持盘主机上铸造(`apikey` 直接读本地库;治理口不给自己铸管理员——否则这道门就白设了):

```bash
$ grovefs apikey --meta-dir /srv/gfs create --label ops-alice --for admin --owner alice
apikey created (a recoverable copy is now stored — `grovefs apikey secret --id <id>` reads it back):
  id:    6e0f9e874f3c4bdc
  owner: alice
  label: ops-alice
  scope: admin
  view:  <any>
  rw:    rw (read-write)
  key:   6e0f9e874f3c4bdc:8516e6eaf85045178490e81d995d92e6

Admin scope also governs a `meta-server --control-listen` from any machine, with
  grovefs view --control-server HOST:PORT --api-key '<id>:<secret>' list
  grovefs apikey --control-server HOST:PORT --api-key '<id>:<secret>' create --label k2 --for mount
```

任意一台管理机(密钥进 env,不进 argv):

```bash
$ export GROVEFS_CONTROL_KEY='6e0f9e874f3c4bdc:8516e6eaf85045178490e81d995d92e6'
$ grovefs view --control-server 10.0.0.5:50111 list
no alias/fork/lens definitions in remote control plane at 10.0.0.5:50111 (backend sqlite) — the 1 base view below each map to their own tree
base view 'alice' -> own tree meta/alice/alice.db (read-write; deletes free a shared object only when no view holds it)
view keys: `grovefs apikey --control-server 10.0.0.5:50111 --api-key <admin-key> list [--view NAME]` (add --view to see only that view's keys)

$ grovefs view --control-server 10.0.0.5:50111 create --view bob
created BASE view 'bob' at /srv/gfs/meta/bob/bob.db (via 10.0.0.5:50111)
  deletes in a base view free the underlying object once no other view references it;
  reshape it with `view define` or publish it under a name with `view alias`.

$ grovefs view --control-server 10.0.0.5:50111 rm --name bob --base
removed base view 'bob': 1 node(s) gone, 0 blob reference(s) dropped, 0 still held by other views; 0 object(s) freed from /srv/gfs/blocks, 0 not found under that data root (they live on another store?), 0 could not be freed (striped keys move through a data-server)

$ grovefs refs --control-server 10.0.0.5:50111 rebuild
refs ledger rebuilt at /srv/gfs/meta/_control/refs.db: 0 holder entries across the surviving views
  run it QUIESCED: a booking committed between the server's read pass and write pass would be overwritten with the pre-booking count
```

审计与本地同一张表:`method` 列写 `control`、`tool` 列写动词、`detail` 带账号;鉴权失败的尝试以空 `key_id` 落行,所以「谁拿错凭据试过」也看得见。

```bash
$ grovefs apikey --control-server 10.0.0.5:50111 calls --limit 4
last 4 call(s), newest first:
ts                        key_id                             method       tool                   ok   detail
2026-11-11T13:35:53.830004726+00:00 6e0f9e874f3c4bdc                   control      info                   yes  account=alice
2026-11-11T13:35:51.145091131+00:00 -                                  control      info                   no   authentication failed: this api key is scoped to 'mount', not 'admin'
2026-11-11T13:35:43.825879139+00:00 6e0f9e874f3c4bdc                   control      apikey.list            yes  account=alice
2026-11-11T13:35:43.820049671+00:00 6e0f9e874f3c4bdc                   control      refs.rebuild           yes  account=alice
```

拒因原文(退出码 1):

```bash
$ grovefs view --control-server 10.0.0.5:50111 list                     # 不带 key
error: --control-server 10.0.0.5:50111 needs an admin account key: pass --api-key '<id>:<secret>' (or export GROVEFS_CONTROL_KEY). The first one is minted ON THE SERVER HOST with `grovefs apikey --meta-dir <server-meta-dir> create --for admin --owner <account>`.
$ grovefs view --control-server 10.0.0.5:50111 --api-key "$MOUNT_KEY" list
error: authentication failed: this api key is scoped to 'mount', not 'admin'
$ grovefs view --control-server 10.0.0.5:50111 --meta-dir /tmp list      # 本地 flag 与远程并用
error: --control-server 10.0.0.5:50111 cannot be combined with --meta-dir/--meta-store: a remote control plane governs the store ITS server owns, so a local path here would describe a different store. Drop the local flags — the account key alone decides what is governed.
$ grovefs gc --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" --data-dir /data/cluster   # 就地扫本机那种形态
error: --control-server 10.0.0.5:50111 audits bytes on the DATA SERVERS, so --data-dir cannot be combined with it — name the roots with --data-servers HOST:PORT instead
```

覆盖范围按动词划分(三档后端一致,见下方“三档后端同一条路”):

| 经治理口(任意机器) | 必须在持盘主机(`--meta-dir` / `--meta-store`) |
| --- | --- |
| `view create`(含 `--manifest` 文本) / `define` / `alias` / `list` / `rm`(删定义、`--base` 删整棵树) | `mount` / `umount`(挂载点在本机) |
| `view fork`(整树复制，含 `--empty` / `--pg-instance`) / `graft`(挑选子集 + 改名/`--dest`) | `gc --data-dir R`(就地扫本机 `blocks/` 的 SQLite 专用形态) |
| `view export` / `import`(分片上下行；本机只有 `--out` 与输入文件) | `du --meta-dir`(本机树文件) |
| `apikey create` / `list` / `rotate` / `revoke` / `set-ro` / `calls` / `update` / `purge` | |
| `refs rebuild` | |
| `gc --data-servers … [--apply]`(服务端读自己的树，字节向 data-server 枚举) | |

每条治理动词在服务端对应一个 op 名——`apikey calls` 审计行的 `tool` 列、网页网关路由表里的名字,都是它:

| CLI | 服务端 op | 说明 |
| --- | --- | --- |
| `view create --view V [--manifest F]` | `view.create` | 建基视图(物理树);PG 多实例档可加 `--pg-instance NAME` 钉住落点 |
| `view define --name lens_D --base B --rules F` | `def.put` | 写一份 lens 定义(同名重写即换形) |
| `view alias --name bias_A --real R` | `def.put` | 写一份别名定义(同名重写即换指) |
| `view fork --name F --base B [--empty] [--pg-instance S]` | `fork.create` | 整树复制建 fork(`--empty` 只建根;`--pg-instance` 指定落点,账本仍记基视图所在实例) |
| `view graft --name F --map PLAN [--src S --dest D] [--skip-existing]` | `fork.graft` | 按计划接枝;**只走 CLI**,网页网关不路由它 |
| `view rm --name N` / `view rm --base V` | `def.remove` / `fork.drop` / `view.rm_base` | 删定义;fork 名另删它自己的树;`--base` 删整棵基树 |
| `view list` | `def.list` + `physical.list` | 读侧:定义与物理树各问一次再合并 |

`def.put` 落库前跑一次命名前缀守卫(`lens_`/`bias_`,与服务端其它写入口同一份 `check_def_name_kind`),落库后 `rt.evict()` 让活挂载丢掉旧形状,在下一次属性 TTL 内(≤2s)看到新形状;`fork.create` 成功后服务端回包直接带着它建的树节点/对象数,`view fork` 随后自己写那一行 `fork <基>` 定义。

语义与边界:

- **同一套守卫**:治理口背后是同一个 `ControlStore`,名字非法、已存在、被别名/透镜/fork 治理等拒因与本地逐字节相同,只是执行进程换了。
- **只认 admin**:`mount`/`mcp`/`any` 三种 scope 的 key 在该端口一律拒(`any` 不会升格成管理员);没有匿名模式,`api_keys.db` 为空时所有人都进不来。
- **撤销一秒内封死**:新连接每次调用现查现鉴,`apikey revoke` 之后下一个动词就回 `this api key has been revoked`;已被钉住的连接按 `KEY_RECHECK`(1 秒)复核,所以一条活会话最多多跑一秒就会收到同一句话并当场结束——这一秒是复用连接换来的全部代价,而那次拒绝照样落审计行。
- **轮换不封号**:`apikey rotate` 只换 secret、不换身份——id/标签/范围/视图绑定/ro/owner/审计历史全保留,旧 secret 在下一次握手失效(已建立的会话到重连前依旧可用,要立刻封杀用 revoke);已撤销的 id 拒绝 rotate。
- **连接可钉住,身份不外租**:帧协议仍是一请求一响应、没有可延长的租约,但治理客户端可以在请求里带 `"pin": true`,服务端于是把这份凭据钉在这条 socket 上,后续请求不再带 key、也不再重新认证——省掉的正是 TCP 建连与认证的那两次查询(`api_keys` 的 SELECT 加 `last_used_at` 的 UPDATE)。回包只在确实可复用时多带一个 `"pinned": true`,这个字段的有无就是能力协商,所以新旧两端可以任意混搭。钉住有界:服务端 512 个请求或静默 300 秒到界即解钉,客户端侧空闲 60 秒主动重开(客户端先收手,所以到界永远不会打断一个正在飞的请求)。**钉住的是凭据,不是身份**——每条 op 的归属与判定仍照请求里带的账号走,同一条连接上可以先后出现三个不同账号,审计一行都不少。`grovefs web` 默认走池化连接,`GROVEFS_GATEWAY_CTL_PIN=0` 让它退回一请求一连接;CLI 本来一个进程只打一次,照旧一请求一连接。密钥只在帧里出现,服务端只比对 SHA-256 摘要。
- **审计台账会自己长大**:挂着控制口的服务端一定带着保留期:不给 `--audit-retention` 就是 **90d**,要“永远保留”得把 `never` 说出口——每次治理调用、每次 MCP 工具调用、每次挂载握手各记一行,一个住在控制台里的部署即使没人读也在攒这张表。`meta-server --audit-retention 90d` 让服务端在后台按窗口的 1/24(夹在 5 分钟..1 小时之间)扫一刀,并且**开机先扫一刀再睡**(带着积压重启时,新窗口当场生效);`grovefs apikey purge --before 90d [--dry-run]` 手动跑同一刀,报数时说清“开始删时有多少行”。改窗口与 purge 都是 SUPERUSER 动词,而控制台**审计页**带一块保留窗口面板:超管能在页面上直接改窗口(`audit.retention.set`,免重启——后台扫描器下一轮就按新窗口收,并当场回报这一刀删了几行),也能一键“立即清理”(`apikey purge`,先 dry-run 预览再动手);面板顶还会把当前保留期直接讲出来,`store.info` 里的 `auditRetention` 就是这句话的数据来源。被这张表记录的普通账号看不到这些控件——能修剪履历的仍只限部署的最高权限,不会让被记录者自己删自己的账。
- **端口即边界**:治理口只对内网网段开,挂载口照旧走 `--listen`;`--control-listen` 绑定失败会让 `meta-server` 启动即失败,不会带病起来。
- **命令形状三档相同,能力面不同**:`fork`/`graft`/`export`/`import`/`gc` 都由持有存储的 `meta-server` 执行,治理口背后是同一个 `ControlStore`,同一个非法名在三档收到的拒因逐字节相同;可哪些动词在这一档跑得通是逐动词不同的——treedb 档跑通 `create`/`fork`/`define`/`alias`/`list`/`rm`/`apikey`/`audit`,而 `graft`、`view export`/`view import`、`gc`、`refs rebuild` 各引原文拒绝:graft 报「no source tree … — a graft copies names out of a LOCAL SQLite view」,export/import 报「view export/import is not implemented for a treedb store — treedb snapshots its own directory (`treedb snapshot`), which is the durable dump of these trees」,gc 报「gc audit is not implemented for a treedb store — it would report every object as garbage, which is worse than refusing」,refs rebuild 报「`refs rebuild` has nothing to do for a treedb store: holder counts are maintained inside the engine, never in a separate ledger」。三档的差别只在**存储分布**(§5.0):SQLite 的树与定义都在 `<meta-dir>` 下;PG 的树与整层控制面都在库里,本地不落第二份;treedb 只有树进引擎,定义、apikey、账号仍在服务端本地 SQLite(`StoreKind::Treedb` 的 `control_uri()` 是 `None`,`control_store_for` 因此回到本地文件)。PG 与 treedb 部署下服务端本来就是唯一能碰存储的进程,管理机连连接串都不需要(也就没有共享数据库密码外流)。
- **dump 只走元数据**:`export` 由服务端渲染到 `<meta-dir>/meta/.xfer/` 暂存区、按**行对齐分片**回传(永不切行),`import` 反向分片推上去再单事务安装;跨机 import 只搬元数据,字节本体要另外搬数据根——CLI 每次都打印这条提醒。
- **e2e**:`forksrv`(43 条,PG 档 fork/graft 经治理口;SQLite 档由 `fork` 套件覆盖)、`xfer`(96 条,export/import 两档 × 本地/远程)、`gcremote`(44 条,gc 两档)三份套件逐条断言「管理机无落盘 + 账本精确 + 跨档一致」;`shard_gov`(17 条,分片离线治理 e2e:两实例环 + PG 控制面 + 视图跨环——`du --meta-server` 对 home 报数、对 peer 拒绝并点名 home〔ADR-0012〕,`gc` 扫描的 `views` 字段自证本实例范围,`refs rebuild` 点名自己的账本,非 home 控制口的 `view rm --base` 拒绝并指路)。
- **缺省不变**:不给 `--control-listen` 的 `meta-server` 与本文其他章节完全一致;治理命令不带 `--control-server` 就仍然直接改本机 / 本 URI 的存储。

e2e 见 `ctlplane` 套件(`view stats` 从控制面答逐视图(kind/family/instance/sessions,`--json` 原样透传,本地 `--meta-dir` 模式点名要 `--control-server`)/启动横幅/首个 admin key 必须在主机铸造/远程 create·define·alias·list·rm·refs·apikey 全套且管理机无落盘/第二个 home 仍为空(证明树只在服务端)/`--for any`·`--for mount` 与垃圾 key 被拒/远程撤销后立即失效/不带 key 与本地 flag 混用两类拒绝/远程删树后守卫仍生效/审计保留期:`apikey purge` 的 dry-run 只数不删、实删报数且报出开始时的行数、`--before never` 与非法时长被拒、非 admin key 被拒、非超管账号直接走 socket 也进不了 `apikey.purge`,`--audit-retention` 的两类拒绝(缺 `--control-listen`、时长读不出)加上 `never` 作为显式全保留被放行、默认 90d 与开机先扫那一刀都写进横幅与 `store.info` 上报的 `auditRetention`/PG 档同套断言);钉住连接的两臂形状见 `web` 套件(默认臂对治理口至少留 1 条活连接、`GROVEFS_GATEWAY_CTL_PIN=0` 臂留 0 条,而两臂对同一个 op 的回答逐字节相同——开关换的是 socket,不是语义);fork/graft 与 export/import 的远程路径分别由 `forksrv`、`xfer` 套件覆盖(两档后端 × 本地/远程)。

### 3.5.3 浏览器里管视图与密钥、给账号划基视图:网页管理台(`grovefs web`)

§3.5.2 让任意一台机器都能治理同一份元数据,但入口仍是终端:动词要记、key 要带、拒因要读。高频的三件事——看视图、发密钥、给同事划一块地方——在浏览器里点更省事;而"这个账号管这一块,包括它派生出的 fork、别名和这块地方的密钥"这种**归属**,一把共享的 admin key 说不清,终端里也没有对应的形状。

管理台补的就是这块,而它**不新增一套治理逻辑**。`grovefs web` 是 `meta-server --control-listen` 前面的一个 HTTP 网关:内嵌单页应用(总览/视图/密钥/账号与授权/审计五页,构建期 `include_str!` 进二进制——页面运行时不碰 CDN、不带 node_modules,离线主机也打得开;前端源码在 `console/`(Vue 3 + TypeScript + Vite),产物提交在 `src/webui/`,故 `cargo build` 仍不需要 node 工具链,改前端才跑 `npm ci && npm run build`,见 `console/README.md`),把浏览器会话变成一个**账号**,把每次点击转成一个治理 op 转发过去。"谁能碰哪棵树"的判定仍然只在服务端 `gates()`/`authorize()` 一处;网关只做**减法**,它不路由的动词(`gc.scan`/`gc.apply`/`refs.rebuild`/`view.rm_base`/`fork.graft`)在浏览器里永远到不了,哪怕服务端本来会允许。账号、授权、口令摘要都存在**服务端**(SQLite 与 treedb 档都在 `<meta-dir>/meta/_control/web_accounts.db`,PG 档是 `grovefs_control.web_accounts`/`web_grants` 两张表;PBKDF2-HMAC-SHA256 21 万轮),登录校验由持有存储的进程做——网关拿不到密码库,这正是它敢只做翻译层的原因。页面形状也跟随部署形状:PG 多实例注册表(§6.2 的 `--meta-store file:` 形态)下,视图页的「新建基视图」表单会给出**目标实例下拉**,清单动态来自 `store.info` 的 `pgInstances`(与启动横幅同一本展开后的注册表),默认「自动」就是 CLI 不传 `--pg-instance` 的最少负载放置;单实例或非 PG 档这一行根本不渲染——那里没有决定可做。总览页在 PG 档另列出**实例账本**（每实例已放置视图数、控制面标记、早于放置表的哈希路由视图数），它与创建下拉、服务端放置器读的是同一份 `view_placement` 表，三处口径不可能互相漂移；SQLite 档的「元数据根」标签在 PG/treedb 档改称「本机锚点（--meta-dir）」并随启动横幅同一句布局文案说明树实际住在哪。

**安装期:第一个管理员只能由持有存储的进程放。** 治理入口若能自己铸管理员,这道门就白设了,所以 bootstrap 挂在 `meta-server` 上而不是 `web` 上:两面 flag 只在账号表**为空**时生效,unit 文件反复读同一个 flag 的重启是幂等的,而换一个 `--admin-user` 会拒绝启动而不是悄悄多塞一个管理员。口令只有 `--admin-password-file`,没有 `--admin-password`——argv 对本机所有进程可见,还会落进 shell history。

```bash
$ grovefs meta-server --meta-dir .webdoc/srv --listen 127.0.0.1:15698 --control-listen 127.0.0.1:15699 \
    --admin-user rootops --admin-password-file ./root.pw
meta-server listening on 127.0.0.1:15698 (base .webdoc/srv, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition (`grovefs view --meta-dir <dir> create --view <name>`); no empty tree is ever auto-created
meta-server: CONTROL plane listening on 127.0.0.1:15699 (admin-scope api keys only; every call is audited as method=control — mint with `grovefs apikey create --for admin --owner <account>` on this host)
meta-server: web accounts — created the first web account 'rootops' (role admin) from the install-time flags — sign in with it, then delegate base views
meta-server: web console sign-ins are verified HERE (`grovefs web --control-server 127.0.0.1:15699`); accounts and their base-view delegation live in meta/_control/web_accounts.db
```

**起网关。** 凭据就是 §3.5.2 那把 `--for admin` 账号密钥,推荐 `--api-key-file`(文件本身 `0600`,systemd 里挂 secret):

```bash
$ grovefs apikey --meta-dir .webdoc/srv create --label web-console --for admin --owner rootops   # 形状见 §3.5.1/§3.5.2
$ grovefs web --control-server 127.0.0.1:15699 --api-key-file ./control.key --listen 127.0.0.1:15687
grovefs web: management console on http://127.0.0.1:15687/
  control plane : 127.0.0.1:15699 (backend sqlite)
  sign-in       : accounts of that server's web store; the first owner comes from its --admin-user flag
  sessions      : 8h idle window, 4 worker thread(s)
```

浏览器打开那个地址即可;远程主机上就用 SSH 隧道(`ssh -L 8787:127.0.0.1:15687 store-host`)或前置反代(§11、`docs/deploy.md`)。

**建号与授权**——账号可以先只建号,`grant add` 才是给它划地方;授权的对象是**基视图**,不是叶子:

```bash
$ grovefs view --control-server 127.0.0.1:15699 create --view main
created BASE view 'main' at .webdoc/srv/meta/main/main.db (via 127.0.0.1:15699)
  deletes in a base view free the underlying object once no other view references it;
  reshape it with `view define` or publish it under a name with `view alias`.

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

$ grovefs web --control-server 127.0.0.1:15699 --api-key-file ./control.key account list
account              role   created                last sign-in           disabled               base views governed
bob                  user   2026-11-17T16:39:25.333958529+00:00 -                      -                      main
rootops              admin  2026-11-17T16:39:24.081640099+00:00 -                      -                      <all: an admin is not bounded by grants>

$ grovefs web --control-server 127.0.0.1:15699 --api-key-file ./control.key grant list
account              base view                perm     granted                by
bob                  main                     manage   2026-11-17T16:39:25.384892614+00:00 rootops
```

其余账号动词:`account passwd` / `account role --role user|admin` / `account disable`(下一次调用即止,可 `account enable` 复原且授权原样还在) / `account rm`(连授权一起删,**但它的 api key 故意留着**——删号不该顺手停掉一个在跑的生产挂载,回显会报有几把待处理) / `grant rm`。口令一律走 `--password-file` 或 `--password-stdin`(`pass generate … | grovefs web account create --account alice --password-stdin`),两者互斥且没有 `--password`。

拒因原文(退出码 1;下面五条分别是口令策略、给不存在的号授权、缺治理口、密钥无效、非 loopback 裸 HTTP):

```bash
$ … account create --account tiny --password-stdin          # 喂入 "abc"
error: password too short: use at least 10 characters
$ … grant add --account ghost --base main
error: no web account 'ghost' — create it first (`grovefs web account create`)
$ grovefs web --listen 127.0.0.1:15687
error: grovefs web needs --control-server HOST:PORT. The console is a gateway in front of `meta-server --control-listen HOST:PORT`: it holds no accounts, views, keys or audit of its own, so there is nothing for it to serve without that address. Try: grovefs web --control-server 127.0.0.1:9502 --api-key-file /etc/grovefs/control.key
$ grovefs web --control-server 127.0.0.1:15699 --api-key 'nope:not-a-key' --listen 127.0.0.1:15687
error: cannot reach the control plane at 127.0.0.1:15699 with this key: authentication failed: unknown api key id The console needs `meta-server --control-listen HOST:PORT` and an `admin`-scope account key (`grovefs apikey create --for admin --owner <account>`), supplied to this process by --api-key / --api-key-file / $GROVEFS_CONTROL_KEY.
$ grovefs web … --listen 0.0.0.0:15690
error: refusing to bind 0.0.0.0:15690 — this console speaks plain HTTP, so a routable address puts every sign-in and every governance call on the wire unencrypted. Either bind 127.0.0.1 and terminate TLS in a reverse proxy (and pass --use-x-forwarded-for so sign-ins are throttled per CLIENT rather than per proxy), or pass --allow-insecure-http if this network is trusted end to end.
```

**登录后能做什么。** 会话是 `gfs_sid` 一个 `HttpOnly; SameSite=Strict` 的 cookie,写操作还要带 `X-GroveFS-CSRF`(登录响应里给),并且 `Origin` 必须等于 `Host`。`bob` 登录拿到的是自己的 reach:

```json
{ "ok": true, "account": "bob", "role": "user", "bases": ["main"], "csrf": "…" }
```

| 页 | admin | user(被授了 `main`) |
| --- | --- | --- |
| 总览 | 八个部署数(后端、当前身份、基视图、定义、账号、在线密钥、挂载会话、打开的树)按**每行 4 个、共两行**网格排列,过期密钥非零时该卡转琥珀色;下方「本部署」事实表给出后端+describe 行、元数据根、服务端角色、命名空间(基视图/定义拆开)、凭据(live/expired 拆开)、账号数、活动量 | 只见自己的 actor/role/bases 与自己治理的基视图数,部署级数字一律不给 |
| 视图 | 全部视图 | `physical.list`/`def.list` 只回自己那棵及它的派生;可建 lens/alias、建/删 fork、看 `view.stats`;选中一棵基视图时,右侧除现有信息外还给出**谱系面板**——它的别名/透镜/fork 与逐层向下的子名字 |
| 密钥 | 全部 key,可铸任意 scope。列含 **key 指纹(头4…尾4)/owner/备注/有效期/铸造者**,可按状态片(all/live/expiring/expired/revoked)、scope、视图与关键字四个维度过滤;每行可开**详情抽屉**,把每个动作的后果写明(轮换只换 secret、吊销是终态、改备注与期限走 `apikey.update`);备注与期限就地可改 | 只见自己的与该视图的;可铸 `--for mount`/`--for mcp` 且**必须绑视图**,可 set-ro、可轮换 secret(rotate,id 与绑定不动)、可改自己 key 的备注与期限、可撤销自己的 |
| 账号与授权 | 建号、改口令、升降角色、停用/删除、加/撤基视图授权;顶部搜索框 + 角色/状态过滤,每行带"N 把 key · M 把 live"计数片(点它跳到密钥页并按该账号过滤) | 表单直接不渲染(它任何时刻都建不了号),页面改成"你的账号 + 改自己的口令" |
| 审计 | 最近调用逐行(`ts/tool/ok/detail`,detail 带 `account=<人>@<ip>`),可按**时间窗、平面、事件类型、成败、关键字**五个维度检索 | 只看得到自己那些行 |

五页共用**一套设计系统**(同一字号阶梯与间距令牌、卡片化的面板与表格、抽屉与可折叠详情行),而不各写各的样式;表格由一份列描述生成(`tableNode(cols, rows, …)`),后续要显示更多字段只需加一列描述,不动渲染器;界面文案全部过词典,中/英一键切换。密钥页把「列表直接显示 key」落实为**显示入库的指纹**:明文只在铸造/轮换的回包里给出,库里同时存一份可逆密文副本——有副本的行多一个 Reveal(读出)动词,没有的旧行只说「从未存过、请 rotate」,这条取舍在页面上写给用户看,而不是让他自己猜。

`bob` 在自己那棵上干活的真实回显(定义 lens、fork 基视图、给自己的视图铸密钥):

```json
{ "ok": true, "result": null }                       // def.put  {name:"team", text:"base main\nhide /secret\n"}
{ "ok": true,                                        // fork.create {base:"main", name:"lab", with_def:true}
  "result": { "blobs": 0, "definition": "fork main\n", "nodes": 1 } }
{ "ok": true,                                        // view.stats {view:"main"}
  "result": { "name": "main", "kind": "base", "base": "main", "tree": true, "forkTree": true,
              "family": ["lab", "team"], "keys": 1, "sessions": 0, "resident": false,
              "definition": null, "stamp": null } }
{ "ok": true, "id": "22e14911182f4d4a", "scope": "mount", "owner": "bob" }   // apikey.create
```

超出自己那块的尝试,回的是服务端的原句(不是网关编的):

```json
{ "ok": false, "error": "account 'bob' is not an administrator, and 'view.create' is not per-view governance: a new base view picks a storage home (PG instance / data root), which is a deployment decision — an admin must run it (or grant you the base view it acts on)" }
{ "ok": false, "error": "account 'bob' is not an administrator, and 'account.list' is not per-view governance: this describes the deployment, not one view — an admin must run it (or grant you the base view it acts on)" }
{ "ok": false, "error": "account 'bob' may mint `--for mount` or `--for mcp` keys, not `--for admin`: those scopes govern the whole deployment, and only an administrator may hand that out" }
{ "ok": false, "error": "'gc.scan' is not available from the console: it stays an operator CLI command, where its dry-run report and confirmations are part of calling it" }
```

撤权不必等会话过期——服务端每请求重读主体,所以 `grant rm` 之后 bob 的**下一次调用**就撞墙,而审计里两边都留得下名字:

```bash
$ grovefs web … grant rm --account bob --base main
bob no longer governs 'main'.

# bob 的会话仍然有效,但下一个动作被服务端拒回:
{ "ok": false, "error": "account 'bob' is not delegated base view 'main' (the name 'main' resolves to it) — an admin grants it with `grant bob main`" }
```

```text   ← 审计页数据源(`apikey.calls`,制表符分隔,新行在前)
2026-11-17T16:39:26.776732901+00:00  grant.remove   true   account=rootops
2026-11-17T16:39:26.692261124+00:00  view.stats     true   account=bob@127.0.0.1
2026-11-17T16:39:26.641644723+00:00  apikey.create  true   account=bob@127.0.0.1
2026-11-17T16:39:26.575385677+00:00  apikey.create  false  account=bob@127.0.0.1 account 'bob' may mint `--for mount` or `--for mcp` keys, not `--for admin`: …
2026-11-17T16:39:26.541581154+00:00  fork.create    true   account=bob@127.0.0.1
```

语义与边界:

- **授权的是基视图,不是叶子**:`grant add --base` 若给的是一个 lens/alias/fork 名,服务端会沿 `resolve_base`(≤ 4 跳)归到它的基视图并**明说**;此后该基树下新长出的 fork、改名、加 lens 都自动在授权范围内,不必逐名追加——这正是"给一块地方"和"给一个名字"的区别。
- **网关只删能力,不增能力**:它手里那把 admin key 的权力大于任何登录账号,因此页面能点到的动词白名单是**一份写死的清单**(逐条在 `src/web.rs::ALLOWED_OPS`,条数随版本涨、不抄进散文;未列出的 op 回 `… is not available from the console`),破坏性/跨租户的五个治理动词与 `login` 根本不过路由;`/api/call` 是精确匹配,`apikey.list/../gc.apply` 这种前缀戏法满不了它。这 42 个名字里就包括治理 lens/fork 的全部写入口——`def.put`(建/改 lens 与别名)、`fork.create`、`def.remove`/`fork.drop`、`view.create`,所以页面上点出来的形状与 CLI 走的是同一条服务端路径;只有 `fork.graft` 留在 CLI(接枝计划是一份文件,不是一个点击)。这两份清单(网关的那份白名单、服务端的 ACL 表)养在两个文件里,所以有一条单测 `every_routed_op_has_an_access_rule` 逐个核对白名单在服务端有规则,另一条 `destructive_ops_are_not_routable` 钉住那几个故意不路由的动词——漂移在 `cargo test --lib` 就被抓住,而不是等到有人点按钮。页面按钮本身也不是另写一份名单:`/api/session` 回包里的 `ops` 就是 `ALLOWED_OPS` 本身,路由表与可用按钮在设计上无法各说各话。
- **身份来自服务端,不来自 cookie**:cookie 只表明"这个浏览器已登录",每个请求仍以对应账号重新鉴权;所以撤销授权、`account disable` 都生效于**下一次调用**,而 `account passwd` 不会踢掉已开的会话(那是网关的会话表;要立刻停人是 `disable`)。
- **防枚举与限速**:"无此账号"与"口令错"回一模一样的文案、一样的状态码,并做了耗时补齐;同一客户端 IP 在 15 分钟内错满 5 次就开始 429(基础 30s,每多错一次翻倍),**即使那次口令是对的**——429 体里带 `retryAfter`。
- **控制存储不是视图**:`meta/` 下的**目录名就是类型**——`_control/` 是控制面(账本/密钥/账号库),`views/` 存派生与别名定义,其余每个目录各是一棵物理视图树(目录内自带同名 `<name>.db`);判据只有**一份**(`meta::list_view_trees`),否则一个管理台账号库就会出现在 `view list` 里变成可挂载的假视图,并把 `refs rebuild`/`gc`/`fork drop` 一路带倒。
- **导出导入是两条专用路由**(`/api/export`、`/api/import`),不是通用 op:它们传的是文件体,同样吃会话 + CSRF。导入一个**新基视图**仍只有 admin 可为(`view.create` 是部署决策),`user` 要导自己管的树得用 `as_fork=<自己的基视图>`。
- **非 loopback 绑地址要显式认错**:裸 HTTP 下 `--listen 0.0.0.0` 会把口令与每一次治理调用明文上网,所以默认拒绝启动;要么前置反代终止 TLS(并加 `--use-x-forwarded-for`,否则限速与审计里的 IP 全是反代的),要么 `--allow-insecure-http` 表明确实信任端到端网络。开了 `--use-x-forwarded-for` 就要确保只有那个反代能连进来——否则头里的客户端地址是调用方自选的。
- **网关自己的并发档是 `--workers`(默认 4)**:它就是**同时在飞的控制台请求数**——一次治理调用会占住它所在的整条线程直到返回,所以这一个数同时封顶了「并发」与「能同时等的浏览器」,多出来的请求在监听队列里排着。它与服务端那侧的 `GROVEFS_META_WORKERS`(默认 8,§1.1 env 表)是**两道独立的闸**——浏览器→网关→治理口,一串请求要依次过两道;调 `--workers` 看的是「多少人同时在点、有没有人在跑慢的部署级动词」,与连接数无关。
- **最后一把锁不会被打掉**:降级或删除**唯一在职的 admin** 会被拒(`'rootops' is the only enabled administrator — create a second admin and verify you can sign in as it before demoting this one`);建第二个 admin 并验证登录之后才能动第一个。
- **feature 开关**:`web` 是 `native` 之上的默认 feature,`cargo build --no-default-features --features remote-only` 的纯客户端二进制不含网关与页面(因此也不带 tiny_http 依赖)。

e2e 见 `web` 套件(201 条断言:安装期 bootstrap 四种 flag 组合与"被拒的启动不开端口"/网关启动前五类拒绝/安全头与匿名不可达/两条错登录回复逐字节相同(防枚举)/CSRF·Origin·白名单逐动词/headless 建号与授权(含 `--password-stdin`、口令策略、`view list` 不含三个控制库、`refs rebuild` 必须成功)/`bob` 的正向能力与越权拒因逐条/经页面路由 `apikey.rotate` 轮换自己 key 的 secret(id 不变、新明文只在回包里与属主可开的密文副本里、库中两个明文都搜不到)与别人的 key 拒旋/经页面路由 `apikey.secret` 读回属主自己的副本(与 rotate 回包逐字节相同、读回不往盘上写明文、跨账号以 `belongs to` 拒)/`store.info` 带出 `pgInstances` 键(SQLite 档为 null、多实例档为实例名清单——放置下拉的服务端契约)/路由白名单**计数断言**(网关路由的 op 数与 `src/web.rs` 的白名单逐一对上、`apikey.update` 与 `apikey.secret` 在内——服务端 ACL 与控制台路由脱节(多一个 op 没人接)会在这里红,而不是变成浏览器里一个坏按钮)/密钥页的台账:备注与**服务端算出的**期限随回包给出、铸造者入库,列表只给头尾指纹且服务端存的指纹等于创建时那次明文打印的头4尾4(任何列表都不含明文)/过期由服务端判定并随行返回、新的 ttl 是恢复路径、拼错的 ttl 被拒、跨账号改台账被拒、`update` 拒绝 revoked 行/撤权与 disable 的下一次调用即失效/审计归属 `account=bob@ip` 且不串看别人的行/export→import 三态/最后一把 admin 三态保护与第二 admin 解锁/第 6 次登录 429 与 `retryAfter`/重启 bootstrap 幂等与换名拒绝/下发 bundle 实含跨页跳转串（key↔视图、审计↔实体）两档词典);账号与授权的服务端存储两档(含 PG)由 `cargo test --lib` 的 `webauth`/`meta` 单测覆盖。

## 4. 生产拓扑:中心存储 + 多客户机 LAN 挂载

真实场景:数据放中心集群,多台客户机经 LAN 挂载,同一用户跨机器看到**同一份权威视图**。
这需要拆开两个服务:

```bash
# ===== 中心节点 =====
# 数据服务:把物理对象存到本节点的硬盘目录
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --advertise-addr 10.0.0.5:50100 --member-id 0 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key

# 元数据服务:托管每用户权威视图(多客户机共享同一棵,不再各存各的副本)
# 引导服务 manager + 元数据服务：拓扑在服务端声明一次、签名分发，客户机只指 manager 一个地址
$Y --home /srv/mgr manager define --meta 10.0.0.5:50110 --data 10.0.0.5:50100
$Y --home /srv/mgr manager serve --listen 0.0.0.0:50055 &
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --advertise-addr 10.0.0.5:50110 --register-with 10.0.0.5:50055 --join-key-file /srv/mgr/manager/join.key
#   --meta-dir 就是元数据根:视图库在其 meta/ 下。视图名必须显式创建——先建树再挂:
$Y view --meta-dir /data/cluster create --view alice
#   (不建就挂会被 M_OPEN 拒:view 'alice' does not exist on this meta-server …)

# ===== 每台客户机(远程挂载不需要 --home,本地什么都不落) =====
$Y mount --view alice \
     --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- `--manager HOST:PORT` + `--roster-key-file F`:客户机唯一的坐标来源——解析出的 data 列表让文件 IO 走网络到 data-server(不碰客户机本地盘),meta 列表让视图树由中心 meta-server 提供(**多台客户机挂同一用户 = 共享同一棵权威树**)。手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除。
- roster 解析出的 meta 列表可为故障转移列表、data 列表可为条带成员全集——这套拓扑由 `manager define` 在服务端声明一次,不再每台客户机各抄一份(§4.2)。
- 客户机本地**不留视图副本、也不落盘**：远程挂载**不需要 `--home`**（传了也不写任何东西）——权威数据在 meta-server，字节在 data-server，访问控制全部发生在服务端 `M_OPEN`/逐 op,客户端不查本地库。

> **视图名不存在时直接拒绝——这是唯一行为,没有开关。**
>
> **规则**:名字必须已经存在——一棵物理树,或一条治理定义(派生/别名/fork)——否则 `M_OPEN` 直接拒绝,且**什么都不写**。拒因走**带 payload 的 `E_DB`**(不是空包),所以客户端打印的是原因而不是裸 `Input/output error`,服务端日志里也有同一句(实测原文,SQLite):
>
> ```text
> meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition …; no empty tree is ever auto-created
> $ grovefs mount --view typo1 --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/t
> error: view 'typo1' does not exist on this meta-server (sqlite): no tree and no definition —
>   views are created explicitly, so unknown names are refused instead of becoming an empty tree;
>   create it first: `grovefs view --meta-dir /data/cluster create --view typo1` …
> meta: M_OPEN view='typo1' refused: …                          # 服务端日志
> $ ls /data/cluster/meta | grep typo1                          # 空:没有 typo1.db,也没有 -wal/-shm
> ```
>
> **没有任何开关**:未知视图名一律拒绝,没有任何参数或环境变量能改变这条规则。
>
> 开了 `--require-api-key` 时这条拒绝同时进审计(`grovefs apikey calls`):`… M_OPEN view='typo1' refused: …`。已存在的基视图、派生视图、纯别名、fork 照挂;PG 后端探的是 PG schema 本身(`information_schema.schemata`),所以拒绝时**不会建 schema**。
>
> **建新视图一律先建后挂**:SQLite `grovefs view --meta-dir <meta-dir> create --view <name>`(或 `view import` 播种一棵树);PG `grovefs view --meta-store postgres://… --meta-dir <meta-dir> create --view <name>` 显式建 schema(或从 `pg_dump` 恢复)。
>
> **正交的另一把锁是把 key 绑到视图**：`apikey create --view team` 的 key 去挂别的名字，在**绑定检查**处就被拒（比存在性检查更早），实测 `permission denied: this api key is bound to view 'team', not 'ghost3'`，同样不建树。分工：存在性检查管「这个名字在不在」，绑定 key 管「这个调用方能开哪一棵」。
>
> 清理误建的空树（先 `umount` 所有该名字的挂载）：裸基视图（无定义的物理树）用 `grovefs view --meta-dir D rm --name <base> --base` 一条命令删——它删 `meta/<base>/<base>.db`(+WAL/SHM)、`refs rebuild` 重算账本、并回收无其他视图持有的字节（§3.4.3）。手工等价路径：`rm -f meta/<name>/<name>.db meta/<name>/<name>.db-wal meta/<name>/<name>.db-shm` 后 `grovefs refs --meta-dir D rebuild`；PG 后端是**同一条命令**加 `--meta-store`（`view --meta-store postgres://… rm --name <base> --base`）——销账（逐 key 减 `grovefs_refs.holders`）与 `DROP SCHEMA … CASCADE` 在同一事务里完成，提交后按删除前读到的 `data_ref` 回收字节（§15.8）。绕过 CLI 手工 `DROP SCHEMA` 不算删除：ref 清单随 schema 一起消失，账本里的行从此没人能回收（`refs --meta-store postgres://… rebuild` 只会把多计的行删掉，字节已经定位不到了）。

### 4.1 多机共享到底需要 PG 吗？——上手选型

> **直接回答：不需要。** 多机 LAN 共享一棵树的能力来自「同一个 `meta-server` + 同一个 `--view`」，与后端存的是 SQLite 还是 PG **无关**。默认 embedded SQLite(`rusqlite bundled` 编译进二进制、零外部依赖)已经足够支撑多客户端挂载、写串行化、实时失效推送。PG 只是 meta-server 的**可选后端**,纯服务端配置(`--meta-store postgres://…` 在 meta-server 启动时给,客户端无此选项、不感知)。两者是**二选一**的替代关系、不叠加:同一棵权威树只落在其中一种后端上——用 SQLite 就不需要装 PG;换 PG 后视图树只进 PG schema,服务端不再创建/读写任何 `<meta-dir>/meta/<view>/<view>.db`(留在目录里的是换库前的旧副本);控制面同样跟随后端——`grovefs view`/`apikey`/`mcp`/`data-server` 也接 `--meta-store postgres://…`(或 env `GROVEFS_META_STORE`),key 与审计进 `grovefs_control.api_keys`/`mcp_calls`、视图定义进 `grovefs_control.view_defs`,PG 部署下本地不落任何控制面文件(`control` 套件实证)。仅当你想把权威树的持久化/HA/运维**交给成熟数据库**时才上 PG。

| 拓扑 | 后端 | 适用场景 | 命令 |
| --- | --- | --- | --- |
| 一台存储机(自用开发机) | SQLite (embedded) | 开发、测试、单用户 | 本机起 `data-server` + `meta-server`,再 `mount --manager 127.0.0.1:50055 --roster-key-file ~/roster.key`(§15.1) |
| **中心节点 + 多客户端 LAN** | **SQLite (默认)** | **小/中型团队共享、零外部服务依赖** | `meta-server --listen 0.0.0.0:50110` + 客户端 `mount --manager MGR:50055 --roster-key-file F --view alice` |
| 中心 + 多客户端 LAN | SQLite + HA (`--role`+`--peer`+`--witness`) | 单 meta-server 挂后自动 failover、双写防护 | 加 `--role primary --peer …` 等 |
| 中心 + 多客户端 LAN | **PostgreSQL** (`--meta-store postgres://…`) | 想把 HA/备份/PITR/百万节点索引调优**交给 PG**,且已有 PG 运维能力 | `meta-server --meta-store postgres://user:pw@host:5432/db`(不能同时加 `--peer`/`--witness`) |

> **常见误解纠正**：
> - 「PG 是客户端跟服务端都要装」→ 错,**只在服务端**(meta-server 进程连 PG),客户端只装 `grovefs` 二进制、只说 GroveFS 的 TCP 帧协议。
> - 「上了 PG 写并发会更高」→ **部分对**：默认 SQLite 仍单写者；但 `--meta-store postgres://…` 会把写改为 SERIALIZABLE 写连 接池（至多 8 连接，HopsFS 路线），不相交行上的并发写并行提交、冲突由 SSI 透明重试（`pg_ssi`/`pg_parallel` 套件实测）。并行仅限单 个 PG  集群内，不跨集群分区元数据权威；连接数封顶时的横向扩容见 §6.2 的「实例注册表 + 视图放置」（不同视图落不同实例，容量线性增长）。
> - 「共享一棵树必须先有 PG」→ 错,默认 SQLite 就支持,`metasrv`/`freshness`/`locks` 三个套件全部纯 SQLite。

### 跨客户端一致性:两种模式

| 模式 | 命令 | 行为 |
|------|------|------|
| **实时失效推送(默认,推荐)** | 远程挂载(经 manager 解析出 meta 坐标)默认启用 | 一客户端写成功后,meta-server 经事件总线向同用户其它订阅者广播失效(`inval_entry`+`inval_inode`),对端下次访问**即时可见**,无需轮询。 |
| **`--no-cache` 强一致兜底** | 加 `--no-cache` | 关闭内核属性/dentry 缓存并 `FOPEN_DIRECT_IO` 直读,写立即可见。代价:零客户端缓存,元数据/数据往返更多。适合对新鲜度要求极端严苛的场景。 |

> **默认即新鲜**:非 `--no-cache` 的推送失效模型已保证「A 写成功 → B 下次访问即时可见」,无需轮询、无需 `--no-cache`。这由 `.build-bin/test_freshness.sh` 端到端证明(顺序追加 100 行、截断、反向读三类场景均在 <500ms 内对端可见)。`--no-cache` **不是**保新鲜的唯一通道,只是在 writeback 脏页 flush 与远端失效交错的极端竞争窗口下,选择完全旁路内核缓存的更保守兜底。

> **分布式 advisory 锁**:`flock` / `fcntl F_SETLK/F_GETLK` 经 meta-server 的 `locks` 表(SQLite)集中仲裁,**跨进程、跨机生效**;主备切换后锁状态随快照复制存活。锁的回收有两条路径:①**持锁进程崩溃**——内核关闭其 fd 触发 FUSE `release`(携带匹配的 `lock_owner`),锁行被**即时删除**,远小于 lease;②**mount daemon 整机崩溃**——无 `release` 也无续约,锁在**一个短 lease(默认 15s)内**过期被扫。存活持有者由 mount daemon 的**续约心跳**(每 lease/3 bump `expires_at`)持续续期,**永不超时**。非合作应用(cp/dd)仍不阻塞,与 NFS/SMB advisory 语义一致。由 `.build-bin/test_locks.sh`(段 4 崩溃即时回收 / 段 4b 续约跨过 lease)证明。**伸缩性边界**:等锁(F_SETLK 带阻塞 / `flock -w`)在挂载进程里同步轮询(100ms 一次,上限 10 分钟),会占住一个 FUSE worker 线程;默认 `--threads 4` 下同一挂载点若同时有 ~4 个进程在等锁,该挂载的其他请求会排队——等锁多的场景请调大 `--threads`,事件驱动唤醒在演进计划里。

#### 4.1.1 两档的硬指标：写并行只是最容易被看见的一条

| 指标 | SQLite（默认） | PostgreSQL |
| --- | --- | --- |
| 写模型 | 单写者（`BEGIN IMMEDIATE` 互斥）；读走 WAL 可并行 | 每视图 8 条 SERIALIZABLE 写连接 + 4 条只读连接，不相交行并行提交，冲突由 SSI 透明重试 |
| 写吞吐（本仓库实测） | **767–1,109 ops/s**（N=1 1,109 / N=4 811 / N=8 767；并 发写仍单写者串行，也随挂载数略降） | 单视图平台值 **~4.6k–5.2k ops/s**（N=4 峰值 5,235；N≥8 因 SSI 重试略降；写语句缓存后 N=1/4/8 为 3,048–3,118 / 4,784–5,202 / 4,518–4,680，§6.2） |
| 单事务上限 | 无硬闸门（只受内存/磁盘约束） | 无硬闸门 |
| 可用性 | 原生 HA：`--role primary/standby` + `--peer` + `--witness`，快照转发；单写者，切换有窗口 | 交给 PG 自身（流复制 / PITR），GroveFS 不管 |
| 视图规模 | 每视图一个 `meta/<view>/<view>.db` + 一个引擎实例，约 10 + (读池−1)×~1.3 个 fd/视图（服务端默认**暖 1 条**读连接、突发按需保留至 8 条，`GROVEFS_SQLITE_READ_POOL` 抬的是暖地板），65536 下约四千视图 | 每视图默认 12 条连接（暖地板 8 写 + 4 读）；地板/上限分开后（`--pg-write-pool`/`--pg-read-pool` + 各自 `-max`，`view pool` 可按视图覆盖）空闲视图只占地板，`--pg-pool-idle-secs` 收回连接、`--engine-idle-secs` 驱逐整台引擎，规划按「活跃视图数 × (写地板+读地板) + 保留的突发」计 |

结论很清楚：**SQLite 与 PG 的差距是单写者模型本身（同一时刻只有一个写事务），实测约 4–6 倍**。

> 账本与主库**同耐久档**：跨视图账本 `refs.db` 是 `ATTACH` 进视图库的，而切换 `journal_mode=WAL` 会把**被附加库自己的** `synchronous` 重置回 `FULL`——若不处理，每次命名操作都会在 `refs.db-wal` 上多付一次 17ms 级 fsync。`attach_refs_ledger` 因此把视图库的 `synchronous` 镜像到账本库；这条不变量由单元测试 `refs_ledger_mirrors_the_view_synchronous_mode` 钉住。

远端挂载（`meta-server`）下，`M_CREATE` / `M_SYMLINK` 把刚提交的那一行内联进回包（`MetaProvider::create_node_with_attr`；本地引擎走默认实现，只是多读一行、不多走一个往返），客户端直接填 FUSE 回复，一次 create 只付内核 `LOOKUP` + `M_CREATE` 两个往返：同一远端挂载点 1500 次顺序 create，`--stats` 的 `remeta.rpc` 每 create **2.003**、**0.360–0.407ms/op**。属性就来自刚写入的那一行本身，mode/uid/gid/nlink/链接目标由 `create_and_symlink_replies_carry_the_row_in_one_round_trip` 与 `.build-bin/probe_create_attr.sh` 钉住；老服务端回包不带行时客户端自动回落一次 `M_GETATTR`——省不掉的那一次往返是正确性代价，不是版本开关。

#### 4.1.2 能取代的是功能面，取代不了的是形态

**功能面上 SQLite 是超集**：20 项治理能力（见 §10.1 矩阵）里 SQLite 全部可用——`fork`/`graft`、`export`/`import --as-fork`、`refs rebuild`、`rm --base`、远程 `gc`、`du`、`apikey`+审计，连**原生 HA 也只有 SQLite 有**（PG 拒绝）。PG 那一列只剩两处 REFUSED，都是形态差别而不是功能缺口：就地扫本机 `blocks/` 的 `gc --data-dir`、原生主备快照转发。目录零拷贝入库 `grovefs import` 三档都吃——节点写进该档的树，字节始终硬链进执行机自己的 `--data-dir/blocks/`。替代做法逐条写在 §15.9。

**取代不了的是这四条**（都在“形态”而非“功能”上）：

| 维度 | SQLite 的真实状态 | PG 的形态差别 |
| --- | --- | --- |
| 可用性归存储层 | 主备 + witness + 快照转发：单写者、切换有窗口、依赖两个外部进程与网络 | 副本与恢复交给 PG 自身（流复制 / PITR），GroveFS 不管 |
| 视图规模 | 一视图一文件一引擎，fd/内存线性涨，没有“驱逐”之外的招 | 一视图一个连接池，两根杠杆：`--engine-idle-secs` 驱逐整台引擎、`--pg-*-pool[-max]` 把常驻部分从“池上限”压到“暖地板”（§6.2）；上限是 PG 的 `max_connections`，不是本机 fd |
| 多机共享写 | 一个 `--meta-dir` 只能有一个写者（文件锁）；把 `.db` 放共享文件系统不成立 | 不相交行上的写并行提交（SSI 透明重试）；仍是单个 `meta-server` 服务一个集群 |
| 元数据独立扩容 | 元数据绑死在 meta-server 那台机器的盘上 | 元数据落在独立 DB 主机，与字节（data-server/对象存储）解耦 |

#### 4.1.3 后端独有 / 半独有命令

“独有”指只有一档能跑；“半独有”指两档同名但落点或形态不同。细节与拒绝原文见 §15.9。

| 命令 | SQLite | PG | 说明 |
| --- | --- | --- | --- |
| `grovefs import --view V --source DIR` | 可用 | 可用 | 三档都吃：节点进该档的树（本地 `meta/<V>/<V>.db`／PG 的 `grovefs_v_<hex>` schema／treedb 引擎里放置到的那个实例），字节始终硬链进**执行机**的 `--data-dir/blocks/`，所以它和 `view export/import` 一样必须在存字节的那台机器上跑 |
| `gc --meta-dir D --data-dir R [--apply]` | 可用 | 拒绝 | 离线扫孤儿要同时看见库与对象目录；远程部署改用 `gc --control-server … --data-servers …` |
| `meta-server --role primary/standby --peer … [--witness …]` | 可用 | 拒绝 | 原生 HA 是 SQLite 专有：PG 用流复制 / PITR，treedb 档撞同一道闸门（§15.9） |
| `view define / alias / list` | 定义落基视图目录 `meta/<基>/*.layout`(nested 默认;flat 则顶层 `meta/views/*.layout`) | 定义落 `grovefs_control.view_defs` | 两档各落自己的控制面存储，同一条纪律 |
| `apikey … / calls` | `meta/_control/api_keys.db` | `grovefs_control` | 能力两档都 OK，只是落点不同 |
| `refs rebuild` / `rm --base` / `du` | `--meta-dir` | `--meta-store postgres://…` | 同名不同壳；`du` 对不存在的视图名两档回同一句 `no tree for view …` |

表里的“两档”指的是能力对齐矩阵实测的 SQLite 与 PG 两列（§10.1）；实验性的 treedb 档接在同一套治理命令后面，`--meta-store treedb://…` 就是把寻址旋钮换成引擎坐标，但落点是**混合**的：树进引擎，而本表 SQLite 列写的定义与 `_control/` 落点原样适用（逐档分布见 §5.0）。该档的能力面由 `treedb` 形状自检与 `treedbmatrix` 断言矩阵重放门控（§10）。

#### 4.1.4 怎么选：两条线，不要按“功能有没有”选

- **单中心 + 活跃视图几百 + 元数据几 GB 内** → **SQLite**（默认）。最省事、事务最大、单二进制；主备 HA 按需加。
- **要 8 路并行写 / 把备份与 PITR 交给数据库 / 已有 PG 运维** → **PostgreSQL**。连接墙已由 `--engine-idle-secs` 驱逐消解，写并行是它相对 SQLite 的唯一硬优势（~4.6k vs ~0.8–1.1k，§4.1.1）。

```
你的部署形态？
├─ 一台存储机 / 单中心，活跃视图 < 千级，能接受主备切换 ──► SQLite（默认）
└─ 要多写并行，或想把 HA / PITR 外包给数据库 ───────────► PostgreSQL
```

### 4.2 挂载引导:manager —— 坐标在服务端声明一次,客户端只指一个地址

`mount` 要从 manager 解析出两个集群坐标:一个元数据服务(可含**有序故障转移列表**)与一个数据服务(可含**分条成员全集**)。后者不是候选池——条带对象钉死在它的 member-id 集合上,少一个地址的对象读不出来。所以这两个坐标是 **provisioning 事实**:由 operator 定,不由运行时涌现。既然是常量,就没必要在每台客户机上抄一遍:`manager` 把它们在服务端声明一次、签名分发,客户机 `mount --manager` 只指 manager 一个地址、由它解析出那对坐标——手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除。

manager 是**引导服务,绝不在 IO 路径上**:一次挂载查一次、解析出两个地址列表后就与 meta-/data-server 直连,此后不再联系 manager。

```bash
# ===== ① 服务端:声明拓扑,再起 daemon =====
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

# ===== ② 节点侧:起服务时向 manager 注册(注册不是起服务的前提) =====
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --member-id 0 \
     --register-with 10.0.0.9:50055 --advertise-addr 10.0.0.5:50100 \
     --join-key-file /etc/grovefs/join.key --deployment prod
manager: registered data 10.0.0.5:50100 of deployment 'prod', member-id 0 — live 90s
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 \
     --register-with 10.0.0.9:50055 --advertise-addr 10.0.0.5:50110 \
     --join-key-file /etc/grovefs/join.key --deployment prod

# ===== ③ 每台客户机:只指 manager =====
$Y mount --view alice --manager 10.0.0.9:50055 --deployment prod \
     --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
manager 10.0.0.9:50055: deployment 'prod' epoch 1 resolved meta [10.0.0.5:50110] data [10.0.0.5:50100,10.0.0.6:50100] (signature verified, valid for 300s more)
using remote metadata service at 10.0.0.5:50110
using sharded remote data service across 2 servers (stripe 16777216 bytes): 10.0.0.5:50100,10.0.0.6:50100
mounting view 'alice' at /mnt/alice (fully remote: no local store)
```

读回这份拓扑不用挂载,直接用运维凭据:

```bash
$Y manager status --server 10.0.0.9:50055 --deployment prod --join-key-file /etc/grovefs/join.key
```

输出的 JSON 里每个**声明过的**地址带 `registered` / `seen_secs_ago`（上一次心跳距今）/ `member_for_secs`（这个地址加入集群多久）/ `live_secs_left` / `member_id`——这是诊断视图,不是路由输入。

**四条要记住的语义**

- **roster 是「声明过的那一套」,永远不是「此刻活着的那一组」**。心跳只影响两件事:`status` 上的一列,和 `manager serve --require-registered` 是否整刀拒掉这次 lookup(它是**预检门,不是滤镜**——开了之后 roster 仍是全声明集,因为交付半个条带成员集就等于交付一个读不出自己数据的客户端)。`--require-registered` 默认关:适合「半起的集群应该让挂载大声失败,而不是让它自己去超时发现缺口」。
- **两把 key 各答一个问题**。`--join-key-file`(64 hex,`0600`)授权**注册**,只有 meta-/data-server 持有,客户端永不持有;`--roster-key-file` 签**应答**,manager 用来签、客户端用来验。**注册不是准入**:节点连不上 manager 时照常起服务,退避重连(按状态变化而不是按次打日志)。
- **未声明的地址进不来**。一条注册只有在「该 role + 该 deployment 下已被 `define` 声明」的地址上才被接受,所以 join key 泄露也**无法把客户端引到攻击者的机器**——实测拒因逐字:`manager: registration with 10.0.0.9:50055 failed (data address 10.0.0.7:50100 is not declared for deployment 'prod'; a registration can never ADD an address to a roster — correct --advertise-addr or declare it (declared for this role: [10.0.0.5:50100, 10.0.0.6:50100])); the node serves regardless, retrying (next note only on a change)`。
- **验不过就拒挂(fail-closed)**。`mount --manager` 缺 `--roster-key-file`、签名不符、roster 过期、版本不认识,一律退出非零且不落挂载点;不会「先挂上再警告」。`--manager` 是 `mount` **唯一**的坐标来源:手敲的 `--meta-server`/`--data-servers` 已整体移除(不存在「两者互斥」,因为只剩一条路),roster 解析出的两个地址列表直接喂进后端构造那一条路径——这是**替代**,不是叠加。

**故障边界**:杀掉 manager,已有挂载读写照旧(数据面从不经它);受影响的是**新挂载**,它们会 fail-closed。声明存在 `<state-dir>/manager/deployments.json`,`serve` 每次请求前 stat 一次 mtime、变了才重读,所以 `define` 是一条独立的短命令(无需 daemon 侧凭据、无需重启),manager 重启也无需重新 define。**拓扑代价**:多一个需被「所有节点 + 所有客户端」可达的监听端口(与 meta/data 面分端口,跨机要单独放行),流量量级是每节点每 ~30s 一问一答 + 每次挂载一问一答;延迟代价 = 每次挂载 +1 次 TCP 往返 + 一次本地 HMAC-SHA256 验签,IO 路径增量 0。

HMAC 是对称的——能验签的客户端也能签,这条强度上限、被 DAC 削掉的部分、以及全部否决项与残余风险见 [`docs/adr/0001-manager.md`](docs/adr/0001-manager.md);端到端断言见 `.build-bin/test_manager.sh`(§0–§10)。

---

## 5. 如何处理数据(重点)

### 5.0 视图元数据解剖(一屏速查)

一个存储根(`<meta-dir>` 或本地 `--home`)里到底存了什么、挂一个名字时怎么被解析:

```text
<meta-dir>/
├─ blocks/<2hex>/<key>      内容字节,一文件一对象(key=UUID,按哈希扇出 256 桶)
└─ meta/
   ├─ <view>/                每个物理视图一棵权威树,自成一个目录
   │  ├─ <view>.db           (SQLite WAL;-wal/-shm 同目录,随 checkpoint 出没)
   │  ├─ <fork>/<fork>.db    v3 nested 默认:该基视图的新 fork 子树落在基目录内(flat 则在顶层 <fork>/<fork>.db)
   │  └─ <名>.layout         v3 nested 默认:派生/别名/fork 定义落在基目录内(派生=lens_<名>.layout、别名=bias_<名>.layout，名字自己声明种类;fork 无前缀;flat 则在顶层 views/*.layout)
   │     node(id INTEGER PRIMARY KEY, ino, parent_id, name, is_dir, data_ref,
   │          link_target, mode, uid, gid, mtime, atime, ctime,
   │          UNIQUE(parent_id, name))   ← 树的全部:名字、类型、指向 blocks 的 key、POSIX 属性
   │     ctrl               (k,v) 键值表:今天只有 HA 的 epoch(0/缺行=没启用 HA)
   │     locks              POSIX/BSD 锁表(租约到期自动回收,release 是持有者终止信号)
   ├─ _control/              控制面:不是树(目录名是保留视图名,永不被当树枚举)
   │  ├─ refs.db             跨视图共享对象持有者账本(GC 判「最后一个名字」的唯一依据)
   │  ├─ api_keys.db         API key 的 SHA-256 摘要 + secret 的可逆密文副本 + 调用审计(SQLite 后端的控制面;PG 后端进 grovefs_control)
   │  └─ store.key           开 api_keys.db 那份密文副本的密钥(0600,首次使用时原子创建)
   └─ views/*.layout        仅 flat 布局填充:派生/别名/fork 定义(派生=`base <B>` 行+规则行;别名=单行 `alias <R>`;fork=单行 `fork <B>`(三种行可写在文件任意位置,注释/空行跳过));nested 默认下这些定义改落在各自基目录内,此目录通常为空,读取一律扫描整个 meta/
```

- **逐字段释义**:`node` 的 13 个字段(含 `ino` 与 `id` 的分工、`mode` 只存权限位、时间是秒)、`ctrl.epoch`、`locks` 的 9 个字段(租约与 `sid` 续约)、`refs.holders` 的计数口径、以及 4 个索引各自支撑的读路径,见完整手册 `docs/docs.md` §8.1.1(含真实 `sqlite3` 查询回显);本节只给一屏速查。
- **名字解析链**:`mount --view X` → `M_OPEN(X)` → 服务端**扫描整个 `meta/`** 命中 X 的定义(nested 在基目录 `meta/<基>/bias_A.layout`/`meta/<基>/lens_D.layout`,fork 在自家树目录 `meta/<基>/X/X.layout`,flat 在 `meta/views/X.layout`):
  含 `base <B>` 行(派生) → 打开物理树 `meta/<B>/<B>.db`,把规则行套成 `LayoutMeta` 透镜,只读挂载;
  含 `alias <R>` 行 → 不套规则,名字直接落到真实树 `meta/<R>/<R>.db`,全树可写、真实名拒挂;
  含 `fork <B>` 行 → 直接打开它自己的独立树(nested `meta/<B>/X/X.db`、flat `meta/X/X.db`);
  无定义 → X 就是物理视图,直开 `meta/X/X.db`。客户端本地不需要任何规则文件。
- **同一棵树的三档后端**（逐档说清，这一处最容易写错）：
  - **SQLite（默认）**——`meta-server --meta-dir D`。树、定义、apikey、网页账号与授权、调用审计、跨视图账本**全部**在 `D/meta/` 下：每视图一棵 `D/meta/<view>/<view>.db`，定义是 `D/meta/<基>/*.layout`（nested 默认；flat 则 `D/meta/views/*.layout`），控制面三库在 `D/meta/_control/`。服务端横幅的那一句就是这一档：`one db file per view under <base>/meta/`。
  - **PostgreSQL**——`meta-server --meta-store <spec>`，`<spec>` 可以是一条 `postgres://…` URI、一个逗号列表 `uri,uri,…`（自动命名 `pg1..pgN`）或一份 `file:/abs/instances.conf` 实例注册表（每行 `名字 = postgres://…`，或字段行 `名字 | 主机[:端口] | 账号 | 口令 | 库名`，首条即控制面）。树每视图一个 schema `grovefs_v_<hex(view)>`，多实例时落在**恰好一个**实例上（放置表 `grovefs_control.view_placement`，存实例名不存 URI；`view fork --pg-instance S` 可把 fork 的树钉到另一个实例，而它的账本持有仍记在基视图所在实例，放置行的可空列 `ledger_instance` 指回那里）；控制面**整层**——视图定义与别名、fork 定义、apikey（`api_keys`）、调用审计（`mcp_calls`）、网页账号与授权（`web_accounts`/`web_grants`）——全在同一个 schema 里，**固定在注册表的首条实例**，跟它们一起进库的还有跨视图账本 `grovefs_refs.holders`；本地 `<meta-dir>` 一份都不落（`--meta-dir` 在这一档只是配置/日志锚点）。包裹 apikey 可逆副本的材料只走 env `GROVEFS_STORE_KEY`，库里读不到连接串也读不到密钥。
  - **treedb（实验档，需 `--features treedb` 构建）**——`meta-server --meta-store treedb://host:port[,host:port]`。**只有树进引擎**：基视图与 fork 的元数据树住在 `treedb-server` 进程的 `--dir` 里，逗号列表把**新建**的树摊到「最闲的可写实例」上：判据一处定（副本与答不上来的地址直接排除，其次树数、节点数、累计写 op，全等取列表靠前那台），单实例不探测，名字哈希只在「一台可写的都问不到」时兜底（五条判据的完整论证见 `docs/adr/0004-treedb-load-aware-placement.md`）；已有树靠引擎侧清单（`Op::ListViews`）回答落点，这条规则只在新建那一刻被问一次；“有哪些视图”的权威也在引擎。而**控制面整层留在服务端本地 SQLite**：`StoreKind::Treedb` 的 `control_uri()` 是 `None`，`control_store_for` 因此回到 `<meta-dir>` 的 `FileControlStore`——定义仍是本地 `.layout` 文件（lens/别名在 `meta/<基>/<名>.layout`，fork 定义在 `meta/<基>/<fork>/<fork>.layout`，只是那个目录里没有 `.db`），apikey、网页账号与调用审计在 `meta/_control/{api_keys,web_accounts}.db`（外加 `store.key`）。**跨视图持有账本不在这份本地库里**：treedb 的持有数由引擎逐 op 维护，`_control/` 下也就不会出现 `refs.db`（`refs rebuild` 在该档回「has nothing to do for a treedb store」，§15.9）。另有两处该档的形状要知道：POSIX 记录锁不在那里服务——`lock_op` 直接回 `EPERM`，原文 `treedb locks are per-inode, not per byte-range; POSIX record locks are not served here`，所以 `flock` 在这一档可见地失败；引擎账本里的 `bytes` 恒为 0（size 的权威在数据面 `backend.len(key)`），容量规划要问 `du --data-servers`，别问引擎。这一档没有实例注册表与放置概念（逗号列表就是全部），`--meta-store file:` 形态属于 PG。
  三档由 `--meta-dir` / `--meta-store` 一个旋钮选定，命令形状与拒因不因档位而变；服务端横幅的 `backend_layout()` 就是这三句话的原文来源，网页总览页在 PG/treedb 档由此把「元数据根」改称「本机锚点」。
- **备份闭环**:**直接备份整个 `meta/` 目录**最稳(v3 `nested` 下 fork 树与派生/别名 `.layout` 都嵌在各基视图目录内,`meta/<view>/<view>.db`、`meta/<基>/*.layout` 一起拷才不会漏;`flat` 下才是顶层 `meta/views/*.layout`),外加 `blocks/` 与控制面 `meta/_control/`(账本 `refs.db` 可用 `grovefs refs --meta-dir D rebuild` 重算)
  + (按需)`meta/_control/api_keys.db`——PG 后端单实例下 `pg_dump` 同时覆盖 `grovefs_v_*` 与 `grovefs_control`(多实例逐实例各一份,跨库 fork 的树随所在分片那份),本地只剩 `blocks/` + env 要备——§5.4 给完整清单与停服/热备份两种做法。
- **定制↔存储的对应**:四种形态的完整对照(命令→生成文件/表、参数、常见坑)见 §3.0;§5.0 的 `.layout` 就是「如何定制视图」的落盘形态(规则四动词见 README
  「视图三问」与 §3.1/§3.2);fork 是唯一会新建物理树的定制方式(`view fork` 拷 `node` 行、字节共享入账本)。

### 5.1 物理布局

- **单对象**:`blocks/<2hex>/<key>`,一个文件 = 一个对象文件。对象按 key 哈希自动扇出进 256 个桶子目录(桶名是 `FNV-1a(key) % 256` 的两位小写 hex,不是 key 的前缀),单层即止、不建深层树——单目录条目数不随总量增长,千万级对象下每个桶仅数万条,`ls`/`rsync`/备份工具不退化。桶名是 key 的纯函数,启动时预建 256 个,热路径不做 mkdir。
- **key 命名**:视图写入时生成 UUID 作为对象 key,存进视图 `data_ref` 字段。
- **条带化(大文件跨多 data-server)**:`data_ref` 编码为 `s<N>:<stripe>[:<fp>]:<uuid>`(`<fp>` 是成员 id 集合的指纹,只在身份模式下出现;位置模式保持三字段),
  第 i 块 key = `{uuid}#{i}`,落在 `servers[i % N]`——启用了 `--member-id` 时槽位按成员 id 排序后的**身份**确定(列表顺序无关),未启用时是**列表下标**,不是地址。**无 `s` 前缀的 key = 单对象**(未启用条带的存储形态)。

### 5.2 多 data-server 条带(聚合容量/带宽)

```bash
# 拓扑在服务端声明一次:逗号分隔的多个 data-server 地址 → roster 解析出多地址列表,自动启用确定性条带
$Y --home /srv/mgr manager define --meta 10.0.0.5:50110 --data 10.0.0.5:50100,10.0.0.6:50100
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- 文件 ≥ 分块尺寸才拆块;分块尺寸由 `--stripe-bytes`(env `GROVEFS_STRIPE_BYTES`)配置,默认 16MiB——它逐对象记进 `data_ref`,改配置只影响此后新建的对象,旧对象按各自记录的尺寸继续可读,同一集群可以混用不同的值。小文件自然只落 chunk0(单节点)。
- **价值**:把一个大文件摊到多节点的**聚合容量**上。注意:单条已饱和的链路(loopback/单网卡)上不会有吞吐增益,须用真正独立的链路才能测出收益。
- roster 解析出的 data 列表只有单个 `host:port` 时就是未启用条带:整对象落那一台,key 不带 `s` 前缀(此时给 `--stripe-bytes` 会如实提示无效)。
- **成员身份 `--member-id`(消除顺序隐患)**:每台 data-server 以唯一的 `--member-id N`(或 `GROVEFS_MEMBER_ID`)启动后,条带放置按**成员身份排序**而非列表顺序——`manager define --data` 以任意顺序列出同一批机器都正确读写,换机器/换 IP 原位替换后重新 `define` 即可。台数不变但**集合变了**(换掉一台机器并给了新 id)会被 `data_ref` 里的成员集合指纹检出并拒绝挂载,而不是静默读到错块。要么全部成员都配 id、要么全不配:同一 key 空间里混用两种模式会被拒挂。不配 id 时保持按列表下标的历史位置模式,此时调序 `manager define --data` 会静默错路由既有对象(见 §3.4.2 迁移约束)。

### 5.3 删除 / GC

- `unlink`(删除文件)后,视图解除引用,后端据 key 尽力删全部分块;条带 remove 会展开删所有 chunk,**幂等**(残留块可被 GC 清)。
- **跨视图共享对象的引用账本 `refs`**:一个 `data_ref` 命名唯一一个底层对象,却可能被多个物理视图同时挂着名字(`view fork` 与 `view export/import --as-fork` 复制同一批 `data_ref`、派生视图/别名共享基视图字节;而 `grovefs import` 把同一源文件导进两个视图时各得一个**独立 key**——两处 `blocks/` 都是源文件的硬链接,字节仍是同一 inode、零额外占用,但账本按 key 分别计数)。视图内的引用计数看不见别的视图,单看它会误删他视图仍在引用的对象。故记账落在 `<base>/meta/_control/refs.db`(PG 后端落共享表 `grovefs_refs.holders`):每个视图 ATTACH 该账本,holder 计数与节点增删进**同一个 IMMEDIATE 事务**,跨文件原子提交。物理删除的准确规则是「**该视图内此 key 的最后一个名字被摘除、且全局账本再无其它视图持有**」——只有此时才 `backend.remove`。视图 db 被 out-of-band 删除(`rm meta/x/x.db`、新 `--home`)只会让账本**高估**、对象多留不误删;两档都有这条命令,干的都是「读树重算、不读账本」:`grovefs refs --meta-dir D rebuild`(重写 `meta/_control/refs.db`)、`refs --meta-store postgres://… rebuild`(重写 `grovefs_refs.holders`;多实例档逐实例重算,落在 A、账本记在 B 的 fork 只计入 B——它的持有属于 B 那本账,A 里替它写的行会被清掉,§6.2);方向始终是「多留字节」而不是少算,见 §15.8。账本里没有行的键即该视图私有(空账本不需要任何初始化步骤)。

### 5.4 备份与迁移

- **元数据无硬件绑定**:对象位置 = `blocks/<FNV1a(key)%256 两hex>/<key>`,由 `data_ref` 纯函数推出;`node` 行不存绝对路径/设备号/主机名,`ino` 也是 GroveFS 自有编号。换机器/换系统可直接用,只要元数据与字节一起走。
- **要迁的清单**:`blocks/`(字节)、整个 `meta/` 目录(v3 `nested` 下每棵基视图树 `meta/<view>/<view>.db` 与嵌在其目录内的 fork 树、派生/别名 `.layout` 一起搬;`flat` 下才是顶层 `meta/views/*.layout`)、`meta/_control/refs.db`(跨视图账本,可用 `grovefs refs rebuild` 重算)、`meta/_control/api_keys.db`(用过 key 才需要)。以上是 SQLite 后端清单;PG 后端下树、账本、定义、key、审计全在库内,随 `pg_dump`/`pg_restore` 迁移,本地只需搬 `blocks/` + env。
- **整目录冷拷**:停掉所有挂载与 `meta-server` 后 `rsync -a -H` 整个存储根;**勿裸拷运行中的 SQLite**(WAL),不能停机就 `sqlite3 <db> ".backup"` / `VACUUM INTO`。
- **单视图导出/导入**:`grovefs view --meta-dir D export --view V --out F` → 目标机拷 `blocks/` 后 `grovefs view --meta-dir D2 import --view V --in F`;保留 id/inode/硬链接/权限/属主/符号链接,原子替换(失败不伤旧树),`--as-fork B` 可恢复 fork 语义。详见 §3.4.2。
- **拓扑边界**:多盘 `--data-dir` 的数量与顺序要一致(等盘克隆原位顶替不影响定位,增删/调序才重映射;或合并成单 root);跨 server 条带 `s<N>:` 要保留 N 个成员;配了 `--member-id` 时顺序无关但集合不可变,未配时顺序也是布局的一部分(§5.2);整目录拷会把 HA `epoch` 带过去,旧主必须先停;PG 后端用 `pg_dump`/逻辑复制。
- **多基视图**:任意多个基视图各自一棵 `meta/<name>/<name>.db`,可只迁其中一棵,key 也可按视图分别绑定。
- **HA** 模式下另可由 meta-server 用备份 API 复制(见 5.5)。

### 5.5 HA 主备(meta-server)

```bash
# 主:读写,并把快照周期推送给备
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50110
# 备:只读服务,主心跳丢失后自动提升
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110
# 主(可选 RPO=0):加 --sync-repl,写返回前同步等备落盘 ACK
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50110 --sync-repl
# 真 fencing(可选,opt-in):加 --witness <逗号分隔的 data-server 仲裁者列表,推荐奇数 N>,多数派授权
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --peer 10.0.0.6:50110 --witness 10.0.0.7:50120,10.0.0.8:50120,10.0.0.9:50120
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110 --witness 10.0.0.7:50120,10.0.0.8:50120,10.0.0.9:50120
# 认证复制控制通道(可选,opt-in):两侧写同一个 --ha-peer-key
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50110 --ha-peer-key "$HA_KEY"
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110 --ha-peer-key "$HA_KEY"
```

- 两个节点必须用**各自独立的 `--meta-dir`**(各存一份视图副本,节点间靠快照复制)。
- roster 解析出的 meta 列表可为故障转移列表——`manager define --meta 10.0.0.5:50110,10.0.0.6:50111` 声明有序列表,主挂了客户端自动切到备继续读写(§4.2)。
- **`--ha-peer-key`(可选,opt-in,默认关闭)**:认证主备之间那条复制控制通道。改造前 `M_PING`(探活/epoch 交换)、`M_PUSH`(把快照装到对端的 view dbs)、`M_FORWARD`(转发写)**第一帧的 op 码就是对端身份**——任何能连上这个监听端口的主机(同网段、被攻陷的 sidecar、一次误暴露)都能把自己的快照盖到本节点的视图上、改写 fencing epoch、把写转发进来。设了它(十六进制,`openssl rand -hex 32`;也可用环境变量 `GROVEFS_HA_PEER_KEY`,**旗标优先**)之后每帧带一段 HMAC-SHA256 tag,签名覆盖 `op || body`;没带或算错的帧在**触碰任何状态之前**按 `E_AUTH` 回绝,并计一次 `ha peer frames refused`。**必须两侧成对开启**:发送侧只在自己有密钥时才签名,单侧开启会让它发出的每一帧都被对端拒收(表现为 `meta HA: peer … refused our control frame as unauthenticated`,复制彻底停摆;`--sync-repl` 的那笔写则回 `meta sync-repl: standby refused our push as unauthenticated` 并降级 async)。诚实边界:这是**持有证明式的共享密钥**,与 Data-Access Capability 同一档,**不是**带前向保密的节点身份——拿到密钥的主机在轮换之前**就是**对端;轮换 = 两侧同时换成新值重启(窗口内互相拒收,复制短暂停摆)。不设时行为与改造前逐字节一致(启动打一行告警)。由 `remote::meta::server_ext` 的三条单测钉住:`an_unauthenticated_control_frame_moves_no_state`(无 tag 的帧被拒且视图 dbs/epoch/WAL 一字未动)、`an_unconfigured_peer_key_changes_nothing`(不开关与改造前同形状)、`peer_tags_seal_verify_and_reject_tampering`(op 或 body 改一字节都验不过)。

- **`--sync-repl`(可选,opt-in,默认关闭)**:启用后每个写 op 在返回客户端前,同步推快照并等备 fsync + 原子 rename 的 ACK,把 **RPO 从 ~500ms 降到 0**。代价:写延迟多一个控制通道 RTT + 一次 `VACUUM INTO` fsync。备不可达/超时时**诚实降级为 async 并打 warn**(单 op 的 RPO 回落到 REPL_INTERVAL,不谎报 0)。降级有三道预算:推送槽(全局唯一,横跨整个快照往返)最多等 `SYNC_PUSH_SLOT_WAIT`=200ms,连不上备机最多等 `SYNC_PUSH_CONNECT`=1s(备机端口被**过滤**时裸 connect 会走内核 SYN 重传序列,分钟级),备机地址写成域名时名字解析最多等 `DNS_RESOLVE_BUDGET`=500ms(全进程同时最多 `DNS_MAX_INFLIGHT`=2 次解析在飞,坐满即刻按不可达回绝,不会为每笔写各起一条不可中断的解析线程;IP 字面量不进解析器,也不占这两席);三条超预算都是该 op 降级 async + warn + 计一次 `ha sync-repl pushes degraded`(解析的两条分支另计一次 `ha peer name lookups stalled`)。预算表见 `docs/adr/0005-write-path-blocking-budget.md`。由 `.build-bin/test_ha.sh` 段 7(RPO=0)/段 8(分区降级)/段 13(a)(对端连上却毫不回话时,该笔写仍有界返回)证明。
- **`--witness`(可选,opt-in,默认关闭)**:指定一个或多个主备都能访问的 `data-server`(`host:port`,逗号分隔列表,推荐奇数 N;N=1 只要求 1 个仲裁者)作**独立仲裁者集合**。权威需**严格多数派** `quorum_size(N)=N/2+1` 个仲裁者同时授予(meta 侧对全列表并发 fan-out、按多数派判决 `witness_quorum`;两个多数派必交于≥一个仲裁者,同值碰撞天然只有一主)。每个 data-server 维护一个单调 `fence` token(`OP_FENCE` 用 `fetch_max` CAS 折入并回传**折入前的值 `prev`**):claim 成功当且仅当 `prev < 我的 epoch`(我把 token 顶高了);`prev >= 我的 epoch` 说明有等于或更高的 epoch 已存在(对端胜出,或同值碰撞)→ 被 fence。用 `prev` 而非折后的 max,正是为了**区分同值碰撞**——仲裁者恢复时两半同时以 candidate 抢占,先到的赢、后到的看到 `prev == candidate` 被挡,绝不双主。在任 primary 每 tick 向多数派续一份**有界租约(lease,默认 3s)**(多数报 `prev > 我`则自降级);每个仲裁者**拒发重叠租约**——同一时刻至多一份活租约,故**活租约本身即独占权威的证明**,写请求由 primary 的**本地租约有效性**直接放行(不再每写一个仲裁 RTT,仅每续租一次,摊薄到整窗),被 fence 的过期主在租约到点后的下一次复证即拒;待提升 standby 也**非重叠**——须待前任租约到期才可抢占(`prev >= candidate` 同值碰撞/对端更高,或前任租约尚活则拒绝/延后)。元数据面复证拦不住内容字节(`write()` 先落 backend、再 debounced touch meta),故**数据面同遭门控**:客户端把实时 epoch 贴到每个写意图数据帧(create/write/truncate/remove/fsync),作为 witness 的 data-server 对 `epoch < token` 的帧直接回 `EROFS`,过期主无法绕过元数据面静默写入内容(被封帧向权威重取 epoch 并自动重试一次);且 data-server 把 epoch 校验与落盘对仲裁 claim 线性化(**升主** claim 取独占锁会排在途写排空,而 witness 与存储同节点;续约 `sent == cur` 不动 token,走共享门、不排空),故过期写字节不可能与新主写交叠——内容撕裂写在仲裁节点上被真正闭合(注:数据面门控仅对 --witness 列表内的 data-server 生效,即 quorum 会顶高它们的 token;故应把 witness 与客户端实际写入的内容盘同节点部署,列表外的内容盘 token 恒为 0、数据面 gate 不生效,仅剩元数据面 fence 兜底)。**FAIL-SAFE**:一旦配置了 witness 却**组不到租约多数派且连续超过宽限(=PROMOTE_TIMEOUT 3s)**,节点无法证明独占权威,便**放弃写权限**——primary 自降级为 standby、standby 拒绝提升(**写冻结**,宁可牺牲可用性也不冒双写)。各 data-server 独立把 token 持久化到 `<root>/.fence_token`,**重启不会把 epoch 清零**、放过期 primary 复活。**相比单仲裁的可用性红利**:宕**少数**仲裁者仍能组多数续租、不冻结写;少数盘丢也不复活过期主(多数仍保单调 token);唯**失去多数**才 fail-safe 冻结。由此把双写窗口收敛到**租约安全余量内**(而非 peer-only 的不封顶):不重叠租约使对端只能在我方租约到点后取 token,而我方提前余量停止信任缓存租约;瞬时仲裁错误不误伤单写,持续不可达仍由宽限(=PROMOTE_TIMEOUT 3s)兼底。**写路径上的仲裁开销有界**:租约失效后的同步复证只对全列表 fan-out 一次、**多数派到齐即返回**(不等最慢那台,预算 `WITNESS_PROBE_TIMEOUT`=1s),并发写单飞共享这一判决(等待上限 `PROOF_JOIN_WAIT`=1250ms,超时即视为“本轮无新鲜证明”放行,同仲裁器报错的判词);计数见 `ha arbiter proofs joined` / `ha writes without a fresh proof`,预算表见 `docs/adr/0005-write-path-blocking-budget.md`。`test_ha.sh` 段 9(过期 primary 重启被 witness 挡成 standby + token 持久化)、段 10(杀单 witness→primary 自降级 & standby 拒绝盲升→恢复 witness→恰好一主)、段 11(3 仲裁者宕 1 仍续租不冻、宕 2 破多数才 fail-safe)、段 13(c)(对端是分区而非宕机时,降级只能靠仲裁证据)证明。
- **诚实标注**:
  - 默认(async)**RPO ≈ 500ms**(主每 ~500ms 推一次快照),极端故障下最后 <500ms 内的写可能丢失;加 `--sync-repl` 可把这批写的 RPO 降到 0。
  - fencing 需要**仲裁者**:严格两节点、**不配 `--witness`** 时无法防脑裂(两半互断会各自认为自己是主 → 不封顶双写),这是 CAP/共识的硬边界,须部署第三方仲裁(witness 或第三节点)才能收敛。**配了 `--witness` 即 fail-safe**:仲裁者**多数派**不可达时冻结写而非盲写/盲升;primary 持一份不重叠的有界**租约**(仲裁者拒发重叠租约,多数活租约即独占证明),写由本地租约校验放行、每续租一次向全列表 fan-out,并对内容数据帧按 token 门控,把双写窗口收敛到**租约安全余量内**且保证收敛到单主。**多数派仲裁的可用性红利**:`--witness` 取逗号分隔的 N 个独立仲裁者(推荐奇数),权威需多数派 `N/2+1`——**宕少数仲裁者仍不冻结写**(仅失去多数才停写)、少数盘丢也不复活过期主,比单仲裁消除了 witness 这个单点可用性依赖(N=1 即单仲裁者、witness 本身成为可用性依赖:它挂→主备都停写)。
- **分区 ≠ 宕机**(2026-11-28 由 `.build-bin/test_ha.sh` 段 13 的黑洞 socket 实测钉住):分区的形状是**握手成功、帧已写出、回话永不到**,与被 kill 的 `Connection refused` 是两套代码——后者在 `connect_bounded` 里就失败(一帧都发不出),前者只能由**读超时**把线程放回来(`SYNC_REPL_ACK_TIMEOUT`=2s、`CONTROL_TIMEOUT`=2s 等,预算表见 `docs/adr/0005-write-path-blocking-budget.md`),所以 kill 类用例覆盖不到它。三条口径:① **写路径有界**——对端进黑洞后 `--sync-repl` 的一笔写实测 **4.11s** 返回(=两个写意图 op × 2s ACK 超时),备机提升实测 **2.80s** 完成,都不会拖成分钟级。② **peer-only 的双写窗口不封顶,有 witness 才闭合**——无仲裁者时“对端沉默”与“对端死亡”在证据上不可区分:备机照升、旧主永不得知自己被废且照写(段 13(b) 把这个已知窗口钉成断言,而不是留成注释);配 `--witness` 的同一场地(段 13(c)),仲裁 token 被升主者顶高到 1,旧主**仅凭仲裁证据**(全程没收到对端一个字)自降级,写被 `E_ROFS` 回绝、读仍服务,全程只有一主。③ **async 复制不再静默**——此前 peer 不回话时 tick 的失败被 `Err(_) => continue` 吞掉,节点一声不吭地把复制停在那儿;现在每次失败计一次 `ha peer heartbeat failures`,首次立刻打 `meta HA: peer … is not answering heartbeats (<原因>)`,之后每 `PEER_QUIET_REPEAT`=20s 复述一次累计停摆时长与尝试数,对端回话后再打一条恢复行。两种传输形状的文案互斥(`connect failed: …` 与 `the connection stayed open and said nothing for 2s`):段 13(b)/(d) 双向钉住“不把分区说成拒连、不把拒连说成沉默”,节流本身由 `remote::meta::server_ext` 的 `peer_quiet_tests` 三条单测脱离墙钟钉住。

---

### 5.6 多 meta-server 分片(一台 PG 控制面,N 个 meta-server 进程)

一台 `meta-server` 扛不住时,瓶颈常常不在元数据库,而在**这个进程本身**:每视图常驻的树引擎与它的连接池、挂载握手与逐 op 的元数据服务、还有它自己磁盘上的 `meta/`。分片把「哪个视图由哪个进程服务」记在控制面 PG 的一张表里(`grovefs_control.meta_placement`,读写按该库的 advisory lock 序列化),N 个 `meta-server` 进程各持一部分视图,客户端仍只连一个入口:被连上的那台若不服务该视图,就在 `M_OPEN` 上回 `E_SHARD` 加上 home 地址,客户端重拨到那一台。**放哪台是记录出来的,不是算出来的**——新视图落在创建它的那台,搬动只发生在人点名的时候。

```bash
# 两台各持本地 SQLite 树、共享同一台 PG 控制面。`--control-plane` 放视图定义/放置表/
# api key/账号/审计;树落哪儿仍由 --meta-store 决定(这里不给 = 本地 SQLite)。
$ grovefs meta-server --meta-dir /srv/gfsA --listen 0.0.0.0:50053 --control-listen 0.0.0.0:50054 \
    --control-plane postgres://gfs:pw@10.0.0.9:5432/grovefs \
    --shard-ring m1=10.0.0.1:50053,m2=10.0.0.2:50053 --shard-id m1 --token $TOK
meta-server listening on 0.0.0.0:50053 (base /srv/gfsA, role Primary)
meta-server: metadata backend sqlite — one db file per view under <base>/meta/
meta-server: control plane is PostgreSQL (grovefs_control) — view definitions, api keys, accounts, audit and both placement tables live there; trees stay on sqlite
meta-server: sharded across 2 meta-servers — this instance is 'm1' (10.0.0.1:50053), placement in grovefs_control.meta_placement (`M_OPEN` redirects a view it does not serve)

# 第二台:同一份 --shard-ring 文本,只有 --meta-dir 与 --shard-id 不同
$ grovefs meta-server --meta-dir /srv/gfsB --listen 0.0.0.0:50053 --control-listen 0.0.0.0:50054 \
    --control-plane postgres://gfs:pw@10.0.0.9:5432/grovefs \
    --shard-ring m1=10.0.0.1:50053,m2=10.0.0.2:50053 --shard-id m2 --token $TOK

# 环里每台都进 manager 的 meta 列表;客户端仍只指一个入口
$ grovefs manager define --name prod --meta 10.0.0.1:50053,10.0.0.2:50053 --data 10.0.0.3:50100,10.0.0.4:50100
$ grovefs mount --view alice --manager 10.0.0.10:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key -m /mnt/alice
```

- **环文本就是分片身份**:`--shard-ring` 的每一项是另一个 `meta-server` 进程,表里存的是**名字**,地址只是它当前指向哪台——重排环、改端口都不动一个字节。`--shard-id` 说本进程是哪一项(名字、环里的下标、或环里的某个地址);没给就用 `--advertise-addr` 找 carrying 该地址的那一项,两者都对不上就**启动失败**而不是猜。裸地址写法(`10.0.0.1:50053,10.0.0.2:50053`)按位置自动命名 `m1..mN`,只在顺序不变时稳定。**一个环条目也可以是一对 HA 主备**(`m1=10.0.0.1:50053+10.0.0.2:50053`):这就是分片与 §5.5 叠加的形状,`E_SHARD` 把整串交给客户端,挂载自己的故障转移逻辑接管,分片因此不需要一套新的故障转移代码。

- **分片键是别名解析后的物理 base 视图名**:一个 base 套出的 lens / fork / alias 永远跟着同一棵树走,不会成为它的第二个放置。

- **没有 `--shard-total` 这类一致性哈希**,是有意的:加一个节点若会改判既有视图的归属,被点到的那些实例手里并没有那棵树——SQLite 后端下是一个打不开的挂载,共享后端下是一个空 schema 被当成视图建出来。扩容因此是一条运维动作(`view move --to-meta`),只发生在人点名的视图上。

- **客户端透明**:挂载命令没有任何分片参数。连到非 home 实例时它跟随那一次重定向(上限 3 跳,带环路检测:环与放置行互指时给出点名原因的错误,不是泛化的「连不上」)。op 打在途中被弹回也一样跟到停(同一个 3 跳上限:视图可以在一个 op 排队期间被搬两次),跟不完时错误点名「放置表与环互相矛盾」,并作为**路由**故障上抛(FUSE 侧 `EIO`),不会被读成数据库故障。代价实测是**一条主键读 + 一次额外握手**——同一实例同一后端上对照,自家视图的挂载 4.86 / 5.92 / 4.86 ms,需要被指引一次的视图 8.17 / 8.86 / 7.71 ms(loopback、两台 meta-server + 一台本机 PostgreSQL,三轮连跑,`tests/shard_routing.rs` 打印);这笔钱只在建立挂载时付一次。

- **治理动词跨实例只拒绝、不代办**:
```bash
$ grovefs view --control-server 10.0.0.2:50054 --api-key "$KEY" create --view va
error: view 'va' is placed on meta-server 'm1' (mount address 10.0.0.1:50053) — run `view create` against THAT instance's own --control-listen port, or move the placement here first (`view move --view va --to-meta m2`, against the control port you are talking to)
```
  `view rm --name V --base` 同理。为什么必须拦:`--control-plane` 让**定义**从每台都可见,于是 `view_exists` 在远端也是真——不拦就会在同一个名字下建出第二棵树,而那是后面没有任何动词能修好的结果。删也是:peer 删掉行而树在别处活着,留下的是一棵再也解析不到放置的悬树。

- **`view move --to-meta` 要在 TARGET 的控制端口上执行**:要为新家答复的那个进程才有权声明「这棵树我打得开」,它探测通过才写行。共享后端(PG / treedb)下这是一次**改行、零复制**;SQLite 树搬不动,当场拒绝并指向 export/import:
```bash
$ grovefs view --control-server 10.0.0.2:50054 --api-key "$KEY" move --view va --to-meta m2
error: view 'va' has no tree on this host — a SQLite tree lives in one instance's <base>/meta/ (m1), so move it with `view export` there and `view import` here, then `view move --to-meta`
```

- **同一视图上的两次 `view move` 不需要人排队**:两个人(或一份 runbook 与一个人)在同一秒点名不同实例时没有互斥锁,靠的是改行本身就是一条 `INSERT … ON CONFLICT DO UPDATE` 单事务:任意瞬间该名字在表里只有一行完整的 `(view, meta, store)`,而这三个字段永远来自同一个进程;没被点名那台由清扫放手,与两次调用的先后无关。`view move` 的「已经在我这儿」早退**不重写 `store` 列**,重新盖章只能搬到对端再搬回来。实测:12 次调用 / 6 轮 × 2 线程全成功,结束时恰一行,落败那台的 `residentEngines` 归零且在其上挂载仍被指引到胜出那台(`tests/shard_routing.rs` 的 `a_shorter_sweep_shortens_the_window_a_deposed_instance_holds_the_tree`)。
- **行的 `store` 列与这台进程的后端不符时,挂载被拒而不是被忽略**:`M_OPEN` 的门在任何认领之前读那一行,`meta` 是自己而 `store` 不是自己服务的后端就报「这棵树是在 backend X 上创建的,而本进程服务 Y——在这里改 `--meta-store`,或者把视图搬走」。这是有意的:树在另一个库里,本地照样能开出一个引擎并写进去,而真正的持有者毫不知情。被拒的挂载不改写表,所以现场只有两条修法——把 `--meta-store` 改回表里点名的后端,或 `view move --to-meta` 到真在服务它的实例。那一列说的是**数据库**:同一台 PostgreSQL 无论从哪个 `--meta-dir` 打开、无论写成内联逗号列表还是 `file:` 注册表,指纹都是同一串去掉 credential 的 URI(host:port/db),本地路径不进这一列——所以换过 `--meta-dir` 的实例继续服务自己留下的行。升级前旧二进制写的 `postgres registry <path>` 形状也照放行,但判据是**去打开那本书、比里面的库**:前缀本身不是通行证,书里点的是别的库、或书已经读不到,仍是上面那条拒挂。被 `M_OPEN` 真正服务到的旧形状行当场折成新写法,升级不需要任何 `psql` 步骤(判据与折叠的推导见 `docs/adr/0008-store-fingerprint-databases.md`)。
- **治理回包是一个逻辑行**:`M_OPEN` 的拒因、`view create`/`view rm`/`view move` 的拒绝与建议、以及 `grovefs web`/`meta-server` 的 flag 拒绝都是单行文本。终端会把长句重新折行,**管道不会**(`grovefs --help` 的 OUTPUT CONTRACT:「Pipes: … soft wrapping is off (one row per line)」),所以 `2>log`、`| tee`、网页控制台的原文与审计行读到的就是服务端发出的那一行——文档里那些「真实回显」示例也按这个形状写。三处守卫:`remote::meta::server_ext::msg_shape_tests::server_replies_are_single_line`(源码侧,`\n` + 缩进即判红;字面量跨真实换行续写的那一行以空格结尾,同样即判红)与 `tests/shard_routing.rs::one_line`(端到端侧,每条真拒因一次),以及起二进制读 stderr 的 `tests/cli_msg_shape.rs`(量编译进去的字符串,两格手折也测得到)。
- **已建立的挂载跟着走**:行改写之后,旧实例在下一次清扫内丢掉这棵树(实测 4.800 / 4.785 / 4.794 s,贴着默认 `--shard-sweep-secs 5`(5000ms)的上界);旧挂载的下一次 op 撞上 `E_SHARD` → 采纳新 home、清连接池、重握手并**重放那个 op**(被拒的 op 从未执行过,所以重放是安全的)。实测这一跳 60.8–63.5 ms,**不需要 remount**,`readdir` 同时看得见搬之前建的目录与搬之后建的目录——一棵树,两个实例先后服务过它。

- **清扫间隔是配置,不是常量**:`meta-server --shard-sweep-secs N`(env `GROVEFS_SHARD_SWEEP_SECS`,默认 5)就是被降级的实例多久重读一次放置表——它**等于**「两个实例同时握着一棵已搬走的树」的窗口长度,`view move` 的回包也按这个值答复。调小的代价是每间隔多一条 PK-less 表读,调大的代价是窗口变长;`0` 一律**启动拒绝**,因为永不重读不是「维持现状」而是双写——与 `--engine-idle-secs 0`(空闲引擎不驱逐,留着不花什么)不是一回事。实测同一个搬家动作在 `--shard-sweep-secs 1` 下 0.783 / 0.810 / 0.799 s 放手(`tests/shard_routing.rs::a_shorter_sweep_shortens_the_window_a_deposed_instance_holds_the_tree` 打印),而默认 5s 是上面的 4.78–4.80 s;`0` 的拒绝由 `a_zero_sweep_fails_the_start_instead_of_freezing_placement` 钉住。分片横幅只在非默认值时多打一行 (`placement re-read every …s`),因为这一行说的就是窗口长度。

- **与 PG 多实例是两根不同的轴**:`--meta-store a,b,c` + `--pg-instance` / `view move --pg-instance`(§6.2)解决的是**单个 PostgreSQL 实例**的连接与容量瓶颈,作用在一个 meta-server 进程内部;分片解决的是**meta-server 进程**的服务能力瓶颈(常驻引擎池、握手、单机磁盘),作用在多个进程之间。两张表、两套行:`view_placement` 记 schema 在哪台 PG,`meta_placement` 记谁服务。两者可叠加。也别与 `--data-dir` 的数据条带(`ShardedBackend`,§5.2)混称——那分的是**内容字节**,与谁服务视图无关。

- **treedb 作树后端时必须另给 `--control-plane`**:引擎不是控制面,放置表只能落在 PG。持有某视图的实例自然持有该引擎的连接——环条目就是进程,进程就是持连接者。

- **故障域按三层读**:某台 meta-server 进程死 → 只有它的 home 视图受影响,别的入口会把客户端指回那台(不会自动散开:树在那台的磁盘或连接里,指错了就是空视图);控制面 PG 死 → 新的挂载建立全被拒(「哪台服务这个视图没有定论,拒绝猜」),**已建立的挂载继续服务**,清扫读不到表时保持现场不动,绝不在一次瞬时错误上丢掉活树;环里少了一个名字 → 指向已退役实例的行是错误而不是「按哈希自己顶上」,要么人搬走,要么把那台加回环。**不做再平衡、不复制树、不代理数据面**,因此也没有一条「两实例之间的内部连接」可观测——故障域是每个实例自己到 PG 的连接。

- **可观测**:`store.info` 的 `shard` 块只在该进程真在环里时出现(`null` 就是「本进程服务所有视图」,与 §5.5 的 `ha` 块同形),给 `self`/`addr`/`ring`/`backend`/`controlPlane`/`sweepMs`/`placementRows`/`orphanViews`/`homeMismatch`/`evictedTotal`/`lastEvictedAt`/`warmSessions`/`warmSessionCap`/`coldOpens`/`warmHits`/`shedSessions` 与每节点 `{name, addr, views, rows, here, lastUpdatedAt}`;`controlPlane` 说清放置表是与树同库还是被 `--control-plane` 另指了一台。`views` 数的是**去重后的物理 base 树**:一个 lens 与它的 base 是同一棵树,不是两个计数,折回走的就是路由那条 `shard_routing_key`,所以这一页和一次重定向对「一个视图」不会有两个说法。`rows` 保留原始行数:表里多出一条派生行本身就是分片不变量的破损现场,把数字折掉等于把发现也折掉。`orphanViews` 列出指向环外节点的行(退役主机留下的形状),它不进任何节点的计数,而对这个名字的挂载仍然回「does not define」。`lastUpdatedAt` 原样发出表里那行文本,比较时按 instant 而非字典序(`updated_at` 带本地偏移,文本序不等于时间序);节点没有行时是 `null`,不是编出来的时间。`sweepMs` 是本实例配置的窗口;`homeMismatch` 是「表已点名他者、本进程还开着引擎」的视图名,一次 `view move` 之后、下一次清扫之前它恰有一条,把它清空的是 `evict_misplaced`。`evictedTotal`/`lastEvictedAt` 说清扫**已经做过**什么(本实例放手的树数与最后一次的时刻),`homeMismatch` 说它**还没做**什么:一次搬家之后先只有 `homeMismatch` 有条目,那一轮清扫跑过才进 `evictedTotal`,从未发生就是 `0` 与 `null`——两个真答案,不是缺字段;时刻与 `updated_at` 同格式(本地 RFC3339),拿去 grep 对家的表。同一件事也打在清扫那一行上,点名每棵树与它的新 home(超过 8 条折成 `+N more`)。这一枚计数器落在 `store.info` 而不只落在 `stats` 表里,是因为遥测注册表只在挂载进程调过 `stats::enable()` 后才记账,而 meta-server 从不 `--stats`。四枚分片计数器:`shard mounts redirected`、`shard management verbs refused`、`shard placement read/write errors`、`shard engines dropped by the placement sweep`;事件流那条另有一枚 `invalidation stream reconnects`(重连一次加一,退避 300ms→5s,第 1 次与此后每 20 次打一行拒因)。块里外发的是节点名与地址(地址是客户端要被指引去的地方,不是秘密),**后端 URI 永不外发**——`backend` 是去 credential 的指纹。最后五枚说的是这里别的数字都说不的一件事:放置表读走的是**每进程两条暖会话**的池(`warmSessionCap`),所以超过两条的挂载并发靠「当场新连、归还时关掉」(`shedSessions`)应答,而不是「每条挂载各留一条连接,从此不放手」;`coldOpens` 与 `warmHits` 把每一次取用分成这两半,`warmSessions` 是此刻还站着的条数,它任何时候都不许超过上限。这些会话在服务器上自报 `application_name = grovefs-shard`,因为 `pg_stat_activity` 是唯一能回答「哪条道占着我的槽」的地方,而没有名字的会话与别人的会话看起来一模一样。超额形状由 `tests/shard_routing.rs::a_burst_above_the_warm_cap_is_served_without_growing_the_lane` 实测(六路并发挂载全部成功,服务器侧该名的后端数回落到两台实例的预算内);策略本身(取暖或新连、留两条或关掉)由 `remote::meta::shard::tests` 的三条单测钉住——至于哪一次取用落在哪一半,是调度的问题,没有任何测试可以断言一个机器一忙就会变的答案。

- 分片键为什么是 base 名、八行组合矩阵(分片 × 单实例 / × HA / × PG 多实例 / × 共享 PG / × SQLite 树 / × treedb / × 无 PG 控制面)与故障域的完整推导,见 `docs/adr/0006-view-sharding.md`。

---

## 6. 安全:准入(token / API key)与视图访问控制

**权限栈一屏速查**(细节按行内指针展开):

```text
层  机制                       谁强制             粒度与语义                              详见
1  token(共享口令)            服务端握手         集群准入,不匹配 E_AUTH;uid 自报属 advisory   §6
2  --view 名                  服务端路由         树选择,不是身份:同 view 即同树               §6/§0
3  API key(--require-api-key) 服务端逐 op        逐调用方:scope 分平面(mcp|mount|any)、      §3.5.1/§6.1
                                                  --view 绑定拒开它树、--ro 拒写、
                                                  可撤销(活挂载 ≤1s 封停)、全量审计
4  DAC(--data-access-key)     data 面握手        数据面准入绑定:能力由真 meta 的              §6.1.1
                                                  M_OPEN 签发、data-server 校验,
                                                  挡住 rogue meta 复用合法 data-server
✗  显示治理(派生/别名/fork)  ——                 不是安全边界:只改呈现,可见即可读、          §3.2-§3.4.1
                                                  可读即可写回(fork 内容除外)
```

中心 server 若裸监听 LAN,任何同网段主机都能按 key 读写对象 / 打开他人视图。加共享口令:

```bash
# 两个 server 用同一 token
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token s3cr3t
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token s3cr3t

# 客户端挂载带同一 token(同时覆盖数据面 OP_OPEN 与元数据面 M_OPEN)
$Y mount --view alice \
     --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token s3cr3t -m /mnt/alice
```

- token 不匹配 → 连接时直接 permission denied,不重试。
- 空 token(默认)= LAN-trusted 无鉴权,仅限可信内网。

**但 `--token` 是一份共享密钥**:拿到它的主机都能挂,审计上也分不出「是谁挂的」,要踢掉一个调用方只能轮换 token 并断全部人。需要**逐调用方可撤销凭据**时,把同一份 `grovefs apikey` 注册表当挂载面的门用(铸造/scope/审计/撤销的完整用法见 §3.5.1):

```bash
# 服务端:把 key 门与 token 叠加(两道都得过),或只上 key 门
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --require-api-key
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --require-api-key --meta-dir /data/cluster
# 客户端:呈递一个 `--for mount`(或 `--for any`)的 key
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key \
     --api-key '<id>:<secret>' -m /mnt/alice          # 或 export GROVEFS_API_KEY 不进 argv
```

与 token 的两处关键差异:① **可逐调用方撤销且封停活连接**——服务端每秒复证一次(有流量才查),被撤销的 key 在该挂载撤销后的首个服务端往返上被拒(E_AUTH/EACCES 携拒因原文),挂载打印原因后**自卸载**(不会留下 stale endpoint),而其他 key 的挂载照旧服务;② **可审计**——每次连(含被拒)落 `apikey calls`(method=meta/data,tool=M_OPEN/OP_OPEN,detail 记 view 与 uid)。两道门都是**入口门**;再叠加 key 的 `--view`/`--ro` 两个访问控制维度后,「谁能碰哪棵树、读写还是只读」已由凭据自身携带并在服务端逐 op 强制。

### 6.1 共享 view 与逐调用方差异化权限（视图绑定 / 只读 key）

**默认行为下 `--view` 不隔离 uid**：任何 uid 只要 `mount --manager <mgr> --roster-key-file F --view alice` 都落到 alice 同一棵权威树上,看到彼此写入。这就是「多人共享一个 view」开箱可用的形态——元数据集中、内容集中、实时失效推送保证收敛。

> 若需在同一棵共享 tree 里区分职责（例如只读审阅者、或限制某调用方只能碰某棵视图），给每个角色铸一把**视图绑定 / 只读 API key**：`grovefs apikey create --for mount --view V [--ro]`——可撤销、可归属，`--view` 让 key 只能开那一棵物理视图（开别的在 `M_OPEN` 处 `E_AUTH` 拒），`--ro` 让服务端逐写意图 op 强制拒（详见 §3.5.1）。

整体逻辑流（隔离单位 = view 名，不是客户端）：

```text
客户端 A · uid=1000   mount --view alice ─┐
客户端 B · uid=2000   mount --view alice ─┤ 同一个 --view → 落进同一棵树；
客户端 C · uid=1000   mount --view bob   ─┘ 一个客户端也可同时挂多个 view（多对多）
        │
        ▼ TCP 帧 M_OPEN(view, token, uid, api_key)   （客户端从不开 db 文件 / 不持 PG 连接串）
┌─ meta-server（单一权威写者）—— 按序过门，再路由
│  ① token 校验     不匹配 → E_AUTH（集群准入，唯一确定性门；uid 自报属 advisory）
│  ①' api-key 门    服务端 --require-api-key 时：scope 非 mount/any、缺失/无效/已撤销 → E_AUTH（带拒因原文）
│                   key 若 --view 绑定：开其它视图同样在 M_OPEN 处 E_AUTH 拒
│                   活连接每秒复证一次（有流量才查），撤销即断开该挂载并使其自卸载
│  ② ro 写门        key 若 --ro：每个写意图 op 直接 E_NOTPERM（data 面内容写 EROFS），M_OPEN 回包告知只读挂载
│  ③ view 名 → 引擎缓存  首次 M_OPEN 打开已存在的树，之后同 view 命中同一实例
└──┬──────────────────────────────────
   ▼ view=alice                        ▼ view=bob
  alice 权威树（A、B 共享，写串行化）    bob 权威树（仅 C，与 alice 互不可见）
   ├─ SQLite（默认）：       一 view = 一棵独立树目录  <meta-dir>/meta/alice/alice.db · bob/bob.db
   └─ PostgreSQL（--meta-store）：一 view = 一个独立 schema   grovefs_v_616c696365 · grovefs_v_626f62
```

> 数据库里独立存储的单位是「视图」而非「每个客户端」：SQLite 一 view 一个 `.db` 文件、PG 一 view 一个 schema（均非单张表）；数据字节走 data-server → 存进其 `--data-dir` 下的 `blocks/<key>`，树里只存 `data_ref` 引用。

客户端上报的 uid 默认 `geteuid()`，可 `mount --run-as-uid N` 显式覆盖——它只作为条目的属主记进锁仲裁与审计，属 **advisory**（TCP 客户端可伪造），**从不作为访问控制门**。确定性靠 `--token`/`--require-api-key`（准入），「谁能碰哪棵树、读写还是只读」靠 key 的 `--view`/`--ro` 绑定在服务端逐 op 强制。两个必须知道的行为边界：① **加锁类 op（`flock`/`F_SETLK`，含锁续约）归类为写意图**（它们要写中心 `locks` 表），只读 key（`--ro`）对它们的请求一律被拒（`E_NOTPERM`，客户端 FUSE 侧落 `EPERM`，区别于 HA 备机的 `E_ROFS` 切换信号）——只读角色若需共享锁做读协调，得用一把读写 key；② **撤销是 op 驱动**的（服务端每秒在流量上复证一次），被撤销/降级的 key 在该挂载撤销后的首个服务端往返即被拒，完全由内核缓存回答的读不需往返、故不被打断（下一次往返即封）。

### 6.1.1 数据面准入绑定：Data-Access Capability（防 rogue meta-server 复用合法 data-server）

**威胁模型**：token 是集群静态口令、数据面与元数据面共用；`meta-server` 是唯一强制视图隔离的地方，而 `data-server` 只是扁平 KV（key 不透明、无视图归属、无服务端身份认证、明文 TCP）。于是：攻击者只要握着合法的 `--token`，就能在任意位置自建一个**恶意 meta-server**（各改各的权威树、伪造 ACL），却把客户端指向**诚实的 data-server**——数据面只认 token，不认「这次 `OP_OPEN` 是否经过了真 meta 的 `M_OPEN` 准入」，rogue meta 于是能驱动客户端读写它本不该碰的内容字节。这是 token/api-key 两道**入口门**都盖不住的洞：它们认证「调用方能不能进门」，却不绑定「meta 面与 data 面是同一个可信服务端」。

**机制（Data-Access Capability，DAC）**：给两服务配一把**共享 HMAC 密钥 K**（hex，`openssl rand -hex 32`），`mount` 侧无需配置：

```bash
# 两服务同值 K；客户端照常挂载，能力在握手间自动流转
$Y meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token s3cr3t --data-access-key "$K"
$Y data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token s3cr3t --data-access-key "$K"
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token s3cr3t -m /mnt/alice
```

流转：`meta-server` 每接受一次 `M_OPEN`，就用 K 签一枚能力串（`<expiry>.<hex(HMAC-SHA256_K(expiry))>`）塞进 ack 尾字节；客户端（`RemoteMeta`）存下它，`mount` 把它转发给数据面，客户端（`RemoteBackend`）在每次 `OP_OPEN` 回放到 `data-server`；开了 `--data-access-key` 的 `data-server` 用同一个 K 校验，校验不过直接 `EACCES` 拒开。**rogue meta 没有 K**，签不出合法能力，其挂载即便握着正确 token 也打不开诚实 data-server——这就是被闭合的那一环。

**生命周期**：`meta-server --data-access-ttl SECS`（默认 `0`）控制能力有效期。`0` 签**永不过期**的能力，让长挂载在 data-server 重启/重连时不被半路切断（默认，兼容性最好）；非零 TTL 每次 `M_OPEN` 盖 `now+TTL`，把重放窗口收紧，代价是过期后要重挂——供更严格的部署。

**默认关闭 = 帧里无能力字段**：两服务都不给 `--data-access-key` 时，ack 不带能力、`OP_OPEN` 不带该字段也不校验（对端忽略尾字段，开与不开的能力端点互通）。开启任一侧而另一侧密钥不匹配，会 fail-closed 拒开；hex 非法则服务拒绝启动。

> ⚠ **诚实边界**：DAC 是「**经过真 meta 准入的证明**」（meta↔data 的通道绑定 / channel-binding），**不是 per-view 的数据 ACL**。它绑定的是「这次数据访问源自一次合法 meta 准入」，能力串**不编码视图**——因为数据面是扁平 KV，`OP_OPEN` 的 key 本就不带视图归属，data-server 无从按视图判定。所以：它能挡住「rogue meta 武装客户端去打诚实 data-server」，但**不能**替代 §6.1 的 `--view` 绑定 key 去做「某调用方只能碰某棵视图」的细粒度隔离——后者仍由 meta 面的 `--require-api-key` + `--view`/`--ro` 强制。要真正的按视图内容隔离，仍需独立视图 + 独立 data 存储根。源码与判定语义见 `grovefs::remote::dac`，端到端验证见 `tests/meta_roundtrip.rs::genuine_meta_arms_data_but_rogue_meta_does_not`。

### 6.2 PostgreSQL 元数据后端（可选）

`meta-server` 默认将权威 view 树存在 embedded SQLite（一 view 一 `<meta-dir>/meta/<view>/<view>.db`）；可将它切为 PostgreSQL：

```bash
$Y meta-server --meta-store postgres://user:pw@10.0.0.9:5432/grovefs --listen 0.0.0.0:50110   # PG 下不需要 --meta-dir：权威树与控制面都在库里
```

客户端挂载只多一个引导参数(`--manager HOST:PORT --roster-key-file F`),线协议不变。服务端内部将每个 view 映射到一个 `grovefs_v_<hex(view)>` schema（hex 保证 identifier 安全、注入无关）,根节点固定 id=1,`ROOT_INO` 与 SQLite 行为一致。建表为幂等 `CREATE ... IF NOT EXISTS`,无需预迁移脚本。rename/unlink/lock 等需多语句原子性的 op 走显式事务。

**注意**：
- **与自研 HA 不兼容**：任一非 SQLite 档（`--meta-store postgres://…` 或 `--meta-store treedb://…`）+ `--role standby` / `--peer` / `--witness` 都会在启动时 fail-fast，报错原文点名那个 scheme（`VACUUM INTO` 快照转发仅适用于 SQLite）。PG 高可用请交给 **PostgreSQL 自身的流复制 / logical replication / PITR**——本来就比文件快照更强；treedb 档则由**引擎自己的 WAL 与快照**恢复，`meta-server` 单实例跑（该档未实现原生快照转发）。
- **删视图是一条命令**：`view --meta-store postgres://… rm --name V --base --data-dir R` 在**一个事务**里逐 key 减 `grovefs_refs.holders`（归零即删除）再 `DROP SCHEMA … CASCADE`，提交后回收无人持有的 `blocks/` 对象；`refs --meta-store … rebuild` 在静止时按存活树重算整本账。PG 的 DDL 是事务性的，所以这一档不存在 SQLite 档“删 db → 重建账本”的中间态（§15.8）。
- **空闲视图自动释放连接（两层，各管一件事）**：**第一层收回连接、留着引擎**——每个被挂载过的视图在 meta-server 里常驻一套 PG 引擎池，池的形状是**暖地板 + 保留上限**两条线：`--pg-write-pool`/`--pg-read-pool`（默认 8 / 4，env `GROVEFS_PG_WRITE_POOL`/`GROVEFS_PG_READ_POOL`）是地板，引擎 open 时预填且**永不回收**；`--pg-write-pool-max`/`--pg-read-pool-max`（默认 = 地板）是上限，突发时池空会按需临时建连，归还时最多保留到上限、超出即关。视图静默超过 `--pg-pool-idle-secs`（默认 60s，`0` 关闭）后，回收线程从**最久未用的一端**把高出地板的连接逐个摘掉，遇到窗口内的连接就停（滞回，不会把刚用过的摘走）。**第二层收回整台引擎**——`meta-server --engine-idle-secs N`（默认 300，`0` 关闭）在视图的最后一个挂载会话结束且静默 N 秒后回收引擎，连接全部关闭；下次访问自动重开，客户端无感（`evict` 套件实证：6 视图 76 连接 → 卸载回收后 4）。两层的分工正是第一层存在的理由：挂载会话计数**钉住引擎**，所以「挂着但没人读写」的视图第二层永远收不掉，现在它只占地板。
- **连接数规划公式**：`max_connections ≥ 活跃物理树数 × (写地板 + 读地板) + 保留的突发 + 运维连接`。默认档地板 = 上限（8 写 + 4 读），一个活跃视图恒占 12 条（`test_pg.sh` 第 9 节以「未声明视图仍 12 条」断言钉住）。**公式里的「运维连接」按进程计，不按表计**：一个 `meta-server` 对一个控制面库常驻 **1** 条连接（视图定义 / 密钥 / 网页账号三家共用同一把池，突发时最多留 4 条、归还即关），分片放置表按需用自己的会话（无挂载时 0 条，挂载后常驻至多 2 条；它的会话带 2s `statement_timeout`，与控制面不同形状，故不同池）；实测一台带分片环、无挂载的实例，该库空闲后端数为 1（`tests/control_pool.rs` 以三家 + 第四家消费者钉住同一个数）。把地板调低、上限保持，同台架实测（`.build-bin/probe_pool_floor.sh`，每配置 2–3 轮；连接数用 `pg_stat_activity` 只数该探测专用的新建库并减基线，别套件的连接不会混进来）：

  | 配置 | 写/读 地板:上限 | create-heavy（4 挂载 × 8 线程，8s） | 突发峰值连接 | burst 后保留 | 窗口过后 | 稳态 1 挂载 × 2 线程 |
  |---|---|---|---|---|---|---|
  | `default`（无 flag） | 8:8 / 4:4 | 3,842 / 4,000 ops/s | 30–31 | 12 | 12 | 空闲 12 条 |
  | `elastic` | 2:8 / 1:4 | 3,991 / 3,827 ops/s | 31–33 | 12 | **3** | 空闲 **3** 条 |
  | `tight`（地板 = 上限，直接调小池） | 2:2 / 1:1 | 2,064 / 2,056 ops/s（**−47%**） | 13 | 3 | 3 | 空闲 3 条 |

  `elastic` 与 `default` 的吞吐差值在轮间抖动内（两轮互有高低），也就是说**空闲视图从 12 条降到 3 条没有可测的吞吐代价**；`tight` 用同样的 3 条地板却掉近一半，因为突发里每次超出都要重付 connect + SERIALIZABLE pragma + prepared 重解析——这就是「地板/上限分离」相对「调小池」的净收益。稳态三档 + 一个只加读地板的对照（`r4`：2:8 / 4:4，空闲 6 条）的客户端 `remeta.rpc` 分位同样互在噪声内（三轮 p50 273–324µs、p99 1,318–1,580µs，ops 差值 <10% 且方向不稳定），**没有证据表明收回读地板伤尾延**，也没有证据表明把读地板补回 4 条能换来什么。诚实边界：① 上限不是硬并发闸门——突发峰值实测 31–33 条远超上限 12，因为 32 个在途写线程池空时按需建连，所以容量要按「地板 + 突发并发」算；② 视图级窗口的实际节拍受进程 sweep 约束（sweep 每 `min(engine_idle/2, idle/2)` 秒醒一次，夹在 1–60s），默认档最坏 60s 窗口 + 30s 节拍 ≈ 90s 才摘；③ 上表用 6s 窗口是为了让探针等得起，生产默认 60s。
- **视图级覆盖：`grovefs view pool`**（只改某个视图，不动整个进程）：

  ```bash
  grovefs view --meta-store postgres://… pool --view lab --write 1:4 --read 1:2 --idle-secs 5
  view 'lab' pool bounds: write 1:4  read 1:2  reap-after 5s
    takes effect on the view's NEXT engine open: unmount it, or wait out --engine-idle-secs — a live mount keeps the pool it already holds (…)
  grovefs view --meta-store postgres://… pool --view lab          # 裸跑 = 查看
  grovefs view --meta-store postgres://… pool --view lab --inherit  # 删掉覆盖，回到跟随进程
  ```

  这五条声明写在**视图自己 schema 的 `ctrl` 表**里（`pg_write_warm`/`pg_write_max`/`pg_read_warm`/`pg_read_max`/`pg_pool_idle_secs`），因此：随 `view move` 一起迁移，不额外建表、不打扰单实例部署的零查询路径，也不把任何凭据写进库。`--write N:M` 里 `M < N` 直接拒绝（`error: ceiling 2 is below floor 8 — the floor is always retained, raise the ceiling or drop it`），未建过的视图名也拒绝——**绝不会因为打错名字顺手 mint 一个 schema**。生效时机是视图的下一次引擎 open：`meta-server` 打开引擎时先读视图声明、再按视图自己的地板预填（不会先把进程地板拨满再等回收），读不到或读法不合法就静默沿用进程默认（fail-safe）。fork 型视图是这条命令的主用户：内容写被 `EROFS` 挡住（§3.4.1），写地板 1–2 条足够，而 `view fork`/`import` 突发仍能爬到上限。
- **写路径也缓存 prepared statement**：读路径每连接缓存 ≤16 条（上面 §8），写路径对等——每个写连接缓存 ≤32 条（`WRITE_STMT_CACHE_CAP`，`INSERT`/按名 `lookup`/`DELETE`/`SET ino`/四种 `setattr`/`rename`/锁 op/三条账本语句）。`tokio-postgres`/`postgres` 0.19 **没有** `prepare_cached`，所以缓存是自建的：`WriteConn` 持有 `HashMap<String, Statement>`，`WriteTx` 用固有方法遮蔽 `Transaction::query/execute`，**事务体内的 SQL 一字不改**即命中缓存；预编译语句在 `COMMIT`/`ROLLBACK` 后仍存活（实测），只有 DDL 改了结果类型才会报 `0A000`，此时驱逐该条并回落一次 unnamed。实测（`bench_pg_conc.sh`，N∈{1,4,8}、T=8、6s、默认 `sync_commit=on`，两轮）：FUSE 台架写吞吐 **3,048–3,118 / 4,784–5,202 / 4,518–4,680 ops/s**；缓存是代码内置的（`WRITE_STMT_CACHE_CAP`，没有开关），对照组是同台架、同一 op 序列、无缓存构建的读数 **2,556–2,577 / 4,131–4,200 / 3,350–3,497**，单连接一次事务 577–670µs → 316–330µs，即 N=1 +18–21%、N=4 +15–24%、N=8 **+30–36%**，叠加 `GROVEFS_PG_SYNC_COMMIT=off` 只在 N=4 稳定有益（5,225 → 6,142，+18%；N=1/N=8 在抖动内，见 §8）；争用用例 180/180 单一赢家，`test_pg.sh` 95/95。
- **多个 PG 实例：实例注册表 + 视图放置（解决连接数上限）**：PG 档每活跃视图默认占 12 条连接（8 写 + 4 读；把地板调低后按「写地板 + 读地板」计，见上面两条），单个 PG 集群能同时存活的视图数被封在 `max_connections` 里；多实例扩容的答案是**把不同视图放到不同数据库上**（一个视图的树永远只落在一个实例上，不复制），容量随实例数线性增长。`--meta-store` 两种写法：内联逗号列表 `postgres://…/db1,postgres://…/db2`（自动命名 `pg1..pgN`，名字只在列表顺序不变时稳定，适合不再增长的小集合）或 **`file:` 实例注册表**（推荐；每行两种写法之一：`名字 = postgres://…` 的 URI 行，或 `名字 | 主机[:端口] | 账号 | 口令 | 库名` 的字段行）：

  ```text
  # /etc/grovefs/instances.conf  — 每行 `名字 = postgres://…` 或 `名字 | 主机[:端口] | 账号 | 口令 | 库名`；`#` 注释；第一条 = 控制面
  main  = postgres://grove:pw@10.0.0.1:5433/grovefs
  team1 | 10.0.0.2:5433 | grove | pw | grovefs
  ```

  注册表把凭据留在文件里（不进 argv、不进 journal、不进库——放置表只存**名字**），并给每个实例一个稳定名字供放置表引用。字段行与 URI 行等价：实例名限 1–24 字节的 `[A-Za-z0-9_-]`，地址是裸 `host[:port]`（不写 `postgres://`，`/ @ ? #` 与空白非法，裸 IPv6 要加 `[]`），省端口即 5432，口令按 RFC3986 百分号编码（`@` `:` `/` `%` 必须转义）；任一行的坏字段都在**行号**上报错并拒绝启动——不会把一行解析失败的注册表当成少了一个实例继续跑。注册表读不了 = fail-fast 拒绝启动，绝不静默降级；meta-server 启动横幅会打印 `N PG instance(s) [main, team1] — control plane on 'main'`（只有名字，没有 URI）。

  **记录各存在哪里（全貌与逐表结构见 docs/docs.md §24.2/§24.3）**：PG 档只有元数据入库——控制面实例（注册表首条，代码 `PgBook::control()`）独占 `grovefs_control.*`（`view_defs` / `api_keys` / `mcp_calls` / `view_placement` / `web_accounts` / `web_grants`）；每个实例（含控制面）各持一本 `grovefs_refs.holders` 账本，外加落在它上面的那些 `grovefs_v_<hex>` schema——每个物理树 schema 里就三张表：`node`（节点元数据，根行钉死 id=1）、`ctrl`（`epoch` + 五条连接池声明键 `POOL_CTRL_KEYS`，随 `view move` 一起搬）、`locks`（POSIX 记录锁），DDL 由 `ensure_schema` 在引擎 open 时幂等建立。schema 名 = `grovefs_v_` + 视图名原始字节的 lowercase hex（`schema_for`）：字符集收敛到 `[0-9a-f]`，无法用引号/点伪造（注入面在编码这一步就被掐掉），PG 63 字节标识符上限换算成视图名 ≤ 25 字节、超长点名拒绝。内容字节从不进 PG，仍逐 data-server 各存各的 `blocks/`；派生视图/别名不占 schema、不开引擎，连接成本为 0（计费口径是「活跃物理树 × 地板」）。

  **放置**：`view create` 自动选**放置数最少**的实例（并列取注册表顺序）；`view create --pg-instance team1` 显式钉住（管理台「新建基视图」的下拉做同一个决定，§3.5.3；`view move` 是另一个改写放置行的入口，见下）；fork 默认跟随基视图（**`view fork --pg-instance S`** 可把树钉到另一个实例：放置行两列 `instance` / `ledger_instance`，后者指回基视图所在实例，见 §3.4.1）、`import` 自动放置、`view rm` 忘记放置行。放置表 `grovefs_control.view_placement` 在控制面实例上，`write`/`delete` 与控制面 DDL 同一把 advisory lock 序列化。**挂载怎么找到对库**：客户端永远只连 meta-server，不感知实例——meta-server 在 `M_OPEN` 时经放置表把视图解析到实例，由**服务端**向各实例扇出 PG 连接（所以担心的「都经一个服务的负载」只是元数据 RPC 负载，本来就是轻量路径；PG 连接不是经它中转的，是它替你选路）。视图→实例的解析顺序：放置行 → **扩容自愈**（无行但 schema 在控制面实例上 = 单实例升注册表前的旧视图，pin 回原库一次）→ 老哈希分片部署的 FNV-1a 回退（见 `probe_pg_shard.sh`）；控制面不可达时**拒绝而非猜**——猜错库会种下没人再找得到的 schema。单 URI 原样透传，一实例部署零额外查询。

  语义不变量：`view list` 跨实例合并；`refs --meta-store … rebuild` **逐实例重算后求和**（跨库 fork 只计入账本所在实例，替它在树所在库写的行被清掉）；服务端 `gc`（`gc.scan`/`gc.apply`）**跨实例并集扫描**，所有实例的账本与树都数完才判孤儿；**fork 可以跨实例，graft 不行**——`view fork --pg-instance` 的整树复制走「源库 RepeatableRead 快照 → 目标库单事务逐行写入」，源与目标各连各库、失败即 `DROP` 回滚，账本持有回基视图所在实例；`graft` 只在一个库内复制名字，跨库 fork 与它的基视图都会被点名拒绝而不是连错服务器。给实例集合加一台机器**不影响**已放置视图的落点（放置行说了算），只影响新视图的均衡。

  边界（刻意如此）：① **一个实例 = 一份独立的「元数据 + 内容」域**——`grovefs_refs.holders` 账本在每个实例里各有一本（SQL 事务不能跨库），但每条共享都有唯一的记账家：同库 fork 记同库，跨库 fork 的持有记回基视图所在实例（放置行 `ledger_instance` 指路）；`graft` 拒绝跨实例对，不会留下无账的共享——每本账对它能看到的所有共享都是完备的（与树写同事务），所以每实例必须配自己的 data-server；② 容量公式：`Σ实例 (max_connections − 运维余量) / (写地板 + 读地板)`（默认档即 `/ 12`）个同时存活视图——**同一集群建第二个库不提升容量**（`max_connections` 是 per cluster process），真实扩容是独立 PG 进程/主机；③ 基视图删文件后引用失效问题不存在（派生/别名与基同实例；跨库 fork 的持有记在基视图所在实例，基视图的删除与持有归零仍同库同事务判定）；④ **高可用按实例各管各的**：流复制 / PITR 逐实例独立配置，GroveFS 不做跨实例故障转移；控制面实例另承载放置表与控制面表，搬动它是手工操作（`pg_dump` 迁表 + 改注册表首行，见 docs/docs.md §24.7）。

  **切换机制：把已存在的视图搬到另一实例（`view move`）**——放置只在创建时自动选，事后调整用这条命令：

  ```bash
  $Y view --meta-store file:/etc/grovefs/instances.conf move --view V --pg-instance team1
  $Y view --meta-store file:/etc/grovefs/instances.conf move --view V --pg-instance team1 --keep-source   # 源留作回滚点
  ```

  四步切换（snapshot → build → flip → retire）：① 对源 schema 做 RepeatableRead 快照导出（挂载仍在写也不撕裂）；② 在目标实例建副本并按 dump 头部行数自验（**不触碰放置**——失败时没有任何观察得到的变化）；③ 改写放置行，这是**唯一原子切换点**（与控制面 DDL 同一把 advisory lock；此步失败会把刚建的副本 `DROP SCHEMA CASCADE` 回滚，重试安全）；④ 默认退役源（schema + 它的账本持有，一个事务）——除非 `--keep-source`。全程 **metadata only**：内容字节留在各自 data 域不动（gc 跨实例并集扫描账本，源域字节不判孤儿）；挂载客户端无感，下次 `M_OPEN` 即路由到新家。

  回退路径：`--keep-source` 留下的源 schema 就是回滚点——对同一视图反向 `move` 回原实例即可。反向 move 识别到目标已有同名 schema **且行数匹配**时跳过建树直接切行（幂等复用），所以回滚不复制数据、只动一次放置行。确认稳定后想清理残源：再来一次不带 `--keep-source` 的 move 或直接 `rm`（源 schema 已无放置行指向，不会双活）。

  守卫与边界：视图挂载中拒绝（先卸载；其他机器上挂载的要自己静默）；必须在存储机上跑（带 `--control-server` 拒绝）；SQLite 档拒绝（每视图本来就只有一个家）；alias/derived 拒绝（它们不拥有树）；**同库 fork 可以搬，但基视图不跟随**——搬家后的 fork 与基视图分属两实例，后续 `graft` 这一对会被跨实例拒绝（§6.2 边界①的推论，搬家前想清楚）；**跨库 fork（`view fork --pg-instance`）本身不可搬**——树与账本分署两实例，树挪走删除路径就咨询不到它的持有，`view move` 会点名它拒绝（要换落点就 `view rm` 后重新 fork），它的基视图也被同一条依赖挡住。

  扩容全流程串起来：① 新 PG 实例装好库与账号；② 注册表文件加一行；③ 重启 meta-server（横幅报新实例清单）；④ 此后**新视图**自动向新机器均衡，**旧视图原地不动**（放置行/自愈 pin 说了算）；⑤ 想把热点视图搬过去减负，用上面的 `view move`。给实例集合加机器不影响已放置视图，容量只随新视图增长。

  取证：哈希路由机制（`.build-bin/probe_pg_shard.sh`，两库 8 视图：schema「一个且仅一个」、同一 meta-server 服务两侧、跨分片不串账）；注册表与放置 + 切换机制（`test_pg.sh` 第 8 节 55 项断言：横幅报两实例、自动放置落 main、`--pg-instance team` 落 team 库、跨实例挂载经**同一** meta-server 读写成功、rm 后 schema 与放置行同清、未知实例名拒绝；move 四步实测——main→team 切换且源 schema 消失、already-lives 拒绝并点名状态、搬回成功、`--keep-source` 残留 schema=1、rollback 复用副本只切行、搬家后挂载写读全通）；解析/放置纯逻辑 13 条单测（`shard_tests`：注册表解析与错误行号、单实例直传、控制面钉首条、控制面不可达拒绝、自动命名、后端判定）。
- 为什么不提供 Redis：K/V+TTL 与视图树不同构（事务/行锁/多列索引都是自然需要,硬塞只会同实例重建一个更弱的 PG）。
- 分场景的可执行命令（本机验证 / 生产 systemd / 巡检 / 备份恢复 / 删视图 / 能力边界）见 **§15.3–§15.9**。

---

## 7. 只读挂载

```bash
$Y mount --view alice --mountpoint /mnt/alice_ro --manager 127.0.0.1:50055 --roster-key-file ~/roster.key --ro
```
所有写操作(create/write/mkdir/unlink/rename/chmod/truncate 等)返回 `EROFS`(内核 `MS_RDONLY` + 文件系统侧守卫双保险)。适合分发/归档视图。

### 7.1 两处「看起来是 POSIX 但不是」的边界(实测确证)

- **权限位存储、显示、不强制**:`chmod`/`ls -l` 如实记录与回显 `node.mode`,但挂载准入**不看树内 mode**——同 uid 对 `chmod 444` 的文件追加写仍 `rc=0` 且字节落盘(`echo more >>` 后回读含新行;实测集群挂载——本机回环上的 `meta-server` + `data-server`)。真正的访问控制是:服务端 token/API key(§6)、`--ro` 挂载(上节)、`allow_other` 与否决定的挂载可见性;`blocks/` 的文件权限只约束**能直连存储机/data-server 的进程**,约束不了任何一个已经拿到挂载点的合法客户端。**不要把 `chmod` 当视图内的隔离手段**;跨 uid 读被拒是 FUSE 挂载可见性(未开 `allow_other` 时其他用户根本看不到挂载点),不是 mode 在起作用。
- **稀疏洞不省盘**:后端按完整对象存字节,`truncate -s 1M` 扩洞实际占满 1 MiB(`stat` 回显 `size=1048576 blocks=2048`,即 `st_blocks*512 == st_size`,无洞)。不要指望稀疏镜像文件(qcow2 等)少占网络/磁盘;需省空间先压缩/转置格式再导入。

两处均为当前版本设计取舍(对象存储模型不维护 extents,准入不走 POSIX mode 检查路径),列入遗留观察项(§5-1/§5-2),不影响数据完整性。

---

## 8. 性能旋钮

- `--threads N`(默认 4):FUSE 并发派发工作线程,每线程独立 `/dev/fuse` fd(`clone_fd`,Linux 4.5+)。`0` = 单线程模式(可作 A/B 对照)。运行内核低于 4.5 时自动退回单工作线程(不硬失败)。
- 客户端大 IO 自动分块并行:读 ≥1MiB 按 1MiB 切片并发,写 ≥4MiB 分片并发(零协议改动)。**但这两枚阈值是「单次后端调用」尺度的,不是「大文件」尺度的,而挂载上的单次调用尺寸由内核定、不由应用定**:本机(5.4 + fuser 0.18,`MAX_PAGES` 已协商)在挂载上加 `--stats`、读 `.grove-stats` 控制节点实测(观测的是内核挂载那侧——客户端 shell 本身没有 `--stats`,但它链的是同一份 `src/remote/client.rs` 与同一个 fuser),一条挂载 READ 恒为 **128 KiB**——`dd bs` 从 128k 一路加到 4M,每 8 MiB 数据都是 65 次 `io.remote.read_rtt`、`io.remote.chunked` 全程 **0**;挂载上的写回调为 **1 MiB**(挂载自己要求 4 MiB,页上限把它夹住)。**所以在挂载点里读一个大文件不会走分片并发**,它的并发来自内核 readahead 与 `--threads`;分片路径服务的是把整段多兆直接交给 `StorageBackend` 的调用方(把库嵌进自己进程的那类,以及 `ShardedBackend` 的 16 MiB 条带片),正确性由 `tests/remote_roundtrip.rs` 门住(切片顺序、越 EOF 截短、洞按零填充、单片失败整体上抛)。想让用户侧的大文件读真的变快,可动的是链路、就近部署与 `--threads`/条带,而不是这两枚阈值。
- **小文件批量创建:一次挂载 = 一次 RPC = 服务端一次提交**:同一父目录里的 `create` 被内核父 inode 锁串行化,所以「多线程建文件」的并行只可能落在**不同父目录**上(`cp -r`/`tar -x` 展开多层子树就是这种形状),而这正是唯一有并行收益的场景。**挂载上没有客户端组提交**——客户端不持有权威树,也无从把 N 个请求折成一笔事务,并批只会把一次 RPC 的延迟摊到 N 个操作上而不减少提交数。`MetaEngine::create_nodes_batch`/`unlink_nodes_batch`（引擎级能力:调用方把整批交给引擎，一次 ledger 锁 + 一次 `BEGIN IMMEDIATE` 提交整队，批长 1 就是单条；批内重名/「目录非空」只废那一条，不连带兄弟项）因此是**引擎级 API**,给把库嵌进自己进程的调用方;引擎级微基准(同一事务、同一批语句,N=1200)单条 create **83µs/行**、组 3 **38µs/行**、组 8 **25µs/行**。这条路径上另一项固定成本也早已消掉:CREATE/UNLINK/账本那几段 SQL 常驻连接(`prepare_cached`),不再每行现场解析。还有一项与 batching 无关的观测:开了 `WRITEBACK_CACHE` 的挂载在 close 时回填 size 与 mtime,若与库里已存的值相同(同一长度、同一个 epoch 秒)就**不产生写事务**——`mtime` 只有 epoch 秒精度,同秒回写同一值只是放大。集群档的并发曲线见下面两条实测。
- **并行删除**:与创建同一口径——挂载上不并批,收益来自**提交在服务端重叠**:SQLite 的写仍串行在同一权威连接上,但 WAL 让并发提交的 fsync 互相重叠,每个 op 也不必再等别人那一笔;字节回收(`backend.remove`)本来就在 data-server 那个进程里做。同一挂载点、`--threads 16`、每线程一个父目录、每线程 400 个文件(python 驱动,`.build-bin/probe_unlink_cluster.sh`):T=1 **2,082** / T=2 **4,270** / T=4 **5,062** / T=8 **5,120** / T=16 **5,767** 文件/s;单线程 `rm` 2000 个小文件 **3,013 文件/s**(`meta.unlink` p50 **101µs**、mean 126µs)。两个数字来自不同的驱动形状(父目录新建、批量长度、进程内循环),只比同档内的斜率。批事务作为**引擎能力**仍然成立:同一事务删 N 行(N=2400)批 1/2/4/8/16 = **53.9 / 30.0 / 18.7 / 13.2 / 10.8 µs/行**。
- **一次 `create` 到底花在哪（SQLite 档,`--stats` 拆解）**：集群档（本机回环上的 `meta-server` + `data-server`）、N=2000、同一 fresh 视图三臂对照，`--stats` 在**客户端**采样，所以读到的是端到端往返：**建一个只命名不写字节的文件 0.281ms/op**（3,560 ops/s，`meta.create` p50 127µs、`remeta.rpc` p50 86µs）、**`mkdir` 0.211ms**（4,741 ops/s，p50 117µs）、**`utime` 0.391ms**（2,561 ops/s，`meta.setattr` p50 109µs）。前两条每 op 两个 RPC（`M_CREATE` 回包内联刚提交的那一行，省掉补一次 `M_GETATTR`），`utime` 四个（`lookup` + 两次 `getattr` + `M_SETTIMES`）——所以 `mkdir → utime` 的差主要是**往返次数**，而 `file − mkdir ≈ 70µs` 才是 data_ref 命名 + 跨视图账本那笔服务端工作。**`create` 不碰数据面**：名字落库即返回，后端对象由首次 `write`/`truncate` 现开（各自的 `O_CREAT`），所以「只建不写」的创建（`touch`、空文件树 `cp -r`）既不付一次 open/close、也不占一个缓存 fd。语义不变量不变：未写过的文件 `getattr`/`read` 都是 0 字节（对象不存在 **就是** 空文件）、`fsync` 成功、`unlink` 只删名字（账本里没有对象可回收），`du` 计 0 字节、`gc` 无孤儿可清。故障面也因此更干净：`data-server` 不可达时 `touch` 照样成功（名字只过元数据面），第一个真正跨数据面的 op 才报错——`fsync` 拿到 `EIO`（`resilience` 套件断言这两半；没 `fsync` 的写本就停在页缓存里，应用侧本来看不到这次故障）。「只建不写」的并发曲线（同一挂载点、每线程一个父目录、`--threads 16`，files/s）：T=1 **3,201** / T=2 **6,329** / T=4 **8,683** / T=8 **4,846** / T=16 **4,640**——T≤4 是提交重叠的净收益，T≥8 起单写连接与 RPC 线程排队把增益抵掉；把服务端的暖读地板抬到 8 不改变这个形状（同臂 **3,213 / 6,344 / 4,864 / 6,101 / 4,337**），因为瓶颈在写侧、不在读池。**SQL 语句不是大头，卷上的提交与 fsync 才是**：同卷同 pragma 用 raw SQLite 打「一条 INSERT + 一条账本 INSERT + 一次 COMMIT」（`.build-bin/probe_wal_modes.sh`，每档 N=500，`/data` 是 xfs，libsqlite3 3.31.1）——`WAL+NORMAL` 每次提交 **p50 46µs / mean 404µs**（中位数里没有 fsync；均值与 `meta.create` 偶发的尾刺都由周期 checkpoint 的 fsync 贡献，2,470 commits/s），`synchronous=OFF` **p50 30µs / mean 55µs**（18,159/s），`synchronous=FULL` **p50 16.7ms**（每次提交都 fsync，53/s），`journal_mode=DELETE+NORMAL` **p50 20.5ms**（37/s）；同一段代码放 tmpfs 上全部塌到 **~26µs**（37k/s）——fsync 就是那个数量级差。所以这一档**不提供 `synchronous=OFF` 这类降耐久旋钮**：它能快 3–7×，但代价是「提交返回后仍可能回滚」而不是「只丢最近几个提交」，与本节其余档位的耐久口径不一致。要更快就换介质或换后端（PG 写并行见 §6.2），而不是降耐久。脚本：`.build-bin/probe_sqlite_create_breakdown.sh`、`.build-bin/probe_wal_modes.sh`。
- **元数据读并行**(SQLite 写不并行;PG 写并行见 §6.2):每个视图的 `MetaEngine` 除单条权威写连接外持一池暖读连接——**默认暖 1 条**(`READ_POOL_SIZE = 1`,一条空闲读连接约 3 个 fd)、突发**按需保留至 8 条**(`READ_POOL_RETAIN = 8`,实测收益在 ~8 个并发读者之后压平);env `GROVEFS_SQLITE_READ_POOL` 抬的是**暖连接地板**,保留天花板取两者较大,`0` 完全关池;池空时按需开、用完归还,超过天花板就关掉。这条池长在**服务端存储引擎**上(以及把库嵌进自己进程的调用方)——挂载进程里没有引擎,所以 `meta-server` 的并发 RPC 处理器各走自己后端的池、互不等待。`lookup`/`getattr`/`readdir` 与 nlink 解析走池,因此同视图并发读不必排在写锁后面;SQLite **写仍串行在同一权威连接上**(单写者语义不变),PG 写则另走 SERIALIZABLE 写池(§6.2)。池连接按 WAL 读事务读已提交数据,自己的写立刻可见(`cargo test` 内 `reads_through_the_pool_observe_committed_writes` 钉住这一点)。HA 备机/只读打开的引擎不预开池,首次读按需建立并归还,同样有界。PG 引擎(`PgEngine`)同样持一条对等的 `PG_READ_POOL_SIZE = 4` 只读连接**暖地板**(`GROVEFS_PG_READ_POOL`;`GROVEFS_PG_READ_POOL_MAX` 只定突发保留上限,默认 = 地板,§6.2),按 PG 事务读已提交数据,取不到只读连接时回退写连接以如实暴露故障,且每条读连接缓存自己的 prepared statement(每连接 ≤ 16 条:lookup/getattr/两个 readdir 页/锁探测/epoch 读),不再每次读都发 unnamed 语句让 PG 重解析重规划——同一挂载点 `--no-cache` 下连续 `stat` 实测 **0.358–0.360 ms/op**(≈2.79k/s,`.build-bin/probe_pg_read.sh`);写侧 PG 另由 `PG_WRITE_POOL_SIZE = 8` 的 SERIALIZABLE 写池并行提交(§6.2)。
- **PG 提交耐久档**（`GROVEFS_PG_SYNC_COMMIT=off`，默认 `on`）:PG 写连接在会话级执行 `SET synchronous_commit = off`，COMMIT 返回时不再等本地 WAL 落盘。同台架对照（`bench_pg_conc.sh`，N∈{1,4,8}、T=8、6s，写语句缓存已在位）：**3,305 / 5,225 / 4,284 → 3,194 / 6,142 / 4,180 ops/s**——唯一稳定的收益是 **N=4（写池打满）的 +18%**，N=1/N=8 落在单点抖动内（−3% / −2%；更早一轮同样的格局是 N=4 独赢 +29%）。代价是**崩溃可丢最近若干已提交事务**，且配了 `synchronous_standby_names` 时也不再等备机确认——承诺 RPO=0 的部署必须留默认 `on`。SSI 隔离、跨视图账本、治理不变量与 `--sync-repl` 快照转发都不受影响（后者与 PG 后端本就互斥）；默认档下 `test_pg.sh` 与 `GROVEFS_PG_SYNC_COMMIT=off` 下各 95/95 通过。
- **目录列举分页 + READDIRPLUS**(不带开关即生效):`MetaProvider::readdir_page(parent, offset, limit)` 在 SQLite 与 PG 引擎里都下推成 SQL 页,FUSE 回调按几何块（READDIRPLUS 32→1024、普通 READDIR 128→1024）流式填回复缓冲,因此一个内核 READDIR/READDIRPLUS 请求付 `O(缓冲)` 而不是 `O(整棵目录)`;属性随目录项一次带回(内核 ≥4.6 的 `FUSE_DO_READDIRPLUS`,与上面能力位分属不同的 all-or-nothing 协商组,内核不支持则自然回退普通 READDIR)。三处关键实现:① **keyset 续读**——内核在「回复缓冲填满处」续读,偏移量与我们的页边界对不上,所以每 32 行记一个游标 `(parent, n) -> 第 n-1 行的名字`:任意续读先 `WHERE parent_id=? AND name>? ORDER BY name LIMIT n` 定位,再在内存丢掉不足 32 行的前缀;OFFSET 只作没有游标时(seekdir、游标被清)的回落,任何名字变更(create/unlink/rename/link)立即清空游标,绝不返回旧顺序。② **查询计划钉死**——列表 SQL 都带一个恒真的 `name>''`(名字不可能为空),它只负责把计划钉在 `UNIQUE(parent_id,name)` 上;否则 SQLite 会退到 `(parent_id,is_dir)` 前缀索引 + 临时 B 树排序,一次 OFFSET 页 13–55ms。③ **目录 nlink 走覆盖索引**——`getattr` 与 READDIRPLUS 的 `.`/`..` 要算目录 nlink(`2 + 子目录数`),靠 `idx_node_parent_kind(parent_id, is_dir)` 做纯索引扫描,100k 子项 **0.02ms**(逐行回表要 9.6ms/次,而且每个回复都要算)。实测(集群档:本机回环上的 `meta-server` + `data-server`,同一挂载点、每趟新挂载、内核 dentry 缓存为空,`.build-bin/probe_readdir_cluster.sh`):5001 条目录 `ls -l` **0.270–0.274s**(`--no-readdirplus` 只留分页 **0.575–0.629s**,两份输出排序后逐字节相同);10,002 条目录 `ls -f` **0.116s**、`ls -l` **0.547s**;100,002 条目录 `ls -f` **0.925s**、同一目录的 fork 视图 **1.156s**、100 条规则的透镜 **1.612s**(TTL 内重读 **0.429s**)。
- **作用范围**(与上条同口径):只读连接池与 SQL 分页都长在**服务端存储引擎**上——SQLite `MetaEngine`(暖 1 条读连接、突发保留至 8)、PG `PgEngine`(4 条只读连接暖地板,各自缓存 prepared statement)、treedb 引擎(用它自己的 offset/limit 做 readdir);两者均可用 `GROVEFS_SQLITE_READ_POOL` / `GROVEFS_PG_READ_POOL` 调宽地板。客户端一侧拿到的是 `M_READDIRP` 帧的下推:`offset/limit` 交给服务端,服务端在自己的只读池上跑那一页,客户端每个内核缓冲只取一页并协商 PLUS。一个 store 能不能分页由 `M_OPEN` ack 第 2 字节(活引擎的 `supports_paged_readdir()`)告知客户端,客户端不猜。`--layout`/派生视图的 `LayoutMeta` 也覆写了 `readdir_page`:它把「按规则裁剪后的形状」**按父目录物化一份**(最多 4 个目录 / 40 万行,TTL 2s),每个内核缓冲只切一片——所以 100k + 100 规则首次 1.612s、TTL 内重读 0.429s;超过 40 万行的大目录仍逐缓冲现算(正确,只是不缓存)。物化即缓存,因此**必须由失效推送经 `flush_listing` 一并 flush**,否则新鲜度会被压回 TTL 量级(`disp_fresh` 套件就是这条契约的门)。元数据**写**并行只在 PG 后端(单集群内 SERIALIZABLE 写池,见 §6.2),SQLite 写仍串行;跨节点多权威仍未做;单权威下的**多 PG 实例放置**是正式支持面(`--meta-store file:注册表`,不同视图落不同实例,边界见 §6.2)。判据由 `cargo test` 内 `store_level_paging_is_advertised_only_by_providers_that_page_in_sql` 与 `readdir_page_resumes_at_arbitrary_offsets_and_drops_stale_checkpoints` 钉住。
- `--no-readdirplus`:关闭 READDIRPLUS 协商,强制回退普通 READDIR+逐条 `LOOKUP`,供 A/B 基准排障(内核不认该能力时本来就是这个行为,此开关只是强制)。
- `--o allow_other` 等额外 fuser 选项透传给挂载。

### 8.1 分阶段延迟遥测(opt-in,排查瓶颈用)

挂载时加 `--stats` 可开启**分阶段延迟遥测**:它把一次读/写/元数据操作在各阶段的耗时分别记录进 HDR 直方图,离线聚合出 p50/p90/p99/max,用来**定位瓶颈到底在哪一段**(键解析 vs 数据后端 vs 远端 TCP 往返 vs 条带扇出 vs SQLite/PG 查询 vs SSI 重试…),而不是只看一个总墙钟。这是**白盒诊断设施,不是吞吐/可扩展性声明**——关掉时每个埋点仅一次 relaxed 原子读即跳过(不取时钟、不加锁、不分配),对热路径无可测影响。

```bash
# 卸载时把汇总报告打到 stderr(挂载进程 stderr)
$Y mount --view alice -m /mnt/alice --manager 127.0.0.1:50055 --roster-key-file ~/roster.key --stats
# 额外周期性 + 退出时原子落盘到文件(CI/长时间采样)
$Y mount --view alice -m /mnt/alice --manager 127.0.0.1:50055 --roster-key-file ~/roster.key --stats --stats-file /var/log/grovefs.stats --stats-interval 10
# 或不改命令行,用环境开关(GROVEFS_STATS=1)
GROVEFS_STATS=1 $Y mount --view alice -m /mnt/alice --manager 127.0.0.1:50055 --roster-key-file ~/roster.key
```

- `--stats`:开启遥测(退出时打印报告;若同时给 `--stats-file` 再落盘一份)。
- `--stats-file PATH`:报告写入该文件(先写临时文件再 `rename`,并发 `cat` 不会读到半截);退出时也会刷新。
- `--stats-interval SECS`:>0 时起一个守护线程,每 SECS 秒重写一次 `--stats-file`(未给文件则跳过周期),便于不卸载也能采样。
- 隐藏控制节点 **`.grove-stats`**:仅在 `--stats` 打开时,根目录下出现这个只读合成文件,`cat` 它就是当前快照;卸载或未开启时**完全不出现**——它是纯客户端合成节点,从不写进元数据存储,因此不触碰单身份/无孤儿 `data_ref`/原子改名等治理不变量,也不给默认挂载增加可见项。

覆盖的阶段(`group` 分类):`op`(read/write 的 op_total——内核看到的端到端单 op 延迟,减去下面子阶段即 FUSE 回包/派发开销、key_resolve、backend_total、write.touch_mtime)、`data-io`(local/remote 的 read/write/len 往返、remote.pool_wait、remote.chunked、shard 的 read_total/write_total/server_op/split/concat)、`meta`(lookup/getattr/readdir/readdir_page/create/unlink/rename/setattr/statfs、db.sqlite_read/write_txn/finalize_count、db.pg_query/write_txn/pool_wait/ssi_retry、remeta.rpc)。非计时计数器:`sqlite read-pool lazy-opens`、`pg ssi-retries`、`remote reconnects`、`invalidation stream reconnects`、`broadcast send timeouts`、`ha fencing demotions`、`ha quorum refusals`、`ha arbiter proofs joined`、`ha writes without a fresh proof`、`ha sync-repl pushes degraded`、`ha peer name lookups stalled`、`ha peer frames refused`、`ha peer heartbeat failures`、`shard mounts redirected`、`shard management verbs refused`、`shard placement read/write errors`、`lock lease renewals`、`lock expired reclaims`、`gc objects freed`、`bytes read`、`bytes written`——用来给上面的耗时曲线**提供解释信号**(例如 pool_wait 尾部抬高→池太小;ssi_retry 计数上升→并发写冲突;remote reconnects 增长→后端在重启/漂移;invalidation stream reconnects 上升而 remote reconnects 不涨→挂载还在服务,但内核缓存已不再被 peer 的写作废)。报告同时提供文本表与 CSV(`--stats-file` 内两段都写),便于离线绘图或 A/B 对拍。CSV 表头固定 10 列(`stage,group,ops,p50_us,p90_us,p99_us,max_us,mean_us,total_us,bytes`),每条数据行严格同宽;计数器行以 `group=count` 标记、值落在 `ops` 列、其余采样列**留空**(不写 0,免得绘图把它读成一次真实的 sub-µs 观测)。`db.sqlite_write_txn` 覆盖的是 op 路径上那几处显式 IMMEDIATE 事务(create / link / rename / unlink / lock_op),含 ledger 锁等待——与 `db.pg_write_txn` 同口径。`bytes=` 列只在后端边界阶段(`read`/`write.backend_total`、`io.*`)累计,故 `op_total` 行显示 `bytes=0` 属预期——它表示“该阶段不计字节”而非“没读到数据”;时延分位数显示 `0` 表示低于直方图的 µs 分辨率(sub-µs),也不是漏采样。报告表头即把这两条口径写明。

> 注意口径:遥测数字是**单次挂载进程内**各阶段的实测分布,用于排障;它不等于、也不应用于论文里的吞吐/规模结论(本系统对吞吐/可扩展性刻意不作声明)。`errno 计数` 暂未纳入固定注册表(需扩 `Counter` 集与报告 schema),作为后续项。

### 8.2 读写/元数据加速(内核自适应 + 自动降级)

系统的加速改动都遵循**新内核走快路、老内核自动降级**的能力协商原则:FUSE 能力位在 `INIT` 阶段**逐位**申请(fuser 的 `add_capabilities` 每组 all-or-nothing,逐位申请使内核缺某一位时只掉那一位、不连累其余),内核不支持的位只是不生效,绝不影响其余路径;SQLite/PG 侧优化与内核版本无关。每次挂载(无论是否 `--stats`)都如实回显内核**实际授予**的能力位组合:

```
grovefs FUSE caps granted: ASYNC_READ=true BIG_WRITES=true PARALLEL_DIROPS=true POSIX_LOCKS=true FLOCK=true WRITEBACK=true ATOMIC_O_TRUNC=true AUTO_INVAL_DATA=true READDIRPLUS=true MAX_PAGES=true; max_write req 4 MiB
```

本机 5.4 与集群 6.8(Ubuntu 24.04)实测该行全部 `true`;内容只读(fork)挂载下 `WRITEBACK=false`,使被拒的写落在首个同步 `write()` 上。`ATOMIC_O_TRUNC=true` 时带 `O_TRUNC` 的打开在 `open` 内完成截断,省掉内核随后补发的一次 `FUSE_SETATTR` 往返(实测 `O_WRONLY|O_TRUNC` 打开从 5.4 的 131µs/op 降到 84µs/op);老内核不给该位时截断回落到 SETATTR 路径,两条路都能正确截断,不存在“申请了却当成给了”。多线程 `clone_fd` 依赖的 `FUSE_DEV_IOC_CLONE` 是 Linux 4.5+,运行内核低于该版本时挂载退回单工作线程并回显一行提示(而非硬失败)。

**元数据写尾延迟(P0)**:每个可写视图引擎起一条**后台 `wal_checkpoint(PASSIVE)` 线程**(每 1s 一次,每 ~30s 一次 `TRUNCATE` 收缩 `-wal` 文件),并把写连接的 `wal_autocheckpoint` 置 0——把原本内联在提交里的同步 checkpoint 停顿(实测曾贡献 `create` 单次 **125ms** 尾刺)移出写热路径。线程经 `Arc<StopSignal>` 随引擎 `Drop` 关停(不 join、不阻塞卸载),只读/备机引擎不启动。配合热读路径 `prepare_cached` 复用语句(避免每次重编译 SQL)。同一 3000 文件建目录负载 `--stats` 前后对比:

| 指标(µs) | 优化前 | 优化后 |
| --- | --- | --- |
| `meta.create` total | 1.64 s | **0.38 s**(↓4.3×) |
| `meta.create` p99 / max | 1151 / **125439** | **230 / 33535**(尾刺消除) |
| `meta.lookup` p50 | 39 | **17** |
| `meta.getattr` p50 | 66 | **36** |
| `db.sqlite_read` p50 | 44 | **21** |

**读缓存 TTL(P1)**:`--cache-ttl <秒>` 把内核 attr/dentry 缓存 TTL 从默认 2s 放大,削减对同一目录/文件的重复 `LOOKUP`/`GETATTR` 往返——适合读多或不可变树(如天文“数据不落地”的一次性流读)。安全边界:跨端新鲜度**仍由默认 `notify` 实时失效推送保证**,且新内核(≥3.15)协商到 `AUTO_INVAL_DATA` 后,size/mtime 变化会顺带丢弃对端陈旧页数据;`--no-cache` 恒把 TTL 钉为 0(完全旁路)。`run_all.sh` 的 `freshness`/`disp_fresh` 套件默认 TTL 未变下持续证明 <500ms 对端可见。**透镜自己那份物化列表也是缓存**:派生/`--layout` 挂载为把一次目录遍历从 O(n²) 压成 O(n),按父目录物化形状(4 目录 / 40 万行 / TTL 2s)切片供给,而对端改基树的事件不经过这副透镜,所以失效推送在丢内核条目的同时必须调 `flush_listing(坐标)`(客户端自备透镜走 `run_event_stream`,服务端渲染的派生视图走 `broadcast_derived_display`)——否则“推送失效”被缓存压回 TTL 量级。接口语义由 `tests/layout.rs::flush_listing_drops_the_materialized_shape` 钉住,端到端收敛由 `disp_fresh` 套件钉住(先断言“不 flush 就会 stale”,再断言 flush 后立即可见,避免空跑)。

**内容带宽整形(P1)**:`--bw-read <速率>` / `--bw-write <速率>` 给本次挂载的内容读、写各上一道客户端 GCRA 令牌槽——按实际交付字节铺开互不重叠的时间槽(读在回复前、写在落盘后),长跑速率精确等于上限,单个大于 1 秒额度的 op 最多提前 1 秒放行;超额 op 只睡到自己的时间槽,绝不丢字节也不截断,写侧延迟天然形成背压。语法:纯字节数或 `K`/`M`/`G` 后缀(1024 进制,如 `500000`、`50M`、`1G`),`0`/缺省=不限(热路径只多一次 `rate == 0` 分支)。回退:flag > `GROVEFS_BW_READ`/`GROVEFS_BW_WRITE` > 配置文件;非法速率在参数解析处即拒(静默忽略一个操作员以为已生效的上限更糟)。观测:`--stats` 报告的 `bytes read`/`bytes written` 计数可核对实际吞吐(整形开启时 `op_total` 含蓄意等待,`backend_total` 不含);回归 `bwlimit` 套件用 24MiB@8MiB/s 的下限断言钉住生效。**诚实边界**:这是客户端自限速而非隔离——绕开 FUSE 直连 data-server、或同一视图的多个挂载各自拿满额度;服务端无法把内容寻址的字节归到某棵视图上,故它永远不是集群级配额。元数据 op 不整形。

**大块 IO(P2,内核自适应)**:`max_write`/`max_readahead` 申请 4MiB,由 fuser 与内核按 `FUSE_MAX_MAX_PAGES` 各自截断——老内核(如 5.4)自动降到页上限,6.x+ 给到更大块=更少往返;`PARALLEL_DIROPS`(并发目录 op)与 `WRITEBACK_CACHE`(批量合并写)早已协商。大块读写已逼近底层文件系统地板,实测 FUSE 每 op 仅加 ~50–70µs。

> 诚实边界:上表是本机单进程 `--stats` 实测分布(存在 run-to-run 抖动,但 4.3× 的 create total 与 125ms→33ms 的尾刺收敛远超噪声,且机制可归因);这些是排障/调优观测,**不构成吞吐或可扩展性声明**。远程/PG 后端瓶颈是网络 RTT,须另用 `bench_remote.sh` 量测。

### 8.3 调优回路与旋钮生效层(方法论)

先找瓶颈再动旋钮;**每次只拧一个旋钮**,同负载对比 `--stats` 两窗数据再下结论。

**旋钮按生效层分,拧错层=白拧**:

| 生效层 | 旋钮 | 说明 |
| --- | --- | --- |
| 应用层(挂载进程自身) | `--threads N`(默认 4,每 worker 独立 `/dev/fuse` fd)、`--stats`/`--stats-interval`(纯观测零开销)、`--log-file` | 改 GroveFS 自己的并发与观测 |
| FUSE 协商层(受内核钳制) | `max_write`/`readahead`、`--cache-ttl`、`--no-cache` | 上限由内核 `FUSE_MAX_MAX_PAGES` 决定:老内核(如 5.4)申请 4MiB 也自然退化,不是 bug |
| 后端能力层(服务端配置) | `manager define --data A1,A2[,A3…]` 声明分节点全集、≥`--stripe-bytes`(默认 16MiB)自动条带、`--meta-store postgres://…` | 改容量与并行度(§5.2、§6.2) |
| 结构性(改代码) | `MetaProvider`/`StorageBackend` 换实现(§16.1) | 前层都不够用时才到这里 |

**最小回路**:① 定位现象——挂 `--stats` 跑一段真实负载读报告:`[io]` 看 backend_total/pool_wait 占比,`[meta]` 看每操作 p50/p99 与 ops/s,`[counters]` 看并行切片与 readdir 预取计数;② 判瓶颈——backend_total/pool_wait 占大头=网络 RTT 或后端;`meta.create` p50 高且 ops/s 上不去=SQLite 单写者串行;`dup>0` 占比高=内核缓存没吃到(考虑 `--cache-ttl`);③ 只拧一个旋钮,重启生效(挂载与服务端各自的 systemd 单元:`daemon-reload` + restart;客户端 env 改完重挂即可);④ 对比两窗,收益声称以同机同负载实测为准——手册里给的都是地板线,不是收益数字。

**已有实测地板(本机回环,跨机器须重测)**:大块读写 FUSE 自身开销每 op 仅加 ~50–70µs(§8.2);后台 WAL checkpoint 下 `lookup` p50 17µs、`getattr` p50 36µs(§10);远程链路瓶颈是网络 RTT,须用 `bench_remote.sh` 另量。低于地板的数字说明量的不是机制本身——跨机器对比前先跑 `dd` 走 ext4 基线,把磁盘本底扣掉。

---

## 9. 常用运维

```bash
$Y umount --mountpoint /mnt/alice        # 卸载(后台挂载进程随之退出)
fusermount -u /mnt/alice                 # 等价(前台挂载则 Ctrl-C 即卸载)
ps aux | grep grovefs                     # 查看在跑的 server / mount
```

> `mount` **默认转后台**:自我 re-exec 成独立会话进程,等挂载点在 `/proc/mounts` 真正生效才返回
> (脚本无需再 sleep 轮询),终端只打一行摘要(含 pid 与日志路径);后台进程的输出追加进
> `--log-file`(默认 `$TMPDIR/grovefs-mount-<挂载点>.log`,`--log-file /dev/null` 可完全静音);
> `grovefs umount -m MP` 卸载并终止它。`--foreground` 保留传统终端附着式(systemd `Type=exec`
> unit、调试、想看实时日志时用)。内核实现备注:session 仍走 `Session::notifier() + run()` 阻塞式,
> **不要**用 `spawn + BackgroundSession::join()` 当阻塞等待——`join()` 会立即卸载。
>
> 完整的部署教程见 **§11**,巡检/备份/升级/故障处理手册见 **§12**。

---

## 10. 验证与回归

全板一共 **49 段**:`build` → `unit` → **46 个套件** → `bench`。**前 48 段门控 GREEN,`bench` 只打吞吐参考值、永不门控**(只要纯功能回归就 `SKIP_BENCH=1`)。`pg`/`pg_parallel`/`evict`/`control`/`forksrv`/`shard_gov` 在无可达 PostgreSQL 的主机上整段自动 SKIP,`client` 在没有同级 `grovefs-client` 检出(或其二进制、`fusermount` 助手)的机器上整段 SKIP,`xfer`/`gcremote` 则跳过 PG 臂只跑 SQLite 臂,都不拉低 GREEN;实验性后端占六段 —— `treedb` 是形状自检(76 条:离线接入面拒绝、实例注册表落点、fork 的建树/挂载/内容门/删除、`rmdir` 的三臂(空目录删得掉、非空目录拒 ENOTEMPTY、整树随 rm -r)),`treedb_balance` 是双实例放置与负载均衡(52 条),`govcheck_treedb` 是治理动词逐格重放(21 条),`govtime_treedb` 是治理时钟窗口(3 条 + 2 条如实 SKIP),`locks_treedb` 是记录锁逐格拒绝(6 条 + 9 条如实 SKIP)),`treedbmatrix` 把 `posix`+`e2e` 那两套断言矩阵在 `--meta-store treedb://` 上逐标签重放(51 条 = 51 OK + 0 SKIP + 0 FAIL —— 硬链接在这个后端成真:引擎 v0.5.0 起 `Op::Link`,接入侧 `link_node` 已透传),故**按实测三元组门控**:`pass=51 fail=0 skip=0` 记 PASS(旧 pin 的检出落 39/0/10,同样记 PASS),三元组只要动一下(多一条 FAIL、少一条断言、缺口自己合上了)都记红。六段要真跑得上带 feature 的构建 —— `FEATURES_TREEDB=1 bash .build-bin/run_all.sh …` 让板子的 `build` 步骤加 `--features treedb`;默认构建(未开 feature)整段 SELF-SKIP 落 INFO,同样不拉低 GREEN。

`build` 段门控的不只是编译:它把 `cargo clippy … -- -D warnings` 按 feature 面全跑一遍 —— 默认面(`native,web`)与 `treedb` 面走 `--all-targets`(lib + 二进制 + 全部集成测试),`native`、`native,web`、`remote-only`、`remote-only,fuse-bridge` 四面走 `--lib`(那几面的集成测试是原生专用,根本链不动,属已知接缝而不是 lint 结论);`treedb` 面只在 `FEATURES_TREEDB=1` 时参与,没编这个后端的板子不会为一个从未构建的依赖报红,`SKIP_LINT=1` 单跳这几面、其余编译腿照旧门控。**只跑一个面不够**:一个 feature 面究竟编译哪些代码是随面变化的,只在二进制面或只在客户端面炸的 lint 从另一个面看完全隐形。

```bash
export LC_ALL=C LANG=C                                 # 仓库根目录下执行(PKG_CONFIG 不必设:无 crate 查 pkg-config,§1)
bash .build-bin/run_all.sh                # 全板 49 段(48 门控 + bench)
                                          #   build unit
                                          #   posix edge e2e remote errors resilience concurrent
                                          #   metasrv ha striping locks freshness disp_fresh
                                          #   layout fork forksrv viewrm gc gcremote shard_gov xfer
                                          #   bwlimit migrate import govcheck govtime
                                          #   grovesci mcp apikey ctlplane web mountkey manager
                                          #   config pg pg_parallel evict control client stats
                                          #   treedb treedb_balance govcheck_treedb
                                          #   govtime_treedb locks_treedb treedbmatrix
                                          #   bench(只打吞吐,不门控)
SKIP_BENCH=1 bash .build-bin/run_all.sh   # 同上,去掉 bench
bash .build-bin/run_all.sh fork mcp       # 只跑指定套件(build 自动前置)
```

端到端演示脚本(视图隔离 + 实时失效推送)见 `.build-bin/test_metasrv.sh`。

### 10.1 两引擎完备性矩阵与跨机专项(不进默认全板)

默认全板的 `pg`/`pg_parallel`/`control` 只能回答“这一档能不能挂载读写”，回答不了“同一件事在两个后端上是不是都有出口”。后者由下面三份脚本给出，全部可复跑、全部自己清场：

| 脚本 | 量的是什么 | 最近一次实测 |
| --- | --- | --- |
| `bash .bneck/engine_matrix.sh` | 把**同一串治理序列**在 SQLite/PG 上各跑一遍，20 项能力并排成一张表：OK=能用、REFUSED=设计上不支持（引拒绝原文）、ERROR=缺口。跑的是**无 FUSE** 的纯治理面，所以 `graft` 的源是一份手写 seed dump（`data_ref` 为空，只量树搬运）；字节与账本那条路归 `forksrv`/`xfer` | 20 行全部 OK/REFUSED，**无 ERROR**；末尾 `post-teardown` 校验 `sqlite 树文件 0 / pg schema 与账本回到基线` → `TEARDOWN CLEAN` |
| `bash .bneck/pg_view_teardown.sh` | PG 基视图的事务性删除 + 账本双向修复，全程真 FUSE 挂载、真 data-server、真 PG；跑在自己新建的空库里（角色需 `CREATE DATABASE`——它断言的是绝对零，共享库上别人的残留会让基线先红） | 44 pass / 0 fail（含 `schema dropped with 6 name(s), 4 object(s) no longer held by any view`、`3 row(s) deleted`、`2 row(s) corrected`、二次删除被拒） |
| `bash .build-bin/test_pg.sh` / `test_pg_parallel.sh` | PG 档 e2e（并发、驱逐、控制面、连接池边界）；末尾用 `view rm --base` 自清场 | 95 / 41 断言全过；跑完不留**本视图**的 schema 与账本行（共享集群上别的套件留下的孤儿不会让这条断言误红） |

> **PG 跨机部署也已实测**（一次性隔离探针，不进默认全板）：把一份独立 `initdb` 的 PG 放在 HOST（`192.168.122.1:5439`，`listen_addresses` 仅该网段、不碰共享的 loopback `5433`），guest `gfs1`（`192.168.122.124`）跑 `meta-server --meta-store postgres://…@192.168.122.1:5439/grovefs` + `data-server` + 客户端 FUSE 挂载。证据：HOST 侧 `pg_stat_activity` 见 guest IP `192.168.122.124` 的 20 条常驻连接（视图 8 写+4 读暖池 + 控制面/账本），guest 挂载写入的 4 个 `node` 行（`/`、`hello.txt`、`sub`、`sub/n.txt`）与 2 个 `grovefs_refs.holders` 持有者全部落在 HOST 的 PG 里，写/读/`mkdir` 全过、字节留在 guest 的 `data-server`。即「元数据库在另一台机器」对 PG 成立。探针脚本、隔离库与 guest 侧产物均已清场，共享 `5433`/`5434` 未受影响。

矩阵的结论（也是“完备性是否满足”的答案）——20 行，两档**零 ERROR**：

| 能力 | SQLite | PG |
| --- | --- | --- |
| `view create`（建基树） | OK | OK |
| `view define`（服务端派生透镜） | OK | OK |
| `view alias`（纯别名） | OK | OK |
| `view fork`（独立元数据树） | OK | OK |
| `view list`（定义 + 裸基视图） | OK | OK |
| `view export`（元数据 dump） | OK | OK |
| `view import`（dump → 树） | OK | OK |
| `view import --as-fork`（dump → fork，保留 fork 语义） | OK | OK |
| `view import`（手写 seed dump，空 `data_ref`） | OK | OK |
| `grovefs import`（目录→视图，零拷贝） | OK | OK |
| `view graft`（挑选子树接到另一棵树） | OK | OK |
| `refs rebuild`（跨视图账本重算） | OK | OK |
| `gc --data-dir …`（就地扫本机 `blocks/`） | OK | REFUSED |
| `gc --data-servers …`（经 data-server 枚举孤儿，含 `--apply`） | OK | OK |
| `du`（字节总量，树来自后端、字节问 data-server） | OK | OK |
| `du --view <不存在的名字>`（no-tree 守卫） | REFUSED | REFUSED |
| `apikey list`（凭据登记册） | OK | OK |
| `apikey calls`（MCP 调用审计） | OK | OK |
| 原生 HA（`--role standby`） | OK | REFUSED |
| `view rm --base`（连字节一起拆树） | OK | OK |

`apikey`/`audit` 两行的“OK”是**同两条命令、两个落点**：SQLite 写 `<meta-dir>/meta/_control/api_keys.db`，PG 写 `grovefs_control` schema；`du`/`dumiss` 的树也分别来自这两处（字节统一向 data-server 问）。

> **这张表回答“能不能跑”，不回答“怎么写”**：同一件事在两档的命令形态、以及只有 SQLite 能做的两处，见 §4.1.3；为什么选某一档（写吞吐 / 可用性 / 规模）见 §4.1.1。

剩下的 REFUSED 分成两种形状，都是**设计边界**而非缺口，每条都能给出“为什么”和“替代做法”（§15.9 逐行写全）：

- **跑在本地数据根上的运维面**：`gc --data-dir`（就地扫 `<data-dir>/blocks/`）依赖“树与字节在同一台机器”，PG 部署的字节归 data-server 所有，对应形态是远程 `gc --data-servers`（两档均 OK）。同一条纪律也管着 `grovefs import`：三档都能入库，但字节始终硬链进**执行机**的 `--data-dir/blocks/`，只有节点按档进各自的存储，所以它同样要在存字节的那台机器上跑（§15.10）。
- **原生 HA 的快照转发**是 SQLite 文件形态专有；PG 部署把副本与恢复交给它自己的工具链（`pg_basebackup`/流复制/PITR，§12.3），`--meta-store postgres://…` 与 `--role standby`/`--peer`/`--witness` 同时给会启动即失败。

`du --view <不存在的名字>` 的 REFUSED 是**两档同一句拒绝文案**：不存在的视图名被显式拒绝，不与“真的空视图”混淆（矩阵 `dumiss` 行钉住原文）：

```
error: no tree for view 'mxnone' in <store> — `grovefs view create --view mxnone` makes one,
       and `grovefs view list` shows the names that exist
```

两档共同拥有的是**控制面 + 树 + 账本 + 基视图拆除 + fork/graft + export/import + 远程 gc + du + apikey/审计** 这些事，也就是一个元数据引擎至少要有的那一部分（`forksrv`/`xfer`/`gcremote` 三份 e2e 逐档断言，其中 `xfer` 覆盖 `--as-fork`/`--replace`）。

> 矩阵跑之前要确认本机没有残留的 grovefs 挂载/服务，否则 PG 列的 schema 计数会把并发运行的那个算进去。脚本自己 `unset GROVEFS_META_STORE`（每臂逐命令显式传 store），所以从任何 shell 跑都一样；它还需要一个可达的 PostgreSQL（`PGSTORE` 可覆盖，默认 `127.0.0.1:5433` 上的 `grovefs` 库）。跑完的 `/tmp/engmx/*.log` 留着逐格原文。

---

## 11. 手把手部署教程(生产环境,从零到验收)

> 本章按顺序走一遍真实部署:预检 → 构建安装 → 规划 → token → systemd 常驻 → 客户端挂载 → 防火墙 → 验收;
> §11.8 是 HA 主备拓扑,§11.9 是 PostgreSQL 后端拓扑。示例 IP/路径请按实际替换。

### 11.0 部署前预检(每台节点都跑一遍)

内核 ≥ 4.5 才能用多线程派发(`clone_fd` 依赖 `FUSE_DEV_IOC_CLONE`);低于 4.5 时 `mount` 自动退回单工作线程(并回显一行提示),仍能正常挂载读写,只是不并行。`/dev/fuse` 存在可读写、`fusermount`/`fusermount3`
在 PATH 里或可从绝对路径命中(**非 root 的挂载与卸载都走这个 setuid 助手**;运行时只需 libfuse 的用户态工具,**不需要** libfuse 开发包;有 `CAP_SYS_ADMIN` 时直连 `mount(2)`,不需助手)。
构建机额外需要 Rust 工具链(edition 2021)——**不需要 pkg-config、也不需要 libfuse 开发包**(实测 `PKG_CONFIG=/nonexistent cargo build --release` 全量通过,产物 `DT_NEEDED` 不含 fuse 库)。

```bash
uname -r                                   # 期望 >= 4.5
ls -l /dev/fuse                            # 存在且当前用户可读写
which fusermount fusermount3 || true       # 至少有一个
ulimit -n                                  # 手动起服务/挂载才读得到:期望 >= 65535(§11.4)
```

数据盘要求:`data-server --data-dir` 所在文件系统要有真实容量——
文件的字节全部以对象形式落在其 `blocks/` 下,**不要**把数据根建在 tmpfs 上。

fd 预算:`[Service]` 不带 `LimitNOFILE` 时 systemd 用的是 `DefaultLimitNOFILE`(**1024**),手动起进程时 `ulimit -n` 往往也是这个量级。三个角色(`data-server`/`meta-server`/`mount`)都要抬到 **65535**——`cp -r` 万级小文件时 data-server 同时打开多个对象文件加维护 TCP 连接,撞 1024 就回 `EMFILE (Too many open files)`;常驻单元的写法与验证见 §11.4/§11.5,手动起就先 `ulimit -n 65535` 再启。抬这一枚同时抬了服务端对象句柄缓存的上限(约为软限的 3/4),所以对象数增长不再积累占用 fd。

### 11.1 构建并安装二进制

```bash
cargo build --release                                    # 产物:target/release/grovefs
sudo install -m 755 target/release/grovefs /usr/local/bin/grovefs
grovefs --version
```

> 仓库自带的 `.build-bin/pkg-config` shim 对构建无影响:现行依赖图里没有 crate 查 pkg-config,挂不挂它都照样构得成。
> 每台节点(中心 + 客户机)装同一个二进制即可,子命令决定角色。

### 11.2 规划:节点、目录、端口

本教程拓扑(最常见形态:单中心节点 + 多客户机):

| 节点 | 角色 | 目录/端口 |
| --- | --- | --- |
| 中心 `10.0.0.5` | `data-server` | 数据根 `/data/cluster/blocks`,监听 `0.0.0.0:50100` |
| 中心 `10.0.0.5` | `meta-server` | `--meta-dir /data/cluster`(权威视图在 `/data/cluster/meta/<view>/<view>.db`),监听 `0.0.0.0:50110` |
| 客户机 `10.0.0.21…` | `mount` | 远程挂载**不需要 `--home`**(本地什么都不落盘),挂载点 `/mnt/<view>` |

两个 server 的 `--listen` 缺省值是 `127.0.0.1`(data 50052 / meta 50053),**生产必须显式给 `0.0.0.0:<port>`**,否则客户机连不上。

### 11.3 生成共享 token(强烈建议)

中心 server 裸监听 LAN 时,同网段任何主机都能按 key 读写对象/打开他人视图。生成一份随机口令,三方(两个 server + 所有客户端)一致:

```bash
sudo mkdir -p /etc/grovefs
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
sudo chmod 600 /etc/grovefs/grovefs.env
```

把同一个 `grovefs.env` 分发到每台节点(root-owned 0600)。token 一致即可;空 token = LAN-trusted 无鉴权,仅限完全可信内网。

### 11.4 中心节点:systemd 常驻两个服务

两个 server 都是前台阻塞式进程,`SIGTERM` 即干净退出;systemd `Type=simple` 直接托管。

```ini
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

```ini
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
sudo systemctl daemon-reload
sudo systemctl enable --now grove-data-server grove-meta-server
systemctl status grove-data-server grove-meta-server    # 两个 active (running)
ss -lntp | grep -E '50100|50110'                        # 两个端口在听
cat /proc/$(pgrep -f 'grovefs data-server')/limits | grep open   # Max open files = 65535(LimitNOFILE 真生效)
```

> 两个 unit 都带 `LimitNOFILE=65535`(§11.0 的 fd 预算):不带它,上万小文件的批量拷贝会在 data-server 侧撞 `EMFILE`。不需要为此改全局 `/etc/systemd/system.conf`(影响面太大);验证手段就是上面那行 `/proc/<pid>/limits`。

> `meta-server` 的元数据根用子命令参数 `--meta-dir`(优先于全局 `--home`;`--home` 是全局默认根);`data-server` 的数据根是 `--data-dir`,两者互不相干,都不需要全局 `--home`。

要网页管理台(§3.5.3)的话,中心节点就是**三个**服务:上面两个单元的执行路径不变,只让 `meta-server` 多开一个治理口并在**首次安装**时放一个管理员,再加一个只听 loopback 的 `grovefs web`。

```ini
# /etc/systemd/system/grove-meta-server.service —— 只改 ExecStart 这一行
ExecStart=/usr/local/bin/grovefs meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token ${GROVE_TOKEN} --control-listen 127.0.0.1:50111 --admin-user rootops --admin-password-file /etc/grovefs/web-owner.pw
```

```ini
# /etc/systemd/system/grove-web.service   —— 管理台网关(只听 loopback,浏览器经反代或 SSH 隧道进来)
[Unit]
Description=GroveFS management console
After=grove-meta-server.service
Requires=grove-meta-server.service

[Service]
ExecStart=/usr/local/bin/grovefs web --control-server 127.0.0.1:50111 --api-key-file /etc/grovefs/control.key --listen 127.0.0.1:8787
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now grove-meta-server grove-web
ssh -L 8787:127.0.0.1:8787 10.0.0.5          # 从自己的工作站开 http://127.0.0.1:8787/
```

两面 secret 都是 root-owned 0600:`web-owner.pw` 只在账号表**为空**时被读一次(事后改这个文件不会改任何口令——`grovefs web account passwd` 才是改口令的动词),`control.key` 是网关的治理凭据(撤销它就整个管理台失联,而挂载与其他 CLI 不受影响)。治理口按 §11.6 只对**内网**开(或干脆只 `127.0.0.1`,让反代与网关同机);反代 + TLS 的完整单元与 nginx 配置见 `docs/deploy.md`。


挂载拓扑里还可以多常驻一个**挂载引导节点**(§4.2):它只在挂载那一刻被问一次,不在任何 IO 路径上;`join.key` 与 `roster.key` 首次 `serve` 时铸在 `<state-dir>/manager/` 下(0600),分别递给服务端 `--register-with` 注册与客户机 `mount --manager` 验 roster。它宕机不动任何活挂载,只让**新**挂载 fail-closed:

```ini
# /etc/systemd/system/grove-manager.service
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
要接挂载引导时,把上面两个 ExecStart 各补一段——注册只是状态汇报,连不上 manager 照常服务、退避重试(§4.2):

```text
# data-server ExecStart 行尾追加:
  --member-id 0 --register-with 10.0.0.9:50055 --advertise-addr 10.0.0.5:50100 \
  --join-key-file /etc/grovefs/join.key --deployment prod
# meta-server ExecStart 行尾追加:
  --member-id 1 --register-with 10.0.0.9:50055 --advertise-addr 10.0.0.5:50110 \
  --join-key-file /etc/grovefs/join.key --deployment prod
```

### 11.5 客户机:挂载也交给 systemd(模板实例,一个 view 一个实例)

mount 单元带 `--foreground` 保持进程附着(`Type=exec` 要盯住服务进程本体,不能让它转后台即退);
内置 SIGTERM 处理,`systemctl stop` 会自动 `fusermount -u` 干净卸载,不留死挂载。

```ini
# /etc/systemd/system/grove-mount@.service   —— %i = 视图名,挂载点固定 /mnt/%i
[Unit]
Description=GroveFS mount view %i
After=network-online.target grove-data-server.service
Wants=network-online.target

[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
# 上次异常退出可能留个死挂载,先清掉(- 表示失败也继续)
ExecStartPre=-/usr/bin/fusermount -u /mnt/%i
# 挂载坐标只从 manager 解析(§4.2),ExecStart 里不存在手抄的 --meta-server/--data-servers:
ExecStart=/usr/local/bin/grovefs mount --view %i --foreground --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token ${GROVE_TOKEN} -m /mnt/%i
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl start grove-mount@alice          # 挂 alice 视图到 /mnt/alice
sudo systemctl start grove-mount@bob            # 同一台机再挂 bob,互不可见
findmnt -T /mnt/alice                           # 源显示 grovefs:alice,FUSE 类型
```

注意两点(都与 uid 有关,见 §6.1):

- systemd 默认以 root 起挂载进程,上报给 meta-server 的 uid 是 **0**;如需以固定角色挂载,可在 ExecStart 加 `--run-as-uid N` 指定该挂载的属主槽位(记进锁仲裁与审计)。
- 需要**其他用户也能访问**挂载点时加 `--o allow_other`,并确认 `/etc/fuse.conf` 打开了 `user_allow_other`。

想改成**逐调用方可撤销凭据**(踢掉一台机不再需要轮换共享 token 并断全部人):两个 server 的 ExecStart 各加 `--require-api-key`(data 侧另需 `--meta-dir` 指到元数据根,若它不等于首个 `--data-dir`),客户端把 `--token ${GROVE_TOKEN}` 换成 `--api-key ${GROVE_API_KEY}` 并把该 key 用 `grovefs apikey create --label <主机名> --for mount` 铸造后写进同一份 root-owned 0600 的 `grovefs.env`(密钥因而进不了 `ps` 可见的 unit 文本)。撤销后的真实行为(实测):该挂载在撤销后的首个服务端往返上打印服务端拒因(`grovefs: access refused by the server (authentication failed: this api key has been revoked) — unmounting this view`)、**干净自卸载并以退出码 0 结束**——一次有意的收手而不是崩溃,所以 `Restart=on-failure` **不会**重拉,unit 落在 `inactive (dead)`(`systemctl status` 看起来像运维手动卸过,要辨“被踢”请看 journal 里那行拒因,或挂 `OnFailure=`/`ExecStopPost=` 告警);拿被撤销的 key 重挂则 fail-fast。若希望被踢后自动重试(例如运维会重新铸一把),改用 `Restart=always`;想保持一次就停则无需额外配置。其他主机的挂载全程不受波及——这正是逐调用方凭据相对共享 token 的全部价值。

### 11.6 防火墙:只对内网网段开两个服务端口

```bash
# ufw 示例(按实际网段改);两个 server 同为帧协议,端口不同
sudo ufw allow from 10.0.0.0/24 to any port 50100 proto tcp
sudo ufw allow from 10.0.0.0/24 to any port 50110 proto tcp
# firewalld 等价:
# sudo firewall-cmd --add-rich-rule='rule family=ipv4 source address=10.0.0.0/24 port port=50100 protocol=tcp accept' --permanent
# sudo firewall-cmd --add-rich-rule='rule family=ipv4 source address=10.0.0.0/24 port port=50110 protocol=tcp accept' --permanent && sudo firewall-cmd --reload
```

不要把 50100/50110 暴露公网;token 只是第二道防线,不是传输加密(帧协议不加密,TLS/隧道属未实现项)。

### 11.7 验收清单(逐条打勾,全部命令都是实命令)

```bash
# 1) 两个 server 存活且监听
systemctl is-active grove-data-server grove-meta-server && ss -lntp | grep -E '50100|50110'

# 2) 视图已挂上、打了 grovefs 标签
findmnt -T /mnt/alice          # 期望:FUSE / grovefs:alice

# 3) 新视图需先显式创建:名字不在时 M_OPEN 直接拒绝(无开关),
#    挂载本身从不建树。建完再挂:
#    grovefs view --meta-dir /data/cluster create --view carol
#    预建层级用 `view create --manifest`(在存储机上、对着 `--meta-dir` 做),见 §3
sudo grovefs view --meta-dir /data/cluster create --view carol
sudo systemctl start grove-mount@carol && ls /mnt/carol

# 4) 跨客户端实时可见(两台客户机挂同一 --view,核心卖点)
#    客户机 A:
echo hi-$(date +%s) > /mnt/alice/from_a.txt
#    客户机 B(写完立刻,不等轮询):
cat /mnt/alice/from_a.txt      # 期望:即时看到同内容

# 5) 分布式锁跨机生效
#    A:flock -x /mnt/alice/lk -c 'sleep 30' &   # B 此时 flock 应阻塞,30s 后放行
#    B:flock -x /mnt/alice/lk -c 'echo got'      # 期望:等 A 退出后才打印

# 6) 字节确实落在中心,不碰客户机盘
ls /data/cluster/blocks | head       # 期望:256 个桶目录已在服务首启时建好,对象按 key 哈希落在其中增长(find /data/cluster/blocks -type f 看总量)

# 7) 数据服务重启对客户机透明(断→拉起,客户机 IO 自动重连)
sudo systemctl restart grove-data-server && cat /mnt/alice/from_a.txt

# 8) 卸载干净、无残留
sudo systemctl stop grove-mount@alice && findmnt -T /mnt/alice | grep -q grovefs && echo "残留!" || echo "已卸载"
```

全部通过即部署完成。想跑整套回归见 §10 与 §12.7。

### 11.8 HA 主备拓扑(在 §11.4 基础上改)

要点:两台 meta-server 用**各自独立的 `--meta-dir`**(快照复制,不是共享盘!`blocks/` 才是共享的——roster 解析出的 data 地址在故障转移期间不变,始终指向同一组 data-server):

```bash
# nodeA(10.0.0.5):primary
$Y meta-server --meta-dir /data/nodeA --listen 10.0.0.5:50110 --role primary --peer 10.0.0.6:50111 --token $TOK
# nodeB(10.0.0.6):standby(同样写成 systemd unit,只改 --meta-dir/--listen/--role/--peer)
$Y meta-server --meta-dir /data/nodeB --listen 10.0.0.6:50111 --role standby --peer 10.0.0.5:50110 --token $TOK
# manager 声明有序故障转移列表(§4.2),客户机只指 manager:
$Y --home /srv/mgr manager define --meta 10.0.0.5:50110,10.0.0.6:50111 --data 10.0.0.5:50100
$Y mount --view alice --manager 10.0.0.5:50055 --roster-key-file /etc/grovefs/roster.key --token $TOK -m /mnt/alice
```

防双写需第三方仲裁:把 **3 个(奇数)data-server** 写进 `--witness` 列表,且这些 data-server 应与客户端实际写入的内容盘**同节点部署**(数据面门控只对列表内的 data-server 生效,见 §5.5)。验收:

```bash
sudo ssh nodeA systemctl stop grove-meta-server     # 杀主
journalctl -u grove-meta-server -n5 --since '-1min' # nodeB 期望出现:meta HA: promoted to primary at epoch N
# 客户机继续可写(切到备的地址列表自动故障转移)
sudo ssh nodeA systemctl start grove-meta-server    # 旧主回来 → 见更高 epoch 自动降级为 standby
```

RPO 与 fencing 的取舍、fail-safe 写冻结的预期行为见 §5.5;巡检要盯的日志关键字见 §12.1。

### 11.9 PostgreSQL 后端部署(只改 meta-server 一处)

```bash
# 1) 准备一个 PG(自建或发行版包均可),建库并给连接角色建 schema 的权限:
#    createdb grovefs;  psql -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grovefs;"
# 2) meta-server 启动参数加 --meta-store(与 --role standby/--peer/--witness 互斥,同时给会启动即 fail-fast):
$Y meta-server --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs --listen 0.0.0.0:50110 --token $TOK
```

客户端命令一字不变(见 §4.1:客户机不装 PG、不持连接串、不感知后端)。每个 view 的 `grovefs_v_<hex(view)>` schema 必须先用 `view --meta-store … create` 显式建好(挂载只打开已存在的 schema,不会就地创建),无需预迁移脚本;控制面随 `--meta-store` 一起进 PG:key 与审计落 `grovefs_control.api_keys`/`mcp_calls`、视图定义落 `grovefs_control.view_defs`,`grovefs view`/`apikey`/`mcp` 加同一 `--meta-store`(或 env `GROVEFS_META_STORE`)即接同一份记录,本地不落任何控制面文件(`control` 套件逐节实证)。备份/HA 改走 PG 自己的工具链(单实例一次 `pg_dump` 同时覆盖树+锁+控制面,多实例逐实例各一份;`pg_basebackup`/流复制/PITR),见 §12.3。为什么上/不上 PG 的诚实边界见 §4.1。**巡检 SQL、备份恢复、删视图与 PG 下的能力边界（含实测拒绝原文）见 §15.6–§15.9。**

---

## 12. 维护手册(巡检 / 备份恢复 / 升级 / 故障处理)

### 12.1 日常巡检

```bash
# 进程与端口
systemctl is-active grove-data-server grove-meta-server
# 所有 grove-mount@* 实例都在跑?
systemctl list-units 'grove-mount@*' --state=running

# 挂载点都在、标签对
findmnt -t fuse | grep grovefs

# 中心容量(对象直存于 blocks 下 256 个桶子目录,直接 du 整目录即可)
# 判异常要看斜率而不是看大小:每周同一天追一行带日期的读数
du -sh /data/cluster/blocks; df -h /data/cluster
echo "$(date +%F) $(du -sh /data/cluster/blocks | cut -f1)" >> /var/log/grovefs_capacity.log

# 昨夜到现在有没有降级/冻结/提升事件
journalctl -u grove-meta-server --since yesterday | grep -E 'meta HA|sync-repl|fenced|promotion'

# 元数据面是否在集群上:meta-server 日志的 backend 横幅行(下表)比任何本地目录都可靠
journalctl -u grove-meta-server | grep -E 'metadata backend'
```

日志关键字 → 含义 → 处置(字串以源码打印语句为准):

| 日志关键字 | 含义 | 处置 |
| --- | --- | --- |
| `meta sync-repl: ... degraded to async for this op` | `--sync-repl` 备不可达/ACK 超时/推送槽忙(上一个快照仍在飞,超 `SYNC_PUSH_SLOT_WAIT`),该笔写 RPO 回落 ~500ms(诚实降级,不谎报 0) | 查备机存活/网络;持续出现则要么修备要么接受 async RPO(计数见 `ha sync-repl pushes degraded`) |
| `meta sync-repl: ... peer HOST unreachable (peer name lookup …)` | 备机写的是域名而解析器不给答案(超 `DNS_RESOLVE_BUDGET`,或全进程 `DNS_MAX_INFLIGHT` 两席已被占满),该笔写按不可达降级 async | 备机/仲裁者地址改 IP 字面量(不碰解析器),或修 resolver;持续出现说明这台的名字服务不可用(计数见 `ha peer name lookups stalled`) |
| `meta HA: peer HOST is not answering heartbeats (原因); replication is idle from here on …` | async 复制的 tick 联系不上备机:`connect failed: …` 是它连不上(被 kill/端口没监听),`the connection stayed open and said nothing for 2s` 是它连上了却毫不回话(分区/半开);复制从这一刻起停摆,本机若被提升会丢掉最后一次快照之后的全部数据 | 查备机存活与网络;同一原因每 20s 复述一次,对端回话即止(计数见 `ha peer heartbeat failures`) |
| `meta HA: peer HOST refused our control frame as unauthenticated (E_AUTH)` | 两侧 `--ha-peer-key` 不一致,或只有一侧开了:本节点发的每一帧都在改状态前被对端回绝,复制完全停摆 | 把两侧配成同一个值再重启(计数见 `ha peer frames refused`);单侧开启是最常见成因 |
| `meta sync-repl: standby refused our push as unauthenticated (E_AUTH); --ha-peer-key does not match on the two halves` | `--sync-repl` 的那笔写推不过去,该 op 的 RPO 回落 ~500ms | 同上:核对两侧 key 与 env(`GROVEFS_HA_PEER_KEY`)是否同值 |
| `meta HA: promoted to primary at epoch N` | standby 提升成功 | 确认旧主已停/将降级,事后排查主为何失联 |
| `meta HA: demoted to standby (peer epoch N)` / `(a quorum ... holds ... > our ...)` | 发现对端/仲裁持有更高 epoch,自降级 | 正常收敛行为;若双侧频发查网络抖动 |
| `meta HA: cannot form lease quorum ... fail-safe self-demote` | witness 多数派不可达超宽限(3s),**写冻结**(fail-safe,宁停写不双写) | 预期保护而非故障:恢复仲裁节点可达即自动解冻 |
| `meta-server: evicted N idle engine(s) (>Xs idle, no sessions)` | 空闲引擎回收(`--engine-idle-secs`,§6.2):N 个无挂载会话且静默超阈的视图释放了引擎(PG 连接/文件句柄) | 正常回收噪声无需处置;若希望视图热不回落,缩短阈值或确认会话已断;`0` 则关闭驱逐(常驻模型) |
| `meta HA: promotion refused/deferred` | 提升被否(对端持更高 token 或前任租约尚活) | 正常:绝不双主;若两节点都拒升,查 witness 多数派 |
| `meta-server: reaped N idle PG pool connection(s) back to their warm floor (process window Xs, per-view overrides honored)` | PG 连接池收缩（`--pg-pool-idle-secs`/`view pool --idle-secs`，§6.2）：N 条高出暖地板的突发连接被收回，视图回到地板 | 正常回收噪声；若从不出现且视图长期空闲，说明没人突发型超地板（无连接可收）或窗口被设为 `0`；地板本身永不出现于此行 |
| `invalidation listener stopped: token rejected` | 客户端失效推送通道被 token 拒(中心 token 换了) | 用新 token 重启对应 grove-mount@ 实例 |
| `meta-server: metadata backend sqlite — one db file per view under <base>/meta/` | 服务端读的是本地 SQLite 树：每个视图一个 `<meta-dir>/meta/<view>/<view>.db`，`--meta-dir` 既是配置目录也是树的落点 | 正常。排查“我的树跑哪去了”先看这一行：它说的是 `one db file per view`，所以本地 `meta/` 下就该有 `.db` |
| `meta-server: metadata backend postgres — one schema per view in PostgreSQL; <base> holds no trees` | 树与控制面都在库里（`grovefs_v_<hex>` schema + `grovefs_control`），`--meta-dir` 只剩日志与 scratch | 正常。这一行出现却还在 `meta/` 里找 `.db`，找的是换库前的旧副本（§4.1）；确认库侧落点用 §15.6 的巡检 SQL |

### 12.2 日志与可观测

所有进程向前台 stderr 写日志;`RUST_LOG` 控制 tracing 等级(默认 `warn`)。后台挂载(默认形态)的全部输出落在其 `--log-file`/`$TMPDIR/grovefs-mount-<挂载点>.log`,前台挂载(--foreground/systemd 单元)才进终端或 journal:

```bash
RUST_LOG=info   # meta-server 常规运维建议级别;debug 仅在排障时短开(帧级日志量大)
journalctl -u grove-meta-server -f        # systemd 下实时追日志
```

没有集中 metrics 接口(未实现);健康判断靠:进程 active + 端口在听 + `findmnt` 在挂 + 上面那张关键字表无新增异常行。

### 12.3 备份与恢复

要备的东西(缺一不可互相配齐):

| 件 | 位置 | 方式 |
| --- | --- | --- |
| 数据对象 | data-server `--data-dir` 下的 `blocks/` | 普通目录,`rsync -a`/文件系统快照直接备;若用过 `grovefs import`(§3.3),部分对象是与源目录共享的硬链接——用 `rsync -a -H` 或 `cp -a` 保留链接避免内容翻倍,且源目录本身也应进同一备份 |
| 权威视图 | SQLite:`<meta-dir>/meta/<view>/<view>.db`(含 WAL);treedb 后端:**不在 `<meta-dir>` 下**,见下文「treedb 后端」 | 见下三种流程;**勿在有写活动时裸拷** |
| 跨视图账本 | `<meta-dir>/meta/_control/refs.db` | 随 `meta/` 一起拷;丢失/替换后可用 `grovefs refs --meta-dir D rebuild` 按现存视图重算(只会高估不误删) |
| API key 注册表 | SQLite:`<meta-dir>/meta/_control/api_keys.db`(含 WAL);PG:`grovefs_control.api_keys`/`mcp_calls` | SQLite 同上,冷拷;PG 随 `pg_dump` 进库,均无独立文件要备 |
| 视图定义(派生/别名) | SQLite:定义嵌在基视图目录 `<meta-dir>/meta/<基>/*.layout`(nested 默认;flat 才在 `meta/views/`);PG:`grovefs_control.view_defs` | SQLite 普通文本文件,需一并拷(HA 备机也要把整个 `meta/` 同步过去——nested 下定义不在单独的 `views/` 里了,§3.2/§3.4);PG 随库复制,均无手工同步 |
| token | `/etc/grovefs/grovefs.env` | 单独加密保存(丢失 = 所有客户端挂不上) |
| API key 注册表与审计 | SQLite:`<meta-dir>/meta/_control/api_keys.db`(含 `-wal`;用过 `apikey create` 才存在)/ PG:`grovefs_control.api_keys`+`mcp_calls`(随 `pg_dump` 走) | SQLite 随 `meta/` 一起**冷拷**(先停写)；开了 `--require-api-key` 时它是准入的唯一依据——丢了 = 一切 key 鉴不上、历史审计断档。**切勿单独删除 `-wal`**(会连带删掉尚未 checkpoint 的 key 行与审计行)；分盘部署时 `data-server --meta-dir` 必须指到放着这份库的那个元数据根（它不复制、只读那一份），指错即 fail-closed；PG 部署下给 `data-server` 同一个 `--meta-store` URI 即可,无本地库可指 |

**一台存储机(元数据根与数据根同一个目录)**:先 `umount` 停写、停 `meta-server` 与 `data-server`,再 `cp -a`/`rsync` 整个存储根。恢复:拷回原位 → 起两个服务 → 客户端重挂 → `ls`/`cat` 抽查。二进制本身不在备份范围——重装 `grovefs` 即可,数据与元数据都在那一个根里。**分家部署要各自拷**:两个根是两条独立命令的产物(`meta-server --meta-dir` 与 `data-server --data-dir`),少拷一个都恢复不出来——`meta/` 里没有字节,`blocks/` 里没有名字。

**SQLite + 自研 HA**:standby 每 ~500ms 收到的是 `VACUUM INTO` 完整快照(在线备份语义),但它是**复制体不是归档备份**(仍建议对主/备任一侧做定期异地快照)。节点修复流程:

- 备机坏了→修好后直接 `systemctl start` 对应 standby meta-server:它从主继续收快照追平,不需要手工灌数据。
- 主机坏了→备自动提升(见 §12.1 日志);旧主修好后 `start`:发现更高 epoch **自动降级为 standby**,不会复活成双主(配了 `--witness` 时,即使旧主带更高 epoch 重启也会被仲裁挡在 standby,`test_ha.sh` 段 9 证明)。
- 两半都丢且要重建:从最近一份归档快照恢复 `<meta-dir>/meta/`,epoch 从头开始的前提是**所有 data-server 也同时换新**(否则残留 `.fence_token` 会挡住写——这是 fail-safe 的正确行为,不是损坏)。

**PostgreSQL 后端**:视图树备份完全交给 PG 工具链(`pg_dump`/`pg_basebackup` + WAL 归档/PITR);GroveFS 侧只备 `blocks/` + env 文件——key、审计与视图定义都已在 `grovefs_control` schema 里,单实例一次 `pg_dump` 同时覆盖树+控制面,多实例逐实例各一份、跨库 fork 的树随所在分片那份(`control` 套件实证),没有本地要单独冷拷的控制面文件。`--meta-store` 模式下自研快照备份 API 有意返回错误(设计如此)。可直接照抄的 dump/恢复/演练命令（含 DBA 建库与恢复后核对项）见 **§15.7**。

**treedb 后端**(`--meta-store treedb://host:port`):这一档的元数据**分两半，只备一半会丢东西**（两半的落点都是实测出来的，见下文末的端到端板）。**上半在引擎里**:那串 URI 只是一条 TCP 坐标 —— 它同时也是全部身份:treedb 实例在本仓没有 per-instance 用户名/密码可填,为什么如此、边界在哪、将来要加凭据得先动什么,见 `docs/adr/0003-treedb-address-identity.md`;那串坐标也可以写成逗号列表(`treedb://h1:p1,h2:p2`),让新树摊到多台引擎上,落点判据与只读副本的三条硬规矩见 `docs/adr/0004-treedb-load-aware-placement.md`;真正的树长在 `treedb-server` 进程的 `--dir` 目录里(一份快照 + 一条 WAL),而且**「有哪些视图」也在引擎**（`view list` 在 treedb 档下的权威来源就是引擎的 `Op::ListViews`）—— `<meta-dir>/meta/<view>/<view>.db` 在这种部署下**不存在**,照 SQLite 档去冷拷 `<meta-dir>` 会备到一棵空树。**下半在服务端本地的 SQLite 里**:apikey 落 `<meta-dir>/meta/_control/api_keys.db`、web 账户与授权落 `<meta-dir>/meta/_control/web_accounts.db`（各带 `-wal`/`-shm`，与 SQLite 档同一个控制面目录）,别名/fork/lens 定义也在服务端本地控制面,**不随引擎备份走**。所以要备的是**引擎目录（开了归档就连归档目录一起）+ 服务端那个 `<meta-dir>` 两样**;内容字节永远在 data-server 的 `blocks/` 里，与这两半无关。三种形状:

- **冷拷**:停 `treedb-server` 之后 `cp -a` 它的 `--dir`(优雅停服自带最后一次 checkpoint,故还原不依赖尾日志重放),RPO = 停服那一刻。**冷拷还原不走 `treedb-load`**——那把工具吃的是 `treedb-dump` / `treedb-backup` 产出的**文件** `F.dump`,不是 `cp -a` 拷出来的引擎目录;还原是把引擎目录原样放回、用**同版本**的 `treedb-server --dir D` 起服即可(端到端板 §3 正是这样把冷拷目录直接挂载成功的)。两半都要拷,`<meta-dir>` 那半边照 SQLite 档的老办法停服后 `cp -a` 即可。
- **在线切面**:`treedb-backup --primary HOST:PORT --out F.dump` —— 主不用停、也不用先 checkpoint,`--out -` 可直接接 gzip(摘要走 stderr,字节流不被污染)。落回用 `treedb-load --in F.dump --dir D` 把这**个文件**灌成一棵新引擎目录(目标须空或不存在,非空即拒:实测报 `refusing to restore into <目录>: it already has N entrie(s)`);两侧目录都得被对应进程独占。但切面固定在**某一个 seq** 上,不是持续追赶。
- **按时间点**:让 `treedb-server` 带 `--archive-dir A` 起步(checkpoint 在抹历史之前先把 WAL 段与将被覆盖的快照拷进归档),之后 `treedb-pitr --dir D --archive A --to-seq N --out NEW` 就能落在两次 checkpoint **之间**的任意一条 op 末尾 —— 这是唯一能做到这点的形状,`--dry-run` 先看计划不写字节。N 取 `treedb-server --stats` 打出的 `seq` 行(形如 `seq = 24 (snapshot 12)`;输出里**没有** `wal_seq` 这个字段):一条 op 可能产多条日志而 WAL 里没有组边界,落在组中间会得到「该 op 只生效一半」的状态。

三条不做:**无增量备份、无加密备份、无归档保留策略**(归档只增不减;清老段之前要确认被当锚点的那些快照还在)。两个坑:① `--archive-dir` 必须**从第一天就开** —— 关掉期间做过的 checkpoint 会在归档里留一个洞,越过它的恢复报缺口而不拼两边历史;② **换代要服务端与 grovefs 成对升**,`treedb-migrate` 只抬目录格式不抬线协议。引擎 v0.8.0 起版本协商强制,跨代混跑在 `VersionBegin` 当场被拒 —— v0.7.0 及以前那种「不报错、只读回垃圾」(同一条 `--stats` 在错代解出 `protocol = 0`、`wal = 0 B`,引擎 DESIGN §4.4 末四臂实测)自此不会再发生,闸门不再依赖开不开认证(`GROVEFS_TREEDB_KEY_FILE` 管的是另一件事:谁能连、线是否加密)。

诚实边界:引擎侧三形在 treedb 仓实测(其 DESIGN §6.7 / §6.10 / §6.11,2026-11-24 于 rev `a749266` 复跑:冷拷逐项相等、在线切面自洽、含 v0.7.0 三条批量记录的「归档 → PITR」恢复结果与停服冷 dump **逐字节相同**)。**本仓端到端也已跑通**:`bash .build-bin/test_treedb_backup.sh` 起真集群(引擎 `treedb-server` 带 `--archive-dir`、`meta-server --meta-store treedb://`、真 FUSE 挂载写真文件),把上面三种形状各恢复成一个新集群再挂载,**60 条断言全绿**(2026-11-24,rev `3b2da1b`,引擎 pin v0.7.0)。其中三条正是上文那两半与「归档」那句的根据:PITR 回到的水位**之后**建的视图会随引擎一起消失(目标 seq 30 落在锚点快照 24 与末写 44 之间,恢复时从归档段重放 6 条(`6 from 1 archive segment(s)`),证明这一档真读了 `--archive-dir` 而非只拷快照,恢复后 `view list` 只剩 `team`,挂那个视图直接以「无基树」被拒),而水位**之前**铸造的 api key 仍然可用(它在本地库里,不参与回滚)—— 所以引擎回滚之后，控制面与树是可以各说各话的，两半要按同一个时间点一起退。`blocks/` 里内容字节那一档与后端无关,照上表备。

**pin 门槛**(别照抄就跑,本仓各分支钉的引擎版本不一样):`treedb-backup`、`treedb-dump` / `treedb-load`、`--archive-dir` 与 `treedb-pitr` 这四个**都是引擎 v0.6.0 才有的二进制/旗标**,`treedb-standby --promote` 要 v0.4.0。按 `git show <分支>:Cargo.toml` 里 `treedb = { ..., tag = ... }` 那行实读:`master` 现已钉 `v2.0.0`(上面那些形状全部在 pin 之内;线协议自 v0.10.0 起就是 v9,而 v2.0.0 与它同代,从 v0.10.0 升上来不必再跑 `treedb-migrate`—— 设了 `GROVEFS_TREEDB_KEY_FILE` 的连接在认证之后默认再协商 ChaCha20-Poly1305 记录层,meta↔引擎与副本线都不再明文),集成前沿 `feat/treedb-hardlink` 曾钉 `v0.7.0`（上文那端到端板就是在这一支上跑的）。换引擎二进制时必须与服务端**成对**换 —— v0.8.0 起混代在 `VersionBegin` 当场被拒,且 SNAP_VERSION 3 → 4:旧目录先跑 `treedb-migrate` 再上新服务端。板上那个 pin 也是可执行的:`test_treedb_backup.sh` 开工先数引擎缺哪几个二进制,低于 v0.6.0 的档直接自跳过并报出缺的是谁,不会假装跑绿。

**迁到新机器/换系统**:元数据不绑定硬件(只存对象 key,路径是 key 的纯函数),整目录冷拷即可用;要按视图选择性迁移用 `view export/import`(详见 §3.4.2)。三个拓扑边界:多盘 `--data-dir` 的数量/顺序要一致(等盘克隆原位顶替可,增删/调序会重映射;或合并成单 root);条带 `s<N>:` 要保留 N 个 data-server 及顺序;整目录拷会把 HA `epoch` 带过去,旧主必须先停。PG 后端用 `pg_dump`/逻辑复制。

### 12.4 升级与滚动变更

**先看元数据布局有没有换代**:存储根还是 v1 扁平形态(`meta/` 下平铺 `team.db`/`refs.db`)时,任何要读视图树的命令都会拒绝并指名迁移动词——**不留双读过渡**(理由见 §4 的「目录名即类型」:v1 在 v2 的枚举器下看着像个空店,账本会把持有者记成零,`gc --apply` 于是回收全店字节)。查形态:`grovefs layout --meta-dir D show`;看计划:`grovefs layout --meta-dir D migrate --dry-run`;真迁:`grovefs layout --meta-dir D migrate`。迁移要求该存储根上没有活挂载、本机没有 grovefs 进程在用(两道静默门),逐文件先 checkpoint 折叠 WAL 再搬进 `meta/<view>/<view>.db` 与 `meta/_control/`;账本只记内容 key 不记路径,所以**不重写**。搬完再 `show` 确认(本版报 `layout: v3` 并附一行 `family mode: <…>`),然后起 meta-server。HA 备机、以及手工同步整个 `meta/`(nested 下定义与 fork 树嵌在各基目录内)的每台机器必须**各自**迁一遍。

**v3 家族布局(新二进制默认)**:在 v2「一棵树一个目录」之上,`meta-server` 报的布局已是 **v3**——一个基视图的**新建**家族成员(fork 的树、派生/别名的 `.layout`)默认落进基视图自己的目录,让目录结构直接显出「从属于谁」。三种家族策略记在 `meta/.family`(一行 `flat`|`nested`|`grouped`,缺省 `nested`),只决定**新建往哪落**、与已有文件无关(**读取一律扫描**,所以三种布局的存量都能解析、可混放共存):

| 策略 | fork `X`(基 `B`)的树+定义 | 派生 `lens_D`/别名 `bias_A` 的定义 |
| --- | --- | --- |
| `nested`(默认) | `meta/B/X/X.db` + `meta/B/X/X.layout` | `meta/B/lens_D.layout`、`meta/R/bias_A.layout` |
| `grouped` | `meta/B/forks/X/X.db` + 同目录 `X.layout` | `meta/B/views/lens_D.layout`、`meta/R/views/bias_A.layout` |
| `flat`(v2 形态) | `meta/X/X.db` + 同目录 `X.layout` | `meta/views/lens_D.layout`、`meta/views/bias_A.layout` |

选布局两条路:起服务时 `meta-server --family-layout flat|nested|grouped`(新存储默认 `nested`);对**已存在**的存储根随时改、免重启 `grovefs layout --meta-dir D set-family flat|nested|grouped`。`grovefs layout --meta-dir D show` 会打印当前 `layout: v3` 与 `family mode: <…>`。`set-family` 不改已有文件的物理位置(只改后续新建的落点),要清摊旧定义得手工搬或 `view rm` 重建。`grouped` 是给「基目录下家族成员太多、想要隔离子目录」准备的;`nested` 最显归属、`flat` 最贴旧版。

客户端二进制升级(单台无中断):`systemctl stop grove-mount@alice` → 替换 `/usr/local/bin/grovefs` → `start`。(stop 会干净卸载;直接 kill 二进制不行——死挂载要 `fusermount -u` 手工清。)

中心 server 升级(无 HA 拓扑,接受秒级 IO 暂停):替换二进制 → `systemctl restart grove-data-server grove-meta-server`。客户机挂载进程**不需要**跟着重启——远程链路对 server 重启透明(resilience 套件证明:连接池整体丢弃后有限退避重连);只有客户端侧协议/功能需要新版时才重挂。

HA 拓扑滚动升级(写不中断,切换瞬间除外):

```bash
# 1) 先升级并拉起 standby(追平快照)
# 2) stop primary → standby 在 ≤3s(PROMOTE_TIMEOUT)内提升,客户端自动切地址
# 3) 升级旧主并以 standby 角色拉起 → 见高 epoch 自动降级,回到初始形态
```

> 版本一致要求:线协议是自定义帧且**不带版本号**——兼容完全取决于 `M_OPEN` 确认包的能力字节宽度与解析宽严。该包固定携带三个能力字节(只读 / 可分页 / 内容只读)。新客户端严格校验三字节齐全,缺任一(对端只发两个字节的早期代)直接报人话错误 `meta-server handshake ack is missing the capability flags — this client is newer than the meta-server: upgrade the meta-server, or mount with a client of that server's own generation`,挂载不成立、绝不猜测默认。实测矩阵:三个字节都齐的同代部署(任意方向的 新↔旧 3 字节版)握手一致、读写都通;唯一需提醒的窗口是“两字节时代的旧客户端连当代服务端”——它把确认包按 `get(i).unwrap_or(0)` 宽容解析,会忽略第三个字节(内容只读),因而旧客户端挂载 **fork 视图**时不会在 FUSE 层给出内容只读的 `EROFS`(服务端不 gate 字节流,见 §7)。因此升级顺序:先把所有存储端与服务端升到三字节代,再不要拿两字节代客户端去挂 fork 视图。
>
> 同一条包里三字节之后还追加了**视图定义尾巴**(解析到的视图名、其 base、定义种类),客户端严格校验三段齐全,缺任一段报 `meta-server handshake ack is missing the view-definition tail — this client is newer than the meta-server: upgrade the meta-server, or mount with a client of that server's own generation`。这是**有意的 fail-fast**,不是隐性 bug:尾巴只用来在挂载时打印契约(§3.0 第 8 小节的挂载回显),猜一个默认值等于拿“看不见的定义形状”去解释此后每一个 `EROFS`。混跑矩阵因此多一格:**新客户端 × 无尾巴的旧服务端 = 挂载当场失败**(错误信息点名两侧升级动作),**旧客户端 × 新服务端 = 通**(追加式解析,旧端按自己的宽度读完就停,尾巴被忽略)——与上面三字节那条同一条升级纪律:先服务端、后客户端。

> **切换窗口的写重试要求**:stop primary 后到 standby 提升完成(≤3s `PROMOTE_TIMEOUT`)的窗口内,在途/首次的写往返可能失败(`EIO`,或经服务端门禁路径的 `EROFS`/`EPERM`)——这是转接窗口内旧连接失效的正常表现,实测为状态相关(同一操作有时 `rc=0`,耗时 ~0.8s)。调用方对切换窗口内的首次写应带重试(应用级重跑即可,幂等的追加除外——重试前确认上一次未落盘);写不中断的承诺只对切换完成后的新主成立。

### 12.5 故障处理速查表

| 症状 | 第一反应 | 解释 |
| --- | --- | --- |
| `ls` 报 `Transport endpoint is not connected` | `fusermount -u /mnt/x`(或 `grovefs umount -m /mnt/x`)后重启对应 mount 服务 | 挂载 daemon 死了/被 kill,留下死挂载点 |
| 挂载即报 `Permission denied` | 看错误里的**拒因原文**(随握手逐字节回传):`meta-server rejected the access token` / `no api key presented` / `unknown api key id` / `invalid api key secret` / `malformed api key` / `scoped to 'mcp', not 'mount'` / `this api key has been revoked` | `OP_OPEN`/`M_OPEN` 握手不过不重试,fail-fast;前者比对 token,后者查 `grovefs apikey list` 的 scope/revoked 列与 `apikey calls` 的归属行 |
| 挂载用着用着自己卸了(日志 `access refused by the server … — unmounting this view`) | `grovefs apikey calls` 看那把 key 是否被 revoke/过一分钟前刚被撤销 | 预期行为:服务端每秒复证活连接,撤销后首个往返即封停该挂载(§6),避免留一个还能读的服务端已不认的视图 |
| 写全部 `EPERM`、读正常 | `grovefs apikey list` 看该 key 是否 `--ro`(只读) | 只读 key 逐 op 服务端强制拒 `EPERM`、即时生效(不缓存);**这是权限不是故障**,故意区别于 `EROFS`。另一种来源:旧/改造客户端挂着派生(虚拟)视图名写(服务端派生只读门禁同样回 `EPERM`,§3.2) |
| 挂基名被拒 `"governed by an alias"`(本地与远端回显同一段文案,§3.4) | `grovefs view list` 查该真实名是否被纯别名治理 | 预期行为:别名是其唯一挂载入口;要恢复基名直挂,`grovefs view rm --name <别名>`(仅影响新挂载) |
| 远程挂载写全部 `EROFS` | `journalctl -u grove-meta-server` 看 `fenced/写冻结/promotion refused` 或角色;`findmnt` 看挂载行是否带 `ro` | 三种正常情形:① 该节点是 standby(只读等提升);② witness 多数派不可达触发 fail-safe 写冻结——修仲裁可达性,宁停写不双写;③ 挂的是**派生(虚拟)视图名**(只读契约,§3.2)——改挂基名写 |
| `flock` 看起来被占住、持有者机器已整机崩溃 | 等 ≤15s(`LOCK_LEASE_SECS`)lease 过期自动扫 | 无 `release` 信号时 lease 是唯一兜底;正常进程崩溃是即时回收 |
| data-server 重启后客户机 IO 卡一下又好了 | 无需动作 | 连接池整体丢弃后有限退避重连(resilience 证明) |
| 非 root 用户看不到挂载点/`allow_other` 不生效 | 查 `/etc/fuse.conf` 的 `user_allow_other`;查 fusermount SUID 位 | FUSE 惯例限制,与 GroveFS 无关 |
| `--meta-store postgres://…` 加了 `--peer` 启动即退 | 去掉 HA 参数 | PG 与自研快照 HA 互斥是设计决定(§6.2),高可用用 PG 流复制 |
| 大文件没看到条带分块 | 确认文件 ≥16MiB 且 manager 声明了多地址 data 列表(`manager define --data A,A2`) | 小文件自然只落 chunk0,是设计不是 bug |
| 挂载点磁盘写满 | 先扩 `blocks/` 所在盘；事后用 §12.6 的三条判据查“是业务量还是没回收” | 容量治理没有 magic:对象只增删不压缩,长期靠 `du` 斜率 + 物理/逻辑比值定位 |
| 任何要读视图树的命令报 `still uses the flat pre-v2 metadata layout` | `grovefs layout --meta-dir D show` 看形态、`grovefs layout --meta-dir D migrate` 迁 | 老存储根还是 v1 扁平布局,没有命令读它(§12.4);迁移前先停该存储上的挂载与本机 grovefs 进程 |

### 12.6 容量与回收的实话

- `unlink`(最后一个链接消失)时后端据 key 尽力删除对象/全部分块,幂等。**没有任何存活视图树命名、账本也不再记账的页**(孤儿)由离线命令 `grovefs gc` 审计/回收:默认只扫描,列出最大的孤儿、账本仍持有的键(先 `refs rebuild`)和被跳过的非对象项;`--apply` 才真删,且只删比 `--older-than`(默认 `24h`)更老的页,永不删账本仍持有的键,并要求本存储没有活挂载、本机没有 grovefs 进程(`--apply` 必须离线;硬链接 `import` 会继承源文件旧 mtime,所以年龄门是硬约束而不是仅供参考)。

  ```bash
  grovefs gc --meta-dir D                        # 只扫描:孤儿 / 账本持有 / 跳过项
  grovefs gc --meta-dir D --data-dir /data      # meta 与 data 分家时指向真正存 blocks/ 的根
  grovefs gc --meta-dir D --apply                # 回收 24h 以上的孤儿(离线)
  grovefs gc --meta-dir D --apply --older-than 0 --json   # 立即回收 + 机器可读
  ```

  守卫:任何视图树读不开就整体中止(跳过一棵树会把它的对象全误判成孤儿);账本仍持有的键只报告不删;`--data-dir` 与所有树零交集时拒绝(防 `--meta-dir`/`--data-dir` 配错,`--force` 可越过);PG 部署直接拒绝(树是 schema,字节归 data-server)。e2e 见 `gc` 套件(42 条断言:干净库/out-of-band 删树→held→rebuild→孤儿→grace→真删/非对象不删/本库挂载拒与他库同名不拦/错根防呆/PG 与非法时长拒绝/`--json` 字段)。

  **两档后端通用的是远程形态**:服务端读自己的树(SQLite/PG),字节向 data-server 枚举——操作员机器上既不需要 `meta/` 也不需要 `blocks/`,PG 部署下的孤儿回收就走它:

  ```bash
  grovefs gc --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" \
             --data-servers 10.0.0.5:50100,10.0.0.5:50101            # 只扫描
  grovefs gc --control-server 10.0.0.5:50111 --api-key "$ADMIN_KEY" \
             --data-servers 10.0.0.5:50100 --apply --older-than 24h   # 真删(离线)
  ```

  与本地形态同一套语义(`--older-than`/`--force`/`--json`/错根防呆都在服务端判),但两处“缺失”必须明说而不是假定掉:*静默证明只认服务端自己的会话*——`--apply` 拒绝的是“本 server 还服务着活会话”或“这些视图在本机还挂着”,回 `gc --apply refused: this deployment is in use — <view> (N live session(s) on this server); …; stop those mounts first (reclaim must run offline, and a mount on another machine is not visible from here, so stop it too)`;另一台机器上的挂载它看不见,所以那句话后半句是给操作员的作业而不是保证。`--data-dir` 与 `--control-server` 互斥(字节不在这台机器上)。e2e 见 `gcremote` 套件(44 条断言,两档:匹配/孤儿计数、宽限期经数据面生效、会话静默证明、错根防呆、`--json` 形状与本地/远程 flag 组合拒因)。
- 把 `du` 变成可判的三条：① **记斜率而不是记大小**（每周同一天追一行带日期读数，斜率对不上业务增量才叫异常）；② **除一遍逻辑量**——`blocks/` 是物理字节，挂载里看到的是逻辑字节，两者同量级才正常。逻辑量用 `grovefs du`（一次批量取全部对象字节，万级文件几十毫秒；在挂载里 `find` 走的是逐文件 stat，慢两个数量级）：

  ```bash
  grovefs du --home H --view V --total          # 本地 SQLite 部署：一个参数就够
  grovefs du --view V --meta-server M --data-servers A1,A2 --total   # 条带部署：给全 data-server 列表
  find /mnt/da -type f -printf '%s\n' | awk '{t+=$1} END{printf "logical %.2f GiB\n", t/1073741824}'
  ```

  字节来源判定不了时 `du` 拒绝出数而不是出一版 0：`--data-servers` > `--data-dir` > 元数据根，树来自 meta/PG 而两个地址都没给即报错；地址列表与对象 `s<N>` 布局台数不符（含同一棵树里有扩容前后的两代）也直接按方向报出该给哪几个地址，列表台数对但**顺序反了**同样报错不出数（否则整树会被量成一堆 0）。**只有确认缺失的对象**才计入 `warning: N of M object(s) are not in the data source and count as 0 bytes`；超时、拒连、读失败一律报错不出数，因为没人回答的字节不是 0 字节。

  ③ **比值 > 1 只有两个成因**：该删的没删（去视图里确认文件真 unlink 了），或 import/fork 的共享字节还被别的视图持着（`grovefs view --meta-dir D list` 看还有谁在引用，归零才物理回收，§5.3）。
- 最常见的第三种其实是事故:**绕过挂载直接 `rm meta/<view>/<view>.db` 不会触发后端删除**,对象会永远留在 `blocks/` 里(引用账本只会高估不会误删,所以它只占空间、不丢数据);回收账本可用 `grovefs refs --meta-dir D rebuild` 归位。归位后再跑一次 `grovefs gc --meta-dir D`,这些页会从 `ledger-held` 变成孤儿,`--apply` 才会回收;不重建则 `gc` 一直保守地不删。
- SQLite 视图库的回收在引擎内部处理(锁表事务回收、hardlink refcount GC);PG 模式下交给 VACUUM。

**对象丢失 / 数据源不对时,各命令会不会出声**(运维速查;完整回显与成因见 docs/docs.md §11.5):

| 情形 | 命令 / 路径 | 会出声吗 |
| --- | --- | --- |
| 整个对象不在选中的根里 | `du --data-dir`/`--data-servers` | **会**：stderr `warning: N of M object(s) are not in the data source and count as 0 bytes` |
| 数据源根本没给 | `du` | **会（拒统计）**：`no data source to measure: pass --data-servers … or --data-dir …` |
| 地址列表台数/顺序与 `s<N>` 布局不符 | `du --data-servers` | **会（拒统计）**：探测前按方向拒绝，绝不把布局错配说成对象丢失 |
| 条带对象**中间分块**真丢 | `du` | **会（判损坏）**：stderr `warning: N of M object(s) are damaged striped objects and are excluded from the total (their true size is unknown)`，损坏字节不计入总数 |
| 条带对象**首分块**真丢（后续分块仍在） | `du` | **会（判损坏）**：同上进 `damaged` 告警（`missing its leading chunk #0 …`），不再给错位极小值 |
| 条带对象**中间分块**真丢，经挂载读取 | 挂载内 `read`/`stat` | **不会（已知缺陷）**：`stat size` 截短到首个缺失分块的偏移（如 40 MiB 对象报 16 MiB），整读 rc=0 且内容纯为缺口前缀，缺口后存活分块亦不可见，不报 `EIO`；仅 `du` 判损坏 |
| 读一个对象已丢的文件（重挂后/fd 缓存已清） | 挂载内 `read`/`stat` | **不会（已知缺陷）**：`stat size=0`、整读 rc=0 空内容，不报 `EIO` |
| 对象被外部 `mv`/`rm`，但挂载已建立 | 挂载内旧 fd | **不会（且不可观察）**：data-server 按 key 缓存旧 fd，需清缓存/重启后才可测 |
| `view rm --base` 时数据根打不开 | `view rm --base` | **会**：`error: cannot open data root …` + 离线 `gc` 回收提示（分开陈述“树已删”与“字节未收”） |
| 条带对象全在远端、本机无 `blocks/` | `gc --meta-dir D`（审计） | **会（不误报为空）**：`objects: 0 local block(s) — N striped layout(s) … use \`grovefs du\` for their bytes` |

> 一句话选型：要“发现字节丢了”用 `du`（整对象不在数据源、列表不符、条带分块损坏都会出声；但挂载读丢失仍静默——属未实现项）；要“回收无人引用的页”用离线 `gc`；要“把账本归位”用 `refs rebuild`。挂载读本身不担当完整性校验。

### 12.7 变更后的回归验证

任何升级/配置变更后,在有构建环境的机器上跑一遍全板(段清单见 §10),或只跑关心的面:

```bash
bash .build-bin/run_all.sh                    # 全板(build 自动前置)
SKIP_BENCH=1 bash .build-bin/run_all.sh       # 纯功能回归，跳过吞吐基准
bash .build-bin/run_all.sh metasrv ha locks   # 只跑指定套件(build 自动补)
```

GREEN 判定:所有套件 PASS(`pg` 在无 PG 主机上自动 SKIP,不拉低 GREEN;`bench` 仅供参考、永不门控结果)。

---

---

## 13. 完整案例实操:一台存储机 + 一读写一只读客户端(手把手,每个参数都解释)

> 目标拓扑(固定 IP,照抄可用):
>
> ```
>                      存储服务器 192.168.1.10
>         ┌───────────────────────────────────┐
>         │ data-server :50100   字节存 /data/blocks/       │
>         │ meta-server :50110   权威树存 /data/meta/<view>/   │
>         │          (默认 embedded SQLite3,无需安装任何数据库)    │
>         │ manager   :50055   挂载坐标只从它签发的 roster 解析    │
>         └─────────┬─────────────────┬────────┘
>             ▲ 读写                   ▲ 只读
>  客户端A 192.168.1.11            客户端B 192.168.1.12
>  挂载到 /mnt/da(读写)           挂载到 /mnt/db(只读)
>         两台挂同一个 --view share → 同一棵权威树,A 写 B 秒可见
> ```
>
> 两台客户端挂的是**同一个视图 `share`**(共享同一棵树),只是 B 只读。如果 A/B 要看**互不可见**的两棵树,把 B 的 `--view` 换成另一个名字即可(§2 视图隔离)。

### 13.0 关于「数据库用 sqlite3」——先消除一个误解

GroveFS 的元数据引擎**默认就是 SQLite**,而且是用 `rusqlite` 的 `bundled` 特性把 SQLite **源码编译进了 `grovefs` 二进制**——它是进程内引擎,不是一个需要安装的数据库服务。所以:

- **不需要**在 192.168.1.10 上安装 `sqlite3` 命令行工具或任何数据库软件;
- **不要**给 `meta-server` 传 `--meta-store postgres://…`(传了才切 PG)——不传 = 本案例要的 SQLite;
- 权威树的物理形态就是普通文件 `/data/meta/share/share.db`(+同名 `-wal`/`-shm` 伴生文件,WAL 模式正常现象);
- 有写活动时**不要**用 sqlite3 CLI 去打开/复制这个文件(会撞上 WAL  checkpoint);要查看内容先停写,备份流程见 §12.3。

### 13.1 第一步:三台机器都装同一个二进制

在**构建机**(或存储机本身)编译,然后拷到每台机器:

```bash
# 构建机(只需 Rust 工具链;无需 pkg-config 与 libfuse 开发包,详见 §1)
cargo build --release
# 分发到三台机器并安装
for H in 192.168.1.10 192.168.1.11 192.168.1.12; do
  scp target/release/grovefs $H:/tmp/ && ssh $H 'sudo install -m 755 /tmp/grovefs /usr/local/bin/grovefs'
done
# 每台验证
grovefs --version
```

**意义**:GroveFS 是单二进制多角色——同一个 `grovefs` 程序,子命令决定它当存储端(`data-server`/`meta-server`)还是客户端(`mount`)。三台必须同版本(握手强制校验能力字节,混版直接报错)。二进制静态链入了 SQLite,客户机**除了 `fusermount` 没有任何额外依赖** 。

### 13.2 第二步:存储机(192.168.1.10)建目录与 token

```bash
sudo mkdir -p /data                             # 数据基目录;blocks/ 与 meta/ 都在服务首次启动时自动建
sudo mkdir -p /etc/grovefs                      # 配置目录
sudo bash -c 'umask 077; echo "GROVE_TOKEN=$(openssl rand -hex 16)" > /etc/grovefs/grovefs.env'
cat /etc/grovefs/grovefs.env                    # 记下这串 token,下一步 scp 给两台客户端
```

**意义与目录布局**:`/data` 这个盘将来长这样——

```
/data/
├─ blocks/            ← 文件的真实字节,一个文件=一个 UUID 命名的对象(或条带分块),按 key 哈希扇出在 256 个桶子目录里
└─ meta/              ← 一个视图一个目录
   └─ share/          ← 视图 share 的树目录
      └─ share.db     ← 它的权威目录树(目录项、权限、data_ref 指针)
```

「视图(树形目录)与对象(字节)分离」是 GroveFS 的根本设计:应用看到的层级树存在每视图一棵 `meta/<view>/<view>.db`,字节永远在 `blocks/`，二者靠目录项里的 `data_ref` 指针关联。token 则是集群准入口令:三台机器必须同一份,后文所有 `--token` 都取自它。

```bash
# 把同一份 env 分发到两台客户端(也可手工重复 13.2 生成后三处一致——用 scp 最保)
scp /etc/grovefs/grovefs.env 192.168.1.11:/tmp/ && ssh 192.168.1.11 'sudo mkdir -p /etc/grovefs && sudo mv /tmp/grovefs.env /etc/grovefs/ && sudo chmod 600 /etc/grovefs/grovefs.env'
scp /etc/grovefs/grovefs.env 192.168.1.12:/tmp/ && ssh 192.168.1.12 'sudo mkdir -p /etc/grovefs && sudo mv /tmp/grovefs.env /etc/grovefs/ && sudo chmod 600 /etc/grovefs/grovefs.env'
```

### 13.3 第三步:存储机手工起两个服务(先验后常驻)

开两个 SSH 窗口各跑一个(前台方便看报错,验完再换 systemd):

```bash
# 窗口 1:数据服务。TOK=$(grep -o '=.*' /etc/grovefs/grovefs.env | cut -d= -f2)
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$TOK"
# 窗口 2:元数据服务
grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --token "$TOK"
```

逐参数解释——`data-server`:

| 参数 | 本案例取值 | 意义 |
| --- | --- | --- |
| `--listen` | `0.0.0.0:50100` | 监听地址。**缺省是 `127.0.0.1:50052`(只接本机)**——要接两台客户端必须显式写 `0.0.0.0`;端口号本身自定,manager 声明对端口、客户端从 roster 解析到即可(50100/50110 是本文档约定值) |
| `--data-dir` | `/data` | 数据基目录:服务会在其下自动建 `blocks/` 子目录与 256 个桶,文件字节以 UUID 为 key 存入 `blocks/<2hex>/<key>`。**可传逗号分隔多路径(`/data,/mnt/d2,...`)= 机内多盘自动放置**:整对象按 key 哈希选定一条盘(客户端与 `data_ref` 全不知情,statfs 自动聚合容量)。但根列表对同一存储须**固定**——放置是哈希 mod 根数,列表与对象本身都不记录盘序号,故坏盘用等尺寸克隆盘**原位顶替**(同路径、同一位置、根数不变)照常定位;而增删盘或调换 `--data-dir` 顺序才会重映射所有 key、使旧对象按新布局不可达(放置层不报错、只静默 ENOENT);扩容宜一次性配齐多根,或在 OS 层用 LVM/mdadm 合盘后只挂单路径 `--data-dir`。server 只认这个布局,基目录指错 = 数据"丢"(其实是没去找) |
| `--token` | grovefs.env 里那串 | 数据面握手(`OP_OPEN`)口令。客户端不带对同一串 → 连接即 `PermissionDenied`,不重试。不给 = LAN-trusted 无鉴权,仅限全可信内网 |
| (可加 `--require-api-key`) | — | 把数据面准入改成**逐调用方可撤销的 API key**(客户端 `mount --api-key`):只收 `grovefs apikey create --for mount`(或 `any`)铸造的活 key,每次连(含被拒)落审计,且每秒复证活连接——撤销会断掉已建立的连接并使其自卸载。与 `--token` 同时给出则两道都得过;不给 = 行为与从前一致(只是依旧落审计)。key 库路径由 `--meta-dir <元数据根>` 指定,**默认取首个 `--data-dir`**(分盘部署时必须指对,指到没铸造过 key 的目录 = 一个也不放) |
| (可加 `--data-access-key HEX`) | — | 要求每次 `OP_OPEN` 携带一枚 **Data-Access Capability**,用这把共享 HMAC 密钥(与集群 `meta-server --data-access-key` 同值)校验;无合法能力即拒(`EACCES`)。堵住 rogue meta-server 复用本 honest data-server 的洞——签不出合法能力的客户端即便持正确 token 也打不开数据面。与 `--token`/`--require-api-key` 相互独立、同时开启则都得过;不给 = 帧里无能力字段、不校验。非 per-view ACL(数据面是扁平 KV),详见 §6.1.1 |

逐参数解释——`meta-server`:

| 参数 | 本案例取值 | 意义 |
| --- | --- | --- |
| `--meta-dir` | `/data` | **元数据根**(子命令参数):view 库落在 `<meta-dir>/meta/`(即 `/data/meta/share/share.db`)。优先于全局 `--home`——后者是默认根,同时给出时以 `--meta-dir` 为准 |
| `--listen` | `0.0.0.0:50110` | 同上,缺省 `127.0.0.1:50053` 只接本机;元数据面单独占一个端口,与数据面 50100 互不串扰 |
| `--token` | 同一串 | 元数据面握手(`M_OPEN`)口令,与数据面相互独立校验、建议用同一份便于管理 |
| (可加 `--require-api-key`) | — | 元数据面改按 `M_OPEN` 里的 API key 放行(`mount --api-key ID:SECRET`,或客户端 env `GROVEFS_API_KEY`):读的是同一份注册表(SQLite:`<meta-dir>/meta/_control/api_keys.db`;PG:`grovefs_control.api_keys`)——与 `grovefs mcp --require-api-key` / `grovefs apikey --meta-dir` **同一份注册表**,靠 scope 分入口;撤销能在首个往返内封停已建立的挂载(拒因随帧回传,挂载自卸)。详见 §6 / §3.5.1 |
| (可加 `--data-access-key HEX`) | — | 每接受一次 `M_OPEN`,就用这把共享 HMAC 密钥(hex)签一枚 Data-Access Capability 放进 ack 尾字节交给客户端,客户端再在每次 `OP_OPEN` 回放到 `data-server`。**必须与集群每个 `data-server --data-access-key` 同值**——经本 meta 挂载的客户端因此能开 honest data-server;缺此 key 的 rogue/外来 meta 签不出合法能力,其客户端被 data-server 拒。不给 = 不签发能力、数据面仅由 token/api-key 把关(行为不变)。详见 §6.1.1 |
| (可配 `--data-access-ttl SECS`) | `0` | 上一行签发能力的有效期(秒),仅在给了 `--data-access-key` 时有意义。`0`(默认)= 永不过期,长挂载跨 data-server 重启/重连不被半路切断;非零 = 每次 `M_OPEN` 盖 `now+TTL`,收紧重放窗口但过期需重挂 |
| (不传 `--meta-store`) | — | **这就是“数据库用 sqlite3”**——不传即 embedded SQLite,一 view 一 `.db`;传 `postgres://…` 才会切 PG(且与 HA 互斥,见 §11.9) |
| (不传 `--role/--peer/--witness`) | — | 单权威节点形态:本案例不做主备/仲裁,`192.168.1.10` 宕机 = 元数据面暂停(磁盘数据不丢)。要 HA 按 §11.8 扩 |

验证(第四台机器或本机另开窗口):

```bash
ss -lntp | grep -E '50100|50110'      # 两行都在,进程名 grovefs
```

两个前台窗口应分别打出一行 banner——`data-server listening on 0.0.0.0:50100 (host <存储机主机名>, 1 data root(s): /data)` 和 `meta-server listening on 0.0.0.0:50110 (base /data, role Primary)`;data 行回显主机名与根列表,是因为各节点根路径常常同名——翻日志时先认准 host 再认路径。长什么样的完整终端见 §13.11 实录①。

第三个单元是 manager——**必需**:`mount` 已不接受手敲的 `--meta-server`/`--data-servers`,坐标只能从 manager 签发的 roster 解析(§4.2)。它只在挂载那一刻被问一次,不在 IO 路径上;宕机不动活挂载,只让**新**挂载 fail-closed。`join.key`/`roster.key` 首次 `serve` 时铸在 `<state-dir>/manager/` 下,0600:

```ini
# /etc/systemd/system/grove-manager.service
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

拓扑要在 manager 那里声明一次(写在 `<state-dir>/manager/deployments.json`,`serve` 按 mtime 热重载,改拓扑不必重启 daemon):

```bash
sudo grovefs manager --state-dir /srv/mgr define --meta 192.168.1.10:50110 --data 192.168.1.10:50100
```

一个 deployment 就用默认的 `default`(客户端 `--deployment` 不给即指它);同时管多套集群才需要 `--name prod` 分开声明。声明里的 meta 列表是**有序故障转移列表**,data 列表是**完整成员集**(不是候选池)。

至于注册:上面两个 ExecStart 各在行尾补 `--member-id N --register-with 192.168.1.10:50055 --advertise-addr <本机对外 IP:端口> --join-key-file /etc/grovefs/join.key`(连不上 manager 照常服务,§4.2)。注册只决定 `manager status` 能不能报出"谁真的活着",不改变 roster 内容——roster 永远按声明原样返回,这也正是"声明了却没起来的 data-server 会把挂载拖失败"的原因。防火墙多开一个 50055,让节点与要挂载的客户机都达它——meta/data 面本身不依赖它。

### 13.4 第四步:存储机 systemd 常驻 + 防火墙

确认手工能起后,Ctrl-C 停掉两个前台进程,交给 systemd(unit 全文见 §11.4,路径换成本案例的):

```ini
# /etc/systemd/system/grove-data-server.service
[Unit]
Description=GroveFS data-server
After=local-fs.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token ${GROVE_TOKEN}
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target

# /etc/systemd/system/grove-meta-server.service
[Unit]
Description=GroveFS meta-server
After=local-fs.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStart=/usr/local/bin/grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --token ${GROVE_TOKEN}
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now grove-data-server grove-meta-server grove-manager   # enable=开机自起,now=立刻起

# 建应用要挂的视图:视图只能显式创建,名字不存在就挂会被 M_OPEN 拒
sudo grovefs view --meta-dir /data create --view share
```

**unit 里每个设置的意义**:`EnvironmentFile` 让 token 不进 unit 文件也不进 ps 命令行(命令行传口令会被 `ps aux` 同机任何用户看到);`LimitNOFILE=65535` 抬 fd 预算(不带就是 systemd 的 `DefaultLimitNOFILE` 1024,万级小文件批量拷入会在 data-server 侧 `EMFILE`,§11.0);`Type` 不写即 simple——两个 server 本就是前台阻塞式,systemd 直接盯进程存活;`Restart=on-failure` 崩溃自动拉起(OOM/段错误等非零退出),配合 §12.1 的日志巡检看有没有反复拉起;`After=local-fs.target` 保证 /data 所在盘挂载完成后才起服务。

防火墙(存储机执行,只对内网段开两个服务端口与一个引导端口):

```bash
sudo ufw allow from 192.168.1.0/24 to any port 50100 proto tcp
sudo ufw allow from 192.168.1.0/24 to any port 50110 proto tcp
sudo ufw allow from 192.168.1.0/24 to any port 50055 proto tcp   # manager:客户机要能问到 roster
# firewalld 等价:
# sudo firewall-cmd --permanent --add-rich-rule="rule family=ipv4 source address=192.168.1.0/24 port port=50100 protocol=tcp accept"
# sudo firewall-cmd --permanent --add-rich-rule="rule family=ipv4 source address=192.168.1.0/24 port port=50110 protocol=tcp accept"
# sudo firewall-cmd --permanent --add-rich-rule="rule family=ipv4 source address=192.168.1.0/24 port port=50055 protocol=tcp accept" && sudo firewall-cmd --reload
```

### 13.5 第五步:客户端 A(192.168.1.11)读写挂载

先预检 + 挂载点目录,并从存储机取回验签用的 roster key:

```bash
ls -l /dev/fuse && which fusermount fusermount3   # §11.0 三件套
sudo mkdir -p /mnt/da
# 存储机首次 `manager serve` 会把 roster.key 铸在 /srv/mgr/manager/ 下(0600、root 所有):
ssh 192.168.1.10 'sudo cat /srv/mgr/manager/roster.key' | sudo tee /etc/grovefs/roster.key >/dev/null && sudo chmod 600 /etc/grovefs/roster.key
# 不必为了 scp 把存储机那份改成 644——管道里的 sudo cat 已经够了
# 它是 HMAC 对称密钥:客户端拿它**验签**、不能拿它签发,所以只下发这一份,存储机那份仍保密
```

手工挂一把(`mount` 默认转后台,等挂载点就绪才返回;失败时后台的错误明细会回打到终端):

```bash
TOK=$(grep -o '=.*' /etc/grovefs/grovefs.env | cut -d= -f2)
sudo grovefs mount --view share \
     --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK" -m /mnt/da
# 两个服务坐标不从客户机抄——roster 解析时回显 manager 声明的那对地址(§4.2);
# 看到 "grovefs: mounted view 'share' at /mnt/da (background pid …)" 即成功;另开窗口:
echo hello-$(date +%s) | sudo tee /mnt/da/probe.txt && sudo ls -l /mnt/da
# 验证完 sudo grovefs umount -m /mnt/da 卸载(后台进程随之退出),下一步换 systemd
```

逐参数解释——`mount`:

| 参数 | 本案例取值 | 意义 |
| --- | --- | --- |
| `--home`(客户机**不需要传**) | — | 挂载不在本地落盘任何数据,此参数与数据面/元数据面都无关——两个坐标只从 `--manager` 的签名 roster 解析(§4.2);`--home` 只是节点侧动词(`view create`/`gc`/`import`/`apikey`/`du`)与两个服务自己的默认存储根,访问元数据的路径各自另有 `--meta-dir`,`--home` 仅作回退 |
| `--view` | `share` | 选树标签:挂哪棵权威视图。与 Linux 用户名无关(§2);A/B 用同一个名字才会共享同一棵树。`share` 必须先在中心 `grovefs view --meta-dir /data create --view share` 建好(不建就挂即拒) |
| `--manager` | `192.168.1.10:50055` | 挂载引导服务地址:客户机**唯一**手写的服务坐标,`mount` 从它的签名 roster 解析出下面两个面(§4.2);手敲的 `--meta-server`/`--data-servers` 已从 `mount` 移除 |
| `--roster-key-file` | `/etc/grovefs/roster.key` | 验 roster 签名的 key(64 hex);缺它即拒挂——没人验签的 roster 等于「谁回答就听谁的」 |
| roster 解析出的 data 地址 | `192.168.1.10:50100`(由 manager 声明) | 数据面:文件字节走自定义 TCP 帧到这个 `data-server`,不碰本机盘(非 NFS)。roster 里的列表为多地址才启用跨机条带,单地址无条带 |
| roster 解析出的 meta 地址 | `192.168.1.10:50110`(由 manager 声明) | 元数据面:目录树由中心 `meta-server` 提供——这是“多机共享一棵树”的根;同时它也订阅失效推送(谁写了什么,这台机下次访问即时重取)。roster 可为有序故障转移列表(§11.8) |
| `--token` | grovefs.env 那串 | 同时递给数据面 `OP_OPEN` 与元数据面 `M_OPEN` 两处握手;不匹配 = 挂载命令直接报权限错,fail-fast |
| (可加 `--api-key`) | — | 服务端开了 `--require-api-key` 时递上的 per-caller 凭据 `<id>:<secret>`(`grovefs apikey create --for mount` 铸造);也可导出 `GROVEFS_API_KEY` 让密钥不进 argv。缺失/无效/已撤销/只给 mcp scope = 挂载 fail-fast 并打印具体拒因;被撤销的 key 封停**正在用**的挂载(§6) |
| `-m` / `--mountpoint` | `/mnt/da` | 挂载点。**注意它是选项,必须带 `-m`/`--mountpoint`,不是写在行尾的位置参数**(实测:裸写报错 `unexpected argument`)。目录不存在会被自动创建 |
| (不加 `--ro`) | — | 读写模式(默认) |
| (不加 `--no-cache`) | — | 默认靠 meta-server 的实时失效推送保新鲜(§4),不需要 `--no-cache` 的零缓存代价;只有要极端旁路内核缓存时才加 |
| (不加 `--threads`) | — | 缺省 4 个 FUSE 工作线程并发派发,每线程独立 `/dev/fuse` fd;IO 密集可调大,`0`=单线程仅供 A/B 对照 |

验完手工后常驻,用 systemd(本案例挂载点不叫 `/mnt/<view>`,所以用固定 unit 而非 §11.5 的模板实例):

```ini
# /etc/systemd/system/grove-mount.service
[Unit]
Description=GroveFS mount share -> /mnt/da
After=network-online.target
Wants=network-online.target
[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStartPre=-/usr/bin/fusermount -u /mnt/da      # 清掉上次异常退出可能留的死挂载;- 表示失败也继续
ExecStart=/usr/local/bin/grovefs mount --view share --foreground --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token ${GROVE_TOKEN} -m /mnt/da
Restart=on-failure
RestartSec=2
[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload && sudo systemctl enable --now grove-mount
findmnt -T /mnt/da        # 期望:fstype fuse[.passthrough]，源 grovefs:share
```

> 若挂载点要让**其他用户也能访问**,ExecStart 加 `--o allow_other`,并在存储机之外、这台客户端的 `/etc/fuse.conf` 打开 `user_allow_other`(FUSE 惯例限制,与 GroveFS 无关)。

### 13.6 第六步:客户端 B(192.168.1.12)只读挂载

与 A 几乎同一条命令,只改两处:`-m /mnt/db` 和加 `--ro`:

```bash
sudo mkdir -p /mnt/db
TOK=$(grep -o '=.*' /etc/grovefs/grovefs.env | cut -d= -f2)
sudo grovefs mount --view share \
     --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK" --ro -m /mnt/db
```

| 参数 | 本案例取值 | 意义 |
| --- | --- | --- |
| `--ro` | (布尔开关) | 只读挂载。双保险:内核 `MS_RDONLY` + 文件系统侧守卫,所有写意图操作(create/write/mkdir/unlink/rename/chmod/truncate…)一律 `EROFS`。数据面/元数据面命令一字不变,只是这台客户端声明自己不发写 |

常驻 unit——B 机上**完整内容**如下(不是简写,照抄可用;路径 `/usr/bin/fusermount` 若你机上是 `fusermount3`,把 ExecStartPre 里的命令名换掉即可):

```ini
# /etc/systemd/system/grove-mount.service   ← 客户端 B(192.168.1.12)
[Unit]
Description=GroveFS mount share -> /mnt/db (read-only)
After=network-online.target
Wants=network-online.target

[Service]
EnvironmentFile=/etc/grovefs/grovefs.env
LimitNOFILE=65535
ExecStartPre=-/usr/bin/fusermount -u /mnt/db
ExecStart=/usr/local/bin/grovefs mount --view share --foreground --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token ${GROVE_TOKEN} --ro -m /mnt/db
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now grove-mount
findmnt -T /mnt/db        # 期望:源 grovefs:share,挂载选项列里带 ro
```

**验收(两台一起验,这是本案例的核心卖点)**:

```bash
# A(192.168.1.11):
echo hi-$(date +%s) | sudo tee /mnt/da/from_a.txt
# B(192.168.1.12)——写完立刻,不等轮询:
sudo cat /mnt/db/from_a.txt          # 期望:即时看到同内容(实时失效推送)
sudo touch /mnt/db/x                 # 期望:Read-only file system (EROFS)
```

> **诚实边界——`--ro` 是客户端侧声明,不是服务端强制**:`--ro` 拦住的是这台机器上的正常写路径;但如果 B 机上的人自己重新 `grovefs mount` 一次不带 `--ro`(他拿得到 token),服务端并不会认出“这台机该只读”——token 是集群准入、view 是选树,都不区分主机。要**服务端硬只读**,按 13.7 用一把 `--view` 绑定的 `--ro` key(服务端逐 op 强制,不依赖客户端自觉带 `--ro`)。

### 13.7 可选加固:服务端硬只读（视图绑定 / 只读 API key）

思路:给两台的挂载各配一把**视图绑定的 key**——A 用读写 key、B 用只读 key（`--ro`），中心服务端逐 op 强制，只读不再依赖客户端自觉带 `--ro`。存储机上铸造（`--meta-dir /data` 与 meta-server 指同一个元数据根，`--for mount` 使其只开门挂载面）：

```bash
sudo grovefs apikey --meta-dir /data create --label A-rw --for mount --view share          # A:读写 key
sudo grovefs apikey --meta-dir /data create --label B-ro --for mount --view share --ro     # B:只读 key
sudo grovefs apikey --meta-dir /data list                                                  # 确认两行（view=share，rw/ro）
```

然后 meta-server / data-server 都加 `--require-api-key`，两台客户端的 ExecStart 用 `--api-key` 呈递各自的 key 并重启服务（改后两行全文，直接替换原 ExecStart）：

```ini
# 服务端(存储机)两服务都开门:meta-server ... --require-api-key;data-server ... --require-api-key --meta-dir /data

# 客户端 A 的 /etc/systemd/system/grove-mount.service 改成:
ExecStart=/usr/local/bin/grovefs mount --view share --foreground --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --api-key ${GROVE_A_KEY} -m /mnt/da

# 客户端 B 的改成(--ro key 已由服务端强制,客户端 --ro 可留作双保险):
ExecStart=/usr/local/bin/grovefs mount --view share --foreground --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --api-key ${GROVE_B_KEY} --ro -m /mnt/db
```

```bash
# 两台客户端各自改完后:
sudo systemctl daemon-reload && sudo systemctl restart grove-mount
```

| 参数 | 意义 |
| --- | --- |
| `apikey create --for mount --view share [--ro]` | 铸一把只能开 `share` 视图的挂载凭据；`--ro` 令其只读。**key 绑定视图后，拿它开别的视图在 `M_OPEN` 处 `E_AUTH` 拒** |
| `--ro`（key 侧） | 只读 key:读放行，每个写意图 op 在服务端**逐条动态重查**、回 `E_NOTPERM`（客户端看到 Operation not permitted；data 面内容写 `EROFS`）——不是故障，是鉴权拒绝 |
| `--api-key <ID:SECRET>`（或 env `GROVEFS_API_KEY`） | 挂载时在 `M_OPEN`/`OP_OPEN` 呈递这把 key（env 让密钥不进 argv）。撤销即断开该挂载并使其自卸载，其他 key 不受波及 |

验证:B 机即使去掉客户端 `--ro` 重挂，只要用的是 `--ro` key，写仍被服务端拒；`apikey revoke` 掉 A 的 key 后，A 上存活挂载的首个服务端往返即被拒（逐 op 复证）。

### 13.8 第七步:案例专属验收清单 + 回退

```bash
# ① 存储机:两服务 active 且开机自起
ssh 192.168.1.10 'systemctl is-enabled grove-data-server grove-meta-server && systemctl is-active grove-data-server grove-meta-server'
# ② A 写 → B 秒读(失效推送);B 写 → EROFS/EPERM。见 13.6 验段
# ③ 字节确实落在存储机,不碰客户端盘
ssh 192.168.1.10 'find /data/blocks -type f | head; sqlite3 --version 2>/dev/null || echo "无需 sqlite3,正常"'
#    注:对象按 key 哈希分布在 blocks/ 的 256 个桶里,用 find 看对象;share.db 是 SQLite 库文件,勿在有写活动时直接打开/拷贝
# ④ 中心重启后客户端自愈
ssh 192.168.1.10 'sudo systemctl restart grove-data-server'   # 之后回 A 继续读写,自动重连
# ⑤ 干净卸载与重挂(A 机同理)
ssh 192.168.1.12 'sudo systemctl stop grove-mount && findmnt -T /mnt/db | grep -q grovefs && echo 残留 || echo 已卸载'
# ⑥ 挂载引导(必需):grove-manager active,`grovefs manager status --server 192.168.1.10:50055 --join-key-file /srv/mgr/manager/join.key`
#    应列出 define 声明的**全部**成员(roster 是声明集不是健康子集)。manager 宕机只挡新挂载,活挂载照旧。
```

全绿即部署完成。回退也简单:两台客户端 `systemctl stop grove-mount` → 存储机 `systemctl disable --now grove-manager grove-data-server grove-meta-server`(先停 manager:它不在,新挂载本来就起不来,先停它可以分清“引导掉了”与“服务掉了”);磁盘上 `/data` 里的东西不删就是完整备份(§12.3),想彻底重来直接格式化数据盘(确认已备份后)。

日常维护(巡检关键字/备份/升级/故障表)全部适用 **§12**,IP 对应关系:存储机=192.168.1.10,写端=192.168.1.11,只读端=192.168.1.12。

### 13.9 每台机器的文件与命令总表(跟着这张表做,零回头)

**存储机 192.168.1.10 要建的文件(共 4 个):**

| 文件 | 内容在哪节 |
| --- | --- |
| `/etc/grovefs/grovefs.env` | §13.2 第三条命令生成 |
| `/etc/systemd/system/grove-data-server.service` | §13.4 第一个 ini 块全文 |
| `/etc/systemd/system/grove-meta-server.service` | §13.4 第二个 ini 块全文 |
| `/etc/systemd/system/grove-manager.service` | §13.3 挂载引导块全文(必需:挂载坐标只从它解析) |

执行顺序(存储机):`mkdir`(§13.2)→ 手工起两服务验证(§13.3)→ Ctrl-C → 写三个 unit 并 `manager define` 声明一次拓扑(§13.3)→ `daemon-reload` + `enable --now`(§13.4)→ 防火墙三条:50100/50110/50055(§13.4)。可选加固再加一步:视图绑定 / 只读 key 两条(§13.7)。

**客户端 A 192.168.1.11 / 客户端 B 192.168.1.12 各要建的文件(共 3 个,两台同构):**

| 文件 | 内容在哪节 |
| --- | --- |
| `/etc/grovefs/grovefs.env` | §13.2 末尾 scp 分发(不用重建,和存储机同一份) |
| `/etc/grovefs/roster.key` | 存储机首次 `manager serve` 铸在 `/srv/mgr/manager/roster.key`,scp 下来即可(§13.5 预检块) |
| `/etc/systemd/system/grove-mount.service` | A 用 §13.5 的 ini 全文;B 用 §13.6 的 ini 全文 |

执行顺序(每台客户端):预检三件套 + `mkdir /mnt/xx`(§13.5/13.6)→ 手工挂一把验证(§13.5/13.6)→ Ctrl-C → 写 unit → `daemon-reload` + `enable --now` → `findmnt` 确认。若做了 §13.7:ExecStart 换成 §13.7 的对应行后再次 `daemon-reload + restart`。

### 13.10 本案例参数小抄(一张表看全部)

| 机器 | 命令 | 作何用 |
| --- | --- | --- |
| 存储机 | `grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token $TOK` | 字节存储面:`--listen` 接全网卡、`--data-dir` 基目录(自动建其下 `blocks/`)、`--token` 数据面口令 |
| 存储机 | `grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --token $TOK` | 元数据面(默认 SQLite):`--meta-dir` 指元数据根(视图库在其 `meta/` 下)、不传 `--meta-store`=SQLite、不传 `--role/--peer`=单节点 |
| 存储机 | `grovefs view --meta-dir /data create --view share` | 显式建基视图:`share` 不建就挂会在 `M_OPEN` 被拒;库落在 `/data/meta/share/share.db` |
| 客户端A | `grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token $TOK --run-as-uid 1001 -m /mnt/da` | 读写挂载:`--view` 选树、`-m` 必填不可当位置参数、不写 `--no-cache` 靠默认推送保新鲜 |
| 客户端B | 同 A 改 `--ro --run-as-uid 1002 -m /mnt/db` | 只读挂载:`--ro` 拦本机正常写路径;配合中心对该客户端的 `--ro` key = 服务端硬只读 |
| 存储机 | `grovefs apikey --meta-dir /data create --for mount --view share [--ro]` | 视图绑定 / 只读 key:key 只能开 `share` 视图(开别的 `M_OPEN` 处 `E_AUTH` 拒);`--ro` 令每个写意图 op 服务端拒(`E_NOTPERM`→`EPERM`)、`revoke` 即时生效 |
| 存储机 | `grovefs manager --state-dir /srv/mgr define --meta 192.168.1.10:50110 --data 192.168.1.10:50100`(再 `serve --listen 0.0.0.0:50055`) | 挂载引导(§4.2):define 声明权威拓扑(mtime 热重载),serve 铸 join/roster 两 key 并回答查询——roster 按声明原样返回,不收缩成健康子集 |
| 客户端A/B | `grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token $TOK -m /mnt/da` | 用签名 roster 替掉两个手抄坐标:一次查询拿回坐标、挂载不代理任何流量,manager 之后宕机只让**新**挂载 fail-closed |

### 13.11 全程终端实录(真实实测输出,逐字未改)

拍摄条件:grovefs 0.1.0 @ Ubuntu 20.04,**本机四进程等价拓扑**——manager、两个服务与两个客户端挂载全在一台机器上、只走 `127.0.0.1`。实录里的端口 `15055/15100/15110` 是本机沙箱的真实端口,对应三机案例的 `192.168.1.10:50055/50100/50110`;`/tmp/grove_case/…` 对应存储机的 `/data` 与客户端的 `/mnt/da|/mnt/db`。以下每一段都是真实终端回显(含中文报错);token 与 apikey 是一次性随机值、已作废,key 明文在实录里写作 `<id>:<secret>`。重跑脚本:仓库 `.build-bin/run_case_demo.sh`,回显逐字一致——只有 token、key id/secret 与时间戳每次是新值。

**① 存储机:声明拓扑、起 manager、起两服务、显式建视图**

```console
$ grep -o '=.*' /etc/grovefs/grovefs.env | cut -d= -f2
ed68c256d28e807312f77515aee6699b
$ grovefs --home /data manager define --meta 127.0.0.1:15110 --data 127.0.0.1:15100   # 拓扑只在这里声明一次
deployment 'default' declared in /tmp/grove_case/gm/manager/deployments.json
  meta (failover order): 127.0.0.1:15110
  data (complete member set): 127.0.0.1:15100
  declaration epoch 1
  next: every address above must be a RUNNING server started with --register-with — a roster ships the full declared set (a stripe's members are not a candidate pool), so one declared-but-down data-server fails mounts instead of being skipped. `manager status` shows who has actually registered.
$ grovefs --home /data manager serve --listen 127.0.0.1:15055   # 前台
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
$ ls /tmp/grove_case/data                        # 两个服务启动时自动把骨架建好了
blocks
meta
$ ls /tmp/grove_case/data/blocks | wc -l         # 256 个桶是启动时预建的,不等第一个文件
256
$ ls /tmp/grove_case/data/blocks | head -3 ; find /tmp/grove_case/data/blocks -type f | wc -l
00
01
02
0                                                # 还没写文件,桶里一个对象都没有是对的
$ grovefs view --meta-dir /tmp/grove_case/data create --view share   # 视图是显式创建的:M_OPEN 拒绝没有树的名字
created BASE view 'share' at /tmp/grove_case/data/meta/share/share.db
  deletes in a base view free the underlying object once no other view references it;
  reshape it with `view define` or publish it under a name with `view alias`.
```

**② 客户端 A:读写挂载 + 写文件**

```console
$ grovefs mount --view share --manager 127.0.0.1:15055 --roster-key-file /data/manager/roster.key --token "$TOK" -m /tmp/grove_case/mnt_da   # 远程挂载不需要 --home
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

写完后回到**存储机**看副作用——两个文件就恰好两个对象(对象按 key 的 FNV-1a 哈希落进 256 个桶目录之一,桶名两位 hex),元数据在 `meta/<视图>/<视图>.db`(一棵物理树一个目录,见 §13.1.1):

```console
$ find /tmp/grove_case/data/blocks -type f
/tmp/grove_case/data/blocks/40/9ee71f59-bf58-489a-b957-387f7ac04201
/tmp/grove_case/data/blocks/53/06c14bea-56c7-4f27-a64f-a00fea4ed0f7
$ ls /tmp/grove_case/data/meta
_control
share
```

`share/share.db`(+WAL 伴生文件)是这棵树的元数据;`_control/` 存钥匙/定义/账本等控制面库。

**③ 客户端 B:只读挂载,读得到、写不进**

```console
$ grovefs mount --view share --manager 127.0.0.1:15055 --roster-key-file /data/manager/roster.key --token "$TOK" --ro -m /tmp/grove_case/mnt_db
manager 127.0.0.1:15055: deployment 'default' epoch 1 resolved meta [127.0.0.1:15110] data [127.0.0.1:15100] (signature verified, valid for 300s more)
using remote metadata service at 127.0.0.1:15110
using remote data service at 127.0.0.1:15100
mounting view 'share' at /tmp/grove_case/mnt_db (fully remote: no local store, read-only)
grovefs FUSE caps granted: ASYNC_READ=true BIG_WRITES=true PARALLEL_DIROPS=true POSIX_LOCKS=true FLOCK=true WRITEBACK=true ATOMIC_O_TRUNC=true AUTO_INVAL_DATA=true READDIRPLUS=true MAX_PAGES=true; max_write req 4 MiB
$ findmnt -T /tmp/grove_case/mnt_db                # 注意 OPTIONS 里是 ro
TARGET                 SOURCE        FSTYPE OPTIONS
/tmp/grove_case/mnt_db grovefs:share fuse   ro,nosuid,nodev,relatime,user_id=1005,group_id=1005
$ cat /tmp/grove_case/mnt_db/from_a.txt           # A 刚写的,这边直接能读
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

**④ 跨客户端即时可见(实时失效推送,不是轮询)**

```console
# 客户端 A 上：
$ echo "round2-$(date +%s)" > /tmp/grove_case/mnt_da/round2.txt
# 客户端 B 上立即 cat，没刷任何东西：
$ cat /tmp/grove_case/mnt_db/round2.txt
round2-1795345375
```

**⑤ 存储机:视图绑定 / 只读 key 加固 + 干净收尾**

把只读从"客户端自觉带 `--ro`"升级为"服务端逐 op 强制":给读写端与只读端各铸一把绑定 `share` 视图的 key(`--meta-dir` 与 meta-server 同名,指同一个元数据根;只读那把再加 `--ro`)。命令与 §13.7 同一套,只是把元数据根指向本案例的 `/tmp/grove_case/data`:

```console
$ grovefs apikey --meta-dir /tmp/grove_case/data create --label reader --for mount --view share --ro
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
```

> 本文注(非命令回显):绑定到某一视图的 key 只能开那一个视图;`--ro` 在服务端带 `--require-api-key` 时逐 op 强制——凭据才是逐调用方的门。key 列印的是入库的头尾指纹,不是 secret(明文不落盘,见 §19)。

客户端用 `--api-key '<id>:<secret>'`（或 `export GROVEFS_API_KEY`）呈递这把 key 后重挂;B 换成 `--ro` key 后,即使去掉客户端 `--ro` 重挂,写仍被服务端拒（`E_NOTPERM`→`EPERM`）。服务端需给 meta-server / data-server 加 `--require-api-key`（见 §13.7）。收尾卸载（实录;`grovefs umount -m` 会同时收掉后台挂载进程,不必用系统 `umount`）:

```console
$ grovefs umount -m /tmp/grove_case/mnt_da; grovefs umount -m /tmp/grove_case/mnt_db
unmounted /tmp/grove_case/mnt_da
A umount ok
unmounted /tmp/grove_case/mnt_db
B umount ok
```

> 实录没拍的三件 systemd 相关事(`enable --now` 后开机自起、崩溃自动拉起、重启后 token 从 env 注入)属标准 systemd 行为,本沙箱无 systemd 未实测——在真机上按 §13.8 验收清单①④⑤跑一遍即验。

---

## 14. 进阶:数据目录定制 与 客户端显示方式

> 回答两个高频问题:① 服务端盘很多/数据量很大,数据目录怎么定置、存量数据怎么进来;② 同一批数据,不同客户端能不能看到不同的组织形状。

### 14.1 服务端的数据目录:两个各自独立的旋钮

| 旋钮 | 存什么 | 能放哪 |
| --- | --- | --- |
| `data-server --data-dir DIR` | 数据基目录:启动时自动建 `<root>/blocks/` 与 256 个桶,字节按 key 哈希存入 `blocks/<2hex>/<key>`;可逗号分隔多路径做多盘自动放置(整对象按 key 哈希选盘;根列表须固定,增删盘会重映射所有 key) | 任意路径/任意挂载点,不存在会自动建 |
| `meta-server --meta-dir DIR` | 权威视图树 `<meta-dir>/meta/<view>/<view>.db`(控制面另有 `meta/_control/`;SQLite 后端形态,PG 后端下两者全 进 `grovefs_control`) | 任意路径,与对象盘可不同盘 |

大数据量放独立大盘的例子(192.168.1.10 上 /data 只是小系统盘,对象盘另挂 /mnt/bigdisk):

```bash
# /etc/fstab 或手工挂好大盘后,把 unit 的 --data-dir 改掉并声明挂载依赖:
# ExecStart=/usr/local/bin/grovefs data-server --listen 0.0.0.0:50100 --data-dir /mnt/bigdisk --token ${GROVE_TOKEN}
# [Unit] 加两行,保证大盘挂载完成才起服务(否则服务会在空盘上开局):
#   Requires=mnt-bigdisk.mount
#   After=mnt-bigdisk.mount
sudo systemctl daemon-reload && sudo systemctl restart grove-data-server
```

**搬迁已有对象目录**(安全,因为 key 只是 UUID、不含路径信息):

```bash
# ① 客户端停写(建议 systemctl stop grove-mount)② 停两服务 ③ 整体 rsync ④ 改 --data-dir ⑤ 拉起
rsync -a /data/blocks/ /mnt/bigdisk/blocks/
```

> **例外——条带文件的搬迁**:条带布局自描述在 `data_ref`(`s<N>:<stripe>[:<fp>]:<uuid>`)里——配了 `--member-id` 时 chunk i 落在哪台由成员**身份**决定,列表顺序随便排,已写条带文件照常找回;未配时由 roster 解析出的列表**顺序**(即 `manager define --data` 的列出顺序,`servers[i%N]`)决定,多地址列表迁移时顺序一变,已写条带文件就找不回分块。两种模式下**台数**都必须保持一致。单地址 `--data-dir` 搬迁无此问题。

**多块盘/容量扩展**：两条正路① 一条 data-server 挂多盘：`--data-dir /data,/mnt/d2,...` 逗号分隔多存储根,整对象按 key 哈希自动放置到其中一条盘,`df`(statfs)自动聚合全盘容量——但根列表对同一存储须**固定**(放置是哈希 mod 根数,增删盘会重映射所有 key、使旧对象按新布局不可达),故宜一次性配齐多根;② 起多台 data-server + `manager define --data a,b,c` 条带(≥16MiB 才分块,小文件只落一台;链路未饱和才有带宽收益,见 §5.2 诚实标注)。也可在 OS 层用 LVM/mdadm 把多盘合成一个文件系统再挂给单路径 `--data-dir`。没有 per-directory 配额与存储分层(未实现)。

> **换盘不影响定位,增删/调序才影响**:落盘位置是 key 的纯函数(哈希 mod 根数)现场重算,`--data-dir` 列表与对象本身都不记录"第几块盘"。故坏盘用等尺寸克隆盘**原位顶替**(同路径、`--data-dir` 里同一位置、根数不变)后数据照常定位——盘内容与其内部 256 桶扇出都是按 key 寻址的整块拷贝,无需重建任何索引。反之一旦**增、删、或调换 `--data-dir` 顺序**,取模基数变、所有 key 重映射,旧对象按新布局寻址即不可达;放置层不做 remap 守卫,只会静默 ENOENT(跨 server 条带则在 roster 解析出的 `--data-servers` 台数/顺序对不上时直接拒挂并报 `refusing to remap`)。运维上把 `--data-dir` 列表当作不可变配置:等盘克隆原位替换可,原地扩容/重排不可,需扩容走"全量重灌到新固定布局"。

### 14.2 存量大量数据怎么进来:两条正路,首选零拷贝 `grovefs import`

**首选——原地登记不搬家**(同文件系统,§3.3):字节零复制、秒级完成(只建链接+目录项,不读内容)、时间戳/权限保真:

```bash
# 在存储机上(能同时触到 meta 根与 blocks 根的机器)一条命令登记整棵树
grovefs import --meta-dir /data/cluster --view legacy --source /data/legacy --prefix /legacy
# 跨设备的源?import 自动退化为流式拷贝并如实计数(仍可用,只是不再零字节)
```

**备选——经 FUSE 写路径灌入**(需要重组/清洗数据、PG 后端、或想让大文件享受 ≥16MiB 跨 server 条带时):

```bash
# 在任一台已挂载的客户端(或存储机自己也挂一份)分批灌入
rsync -a /srv/legacy/ /mnt/da/imported/           # 目录层级、权限随写自动成型
# 单文件经挂载写入时回调是 1 MiB 一段(本机实测,见 §8),够不到 ≥4MiB 的分片写阈值;roster 解析出的 data 列表为多地址且 ≥16MiB 自动条带(条带按偏移分配,与回调尺寸无关),导入无需特殊调优
# 导完抽验:中心对象目录在增长,视图树里能看到层级
ls /data/blocks | head && find /mnt/da/imported -maxdepth 2 | head
```

两条路的取舍:import 零拷贝但导入对象是**单文件对象**(不走条带),且靠 TTL 而非事件推送向在线挂载收敛;rsync 灌入多一份字节但新写大文件可条带、新文件即时推送可见。注意(均为实现事实,不吹导入速度):经 FUSE 写入的吞吐上限在帧链路与中心盘,TB 级存量建议低峰分批;每百万级文件会让 `meta/<view>/<view>.db` 相应增长(一行节点+目录项),属正常。

### 14.3 客户端的“显示方式”由哪些机制决定

| 机制 | 效果 | 适用 |
| --- | --- | --- |
| **不同 `--view` = 不同树** | 两棵完全独立的层级,互不可见;想要不同组织形状最彻底的方式 | A/B 看根本不同的东西 |
| **同 `--view` = 同一棵树** | 字节一份,所有挂载点看到完全相同的权威树(实时同步);B 只读用 `--ro` 或只读 key(§13) | A/B 共享同一批数据 |
| **`mount --layout` 显示透镜(§3.1)** | 同一棵树,每个挂载点自行 hide/only/map/link——部分显示、重组路径,字节不动、其它挂载无感 | 定制显示形状,不需两份数据 |
| **服务端派生视图(§3.2)** | 同一套透镜规则**命名后集中存在服务端**(nested 下落基视图目录、flat 下 `meta/views/`),客户端只 `mount --view <派生名>`,同名跨机同形、可按名配只读 key(§13.7);**派生(虚拟)视图挂载一律只读**(写走基名) | 团队共享显示契约、免分发规则文件;只读分发形状 |
| **服务端纯别名(§3.4)** | 公开名 1:1 映射物理视图(`alias <真实名>`,无规则):别名挂载**全树可写**,真实名从此**不是挂载入口**(猜出来也挂不进) | 名字治理:对外名自由轮换、存储身份不外露(泄露时 `--retire` 一条命令原子轮换:旧名失效、真实名全程拒挂);与形状治理(派生)正交互补 |
| **服务端 fork 视图(§3.4.1)** | `view fork` 把基视图的目录项**复制成独立元数据树**(保留 ino/硬链接、字节零复制):结构可写(mkdir/rename/mv/rm)、内容只读(`EROFS`);删除只删本视图的 `meta/<名>/<名>.db`,基视图与字节不受影响 | 可自由整理树形但不伤基视图的“组织沙箱”;内容仍共享一份、不复制字节 |
| **树内多入口:硬链接 + 软链接** | 同一份字节在同一棵树里摆出多种组织(按年份/按类型/快捷入口) | 同 view 内的“多视图目录” |

**硬链接 = 一份字节、多个名字**(本案例最实用的招式):

```bash
cd /mnt/da
mkdir -p by_year/2026 by_type/docs
ln imported/report.pdf by_year/2026/report.pdf    # 硬链接:两个目录项指同一个对象,字节只存一份
ln -s by_year recent                               # 软链接:目录级快捷入口(只是一个路径字符串)
rm imported/report.pdf                             # 安全:硬链接还在,对象不会被删
ls by_year/2026/ by_type/  recent/                 # 从任一个入口打开都是同一份数据,B 机同样可见
```

GC 语义(源码保证):对象只在**最后一个引用它的目录项**消失时才从 `blocks/` 删除;refcount 读写在同一事务内完成,并发硬链接不会造成误删或泄漏。软链接反之——它不占引用,指向的文件被真删它就悬空;也**不要拿软链接指向另一个 view 的路径**(在谁的挂载点下,另一棵树根本不可见)。

### 14.4 “B 只想看到一部分”的现有路径与未实现清单

现有四种可落地做法:

1. **`mount --layout` 显示透镜(§3.1),或其服务端集中定义版——派生视图(§3.2)**:B 的挂载加 `only /by_public` 或 `hide /photos/private`(本地规则),或由管理员 `grovefs view define` 后 B 直接 `mount --view <派生名>`(免分发规则文件、同名跨机同形、可按名配只读 key)——同一棵权威树,B 的挂载点只呈现被允许的形状,**字节零复制**;但两者都是显示定制**不是硬安全边界**(B 不带透镜/直挂基名仍见全树,拦住他的是 token / key)。区别在写权限:**派生(虚拟)视图挂载一律只读**(形状由服务端治理,写只能走基名),而客户端自备的 `--layout` 透镜仍可写(直写真实条目)——B 需要可写的形状就用 `--layout`,只要只读分发形状就用派生视图。
2. **同 view + 目录约定**:只读端 B 用软链接/习惯入口只进 `by_public/` 这类发布目录——简单,但是**约定不是强制**(B 能 `cd` 到任何地方)。
3. **拆两个 view + 灌两遍**:`share_pub` 只放可公开内容(导入时用 `grovefs import --source` 指子目录/或 rsync 加 `--include/--exclude` 筛),B 挂这个 view——**硬隔离、真只读(配只读 key)**,代价是公开部分字节多一份(可写共享对象仍无此功能)。若要真安全隔离选这条。
4. **fork 视图(§3.4.1)**:`view fork --name L --base R` 把 R 的目录项复制成 L 的**独立元数据树**——字节零复制(对象共享、跨视图账本记账),B 可随意 `mkdir`/`mv`/`rm` 组织自己的树形,但**内容只读**(上传/改内容 `EROFS`);删 L 只删它自己的元数据,R 与字节毫发无损。适用“要一份可自由整理、互不打扰的副本树,且不往里写新内容”。

**未实现,别在当前版本上期待**(诚实标注):

- 子树挂载(`--subpath`/`--prefix`):把挂载点限定到视图内某个目录——没有(`--layout only/hide` 是显示裁剪,不是路径 chroot);
- 跨 view **可写**硬链接/共享同一对象——没有,`ln` 只在树内,分视图写数据即两份字节;跨视图共享字节只有**内容只读**的 fork 视图(§3.4.1,结构可整理、上传/改内容 `EROFS`);
- 导入后源目录的**持续自动同步**(watcher/定时重扫)——没有,`grovefs import` 是手动幂等增量命令,重跑才补新文件;rename/替换写类外部更新也靠重跑跟进(§3.3);
- **远程直连导入**——`grovefs import` 只收 `--meta-dir`/`--data-dir`(本地路径),**不接受 `--meta-server`/`--data-servers` 远程地址**,没有"在别的机器上把目录灌进远端集群"的入口。原因:import 直接写权威 `meta/<view>/<view>.db` 与 `blocks/`(零拷贝=源与 blocks 同盘硬链接),远程协议里没有对应的"批量提交整棵树"操作。跨机批量进存量走 §14.2 备选路(已挂载点 `rsync -a` 经 FUSE 写路径灌入,大文件还能条带),或在存储机上执行 import;
- **splice/zero-copy 读回**——本机 `LocalBackend` 的大块读回没有零拷贝通道。原因:当前依赖的 fuser 0.18 回复面只有 `writev`(把用户态缓冲拷进 `/dev/fuse`),`ReplyData` 只收 `&[u8]`,无 `splice`/`sendfile`/`vmsplice` 入口——要做必须 fork fuser 自己接管管道。实测收益上限不够覆盖这份复杂度与风险:warm 64MiB 读 1318MB/s vs 同盘 ext4 原生 1402MB/s(差距 ~6%),cold 1GiB 读 2.02s ≈ ext4 2.00s(差距 ~1%,受盘速主导),且远程/条带后端完全不受益;叠加页缓存一致性与 `--no-cache` 强一致挂载的正确性风险。故不做,保留为负空间。
- per-directory 强制权限——目录级权限未实现(`--layout` 可做目录级显示裁剪,但如上述不构成强制隔离)。

**文档口径**(README / USAGE / docs/docs.md 共用一条规矩):只陈述当前版本的行为——不写已移除的参数、环境变量或开关,不做版本前后对比与历史基线数字,不写「新增了 / 现已支持 / 与旧版一致 / 退回旧行为」这类变更叙述(演变史归 git 提交记录)。当前版本内的真实回退语义、上面这份未实现清单不在此列,照常保留。

---

## 15. 场景案例集（按用途挑一条，命令改地址即可照抄）

前面各节按**机制**讲，本节按**你要干的事**给最短可执行序列。约定：

- `G=grovefs`（换成你的二进制路径，如 `/usr/local/bin/grovefs`）；地址统一写 `10.0.0.10`，端口 `50100`（数据）/`50110`（元数据）/`5432`（PG）——换成你的即可；
- PG 各节在本机 PostgreSQL 12 上**逐条实跑**过（建库、起服务、挂载、巡检 SQL、`pg_dump` + 新库恢复、`view rm --base` 的事务性销账 + `DROP SCHEMA` + 字节回收、`refs rebuild` 的两个方向（整条链由 `.bneck/pg_view_teardown.sh` 的 44 条断言在真 FUSE 挂载上跑通）、以及下文引用的每一句拒绝原文），跨挂载 `rsync -aH` 也在本机上的两个挂载之间验证过硬链接与增量；实测端口 5433，正文写标准 5432，差别只在端口；
- 每条场景末尾都有一行**验收命令**，跑出预期结果再往下走，别攒到最后一起查；
- 机制细节不在这里重复，表里给交叉引用。

### 15.0 场景导航

| 我要做的事 | 看这节 | 要 PG 吗 |
| --- | --- | --- |
| 一台机器上 5 分钟看效果 | §15.1 | 否 |
| 一台存储机 + 多台客户机（LAN 共享） | §15.2 | 否 |
| 先在小机器上验证 PG 后端能不能用 | §15.3 | 是 |
| 生产中心直接上 PG（systemd + 最小权限） | §15.4 | 是 |
| 已有 SQLite 中心，想换成 PG（**会看到空树**，先读再动） | §15.5 | 是 |
| PG 日常巡检：有哪些视图、多少节点、谁在连 | §15.6 | 是 |
| PG 备份 / 恢复 / 演练 | §15.7 | 是 |
| PG 下删视图、清残留 schema、清孤儿字节 | §15.8 | 是 |
| PG 下哪些命令不能用（以及替代做法） | §15.9 | 是 |
| 已有目录零拷贝入库 | §15.10 | 否 |
| 读写 / 只读 / 视图绑定分权 | §15.11 | 否 |
| 多 data-server 条带扩容 | §15.12 | 否 |
| 派生视图 / 别名 / fork 三件套怎么选 | §15.13 | 否 |
| 智能体（MCP）接入与审计 | §15.14 | 否 |
| 长命令瘦身：配置文件 + 环境变量 | §15.15 | 否 |
| 报错对症表 | §15.16 | — |

### 15.1 场景：5 分钟看效果（本机三个服务 + 一次挂载）

```bash
G=grovefs
$G view --meta-dir /data/demo create --view team   # 建一棵物理视图树(/data/demo/meta/team/team.db)
$G --home /data/demo manager define --meta 127.0.0.1:50110 --data 127.0.0.1:50100   # 声明拓扑(§4.2)
$G --home /data/demo manager serve --listen 127.0.0.1:50055 &
$G data-server --listen 127.0.0.1:50100 --data-dir /data/demo --register-with 127.0.0.1:50055 --join-key-file /data/demo/manager/join.key &
$G meta-server --meta-dir /data/demo --listen 127.0.0.1:50110 --register-with 127.0.0.1:50055 --join-key-file /data/demo/manager/join.key &
$G mount --view team -m /mnt/team \
   --manager 127.0.0.1:50055 --roster-key-file /data/demo/manager/roster.key   # 默认转后台;前台调试加 --foreground
mkdir -p /mnt/team/docs && echo hello > /mnt/team/docs/a.txt
cat /mnt/team/docs/a.txt                   # hello
find /data/demo/blocks -type f | head -1   # 字节真正落在这里:blocks/<2hex>/<uuid>
$G umount -m /mnt/team                     # 收尾(别用 umount 命令,它不会清理后台进程)
```

每一步的回显都是本机实跑（`.bneck/probe_151.sh`，逐字未改，只有路径与 pid 随环境变）：

```console
created BASE view 'team' at /data/demo/meta/team/team.db
data-server listening on 127.0.0.1:50100 (host lc, 1 data root(s): /data/demo)
meta-server listening on 127.0.0.1:50110 (base /data/demo, role Primary)
manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for 3599s more)
using remote metadata service at 127.0.0.1:50110
using remote data service at 127.0.0.1:50100
mounting view 'team' at /mnt/team (fully remote: no local store)
grovefs: mounted view 'team' at /mnt/team (background pid 1162973)
```

验收：`cat` 输出 `hello`，`blocks/` 下出现至少一个对象文件。这一档没开 token、也没开 API key 门（两道门都是服务端的可选项，§6），FUSE 挂载点权限就是 OS 权限。

三个服务与一次挂载 = 四个进程，这是上手的**最小**形状；不给 manager 引导就没有降级路径：

```console
$ grovefs mount --view team -m /mnt/team
error: a mount resolves its cluster coordinates from the deployment's manager: there is no longer a way to name a metadata or data service by hand. Pass --manager HOST:PORT --roster-key-file PATH (or the GROVEFS_MANAGER / GROVEFS_ROSTER_KEY_FILE env knobs) to fetch the deployment's SIGNED roster and dial the meta- and data-servers it declares. Directly naming the addresses was removed on purpose: one --home holding a view's tree AND its bytes would make every client an authoritative store, and hand-typed lists let two mounts of one view dial different (or half a) cluster; a manager declaring the topology once and every client verifying the same signature is what keeps them consistent. Start the services with --register-with the manager, then `grovefs manager define`/`serve` it. --home stays the store root of the node-side verbs (view create, gc, import, apikey, du) and of the servers themselves, never of a mount.
```

（退出码 1，不挂载。）名字拼错同样硬拒，不会静默长出一棵空树，服务端回的是可读拒绝加一句「该怎么建」（§4）：

```console
error: view 'nope' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree; create it first: `grovefs view --meta-dir /data/demo create --view nope` (or seed a tree with `grovefs view import`)
error: grovefs: background mount exited (exit status: 1) before mounting
```

挂载坐标只有一个来源，见 §4.2 的 `--manager`：坐标在服务端声明一次，客户机只指一个引导地址。

### 15.2 场景：一台存储机 + 多台客户机（SQLite 中心，最小可用）

存储机 `10.0.0.10`（数据与元数据同盘，`/data/cluster` 下 `blocks/` 与 `meta/` 并列）：

```bash
G=grovefs; TOK=$(head -c 24 /dev/urandom | base64)   # 两端用同一个值
export GROVEFS_TOKEN=$TOK                           # 服务端/客户端都读它,省掉 --token
$G view --meta-dir /data/cluster create --view team   # 1) 先建基视图,再起服务
$G --home /data/cluster manager define --meta 10.0.0.10:50110 --data 10.0.0.10:50100   # 声明拓扑(§4.2)
$G --home /data/cluster manager serve --listen 0.0.0.0:50055 &
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --register-with 10.0.0.10:50055 --join-key-file /data/cluster/manager/join.key &
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --register-with 10.0.0.10:50055 --join-key-file /data/cluster/manager/join.key &
```

任一客户机（客户端**不装数据库、不落盘元数据**，两个坐标都从 manager 解析）：

```bash
export GROVEFS_TOKEN=<同一串>
G=grovefs
$G mount --view team -m /mnt/team \
   --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key        # 读写
$G mount --view team -m /mnt/team_ro \
   --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key --ro   # 本机只读
```

验收：A 机 `echo x > /mnt/team/t.txt`，B 机 `ls /mnt/team_ro` 在 2 秒内看到（TTL 默认 ≤2s，无需重挂）。要**服务端硬只读**而不只是本机 `--ro`，看 §15.11。

> **视图名必须先建后挂**:视图名必须先 `view create` / `view import` 出来才允许挂载,拼错的名字收到可读拒绝而不会静默长出一棵空树(这是唯一行为,没有开关;细节见 §4)。

### 15.3 场景：先用 PG 后端跑通（本机验证，比 §15.2 只多一个参数）

```bash
# 0) 中心机上准备角色与库(客户端什么都不用装;已存在则这两条各自跳过)
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'grovepw';"
sudo -u postgres createdb grovefs
sudo -u postgres psql -d grovefs -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"
#    只需 CREATE(建 schema/表)+CONNECT,不需要 SUPERUSER,不需要预建任何表

# 1) 起服务:meta-server 只多一个 --meta-store
G=grovefs; TOK=s3cr3t-change-me
export GROVEFS_TOKEN=$TOK
export GROVEFS_META_DIR=/data/cluster                      # 省掉两处 --meta-dir
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster &
$G meta-server --listen 0.0.0.0:50110 \
   --meta-store postgres://grove:grovepw@127.0.0.1:5432/grovefs &

# 2) 显式建视图:PG 下就是一个 schema(挂载不会建)
$G view --meta-store postgres://grove:grovepw@127.0.0.1:5432/grovefs create --view demo

# 3) 客户端:挂载命令与 SQLite 后端一字不差(线协议不变)
$G mount --view demo --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key -m /mnt/demo
mkdir -p /mnt/demo/docs && echo hi > /mnt/demo/docs/a.txt
```

**看 PG 里到底建了什么**（本机实测输出在括号里）：

```bash
sudo -u postgres psql -d grovefs -c '\dn'
#   grovefs_refs        ← 跨视图引用账本(共享表 grovefs_refs.holders)
#   grovefs_v_64656d6f  ← 视图 demo 的 schema
#                        (名字 = grovefs_v_ + 视图名的 UTF-8 字节的十六进制)
printf %s demo | od -An -tx1 | tr -d ' \n'; echo   # 64656d6f,自己算一下对得上
sudo -u postgres psql -d grovefs -c '\dt grovefs_v_64656d6f.*'
#   node / ctrl / locks 三张表(节点、HA 纪元、锁)
```

验收：`\dn` 里出现 `grovefs_v_64656d6f` 与 `grovefs_refs`；`cat /mnt/demo/docs/a.txt` 输出 `hi`；`ls /data/cluster/meta` 里**没有** `demo.db`（权威树在 PG，不在文件里）。

> 三个必须知道的行为：① 每个视图的 schema 必须由 `view --meta-store postgres://… create` **显式建好**（挂载不会建）；在 PG 后端上跑不带 `--meta-store` 的 `view create` 只会在本地造一个用不到的 `<view>.db`；② 视图名超过 **25 字节**会被拒（PG 标识符 63 字符上限，hex 编码后翻倍，中文约 8 个字），客户端只会看到 `Input/output error` + `background mount exited`，真实原因在 meta-server 日志里：`view name '...' incompatible with PG schema naming (empty, or longer than 25 bytes)`；③ `--meta-store` 与 `--role standby`/`--peer`/`--witness` 同时给会启动即失败（见 §15.9）。

### 15.4 场景：生产中心用 PG（systemd + 最小权限 + 连接串不落 argv）

中心机（PG 与 GroveFS 同机或分机都可，客户端不感知）：

```bash
# 1) 一次性:角色、库、最小权限(角色/库已存在则跳过)
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'grovepw';"
sudo -u postgres createdb grovefs
sudo -u postgres psql -d grovefs -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"

# 2) 连接串只放 root 可读文件,不进 systemd 单元(argv 在 ps 里全网可见)
sudo install -d -m 700 /etc/grovefs
sudo sh -c 'cat > /etc/grovefs/meta.env' <<'EOF'
GROVEFS_TOKEN=换成你的32字节随机串
GROVEFS_META_DIR=/data/cluster
GROVEFS_META_STORE=postgres://grove:grovepw@10.0.0.9:5432/grovefs
EOF
sudo chmod 600 /etc/grovefs/meta.env
```

`/etc/systemd/system/grovefs-meta.service` 只改 `ExecStart` 一行（其余照 §11.4）：

```ini
[Service]
EnvironmentFile=/etc/grovefs/meta.env
LimitNOFILE=65535
ExecStart=/usr/local/bin/grovefs meta-server --listen 0.0.0.0:50110 \
          --meta-store ${GROVEFS_META_STORE}
```

> `GROVEFS_META_STORE` 有双重身份：它既是 systemd `${VAR}` 展开的来源，也是 GroveFS 自己的 `--meta-store` env 回退（`view`/`apikey`/`mcp`/`meta-server`/`data-server`/`du` 未给 flag 时读它，源码 `resolve_store()`）——`ExecStart` 里显式带 `${GROVEFS_META_STORE}` 与省略该参数走 env 回退，取到的是同一份值。若你的 systemd 版本不展开，直接把连接串写进单元并 `chmod 600` 该单元；**不要**为了省事把它塞进 shell 历史。

```bash
sudo systemctl daemon-reload && sudo systemctl enable --now grovefs-meta grovefs-data
systemctl status grovefs-meta --no-pager | head -5
journalctl -u grovefs-meta -n 20 --no-pager | grep -i "store\|postgres\|listen"
```

验收：`journalctl` 里出现监听行且无 `connect`/`auth` 报错；`sudo -u postgres psql -d grovefs -c '\dn'` 在第一个客户端挂载后多出 `grovefs_v_<hex>`。备份/高可用交给 PG 自己（§15.7、§15.9）。

### 15.5 场景：已有 SQLite 中心，想换成 PG（**先读警告**）

> **切过去会看到空树。** PG 与 SQLite 是两套元数据存储，彼此不读取：`meta-server --meta-store postgres://…` 启动后，某个视图第一次被打开时建的是**空 schema**（只有根节点）。`meta/` 下的树目录与 `blocks/` 都还在原地，但新中心不认它们。这不是 bug，是后端边界；当前版本**没有**把 SQLite 元数据导进 PG 的工具（`view export` 只从本地 `.db` 读，PG 侧没有对应导入命令；`import` 只写本地 SQLite）。

因此只有三条路，按代价从小到大：

**路 A：不切。** 你想要的若是“运维统一/高可用”，SQLite 中心配 §5.5 的主备已经够用；PG 换来的是**别人运维数据库的经验**与 PG 自己的流复制/PITR，不是性能（§4.1 有选型表）。新项目要 PG 就**第一天起**用 PG，迁移成本为零。

**路 B：重放（元数据重建，字节多一份）。** 新旧两个中心并存，用挂载把数据搬过去：

```bash
# 旧中心(SQLite)与新中心(PG)同时在线,视图名可以相同
G=grovefs
$G mount --view team -m /mnt/old --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key --token $OLD_TOK
$G mount --view team -m /mnt/new --manager 10.0.0.20:50055 --roster-key-file /etc/grovefs/roster.key --token $NEW_TOK
rsync -aH --info=progress2 /mnt/old/ /mnt/new/        # 目录项与内容都按新 key 重新登记
rsync -aH --info=progress2 /mnt/old/ /mnt/new/        # 再跑一遍是增量的(只补新文件)
```

- 对象的 key 是**随机 UUID**（不是内容哈希），所以数据会**在新中心再落一份**，临时容量按旧数据量 × 1 准备；
- 搬完核对：两侧 `find | wc -l` 与关键文件 `sha256sum`；确认无误后旧中心下线；
- 旧 `blocks/` 里的字节在新中心**没有引用**，不会被自动回收（GC 是引用驱动的），要空间就按 §12.6 的取舍手工清理；
- 先在一个小视图上把路 B 走完整一遍再上生产，别拿主视图试手。

**路 C：冷改库（不提供、不承诺）。** 把 `meta/<view>/<view>.db` 的 `node` 行手工灌进 `grovefs_v_<hex>`——表结构对得上（`id/parent_id/name/is_dir/data_ref/…`），但 `ctrl` 的 epoch、锁 `locks`、序列、账本的一致性全靠自己保证。没有官方脚本，出问题无法支持，**不建议**。

### 15.6 场景：PG 日常巡检（用 psql，不要用 sqlite3）

```bash
psql "postgres://grove@10.0.0.9:5432/grovefs" -c "..."    # 下文 SQL 都写在这个位置
```

```sql
-- 1) 有哪些视图(一个视图一个 schema,另加共享账本 grovefs_refs)
select nspname from pg_namespace where nspname like 'grovefs_v_%' order by 1;

-- 2) 一条 SQL 看全:每个视图的节点数(实测可用,不需要挨个算 hex)
select n.nspname,
       (xpath('/row/c/text()',
         query_to_xml(format('select count(*) as c from %I.node', n.nspname),
                      false, true, '')))[1]::text::bigint as nodes
from pg_namespace n where n.nspname like 'grovefs_v_%' order by 1;

-- 3) 连接数:活跃视图各持有写/读两条 lane,默认地板=上限(8 写 + 4 读,共 12 条);把地板调低后空闲视图只占地板,
--    高出地板的连接静默过 --pg-pool-idle-secs(默认 60s)被收回,整台引擎静默过 --engine-idle-secs(默认 300s)且无挂载会话时连底一起释 放
--    → 规划 PG max_connections 按「活跃视图数 × (写地板+读地板) + 保留的突发 + 运维连接」留量,不是视图总数;卸载潮后本查询应自己回落
select state, count(*) from pg_stat_activity where datname='grovefs' group by 1 order by 2 desc;

-- 4) 多实例部署(§6.2 注册表+放置):控制面库里的放置表 —— 每个视图落在哪个实例(存名字,凭据在注册表文件里)
--    容量 = Σ实例 (max_connections − 运维余量) / (写地板+读地板)(默认档即 /12);同一集群建第二个库不提升容量,加实例 = 加独立 PG 进程/主机
select instance, count(*) as views from grovefs_control.view_placement group by 1 order by 2 desc;

-- 5) 提交/回滚比:40001/40P01 冲突会在客户端透明重试,PG 侧体现为回滚计数
select datname, xact_commit, xact_rollback,
       round(100.0 * xact_rollback / nullif(xact_commit + xact_rollback, 0), 2) as rollback_pct
from pg_stat_database where datname = 'grovefs';

-- 6) 谁在跑长查询(卡住会拖住对应视图的写)
select pid, now() - query_start as dur, state, left(query, 60) as q
from pg_stat_activity where datname='grovefs' and state <> 'idle'
order by dur desc limit 5;

-- 7) 体积 top10(单视图三张表:node/ctrl/locks,大的一定是 node)
select schemaname || '.' || relname as tbl, pg_size_pretty(pg_total_relation_size(relid)) as size
from pg_statio_user_tables order by pg_total_relation_size(relid) desc limit 10;
```

验收：第 2 条行数 = 当前视图数，`nodes` 与客户端 `find /mnt/<view> | wc -l` 同量级（客户端多算挂载点自身）。

> 与 SQLite 巡检（§12.1）的差别：PG 下**没有** `meta/<view>/<view>.db` 可查，`grovefs view list` 也看不到 PG 里的树（§15.9）；`pg_stat_database` 的 `rollback_pct` 长期 > 10% 且写入变慢时，先看是不是同一个目录被多客户端高频 `rename`/`unlink`（行锁热点），而不是去调 GroveFS。

### 15.7 场景：PG 备份 / 恢复 / 演练

一份完整视图 = **PG 里的元数据** + **`blocks/` 里的字节**，两者要同时点备份；只备一半恢复出来是“有名字没内容”或“有对象没名字”。

```bash
DAY=$(date +%F); BK=/backup/grovefs-$DAY; install -d "$BK"

# 1) 元数据:只导 GroveFS 的 schema(表数 = 视图数 × 3 + 1;
#    实测 1 个视图 + 账本 = 4 张表,约 10KB)
pg_dump -Fc -n 'grovefs_v_*' -n grovefs_refs -f "$BK/meta.dump" grovefs

# 2) 字节:与 1) 同一停写窗口内同步(rsync 有增量,第二次起很快)
rsync -aH --delete-after /data/cluster/blocks/ "$BK/blocks/"

# 3) 恢复到新库(演练不要动生产库)。建库与恢复要 DBA 身份:
#    GroveFS 的运维角色只有 CREATE+CONNECT,没有 CREATEDB
sudo -u postgres createdb grovefs_restore
sudo -u postgres pg_restore -d grovefs_restore "$BK/meta.dump"

# 4) 核对恢复结果(实测:表数 3N+1、节点行数一致、data_ref 与账本都在)
sudo -u postgres psql -d grovefs_restore -c '\dt grovefs_v_*.*'
sudo -u postgres psql -d grovefs_restore -tAc 'select count(*) from grovefs_v_<hex>.node'
sudo -u postgres psql -d grovefs_restore -tAc 'select count(*) from grovefs_refs.holders'

# 5) 演练:临时端口起 meta-server 指向恢复库,用只读挂载验收
G=grovefs
export GROVEFS_TOKEN=$TOK
$G meta-server --meta-dir /tmp/restore-meta --listen 127.0.0.1:50210 \
   --meta-store postgres://grove:grovepw@127.0.0.1:5432/grovefs_restore &
$G data-server --data-dir /tmp/restore-blocks --listen 127.0.0.1:50200 &   # 先把 $BK/blocks 拷成 /tmp/restore-blocks/blocks
$G mount --view team -m /mnt/restore --manager 127.0.0.1:50055 --roster-key-file ~/roster.key --ro
find /mnt/restore -type f | wc -l        # 与生产侧同量级即可
$G umount -m /mnt/restore
```

- `pg_dump -n 'grovefs_v_*'` 的通配在 PG ≥ 10 可用（本机 PG 12 实测 7 张表）；漏了 `grovefs_refs` 只会让账本回退到“多留字节”的保守行为，不会误删；
- **高可用不要叠 GroveFS 的 `--role`**：PG 下用 PG 自己的流复制或 PITR（§15.9 有 fail-fast 原文）；
- 恢复后客户端的挂载点必须先全部卸掉再切库，重挂即可；不要把恢复库直接改成生产库名跑在线流量。

### 15.8 场景：PG 下删视图、清残留 schema、归位账本

一条命令做完三件事：**销账**（`grovefs_refs.holders` 归零行删除）+ **删树**（`DROP SCHEMA … CASCADE`）+ **回收字节**（无人再持有的 `blocks/` 对象 `backend.remove`）。

```bash
G=grovefs
# 1) 先把挂载全部下线(在线客户端遇到 schema 消失会 EIO)
$G umount -m /mnt/demo

# 2) 删整棵基视图:销账与 DROP 在同一事务里,不会出现“树没了账还在”
$G view --meta-dir /data/cluster --meta-store postgres://grove:pw@10.0.0.9:5432/grovefs \
   rm --name demo --base --data-dir /data/cluster
#   removed base view 'demo' from postgres://…: schema dropped with 6 name(s), 4 object(s) no longer held by any view
#   4 object(s) freed from /data/cluster/blocks, 0 not found under that data root (wrong --data-dir? …), 0 could not be freed
#   note: new mounts of 'demo' are now refused — `view create` starts over; the definitions this meta-dir holds were not touched

# 3) 归位账本(只在静止时跑):按存活树重算,删掉没有任何树认领的行
$G refs --meta-dir /data/cluster --meta-store postgres://… rebuild
#   refs ledger rebuilt in postgres://…: 3 tree(s), 12 content key(s), 12 holder unit(s); 2 row(s) corrected, 1 row(s) deleted
```

- **为什么能原子**：PG 的 DDL 是事务性的，所以“逐 key 减一格 holder（归零即 `DELETE`，并记下这个 ref）→ `DROP SCHEMA … CASCADE`”可以在**一个事务**里提交，崩溃也不会留下“树没了、账还在”的中间态；相较 SQLite 档的“先删 `<view>.db`，再 `refs rebuild` 重算整本账”，这里不需要事后重建；
- **字节在这一步回收**：删完 `node` 行，`blocks/` 里的对象就是孤儿；CLI 拿删除前读到的 `DISTINCT data_ref` 逐个 `backend.remove`，**只有账本归零的**才删（仍被别名/fork/其它视图命名的计入 `still held by other views`）。`--data-dir` 指向真正存 `blocks/` 的那台，点错只会如实报 `not found`，不会假称已回收；条带 key（`s<N>:<stripe>[:<fp>]:<uuid>`）在 data-server 上，普通本地根回收不了，计入 `could not be freed` 并跳过；
- **删不掉的情况**：名字本身还被定义治理（先用不带 `--base` 的 `view rm` 删定义）、仍有定义经此基解析、本机还挂着——与 SQLite 同一套守卫，文案逐字相同（§3.4.3）；
- **二次删除会失败**：报 `no schema grovefs_v_<hex> in the database — 'demo' has no base tree here (a governed name is removed with \`view rm\` WITHOUT --base; …)`，退出码非 0。把“什么都没做”报成成功，会让打字错误静默通过；
- **绕过 CLI 手工 `DROP SCHEMA … CASCADE` 的代价**：账本是无 view 列的全局表，裸 drop 只删树不销账，该视图订过的每个对象留下一行；更要紧的是**它订过哪些对象只有那个 schema 知道**，ref 清单随 schema 一起消失——下面第 3 步能把账本归位（多计的行删掉），但**归不了字节**，那些对象从此没有记录可回收。`.bneck/pg_view_teardown.sh` 的 E/H 段就是为这件事写的：drop 前后各记一次，最后断言“剩下的正好是它订过的那些”并写明原因；
- **`refs rebuild` 的方向**：枚举 `grovefs_v_*` schema → `view_from_schema_name` 过滤出本编码的视图名 → 逐树 `SELECT DISTINCT data_ref` → 按“还有几棵树命名它”重写 `grovefs_refs.holders`。**一棵树读失败就整体中止**（少算会走向误删，多算只多留字节）；健康库上是 no-op（`0 row(s) corrected, 0 row(s) deleted`）；读树不读账本，所以它既能删掉越界删树留下的过计，也能把丢失的记账（`holders` 行被误删）从树恢复回来——两个方向都在 `pg_view_teardown.sh` 的 E/F 段实测；
- **`pg_drop_views.sh` 是 out-of-band 巡检器**：CLI 能做的事它不抢着做，只在“手上没有 grovefs 二进制”“要清 CLI 删不到的残留（没有任何定义引用、`view list` 也看不到的孤儿 schema）”“想在不启动服务的机器上核账本”时用（`--list` 列 schema 与解码出的视图名，不传 `--yes` 一律干跑）；
- **`gc` 在 PG 档仍拒绝**：它只审计本地 page 文件，PG 下树是 schema、字节归 data-server，没有等价命令（§15.9）——字节回收只在上面第 2 步发生，所以“先删树再想回收”本来就是错的顺序。

- **`grovefs_refs` 不要随手 DROP**：它是跨视图删除安全的账本，丢了只会让系统保守地多留字节（不会误删对象）；要从丢失状态恢复，用上面第 3 步的 `refs rebuild`。没有任何定义引用、CLI 删不到的残留 schema，用 `bash .bneck/pg_drop_views.sh --list` 先看清楚，再 `--yes` 清（干跑默认）；
- **删完确认**：§15.6 的第 1 条 SQL 里那个 schema 消失、客户端不再能挂载该视图名；账本里 `select count(*) from grovefs_refs.holders` 归零。

> 套件：`.build-bin/test_pg.sh`（95 条，其中第 9 节 22 条是连接池地板/上限/视图级覆盖、第 10 节 18 条是后端隔离守卫：无 env 即 show-once 且绝不写 `<meta-dir>/meta/_control/store.key`、env 铸造仍不落盘、同一 env 跨节点可读回、异 env 拒开且不再提“store.key 文件”、`rotate` re-wrap）与 `.build-bin/test_pg_parallel.sh`（41 条）末尾都用 `view rm --base` 自清场，跑完库里 0 schema / 0 账本行；`.bneck/pg_view_teardown.sh`（44 条）把上面整条链在真 FUSE 挂载上从头跑到尾。三条都是“跑完不留痕”，TEARDOWN 不是人工步骤。

### 15.9 场景：非 SQLite 后端下的能力边界（哪些命令不能用、替代做法）

本节按档给出两个非 SQLite 后端的能力边界：PG 档那张表打 `--meta-store postgres://…`，treedb 档那张表打 `--meta-store treedb://host:port`（需 `--features treedb` 构建；两档的存储为什么这样分布，见 §5.0）；每行的“实测原文/行为”都在本机当前构建上跑过：

> **运维机只需账号密钥**：下表里的 `--meta-store postgres://…` 写法适用于「在持库主机上执行、或执行者本身就是 DBA」的场合。要在**别的机器**上管同一份元数据，服务端开 `--control-listen`，管理机改用 `--control-server HOST:PORT --api-key <admin key>`，由 `meta-server` 代做同样的读写（§3.5.2）。

#### PG 档

| 操作 | PG 后端下 | 失败原文 / 实际行为 | 替代做法 |
| --- | --- | --- | --- |
| `view create`（不带 `--meta-store`） | 不建 PG 树 | 只会在本地造一个用不到的 `meta/<view>/<view>.db` | 加 `--meta-store postgres://…`：`view --meta-store … create --view V` 显式建 schema；挂载从不建树 |
| `view fork` / `view graft` | **可用** | 一次 `INSERT … SELECT` 把源 schema 的全部行复制进新建的 `grovefs_v_<hex>` 目标（同一条事务，id/ino/硬链接/mode/owner/时间全保留），`graft` 则在同事务里挑选子集并重发 id；回显 `forked view 'lab' from base 'alice': 6 entries, 3 shared object(s)`，字节零拷贝，共享账本里每个被命名的对象多一个 holder（`forksrv` 套件 PG 档实证） | 不需要代替做法；只想看裁剪后的树仍可用派生视图（§15.13）或别名（§3.4） |
| `view export` / `view import` | **可用** | 导出走 REPEATABLE READ 只读快照：把 schema 写成与 SQLite 档逐行同形的宿主无关 JSONL（表头 + 每节点一行）；导入在单事务里 DELETE → 逐行 INSERT → 结构/计数校验 → `setval` 抬高序列 → 按旧→新修正账本，失败整体回滚（新建的 schema 一并 `DROP`）。目标已有树需 `--replace`，`--as-fork` 写 `fork <base>` 定义，坏 dump 不留半成品（`xfer` 套件 PG 档实证） | 整库级备份仍用 `pg_dump -n grovefs_v_<hex>`（§15.7）；两件事不冲突 |
| `view list` | 可用(加 `--meta-store`) | `view --meta-store postgres://… list` 读 `grovefs_control.view_defs` + `grovefs_v_*` schema;不带 `--meta-store` 只看本地文件(扫描整个 `meta/` 目录;无定义时输出 `no view definitions in <meta-dir> (local files)`) | 同左,或 §15.6 巡检 SQL |
| `view rm --base`（连字节删整个基视图） | **可用**（`view --meta-store postgres://… rm --name V --base --data-dir R`） | 在一个事务里逐 key 减 `grovefs_refs.holders`（归零即 `DELETE`）后 `DROP SCHEMA grovefs_v_<hex> CASCADE`，提交后拿删除前读到的 `DISTINCT data_ref` 逐个 `backend.remove`。回显分两行陈述：`schema dropped with 6 name(s), 4 object(s) no longer held by any view` / `4 object(s) freed from …/blocks, 0 not found …, 0 could not be freed`。二次删除报 `no schema grovefs_v_<hex> in the database — 'V' has no base tree here …` 并以非 0 退出 | 守卫与 SQLite 同一套（受治名/依赖定义/本机活挂载）；`--data-dir` 指向真正存 `blocks/` 的根；§15.8 |
| `import`（目录零拷贝） | **可用** | 同一条命令只把寻址旋钮换成 `--meta-store postgres://…`（或 env `GROVEFS_META_STORE`）：节点写进该视图 schema 的 `node` 表，字节仍只硬链进**执行机** `--data-dir/blocks/`，不随 URI 进 PG | 字节本来不在那台机器上时才挂载后灌进挂载点（§14.2、§15.5 路 B）；三档通用配方见 §15.10 |
| `refs rebuild` | **可用**（`refs --meta-store postgres://… rebuild`） | 重算的是**库里**的共享账本（不是本地 `meta/_control/refs.db`）：枚举全部 `grovefs_v_*` schema → 逐树 `SELECT DISTINCT data_ref` → 按“还有几棵树命名它”重写 `grovefs_refs.holders`，删掉没有任何树认领的行。健康库是 no-op（`0 row(s) corrected, 0 row(s) deleted`）；越界删过 schema 时把过计的行删掉（实测 `0 tree(s) … 3 row(s) deleted`），`holders` 行被误删时从树恢复（实测 `2 row(s) corrected`）。**一棵树读失败就整体中止**（少算走向误删） | 只在**静止**时跑；常态由服务端事务维护，不需要定期跑。逐字配方见 §15.8 |
| `du`（字节总量） | **可用**（`du --meta-store postgres://… --view V --data-servers HOST:PORT,…`） | 先查 `information_schema` 确认 `grovefs_v_<hex>` 存在，再 `SELECT … FROM <schema>.node` 读树，字节向 data-server 批量 stat（条带存储的地址列表长度必须与写入时一致，否则拒绝而不归零）；名字不存在时两档同一句 `no tree for view 'V' in postgres://… — \`grovefs view create --view V\` makes one …`，不会把“拼错的名字”报成 0 B | 同 SQLite（§8.4） |
| `apikey` | 可用(加 `--meta-store`) | key 与审计进 `grovefs_control.api_keys`/`mcp_calls`,本地不建 `api_keys.db`(`control` 套件实证) | 同 SQLite(§15.11) |
| `mcp` | 可用(加 `--meta-store`) | 治理与只读探查十工具全走 `grovefs_control`(`list_view_tree` 也能走 PG 树);`fork_view`/`graft_view` 与 CLI 同一实现，在 PG 上就是跨 schema 复制 | 同左;巡检亦可 psql(§15.6) |
| HA：`--role standby` / `--peer` / `--witness` | 启动即失败 | `--meta-store postgres://… cannot be combined with --role standby / --peer / --witness` | PG 流复制 / 逻辑复制 / PITR |
| 视图名 > 25 字节 | 拒绝 | 服务端日志：`incompatible with PG schema naming (empty, or longer than 25 bytes)`；客户端只看到 `Input/output error` | 名字控制在 25 字节内（中文约 8 字） |
| 连接池 | 默认值 + env/CLI 可调 | 每视图默认 8 写 + 4 读(共 12 条)，**暖地板与保留上限已分开**：`--pg-write-pool`/`--pg-read-pool`(地板)、`--pg-write-pool-max`/`--pg-read-pool-max`(上限)、`--pg-pool-idle-secs`(回收窗口) 或同名 env `GROVEFS_PG_*`；单视图可用 `grovefs view pool` 覆盖；挂载会话钉住引擎，卸载且静默 `--engine-idle-secs`（默认 300s）后整台回收、下次访问自动重开（`evict` 套件实证） | 按「**活跃视图数** × (写地板+读地板) + 保留的突发」规划 `max_connections`；上限不是并发闸门（池空仍按需建连）；写热点先查锁争用，不是加池 |

#### treedb 档

栈形状（本机实跑）：`treedb-server --dir E --listen T` + `meta-server --meta-dir S --listen M --control-listen C --meta-store treedb://T` + `data-server --data-dir R`；治理动词走 `--control-server C --api-key <admin key>`（离线形态一句一拒，逐行原文见下表）。

| 操作 | treedb 后端下 | 失败原文 / 实际行为 | 替代做法 |
| --- | --- | --- | --- |
| `view create` / `fork` / `define` / `alias` / `list` / `rm` | **可用**（经治理口） | 建树回显点名落位实例：`created BASE view 'tbhome' in treedb on instance 'primary' at <T> (via <C>)`；`forked view 'lab' from base 'tbhome': 1 entries, 1 shared object`；`view list` 列出 `fork 'lab' of base 'tbhome' (independent tree: structure writable, content refused EROFS; deletes touch only this view)` | 定义与树分两处落盘见 §5.0 |
| 挂载这一档建出的 fork | **可用**（与另两档同一契约） | `M_OPEN` 在这一档把 fork 名交给引擎逐台问（`physical_tree_exists` 的 treedb 分支走 `find_tree_home`）。本机实跑：`forked view 'lab' from base 'tbhome': 1 entries, 1 shared object` → `mount --view lab -m M --manager G --roster-key-file F` 挂上，`ls M` 看得见 fork 那一刻的条目，`echo x > M/a.txt` 回 `EROFS`（本机 locale 下 shell 报「只读文件系统」），`mkdir M/organize` 与 `rm M/a.txt` 放行；删名之后基视图里 `a.txt` 仍在、`blocks/` 里那枚对象计数不变 | 无需替代；`view graft` 仍在该档被拒（下一行） |
| `view graft` | 拒绝 | `no source tree <meta-dir>/meta/tbhome/tbhome.db — a graft copies names out of a LOCAL SQLite view`：接枝的源读的是本地 SQLite 文件，treedb 档没有那个文件 | 要「只装一部分」就在该档新建一棵基视图，挂载后按需要的名字写进去（§15.13） |
| `view export` / `view import` | 整档拒绝 | 两句各点自己的 remedy：导出 `view export/import is not implemented for a treedb store — treedb snapshots its own directory (\`treedb snapshot\`), which is the durable dump of these trees`；导入 `view export/import is not implemented for a treedb store — create the base with \`view create\` and write it through a mount` | 引擎侧 `treedb snapshot` / `treedb-backup` / `treedb-dump`+`treedb-load` / `treedb-pitr`（§5.4 的 treedb 后端段） |
| `import`（目录零拷贝） | **可用** | 节点经引擎的 POSIX 元数据操作落到放置到的那个实例，字节硬链进**执行机** `R/blocks/`：实测 `- created BASE view 'imported2' (target was absent); imported 1 object` 紧跟 `+ imported into view 'imported2' under /src: 1 dir, 1 object (1 hardlinked zero-copy, 0 copied), 0 skipped, 0 failed`，随后 `view list` 里出现 `base view 'imported2' -> tree inside the treedb engine` | 同 §15.10；字节不在执行机上时才挂载后灌进挂载点（§14.2） |
| `refs rebuild` | 拒绝 | `\`refs rebuild\` has nothing to do for a treedb store: holder counts are maintained inside the engine, never in a separate ledger`——该档的 `_control/` 里根本没有 `refs.db` 要重算 | 无需替代：持有数由引擎逐 op 维护 |
| `gc`（孤儿审计） | 拒绝 | `gc audit is not implemented for a treedb store — it would report every object as garbage, which is worse than refusing`（引擎侧没有聚合查询，宁可拒也不把在用字节判成垃圾） | 该档不做就地孤儿审计；释放走删名字→引擎计数的常规路径 |
| `du` | 可用 | 树问 meta-server、字节问 data-server：`du --view V --meta-server H:P --data-servers H:P`。离线形态这一档点名拒：`du --meta-store treedb://…`（env `GROVEFS_META_STORE` 指成 treedb 同理）回的是与 `view`/`refs`/`mcp` 同一形的 `error: grovefs du does not drive --meta-store treedb://…`，不会把 URI 丢进 PostgreSQL 打开器，所以这一档只用上面那条远程形态 | 同 SQLite（§8.4） |
| `apikey` / 审计 / 网页账号 | 可用，且**留在服务端本地 SQLite** | 实测落点：`<meta-dir>/meta/_control/{api_keys,web_accounts}.db`（含 `-wal`/`-shm`）与 `store.key`；而 `meta/tbhome/lab/lab.layout` 在本地、同目录**没有** `.db`（树在引擎里） | PG 档才把整层控制面搬进 `grovefs_control`（§5.0） |
| HA：`--role standby` / `--peer` / `--witness` | 启动即失败 | `--meta-store treedb://… cannot be combined with --role standby / --peer / --witness: GroveFS-native HA snapshot shipping is SQLite-only.` 后接的那句点名 treedb 自己的恢复方式 | 引擎 WAL/快照恢复，`meta-server` 单实例（§5.5） |
| 离线命令直接吃 `--meta-store treedb://…` | 拒绝 | `grovefs view does not drive --meta-store treedb://…: only \`grovefs meta-server --meta-store treedb://host:port\` (an EXPERIMENTAL \`--features treedb\` build) serves that engine, so manage its views through it (\`--meta-server <host:port>\`)` | 走 `--control-server H:P --api-key <admin key>`（§3.5.2）；例外是 `grovefs import`，它自己实现了 treedb 臂；`grovefs mcp` 不在拒绝之列——`--features treedb` 构建直接吃这串 URI（`docs/mcp_treedb.md`） |

### 15.10 场景：已有目录零拷贝入库（三档通用）

```bash
G=grovefs
export GROVEFS_HOME=/data/cluster
$G import --view legacy --source /data/legacy --dry-run          # 先看会进多少,不建库
$G import --view legacy --source /data/legacy                     # 同盘:硬链接,零额外字节
$G import --view legacy --source /data/legacy --prefix /legacy    # 挂到视图内的子目录
$G import --view legacy --source /data/legacy                     # 重跑=增量,只补新文件
```

- meta-server 部署下在**存储机**执行：`$G import --meta-dir /data/cluster --view legacy --source /data/legacy`；已挂载客户端 ≤2s 收敛，不用重挂；
- 源目录与 `blocks/` 不同文件系统时自动退化为流式拷贝（输出里 `hardlinked` 会变 `copied`）；
- 源目录里的后续外部改动（rename/替换）**不会自动同步**，靠重跑 `import` 跟进（§14.2）；
- PG/treedb 档用的就是同一条命令，只把寻址旋钮换成 `--meta-store <URI>`：节点进 PG 的 `grovefs_v_<hex>` schema 或 treedb 引擎里放置到的那个实例，字节仍硬链进执行机的 `--data-dir/blocks/`（§10.1 矩阵两列都 OK、§15.9）。

验收：`$G import … --dry-run` 的目录/文件数 = 实际导入后 `find /mnt/<view>/<prefix> | wc -l` 对应部分；源文件 `ls -i` 与 `blocks/` 下对象 inode 相同（硬链接成立）。

### 15.11 场景：读写 / 只读 / 视图绑定分权

```bash
G=grovefs; export GROVEFS_TOKEN=$TOK
# 1) 服务端开门(必须重启才生效)
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --require-api-key &

# 2) 铸三把 key(回显明文,库里同时落一份可逆副本)
$G apikey --meta-dir /data/cluster create --label alice-rw --for mount --view team
$G apikey --meta-dir /data/cluster create --label bob-ro   --for mount --view team --ro
$G apikey --meta-dir /data/cluster create --label agent    --for mcp

# 3) 客户端:key 走环境变量,不进 argv(ps 可见)
export GROVEFS_API_KEY='<id>:<secret>'
$G mount --view team -m /mnt/team --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key

# 4) 看谁在用、用在哪儿、随时撤销
$G apikey --meta-dir /data/cluster list --view team
$G apikey --meta-dir /data/cluster calls --limit 20
$G apikey --meta-dir /data/cluster revoke --id <id 或其唯一前缀>
```

- 三层门的次序：`--token`（准入）→ `--require-api-key`（调用方）→ key 的 `--view`/`--ro`（服务端逐 op 强制）；
- 只读 key 的写请求被服务端拒（客户端 `EPERM`）；`flock`/`F_SETLK` 也算写意图，只读角色要共享锁就用一把读写 key；
- 撤销是 **op 驱动**的：撤销后该挂载的下一次服务端往返即封，完全由内核缓存回答的读不打断；
- 派生视图本来就是只读挂载（§15.13），不需要再配只读 key 做形状保护——但**看不到全树**这件事仍然只靠 key/视图绑定，不靠透镜。

### 15.12 场景：多 data-server 条带扩容

```bash
G=grovefs
export GROVEFS_TOKEN=$TOK
# 每台存储机各自起 data-server --data-dir 自己的盘(端口可同),向 manager 注册
for h in 10.0.0.11 10.0.0.12 10.0.0.13; do
  ssh $h "grovefs data-server --listen 0.0.0.0:50100 --data-dir /data/blocks --register-with 10.0.0.10:50055 --join-key-file /etc/grovefs/join.key &"
done
# 条带成员全集在 manager 声明一次,客户机只指 manager(§4.2)
$G --home /data/cluster manager define --meta 10.0.0.10:50110 --data 10.0.0.11:50100,10.0.0.12:50100,10.0.0.13:50100
$G mount --view big -m /mnt/big \
  --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key
```

- 只有 ≥ 16MiB 的文件分块，小文件自然只落 chunk0；单条已饱和的链路不会因条带变快，要独立网卡/链路才测得出来；
- 条带布局编码在对象 key 里（`s<服务器数>:<条带大小>:<uuid>`），所以现在读旧对象仍按旧布局解析；**改变节点数只影响新对象**，旧数据不会自动重分布；
- 元数据仍然只有一份（单 meta-server 或 PG），条带只扩容**字节**的容量与带宽。

验收：`dd if=/dev/urandom of=/mnt/big/big.bin bs=1M count=64` 后，三台存储机 `du -sh /data/blocks` 都有可见增量（小文件只在一台上有）。

### 15.13 场景：派生视图 / 别名 / fork 三件套怎么选

| 你的需求 | 用哪个 | 一条命令 |
| --- | --- | --- |
| 同一棵树，不同客户端看到不同形状，**且只读分发** | 派生视图 `view define` | `$G view --meta-dir D define --name lens_docs_only --base team --rules docs.rules` |
| 只是给同一棵树换个公开名字，**读写不变** | 纯别名 `view alias` | `$G view --meta-dir D alias --name bias_public --real team` |
| 要一份能自由 `mkdir`/`mv`/`rm` 的独立目录树，**内容只读** | fork（三档都建：SQLite 拷 db、PG 跨 schema `INSERT…SELECT`、treedb 走引擎 `copy_tree`；treedb 档同一契约，§15.9） | `$G view --meta-dir D fork --name lab --base team` |
| 客户端自己临时调形状，且要能写 | `mount --layout F` | `$G mount --view team --layout rules.txt -m /mnt/team --manager MGR:50055 --roster-key-file F` |

```bash
G=grovefs; D=/data/cluster
printf 'only /docs\n' > docs.rules
$G view --meta-dir $D define --name lens_docs_only --base team --rules docs.rules
$G view --meta-dir $D list                      # 定义槽 + 裸基视图都会列出
$G mount --view lens_docs_only -m /mnt/docs --manager 10.0.0.10:50055 --roster-key-file /etc/grovefs/roster.key
```

- 派生视图挂载一律**只读**（形状集中治理，写入走基名 `team`）；已挂载的客户端在服务端改规则后 ≤2s 热换形，不用重挂；
- 别名是 1:1 改名，**全树读写**；别名不可再当别名/fork 的基；
- fork 是“点即快照”：基视图之后新增的名字不会注入已建的 fork；fork/graft **两档同契约**（SQLite 拷 db、PG 跨 schema `INSERT…SELECT`；多实例 PG 档 `view fork --pg-instance S` 改走源库快照 → 目标库逐行写入，持有记回基视图所在实例，`graft` 仍限同库；`forksrv` 套件两档实证，§15.9）；treedb 档只建 fork（引擎侧 `copy_tree`），`graft` 与 fork 挂载在该档各按本地树拒（§15.9）；内容写 `EROFS` 是**客户端门**，硬边界仍是 token/key。

### 15.14 场景：智能体（MCP）接入

```bash
G=grovefs; D=/data/cluster
# 1) 一把 mcp scope 的 key(或 both)
$G apikey --meta-dir $D create --label agent --for mcp

# 2) 手动试一次 stdio(客户端通常自己拉起,这步只用于验证)
GROVEFS_MCP_API_KEY='<id>:<secret>' $G mcp --meta-dir $D --require-api-key

# 3) 客户端配置(以 Claude Desktop 的 stdio 为例)
#   command: /usr/local/bin/grovefs
#   args:    ["mcp", "--meta-dir", "/data/cluster"]
#   env:     GROVEFS_MCP_API_KEY=<id>:<secret>
```

- 工具的写操作会改变**真实挂载点**看到的形状（派生视图/别名是服务端共享的），改前先用 `preview_rules` 预览、`validate_definition` 校验（见 `grovefs-mcp` skill）；
- 每次准入都审计到具体 key：`$G apikey --meta-dir $D calls --limit 20`；
- PG 部署下给 `grovefs view`/`apikey`/`mcp` 接同一个 `--meta-store postgres://…`（或 env `GROVEFS_META_STORE`），定义、key 与审计都走共享的 `grovefs_control` 库，管理的正是服务端那批树；treedb 部署详见 `docs/mcp_treedb.md`。

### 15.15 场景：长命令瘦身（配置文件 + 环境变量）

```bash
install -d -m 700 ~/.config/grovefs
cat > ~/.config/grovefs/grovefs.conf <<'EOF'
# 只写 GROVEFS_* 键;已存在的同名环境变量优先,flag 优先级最高
GROVEFS_HOME=/data/demo
GROVEFS_TOKEN=s3cr3t
GROVEFS_META_DIR=/data/cluster
GROVEFS_MANAGER=10.0.0.10:50055
GROVEFS_ROSTER_KEY_FILE=/etc/grovefs/roster.key
EOF
chmod 600 ~/.config/grovefs/grovefs.conf

# 之后这就是完整命令:所有旋钮从文件读
G=grovefs
$G mount --view team -m /mnt/team
$G meta-server --listen 0.0.0.0:50110
```

- 优先级恒为 **flag > 活环境变量 > 配置文件 > 内置默认**；文件只在对应 env 未设置时生效；
- 查找顺序：`$GROVEFS_CONFIG` → `~/.config/grovefs/grovefs.conf`（第一个存在的生效）；
- 不进默认值的参数：`--view`/`-m`（每次挂载都不同，写进文件只会害你）；
- `--meta-store` 有 env 回退 `GROVEFS_META_STORE`（控制面/服务端/`du` 消费，见 §15.4）——多集群机器上这是最容易残留串值的全局键，切集群前 unset；
- 文件里放口令与放环境变量等价：`chmod 600`，别进 git；后台挂载会 re-exec 子进程，环境变量与已加载的值都继承。

### 15.16 场景：报错对症表

| 你看到 | 真实原因 | 去哪儿处理 |
| --- | --- | --- |
| 客户端 `Input/output error` + `background mount exited (exit status: 1)` | 服务端在 `M_OPEN` 里**解析不出**这棵视图（PG 下名字超 25 字节、元数据库损坏等）。注意：**名字不存在不属于这一类**，那会在握手处收到可读拒绝，不建树 | 看 meta-server 日志的最后一条 `M_OPEN view='…' resolve failed: …`；key 类拒绝不走 EIO，会直接回可读原因 |
| `error: view 'x' does not exist on this meta-server (sqlite/postgres): … views are created explicitly …` | 视图名还没有树/定义,服务端拒绝未创建的视图名(任何情况下都不会自建) | §4：先建后挂(SQLite `view --meta-dir D create --view x` / `view import`；PG `view --meta-store postgres://… create --view x`) |
| 挂载**成功**了，但目录是空的 | 视图确实存在,但树里还没有内容——例如刚 `view create` 的空树,或历史上手工遗留的空树 | `ls meta/` 确认；建错了就按 §15.8 清掉重来 |
| `no physical base tree '{base}' in … — a fork copies a physical view tree`（本地文件臂原文作 `… — a fork copies a local SQLite tree`） | `view fork` 三档都吃，缺的是**基**：那个基名在该档没有物理树（从没建过，或只是别名/透镜定义） | §3.1：先 `view create --view B` 建基，再 fork |
| `no view definition '<v>' under …/views` | 在 PG 部署下漏了 `--meta-store`——治理动作落到了本地文件,PG 里根本没有这条定义 | 原命令补上 `--meta-store postgres://…`;真要删视图是 §15.8 的 `view --meta-store … rm --base`(一个事务里销账 + `DROP SCHEMA`) |
| `no metadata tree … lives in Postgres` | 在 PG 下跑 `view export` | 用 `pg_dump -n`（§15.7） |
| `--meta-store <scheme> cannot be combined with --role standby / --peer / --witness`（`<scheme>` 按档位插成 `postgres://…` 或 `treedb://…`） | 原生 HA 只属于 SQLite：PG 档与 treedb 档都不能叠 | §15.9：PG 把高可用交给流复制；treedb 档由引擎自身 WAL/快照恢复，meta-server 单实例 |
| `serialization retry exhausted after 12 attempts (view 'x')` | 一笔 op 连撞 12 次仍未提交（SERIALIZABLE 中止，退避 200µs→25ms 用尽；`SERIALIZATION_MAX_ATTEMPTS`，`src/pg_store.rs`）。出现这行就是重试预算真耗尽，不是锁等待 | 查争用面而不是查库：同一目录内高频 `rename`/同名 `create` 风暴；该串由 `pg_parallel` 套件在服务端日志里实测 |
| `refs … rebuilt: 0 holder entries` | 跑的是**本地文件**账本重建（没带 `--meta-store`）：它按 `<meta-dir>/meta/` 下的视图树目录重算 `meta/_control/refs.db`，在 PG 部署里那些目录并不存在，所以 0 行 | PG 部署要带 `--meta-store`：回 `refs ledger rebuilt in postgres://…: N tree(s), M content key(s), K holder unit(s); X row(s) corrected, Y row(s) deleted`；账本内容看 `grovefs_refs.holders`（§15.6/§15.9） |
| 写操作返回 `EPERM` | 只读 key（含 `flock` 类）或派生视图 | §15.11 / §15.13 |
| 写 fork 内容返回 `EROFS` | fork 内容面只读 | 写基视图；结构整理继续在 fork 里做 |
| 挂载后 2 秒内别的客户端看不到变化 | 不是 bug：TTL ≤2s；若一直不同步，查两地是否连的**同一个** meta | §4 的“两种一致性模式” |
| `connection refused` / 握手超时 | 防火墙只开了其一，或 token 不一致 | §11.6、§11.7 的验收清单 |

### 15.17 按后端完整路径（SQLite / PG / treedb 各自：部署→使用→运维→验收一整条照抄）

上面按「要办的事」切场景；这一节换视角：**每种数据库一整条完整路径**，从头抄到尾，不必在 §15.2–§15.16 之间跳转。SQLite 与 PG 之间只有 **2 处落点不同**（原生 HA、就地 `gc --data-dir`），其余命令同名同参、只把 `--meta-dir` 换成 `--meta-store <URI>`；客户端挂载命令三档逐字相同。实验性的 treedb 档另有两处**形状**不同：落点是混合的（树在引擎里、控制面在服务端本地 SQLite），而且离线 `view`/`refs`/`gc` 带上 `treedb://` 会被当场拒——它的治理一律走服务端（例外是 `--features treedb` 构建下的 `grovefs mcp`，它直接吃这串 URI，见 `docs/mcp_treedb.md`）。逐命令对照见 §10.1，为什么选某档见 §4.1。拓扑沿用 §13：存储机 `192.168.1.10`、客户端 A/B、PG 主机 `192.168.1.20`、treedb 引擎主机 `192.168.1.30`，IP/路径/口令按实际替换。

#### 15.17.1 SQLite（默认档，不装任何数据库服务）

**部署**（细节 §15.2，systemd 常驻单元 §11）：

```bash
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$TOK"        # 字节落 /data/blocks
grovefs meta-server --meta-dir /data --listen 0.0.0.0:50110 --token "$TOK"       # 不给 --meta-store = SQLite
grovefs view --meta-dir /data create --view share                                 # 视图先显式建，不建就挂被拒
```

**使用**（客户端挂载，权限分档 §15.11，视图三件套选择 §15.13；远程挂载不需 `--home`）：

```bash
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK" -m /mnt/da
```

**运维**（判据详表 §12）：

```bash
grovefs du   --view share --meta-dir /data --total                       # 用量：子树字节汇总
grovefs refs --meta-dir /data rebuild                                    # 库被外部 rm 后重算账本（静止时跑）
grovefs gc   --meta-dir /data --data-dir /data --older-than 24h --apply  # 就地回收孤儿对象（仅 SQLite）
# 备份：停机冷拷整个 meta/（每视图一棵目录 + _control/）+ rsync -a -H blocks/；原生主备 HA 加 --role/--peer/--witness（§11）
```

**验收**：两端口 LISTEN + `findmnt` 显示 `grovefs:share` + A 写 B 秒读 + B 写 `EROFS` + 重启 data-server 客户端自连。

#### 15.17.2 PostgreSQL 档（元数据进共享 schema，HA/备份交给 PG）

**部署**（本机跑通 §15.3；systemd + 最小权限 + 连接串不落 argv §15.4）：

```bash
# PG 主机一次性：建库 + 角色 + 授权（无需预建表，首挂时服务端幂等建 schema）
sudo -u postgres createdb grovefs
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD 'pw';"
sudo -u postgres psql -c "GRANT CREATE, CONNECT ON DATABASE grovefs TO grove;"
# 存储机：data-server 一字不变；meta-server 把 --meta-dir 换成 --meta-store（PG 下服务端本地不落权威数据；与 --role/--peer/--witness 互斥）
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$TOK"
grovefs meta-server --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs --listen 0.0.0.0:50110 --token "$TOK"
grovefs view --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs create --view share   # 显式建出 PG schema
```

**使用**：客户端挂载命令与 SQLite 逐字相同；治理命令把 `--meta-dir` 换成 `--meta-store`（或统一 `GROVEFS_META_STORE` env），key/定义/审计都落 `grovefs_control`（§15.4）。

**运维**（巡检 §15.6、备份/恢复 §15.7、删视图/清 schema §15.8、能力边界 §15.9）：

```bash
grovefs du   --view share --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs --data-servers 192.168.1.10:50100 --total
grovefs refs --meta-store postgres://grove:pw@192.168.1.20:5432/grovefs rebuild
# 回收孤儿对象：PG 无就地形态，走远程 gc（经 --control-server 治理口 + admin key，§15.9）
grovefs gc --control-server 192.168.1.10:50112 --api-key <id:secret> --data-servers 192.168.1.10:50100 --older-than 24h --apply
# 备份：pg_dump（单实例一次覆盖树+锁+控制面;多实例逐实例各一份）+ rsync -a -H blocks/；HA/PITR 交给 PG 流复制/pg_basebackup
```

**验收**：`psql -c '\dn grovefs_v_*'` 出现 share 的 hex schema + 客户端挂载命令未变 + 卸载静默后 `pg_stat_activity` 连接自行回落（`--engine-idle-secs` 驱逐，§15.6）。

#### 15.17.3 treedb 档（实验性：需 `--features treedb` 构建；树进引擎，控制面留在服务端本地）

**部署**（引擎主机 `192.168.1.30`：一台 `treedb-server` 持自己的 `--dir`，一份快照 + 一条 WAL。这一档在本仓**没有 per-instance 用户名/密码可填**——URI 就是全部身份（`docs/adr/0003-treedb-address-identity.md`））：

```bash
grovefs data-server --listen 0.0.0.0:50100 --data-dir /data --token "$TOK"   # 字节仍在 /data/blocks，与另两档一字不变
grovefs meta-server --meta-dir /data --meta-store treedb://192.168.1.30:50120 --listen 0.0.0.0:50110 --token "$TOK" \
    --control-listen 0.0.0.0:50111        # --meta-dir 仍要给：它住定义与密钥；逗号列表把新建的树落在最闲的可写实例上（docs/adr/0004）
grovefs apikey --meta-dir /data create --label ops --for admin --owner root   # 控制面就在本地，第一把 admin key 必须在持盘主机上铸
```

**使用**（治理默认经服务端：离线 `view`/`refs` 带 `treedb://` 会被拒，出路就是 `--control-server` + 上面那把 key；`--features treedb` 构建下的 `grovefs mcp` 直接吃 `treedb://`，见 `docs/mcp_treedb.md`）：

```bash
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' create --view share   # 树建在引擎里，本地不落 <view>.db
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' define --name lens_docs --base share --rules /etc/grovefs/docs.rules   # 定义落服务端本地，不进引擎
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' fork --name lab --base share   # fork 的新树种在基所在那个实例上；`M_OPEN` 在这一档把 fork 名交给引擎问（`find_tree_home`），挂上后结构写放行、内容写 `EROFS`（§15.9）
grovefs mount --view share --manager 192.168.1.10:50055 --roster-key-file /etc/grovefs/roster.key --token "$TOK" -m /mnt/da   # 客户端挂载命令三档逐字相同
```

**运维**（**要拷两样**：引擎目录（开归档则连归档目录）+ 服务端那个 `--meta-dir`；只拷一半会丢另一半。冷拷 / 在线切面 `treedb-backup --primary HOST:PORT --out F.dump` / 按时间点 `--archive-dir` 三种形状的逐条命令与三条不做见 §12.3）：

```bash
# 引擎那半的在线切面（主不停、也不用先 checkpoint）；冷拷与按时间点两种形状见 §12.3
treedb-backup --primary 192.168.1.30:50120 --out /backup/eng-$(date +%F).dump
# 控制面那半就是服务端本地 SQLite：整份 --meta-dir 冷拷（含 meta/_control/）——两样缺一即丢一半
grovefs view --control-server 192.168.1.10:50111 --api-key '<id>:<secret>' list   # 视图清单的权威是引擎（Op::ListViews）
```

**验收**：`view list` 列得出 share（这一档的「有哪些视图」由引擎回答）+ `findmnt` 显示挂载正常而客户端不知后端是引擎 + `graft`/`view export`/`view import`/`gc`/`refs rebuild` 五个动词逐条按原文拒绝并指名替代（§15.9）。

**两坑**：① 离线命令驱动不了这一档——`view`/`refs` 带 `--meta-store treedb://…` 会当场拒并点名只有 `meta-server` 驱动引擎（例外：`grovefs mcp` 在 `--features treedb` 构建下直接吃这串 URI，见 `docs/mcp_treedb.md`），`gc` 没有 `--meta-store` 这个 flag（它的后端来自 `GROVEFS_META_STORE`），指成 treedb 拿到同一句点名拒绝；② **引擎 PITR 不回滚本地控制面**——回到某个 seq 之后，水位之后建的视图随引擎消失，但水位之前铸造的 key、之前建的定义还在本地库里，**两半要按同一个时间点一起退**（§12.3）。

---

## 16. 内部机制速览与扩展开发(改代码的读者)

> 以下内容逐条从**源码与协议常量**取证,不是概念科普。使用手册其余章节只用 CLI/协议行为,不依赖本节。

### 16.1 扩展点:三个 trait,一个装饰器

- **`MetaProvider`**(`src/meta.rs`,30 方法):元数据层全部契约——`lookup`/`getattr`/`readdir`/`create_node`/`rename`/`lock_op`/`fence_handle`/`fetch_fence_epoch`…带默认实现的扩展点四个:`readdir_page`/`supports_paged_readdir`/`display_targets`/`flush_listing`(后者是“你自己缓存了列表就要能被失效推送 flush”的那一半契约)。实现者五处：`MetaEngine`(本地 SQLite,每视图一库)、`PgEngine`(`src/pg_store.rs`,PG,每视图一 schema)、`MetaStore`(enum,运行期择 Sqlite/Pg,meta-server 服务端侧;`--features treedb` 的构建多一臂 Treedb)、`RemoteMeta`(客户端)、`LayoutMeta`(治理装饰器)。PG 不是新的树引擎语义:`MetaStore::open_sqlite`/`open_pg` 同一方法面换存储内核——所以每个功能都自动在 SQLite/PG 两档上跑,判据就是把同一套断言换参重跑(§10)。treedb 那一臂走同一方法面读写树,但不吃 `graft`/`view export`/`view import`/`gc`/`refs rebuild`;`M_OPEN` 在这一档逐台问引擎(`find_tree_home`),所以该档的 fork 挂得上(§15.9)。
- **`StorageBackend`**(`src/backend/mod.rs`,10 方法):数据对象 IO——`new_key`/`create`/`read`/`write`/`len`/`fsync`/`truncate`/`remove`/`import_at`/`statvfs`。实现者:`LocalBackend`/`ShardedBackend`/`PlacementBackend`/`RemoteBackend`。256 桶分片与条带化都在这层后面,FUSE 层不知道对象躺在哪块盘。
- **`LayoutMeta`**(`src/layout.rs`,治理装饰器):包住任意 `MetaProvider` 做"源路径↔显示路径"翻译,目录项不物化。`mount --layout`(客户端侧)与服务端派生视图两条入口汇到**同一个装饰器实现**——所见形状逐字节一致不是巧合,是同一份代码。

### 16.2 线协议速查(自定义二进制帧 over TCP)

定长头 + 变长体,全大端;**一连接一问一答**、一条连接同时最多一个在飞请求,并发靠客户端连接池；服务端 data-server 每新建一条连接起一个处理线程,meta-server 的挂载面与治理面则各用 2 条 epoll 循环收帧、把完整请求交给 `GROVEFS_META_WORKERS`（默认 8）条 worker 执行——同步 trait 因此能被 fuser 工作线程直接驱动(`src/remote/proto.rs` 模块注释即设计契约):

| 项 | 值 |
| --- | --- |
| MAGIC | `0x5948_4653` = ASCII **"YHFS"** |
| MAX_FRAME | `1<<28` = **256 MiB**——超限直接断连,不拆包 |
| MAX_READ_REQ | `8<<20` = **8 MiB**——`OP_READ` 一帧能声明的读取上限,超限回 `EINVAL` 而**不夹取**(夹短即"读到 EOF",会把后面还有字节的对象报成已结束);客户端每片只请 1 MiB,碰不到这条线 |
| 帧内数量 | 带条数前缀的帧(`OP_BATCH_LEN` 的 count、`OP_LIST` 回包的行数、`M_TREE_DUMP` 的节点数)先按「这一帧物理上装得下这么多条吗」验,装不下就是帧错误(`EINVAL` / 报错)而不是照 `u32` 声明去 `with_capacity`——四条字节能让一个进程因分配失败而 abort |
| key 前缀 | `u16` 长度。超 `u16::MAX` 的键在 release 构建被**夹到前缀能声明的字节数**(帧仍可解析,该 op 按错键失败),debug 构建由 `debug_assert` 直接拦住——回绕会少声明字节数,把键的尾巴读成后面几个字段,整条池化连接从此错位 |
| 数据面操作码 | `OP_CREATE=1` … `OP_FENCE=10`(create/read/write/len/truncate/remove/import_at/statvfs/open/fence) |
| 元数据面操作码 | `M_OPEN=16` … `M_READDIRP=37`(open/ping/lookup/getattr/…/readdirp 分页) |
| 写意图前缀 | 五帧 `OP_WRITE/TRUNCATE/REMOVE/IMPORT_AT/FENCE` 体内带 `[u64 epoch]` 前缀,供 `--witness`/备节点门控陈旧节点的重放(§5.5) |

### 16.3 接入新后端的最小路径

1. 实现对应 trait(元数据换 `MetaProvider`、字节换 `StorageBackend`),方法语义对照 SQLite `MetaEngine` / `LocalBackend` 的注释;**PG 式"换内核不换方法面"**是推荐的解法——功能自动全量可用;
2. 在工厂处挂类型:数据面参考 `backend::open_local`/`open_local_roots`(`src/backend/mod.rs`),元数据面参考 `MetaStore::open_sqlite`/`open_pg`(`src/meta/engine.rs`)的接法——enum 的一个变体对应一个后端,`MetaProvider` 的方法面原样不动;`PgEngine`(`src/pg_store.rs`)就是「换内核不换方法面」的完整实例:连接池的 `checkout`/`requeue`、按 `--engine-idle-secs` 的空闲回收都收在实现内部,trait 上不为它新开任何入口;
3. 客户端侧如需新挂载类型,在 `main.rs` 的 mount 分发处接入;协议操作码尽量保持不 变——帧布局与操作码定型于 `src/remote/proto.rs`,改动必须两侧同步升级;
4. 回归:把 `.build-bin/run_all.sh` 的对应套件换参重跑,判据以脚本输出为准(§10)。后端维度的差分入口就是 store 参数本身——SQLite 档给 `--meta-dir D`、PG 档给 `--meta-store postgres://…`(或 env `GROVEFS_META_STORE`),同一条命令在两档各跑一遍;跨后端的语义等价另有 `.bneck/engine_matrix.sh` 的 20 行并排矩阵兜底(§10.1):同一串治理序列在两档各跑,任一格出现 ERROR 就是缺口,REFUSED 必须是设计上就拒绝、且能在 §15.9 找到拒绝原文与替代做法的那一个。

### 16.4 架构取舍与开发侧边界

为什么这样设计(逐条对应 §4.1、§5、§5.5、§10、§15.9):

- **单一权威序列化点**:一个视图的树只由一个 meta-server 进程写——消除多副本分叉,代价是该进程为性能与扩展瓶颈。接受,直到需求真实出现。
- **治理在呈现层,不在存储层**:透镜/别名/fork 都不搬字节,只改目录树呈现,所以"同一份数据不同形状"零拷贝。
- **token 与 key 分层**:token 管集群准入门,key 管逐调用方归属与撤销——泄露止损粒度不同,合并反而会逼小部署背上 key 运维。
- **async 复制 RPO≈500ms / `--sync-repl` RPO=0 / `--witness` 真 fencing**:一致性档位显式交给部署者选,代价是 fencing 能力分层(无 witness 时备只防脑裂不封旧主)。
- **条带 ≥16MiB 整块 round-robin**:够用且简单,避免元数据爆炸;不做任意粒度 erasure coding。
- **advisory 锁租约式**:无等待超时、无续期任务,靠 lease + 死亡即时回收兜底——简单换语义边界。
- **吞吐优先的耐久性档位**:SQLite 写连接 `wal_autocheckpoint=0` + 后台 checkpoint 线程把同步停顿移出写热路径(§10 实测 max 125ms→33ms);复制默认 async(RPO≈500ms),`--sync-repl` 显式换 RPO=0(代价一个控制通道 RTT + 一次 `VACUUM INTO` fsync,超时诚实降级不谎报,§5.5)——每一档都写明代价。
- **PG 后端不支持原生 HA**:自研 HA 靠 SQLite 文件级快照,远程库没有可纳管的本地快照路径,按名拒绝——诚实边界(§15.9),不是 bug;PG 侧的可用性与恢复交给 PG 自身(流复制 / PITR)。目录零拷贝入库 `grovefs import` 三档均可用(§15.10),就地 `gc --data-dir` 则仍是 SQLite 专有,远程形态是 `gc --data-servers`。`fork`/`graft`/`view export`/`import --as-fork` 两档均可用(各在自己的存储里整树复制,`forksrv`/`xfer` 实证)。

开发参考:`src/`(主模块 10 个 + `remote/` + `backend/`)、协议常量集中于 `src/remote/proto.rs`、遥测在 `src/stats.rs`(报告分组与阶段名以代码为准)、全板回归入口 `.build-bin/run_all.sh`。本节内容在完整手册 docs/docs.md 「§18 内部机制与扩展开发 / §19 性能调优方法论」有对应的分层版。

---

## 附:命令速查

| 目的 | 命令 |
|------|------|
| 建视图 | `grovefs view --meta-dir D create --view U [--manifest M]` |
| 挂载（唯一的挂载形态） | `grovefs mount --view U -m MP --manager M:PORT --roster-key-file F [--deployment NAME] [--token T] [--api-key ID:SECRET] [--ro] [--no-cache] [--threads N] [--run-as-uid N] [--layout F] [--foreground|--log-file F]` |
| 选非默认 deployment | 在上一行末尾再加 `--deployment NAME`(或 env `GROVEFS_DEPLOYMENT`),解析该名字在 `manager define --name` 声明的那一套坐标(§4.2);不给则用默认 `default` |
| 声明拓扑 / 起引导服务 / 看谁注册了 | `grovefs manager --state-dir D define --name N --meta M[,M2] --data A[,A2]` ; `grovefs manager --state-dir D serve --listen H:PORT [--roster-ttl S] [--register-ttl S] [--require-registered]` ; `grovefs manager status --server H:PORT [--deployment N] --join-key-file F`;节点侧 `meta-server`/`data-server --register-with H:PORT --join-key-file F [--advertise-addr A] [--deployment N] [--register-ttl S]` 注册(§4.2) |
| 定义派生视图 | `grovefs view --meta-dir D define --name lens_V --base B --rules F`(存于 `D/meta/B/lens_V.layout`(nested 默认;flat 下 `D/meta/views/lens_V.layout`),`mount --view lens_V` 即得形状；虚拟视图挂载只读，写走基名 `B`) |
| 定义纯别名 | `grovefs view --meta-dir D alias --name bias_A --real R`(公开名 1:1 映射真实视图:`A` 全树可写,`R` 不可直挂,§3.4) |
| 创建 fork 视图 | `grovefs view --meta-dir D fork --name L --base R`(复制目录项成独立树,nested 默认落 `meta/R/L/L.db`;flat `meta/L/L.db`,字节共享;结构可写、内容 `EROFS`,§3.4.1) |
| 导出/导入单视图元数据 | `grovefs view --meta-dir D export --view V --out F [--force]`(宿主无关 JSONL,不含字节) / `grovefs view --meta-dir D import --view V --in F [--replace] [--as-fork B]`(原子替换,字节另拷 `blocks/`,§3.4.2) |
| 泄露后轮换公开名 | `grovefs view --meta-dir D alias --name bias_A2 --real R --retire bias_A`(先写后删零窗口:`A` 失效、`R` 全程不可直挂,§3.4) |
| 列出/删除视图定义 | `grovefs view --meta-dir D list`(定义槽 + 裸基视图) / `grovefs view --meta-dir D rm --name V`(派生/别名只删定义不动数据;fork 连自己那棵树的 db 一并删除(nested `meta/<基>/V/V.db`;flat `meta/V/V.db`)并重建账本) |
| 删整个基视图(连字节回收) | `grovefs view --meta-dir D rm --name V --base [--data-dir R]`(删 `meta/V/V.db`+WAL/SHM、`refs rebuild` 重建账本、回收无其他视图持有的字节;受治名/依赖定义/本机活挂载均拒绝;PG 档加 `--meta-store postgres://…`，销账 + `DROP SCHEMA` 在同一事务里，§3.4.3) |
| 排查/回收孤儿对象(离线) | `grovefs gc --meta-dir D [--data-dir R] [--apply] [--older-than 24h] [--json]`(默认只扫描;`--apply` 要求本存储无活挂载、本机无 grovefs 进程,永不删账本仍持有的键,PG 部署拒绝,§12.6) |
| 导入存量目录 | `grovefs import --view V --source DIR [--prefix P] [--data-dir R] [--dry-run]`(同盘硬链接零拷贝,重跑增量;在存储机执行,§3.3) |
| 服务端用量统计 | `grovefs du --home H --view V [--data-servers A[,A2]\|--data-dir R] [--path P] [-d N] [-b] [--total]`(批量取对象字节汇总,不走逐文件 stat;字节来源 `--data-servers` > `--data-dir` > 元数据根,判不出来源直接拒绝,只有确认缺失才计入 warning,§12.6) |
| 卸载 | `grovefs umount -m MP` |
| 看/迁元数据布局 | `grovefs layout --meta-dir D show`(报 v1 扁平还是 v3,列出树清单与 `family mode`)/ `grovefs layout --meta-dir D migrate [--dry-run]`(v1→每树一目录:搬进 `meta/<view>/<view>.db` 与 `meta/_control/`;离线,要求无活挂载与无本机 grovefs 进程,§12.4)/ `grovefs layout --meta-dir D set-family flat|nested|grouped`(改新家族成员的落点,写 `meta/.family`,免重启) |
| 数据服务 | `grovefs data-server --listen IP:PORT --data-dir DIR [--token T] [--require-api-key [--meta-dir D]]` |
| 任意机器治理同一份元数据(用账号密钥代替数据库密码) | `grovefs view --control-server H --api-key K create\|define\|alias\|list\|rm`(`--meta-store` 换成 `--control-server` 同上) |
| 账号密钥(治理口) | `grovefs --home H apikey create --label L --for admin --owner ACCT`(首把在持盘主机铸造) / `apikey --control-server H --api-key K list\|create\|revoke\|rotate\|set-ro\|calls\|update\|purge` |
| 开远程治理口 | `grovefs meta-server --meta-dir D --listen IP:PORT --control-listen IP:PORT`(第二个端口只跑治理动词、只认 admin key、逐调用审计) |
| 网页管理台(账号 + 基视图授权) | 安装期播种:`grovefs meta-server … --control-listen H:P --admin-user A --admin-password-file F`(仅账号表为空时生效) ;起服务:`grovefs web --control-server H:P --api-key-file K [--listen 127.0.0.1:8787]` ;headless 管理:`web account create\|list\|passwd\|role\|disable\|enable\|rm` 与 `web grant add\|rm\|list`(口令只走 `--password-file`/`--password-stdin`,§3.5.3) |
| 元数据服务（PostgreSQL 后端） | `grovefs meta-server --meta-store postgres://user:pw@host:5432/db --listen IP:PORT`（PG 下 `--meta-dir` 可省，服务端本地不落权威数据） |
| 铸造接入 key | `grovefs apikey --meta-dir D create --label L [--for any\|mcp\|mount\|admin] [--owner ACCT] [--view V] [--ro]`(回显一次且事后可 `apikey secret` 读回;`mount` = 只开挂载/数据面,`mcp` = 只开治理接口,`admin` = 只开治理端口且放行前两者、`--owner` 必填) |
| 列出/撤销/审计 key | `grovefs apikey --meta-dir D list [--view V]`(带 `--view` 时只列能开 V 的 key,纯别名也匹配绑定到真实名的 key) / `revoke --id ID`(精确 id 或唯一前缀;撤销会封停该 key 的**活挂载**) / `secret --id ID`(把入库那份可逆副本读回成完整的 `<id>:<secret>`;属主或超级账号读得回,经服务端的读落审计、本地直连库的读不记账) / `calls --limit N`(含被拒的挂载连接) / `purge --before DUR [--dry-run]`(修剪审计行;SUPERUSER,控制台**审计页**有设窗口与立即清理两枚钮) |
