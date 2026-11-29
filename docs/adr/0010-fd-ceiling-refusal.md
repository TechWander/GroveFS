# ADR-0010 · 撞满 fd 上限时把连接取出来拒掉：一只预留 fd 的换法、它的三次失效与边界

| 项 | 内容 |
| --- | --- |
| 状态 | 已实施（2026-11-29）。关掉 ADR-0009 §6 第一条点名留下的「fd 撞满时能否优雅拒绝仍未复测」，并把 docs.html §5.4 警告框里那两句（「撞满时服务端**崩溃退出**而非优雅拒绝（已知边界）」「那**尚未复测**」）换成实测陈述 |
| 日期 | 2026-11-29 |
| 前序 | `LimitNOFILE=65535` 是运维侧的修法，docs.html §5.4 早已写明；本份管的是**修法没生效时**服务端该是什么形状。ADR-0009 关掉的是一帧内 panic 放大成平面故障那条路，与「资源预算花完」不是一件东西：前者的失败在应用里，后者的失败在 `accept` 之前，应用连出错的机会都没有 |
| 实现 | `src/remote/meta/server_ext.rs`（手法归属地：`FD_REFUSALS`/`SPAWN_REFUSALS` 两枚计数、`RESERVE` + `claim_reserve`/`refill_reserve`、`accept_window`、`rst`、`over_fd_limit`、`refuse_over_limit`、`spawn_conn`、`handle_meta_conn` 的 `try_clone` 分支、`store.info` 的 `fdRefusals`/`spawnRefusals`、`mod refusal_tests` 3 条单测）、`src/remote/meta/epoll.rs`（`accept` 的 `EMFILE`/`ENFILE` 分支、`reject_over_limit`、`Conn::force_close` 复用 `rst`）、`tests/fd_pressure.rs`（两面各一条，进门禁）、`tests/conn_churn.rs`（`#[ignore]` 的连接成本参照列） |
| 验收 | `tests/fd_pressure.rs` 两条按面各钉五段期望（进程活着 / 已建立连接仍应答 / 撞墙后必须是**有界的明确失败** / 释放 fd 后恢复 / 每笔拒绝留一行日志且最大序号==行数），另加 `server_ext::refusal_tests` 3 条单测：默认档 **344 → 347**、`--features treedb` 档 **357 → 360**，两档当轮全绿。整板与 `doccheck` 读数见 §5 末 |

## 1. 决策

1. **fd 预算花完时，新连接必须被取出来再拒掉**：付掉一只预留 fd 换一次 `accept` 的机会，取出来的 socket 挂 `SO_LINGER{on,0}` 立刻 `drop` → 对端拿到 `ECONNRESET`，然后补回预留。留在 backlog 里不动不是「温和」，是「永久挂起」（§2）。
2. **一次拒绝 = 一次计数递增 = 一行 stderr**，日志里 `refused #<n>` 的 `n` 就是计数器当时的值。与 ADR-0009 对 `framePanics` 立的同一条纪律：两处互相印证，对不上就说明量具或计数器有 bug。`tests/fd_pressure.rs` 把「最大序号 == 行数」写成断言，而不是留给人查。
3. **预留全进程一只（`RESERVE`），取用必须占住 `accept_window`**。这是本份真正的技术内容，三次失效史见 §3。
4. 手法只有一处（`server_ext`），epoll 面与每连接一线程面各自接线：两条 accept 路径撞墙的位置不同，只在 `accept` 处接不够（§3 末）。
5. `thread::spawn` 起不了线程也走同一条形状（`spawn_conn`）：RST + `spawnRefusals` + 一行日志，循环不退。`thread::spawn` 在分配失败时是 **panic**，而 panic 在 accept 循环线程里等于整个平面消失（ADR-0009 §6 第二条记的正是这个缺口）。

## 2. before：文档里那句「崩溃退出」是错的

量具 `tests/fd_pressure.rs`：`RLIMIT_NOFILE` 在 `pre_exec` 里压到 128（等价于 unit 文件的 `LimitNOFILE`），真实 TCP + `M_OPEN` 握手 + 一次 `getattr`，一条一条把服务端 fd 吃干净，每笔请求的等待预算 5 s。同一轮里用 `GROVEFS_BENCH_BIN` 换服务端二进制取 before（`134dab3` 的产物，`strings` 里查不到 `fd limit reached, connection reset` 这一句，md5 `dc77d456…`），其余完全相同。

