# ADR-0012 · 治理与审计动词的坐标面：哪条口、谁看得见、拒而不代办

| 项 | 内容 |
| --- | --- |
| 状态 | 已实施（2026-11-30） |
| 日期 | 2026-11-30 |
| 前序 | ADR-0006（视图分片：它决定了"谁的树"，本份决定"哪些动词在哪儿问、看得见谁的树"）；ADR-0002（mount 不吃本地坐标）；ADR-0007（命名前缀：lens/fork/alias 的可见名与物理树的分界，是本份"可见范围按物理树计"的前提） |
| 实现 | `src/du.rs`（`gather_via_meta` 的 `M_OPEN` 与 `M_TREE_DUMP` 失败分支消费回包 body：`E_SHARD` 指路、其余透传服务端原话），`src/remote/meta.rs`（`E_SHARD` 提为 `pub const`，审计侧复用同一常量而非抄数值） |
| 验收 | e2e `.build-bin/test_shard_gov.sh`（两实例环 + PostgreSQL 控制面 + 视图跨环，断言见 §7），`run_all.sh` 注册为 `shard_gov` 段；单测随 `--lib` 全量不回归 |

## 1. 决策

**每个动词固定一条通道，坐标旗标跟着通道走；分片部署下，树面审计动词的可见范围是"收到请求的那个实例所服务的树"，越界的请求一律拒绝并指路——绝不代办，也绝不自动跟跳。**

这个系统有四个口，每个动词只认其中之一：

| 口 | 监听 | 消费者 | 坐标旗标 |
| --- | --- | --- | --- |
| 引导口 | manager | `mount` 的坐标唯一来源（ADR-0001/0002） | `--manager` + `--roster-key-file`（env 同名） |
| 数据面口 | meta-server `--listen` | `mount` 的 op、`du --meta-server`（`M_OPEN` + `M_TREE_DUMP`） | `--meta-server`（du 侧；mount 侧已由引导口取代） |
| 控制面口 | meta-server `--control-listen` | `view create/rm/move/stats`、`apikey`、`gc.scan`/`gc.apply`、`refs.rebuild`、审计 | `--control-server` + `--api-key` |
| 离线口 | 无（本地盘 / URI 直开） | `du --meta-dir`/`--meta-store`、本地 `gc`/`refs`、`view export`/`import` | `--meta-dir` / `--meta-store` |

旗标与口的绑定是硬的：`gc --control-server` + `--meta-dir` / `--data-dir` 被点名拒绝（两个口不许混用），`view stats` 没有 `--control-server` 直接拒绝——这些拒绝在各自的 e2e 里已有断言。本份把另一半写死：**分片改变了口的可见范围，而可见范围必须在回包里自证，不能只活在文档里**。

## 2. 分片下每个动词看得见谁

分片（ADR-0006）让"树的住址"与"进程的地址"一一对应：一个视图只有一个 home 实例。于是"打哪个口"直接决定"看得见谁的树"：

| 动词 | 打的口 | 分片下的可见范围 | 越界时的行为 |
| --- | --- | --- | --- |
| `mount` | 数据面口（经理导） | home 实例的树 | `E_SHARD` + home 地址，客户端**跟跳**（可用性硬需求，ADR-0006 §6） |
| `du --meta-server` | 数据面口 | 被点名实例是 home 时：该树全量 | `E_SHARD` + home 地址，**拒绝并指路**（§4） |
| `gc.scan`/`gc.apply`（`--control-server`） | 控制面口 | **本实例**的树（`gc_picture(rt)`）+ 全部被点名 data servers 的字节块 | 不存在"越界"——回包的 `views` 字段就是它扫了谁的树的自证；`note` 文案写明另一台机器上的挂载不可见 |
| `refs rebuild`（`--control-server`） | 控制面口 | **本实例** `rt.store` 的树（共享 PG 后端时即全量，因为树都在同一个库） | 同上——回包点名账本路径 |
| `view create/rm` | 控制面口 | home 实例执行；非 home **拒绝**并给出可粘贴命令（ADR-0006 §6） | — |
| `view stats` | 控制面口 | 控制面定义 + home 实例的会话/驻留（`sessions`/`resident` 是内存态） | — |
| `view export/import` | 离线口 | 操作员点名的那份树文件；与分片无关（SQLite 树的跨机搬家是 export/import 的本职） | — |

