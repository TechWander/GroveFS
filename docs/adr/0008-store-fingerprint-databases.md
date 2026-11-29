# ADR-0008 · 放置行的后端指纹说的是**数据库**，不是进程的数据目录

| 项 | 内容 |
| --- | --- |
| 状态 | 已实施（2026-11-28，收掉 ADR-0006 §8 的 `TODO(severity=Medium)`，即 `src/remote/meta/shard.rs::store_fingerprint` 上那段注释列出的两条候选里的第一条，并按第二条补了折叠） |
| 日期 | 2026-11-28 |
| 前序 | ADR-0006（`grovefs_control.meta_placement` 的 `(meta, store)` 对，以及「行点名本实例而 `store` 不是本进程服务的后端 ⇒ 拒挂」那条拒绝）。本份只改一件事：**那一列里写的到底是什么**，以及因此「什么算换过 `--meta-store`」的判据 |
| 实现 | `src/remote/meta/shard.rs`（`store_fingerprint` 的 `file:` 分支改调 `pg_store::expand_store_spec`、`LEGACY_STORE_PREFIX`、`book_fingerprint`、`Shard::backend_is`/`is_legacy_stamp`/`names_mine`/`fold_stale_stamp`、`route` 的盖章、`decide` 改用 `backend_is`）、`src/pg_store.rs`（`PgBook`/`expand_store_spec`/`adopt_inline_spec`/`MANAGED_REGISTRY_FILE`，本份只读不改）、`src/remote/meta/server_ext.rs`（`Shard` 构造处 1582、`M_OPEN` 认领块 7219 之后多出的那一次 fold） |
| 验收 | 单测 `remote::meta::shard::tests` **11 条**（新增 `a_registry_fingerprints_as_its_databases_and_not_as_its_path`、`a_pre_convention_row_is_honoured_for_the_databases_it_names`；`shard_follow_tests` 9、`server_ext::shard_report_tests` 7），`--lib` 全量 **349 passed / 0 failed**。e2e `tests/shard_routing.rs::a_moved_meta_dir_keeps_serving_the_rows_it_wrote` **1 passed / 1.32s**，整文件 **13 passed / 0 failed / 22.64s**（`--release --features treedb -- --test-threads=1`，两台 + 一台本机 PostgreSQL 5433）。ADR-0006 里遗留的两处旧读数（§8 那条 `TODO(severity=Medium)`、§9 中「同库两个节点的 `backend` 指纹并不相同」）已随本份就地改写 |

## 1. 决策

1. **`store` 列只说数据库。** `file:` 注册表展开成逐条 `redact_authority` 后的 URI 逗号列表，与同样的库写成内联逗号列表**逐字节相同**；内联照旧；treedb 记地址列表；SQLite 记 `sqlite (local)`。本地路径不再进这一列——注册表读不到时才回落成路径，那是「打不开的书」仅剩的可说信息，且永远不是静默的 `unknown`。
2. **「换过 `--meta-store`」的判据 = 展开后的数据库集合变了。** 旧形状 `postgres registry <path>` 不靠字符串相似度放行：本进程**打开那个路径**、展开、redact，与自己比（§4）。
3. **放行不等于长期共存。** 被 `M_OPEN` 真正服务到的那一行当场折成新形状（§5），表不靠运维清。

## 2. 旧形状为什么是一个 bug，而不是一个风格问题

事实链只有三步，都在仓库里：`MetaServer::serve()` 把一个裸的 `--meta-store postgres://…` **adopt** 进 `<--meta-dir>/instances.conf`（`pg_store.rs:5117`，幂等、已存在即以文件为准），此后进程跑的 `StoreKind` 是 `file:<那个路径>`；而旧指纹直接拿这个 spec 的路径部分当身份。于是：

- **同一台数据库有两种指纹。** 同库的两个节点互相认为对方服务着另一个后端，ADR-0006 §9 里「并发 `view move` 的 `(meta, store)` 是一对，所以不是同义反复」这条读数**当初靠的正是两个指纹不同**——一个缺陷被当成了测试的判别力。
- **换过 `--meta-dir` 的实例拒绝自己留下的行。** 树没动、库没动、`--meta-store` 没动，只有那个本地目录换了名字。实跑抓到的原话（2026-11-28，`a_moved_meta_dir_keeps_serving_the_rows_it_wrote` 修复前）：

  ```
  meta: M_OPEN view='s3351432fpmoved' shard placement refused: view '…' is placed on
  this instance ('s3351432fpa'), but its tree was created on backend postgres registry
  /tmp/grovefs_sharddir_first_XiT6vi/instances.conf and this process serves
  postgres://127.0.0.1:5433/grovefs — fix --meta-store here, or move the view to the
  instance that has that backend
  ```

  那句 `fix --meta-store` 指向一个并没有被改过的 flag；现场唯一能修好它的动作是「搬到对端再搬回来」。

修复后同一对实例的 `store.info → shard.backend` 实测都是 `postgres://127.0.0.1:5433/grovefs`（e2e 里逐字比较的不是巧合串，而是从 `pg_uri()` 的 URI 去掉 credential 后推出来的期望值）。

## 3. 落点矩阵

| `--meta-store` 写法 | 本份之后写进 `store` 的 | 旧二进制写的 | 读回时的判据 |
| --- | --- | --- | --- |
| `postgres://u:p@h:5432/db`（内联） | `postgres://h:5432/db` | 同左（无变化） | 字符串相等 |
| `uri,uri,…`（内联多条） | 逐条 redact 后按顺序逗号连接 | 同左 | 字符串相等 |
| `file:/a/instances.conf` | 该书逐条 redact 后的 URI 列表 | `postgres registry /a/instances.conf` | **打开 `/a/instances.conf`**，展开后比集合（§4） |
| `file:` 但文件读不到 | 回落 `postgres registry <path>`（与旧形状同值 ⇒ 无别名可言） | 同左 | 字符串相等 |
| treedb 地址列表 | `treedb://a:1,b:2` | 同左 | 字符串相等 |
| SQLite（本地盘） | `sqlite (local)` | 同左 | 字符串相等；一个 PG 的旧行永远折不进 SQLite 实例 |