| 面 | before（`134dab3`） | after（本轮） |
| --- | --- | --- |
| epoll（默认，2 条循环） | `attempts=86 held=85 alive=true wall_at=5.2s`，第 86 笔 = **`NO ANSWER WITHIN 5000ms (silent hang)`**；stderr 只有 `meta accept failed: Too many open files (os error 24) (fd limit; raise LimitNOFILE)`，`refused #` 行数 **0** | `attempts=85 held=84 alive=true wall_at=0.9s`，第 85 笔 = **`Connection reset by peer (os error 104)`**；`refused #` 行数 **6**、最大序号 **#6**；释放后 `after_release=Ok` |
| 每连接一线程（`GROVEFS_META_THREADS=1`） | `attempts=46 held=45 alive=true wall_at=0.9s`，客户端确实拿到 `Connection reset by peer`，**但那是把带未读数据的 socket 关掉的副产物**：`refused #` 行数 **0**，服务端从没说过「我拒了」 | `attempts=46 held=45 wall_at=0.9s`，同一个 reset，`refused #` 行数 **6**、最大序号 **#6**；释放后 `after_release=Ok` |

三条结论：

1. **进程不退**（`alive=true`，两面都是）。docs.html 那句「崩溃退出」在本项的现场测不出来，因为它不成立。那句断言当时的现场没有留下是哪一面、哪一条路径的证据（同一句里给的是 meta-server ≈180 / data-server ≈470 两个数），本轮只在 meta-server 两面上测；data-server 的 fd 撞满未测（6.5）。
2. **默认面的真实形状是永久静默挂起**：内核已经替应用做完三次握手，连接停在 backlog 里电平触发地可读；不取出来既不进展也不报错，客户端唯一的信号是超时。5.2 s 撞墙 vs 0.9 s 撞墙，差的就是这一笔超时预算。
3. **线程面的 reset 不算承诺**：形状碰巧对，但没有任何一处说出原因，运维只能从「客户端连不上」反推——本项要消灭的正是这种反推。

## 3. 手法：为什么必须付一只 fd，以及三次失效

`EMFILE` 意味着进程已经持有它被允许持有的全部描述符：**没有号码可以放这条新 socket**，所以 `accept` 本身都做不了。解法是提前攥着一只不用的 fd（`/dev/null`，只读，不阻塞、不花钱），需要时付掉它换一次 `accept`。付的时机与付给谁，是三次失效的全部内容：

1. **第一版：socket 还活着时补预留**。`refuse_over_limit` 里 `open_reserve()` 排在被拒 socket 的 `drop` 之前 → 那一刻进程仍然满员 → 预留永远补不回（`RESERVE` 停在 `-1`）。实测只成功拒掉 2 笔，之后退回 §2 的挂起形状。修法是顺序：`rst` → `drop(sock)` → 补预留。
2. **第二版：每条循环各持一只预留**。两条循环共享同一笔 fd 预算，A 的预留会被 B 的一笔**合法** `accept` 花掉，而花掉的号属于一条活连接，还不会回来。实测 `attempts=86 / held=85 / NO ANSWER WITHIN 5000ms`，`refusal lines=2`；同一份代码另一次跑到 9 行——这不是必然失效而是竞态，因而更糟。
3. **第三版：进程级单只预留（`RESERVE: AtomicI32` + `claim`/`refill`），但没有窗口**。问题从「谁的预留」变成「谁拿到腾出来的那个号」：`close(预留)` 到 `accept4` 之间全进程恰好空出一个描述符号，而 `accept` 不是唯一想要号码的东西——**同一条 listener 上另一条循环的普通 `accept4` 就能抢走它**，抢到就是一条活连接，预留有去无回。实测 `attempts=86 held=85 refusal lines=5`，5 笔之后仍是挂起。
4. **收口：`accept_window`**。普通 `accept` 为一次系统调用占住这把锁，拒绝为整段 `claim → close → accept → RST → drop → refill` 占住它，于是腾出来的号必然回到预留手里（窗口内补 `open("/dev/null")` 必成）。两面各连跑三次读数完全相同（85/84/#85 reset/6 行/#6；46/45/#46 reset/6 行/#6），这才敢说稳。