`gc`/`refs` 的"本实例性"不是缺口而是契约的另一半：它们读的是**本进程服务的树**（`gc_picture` / `rt.store`），而字节块来自**操作员点名的 data servers**。这个组合恰好是分片部署的正确答案——每个实例把自己的树审干净，data servers 的字节账由"哪个实例认领了哪些 key"切分，不存在第二个实例能替它认领。回包里的 `views` 字段与 `note` 文案（"a mount on another machine is invisible here"）让这个范围**随每一次扫描自报**，读回包的人不需要记住本 ADR。

## 3. 为什么 `du` 打数据面口而不打控制口

`du --meta-server` 走 `M_OPEN` + `M_TREE_DUMP`，与挂载同一扇门。这不是历史偶然，是三条理由：

1. **树字节的通道已经存在**。`M_TREE_DUMP` 是挂载数据面自带的树读取通道，拒绝语义（视图不存在、key 门控、`E_SHARD` 路由门）与挂载完全一致——同一棵树不会因为被 `du` 问就在另一套门控下给出不同答案。控制面 op 没有这条通用通道：`refs.rebuild`/`gc` 的服务端臂读的是**账目投影**（refs 计数、对象清单），不是树本身。
2. **门控只写一处**。把 `du` 搬上控制口意味着新增一条"读任意树字节"的控制面 op，从此每一条树面门控都要在两处保持同步——这正是 ADR-0006 §5 那类"说错话"缺陷的温床。
3. **审计的对象是一棵具体的树，不是集群账目**。`du --view V` 问的是"V 多大"，答案天然属于 V 的 home。

## 4. 为什么 `du` 拒绝并指路，而不是跟跳

`E_SHARD` 的回包 body 是 home 地址。这个 body 在系统里有三种消费方式，本份把它们明确分派：

| 消费者 | 对 `E_SHARD` 的处置 | 理由 |
| --- | --- | --- |
| 挂载工作 socket | 采纳 home，重拨，重放 op（`SHARD_FOLLOW_MAX` 上限） | 挂载必须服务那棵树——跟跳是可用性 |
| 失效事件流订阅 | 同上（第三个 `M_OPEN` 消费者） | 缓存一致性硬需求：不跟跳的订阅会静默烂掉内核缓存 |
| **`du`**（本份新增的消费方式） | **拒绝，错误文本携带 home 地址，指路给操作员** | 审计的坐标契约：**你点名哪里，我数哪里** |

审计动词自动跟跳会让"数了哪儿"变成实现细节：操作员对着实例 A 敲 `du`，字节账实际来自 B——审计工具最不能接受的就是坐标失真。挂载跟跳之后** mounts follow**，`du` 拒绝之后**操作员决定**。指路文本把决定权连同信息一起交回：

```
view 'v2' is served by meta-server at 127.0.0.1:PORT — point --meta-server there
```

这与 ADR-0006 §1 推论 3（"管理动词跨实例只拒绝、不代办"）同源：那条管控制面动词的定义一致性，本份把同一条纪律延伸到树面审计动词的坐标诚实性。

修复前的形状如实记录：`gather_via_meta` 的 `M_OPEN` 失败分支丢弃回包 body，`E_SHARD` 呈现为裸的 `meta-server rejected open: status 11`——服务端的指路信息被客户端扔掉，操作员拿到一个既不说明原因也不给出路的 `PermissionDenied`。`M_TREE_DUMP` 分支同病（树在连接存续期间被 `view move` 搬走时，逐 op 放置门同样回 `E_SHARD`）。两处一并修复：`E_SHARD` 指路，其余非零 status 透传服务端原话（body 非空时）——与挂载侧订阅拒绝"转发服务端的话胜过裸 errno"同一条规则。

## 5. 单地址语义，如实写明

