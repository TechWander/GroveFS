//! 撞满 fd 上限时，meta-server 到底是什么形状——两面各测一次。
//!
//! 文档里挂着一条未复测：`LimitNOFILE` 不够时服务端是「崩溃退出」「静默挂起」还是
//! 「明确拒绝」。这里把答案测出来，并钉住五段期望形状：
//!
//! 1. 服务端进程必须活着 —— 一条 fd 预算撞墙不该是整个 meta-server 的终点；
//! 2. **已建立**的连接必须继续正常应答 —— 撞墙只该影响新请求，不该把在服务中的挂载一起拖死；
//! 3. 撞墙之后的新请求必须是**有界的明确失败**，而不是「连上了但永远没人应答」——
//!    后者正是文档点名要消灭的形状；
//! 4. 释放出 fd 之后必须**恢复**接受新连接；
//! 5. 每一次拒绝都在 stderr 留下一行点名原因的诊断（计数与日志互相印证，缺任一处
//!    就说明量具有问题）。
//!
//! 量法：`RLIMIT_NOFILE` 在 `exec` 之前压到 [`LIMIT`]（等价于 unit 文件里的
//! `LimitNOFILE`），客户端走真实 TCP + `M_OPEN` 握手 + 一次 `getattr`，一条一条把服务端
//! 的 fd 吃干净。每段现场都 `println!` 出来，读数进 ADR 而不是只留个绿。
//!
//! 两面都测：默认档是 epoll（`LOOPS = 2` 条循环 + worker 池），`GROVEFS_META_THREADS=1`
//! 退回每连接一线程。两条 accept 路径撞墙的位置不同（`accept4` 对 `incoming()`），
//! 对客户端必须是同一个形状。

use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use grovefs::meta::{MetaProvider, MetaStore, ROOT_INO};
use grovefs::remote::meta::RemoteMeta;

/// 给服务端的 fd 上限：够它正常起来（监听 + 两份 SQLite + 若干条连接），又够在
/// 几十条连接内撞墙。
const LIMIT: u32 = 128;

/// 单次请求的等待预算。撞墙后的形状必须在这条线内给出答案，否则就是「永久挂起」。
const BUDGET: Duration = Duration::from_secs(5);

/// 整个撞墙过程的时间上限：一条一条握手，每条最多吃 [`BUDGET`]，正常应该远不到。
const WALL: Duration = Duration::from_secs(90);

/// stderr 里那行拒绝诊断的锚点。两面各写自己的一条，共同点是 `refused #<n>`。
const REFUSAL_MARK: &str = "refused #";

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

/// 撞墙现场用哪个 `grovefs` 二进制起服务端。默认是本轮构建的那个；设成另一个编译产物
/// 就得到同一轮、同一量具下的 before 读数（`GROVEFS_BENCH_BIN=/path/to/head/grovefs`），
/// A/B 两栏的数字因此可以出自同一次实跑。
fn server_bin() -> PathBuf {
    match std::env::var_os("GROVEFS_BENCH_BIN") {
        Some(v) => PathBuf::from(v),
        None => PathBuf::from(env!("CARGO_BIN_EXE_grovefs")),
    }
}

/// 以低 fd 上限拉起一个真实的 `grovefs meta-server` 子进程。
/// `thread_plane` = true 走 `GROVEFS_META_THREADS=1`（每连接一线程），false 走默认 epoll。
fn serve(port: u16, base: &Path, thread_plane: bool) -> Child {
    for view in ["alice", "bob"] {
        drop(MetaStore::open_sqlite(base, view, false).unwrap());
    }
    let log = std::fs::File::create(base.join("meta.log")).unwrap();
    let err = log.try_clone().unwrap();
    let mut cmd = Command::new(server_bin());
    cmd.arg("meta-server")
        .arg("--meta-dir")
        .arg(base)
        .arg("--listen")
        .arg(format!("127.0.0.1:{port}"))
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err));
    if thread_plane {
        cmd.env("GROVEFS_META_THREADS", "1");
    }
    // SAFETY: fork 之后、exec 之前只调一次 `setrlimit`——不分配内存、不取锁、
    // `setrlimit` 本身 async-signal-safe，是这个闭包里唯一的动作。
    unsafe {
        cmd.pre_exec(|| {
            let lim = libc::rlimit {
                rlim_cur: LIMIT as libc::rlim_t,
                rlim_max: LIMIT as libc::rlim_t,
            };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().expect("spawn meta-server")
}

fn wait_listen(port: u16, child: &mut Child) {
    for _ in 0..200 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        if child.try_wait().ok().flatten().is_some() {
            panic!("meta-server exited while starting");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("meta-server never listened on {port}");
}

/// 一次完整握手 + 一次 `getattr(ROOT)`，在 [`BUDGET`] 内给出结论。
/// `Err` 的文本区分三种形状：连不上/被重置（明确拒绝）、连上了没答案（静默挂起）、
/// 后端报错。线程隔离是必须的——本项要断言的正是「会不会永远不返回」。
fn ask_once(port: u16, view: &str) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let view = view.to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r: Result<(), String> = (|| {
            let m = RemoteMeta::new(&addr, &view).map_err(|e| format!("connect/handshake: {e}"))?;
            // `getattr` 走 `MetaProvider`：`None` 就是这一笔读没拿到答案。
            m.getattr(ROOT_INO)
                .map(|_| ())
                .ok_or_else(|| "getattr: None (read failed)".to_string())
        })();
        let _ = tx.send(r);
    });
    rx.recv_timeout(BUDGET)
        .map_err(|_| format!("NO ANSWER WITHIN {}ms (silent hang)", BUDGET.as_millis()))?
}

