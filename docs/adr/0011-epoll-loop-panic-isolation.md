# ADR-0011 · 循环线程自己也得有闸：epoll 挂载面的四层隔离、`retire` 的顺序与它的代价

| 项 | 内容 |
| --- | --- |
| 状态 | 已实施（2026-11-29）。关掉 ADR-0009 §6 第二条与 ADR-0010 §6.6 留下的「循环线程自身没有同构的 panic 隔离」 |
| 日期 | 2026-11-29 |
| 前序 | ADR-0009 把 **worker 侧**一帧的 panic 关进了一条连接（`guarded`）。本份管另一条线程：循环线程自己跑 accept / 读帧 / 切帧 / 写队列 flush / 超时裁决，一条循环手上压着几十到几百条连接。ADR-0009 当时不做，给的理由是「循环线程一崩，`EventLoop` 的 fd 表与 wake 对本身就不一致，接住 unwind 后继续跑比退出更难证明；要补的是循环退出后由谁重开」。本份的回答分两半：把损伤范围收进「一条连接」，那句「更难证明」就不成立了；而「循环退出后由谁重开」仍然不做，理由在 §6.1 |
| 实现 | `src/remote/meta/epoll.rs`（`LOOP_PANICS` + `loop_panics()`、唯一的记账点 `note_loop_panic`、层 1 `EventLoop::conn_step`、层 2 `EventLoop::round_step`、层 3 `EventLoop::tick`/`tick_inner`、层 4 `spawn` 的线程体 catch、`flush_dirty` 改为按下标走并把没排完的号码放回、`one_dirty`、`retire` 的订阅登记内层 catch + `retire_fd`、`events` 下标取 `min`、5 条用例 + 1 条 `#[ignore]` 代价参照列）、`src/remote/meta/server_ext.rs`（`loop_panics_report`，随 `store.info` 的 `loopPanics` 发出）、`.build-bin/test_web.sh`（把 `store.info` 的四枚失败形状计数钉成板内断言） |
| 验收 | 循环侧用例 **4 → 9 条**（新增 `a_panic_in_a_loop_step_drops_exactly_that_connection`、`a_panic_in_a_round_step_leaves_the_loop_running`、`retiring_still_closes_the_socket_when_the_unsubscribe_step_panics`、`each_loop_panic_moves_the_counter_it_is_logged_under`、`the_plane_keeps_serving_after_the_loop_itself_panics`），另把「真实 `panic!` 的载荷」补进 `panic_payloads_reach_the_log_as_one_line`（§3 末）。lib 单测：默认档 **347 → 352**、`--features treedb` 档 **360 → 365**，两档当轮全绿；`--test-threads=2` 与默认并行各跑一遍同色。before 侧用变异取（§2 说明了为什么不是另一棵树）。整板与 `doccheck` 读数见 §5 末 |

## 1. 决策

1. **按损伤范围分层，而不是一格一层**：
   - **层 1（按 fd）**——`on_readable` / `on_writable` / 脏队列里的单条。这一格的恢复动作是现成的：`retire` 掉那个 fd。日志说 `connection dropped`。
   - **层 2（无单一 fd 归属的一格）**——`accept`（点名 listener fd）、`sweep`。这一格修不了任何状态，只记账并继续，日志说 `round abandoned; the loop continues`。
   - **层 3（整轮 `tick`）**——护「这一轮剩下的事件不再处理」这种粗粒度放弃，兜住层 1/2 没覆盖的格子（唤醒 fd 排空、`events` 下标、停机裁决）。
   - **层 4（线程体）**——护启动本身（`EventLoop::new` 的三个 `?` 之外若真抛了 panic）。日志说 `loop stopped for this port; a restart is not attempted`：这一层只保证退出时留下一行带序号的诊断，**不承诺重开**（§6.1）。