`du --meta-server` 的 value_name 声称 `ADDR[,ADDR]`，实现吃的是**单地址**（`TcpStream::connect` 直接拨）。failover 列表与 `E_SHARD` 自动跟跳同属负空间：本轮的指路是**人的决定**，不是客户端的隐式行为；把列表真的接上（依次拨、被 `E_SHARD` 弹时采纳 home）是"审计跟跳"的另一种写法，本份明确不做。value_name 的列表形状留给"操作员显式给一份 failover 顺序"的未来需求，届时实现必须与文档对齐，而不是相反。

## 6. 负空间（这份决策没有解决的）

- **不做跨实例聚合 `du`**。"集群里每个视图多大"是一个真实需求，但它的正确形状是控制口新 op（按放置表枚举、逐 home 采样、在回包里按实例分组）——一条显式的新决策，而不是 `du` 的隐式行为。在它出现之前，集群字节账 = 对每个实例各跑一次 `du`/`gc.scan`，把 `views` 字段并起来。
- **`gc --apply` 的跨机盲区保留**。另一台机器上的活挂载对执行扫描的实例不可见，回包 `note` 已写明；分片没有改变这一点，也没有新机制去补（那是多实例会话注册表的需求，负空间留给未来）。
- **`refs` 账本每节点一份**（SQLite 树档）。共享 PG 后端档的账本就在那个库里（`rebuild_ledger(uri)` 扫全部 `grovefs_v_*` schema），两档形状不同是树住址不同的直接推论，不做统一。

## 7. 实测

数字取自本轮 e2e `.build-bin/test_shard_gov.sh` 的两连跑（同一环境连续执行，**两次均 pass=17 fail=0**；拓扑：两台 meta-server 在同一主机、显式 `--shard-id m1`/`m2`、共享本机 PostgreSQL 5433 控制面、各自独立的 SQLite 树目录、一台 data-server；视图按时间戳命名，收尾 `view rm --base` 清树清行，放置表不留指向死环的行）：

- **du 的两副面孔**：`du --meta-server <home>` 对 home 视图 exit 0 并报出树条目；同一台实例对 peer 的视图**拒绝**，拒绝文本同时含 home 地址与 `--meta-server` 字样，且**不含**修复前的裸 `status 11` 形状（负对照钉死）；反向同理。
- **body 透传**：对不存在的视图，du 的报错是服务端的原话（`view '…' does not exist on this meta-server (sqlite): no tree and no definition — views are created explicitly…`），不再是裸 errno——修复前这一形状同样丢 body。
- **gc 的本实例性自证**：打给 m1 的 `gc --control-server` 的回包 `views` 恰含 m1 的视图、不含 m2 的；打给 m2 的反之；`note` 文案带着 "another machine" 的盲区声明。
- **refs 的账本路径**：m1 上 rebuild 的回包点名 m1 的账本路径、不含 m2 的。
- **跨实例删除拒绝**：`view rm --base` 对 peer 视图打在 m2 的控制口被拒，拒因点名树所在的 m1；树文件原封不动（拒绝不产生副作用）。
- **修复前的形状**（本轮修复的动机，由代码考古取得而非现场重演）：`gather_via_meta` 的 `recv_response` 把回包 body 丢进 `_`，`E_SHARD` 呈现为裸的 `meta-server rejected open: status 11`（`PermissionDenied`）——服务端精心携带的 home 地址在客户端被扔掉，且同病存在于 `M_TREE_DUMP` 分支。

## 8. 对账与守卫

- e2e 每条断言先证**修复前的形状不存在**：`du` 对非 home 视图的报错必须含 home 地址与 `--meta-server` 字样（指路），且绝不以"树条目为 0"的假账收场——服务端的 peek 只读路由门（ADR-0006 §3 的"refused M_OPEN must leave no row behind"）保证空树永远不会被端出，e2e 用真两实例环把这一点钉在客户端可见的行为上。
- `E_SHARD` 常量提为 `pub const` 供审计侧复用；数值 `11` 不允许在任何客户端代码里第二次出现——引用常量，不抄数值。
- `gc.scan` 回包的 `views` 字段是"本实例性"的自证位：e2e 断言打给 A 的扫描只见 A 的视图、打给 B 的只见 B 的，把 §2 那张表的第三、四行钉在真回包上。
