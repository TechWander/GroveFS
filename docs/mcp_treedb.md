# `grovefs mcp` 的 treedb 档：架构、调用示例与工具边界

> 适用构建：`cargo build --features treedb`（实验档）。入库笔：08a0bb7。
> 本文回答三个问题：treedb 档下 MCP 入口的代码形状是什么、现网怎么把它
> 跑起来、十个工具各自在该档的边界在哪。SQLite / PG 档的通用形状见
> `USAGE.md` §3.5 与 `docs/docs.html` §14.9；本节只写 treedb 档的差异。

## 1. 为什么需要第三个 ControlStore

`grovefs mcp` 的治理工具全部通过一个 `ControlStore` trait 对象操作存储
（`src/mcp.rs`）。该 trait 有两个后端名字，各自回答一半问题：

- `backend()` —— **控制面**住在哪：视图定义（`.layout` / `view_defs`）、
  API key、网页账号、调用审计（`mcp_calls`）；
- `tree_backend()` —— **物理元数据树**住在哪：`list_views` 的 `physical`
  清单、`list_view_tree` 遍历时打开的那棵树。默认等于 `backend()`，
  分档时各自点名。

treedb 部署的落点是**混合**的：树在 `treedb-server` 引擎进程里，控制面
在服务端本地 `<meta-dir>/meta/_control/` 的 SQLite。`meta-server` 用两条
通道折叠这个形状——`rt.control = FileControlStore::with_engine_trees()`
管定义面，树面由自由函数 `physical_tree_list` / `physical_tree_exists`
分派到引擎（`src/remote/meta/server_ext.rs`）。而 MCP 入口只持有**一个**
`dyn ControlStore`，所以需要把两个角色装进同一个实现：
`TreedbControlStore`（`src/mcp.rs`，`#[cfg(feature = "treedb")]`）。

```
grovefs mcp --meta-dir <D> --meta-store treedb://h1:p1[,h2:p2]
│
├── 定义面（backend() = "sqlite"）→ 委托 FileControlStore::with_engine_trees()
│     put/get/remove_def · stamp · list_defs     → <D>/meta/<base>/<name>.layout
│     apikey / web 账号 / mcp_calls 审计          → <D>/meta/_control/*.db
│
└── 树面（tree_backend() = "treedb"）→ 直连 treedb 引擎（tcp, auth）
      list_physical      → treedb_store::list_views_all(addrs)   # 逐台 ListViews 并集
      has_physical       → treedb_store::find_tree_home(addrs, view)
      open_ro_view       → find_tree_home + TreedbStore::open(home, view, readonly)
      create_fork_tree   → seed: copy_tree(base→name, base 所在实例)
                           empty: plan_placement + TreedbStore::open(写模式)
      drop/destroy_fork  → find_tree_home + TreedbStore::drop_view
      graft_tree         → 诚实拒绝（引擎只有整树原语，见 §4.4）
```

路由在 `control_store_for()`：`postgres[ql]://` / `file:` → `PgControlStore`；
`treedb://`（feature 构建）→ `TreedbControlStore`；未给或裸路径 →
`FileControlStore`；其余 `scheme://` 报未知 scheme。`main.rs` 的 mcp 臂只在
**非 treedb 构建**保留 `refuse_treedb_store` 守卫（没有引擎客户端可对话时
拒启而不是降级），treedb 构建下直接放行给上面的路由。

与 meta-server 的语义对齐是逐点刻意的：`backend()` 返回 `"sqlite"` 正是
`rt.control.backend()` 在同一部署下的回答；`describe()` 在 `<meta-dir>`
之后点名 `view trees in the treedb engine @ <addrs>`；引擎树没有
base-relative 路径，`tree_home_rel()` 返回空串。**MCP 进程不连接
meta-server**——它与 meta-server 是平级的两个入口，各自直连引擎与控制
面文件；同一 `--meta-dir` 上两边同时治理会互相可见（定义文件带 mtime
戳，`defs_changed` 会感知）。

## 2. 现网调用示例（fdb4 实测形状）

