# ADR-0007 · 定义名自带种类：`bias_<别名>` / `lens_<派生>`，fork 不加前缀

| 项 | 内容 |
| --- | --- |
| 状态 | 已实施（约定落在 9686f8c，2026-11-26；本份把契约、边界和被否方案写成可引用的一处，2026-11-28） |
| 日期 | 2026-11-28 |
| 前序 | ADR-0006（控制面权威落 PostgreSQL 或 `--meta-dir` 文件树，两种后端的定义落点由同一份 `meta.rs` 扫描决定）。本份只管一件事：**定义的名字**该怎么起，以及为什么种类信息必须写进名字本身，而不是只写进路径 |
| 实现 | `src/mcp.rs`（`BIAS_PREFIX`/`LENS_PREFIX` 常量 1332/1334，`check_derived_definition` 1056，`alias_view` 1175，`check_def_name_kind` 1343）、`src/meta.rs`（`find_def_slot` 524 的五路扫描、`new_def_slot` 574、`fork_def_slot` 591、`FamilyLayout` 391）、`src/main.rs`（`view define` 5119 与 `view alias` 5204 直接调同一实现）、`src/remote/meta/server_ext.rs`（`def.put` 3797 落盘前过 `check_def_name_kind`）、`src/pg_store.rs`（PG 档 `grovefs_control.view_defs` 的 `name` 列用的就是这套名字） |
| 验收 | 单测：`tests/layout_disk.rs::family_members_land_inside_their_base_view`、`tests/layout_disk.rs::grouped_policy_separates_family_members`、`meta::tests::a_family_member_resolves_inside_its_base`、`meta::tests::the_family_policy_decides_fresh_placement_only`、`mcp` 的 `alias_refuses_a_dangling_physical_target` 与 `full_governance_round_trip_over_tool_calls`（后两条内含 `'bias_<alias>'` / `'lens_<name>'` 的文案断言，`src/mcp.rs:3876`/`3953`）。e2e：46 个板级套件脚本里 **15 个**带 `bias_`/`lens_` 断言（合计 151 行），三个写入口各有反例——CLI 跨种类覆盖见 `.build-bin/test_layout.sh:260`，dry run 也要前缀见 `.build-bin/test_mcp.sh:192`，控制台 `def.put` 见 `.build-bin/test_web.sh` §8（本份 ADR 同时补上那块缺失的反例：admin 会话写裸名 `pub`/`docs` 各被拒一次、拒绝不落槽、以及 `def.list` 先证明自己活着）。§4 的四条拒绝文案是 CLI 实跑抓的（`/tmp/adr07probe2`），不是抄的 |

## 1. 决策

**三类家族成员的标识符形状固定，名字自带种类：纯别名 `bias_<alias>`（`bias_pub`）、派生视图 `lens_<name>`（`lens_docs`）、fork 保持裸名（`analysis`）。** 三条推论才是这份决策的实际内容：

1. **前缀是新建时的门，不是读取时的判据。** 种类永远由定义文件**正文**决定（`LayoutRules::parse_def` 解析 `alias <R>` / `base <B>` + 规则行 / `fork <B>`），任何时候都不由名字前缀反推。
2. **门只立在写入口上**，而且三个入口共用一句文案：CLI `view define` / `view alias`、MCP `define_derived_view` / `alias_view` / `validate_definition`、治理 op `def.put`（网页控制台的编辑器走的就是这一条）。
3. **只约束新建，存量照读照用**（§5）。约定不改写任何已经躺在盘上或表里的定义，也不搬动它们。

## 2. 为什么种类必须进名字，而不是只进路径

**落点不是一个位置，而是五种形状。** `find_def_slot`（`src/meta.rs:524`）为了找一个名字要扫：顶层 `meta/views/<name>.layout`、flat 的 `meta/<name>/<name>.layout`、nested 的 `meta/<base>/<name>/<name>.layout`、grouped 的 `meta/<base>/views/<name>.layout`、grouped fork 的 `meta/<base>/forks/<name>/<name>.layout`。家族模式（`layout set-family` / `meta-server --family-layout`，记在 `meta/.family`，缺省 `nested`）**一换，新落点就换**，而读侧必须五种都能找到——所以路径根本不能承载语义，能承载语义的只剩名字。把种类写进文件名，`ls` 出来的那一项就自己说清了"我是哪一类、属于哪个基"。

