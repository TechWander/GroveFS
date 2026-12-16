---
name: grovefs-docs
description: Keeps GroveFS documentation (README.md, README.zh.md, USAGE.md, USAGE.en.md, docs/docs.md, docs/docs.en.md, docs/deploy.md, docs/deploy.en.md) stating only current-version behavior — no migration history, no removed flags/env vars, no before/after baselines, no "newly added / now supports / identical to the old / falls back to old behavior" change narration. Use when editing, rewriting, or reviewing these files, when auditing whether docs match `grovefs --help`, or when asked to "按最新版本写文档" / "排查文档里的历史叙述" / "参数对账".
---

# GroveFS 文档口径（只写当前版本）

八份文档同一规矩：**手册只陈述当前版本的行为，演变史归 git 提交记录。**

- `README.md` — 英文简介（`README.zh.md` 的对译，口径段在末段）
- `README.zh.md` — 中文简介 + 「诚实标注的边界」清单（中文末段）
- `USAGE.md` — 使用说明，§14.4 末尾写有口径原文
- `USAGE.en.md` — 使用说明英文版（`USAGE.md` 的对译，§14.4 末尾同样写有口径原文；代码块与真实回显逐字保留）
- `docs/docs.md` / `docs/docs.en.md` — 中英两份完整手册，§21 末尾写有口径原文；英文版是逐节对译，代码块与真实回显逐字保留
- `docs/deploy.md` / `docs/deploy.en.md` — 中英两份部署与命令实操（三套部署 × 全套命令的逐字回显）；这一份的硬约束是**示例必须真跑**：
  改了命令形态就要重跑对应的取证脚本，回显逐字贴回来，不许按记忆补写

口径原文本身在每份文档里各写了一次（README 与 USAGE 各有中英两份都要改），改口径要**各处同步**。

## 禁止写进文档

1. **已移除的参数 / 环境变量 / 开关名**——连「`--strict-view` 与 `GROVEFS_ALLOW_LAZY_VIEW` 已从代码中移除」这种提法也不行：提及名字等于给旧行为招魂，读者会去搜、去试。
2. **版本前后对比**——「改造前基线 55.34s」「从 55s 降到 2.5s」「N=1 行为与旧版完全一致」「无账本行的历史库退回单视图旧行为」。要表达性能，只写**当前实测值 + 测量条件**。
3. **变更动词**——新增了 / 现已 / 已落地 / 已覆盖 / 现已支持 / gained / now also / fall back to the old。改成陈述句：「X 覆盖 Y」「X 是 Z 的唯一路径」。
4. **一次性迁移指引**——升级后要重挂 / 重铸 key 之类的临时动作。写成当前版本的要求（「定义替换 ≤2s 热生效」），不写「以前要怎么改」。
5. **会随版本漂移的源码清单条数**——网关路由白名单（`src/web.rs::ALLOWED_OPS`）这类「数字长在源码数组里」的量不要抄进散文：这一条在本仓库红过三轮（28→29→30→31，每次都是加了 op 忘改文档），散文里只写名单在哪、哪些动词故意不路由，条数交给现算的断言。

## 必须保留（别误删）

- **当前版本内的真实回退语义**：跨设备 import 退化为独立拷贝、对接不含该能力位的老服务端时退回全量列表、跨节点 link 拒绝并给出原因。这是行为契约，不是历史。
- **「未实现（诚实标注）」负空间清单**：`--subpath`/`--prefix` 等明确说没有的能力，是文档职责。
- **真实程序输出引文**（`no longer resolves`、demo 目录名 `/data/legacy`）、**运维回滚动作**（出问题换回原二进制）。
- 无实测数字处不做收益声称；有限制处在「诚实标注」章节明示。

## 工作流程

1. 先扫再改，不要凭印象。按这四族关键词分别定位（终端在 CJK 换行处会插假空格，**别把显示出来的空格抄进锚点**）：

   ```bash
   cd grovefs && grep -nE '已从代码|已移除|不再提供|strict-view|ALLOW_LAZY_VIEW' README.md README.zh.md USAGE.md USAGE.en.md docs/docs.md docs/docs.en.md docs/deploy.md docs/deploy.en.md
   grep -nE '改造前|旧版|旧行为|退回旧|与旧.*一致' README.md README.zh.md USAGE.md USAGE.en.md docs/docs.md docs/docs.en.md docs/deploy.md docs/deploy.en.md
   grep -nE '新增了|新增的|现已|已落地|已经落地|now also|gained' README.md README.zh.md USAGE.md USAGE.en.md docs/docs.md docs/docs.en.md docs/deploy.md docs/deploy.en.md
   grep -nE '[0-9]+(\.[0-9]+)?s? *(→|->|降到)|基线' README.md README.zh.md USAGE.md USAGE.en.md docs/docs.md docs/docs.en.md docs/deploy.md docs/deploy.en.md   # 历史基线数字
   ```