2. **每层只说自己做得到的一句**。`action` 那半句是承诺，不是装饰：层 1 先真把连接收走再写 `connection dropped`，层 2/3 没修任何状态就写 `round abandoned`。把没做的修状态写成做了，比不接住 panic 更难查。
3. **一次 panic = 一次递增 = 一行 stderr**，且计数只有一个入口（`note_loop_panic`）。沿用 ADR-0009（`framePanics`）与 ADR-0010（`fdRefusals`）的纪律：`caught #<n>` 里的 `n` 就是计数器当时的值。
4. **`loopPanics` 与 `framePanics` 分两枚计数**。两种 panic 的损伤面不同（一条连接的应答 vs 一条循环上的所有连接），合成一枚就没法从 `store.info` 分辨是哪一层在炸——与 `fdRefusals`/`spawnRefusals` 分家同一条理由。
5. **`retire` 的顺序成为契约**：两张表先摘（`HashMap::remove` 不分配，不可失败）→ 订阅登记单独包一层 `catch` → `force_close` 一定跑到。这样「接住 panic」不会以「fd 没人关、客户端永久挂起」为代价。测试注入点就摆在订阅登记那一步（§2 第 3 行）。
6. **`flush_dirty` 按 fd 过层 1，并且知道断在哪一格**：它先把本轮要排的号码 `take` 走，所以改为按下标走，中途真炸就把剩下的放回脏队列。这批号码丢了就是「应答压在队列里没人发」，与 ADR-0010 修掉的形状同源。
7. **`epoll_wait` 的返回数取 `min(events.len())`**：下标越界本来是层 3 会接住的一种 panic，但它的判据是一个内核约定，写死比留给闸更便宜。

## 2. before：把三层闸改成直调，同一份用例立刻打红

不是另建一棵树：新用例引用的 `conn_step`/`round_step`/`retire_fd`/注入位在 `297b10b` 上不存在，换产物跑不了。所以 before 是**把同一份文件里那四处 `catch_unwind` 换成直调**（其余逐字节相同），两臂只差这道闸。

| 用例 | before（闸改成直调） | after（本轮） |
| --- | --- | --- |
| 层 1：`a_panic_in_a_loop_step_drops_exactly_that_connection` | **FAILED**，panic 穿出 `conn_step`（`the loop thread blew up while reading a frame`），两份表都没动 | ok：fd 从本循环表与 `Shared::conns` 一起摘掉，对端拿到 `ConnectionReset` |
| 层 2：`a_panic_in_a_round_step_leaves_the_loop_running` | **FAILED**，panic 穿出 `round_step` | ok：记一笔，表长不变（放弃一轮不许假装收走了连接），下一轮照常跑 |
| `retiring_still_closes_the_socket_when_the_unsubscribe_step_panics` | **FAILED**，panic 穿出 `retire`（`the unsubscribe step blew up while retiring fd 45`），`force_close` 没跑到 | ok：订阅登记那一步炸了仍然关 socket，对端拿到 `ConnectionReset` |
| 端到端：`the_plane_keeps_serving_after_the_loop_itself_panics` | **FAILED**，`thread 'meta-loop0' panicked`（循环线程真的死了），随后 `the panicking connection was never dropped: it neither answered nor closed`（等满 10 s） | ok：注入的那条被收走，同端口两条健康请求各拿到 `pong`，`stop()` 后 `join()` 全部正常返回、端口关死 |

同轮计数：**4 passed / 5 failed / 10.08 s**（变异臂），**9 passed / 0 failed / 0.22 s**（合入臂）。第 5 条红（`the_plane_keeps_serving_after_one_connection_panics`，ADR-0009 的老用例）是**变异手法的伪影**：直调改写让 `conn_step` 的恢复段无条件执行（stderr 里那两行 `caught #3 / #4 mutant` 就是它），健康连接也被摘掉。所以这一条不算 before 的证据，本份不为它辩护，只在表外记下。

变异臂读出的那件事仍然成立，而且正是 ADR-0009 §6 记下的形状：**循环侧一次 panic 的代价是那条线程加上它手上所有连接**，端口还 bind 着，客户端既不失败也不进展。

## 3. 为什么按 fd 收口可证，而按整轮收口只能记账

ADR-0009 §6 当时的顾虑是「接住之后 fd 表与 wake 对已经不一致」。按 fd 收口不需要猜一致性：一条连接的**全部**状态就是那个 fd 名下的 `Conn`（`inner` 的队列与位标、`buf` 的半截帧、订阅登记），`retire` 是产品里唯一一处把它们一起摘掉的入口。所以层 1 的恢复动作不是新写的逻辑，是既有逻辑挪到 panic 分支上。