/// 一条握过手、留在服务端占着一只 fd 的连接。
fn hold(port: u16, view: &str) -> Result<RemoteMeta, String> {
    RemoteMeta::new(&format!("127.0.0.1:{port}"), view).map_err(|e| format!("{e}"))
}

/// 撞满之后：进程活着、老连接还答、新请求给明确失败、释放后恢复、每笔拒绝留一行日志。
///
/// `thread_plane` 决定走哪条 accept 路径；两面的期望完全相同。
fn run_shape(thread_plane: bool) {
    let face = if thread_plane { "threads" } else { "epoll" };
    let dir = tempfile::Builder::new()
        .prefix(&format!("grovefs_fdlimit_{face}_"))
        .tempdir()
        .unwrap();
    let base = dir.path();
    let port = free_port();
    let mut child = serve(port, base, thread_plane);
    wait_listen(port, &mut child);

    let mut held: Vec<RemoteMeta> = Vec::new();
    let mut refusal = String::new();
    let mut attempts = 0usize;
    let t0 = Instant::now();
    while t0.elapsed() < WALL {
        attempts += 1;
        match ask_once(port, "alice") {
            Ok(()) => {
                // 握手成功的那条留下不关：服务端 fd 才会真的堆起来。
                match hold(port, "bob") {
                    Ok(m) => held.push(m),
                    Err(e) => {
                        refusal = format!("#{attempts} hold-open connect: {e}");
                        break;
                    }
                }
            }
            Err(e) => {
                refusal = format!("#{attempts}: {e}");
                break;
            }
        }
    }
    let alive = child.try_wait().expect("try_wait").is_none();
    let secs = t0.elapsed().as_secs_f64();
    let log = std::fs::read_to_string(PathBuf::from(base).join("meta.log")).unwrap_or_default();
    let refused = log.matches(REFUSAL_MARK).count();
    println!(
        "FDLIMIT[{face}] :: attempts={attempts} held={} alive={alive} wall_at={secs:.1}s refusal={refusal:?} \
         (LimitNOFILE={LIMIT}, budget={}ms, refusal lines={refused}, bin={})",
        held.len(),
        BUDGET.as_millis(),
        server_bin().display()
    );
    let tail: Vec<&str> = log.lines().rev().take(40).collect();
    println!("FDLIMIT[{face}] :: log tail={tail:?}");

    // 断言 1：进程必须活着。
    assert!(
        alive,
        "[{face}] meta-server exited at the fd ceiling"
    );

    // 断言 2：撞墙之前建立的连接必须还在正常应答。
    assert!(!held.is_empty(), "[{face}] never reached the ceiling: {refusal}");
    if let Some(m) = held.first() {
        assert!(
            m.getattr(ROOT_INO).is_some(),
            "[{face}] an established connection stopped working once the fd ceiling was hit"
        );
    }

    // 断言 3：撞墙后的新请求必须是有界的明确失败。`NO ANSWER WITHIN` 就是本项要
    // 消灭的形状——内核把连接收进了 backlog，应用侧却永远不 accept。
    assert!(
        !refusal.contains("NO ANSWER WITHIN"),
        "[{face}] new requests hang forever at the fd ceiling instead of failing explicitly: {refusal}"
    );
    assert!(
        !refusal.is_empty(),
        "[{face}] never refused anything within {WALL:?}: {attempts} attempts all answered"
    );

    // 断言 4：释放 fd 之后必须恢复。
    held.clear();
    std::thread::sleep(Duration::from_secs(2));
    let back = ask_once(port, "alice");
    println!("FDLIMIT[{face}] :: after_release={back:?}");
    assert!(
        back.is_ok(),
        "[{face}] did not recover after the fds were released: {back:?}"
    );

    // 断言 5：每一笔拒绝都留下一行点名原因的诊断。
    let _ = child.kill();
    let _ = child.wait();
    let log = std::fs::read_to_string(PathBuf::from(base).join("meta.log")).unwrap_or_default();
    let refused = log.matches(REFUSAL_MARK).count();
    println!("FDLIMIT[{face}] :: refusal lines={refused}");
    assert!(
        refused > 0,
        "[{face}] the ceiling was reached ({refusal}) but the server logged no explicit refusal"
    );
    // 日志里那个 `#<n>` 就是计数器的当前值（与 ADR-0009 对 `framePanics` 立的同一条纪律）：
    // 一次拒绝只递增一次、只打一行，所以最大序号必须等于行数。两处对不上，就是量具或
    // 计数器有bug，而不是现场不够严重。
    let max_ord = log
        .match_indices(REFUSAL_MARK)
        .filter_map(|(pos, mark)| {
            let tail = &log[pos + mark.len()..];
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<usize>().ok()
        })
        .max()
        .unwrap_or(0);
    println!("FDLIMIT[{face}] :: last refusal ordinal=#{max_ord}");
    assert_eq!(
        max_ord, refused,
        "[{face}] the refusal ordinals and the refusal lines disagree"
    );
    assert!(
        !log.contains("panicked"),
        "[{face}] the accept loop panicked at the fd ceiling:\n{log}"
    );
}

/// 默认档：epoll 面（`LOOPS = 2` 条循环 + `GROVEFS_META_WORKERS` 条 worker）。
#[test]
fn fd_exhaustion_refuses_explicitly_on_the_epoll_plane() {
    run_shape(false);
}

/// 参照档：`GROVEFS_META_THREADS=1` 的每连接一线程面。撞墙的坏形状与拒绝手法都必须是
/// 同一个，否则「优雅拒绝」只是默认档的承诺。
#[test]
fn fd_exhaustion_refuses_explicitly_on_the_thread_plane() {
    run_shape(true);
}