2. 改前先核实语义，别用印象填空。行为表述以源码为准（例：空账本的含义查 `src/meta.rs` 模块注释，分页能力查 `MetaProvider::supports_paged_readdir()`）。
3. **中文密集的文档不要用编辑工具的字符串替换**：CJK 段落在传输环节会被改写（实测踩过的例子：`冒牌→冒牌牌`、`不谎报→不谎谢`、`排除→跳除`），
   且它是「匹配失败就整批中断」，一次只能暴露一个错。改用一次性 python 脚本 + 锚点命中断言：
   `rep(old,new)` 全串唯一、`repa(…, expect, …)` 指定命中数、`repline(前缀, 新行)` 整行换、
   `rex(正则, …)` 一律用 `[^\n]*?` 限定单行（`.*?` + DOTALL 会跨行误吞）、`seg(首行前缀, 末行前缀, 新块)` 换行段。
   **所有算子的失败只记进 `fails`，脚本末尾有失败就不写盘**——一次跑报全部锚点问题，改锚点不用来回试。
   锚点从 `Read`/`sed -n` 取原文，别把终端在 CJK 换行处插的假空格抄进去。每批后照样读 diff，上一轮的遗漏藏在上下文行里。
4. 跑收口检查：

   ```bash
   bash skills/grovefs-docs/scripts/doccheck.sh
   ```

   七项：变更史扫描、参数集合对账（文档 `--xxx` ↔ `grovefs --help` 真实参数差集，八份文档全覆盖，
   别家工具的命令行只截工具段不截整行——整行删会连带弄丢同一行里的真参数；配方目录取不到 `.sh` 时这一项**跳过并判红**，因为差集里混着假阳性，见下）、
   **示例参数按子命令对账**（`scripts/flagcheck.py`：集合对账只问「这个 flag 在整棵 help 树里存在吗」，所以参数写在不接它的子命令示例里它一律放过——实测抓到一条，`apikey` 的示例写了只有 `web` 接受的 `--api-key-file`，clap 当场 `unexpected argument`；这里按每条示例自己的命令取 `<bin> <路径> --help` 的 Options 段做成员比对（全局参数出现在每个子命令的段里、父命令的非全局参数不出现在子命令的段里，与运行时接受形状一致），起点只认二进制 token 或文档里的替身 `$Y`/`$G`，示例边界取代码片段/行尾/散文（CJK）；`--selftest` 注入「拿别的子命令的参数写在本子命令示例里」的误配，要求全报红且正确归属的那几条全不报红）、
   `docs/*.md` 结构（`scripts/mdcheck.py`：围栏闭合 + 页内 `](#slug)`↔标题锚点悬空 + 跨页断链 + 残留 `.html` 引用 + 畸形链接，
   重写一节最容易改出「目录点下去没反应」，围栏配平衡量不出来）、新增用字校验（抓自己打错的汉字）、
   **mount 示例经 manager 引导**（`scripts/mountcheck.py`：挂载坐标只能来自 `--manager`（或 `GROVEFS_MANAGER` env、续行/变量间接），手敲的 `--meta-server`/`--data-servers` 已从 mount 移除——示例里少一个 `--manager` 就是一条被 clap 拒绝或 fail-closed 拒挂的命令）、
   **套件断言数对账**（`scripts/suitenumbers.py`：文档里每句「X 套件 N 条断言」的真值只取
   `.build-bin/logs/<整板>/<stage>.log` 的 `SUMMARY: pass=/fail=` 行，且每个套件各取其最近一次 `fail=0` 的实跑——红板的 `pass` 只数到中断处，拿它当真值会把失败套件的总数改小，所以最新板上未绿的套件会被点名（不影响退出码，但那些数字未被最新板复验）；`BOARD_LOG_DIR` 可指向某一次整板或整个 logs 目录——改套件不会让文档变红，
   这在本仓库反复发生过；没跑过整板时这一项在主检出自己跳过并说明，但在 worktree 里缺日志判红——`.build-bin/`、`.bneck/` 是 gitignore 的 dot 目录、不随 worktree 生成，那个检出**永远**跑不出整板日志，静默 skip 等于给一条只跑了主检出零头套件的命令盖绿灯；`--selftest` 也一样 fail-closed，没有注入目标时它什么都没验过，不能报「注入自测 OK」；要在 worktree 里复绿，去主检出跑，或设 `BOARD_LOG_DIR=<主检出>/.build-bin/logs`；绝不拿记忆里的数当真相；名字不挨着也算（README 那条超长清单里每个「(…; 42 assertions)」归给行内它前面最近的套件名）；而闸门自己也要证明拉得响——`--selftest` 把八份文档里每个复述的数字 +1 注入临时副本，三条归属规则必须都红）。
   **数字不再靠手钉**：`--renail` 用同一份归属结果（生成与判红只留一份实现）把被复述的数字回写成板子真值，只动数字、句子一字不动，落盘前先在内存里重扫一遍确认 drift=0。
   四种情况直接拒写、原文一个字节都不动：读不到板子日志（主检出也退 1 —— 对着一份没改动过的树说「已钉回」比报错更坏）、回写点落在 `pass=0` 的 SELF-SKIP 阶段（那个数不是真值）、同一个数字被两条规则归给不同套件（归属含糊，宁可交人工）、回写要动到数字以外的字符。
   `--renail-selftest` 把「注入 → 钉回 → 判绿 → 逐行只允许数字在动 → 无日志时不写一个字节」五件事一起证，doccheck §6 每次都带上它，只动临时副本、不碰仓库里的文档。
   **另一半方案为什么不做**（报告 L3）：另一个候选是「把 `.build-bin` 的脚本清单纳入跟踪 + 一个 bootstrap 生成骨架」。它要跟踪的正是仓库边界明令不跟踪的东西（`.gitignore` 顶部的 `/.*/`，自提交 `0d11cf3` 起 `.build-bin/`、`.bneck/` 只活在磁盘上），而清单按构造就漂：本轮实测同一个 `.build-bin/` 里顶层 165 个文件（151 个是脚本）、`logs/` 内却是 2999 个文件（130 趟整板），跟踪前者要在每次加脚本时改清单，跟踪整目录等于把日志产物拉进跟踪面。已选的是另一半——看不见就说看不见：§6 在 worktree 里缺日志直接判红，并给出 `BOARD_LOG_DIR=<主检出>/.build-bin/logs` 这条出路；`--renail` 在同一条路上也是拒写而不是空跑。
   退出码 0 才算收工。