## 4. 旧形状不是通配符

`postgres registry <path>` 只回答「哪本书」，不回答「书里是谁」。所以 `names_mine` 做的是：前缀命中 ⇒ 用 `expand_store_spec("file:<path>")` 真去读那本书 ⇒ 展开指纹与本进程 `store` 逐字节相等才算。三种失败都退回原来的拒绝：

- 路径读不到（换过机器、目录已删、权限不够）⇒ **不是**本实例的后端；
- 书在、但里面点的是别的库（从另一台节点的备份恢复的行）⇒ 拒挂，仍给 `fix --meta-store`；
- 本实例是 SQLite ⇒ `sqlite (local)` 不等于任何书的指纹，不会被一条 PG 旧行认领。

代价与边界说清楚：那条路径来自共享表，等于「按别人写的一行去打开一个文件」。写这张表的进程本来就与自己在同一信任域（同一控制面、同一 `--meta-store` 可达性），读只做 parse + 比较、不外带内容，失败就是拒挂并按原文案点名两个拼写。真正贵的分支只在旧行上，而旧行随第一次挂载消失（§5）。

## 5. 折叠发生在哪儿，为什么不是清扫线程

只有两处会盖章，两处的共同点是**「这个动词打算服务这个名字」**：

- `Shard::route()`：治理动词（ADR-0006 §6 那几个入口）判决时行已在手里，判完顺手折，零额外读；
- `M_OPEN` 的认领块（`server_ext.rs:7219`，`place_if_absent` 在 7222、`fold_stale_stamp` 在 7233）：此时**所有拒绝门都已越过、树被证明在这里**。一次主键读，且只在行确实旧时一次 UPDATE。

清扫线程**不**盖章：`evict_misplaced` 读行只为决定丢不丢树，把表的干净程度挂在一个后台计时器上，等于让「什么时候不再需要那个本地路径」变成一个运维看不见的时刻。同理，启动时全表清扫被否（§7 的 E）。

升级因此不需要任何 runbook：旧行随视图被访问而逐行收敛，`store.info` 的 `shard.backend` 与表里的列在同一时刻开始逐字一致。

## 6. 负空间

- **不改 adopt 的语义**：`--meta-store` 仍被采纳进 `<--meta-dir>/instances.conf`，首条仍是 `control`，文件优先仍是幂等规则。本份只改「拿这本书说什么」。
- **真换了库仍然拒挂**：host/port/dbname 变了就是另一个后端，那是 ADR-0006 §5 的拒绝，不在本份的改动范围。
- **SQLite 不加细度**：本地盘不共享，`sqlite (local)` 是全部可说的；跨机搬迁仍由可达性探测拒绝。
- **不做向后兼容的读端**：新二进制不会因为一行是旧形状就少服务任何东西（§4 放行 + §5 折叠），也不会因为一行是新形状就拒绝旧二进制——旧二进制读新串只会把它当成另一个后端，因此**混跑期请先让老实例继续服务，或先把行折完**（把 `--meta-store` 写成内联逗号列表的老实例不受影响）。

## 7. 被否的方案

- **A. 只把指纹改成 host/port/dbname，旧行一律拒**：升级即全线拒挂，必须配一个 `psql` 迁移脚本；把一次进程升级变成一次停机改表。否。
- **B. 指纹仍记路径，但比较时只看文件名**：两台机器上的同名 `instances.conf` 会被认成同一个后端——正是这条路径最容易顺手写出来的形状，也是它当初制造问题的原因。否。
- **C. 允许被点名的实例在「树确实在自己后端」时重盖章，但保留路径形状**（旧 TODO 的第二条候选原样）：行的意义仍然依赖一个可能已不存在的本地路径，下一次换目录的实例再次自拒；折叠只是把问题推迟到下一次搬迁。否——本份采纳它的「重盖章」，但把它建立在展开后的集合上。
- **D. 见到 `postgres registry ` 前缀就当自己人**：通配符，「从别的节点恢复的行」会被静默服务到本实例的库里，比原 bug 更坏。否。
- **E. 启动时扫一遍 `meta_placement` 把所有旧行折掉**：把一次挂载变成一次全表 UPDATE 风暴，而且对永远不被访问的名字做了它自己并不需要的写入。否。

## 8. 实测（2026-11-28 真跑）

- 单测：`--lib` 全量 **349 passed / 0 failed**（本份 +2：`remote::meta::shard::tests` 由 9 → 11 条）。
- e2e：`a_moved_meta_dir_keeps_serving_the_rows_it_wrote` **1 passed / 1.32s**，`tests/shard_routing.rs` 全文件 **13 passed / 0 failed / 22.64s**。
- 那条用例量的三件事：① 同库两节点 `shard.backend` 相等、不含 `instances.conf`、不含口令，且等于 `pg_uri()` 去 credential 的期望串；② 实例以**新的 `--meta-dir`** 重启后，`RemoteMeta::new` 成功、能 `lookup` 到搬家前建的目录、还能继续 `create_node`，而那一行的 `store` 列没有被改写；③ 把行改成老实例的形状（`postgres registry <旧 base>/instances.conf`）后，从**对端**发起的挂载被放行，且回表读到的已经是新形状；改成 `/srv/some-other-node/instances.conf` 则仍被拒，拒因带着那个路径与 `--meta-store`，跨一次重定向不改写。