`accept` / `sweep` 没有这种单一归属：它们的产物是一批连接或一批判定。所以层 2 不修状态，只说「这一轮不要了」，而这句话成立的前提是**下一轮会重做**：`epoll_wait` 电平触发，listen fd 的可读条件还在，backlog 没清空；`sweep` 每轮从头算 deadline 与 dying。两者都是「放弃一轮 = 延后 200 ms（`TICK`）」，不是「丢掉一件事」。

`flush_dirty` 是唯一不满足这个前提的一格：`mem::take` 之后那批号码只存在于栈上，unwind 就把它们丢了，而 worker 不会为同一条连接再排一次（应答已经写进队列了）。所以它自己带一步放回（§1.6）。

**本轮自纠的一处**：`note_loop_panic` 第一版收的是 `&(dyn Any + Send)`，调用点写 `&payload`——`&Box<dyn Any + Send>` 能自动 coerce 过去，类型全过，但 vtable 指向**外层 `Box`**，两个 `downcast_ref` 全失败，日志只剩 `<panic payload: neither &str nor String>`。这是端到端用例第一次实跑时暴露的：那行诊断正好出现在被指控「静默」的同一轮输出里。签名改成收 `Box` 本身（调用点无法再传成别的形状），并在 `panic_payloads_reach_the_log_as_one_line` 里补了一条**真实 `panic!` 载荷**的断言——原来三条都是手工 `Box::new(...)`，恰好测不出这种错法。

## 4. 性能门：这道闸每事件多少钱

改动落在**每个事件的处理路径**上（一条请求至少一次 `conn_step("read")`，加上应答侧一次 `conn_step("dirty")` 或 `("write")`），所以两件事分开问。

**① 闸自身的净代价**（同一构建内交错对照，n=2 000 000/趟，3 趟；`guarded` 走 `conn_step` 的一步不炸，`bare` 走同形的 `bare_step` 直调）：

| 趟 | guarded | bare | Δ |
| --- | --- | --- | --- |
| pass0 | 2.235 ns/事件 | 0.771 ns/事件 | +1.464 |
| pass1 | 0.773 | 0.782 | −0.009 |
| pass2 | 0.771 | 0.771 | +0.000 |
| **中位** | **0.773189** | **0.771163** | **+0.002** |

无 panic 的路径上分辨不出（中位差 0.002 ns，即两臂同速；只有最冷的第一趟拉开过 1.46 ns，那是首趟的分支预测与 landing pad 冷启动，不是每次付的钱）。量具在库里（`the_loop_gate_costs_what_a_clean_step_does_not`，`#[ignore]`，不计入板子断言数）。

**② 端到端 A/B**（量具 `tests/conn_churn.rs`，`#[ignore]`，按需跑）：两臂只换服务端二进制——`before` = `297b10b` 产物，`strings` 里查不到 `loop step`（0 次），md5 `6617dcd4…`；`after` = 本轮产物，1 次，md5 `1b4fdc24…`。各 3 次，每次 7 趟取中位，单位 µs：

| 档 | before | after |
| --- | --- | --- |
| 串行新连接（300 条/趟） | 338.31 / 350.10 / 333.68 | 343.65 / 344.24 / 338.00 |
| 8 路并发新连接（8×40/趟） | 59.92 / 61.44 / 61.34 | 59.66 / 58.10 / 58.58 |
| 稳态 `getattr`（20 000 次/趟） | 69.753 / 67.951 / 67.609 | 67.438 / 67.733 / 65.930 |

结论：**三档都分辨不出**。串行档 after 高 0.9–5.3 µs（≈+0.3–1.6%），同一臂自己的两次之差就有 5.4–16.4 µs，而单趟极差 31–40 µs；并发档 before 反而每次都比 after 高 1.3–3.3 µs；稳态档两臂互有高低，无方向性。稳态档尤其要说清：这条路径每请求确实多付了两次 `catch_unwind`，而 ① 测到的是「无 panic 路径上量不出」，端到端 67 µs 里更不可能出现——**这不等于没有代价**，只等于代价小于本量具的分辨力。

**趟间抖动的一个未结形状**：`before` 臂 3 次里有 2 次在 8 路并发档撞上一个 ~176–179 µs 的趟（该次极差因此撑到 118–123 µs，触发了量具自己的可用性判据 → 那两次 `conn_churn` 打红）；`after` 臂 3 次主测都没有，只在被丢弃的暖机趟出现一次（177.50 µs）。n=3 不足以说明它与本改动有关（同一个数值在 `before` 与 `after` 的暖机里都出现过，量级是 3×，形状像一次调度停顿而不是路径变慢），本份记为未结，不拿它当证据也不拿它当结论。

