# ADR-0009 · 一帧的 panic 只该终结这一帧：epoll 挂载面的帧级故障隔离

| 项 | 内容 |
| --- | --- |
| 状态 | 已实施（代码 `4419796`，2026-11-28；本份同时补上它自己记下的那句「每帧一次 `catch_unwind` 的吞吐代价**未测**」——实测于 2026-11-29，见 §4） |
| 日期 | 2026-11-29 |
| 前序 | `f7592c9` 把挂载面/治理面改成「2 条 epoll 循环收帧 + `GROVEFS_META_WORKERS`（默认 8）条 worker 跑后端调用」。那次改动明确记下的前置条件是**请求处理本身是阻塞的**，ADR-0005 把其中的无界阻塞改成有界。本份管另一件事：一帧里抛出 panic 时，这个平面该变成什么形状。当时的 `Pool::serve` 只有一个 `Err` 视同断连的语义，panic 没人接 |
| 实现 | `src/remote/meta/epoll.rs`（`guarded` 及其 `FRAME_PANICS` 计数、`locked` 的 `unwrap_or_else(\|e\| e.into_inner())`、`Pool::serve` 的每帧调用点、那一行点名 op/fd 的诊断）、`src/remote/meta/server_ext.rs`（`frame_panics_report`，随 `store.info` 的 `framePanics` 发出） |
| 验收 | 单测 4 条：`a_panicking_frame_is_caught_counted_and_confined`、`a_panic_while_holding_a_lock_does_not_poison_the_plane`、`panic_payloads_reach_the_log_as_one_line`、`the_plane_keeps_serving_after_one_connection_panics`（最后一条起真实事件循环，断「一条连接炸、其余连接照常应答」）。整板 **40 段 / 1720 断言 / RESULT: GREEN**（`.build-bin/logs/20261129-093740`），其中 `unit` 段的 lib 二进制 `running 357 tests` 全绿。这四项在 2026-11-29 于健康盘逐条复跑过：`cargo test --release --lib -- remote::meta::epoll::tests` → **4 passed / 0 failed**（0.20s）；`--lib` 全量在 `--features treedb` 档 **357 passed / 0 failed**、默认档 **344 passed / 0 failed**（差的 13 条是 treedb 门控的）。那次满盘时报过的一条 FAILED 属环境假红，见 §4 末。§4 的 A/B 量具是**临时检出里的探针**，未入库，理由见 §4 末 |

## 1. 决策

1. **每一帧的派发过一层 `catch_unwind`**（`guarded`）。`Err` 与 panic 走同一条收尾：断这条连接（`h.kill()`），worker 回到 `for job in r` 取通道里的下一个请求，进程不退、平面不停。
2. **本文件的每一把 `std::sync::Mutex` 都经 `locked()` 取**，`PoisonError` 一律 `into_inner()` 放行。只接住 unwind 而不管毒，等于让一次 panic 变成整平面停摆。
3. **接住必须留痕**：一行 `eprintln!` 点名 op、fd 与累计序号，panic 文本原样跟在后面；累计次数进 `store.info` 的 `framePanics`。日志与计数器说的是同一批事件，任一处对不上另一处就说明量具有问题——「吞掉 panic 让它不可见」是本份明确否决的形状。

## 2. 为什么这层不是可选的

worker 池是这套形状里唯一的执行资源，两种失败都直接对使用者：

- **worker 死掉**：它那条 `mpsc::SyncSender` 通道里排着的请求再没人取，那些连接会等一个永远不会来的应答。现象是「**部分挂载永久挂起**」，不是「服务报错」——挂起的挂载不产生错误码，运维只能从「没人应答」反推。
- **panic 发生在持锁期间**：`std` 会把锁标毒，之后**别的连接**取同一把锁也 panic。一条连接的故障就此放大成整个平面故障，而放大系数正是这套形状想消灭的东西（它换掉的是「每连接一条线程」）。

两半都要：`guarded` 让 worker 活着，`locked` 让毒化不传染。只做一半的形状在单测里会被另一条用例抓住，所以四条用例分别钉「接住且记账」「毒不传染」「诊断单行」「真实循环里其余连接照常服务」。

## 3. `into_inner()` 凭什么安全，以及它的边界