**定义名和视图名是同一个命名空间。** 两者都过 `valid_view_name`，`define` 还会用 `store.has_physical(name)` 拒掉"已占物理视图名"的定义名（`src/mcp.rs:1076`）。裸 `pub`、`docs`、`team` 这类词恰恰是物理视图名的高频候选；前缀把"这是一条定义，而且是哪一类"写进标识符，冲突面从整词缩到前缀之后。

**它挡住了跨种类的静默覆盖。** 实测（`/tmp/adr07probe2`，CLI 直调）：`define --name bias_pub --base alpha --rules <lens 规则>` 在写盘**之前**就被拒，而 `alias 'bias_pub' -> real view 'alpha'` 原地一个字节没动。没有前缀约束时，这一步会把一个公开可写的别名换成只读的裁剪视图——`define` 的槽位规则（一条定义名一个槽）本身不会报错，因为它只是"替换已有定义"。

## 3. 落点矩阵

| 种类 | 名字 | nested（默认） | grouped | flat | PG 档 | treedb 档 |
| --- | --- | --- | --- | --- | --- | --- |
| 派生 lens | `lens_<n>` | `meta/<B>/lens_<n>.layout` | `meta/<B>/views/lens_<n>.layout` | `meta/views/lens_<n>.layout` | `grovefs_control.view_defs` 一行（**无路径**，`name` 列即名字） | 同 SQLite 的这些本地文件，**不进引擎** |
| 纯别名 | `bias_<a>` | `meta/<R>/bias_<a>.layout` | `meta/<R>/views/bias_<a>.layout` | `meta/views/bias_<a>.layout` | 同上 | 同上 |
| fork | 裸名 `F` | `meta/<B>/F/F.layout`（定义随自己的树走） | `meta/<B>/forks/F/F.layout` | `meta/F/F.layout` | 定义同上；树在 schema 里 | 定义在本地；树在引擎里 |

`<R>`/`<B>` 是定义正文点名的那个基视图。已存在的槽位**永远原地更新**（`put_def` 先 `find_def_slot` 再决定新落点，`src/mcp.rs:478`），所以改家族模式不会搬动任何既有定义，混放是常态而不是破损。fork 不加前缀也是有意的：fork 的名字就是它自己那棵树的视图名，加前缀会让"挂载用的名字"和"树的名字"变成两套需要互相翻译的标识。

## 4. 三个入口，一句文案

拒绝文案在本仓只有两处构造：`check_derived_definition`（`src/mcp.rs:1067`）与 `alias_view`（`src/mcp.rs:1188`）。`check_def_name_kind`（`src/mcp.rs:1343`）是第三条——它给 `def.put` 这种"只有原始文本、没有专门动词"的入口用，先 `parse_def` 判正文种类，再复用**逐字节相同**的两个 format 串。CLI 不另写一份：`view define`/`view alias` 直接调 `mcp::define_view`/`mcp::alias_view`。于是控制台造不出 CLI 会拒绝的定义，agent 看到的报错和人类看到的是同一句。

实跑四例（CLI，`--meta-dir` 本地 SQLite）：

```
error: invalid alias name 'pub' — pure aliases are named 'bias_<alias>' so the definition file states its kind and family (try 'bias_pub')
error: invalid alias name 'BIAS_pub' — …(同上)… (try 'bias_BIAS_pub')
error: invalid derived view name 'docs' — derived (lens) views are named 'lens_<name>' … (try 'lens_docs')
error: invalid derived view name 'bias_pub' — … (try 'lens_bias_pub')      # 正文是 lens、名字是 alias 种
```

三点要记下：判定是 `starts_with` 的**字面**比较，所以大写 `BIAS_pub` 同样被拒；`try` 建议串是把原名整个塞到前缀后面，门不去猜用户心里那个最终名字；第四条最重要——**门的种类来自正文，不来自名字**，这正是 §1 推论 1 的行为化。