## 5. 运维可见面

- 层 1：`meta epoll: loop step <read|write|dirty> on fd <n> panicked, connection dropped (caught #<n>): <panic 文本>`；恢复时什么都没得收则写 `nothing of ours left to drop`。
- 层 2：`meta epoll: loop step accept on fd <listener> panicked, round abandoned; the loop continues (caught #<n>): …`；`sweep` 没有单一 fd，那段省略。
- `flush_dirty` 的外层：`meta epoll: loop step dirty flush panicked, round abandoned; <N> unflushed fds re-queued (caught #<n>): …`——那行直接说出放回了几个号码，所以「放弃一轮」在脏队列这一格是可以被核对的。
- `retire` 内层：`loop step unsubscribe on fd <n> panicked, subscription entry left behind; socket closed anyway (caught #<n>): …`——出现它说明注册表里留了一项指向已关连接的条目，不是 fd 泄漏。
- 层 4：`meta epoll: loop step thread panicked, loop stopped for this port; a restart is not attempted (caught #<n>): …`。**这行是停机告示**，不是「已恢复」：那条循环从此不再 accept，见 §6.1。
- `store.info` 的 `loopPanics`：与 `framePanics` 同一规则——非 Linux 或无 `native` 的构建报 `null`（那种形状根本没有 epoll 循环可护），`GROVEFS_META_THREADS=1` 下报 `0`（线程面本来就是每连接一条线程，一条 handler 的 panic 只带走那条线程，没有循环可炸）。
- 这四个计数现在都被板子读一次：`.build-bin/test_web.sh` §8 那一段在真实的 SQLite + epoll 部署上登录后调 `store.info`，对 `framePanics` / `loopPanics` / `fdRefusals` / `spawnRefusals` 各钉两条（键存在、值为 `0`）。键名改了或丢了会红；而一次非零读数会意味着**这一轮板子本身**让某条连接挂起、被收走或被拒，却仍然报了 GREEN——那正是这几枚计数要暴露的形状。本轮手写探针的实读（同一套起法，走 `curl` 直连控制台）：`{framePanics: 0, loopPanics: 0, fdRefusals: 0, spawnRefusals: 0, backend: "sqlite"}`，启动横幅是 `mount plane on epoll`。（与本仓惯例一致：`.build-bin/` 整体不在版本里，那段断言与板日志同属台架，不随 `git clone` 带走。）
- 门禁读数（本项合入前实跑）：整板 `.build-bin/logs/20261129-142356`（`FEATURES_TREEDB=1`）**RESULT: GREEN**，43 行全跑（42 PASS + `bench` INFO）、其中 **40 段**打出 `SUMMARY`、合计 **1728** 条断言（上一轮 1720 + 本项给 `store.info` 四枚计数钉的 8 条）；`unit` 段 lib 二进制 `running 366 tests` → **365 passed / 0 failed / 1 ignored**（那条 ignored 就是 §4 ① 的代价参照列）。`build` 段的 clippy 六面（default / native / native,web / remote-only / remote-only,fuse-bridge / treedb）全 `-D warnings` 净。`doccheck.sh`（带 `GROVEFS_RECIPE_DIR` 指到主检出的配方目录）RC=**0** / drift=**0** / stages 40 / assertions 1728 / unit lib 365 / `selftest` 与 `renail-selftest` 两行 OK，docs.html 4520 行结构 0 错。两档单测单独重跑：默认 **352 passed / 0 failed**、`--features treedb` **365 passed / 0 failed**。

## 6. 固有边界与未做（负空间）