本文件的锁保护的都是**容器与位标**：`Shared::conns` 是 `HashMap<fd, (id, Arc<Conn>)>`，`Conn::inner`/`Conn::buf` 是队列加几个布尔/时刻，`dirty` 是 `Vec<RawFd>`。每个临界区是一次 O(1) 进出或一次赋值，没有「中途失败就不算完成」的跨语句不变量。于是半程状态在这里的定义就是「某条队列多/少一项」，而那种状态在并发下本来就合法（另一条线程随时可能刚 push 完）。真需要原子多步的地方（引擎往返、放置行改写）不在这层，它们返回 `io::Result` 并自己回滚。

**边界（必须连着读）**：这不是一条通用规则，只对上述容器成立。判据是「这把锁保护的不变量会不会被半程状态破坏」，而不是「代码写起来方不方便」。新增持锁点时先答这一句，答案变了就不能再走 `into_inner()`；`epoll.rs` 头部注释即该判据的记录处。

## 4. 每帧代价的实测（本份补上的那块）

量具：两个从同一 HEAD 切出的临时检出，`after` 原样，`before` 只把 `Pool::serve` 里那一行换成绕过 `guarded` 的直调（`if !(step)(rt, &h, op, &body).is_ok()`），两者除这一处逐字节相同；各自独立 `CARGO_TARGET_DIR`，`--release`。主机 128 核，测量期间整板已结束、无其他负载。

**① 隔离层自身的净代价**（同一构建内对照，n=2 000 000/趟，两树各 3 趟——代码相同，用来证明两棵构建可比）：

| 量 | 中位 | 范围 |
| --- | --- | --- |
| 走 `guarded` | 12.43 ns/帧 | 11.83–12.93 |
| 直调同一个闭包 | 7.73 ns/帧 | 7.72–7.73 |
| **差值（即 `catch_unwind` 一帧的代价）** | **4.70 ns/帧** | 4.10–5.20 |

**② 端到端 A/B**（`M_GETATTR`：8 条连接各挂自己的视图，即 8 份独立 SQLite 存储，避免跨连接锁串行污染；每连接 200 000 次串行请求，两道栅栏只量稳态窗口；两臂交错各 7 趟）：

| 臂 | 中位 µs/次 | 均值 | sd | 中位 kops/秒（聚合） |
| --- | --- | --- | --- | --- |
| 带隔离层 | 8.214 | 8.355 | 0.659 | 121.7 |
| 绕过隔离层 | 8.143 | 8.039 | 0.642 | 122.8 |
| 差 | **+0.071 µs（+0.87%）** | 均值差 +3.9%，SE 0.348 ⇒ t=0.91 | | −0.9% |

**③ 参照列**（同一二进制、`GROVEFS_META_THREADS=1` 退回每连接一线程，3 趟）：4.374 µs/次（4.336–4.458）、228.6 kops/秒。

结论三条：

1. **隔离层不该因为性能顾虑被关掉**：4.70 ns/帧，占一次 epoll 往返（8.14 µs）的 **0.06%**；端到端 A/B 分辨不出它——中位差 +0.87%，而单趟抖动的 sd 是它的 9 倍。均值差 +3.9% 落在 t=0.91 上，不构成证据。
2. **样本数不足时 A/B 会给假差值**：先跑的 3 趟试跑给出 8.637 对 7.630（+13%，看着像真代价），7 趟交错后塌回 0.9%。这个数字本身就是本仓「三连跑取中位」纪律的理由，写在文档里比写结论更有用。
3. **参照列说的不是隔离层**：绕过它也是 8.14。epoll 面在「8 条连接各自串行一问一答」这个形状上比线程面**慢 ≈3.77 µs/次（+86%）**——那是「循环收帧 → 通道 → worker → 写队列 → eventfd 叫醒循环」这几跳的成本。epoll 面的立足点是每连接的内存/fd 形状（挂上不写的挂载从「一条 OS 线程 + 栈」变成「一份缓冲区」，见 docs.html §架构），不是单请求延迟；这一列只在该形状下测过，更宽并发与真实挂载负载**未测**。

**量具为什么不入库**：探针测试若进 `tests/`，它会成为第 41 段并被文档的套件计数钉住，而它是按需跑的 A/B，不是门禁。两棵临时检出留在
gitignore 的 dot 目录里（`.tmpedit/fc-after`、`.tmpedit/fc-before`，各自 `--detach` 自同一 HEAD），target 目录同理
（`.tmpedit/tgt-fc-*`），复现就是三步：