**两面撞墙的位置不同**，所以手法接了三处：epoll 面每连接 1 fd（墙在 `accept4`）；每连接一线程面每连接 **2** fd（handler 要把 socket `try_clone` 一份给 `BufReader`，墙在 `handle_meta_conn` 里，`accept` 反而是成功的）；治理面同 socket 读写只占 1 fd（墙在 `accept`）。只在 `accept` 处接线的版本实测 `refusal lines=0` ——线程面一笔都拒不出来，就是 §2 第 3 条那个形状。

## 4. 性能门：accept 路径上多了一把 mutex

改动落在「一条新连接从 `connect` 到第一个应答」这条路上，稳态帧循环一行没动，所以代价按**新连接成本**问。量具 `tests/conn_churn.rs`（`#[ignore]`，按需跑，不是门禁）：三档形状各 7 趟（第一趟丢弃：实测头一趟 8 路并发是 212 µs/连接、后面六趟 54–63 µs，极差撑到 158 µs 会让参照列自己不可用），两臂只换服务端二进制、其余相同，交错各跑 2 次。单位 µs，格式 `第 1 次 / 第 2 次`，方括号内是该次 7 趟的极差：

| 档 | before（`134dab3`） | after（本轮） |
| --- | --- | --- |
| 串行新连接（300 条/趟） | 333.87 / 330.26（80.52 / 123.43） | 339.14 / 337.32（55.20 / 50.54） |
| 8 路并发新连接（8×40/趟） | 57.02 / 59.98（13.60 / 6.14） | 57.17 / 60.34（10.96 / 11.46） |
| 稳态 `getattr`（20 000 次/趟） | 66.615 / 66.523（11.568 / 9.316） | 65.692 / 69.309（2.639 / 8.966） |

结论：**三档都分辨不出**。串行档 after 高出的 5–9 µs（≈+1.9–2.7%）小于同一臂内两次的自身极差（50–123 µs），而并发档差 0.15/0.36 µs；稳态档两臂互有高低（before 一次 66.6、after 一次 65.7），不构成方向性证据。这把锁的合理预期本来就是「每连接一次无竞争 mutex」，量不出代价与它不相符——**注意这不等于「没有代价」**，而是「代价小于本量具的分辨力」；真要分辨，得把串行档换成不握手、只 `connect`+`close` 的空转档，本轮没做（§6）。

## 5. 运维可见面

- 拒绝的日志（单行，点名原因与序号）：`<plane>: fd limit reached, connection reset (refused #<n>; raise LimitNOFILE)`，线程面 `plane` 是 `meta`/`control`，epoll 面是 `meta epoll:`；起不了线程是另一行 `cannot start a connection thread (<errno>)`，进 `spawnRefusals`。
- 后备行：`accept failed: Too many open files (os error 24) (fd limit; raise LimitNOFILE)`。**出现它就说预算已经紧到连预留都补不起**（或那一刻真的一条都没排进来）——这时唯一有效的动作还是 raise `LimitNOFILE`，本手法不假装能替代它。
- `store.info`：`fdRefusals` / `spawnRefusals` 两个计数。两个面共用同一枚计数，因为要回答的问题是「这台进程拒过没有」，不是「哪条循环碰上墙」；同理它们不衡量可用性——拒掉的每一笔仍然是被拒的客户端，能被读出的是**失败形状**。
- 门禁读数（本项合入前实跑）：整板 `.build-bin/logs/20261129-130719`（`FEATURES_TREEDB=1`）**RESULT: GREEN**，40 段、1720 条断言；`unit` 段 lib 二进制 `running 360 tests` 全绿，`tests/fd_pressure.rs` 两面 **2 passed**（3.03 s，已进门禁），`tests/conn_churn.rs` 作为 `#[ignore]` 参照列不计入门禁。`doccheck.sh` RC=0 / drift=0 / `selftest` 与 `renail-selftest` 两行 OK。