1. **不重开循环**。层 4 只保证退出时留下一行诊断。ADR-0009 §6 点名要补的「循环退出后由谁重开」本份仍然不做，理由：(a) 合入后循环因 panic 退出的路径已被层 1–3 挡完，剩下的退出原因是 `epoll_wait` 返回硬错误（`EBADF`/`EFAULT`/`EINVAL`——`ep` 本身坏了），那时重开一条循环要重建 `ep`、重新登记 listener 与 wake，而 `Shared` 里那批 `Handle` 仍指向死循环的 `loop_id`，重启逻辑比闸更难证明；(b) 真正兜住「一台 meta-server 没了」的是 docs.html 的 HA 面（failover 到 standby），不是把一条循环原地复活；(c) 现在这条路径是可观测的：`loop stopped for this port` 或 `loop <id> exited: <errno>` 一行点名，运维有明确动作（换机/查 `LimitNOFILE`）。**已知代价**：线程退出后它 `try_clone` 出来的 `listen_fd` 与 `ep` 不会关（`shutdown` 只在 stop 路径上跑），端口继续 bind、拨过来的人拿到「连上但没人应答」，而这两只 fd 计入 ADR-0010 那笔预算。
2. **`flush_dirty` 的放回那一步没有独立用例**。层 1 已经包住每一格，能走到放回的只剩「恢复动作自己再炸」，而 `retire` 唯一的炸点（订阅登记）已按 §1.5 排在 `force_close` 之前并被内层 catch 挡住。它是兜底，不是被测行为；写在这里而不是假装测过。
3. **`accept` 里未登记的中间态不在层 1 范围内**：`Conn::tune` / `epoll_set` 失败走 `continue`，此时 `TcpStream` 由本栈持有并 `drop`（unwind 同样会 `drop`），fd 有去处；`accept4` 返回号码到 `from_raw_fd` 之间没有可炸的语句。这条不是闸覆盖了它，是它本来就自洽——记在这里是为了下次改动时别把它当已保护区域。
4. **只挡 unwind，不挡 abort**：`panic=abort` 构建、double panic、`Drop` 里未捕获的 panic 仍然整进程消失（本仓 profile 未设 `panic`，默认 `unwind`，所以闸有作用）。锁毒化沿用 ADR-0009 §3 的 `into_inner()` 放行，本份不重开那条判据。
5. **未测**：注入点全在 `#[cfg(test)]`，所以「生产里到底哪里会炸」没有被测过——本份测的是**炸了之后的形状**，不是穷举炸点；data-server / FUSE 面的同类循环不在内（§4 的 A/B 也只测 meta-server 的 SQLite 后端）；PG / treedb 后端下的每事件代价未测。
6. **纯线程面没有本份的对应物**，这是形状决定的（每连接一条线程），不是遗漏。所以 `loopPanics` 在线程面恒为 `0`：它说的是「本进程的循环层没接过 panic」，与「这个部署用的是循环还是线程」无关——后者看启动横幅（`mount plane on epoll (2 loops, …)`）。

## 7. 被否决的方案

1. **只加层 4（线程体 catch）+ 退出后重开一条循环**：panic 时那条循环的 `conns` 表随栈丢掉，重开的新循环不认识任何旧连接——旧连接既不被关闭也不被应答，客户端仍是永久挂起，而 fd 泄漏从「两只」变成「几十只」。层 4 单独存在不如与层 1 并存（现在是并存）。
2. **在每个私有方法入口都加一层 `catch_unwind`**（`read_into`/`take_frames`/`dispatch`/`flush`/`sync_interest`…）：格子数翻几倍，损伤范围仍是「这一条连接」，而恢复动作要重复写在每一格里，漏一处就回到 §2 的形状。一层按 fd 的闸 + 一层按轮的闸已经覆盖同一集合。
3. **把循环里的失败全改成 `io::Result` 并 `?` 上抛**：`?` 只能挡已经预料到的错误，本层的目的是挡住没预料到的炸（下标越界、第三方 `unwrap`、半截帧解析）。两条路不冲突，产品仍走 `Result`。
4. **让 panic 直接掀进程（`panic=abort` 或不接）以换「干净重启」**：把一条连接的故障放大成全平面抖动 + systemd 重启窗口里的挂载挂起；与本仓既有的「一帧只断一条连接」（ADR-0009）、「撞满也明确拒掉、释放出 fd 即恢复」（ADR-0010）两条运维预期都不相符。
5. **`LOOP_PANICS` 与 `FRAME_PANICS` 合成一枚 `panics`**：§1.4，两种损伤面不同，合成就丢掉「哪一层在炸」这个唯一的可动作信息。
6. **给 `sweep` 也按 fd 加层 1**：它的产物是一批判定而不是单条连接，硬套一个 fd 会让日志里的 `on fd <n>` 撒谎（层 2 的 `None` 分支就是为此存在）。