```bash
cd .tmpedit/fc-before   # 这一棵只改了 Pool::serve 那一行，绕过 guarded
GROVEFS_META_THREADS=1 cargo test --release --test frame_guard_ab -- --ignored --nocapture   # 参照列
cargo test --release --lib -- a_frame_guard_costs --ignored --nocapture                      # 微基准
```

三处已知的环境坑，本轮都踩过：`/tmp` 满时 `cc` 编不过 bundled sqlite（用 `TMPDIR=<数据盘>` 绕过）；`doccheck.sh` 的中间产物写死在 `/tmp/`，满盘时 §2 的 `grep` 报「写错误」而 §6 的两行自测**整行消失**，退出码反映的是环境故障而不是文档状态——判读之前先确认 `/tmp` 可写，或者把中间产物引到数据盘。同一件事也会把单测打成假红：`the_plane_keeps_serving_after_one_connection_panics`（起真实事件循环的那条）在 `/` 100% 满时报 FAILED，而盘修好后同一条命令 4 条全绿——见到这条红先 `df -h /`，再谈回归。

## 5. 运维可见面

- 一行诊断（单行，遵守 §7 形状约束那批守卫）：`meta epoll: frame op=<op> on fd <fd> panicked, connection dropped (caught #<n>): <panic 文本>`。序号让两次独立故障在同一份日志里可分辨，panic 文本不被吞掉。
- `store.info` 的 `framePanics` = 本进程接住次数；非 `native` 或非 Linux 构建里这个键是 `null`，那类构建根本没有 epoll 面。
- A/B 出口：`GROVEFS_META_THREADS=1` 退回每连接一线程。那一面没有帧级 `catch_unwind`：一条连接的 panic 只结束它自己那条线程，而它跨连接共享的状态经 `parking_lot::Mutex`/`Condvar`（**没有中毒语义**，guard 随栈展开释放），所以其余连接不受影响。代价换到了每连接一条 OS 线程的内存上。

## 6. 未做（负空间）

- **fd 撞满时能否优雅拒绝**仍未复测。docs.html 那段讲 `LimitNOFILE` 的句子保留着这条未测标注，本份关掉的是「panic 放大成平面故障」那条路，两件事不是一件。（此条已于 2026-11-29 由 `docs/adr/0010-fd-ceiling-refusal.md` 闭合：实测形状是「连上后永久静默挂起」而不是崩溃退出，拒绝手法与它的边界立在那一份里。）
- **循环线程自身没有同构的隔离层**。`guarded` 只包 worker 侧的帧派发；accept / 读帧 / 切帧 / 写队列 flush 仍在循环线程里直接跑，那里抛出的 panic 会让该循环退出（剩下的循环继续服务，落在死循环上的连接停摆）。没做的原因：那不是一个「连接的形状」——循环线程一崩，`EventLoop` 的 fd 表与 wake 对本身就不一致，接住 unwind 后继续跑比退出更难证明；要补的是「循环退出后由谁重开」，那是另一份决策。（此条已于 2026-11-29 由 `docs/adr/0011-epoll-loop-panic-isolation.md` 关掉：难点在「把损伤范围按 fd 收口」——一条连接的全部状态就是那个 fd 名下的 `Conn`，`retire` 本来就是唯一把两份表与订阅登记一起摘掉的入口，所以接住之后不需要猜一致性。而本条后半那句「循环退出后由谁重开」在 0011 里仍然明确不做，理由写在 0011 §6.1。）
- **本份的论证只覆盖 `epoll.rs` 那几把 `std::sync::Mutex`**。服务端跨连接共享的状态走 `parking_lot`（`src/remote/meta.rs` 顶部；`shard.rs` 的池同理），那里没有中毒语义可谈；而仓库里仍有别处用 `std::sync::Mutex`（`src/bwlimit.rs`、`src/du.rs`、`src/web.rs`、`src/remote/server.rs`、`src/meta/engine.rs`、`src/control_remote.rs`），那些站点本份**没有**逐把审过半程状态。日后若把 `std::sync::Mutex` 引进跨连接的新共享点，§3 那句判据要重新答一遍，不能引用本份当作通行许可。
