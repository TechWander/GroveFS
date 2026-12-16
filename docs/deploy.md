# GroveFS 部署与命令实操演示

本页是**面向上手实操**的独立教程：第一部分给出三套部署的拓扑与步骤（每套都先设定好节点数、硬盘数等示例环境，命令可直接照抄后改地址）；第二部分在每套部署上按功能划分演示全部常用命令——建基视图、授权、四种视图（基 / 派生 / 别名 / fork）的创建与验证、配置文件写法、日常运维。

[English](deploy.en.md)

- 本机部署 = 1 台机器 · 3 个进程（两个服务 + 一次挂载）
- SQLite 分布式 = 1 台存储机 + N 台客户机
- PG 分布式 = 元数据进 PostgreSQL
- 分片 = 多个 meta-server 进程分服务视图（叠在任意一套之上）
- 示例环境均为虚构内网 10.0.0.x

约定：下文 `$G` 指 GroveFS 可执行文件（`./target/release/grovefs` 或安装后的 `grovefs`）。三套部署使用**同一个二进制**，差别只在「元数据存哪、谁起服务」。端口约定：引导服务 `50055`、数据服务 `50100`、元数据服务 `50110`。所有示例 IP 为虚构内网地址，照抄时替换为自己的。

## 第一部分 · 三套部署方法

三套部署的差别，一句话说清：**本机部署**把引导服务与两个服务、挂载都放在同一台机器上（地址写 `127.0.0.1`），四进程起步；**SQLite 分布式**把存储与元数据拆到一台存储机的两个中心服务（data-server + meta-server），客户机远程挂载、本地什么都不落；**PG 分布式**只改 meta-server 一处——把元数据从本地 SQLite 文件换成 PostgreSQL 库，客户机挂载命令一字不差。三套共用**同一个挂载命令形态**：挂载只把 `--manager` 指向部署的引导服务，元数据/数据两个坐标都由它签发的 roster 解析——手敲 `--meta-server`/`--data-servers` 直连已从 `mount` 移除，没有 manager 引导就非零退出，「只给一个目录就挂上」的形态更不存在。

### 1.0 部署前预检（三套部署共用，每台节点跑一遍）

三套部署在**装什么**上只有一个答案：**一个 `grovefs` 二进制**——SQLite 静态链在里面，客户机除了 `fusermount` 没有额外依赖。差别只在元数据落哪、谁起服务，所以预检也只有一轮：内核、FUSE 助手、fd 预算、端口、token、数据盘。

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

> **两件事现在不做，之后会以更难查的方式回来**：① **防火墙**——这三个端口只对内网网段放行，绝不对公网开。ufw：`sudo ufw allow from 10.0.0.0/24 to any port 50100:50110 proto tcp`（跑挂载引导就多开一个 50055；治理口 50130 与网页网关 8787 同样只对内网或本机）。firewalld 同效：`sudo firewall-cmd --permanent --add-rich-rule='rule family="ipv4" source address="10.0.0.0/24" port protocol="tcp" port="50100-50110" accept'` 之后 `sudo firewall-cmd --reload`。② **fd 预算**——systemd 单元不带 `LimitNOFILE=65535` 时用的是 `DefaultLimitNOFILE`（**1024**），万级小文件批量拷入会让 `data-server` 回 `EMFILE (Too many open files)`；本页 2.2.1 与 2.3.2 的每个单元都带着这一行，验证手段是 `cat /proc/<pid>/limits` 里的 `Max open files`。抬它同时抬了服务端对象句柄缓存的上限（约为软限的 3/4），所以对象数增长不再积累占用 fd。