`check_def_name_kind` 的放行分支和拒绝分支同等重要：fork 定义、以及**解析不出种类**的正文一律放行（`_ => Ok(())`）。写侧从不因语法拒绝，畸形留给读侧报告——与治理 op 一贯的"写入宽松、读取诚实"同一条线。

## 5. 只约束新建：兼容读，以及它推出的那条禁令

实测：手放进 `meta/views/legacy.layout` 的裸名定义（正文 `alias alpha`）仍被 `view list` 列为 `alias 'legacy' -> real view 'alpha' (full tree, writable…)`，读取路径不看前缀。因此：

> **任何"按名字前缀判种类"的代码都是错的。** 本仓里 `starts_with(BIAS_PREFIX)` / `starts_with(LENS_PREFIX)` 只允许出现在两个新建门里（`check_derived_definition`、`alias_view`）和复用它们的 `check_def_name_kind`；读取路径上一律 `LayoutRules::parse_def`。这条禁令是存量能继续工作的前提，也是"名字与正文可以不一致地存活"（来自 raw write 或直接改盘）时唯一不自相矛盾的实现方式。

## 6. 板级债（N1）的处置：改套件，不改产品去迁就旧断言

2026-11-28 整板 20+ 套件红，逐条查下来根因不在产品，而在套件把**抄来的字符串**写死：

- **命名/落点类**：夹具里 `--name pub` / `--name docs` 之类裸名被新门拒；`meta/views/*.layout` 的断言路径在 nested 默认下不再是落点。→ 夹具改用契约名，路径断言改由 `find_def_slot` 的真实语义驱动（`test_layout.sh`、`test_mcp.sh`、`test_web.sh`、`test_fork.sh`、`test_viewrm.sh` 等）。
- **文案类**：`cli_style::plural` 决定的单复数（`2 PG instances`、`reaped N idle PG pool connections`）、`view pool` 从一行式改成 heading + kv 块、detached mount 的汇总块改成 `  pid:` 字段。→ 断言改成**按字段测实现**，而不是拿一个模板去 `grep` 整句。
- **测量口径类**：`test_pg.sh` §9 的连接数期望里，控制面池与跨实例账本连接混进 `datname` 计数。→ 控制面放独立库，并把剩下的那个常数显式命名成 `LEDGER=1` 写进期望式，而不是悄悄折进数字。

选边的理由只有一句：产品侧的字符串是 9686f8c 里有意的决定（名字自描述种类、文案随 `plural`），套件侧的字符串是抄来的。抄来的东西过期时该改抄的人。同时补上契约缺的那块反例——`test_web.sh` §8 增加 7 条断言（admin 会话的 `def.put` 裸名被拒两条、被拒不落槽两条、`def.list` 自身活性一条，加正反两个 reference call），让 §4 那句"控制台造不出 CLI 拒绝的定义"变成可跑的检查而不是注释；该套件的 pass 数因此从 186 到 193。

## 7. 后果与不做的事

1. **改名成本只落在新建上。** 存量别名继续按旧名工作，要给存量换名用 `view alias --name bias_x --real R --retire 旧名`：write-before-delete，一条命令内真实视图始终受治理、新名先生效旧名停效（`src/mcp.rs:2380` 的轮换剧本，板级有断言）。
2. **前缀是软约束。** 绕过写入口（直接编辑盘上的 `.layout`、`psql` 往 `view_defs` 插行）不受门管。这与 ADR-0006 的取舍同一条线：**门立在 API 边界，不立在字节上**——字节层做约定检查只会让备份恢复和手工抢修变成新故障源。
3. **不做文档扫描器**去抓"例子里写了裸名"。文档已经按契约写（README「视图家族」表、USAGE §4 的落点矩阵），扫描器的收益小于它带来的假红。
4. **不做存量自动改名迁移工具。** 改名要动的是客户端里写死的挂载名，风险大于收益；§5 的照读 + 第 1 条的 `--retire` 已经给了运维一条无损的路。
5. **不把 fork 拉进前缀体系**（§3 末）。将来若要给 fork 也加自描述名字，得先解决"挂载名与树名同源"这条约束，那是另一份 ADR 的事。