## 6. 固有边界与未做（负空间）

1. **补不出号码时就退化成日志**。所有 fd 都被活连接钉住、且没有任何东西被关闭，`refill_reserve` 打不开 `/dev/null`，此时拒绝回到 §2 的挂起形状——这是手法的边界，写在 `refill_reserve` 的注释里而不是藏起来。判据：`fdRefusals` 不涨，而 stderr 在刷 `accept failed ... (fd limit; raise LimitNOFILE)`。
2. **阻塞 `incoming()` 那条 legacy 路径不能取窗口**（它的 `accept` 停在迭代器里，取锁等于把锁挂在 park 上）。另一条线程可能在窗口里拿走腾出的号，代价是一笔合法连接，下一 tick 的 `refill_reserve` 会拿回预留。本份实测的线程面走的就是这条路（`rt.stop_armed()` 为假，`GROVEFS_META_THREADS=1` 也让两个平面都退回 `incoming()`），只是它的墙落在 handler 的 `try_clone` 而不是 `accept`，所以窗口缺失没机会暴露。**已知未覆盖**：治理面每连接只占 1 fd（同一 socket 读写），它的墙真会落在 `accept` 上，而那台现场本轮没造出来。
3. **不保证公平**：同一时刻排进 backlog 的几条，谁落在窗口里谁先被拒。拒绝的语义是「明确说不」，不是「按到达顺序说不」。
4. **`spawnRefusals` 的路径没被任何测试跑到**。§1.5 那段（`thread::Builder::spawn` 失败 → RST + 计数）在 128 fd / 46 连接的现场不会出现（先撞的是 fd 墙），本轮既没造出线程预算的墙，也没测它。它是形状上的对称补齐，不是实测过的闸。
5. **未测**：PG / treedb 后端下的新连接成本（§4 只测 SQLite 后端）；真实 FUSE 挂载在低 `LimitNOFILE` 下的整机形状（本项测的是 meta-server 的 accept 路径与握手，不是 `cp -r` 那种负载）；data-server 面的 fd 撞满（那里每请求要开 block 文件，墙的位置与手法都不同，属另一份决策）；串行档「只 `connect`+`close`」的空转分辨力（§4 末）。
6. **`docs/adr/0009` §6 第二条（循环线程自身没有同构的 panic 隔离）本份不动**。§1.5 只把 `spawn` 失败这一种循环内错误接住了；`accept`/读帧/切帧/flush 里抛出的 panic 仍会让那条循环退出。（此条已于同日的 `docs/adr/0011-epoll-loop-panic-isolation.md` 闭合：循环侧现在按 fd / 按轮 / 按线程分三层接住，并把接住的次数进 `store.info` 的 `loopPanics`。）

## 7. 被否决的方案

1. **只记日志不取连接**（`134dab3` 的形状）：客户端唯一的信号是超时，运维只能反推。就是本项要消灭的那条。
2. **每循环各持一只预留**：§3.2，实测有去无回，且失效是竞态（同代码 2 行 vs 9 行）。
3. **`listen(fd, 0)` 冲刷 accept 队列**：一次 RST 掉 backlog 里**全部**连接，包括下一秒本可以服务的那些；而且「一行日志对应 N 笔拒绝」直接废掉 §1.2 的记账纪律。可移植性也更差（依赖 Linux 的 accept-queue 语义）。
4. **改 `RLIMIT_NOFILE` 软限留 headroom，撞墙时把软限顶高一位换一次 `accept`**：额度可以替代 fd，但 `setrlimit` 是进程级动作，和运维写在 unit 文件里的 `LimitNOFILE` 抢同一个数，重启后的读数不可预期。本手法不动任何限制，代价是一只 `/dev/null`。
5. **用 backlog 长度或 `SO_INQUEUING` 预判「还剩多少 fd」**：fd 预算同时供 TCP 连接、后端句柄、日志文件、eventfd 使用，队列长度算不出剩余额，判据不存在。
6. **调小 worker 数 / 后端池来省 fd**：把墙往后挪，客户端拿到的形状一个字都不改，且把性能参数变成可用性参数。