> 预检通过判据：`uname -r` 不低于 4.5、`/dev/fuse` 当前用户可读写、两个 fusermount 至少命中一个、三条端口查询无输出、token 已生成并准备写进 `chmod 600` 的 `/etc/grovefs/grovefs.env`。两条最常见的失败：`/dev/fuse` 不存在或不可读写——该内核或容器没有 fuse 支持，先解决模块与设备权限（或以带 `CAP_SYS_ADMIN` 的身份直连 `mount(2)`）；非 root 挂载报 `Permission denied`——确认对 `/dev/fuse` 有读写权，或用 `sudo`（[docs.md §2](docs.md#2-·-5-分钟跑通（三个服务--一次挂载）-·-零基础) 的新手卡点同一条）。内核低于 4.5 **不算失败**：挂载退回单工作线程并回显一行提示，功能不变，只是不并行。

### 1.1 本机部署（四进程同机，最小集群）

**示例环境**：一台开发机（8 核 / 32GB / 1TB NVMe），操作系统 Linux，已安装 GroveFS 二进制。数据与元数据全部落在同一块盘的 `/data/gfs` 目录下。**四个进程都要起来**——manager 管挂载引导、data-server 管字节、meta-server 管权威树、mount 是第四个进程；`127.0.0.1` 上的三个端口（50055/50100/50110）就是它的「集群网络」。**不需要安装数据库**：元数据是内嵌 SQLite（编译进二进制，零外部依赖），字节直接写本地对象目录。

存储根（起步时让 `meta-server --meta-dir` 与 `data-server --data-dir` 指向同一个目录）的内部结构由 GroveFS 自动维护，无需预建：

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

#### 部署步骤（建视图 → 声明拓扑的 manager → 两个服务注册 → 挂载）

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

> 验收：挂载先打印一行 roster 解析 `manager 127.0.0.1:50055: deployment 'default' epoch 1 resolved meta [127.0.0.1:50110] data [127.0.0.1:50100] (signature verified, valid for …s more)`，再打印 `using remote metadata service at 127.0.0.1:50110`、`using remote data service at 127.0.0.1:50100`、`mounting view 'team' at /mnt/team (fully remote: no local store)`，最后一行带后台进程号 `grovefs: mounted view 'team' at /mnt/team (background pid …)`。然后 `mkdir -p /mnt/team/docs && echo hello > /mnt/team/docs/a.txt && cat /mnt/team/docs/a.txt` 输出 `hello`；`ls /data/gfs/blocks | head` 能看到哈希桶目录（`00 01 02 …`）——字节确实落在存储根，不在挂载点。卸载用 `$G umount -m /mnt/team`（打印 `unmounted /mnt/team`，同时收掉后台挂载进程，别用系统 `umount` 命令）。

本机部署（四进程同机）的特点：

| 维度 | 本机部署的行为 |
| --- | --- |
| 元数据 | 内嵌 SQLite，一视图一棵独立树目录 `meta/<名>/<名>.db`（v3 默认 `nested`：基视图的 fork/派生/别名嵌在该目录内），无需安装任何数据库；打开它的**只有 meta-server 进程**，客户端一个字节都不持有 |
| 写入模型 | 单写者（同一时刻一个写事务）；读走 WAL 可并行 |
| 挂载坐标 | 两个地址都从 `--manager` 的签名 roster 解析。不给 `--manager`/`--roster-key-file` → 退出码 1（`a mount resolves its cluster coordinates from the deployment's manager …`），不猜地址、不降级成直连本地目录 |
| 准入 | 由**服务端**把关：不带 `--token` 时任何能连上这两个端口的本地进程都能挂任何视图，所以最小自觉是把 `--listen` 绑在 `127.0.0.1`；再往里才是挂载点自己的 OS 权限 |
| 多用户 | 任意多个基视图各自一棵树互不可见；派生/别名/fork 在本机同样全部可用（见 2.1.3） |
| 边界 | 单写者、单进程组；把两个服务的 `--listen` 换成内网地址、客户机把 `127.0.0.1` 换成存储机 IP，命令形态一字不变就是 1.2 的分布式部署 |

### 1.2 SQLite 作为后端的分布式部署

**示例环境**：共 3 台机器的内网（10.0.0.0/24）。 · **node1**（10.0.0.5）——存储中心：4 块 8TB HDD（系统盘之外组一个数据盘挂 `/data/cluster`），跑 **data-server**（管字节）+ **meta-server**（管元数据），两个服务同机同盘起步； · **node2**（10.0.0.6）——客户机 A：读写挂载，不落任何数据； · **node3**（10.0.0.7）——客户机 B：读写/只读挂载，不落任何数据。 后置扩展（可选）：加 **node0**（10.0.0.4）做 meta-server 主备 HA；或让 node0 兼任第二台 data-server 做条带聚合。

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

多机共享一棵树的能力来自「同一个 meta-server + 同一个 --view」，与后端无关——**默认 SQLite 已经足够**，PG 不是分布式的前提。拆开的两个服务各管一摊：

| 服务 | 职责 | 关键参数 |
| --- | --- | --- |
| `data-server` | 收发文件字节，把物理对象写进本节点硬盘目录 | `--listen`、`--data-dir`、`--token`、`--require-api-key`（配 `--meta-dir` 读注册表）、`--data-access-key`（校 `OP_OPEN` 能力，与 meta 同值） |
| `meta-server` | 托管每视图权威树，多客户机挂同一 `--view` 即共享同一棵；负责锁仲裁、失效推送、API key 门 | `--listen`、`--meta-dir`（元数据根，视图库在其 `meta/` 下）、`--token`、`--require-api-key`、`--data-access-key`/`--data-access-ttl`（签 `M_OPEN` 能力）、HA 时 `--role/--peer/--witness` |
| 客户机 `mount` | 挂载：**只有远程形态**，坐标一律由 manager 签发的 roster 解析，本地不落任何权威数据 | `--view`、`--manager` + `--roster-key-file`（坐标的唯一来源）、`--deployment`、`--token`/`--api-key`、`--ro`（`--meta-server`/`--data-servers` 已从 `mount` 整体移除） |

#### 部署步骤（node1 上：建视图 → 声明拓扑的 manager → 两个服务注册）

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

生产环境把两个服务写成 systemd 常驻单元（`grovefs-data.service` / `grovefs-meta.service`，token 走 `EnvironmentFile` 指向的 root-only env 文件，不进命令行），并只对内网网段开放 50100/50110 两个端口。

#### 客户机挂载（node2 / node3）

```text
# 挂载不需要 --home，本地不落任何权威数据；坐标只从 node1 的 manager 解析（roster key 从 node1 拷来，客户端永不持 join.key）
export GROVEFS_TOKEN=<与 node1 相同的串>
$G mount --view team -m /mnt/team \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key          # 读写
$G mount --view team -m /mnt/team_ro \
     --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key --ro     # 本机只读（服务端硬只读另见 2.2.3）
```

> 验收（node2 写、node3 立刻读）：node2 上 `echo x > /mnt/team/t.txt`，node3 上 `cat /mnt/team/t.txt` 在 2 秒内可见——失效推送是实时的，无需轮询、无需重挂。分布式锁也跨机生效：`flock -x /mnt/team/lk -c 'sleep 30'` 期间，另一台 `flock -x /mnt/team/lk -c 'echo got'` 会等前一个退出才打印。

#### 可选扩展 A：meta-server 主备 HA（加 node0）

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

默认异步复制 RPO≈500ms（极端故障丢最后半秒内的写）；加 `--sync-repl` 把 RPO 降到 0（写返回前等备落盘 ACK）；加 `--witness <data-server 仲裁者列表>`（推荐奇数个）获得真 fencing：组不成多数派租约时冻结写而非双写。诚实边界：严格两节点不配 witness 时无法防脑裂，这是 CAP 硬边界。

> HA 验收（逐拍走一遍）：① 客户机挂着 `/mnt/team` 时停主：`ssh node1 systemctl stop grove-meta-server`；② 看备侧日志 `journalctl -u grove-meta-server -n 5`，应出现 `meta HA: promoted to primary at epoch N`——提升门限 `PROMOTE_TIMEOUT` 是 3s，所以三五秒内必见；③ 客户机继续写：从停主到新主可用这段**窗口内**，在途或首次写可能失败（实测 `EIO`，经服务端门禁的路径还会见 `EROFS`/`EPERM`，且同一操作有时 `rc=0`，是状态相关的），调用方要对该窗口的首次写做应用级重试（重试前先确认上一次没落盘），「写不中断」只对切换完成后的新主成立；④ 旧主回来：`systemctl start grove-meta-server`，它的复制线程看见更高 epoch 后自动降级，日志 `meta HA: demoted to standby (peer epoch N)`——两侧都自称主就立即停写排查；⑤ 配了 `--witness` 时另有两笔可查：日志 `meta HA: registered fencing epoch N at witness quorum (q/M arbiters)`，且每个仲裁者把 token 持久到 `<root>/.fence_token`、**重启不清零**（因此「换 epoch 重来」必须所有 data-server 同时换新，否则残留 token 会挡写——那是 fail-safe，不是损坏）。RPO 两档：默认异步复制 ≈500ms，`--sync-repl` 降到 0，备侧不可达或 ACK 超时则该笔写诚实降级回 async 并打 `meta sync-repl: … degraded to async for this op`。逐拍机制、被 fence 的写帧与回归段号见 USAGE §11.8 与 §12.1。

#### 可选扩展 B：多 data-server 条带（聚合容量）

```text
# 让 node0（10.0.0.4）也跑一台 data-server，配稳定成员 id（消除列表顺序隐患）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster2 --member-id 2 --token "$TOK"
# 把完整成员集写进 manager 的 --data → 大文件（≥16MiB）自动确定性条带；小文件只落一台
$G --home /srv/mgr manager define --name prod --meta 10.0.0.5:50110 --data 10.0.0.5:50100,10.0.0.4:50100
$G mount --view team -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key
```

#### 扩展 C：挂载引导 manager 的细节（集中声明拓扑、节点注册与 roster 语义）

**它把拓扑声明集中到一处**：以前每台客户机都要手抄一遍 `--meta-server`（有序故障转移列表）与 `--data-servers`（**分条成员全集**）——现在这两个坐标都收进 `manager define` 一次声明。operator 在 `define` 里定死列表与顺序，**node0**（10.0.0.4）上跑一个 `manager serve`：应答签名，客户机只指它一个地址，拿回同一对坐标后**直连**两个服务——manager 从不在 IO 路径上；手敲 `--meta-server`/`--data-servers` 已从 `mount` 整体移除，不存在「逐机抄坐标」这条路了。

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

> **四条语义决定它能不能替你把事情做对**：① **roster 是声明集，不是健康子集**——用了扩展 B 的条带就必须在 `define --data` 里把两个地址都写全（声明时少写一个地址，挂载读到分条对象会显式 `EIO`，不会静默给你一个空文件），而「声明了但没起」的 data-server 会让挂载失败而不是被跳过；② **注册不是准入**——节点连不上 manager 照常服务，退避重连（按状态变化而不是按次打日志）；③ **未声明的地址进不来**——join key 泄露也插不进攻击者的机器，一条注册只在 `define` 声明过的地址上生效；④ **验不过就拒挂**——缺 roster key、签名不符、roster 过期一律退出非零，不「先挂上再警告」。

`--manager` 已是 `mount` 的**唯一**坐标来源：手敲的 `--meta-server`/`--data-servers` 已从 `mount` 整体移除，所以不存在「两者并存或互斥」——只余这一条路（一次挂载只有一个真值来源）。roster 解析出的地址列表直接喂进与旧时同一对值，故障转移与条带语义不变。杀掉 manager 不动任何已有挂载，只让**新**挂载 fail-closed；运维侧用 `manager status --server 10.0.0.4:50055 --deployment prod --join-key-file /etc/grovefs/join.key` 逐地址看谁注册了、报了什么 member-id。`serve --require-registered` 是**预检门**——开了以后「声明了但没注册」的成员会让整刀 lookup 被拒而不是被跳过，roster 本身仍不收缩成健康子集，默认关。逐参数语义、否决项与残余风险见 [docs.md §4.2](docs.md#42-挂载引导：坐标在服务端声明一次，客户机只指一个地址) 与 `docs/adr/0001-manager.md`。

### 1.3 PostgreSQL 作为后端的分布式部署

**示例环境**：共 4 台机器。 · **db1**（10.0.0.9）——独立 PG 服务器：16 核 / 64GB / 2TB NVMe，PostgreSQL 16，`max_connections=200`；只跑数据库，**客户机与服务机都不装 PG**； · **node1**（10.0.0.5）——存储中心：同 1.2（4×8TB 数据盘），跑 data-server + meta-server；meta-server 改连 db1，本地不落任何权威元数据； · **node2**（10.0.0.6）/ **node3**（10.0.0.7）——客户机，同 1.2。 后置扩展（可选）：加 **db2**（10.0.0.11）做第二个 PG 实例，走「实例注册表 + 视图放置」扩容（2.3.6 演示）。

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

PG 档的本质：**只改 meta-server 一处**——把权威树从本地 SQLite 文件换成 PG schema（每视图一个 `grovefs_v_<hex(视图名)>`），控制面（API key、视图定义、放置表、审计）也跟着进库。客户机只说 GroveFS 的 TCP 帧协议，完全不感知后端是什么。何时值得上 PG：要 8 路并行写（实测 ~4.6k vs SQLite ~0.8–1.1k ops/s），或想把备份 / PITR / 高可用交给数据库自身。

#### 部署步骤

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

> **三条硬规则**：① 视图必须显式创建（三档后端同一纪律），且 PG 下视图名 ≤ 25 字节（PG 标识符 63 字符上限，hex 编码翻倍；中文约 8 个字）；② `--meta-store` 与自研 HA 的 `--role/--peer/--witness` **互斥**，同时给启动即失败——PG 档的高可用交给 PG 自身的流复制 / PITR，treedb 档从引擎自己的 WAL 与快照恢复；③ 连接串别进命令行（argv 在 `ps` 里全网可见），生产做法见 2.3.2 的 env 文件。

PG 档与 SQLite 档的形态差异（选型时对照）：

| 维度 | SQLite（1.2） | PostgreSQL（1.3） |
| --- | --- | --- |
| 写入模型 | 单写者 | 每视图 8 写（SERIALIZABLE）+ 4 读连接，不相交行并行提交，冲突由 SSI 透明重试 |
| 高可用 | 原生主备（--role/--peer/--witness，快照转发） | 交给 PG 自身（流复制 / PITR），GroveFS 不管 |
| 视图规模上限 | 一视图一文件一引擎，fd/内存线性涨 | 一视图 12 条连接；`--engine-idle-secs` 驱逐空闲视图后按「最近活跃视图数」计，扩容用多实例注册表（2.3.6） |
| 控制面落点 | 各基视图目录的 `.layout`（nested 默认；flat 在 `meta/views/`）、`meta/_control/api_keys.db` 本地文件 | 全部在 `grovefs_control`，任意可达节点带同一 `--meta-store` 即可治理，无本地文件要同步 |
| 独有命令 | 离线 `gc` 扫本机 blocks、原生 HA | 无（同名命令不同壳：--meta-dir 换 --meta-store） |

> **第三种后端：treedb（实验性，需 `--features treedb` 构建）**。它不改变本页 1.1–1.3 三套演示的命令形状（部署腿见下面的 1.3b），但选型时要把它算进去，因为它的**落点是混合的**：树进引擎（一棵新树落在**最闲的可写实例**上——副本与答不上来的地址不当候选，判据见 `docs/adr/0004-treedb-load-aware-placement.md`；fork 的新树仍种在**基所在那个实例**上），而控制面——lens / 别名 / fork 定义、apikey、网页账号与审计——留在服务端本地 `--meta-dir` 的 `meta/_control/`，**不进引擎**。寻址旋钮同为 `--meta-store treedb://host:port[,host:port]`，但只有 `meta-server` 驱动引擎：离线 `view`/`mcp`/`refs`/`du` 带上这个 URI 会被当场拒（`gc` 没有 `--meta-store` 这个 flag，它的后端来自 `GROVEFS_META_STORE`，指成 treedb URI 同样点名拒），所以这一档的治理一律走 `--control-server H:P --api-key '<id>:<secret>'`（2.4 的治理口形状）。目录零拷贝 `grovefs import --meta-store treedb://… --source DIR` 可跑：节点经引擎的 POSIX 元数据 ops 入库，字节仍硬链进执行机的 `--data-dir/blocks/`。这一档**有实例注册表**（`<meta-dir>/treedb_instances.conf`，每行 `name = host:port`，网页控制台的 **Storage** 页 `storage.*` 由 admin 增删改，启动时把 `--meta-store` 的 serving 地址收养进来、其余行只是台账），但**没有放置表**——新树只在 `--meta-store` 那组地址里挑最闲的可写引擎，`--pg-instance` / `view move` 属 PG，也拒绝 `--role standby / --peer / --witness`，且经治理口跑的 `view export`/`view import`、`gc`、`refs rebuild` 各引原文拒绝；该档建出来的 fork 树在引擎里、`view list` 列得出，`M_OPEN` 在这一档也把 fork 名交给引擎逐台问（`physical_tree_exists` 的 treedb 分支走 `find_tree_home`），所以它挂得上，挂上后结构写放行、内容写 `EROFS`——本机实跑 `forked view 'lab' from base 'tbhome': 1 entries, 1 shared object` 之后 `mount --view lab` 看得见 fork 那一刻的条目。逐档存储分布与完整路径见 [docs.md §6.9](docs.md#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）) 与 [§8.3](docs.md#83-其他视图形态：派生--别名--fork--graft)。

### 1.3b treedb 作为后端的分布式部署（实验性）

**示例环境**：机器拓扑与端口分配全部沿用 1.2——**node1**（10.0.0.5）跑 manager + data-server + meta-server，**node2**／**node3** 是客户机；treedb 引擎装在 node1 上（单独放一台也可以，只要 meta-server 连得到它）。与另两档唯一多出来的一步是**构建**：treedb 后端是 feature 门，默认二进制不认这个 URI。 这一档的治理面必须过服务端：`--control-listen` 开的治理口不是可选件，因为离线的 `view`／`refs`／`mcp` 都不驱动引擎。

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

treedb 档的本质：**把权威树交给一个独立进程的存储服务**，控制面（视图定义、apikey、网页账号与审计）仍留在 meta-server 所在机器的 `--meta-dir` 里。所以它既不是「全进引擎」也不是「全在本地」——备份要拷两处（见下面的 warn）。什么时候考虑它：想让元数据落在一个自带 WAL 与快照的引擎里，而不是塞进 SQL 库或单文件 SQLite；代价是这一档 GroveFS 原生 HA 与服务端搬迁都不成立。下面的命令形态与引号里的回显来自本机当轮实跑（单实例，引擎 60751、meta 49963、治理 36355、data 41381、manager 34275）。

#### 部署步骤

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

> **验收判据**（引号内是当轮实跑的逐字回显）： ① 引擎起来了：`treedb-server pid=… listen=127.0.0.1:60751 dir=… protocol=9 durability=group backlog=4096 max_conn=unlimited workers=8 auth=off secure=n/a (no key) archive=off`； ② meta-server 认了后端并**收养出注册表**：`meta-server: treedb registry <meta-dir>/treedb_instances.conf seeded with the serving address(es) (treedb is EXPERIMENTAL — control plane stays in local SQLite, no server-side move yet)`，紧跟 `meta-server: metadata backend treedb — one tree per view in a treedb server (a comma-list --meta-store places new trees on the least-loaded writable instance, existing ones resolve by engine listing); <base> holds definitions and keys only`； ③ 建树落进引擎：治理口回显 `+ created BASE view 'tbhome' in treedb on instance 'primary' at 127.0.0.1:60751 (via 127.0.0.1:36355)`，`<meta-dir>/treedb_instances.conf` 里出现 `primary = 10.0.0.5:50200`（头注释写明这行由网页控制台 Storage 页维护、其余行只是台账），而 `<meta-dir>/meta/` 下**没有**按视图铺开的 `<视图>.db`，只有 `_control/api_keys.db` 与 `_control/web_accounts.db`； ④ `view list` 逐行点名后端：`base view 'tbhome' -> tree inside the treedb engine (read-write; deletes free a shared object only when no view holds it)`、`fork 'lab' of base 'tbhome' (independent tree: structure writable, content refused EROFS; deletes touch only this view)`； ⑤ 挂载判据与 1.2 完全同一条（`+ mounted view 'tbhome' at …` 加上 `grovefs FUSE caps granted:` 那行），写进去的字节进 data-server 的 `blocks/`；而 `ls /data/treedb` 只有 `.lock` 与 `treedb.wal`——树在引擎内部，不按视图铺文件。

> **四件事先知道**：① **治理面只能过服务端**——离线 `view`／`refs`／`du` 带 treedb URI 会点名拒（`grovefs mcp` 例外：`--features treedb` 构建下直接吃这串 URI，定义留本地、树问引擎，见 `docs/mcp_treedb.md`）（``error: grovefs view does not drive --meta-store treedb://…: only `grovefs meta-server --meta-store treedb://host:port` (an EXPERIMENTAL `--features treedb` build) serves that engine, so manage its views through it (`--meta-server <host:port>`)``），`du` 也在这一列——量字节的命令答错比不答更坏，它拿到的同样是这句点名拒绝；`gc` 没有 `--meta-store` 这个 flag，它的后端来自 `GROVEFS_META_STORE`，指成 treedb 拿到同一句点名拒绝。② **HA 与服务端搬迁都不成立**——`--meta-store treedb://` 与 `--role standby / --peer / --witness` 互斥，同时给启动即失败（`… cannot be combined with --role standby / --peer / --witness: GroveFS-native HA snapshot shipping is SQLite-only`）；`view move` 与 `--pg-instance` 属 PG，这一档只有「新树落最闲实例」的落位，没有放置表。③ **备份要拷两样**——引擎目录（`treedb snapshot`，或 `treedb-backup --primary 127.0.0.1:50200 --out /backup/tb`）加上整个 `--meta-dir`（定义、apikey、网页账号、审计都在里面），只拷一边都恢复不回来；`view export`／`view import` 在这一档被拒：``error: view export/import is not implemented for a treedb store — treedb snapshots its own directory (`treedb snapshot`), which is the durable dump of these trees``。④ **锁不服务**——服务端 `lock_op` 直接回 `EPERM`（`treedb locks are per-inode, not per byte-range; POSIX record locks are not served here`），实跑在挂载点上 `flock` 与 `fcntl` 记录锁都落成 `EIO`；依赖文件锁的负载请选 SQLite／PG 两档。systemd unit 与 `LimitNOFILE` 沿用 2.2.5 的形状（treedb-server 自己也起一条，端口一并进 1.0 的防火墙白名单）。逐档落点路径见 [docs.md §6.9](docs.md#69-按后端完整实操路径（sqlite--pg--treedb-各自从头照做到验收）) 与 [§8.3](docs.md#83-其他视图形态：派生--别名--fork--graft)，落位判据见 `docs/adr/0004-treedb-load-aware-placement.md`，寻址身份见 `docs/adr/0003-treedb-address-identity.md`。

> **这一档能挂上 fork，语义与另两档同一条**：`view fork` 之后（`forked view 'lab' from base 'tbhome': 1 entries, 1 shared object`）`mount --view lab` 照常挂上，看得见 fork 那一刻的条目；往里写内容回 `EROFS`，`mkdir`／`rm` 放行，删掉名字后基视图里那份仍在、`blocks/` 里的对象计数不变（共享字节的释放由引擎的跨视图账本判定）。被拒的只有 `view graft`——它从一个**本地 SQLite 视图**抄名字：`error: no source tree <meta-dir>/meta/tbhome/tbhome.db — a graft copies names out of a LOCAL SQLite view`。

### 1.4 存量存储根升级：v1 扁平 → 一树一目录（本版报 v3）

本版 GroveFS 报的元数据布局是 **v3**：在 v2 的「每棵物理视图树自成一个目录 `meta/<视图名>/<视图名>.db`、控制面集中到 `meta/_control/`」之上，加了一层**家族归属摆放**——基视图**新建**的 fork/派生/别名默认落进基视图自己的目录（`nested`；`flat` 才集中到 `meta/views/*.layout`）。**本节要把老的 v1 扁平形态迁到的，是这层摆放底下的每树一目录形态**：`migrate` 只重组已有的扁平树，不移动任何已是家族成员的文件（详见 §13.1）。**目录名就是类型**，`ls meta/` 列出的就是树（1.1 的存储根图就是这个形态）。老的 **v1 扁平**形态（`meta/` 下平铺 `team.db`/`refs.db`）**没有命令读它**：换新二进制后，任何要读视图树的命令都会拒绝并指名迁移动词。

**为什么不做双读过渡**：v1 在 v2 的枚举器下看着像个空店——账本会把持有者记成零，`gc --apply` 于是回收全店字节。所以只有一条路：先迁，再起服务。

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

> **为什么「10 个文件」只搬了 4 个**：`-wal`/`-shm` 是每个 `.db` 的旁挂文件，迁移时先对该 `.db` 做一次 checkpoint，WAL 里的内容被折进主库、旁挂文件随之消失——它们的内容已经随主库一起搬走了，所以不必再单独搬。只有主 `.db` 缺失才是硬错误（那时报 `No such file or directory` 并中止）。

**迁移不管账本、也不管别人的副本**：跨视图账本只记内容 key、不记路径，所以搬完不用重写；但**持有同一份 `meta/` 的每台机器都要各自迁一遍**——HA 备机，以及靠手工同步定义文件的那台机（v3 `nested` 下定义散在各基视图目录，得同步整个 `meta/`；见 1.3 的形态差异表与 2.3 的巡检段）。PG 后端没有本地文件，这一步不适用。

### 1.5 多 meta-server 分片（三套部署之上的正交变体）

**示例环境**：在 1.3 的四台机器上加一台。 · **db1**（10.0.0.9）——同一台 PostgreSQL：`grovefs_control` 里除了视图定义、key、账号、审计，还多出一张 `meta_placement`（哪个视图由哪台 meta-server 服务）； · **node1a**（10.0.0.5）/ **node1b**（10.0.0.6）——**两个** meta-server 进程，各持一部分视图树（这里各自 `--meta-dir` 下的 SQLite 树，也可指同一个 PG / treedb 后端）；两台都进 manager 的 `--meta` 列表； · **node2**（10.0.0.7）——客户机，挂载命令**不带任何分片参数**； · 内容盘仍是 data-server，与分片无关。 本页的三套部署（1.1–1.3）描述的是「元数据存在哪种后端」；**分片回答的是「几个 meta-server 进程来服务」**，所以它是叠在任意一套上的变体，不是第四套。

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

#### 部署步骤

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

> **两个必须记住的对应关系**：① **治理口 ≠ 挂载口**——环里存的是 `--listen` 的地址（客户端要被指引去的地方），治理命令用的是 `--control-listen` 那个端口；被拒时提示指向「该实例自己的 `--control-listen`」，别把横幅上的挂载端口抄进 `--control-server`。② **分片 ≠ 高可用**——本节的多个进程各服务**不同**的视图，一个视图始终只有一个服务者；要一台挂了另一台顶上，那是 1.2 的 `--role/--peer/--witness`，两者可以叠成一个环条目 `m1=主+备`。

> **验收清单（逐条打勾）**：① 两台横幅都有 `control plane is PostgreSQL` 与 `sharded across 2 meta-servers`，且 `this instance is 'm1'/'m2'` 各不相同；② 环文本一致时两边 `view list` 都能看到全部视图定义，而每棵树的落点写的是本地文件（`own tree meta/va/va.db`）——控制面在 PG、树在本地，这一行必须说的是树；③ `psql -d grovefs -c "SELECT * FROM grovefs_control.meta_placement"` 每个 base 视图一行，`meta` 列是环里的名字；④ 在**非 home** 那台上 `view create` 同名视图被拒、`view rm --base` 同样被拒，两条拒因都进审计（`apikey calls` 可见）；⑤ 客户端从任意一台入口都能挂到**任何**视图（跨机时多一次重定向握手，实测 loopback 上自家 4.86/5.92/4.86 ms、需指引 8.17/8.86/7.71 ms，只在挂载建立时付一次）；⑥ `move --to-meta` 之后旧实例在下一轮清扫内放手（实测 4.800/4.785/4.794 s；那个窗口由 `--shard-sweep-secs` 定，默认 5，配 `1` 实测 0.783/0.810/0.799 s，配 `0` 启动拒绝），**已建立的挂载不 remount** 也能继续用，且 `ls` 同时看得见搬之前与搬之后建的目录（实测跟上一跳 60.8–63.5 ms）；⑦ 关掉控制面 PG：新的挂载建立被拒并点名原因，已建立的挂载继续服务，重启 PG 后一切恢复；⑧ `grovefs stats` 的四枚分片计数器 `shard mounts redirected` / `shard management verbs refused` / `shard placement read/write errors` / `shard engines dropped by the placement sweep` 随上述动作增长（后一枚在 meta-server 进程里看不到，因为遥测注册表只在挂载 `--stats` 时打开；清扫那一侧的真抓手是 `store.info` 的 `evictedTotal`/`lastEvictedAt` 与驱逐时打印的、点名视图和目标实例的那一行），本机不服务别人视图时 `residentEngines` 不变；⑥ 的跟跳同样覆盖挂载的失效事件流（它是第三条 `M_OPEN`，跟一跳也计 `shard mounts redirected`），订阅重连另计 `invalidation stream reconnects` 并在挂载日志里点名拒因——它涨而 `remote reconnects` 不涨，就是「op 正常、内核缓存已失效」的那个形状。⑨ 两个人在同一秒对同一视图敲 `view move`（或一份 runbook 与一个人）：表里仍只有一行，`(meta, store)` 来自同一个进程，没被点名那台的 `residentEngines` 随下一轮清扫归零；⑩ `psql` 把某行的 `store` 改成这台进程不服务的后端，三个入口的挂载全部被拒并点名那个后端，表不被改写，改回即恢复（后端指纹记的是去掉 credential 的数据库串，所以同一个 `--meta-store` 只换 `--meta-dir` 不会撞上这一条；表里若还留着 `postgres registry <path>` 这一形状，按那本书里的库放行，并在被挂载真服务到时当场折成新写法，见 `docs/adr/0008-store-fingerprint-databases.md`）；⑪ 把任一治理回包 `2>&1 | cat -A` 读回来必须是**一行**——管道里没有第二次折行，句中换行加一串缩进列会照抄进日志与文档示例（ADR §7 的形状约束与三处守卫（第三条起二进制读 stderr））。机制与故障域推导见 `docs/adr/0006-view-sharding.md`。

第一部分完[进入第二部分 ↓](#第二部分-·-命令演示（按功能划分）)

## 第二部分 · 命令演示（按功能划分）

三套部署各演示一遍。同一功能在不同部署下的差异只有**寻址旋钮**：节点侧动词（`view`/`import`/`gc`/`apikey`/`du`）在本机与存储机上用 `--meta-dir`（PG 档换 `--meta-store`）；**挂载永远只指 manager**（`--manager` + `--roster-key-file`），两个坐标由它签发的 roster 解析——手敲 `--meta-server`/`--data-servers` 已从 `mount` 移除。本机档不过是把 manager 与两个服务地址都写成 `127.0.0.1`。每节都给出可照抄的命令与预期输出。

### 2.1 本机最小集群 · 命令演示

场景沿用 1.1：一台 devbox，存储根 `/data/gfs`，两个服务听 `127.0.0.1:50110`（元数据）与 `127.0.0.1:50100`（数据）。演示团队视图 `team` 与个人视图 `alice`。

#### 2.1.1 建基视图

基视图是真正存数据的物理树，建树只有一条显式入口：`view --meta-dir D create --view V`（顶层 `import` 顺带建，见 2.2.2）。最常见的误解是「往挂载点里写文件 = 建视图」——**不是**：写入只是往已存在的树里加节点，名字不存在时 meta-server 直接**拒绝这次挂载**，从不自动建空树。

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

#### 2.1.2 挂载与读写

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

坐标不再由挂载命令携带：给 `mount` 递 `--meta-server`/`--data-servers` 已是未知参数（clap 直接报错退出）；而漏给引导（缺 `--manager` 或 `--roster-key-file`）挂载立刻以 `error: a mount resolves its cluster coordinates from the deployment's manager: there is no longer a way to name a metadata or data service by hand. …` 退出 1——不猜地址，也不退回「直连本地目录」。注意 `--home` 从挂载命令里消失了：它是节点侧动词与两个服务的存储根，挂载从不读它，本机档也一样（挂载点目录里除了 FUSE 什么都不落）。

为什么是**删除**而不是「降级为仅测试用途」，以及移除后剩下的遗留（引擎批接口暂无生产调用者），见 `docs/adr/0002-no-local-mount.md`。

后台挂载的输出追加进日志文件（默认 `$TMPDIR/grovefs-mount-<挂载点>.log`）；systemd/调试场景用 `--foreground` 保持终端附着，Ctrl-C 即卸载。

#### 2.1.3 四种视图的创建与演示（派生 / 别名 / fork / graft）

除基视图外还有三种治理形态，加上 fork 的「选择性接枝」 graft，覆盖绝大多数分发需求。一张表先看懂：

|  | 基视图 | 派生视图 | 纯别名 | fork |
| --- | --- | --- | --- | --- |
| **本质** | 真实物理树 | 基树 + 规则（不建树） | 名字 → 真实视图（不建树） | 独立物理树（目录项从基树复制） |
| **创建命令** | `view --meta-dir D create --view V` | `view define --name lens_D --base B --rules F` | `view alias --name bias_A --real R` | `view fork --name F --base B` |
| **目录可改** | 能 | 不能（只读） | 能 | 能 |
| **内容可写** | 能 | 不能（EROFS） | 能 | 不能（EROFS） |
| **落盘**（nested 默认） | `meta/V/V.db` | `meta/B/lens_D.layout` | `meta/R/bias_A.layout`（仅一行） | `meta/B/F/F.db` + `meta/B/F.layout` |
| **典型用途** | 真正存数据 | 团队共享一份只读形状 | 隐藏存储真名 / 换公开名 | 在基数据上做可整理的独立分支 |

**① 派生视图（只读透镜）**：规则文件是纯文本，四个动词 `only / hide / map / link`。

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

**② 纯别名（公开名，全树可写）**：挂别名 = 挂真实视图；别名存在期间，真实名 `team` 从此不可直挂（meta-server 拒）。定义可以在基视图正挂着的时候下，不用先卸载。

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

**③ fork（独立树：结构可写、内容只读、字节零复制）**：目录项复制一份，字节经跨视图账本共享；在 fork 里删名字只摘自己的，基树分毫不动。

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

**④ graft（把基视图的选中条目接进 fork 的任意目录并逐条改名）**：先 `fork --empty` 只建空树，再用计划文件（纯文本，`源路径⇥目标名`，目标名可省略）按需装入子集——字节依旧零复制。

```bash
$G view --meta-dir /data/gfs fork --name picks --base team --empty     # 只建根、不复制目录项
# forked view 'picks' from base 'team' as an EMPTY tree: root only, nothing copied
printf 'docs/2026/report.txt\t季度报告.txt\ndocs/note.md\n' > plan.tsv
$G view --meta-dir /data/gfs graft --name picks --src team --map plan.tsv
# grafted 3 entries (1 directory) from 'team' into 'picks' at /: 2 shared object(s), 0 skipped
# note: bytes were not copied — every grafted name holds the same object as its source; the object is freed only when no view names it anymore
# report.txt 接进根目录并改名为 季度报告.txt；note.md 原名接入；可加 --dest DIR 指定落点、--skip-existing 跳过同名
```

> 验收：`$G view --meta-dir /data/gfs list` 一次列出全部形态——派生（base + 规则计数）、别名（→ 真实视图）、fork（→ 基视图）与未定义的裸基视图（逐字输出见 2.1.6）；**v3 `nested` 默认下这些家族成员都嵌在基视图目录里**——`ls /data/gfs/meta/team/` 见四份纯文本 `.layout`（`lens_docsonly.layout`、`lab.layout`、`picks.layout`、`bias_pub2.layout`——别名轮换掉的名字不留残档）加 `lab/lab.db`、`picks/picks.db` 两棵 fork 树，而 `meta/views/` 为空（改成 `flat` 才会把定义集中到那里）。

#### 2.1.4 授权边界（四进程同机）

准入由**服务端**把关，不再是「挂载点权限就是全部」：`mount` 得先过 meta-server 与 data-server 两道门。同机起步常什么门都不开——这时任何能连上 `127.0.0.1:50110` / `127.0.0.1:50100` 的本地进程都能挂上任何视图，所以最小自觉是把 `--listen` 绑在回环地址上。OS 层还有一层：

```bash
chmod 750 /mnt/team                     # 用目录权限控制谁能进挂载点
sudo -u alice ls /mnt/team              # 以另一 OS 用户验证
```

> 需要**逐调用方可撤销凭据、视图绑定、服务端强制只读、调用审计**时，本机档一条命令就能开：token（1.2）+ `--require-api-key`（2.2.3），把那里的 `10.0.0.5` 换成 `127.0.0.1` 即可。这些能力从来不是「分布式档独有」，而是「服务端开没开门」——本机的门与集群的门是同一扇门。

#### 2.1.5 配置文件：把引导也写进文件

每个旋钮的取值优先级恒为：**命令行参数 > 环境变量 > 配置文件 > 内置默认值**。grovefs 启动时自动加载一个 `KEY=VALUE` 配置文件填入尚未设置的变量：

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

注意：`--view`/`-m` 刻意不被收录——每次挂载都不同，写进默认值是错的。文件里有口令就 `chmod 600`。挂载的坐标只从 `GROVEFS_MANAGER` + `GROVEFS_ROSTER_KEY_FILE`（必要时配 `GROVEFS_DEPLOYMENT`）解析；`GROVEFS_META_SERVER`/`GROVEFS_DATA_SERVERS` 如今只被节点侧审计动词（`du`/`gc`）读取，**不再驱动 mount**。`GROVEFS_HOME` 只喂节点侧动词与两个服务（`--home` 的回退链是 `--home` → `$GROVEFS_HOME` → `~/.grovefs`），写进文件也**不会**让挂载多出一种「本地形态」——挂载根本不看它。切多套环境用逐次 `GROVEFS_CONFIG=~/gfs-B.conf $G …`（每套一份文件），不要常驻 export——已导出的同名变量会静默压过配置文件。

#### 2.1.6 清点、用量与删除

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

2.1 本机最小集群演示完[继续 2.2：SQLite 分布式演示 ↓](#22-sqlite-分布式-·-命令演示)

### 2.2 SQLite 分布式 · 命令演示

场景沿用 1.2：node1（10.0.0.5，存储中心，4×8TB 数据盘挂 /data/cluster）+ node2/node3 客户机。演示视图 `team` 与 `alice`。

#### 2.2.1 起服务：先验后常驻

两个服务都是前台阻塞式进程，`SIGTERM` 即干净退出，systemd `Type=simple` 直接托管。第一次先用手工命令验证连通性，再交给 systemd：

```bash
# node1 手工验证（两个窗口）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK"
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token "$TOK"
# 成功标志：各自打印一行 listening …；ss -lntp 里看到 50100/50110
```

验证通过后写 systemd 常驻。先建一份 root-only 的 env 文件（token 不进命令行，避免 `ps` 泄露），两个服务共用：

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

接引导时两个 server 的 `ExecStart` 各补：`--member-id N --register-with <mgr>:50055 --advertise-addr <本机对外 IP:端口> --join-key-file /etc/grovefs/join.key --deployment prod`（连不上 manager 照常服务，退避重试）。

```bash
sudo systemctl daemon-reload && sudo systemctl enable --now grove-data-server grove-meta-server
systemctl status grove-data-server grove-meta-server --no-pager | grep Active   # 两个 active (running)
ss -lntp | grep -E '50100|50110'                                                # 两个端口在听
```

防火墙只对内网网段开两个端口（ufw：`sudo ufw allow from 10.0.0.0/24 to any port 50100:50110 proto tcp`）；若跑挂载引导（§1.2），再多开 50055，让节点与要挂载的客户机都达它——meta/data 面本身不依赖它。

#### 2.2.2 建基视图（含存量数据零拷贝导入）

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

import 的要点：对象就是源文件的硬链接（零额外字节、双向实时可见，跨设备自动退化为流式拷贝并如实计数）；重跑即增量；GC 只摘链接、源文件永不因视图操作被删。客户机靠 TTL（≤2s）自动收敛看到新树。

#### 2.2.3 授权：token + 逐调用方 API key

**token** 是集群准入的共享口令（1.2 已配）；但它是共享密钥——审计上分不出谁挂的，踢一个人只能轮换断全部。需要**逐调用方凭据**时启用 API key 体系：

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

开服务端门（**两道都要开**，且 **fail-closed**——先铸好 key 再上 flag，否则谁都进不来）：meta-server 加 `--require-api-key`；data-server 加 `--require-api-key --meta-dir /data/cluster`（读同一份 key 注册表）。客户端把 token 换成 key：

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

systemd 客户端的对应改法见 2.2.5；systemd 挂载单元被撤销 key 的行为：挂载打印拒因后**干净自卸载**（退出码 0，`Restart=on-failure` 不会重拉——这是有意的收手不是崩溃）。

#### 2.2.3· 数据面准入绑定：Data-Access Capability（防 rogue meta-server）

token 与 API key 都是**入口门**，认证“调用方能不能进门”，但不绑定“meta 面与 data 面是同一个可信服务端”。`data-server` 是扁平 KV、只认共享 token，于是握合法 token 的攻击者可自建**恶意 `meta-server`**、却把客户端指向**诚实的 `data-server`**，驱动其读写本不该碰的内容字节。闭合办法：给两服务配同一把共享 HMAC 密钥 `K`，客户端**无需配置**。

```bash
# 生成一把共享密钥（与 token 独立）
K=$(openssl rand -hex 32)
# node1：两服务同值 K（可写进同一份 root-only env）
$G meta-server --meta-dir /data/cluster --listen 0.0.0.0:50110 --token "$TOK" --data-access-key "$K"   # --data-access-ttl 0=永不过期（默认）
$G data-server --listen 0.0.0.0:50100 --data-dir /data/cluster --token "$TOK" --data-access-key "$K"
# 客户端照常挂，无任何新参数——能力在 M_OPEN/OP_OPEN 两次握手间自动流转
$G mount --view team -m /mnt/team --manager 10.0.0.5:50055 --deployment prod --roster-key-file /etc/grovefs/roster.key --token "$TOK"
```

**效果**：真 meta 在每次 `M_OPEN` 用 K 签一枚能力交给客户端，客户端在数据面 `OP_OPEN` 回放，开了 `--data-access-key` 的 data-server 用同一个 K 校验；rogue meta 没 K 签不出合法能力，其挂载即便持正确 token 也被拒（`EACCES`）。**opt-in，不开则帧里无能力字段**。**诚实边界**：它是“经真 meta 准入的证明”（通道绑定），**不是 per-view ACL**——能力不编码视图，“某调用方只能碰某棵视图”仍靠上面的 `--view` 绑定 key。详见 USAGE §6.1.1。

#### 2.2.4 四种视图（服务端集中定义）

与 2.1.3 同一套命令，只是寻址换成 `--meta-dir /data/cluster`（在存储机上执行）；区别在分发面：定义存在**服务端**，客户机只需 `mount --view <名>`，不带任何本地规则文件。改定义热生效（≤2s，已挂载连接自动换形）。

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

SQLite 档 `view` 操作的是服务端本地文件，所以要在 meta-server 所在机器执行；HA 部署下整个 `meta/`（v3 `nested`：各基视图目录下的 `.layout` 与 fork 子目录，加 `meta/_control/`）要手工同步到备机（PG 档无此负担，定义在共享库里——见 2.3.5）。

**不想登存储机也能定制形状**：给 `meta-server` 加 `--control-listen HOST:PORT`，治理命令就把 `--meta-dir` 换成 `--control-server` + 一把**账号密钥**，真实读写由那个持有存储的进程代做——管理机上既没有数据库 URI，也不必能访问 `--meta-dir`。这条路上跑的是与网页管理台同一批服务端 op：`def.put`（建/改透镜与别名）、`fork.create`、`fork.graft`、`view.create`，规则文件与接枝计划都在管理机上读成文本随请求发出，守卫仍在服务端判一次。每次调用以 `method=control` 落控制面审计表（PG 档 `grovefs_control.mcp_calls`，SQLite 档 `meta/_control/api_keys.db`），`apikey calls` 逐条数得出来。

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

> **哪些动词故意留在这条路之外**：网页管理台的路由白名单是 `src/web.rs::ALLOWED_OPS`，逐条列在里面、条数随版本涨，**不抄进散文**；`gc.scan`、`gc.apply`、`refs.rebuild`、`view.rm_base`、`fork.graft` 五个不过网关——它们的 dry-run 报告与逐步确认是调用本身的一部分，要跑就回到 §2.2.6 / §2.3.7 的 CLI。治理口上这一批 op 全可用（`fork.graft` 也在），只是它只认 admin 账号密钥、没有匿名模式。

#### 2.2.5 配置文件：客户机挂载瘦身 + 挂载也交给 systemd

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

常驻挂载用模板单元（一个视图一个实例，`%i` = 视图名，挂载点固定 `/mnt/%i`；`--foreground` 保持附着，`systemctl stop` 自动 fusermount 干净卸载）：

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

两个注意：systemd 默认以 root 起挂载，上报 uid=0（可用 `--run-as-uid N` 指定属主槽位，仅进锁仲裁与审计）；其他用户要访问挂载点加 `--o allow_other` 并开 `/etc/fuse.conf` 的 `user_allow_other`。key 铸好后写进同一份 root-only env（密钥不进 `ps` 可见的 unit 文本）。

#### 2.2.6 运维与验收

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

> 八步验收全过（服务存活且监听、挂载带 grovefs 标签、跨机实时可见、锁跨机生效、字节在中心、数据服务重启自愈、卸载无残留、未知视图名拒挂且不建树）即认为部署合格。

2.2 SQLite 分布式演示完[继续 2.3：PG 分布式演示 ↓](#23-postgresql-分布式-·-命令演示)

### 2.3 PostgreSQL 分布式 · 命令演示

场景沿用 1.3：db1（10.0.0.9，PG16，max_connections=200）+ node1（10.0.0.5，存储机）+ node2/node3 客户机。客户机命令与 2.2 一字不差，本节只演示服务端差异与 PG 特有能力。

#### 2.3.1 准备 PG（db1 上一次性）

```bash
sudo -u postgres psql -c "CREATE ROLE grove LOGIN PASSWORD '换成强口令';"
sudo -u postgres createdb grovefs
sudo -u postgres psql -d grovefs -c "GRANT CREATE,CONNECT ON DATABASE grovefs TO grove;"
# 只需 CREATE（建 schema/表）+ CONNECT：不需要 SUPERUSER，不需要预建任何表
# 第一棵树是在首个 view create 时开出的；pg_hba.conf 放行 node1 的网段即可
```

#### 2.3.2 起服务：连接串不落 argv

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

`GROVEFS_META_STORE` 有双重身份：既是 systemd `${VAR}` 展开的来源，也是 GroveFS 自己的 `--meta-store` env 回退（`view`/`apikey`/`mcp`/`meta-server`/`data-server`/`du` 未给 flag 时读它）——显式展开与省略参数取到同一份值。PG 下 meta-server 不需要 `--meta-dir`：权威树与控制面都在库里，服务端本地不落权威数据。

#### 2.3.3 建基视图：一视图一个 schema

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

> 两条硬规则：① 在 PG 后端上跑不带 `--meta-store` 的 `view create` 只会在本地造一个用不到的 `<view>.db`——治理命令必须带同一 `--meta-store`；② 视图名超过 **25 字节**会被拒（PG 标识符 63 字符上限，hex 编码翻倍；中文约 8 个字）。

#### 2.3.4 授权：同一套 API key，落点在 PG 控制面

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

PG 档的优势：带同一 `--meta-store` 可从**任意可达节点**治理（key/定义/审计都在共享库里），无本地文件要同步到备机；治理凭据可用 `--for admin --owner` 铸账号密钥，配 `meta-server --control-listen` 从管理机远程治理（不发数据库密码）。

#### 2.3.5 四种视图：定义进 grovefs_control，其余语义不变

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

PG 档与 SQLite 档在视图家族上的分别只有一条：就地扫本机 `blocks/` 的离线 `gc` 在 PG 档**拒绝**，改走 2.3.7 的治理面形态。顶层 `grovefs import`（目录零拷贝登记）两档都可用——PG 下节点写进该视图的 schema、字节仍硬链进执行机的 `--data-dir/blocks/`，所以它跑在持数据根的 node1 上而不是客户机上；字节不在本机时才改走挂载点灌入（挂上视图后直接 `cp/rsync`）。treedb 档的树在引擎里、定义在本地：`define`/`alias`/`fork` 的形状不变（fork 的新树由引擎侧复制），`graft` 则在该档被拒——它按本地 SQLite 找源树，命令形状相同而能力面逐动词不同（见 docs.md §14.9.2）。

#### 2.3.6 多实例扩容与视图搬家（连接数封顶时）

每个活跃视图占 PG 档 12 条连接（8 写 + 4 读，`--engine-idle-secs 300` 默认回收空闲视图的连接，容量按「最近活跃视图数」计）。除此之外每进程只占一把控制面池：一个 `meta-server` 对控制库常驻 **1** 条连接（视图定义 / 密钥 / 网页账号三家共用），分片放置按需另开至多 2 条（仅在真有挂载时）。当活跃集仍要封顶 `max_connections` 时，扩容答案是**多实例注册表 + 视图放置**：把不同视图放到不同 PG 实例（一个视图的树永远只落在一个实例上），容量随实例数线性增长。示例：加入 **db2**（10.0.0.11，同规格 PG，max_connections=200），把热点视图 team1 挪过去。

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

要点与守卫：`--keep-source` 把源留作回滚点（反向 move 幂等复用副本，只切一次行）；视图挂载中拒绝搬家（先卸载）；alias/derived 拒绝（它们不拥有树）；**同库 fork 可以搬但基视图不跟随**——搬完的 fork 与基视图分属两实例，后续这对的 `graft` 会被跨实例拒绝，搬家前想清楚；**跨库 fork（`view fork --pg-instance`）本身不可搬**——树挪走账本就断（持有记在基视图所在实例），它的基视图也被依赖挡住（持有会留在不再被删除路径咨询的实例上）。新 fork 想直接落 db2：`view fork --name F --base alice --pg-instance team1`（树与基视图分家，此后 unlink/rename/link 的记账全部回基视图所在实例的账本）。语义不变量：`view list` 跨实例合并、`refs rebuild` 逐实例重算后求和（跨库 fork 只计入账本所在实例）、`gc` 跨实例并集扫描。给集合加机器不影响已放置视图的落点（放置行说了算）。部署内每台 meta-server 与 CLI 要用同一构建并认识放置表的 `ledger_instance` 列——不认识该列的成员会把这棵 fork 的持有记进分片自己的账本，删除路径据此判 freed；缩容/回滚前先删跨库 fork 再 `refs rebuild`。放置行只存实例名：改注册表里的名字前先处理引用（`ledger_home` 找不到名字时硬报错，不静默退化）。跨库 fork 的账本记账按视图池化连接（最多 4 条空闲会话，`pg_stat_activity` 里以 `application_name='grovefs-ledger'` 可见）：逐 blob 记账复用同一条会话；服务端重启/掐断的空闲会话在下一次记账时换新，释放不重试——回复丢失时宁可让持有暂留（`refs rebuild` 可清），不冒误放仍被引用字节的风险。

#### 2.3.7 运维与巡检（用 psql，不要用 sqlite3）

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

> 验收：第一个挂载建立后 `\dn` 多出 `grovefs_v_<hex>`；`ls /data/cluster/meta` 里**没有** `team.db`（权威树在 PG，不在文件里）；客户机读写与 2.2 的验收逐字相同。

### 2.4 网页管理台 · 账号、基视图授权与反代 TLS

**示例环境**：沿用 2.2 的 SQLite 部署（node1 = 10.0.0.5 持盘，data `50100` / meta `50110`），给治理面留一个端口 `50130`；管理台网关与 nginx 同在 node1，网关只听 `127.0.0.1:8787`；运维从自己的工作站经 HTTPS 进入。**PG 档（2.3）一字不差照抄**——账号与授权只是换地方存（控制库里的表，而不是 SQLite 档的 `meta/_control/web_accounts.db`；treedb 档与 SQLite 档同路），命令形状与页面能力完全相同。

管理台是一个**独立子命令** `grovefs web`，而不是 meta-server 多开的一个网页入口：它是治理口前面的 HTTP 网关，自己不存账号、不存视图、不存审计，所以也不新增一套权限判定——“这个账号能碰哪棵树”仍然只在服务端一处。登录不产生能力，只**限制并归属**能力：一个会话只能以一个账号行动，每次调用以 `account@ip` 落审计。

#### 2.4.1 一次性配置（node1，root）

第一个管理员**只能由持有存储的进程放置**：两面 flag 挂在 `meta-server` 上，且只在账号表为空时生效，所以 unit 文件反复读同一个 flag 的重启是幂等的，而换一个 `--admin-user` 会拒绝启动而不是悄悄多一个管理员。口令只有 `--admin-password-file`，没有 `--admin-password`（argv 对本机所有进程可见、会进 shell history；策略：至少 10 个字符，且不得等于账号名）。账号表住在持有存储的那一侧，三档各自的位置与定义、密钥同构：SQLite 与 treedb 档是 `<meta-dir>/meta/_control/web_accounts.db`（账号与授权是同一库里的两张表），PG 档是 `grovefs_control.web_accounts` / `web_grants` 两张表。播种完成后，建普通账号与划基视图授权都转给管理员（页面 **Accounts** 页或下面的 `web account create` / `grant add`），两面安装期 flag 不再参与。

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

#### 2.4.2 第三个服务与反代 TLS

网关只说**明文 HTTP**，所以默认绑 loopback；绑可路由地址会直接拒绝启动。TLS 终止交给前置反代，并给网关加 `--use-x-forwarded-for`，否则登录限速与审计里的 IP 全是反代自己的。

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

#### 2.4.3 建号、划基视图、撤权（headless与页面同效）

建号只给人一个身份，`grant add` 才是划地方；授权的对象是**基视图**——此后这棵树下新长出的 fork、改的别名、加的透镜与绑到这些名字上的密钥全部自动在范围内，不必逐名追加。下面的命令在持盘主机跑；给了 `--control-server` + `--api-key-file` 就任意机器可跑（§2.2.3）。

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

**审计台账的保留期是部署要自己决定的那件事**：控制台每一点、每个治理调用、每次挂载握手都在控制面库里落一行（PG 档 `grovefs_control.mcp_calls`，SQLite 档 `meta/_control/api_keys.db`），而开着控制口的服务端**默认带 90d 窗口**（把 `--audit-retention never` 说出口才是全部保留）。两条路：给 `meta-server` 追加 `--audit-retention 365d`（必须与 `--control-listen` 同时给；后台按窗口 1/24（5min..1h）扫、开机先扫一刀再睡），或把它当成例行巡检——先 `$G apikey --control-server 127.0.0.1:50130 --api-key "$(cat /etc/grovefs/control.key)" purge --before 365d --dry-run` 数一下会掉多少行，确认后再去掉 `--dry-run`。控制台**审计页**带一块保留窗口面板：超管能在页面上直接改保留期（`audit.retention.set`，免重启）并一键立即清理（先 `--dry-run` 预览再执行）——两个动词都是 SUPERUSER 门，被这张表记录的普通账号看不到这些控件，能修剪履历的仍只限部署最高权限；表现在多大，面板顶部那句话会直接讲出来。

> **四件容易做错的事**：① **降级或删除唯一在职的 admin 会被拒**——先建第二个 admin 并验证能登进去再动第一个；② `account passwd` 不踢掉已开的会话（那是网关的会话表），要立即停人是 `disable`；③ 口令只能从 `--password-file` / `--password-stdin` 进去，两者互斥且不存在 `--password`；④ 页面能点的动词是一份写死的白名单（逐条列在 `src/web.rs::ALLOWED_OPS`，条数不抄进散文），`gc.scan`、`gc.apply`、`refs.rebuild`、`view.rm_base`、`fork.graft` 五个不过路由，留在 CLI——它们的 dry-run 报告与逐步确认是调用的一部分，想跑这些就回到 §2.2.6 / §2.3.7。

> 验收：浏览器打开 `https://gfs-console.internal/` 能看到登录页；拿 `rootops` 登录→总览页把八个部署数排成**每行 4 个、共两行**的统计卡（过期密钥非零时那张转琥珀色），卡下方的「本部署」事实表报出后端+describe 行、元数据根、服务端角色、命名空间（基视图/定义拆开）、凭据（live/expired 拆开）、账号数与活动量；拿 `bob` 登录→视图页只列 `team` 一棵，选中一棵基视图时右侧多出它的**谱系面板**（它的别名/透镜/fork 与逐层向下的子名字），能建 fork、能在密钥页给自己那棵铸一把 `mount` key 并就地改它的备注与有效期，而“Accounts”页只剩“改自己的口令”；故意输错口令五次→第六次回 `429` 带 `retryAfter`；审计页里每一行都带 `account=<人>@<ip>`，并能按时间窗、平面、事件类型、成败与关键字五个维度检索。五页共用**同一套设计系统**（字号阶梯与间距令牌、卡片化面板、抽屉与可折叠详情），文案全部过词典、中/英一键切换；密钥页的 key 列是入库的头尾指纹而非明文，这条取舍写在页面上；把某把 key 的副本读回只在属主（或超级账号）那里成功，跨账号被拒。部署为 PG 多实例注册表时，视图页的「新建基视图」表单给出**目标实例下拉**（清单来自 `store.info` 的 `pgInstances`，默认「自动」点名当前最少负载的实例），单实例或非 PG 档不显示这一行；总览页在 PG 档另列出**实例账本**（每实例放置视图数、控制面标记与哈希路由存量），与非 PG 档改称「本机锚点（--meta-dir）」的锚点行一起，把「树到底住在哪」说成横幅同一句话；端到端断言见 `web` 套件（201 条断言）。

全页完 · [回到第一部分 ↑](#第一部分-·-三套部署方法)

**GroveFS 部署与命令实操演示** · 本文所有命令取自仓库实测语义；更完整的语义边界、性能旋钮与诚实标注见主手册 [docs.md](docs.md) 与 USAGE.md。三套部署共用同一个二进制，构建方法：`cargo build --release`（仅 Rust 工具链，无需 libfuse 开发包）。