## Repo Wiki（`.qoder/repowiki/`）同步

上面八份文档在仓库内、随代码走；Qoder 的 Repo Wiki 是 IDE 另生成的一棵中文站（正文 `.qoder/repowiki/zh/content/**.md`），**不在 git 仓库里**（仓库根是 `grovefs/`，Wiki 落在其上一级 `.qoder/`）。

- **别指望 IDE 自动更新它。** 提交驱动的增量重绑「打开的工作区文件夹」：本工作区根 `/data/grovefs` 不是 git 仓库，IDE 据此把 Wiki 归到魔术分支 `Q0DeR-MaG1C-BrAnCh-Fo2-NoN-GiT-Or-No-C0MmIt`（非 git / 无提交），元数据基线 `last_commit_id` 恒为全零、增量任务表 0 行 —— 自动重扫从未武装。真要让自动更新生效：① 把 `grovefs/`（含 `.git` 那层）作为工作区打开；或 ② 在 IDE Wiki 面板手动「重新生成」以重置基线。二者都是 IDE 侧动作，改代码不触发。
- **过渡期用检查器收口**（像 doccheck 之于八份文档）：

  ```bash
  bash skills/grovefs-docs/scripts/wikicheck.sh   # 退出码 0 = wiki 与代码事实一致
  ```

  它拿代码 `--help` 真值对账 Wiki：§2a 数据面每个 `mount`/`data-server` 长选项必须在 Wiki 有提及（新旋钮没同步即失败，自维护）；§3 命中写死 stripe 尺寸 / 旧握手 `val=0` 等失效口径；§3b 核心页须体现统一布局键与 `member-id`。§2b 幽灵参数与 §1 自动更新诊断均信息项、不纳入退出码（Wiki 是生成散文，锚点/负空间句假阳性多）。新增特性时顺手往 §3 的 `RXS/WHYS` 补一条旧口径模式。

## 硬边界

- 只改文字与格式，**不改行为描述的事实**。拿不准某句是不是当前行为，去读源码或跑命令，不要靠猜补全。
- 不为「读起来顺」删掉限制、拒因、单位、测量条件。
- 不新增实测以外的数字，不给没跑过的命令贴「真实回显」。
- **口径级删除/替换写进 `docs/adr/`，不写进正文**：八份文档只陈述当前行为；「以前有什么、为什么删、否决了什么、代价多大、现在哪条断言钉住它」进 ADR（现有 `0001-manager.md`、`0002-no-local-mount.md`、`0003-treedb-address-identity.md`、`0004-treedb-load-aware-placement.md`、`0005-write-path-blocking-budget.md`、`0006-view-sharding.md`），正文只在相关章节留一句指向它。这样文档永远不描述不存在的开关，而动因不会被改写历史洗掉。