被测部署：meta-server 起在 `--meta-dir /data/fdb/treedb/ctrl --meta-store
treedb://127.0.0.1:7777,127.0.0.1:7778`，引擎两实例在 loopback，auth 开启，
密钥文件 `/data/fdb/treedb/auth.key`（0600，root）。MCP 用同一组坐标启动：

```bash
export GROVEFS_TREEDB_KEY_FILE=/data/fdb/treedb/auth.key
grovefs mcp --meta-dir /data/fdb/treedb/ctrl \
            --meta-store treedb://127.0.0.1:7777,127.0.0.1:7778
```

要点：

- **密钥只有一个 env 入口**。`GROVEFS_TREEDB_KEY_FILE` 给的是密钥*文件
  路径*，密钥字节永不进 argv（与 `GROVEFS_JOIN_KEY_FILE` /
  `GROVEFS_ROSTER_KEY_FILE` 同惯例）；设了但读不到 ⇒ 每次连接 fail-closed
  报错，绝不降级成不认证。该档没有 per-instance 用户名/密码
  （`docs/adr/0003-treedb-address-identity.md`）。
- **URI 就是全部身份**。逗号列表与 meta-server 启动时吃的是同一串；
  新树按最闲可写实例放置（`docs/adr/0004`），已有树逐台
  `ListViews` 问落点，MCP 侧不做第二次放置决策。
- MCP 是 stdio 子进程，不常驻、不监听端口，由 MCP 客户端 fork。写进客户
  端配置即可（Claude Desktop / IDE 类的 `mcpServers` 形状）：

```json
{
  "mcpServers": {
    "grovefs": {
      "command": "/usr/local/bin/grovefs",
      "args": ["mcp",
               "--meta-dir", "/data/fdb/treedb/ctrl",
               "--meta-store", "treedb://127.0.0.1:7777,127.0.0.1:7778"],
      "env": { "GROVEFS_TREEDB_KEY_FILE": "/data/fdb/treedb/auth.key" }
    }
  }
}
```

- 可选 `--require-api-key` 给接口加 API key 门；key 库就是本地
  `_control/api_keys.db`（与 meta-server 同一份），审计行落本地 SQLite 的
  `mcp_calls` 表——**审计跟随控制面后端**，treedb 档在本地库里，不在引擎里。

`tools/list` 回包的 `list_views` 在 fdb4 实测返回
（2026-11-30，`structuredContent` 节选）：

```json
{
  "backend": "sqlite",
  "store": "/data/fdb/treedb/ctrl (local files: definitions & keys; view trees in the treedb engine @ 127.0.0.1:7777, 127.0.0.1:7778)",
  "physical": ["alpha", "bravo", "charlie", "cxrt", "echo", "fk1", "india", "test110", "test1100"],
  "defined":  ["bias_pub", "fk1", "lens_docs"]
}
```

`physical` 来自引擎（`<D>/meta` 下没有任何 `.db` 树文件），`defined` 来自
本地 `.layout`——一份回包同时回答"树有哪些"与"定义有哪些"，与
`meta-server` 的 `view list` 同一本账。`get_view alpha` 回
`kind=physical`、`mount=read-write (this is a storage identity, not a
governed definition)`；`list_view_tree` 对 `name=alpha` 的目录清单经
`TreedbStore::open(readonly)` 从引擎实时渲染，不挂载、不读对象字节。

## 3. 逐工具行为（treedb 档）

| 工具 | treedb 档行为 | 落点 |
|---|---|---|
| `list_views` | `physical` = 引擎逐台 `ListViews` 并集；`defined` = 本地 `.layout` 扫描 | 引擎 + 本地 |
| `get_view` | 先查本地定义，无定义则问引擎 `find_tree_home` 报 `kind=physical` | 引擎 + 本地 |
| `list_view_tree` | physical/fork 视图经 `open_ro_view` 打开**引擎里的树**遍历；derived 先开基树再套 `LayoutMeta` 透镜 | 引擎 |
| `define_derived_view` | 基树存在性问引擎；定义写本地 `meta/<base>/<name>.layout` | 引擎读 + 本地写 |
| `alias_view` | 纯定义操作，本地 `.layout`；真实名的树在引擎，挂载解析由 meta-server 做 | 本地 |
| `fork_view` | 整树播种：在**基所在实例**上 `copy_tree`；定义写本地 | 引擎写 + 本地写 |
| `graft_view` | **拒绝**（原文见 §4.4） | — |
| `remove_view` | 删本地定义；fork 另调引擎 `drop_view`；BASE 物理视图一律拒（那是 `view rm --base`，走 meta-server） | 本地 + 引擎 |
| `preview_rules` | 对引擎树只读渲染候选规则，不落盘 | 引擎读 |
| `validate_definition` | 走同一套治理守卫，干跑不写 | 本地（+ 引擎问基） |

## 4. 边界与失败形状

### 4.1 BASE 物理视图不能在这里创建
十工具面没有 `view create`：引擎侧建基视图属于 `grovefs view create`
（CLI）或 meta-server 治理口的 `view.create` 动词。MCP 能定义、fork、删
定义，但不能凭空往引擎里立一棵新基树。

### 4.2 fork 的播种只有整树
`fork_view` 在 treedb 档走引擎原语 `copy_tree`：新树**种在基所在的实例
上**（跨实例播种被同一判据拒），一次事务装不下就自动分批。非 seed 形状
（空 fork）经 `plan_placement` 选实例后以写模式 open 建空树。回包语义与
另两档一致：结构可写、内容写 `EROFS`、删名不碰基。

### 4.3 引擎树名重复即拒
`create_fork_tree` 先 `find_tree_home(name)`，名字已在引擎任何一棵树里
就报 `view '<name>' already exists in treedb — remove it first`——本地
没有 db 文件可供文件档那套重复门把守，引擎是唯一权威。

### 4.4 graft 不支持
引擎只有整树复制原语，没有"挑子集重发 id"的引擎侧对应物；文件档的
graft 靠扫本地 db 文件，这一档根本没有。所以 `graft_view` 在此诚实拒绝，
原文：

```
graft of a curated subset is not supported for treedb:// trees from this
entrance: the engine seeds whole-tree forks only (`fork_view`)
```

meta-server 在同一档也给出同样的拒绝（它到达 graft 用的也是同一个文件
store），出路是整树 `fork_view` 后再在挂载点上自己整理。

### 4.5 只读打开失败点名引擎
`open_ro_view` 打不开时不回"本地找不到 .db"这种误导性文案，而是
`no metadata tree for view '<v>' (treedb engine @ <addrs>) — list_view_tree
walks this store's own backend; a remote tree not reachable from here is
not`。传输失败（引擎不可达、认证失败）逐台暴露，不会被吞成"不存在"。

### 4.6 每调用 `db_path` 不能改指存储
工具参数里的 `db_path` 在本档被忽略并如实报告（与 PG store 同一契约）：
一次运行绑定一个 `--meta-dir` 与一组引擎地址，逐调用重新指树不在能力面内。

### 4.7 回滚要两半一起退
引擎 PITR 不回滚本地控制面：水位之后建的视图随引擎消失，水位之前铸造的
key 与定义还在本地库里（同 `docs.html` §14.9 的告警②）。用 MCP 治理过的
部署做恢复时，`<meta-dir>` 与引擎目录（含归档）按同一时间点一起退。

### 4.8 非 treedb 构建仍拒启
未开 feature 的二进制拿到 `treedb://` 会当场拒绝并指路
`--meta-server`——那是"没有引擎客户端却假装能管"的降级，被刻意挡住。

## 5. 验证锚点

- 单测/集成：`cargo test --features treedb`（`tests/mcp_treedb.rs` 两测：
  路由命名分叉恒绿；引擎在场时九工具往返，无引擎自动 SKIP）；
- 现网：fdb4（`treedb://127.0.0.1:7777,7778`）实测启动、`tools/list`、
  `list_views` 引擎清单、`get_view`/`define`/`remove`/`fork`(copy_tree)/
  `remove` 全链路净零（2026-11-30）；
- 到 meta-server 控制端口的新建连接数为 0（`ss -tnp` 实证）——MCP 不经过
  meta-server 进程。
