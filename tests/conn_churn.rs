//! 连接建立成本的参照列（量具，默认 `#[ignore]`，不是回归门）。
//!
//! 为什么要单独测这一条：撞满 fd 上限的那处改动落在 **accept 与连接处理开头**，也就是
//! 「一条新连接从 `connect` 到第一个应答」这条路径上。稳态请求路径（帧循环、worker 池）
//! 一行没动，所以本项的代价必须按「新连接成本」来问，而不是按 µs/请求。
//!
//! 跑法（A/B 就是把服务端二进制换一次，其余完全相同）：
//!
//! ```text
//! GROVEFS_BENCH_BIN=./target/release/grovefs \
//!   cargo test --release --test conn_churn -- --ignored --nocapture
//! ```
//!
//! 三档形状：
//! 1. **串行 churn**：一条一条「connect → `M_OPEN` → `getattr` → 关」，量的是新连接的
//!    端到端成本（握手 + 一次性会话的建立与拆除），最贴近「挂载刚起来那一下」；
//! 2. **8 路并发 churn**：同作法的并发版，看 accept 侧有没有被串行化；
//! 3. **稳态属性查询**：连接建立后复用，作 M1（ADR-0009）那一列的对照锚点。
//!
//! 每档跑 [`PASSES`] 趟，报中位与极差；读数进 ADR，不留在终端里。
//!
//! 本文件还有第二组参照列：[`plane_shape_reference_column`]，量的是**两个平面在更宽并发形状
//! 下的稳态成本**（三个服务端臂 × 独立视图 / 同一视图 × n = 1..128）。它答的是 ADR-0009 §4 ③
//! 留下的那句「+86% 只在 8 连接各自串行一问一答这一形状测过」；读数与它带来的方向翻转进
//! `docs/adr/0009-epoll-frame-isolation.md` §4 ④，真实挂载那一列（⑤）在
//! `.build-bin/bench_plane_load.sh`。

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use grovefs::meta::{MetaProvider, MetaStore, ROOT_INO};
use grovefs::remote::meta::RemoteMeta;

/// 每档跑几趟。中位取自主测，极差用来证明「差异小于趟间抖动」这句话是否成立。
const PASSES: usize = 7;
/// 单趟里新建连接的数量。
const CONNS: usize = 300;
/// 并发 churn 的连接数与每连接次数。
const FAN: usize = 8;
const FAN_ROUNDS: usize = 40;
/// 稳态档：一条连接上做多少次 `getattr`。
const STEADY: usize = 20_000;

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

/// 被测二进制：`GROVEFS_BENCH_BIN` 指定，默认本构建的产物。
fn server_bin() -> String {
    std::env::var("GROVEFS_BENCH_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_grovefs").to_string())
}

/// 拉起一个不带 fd 上限的真实 `grovefs meta-server`。
fn serve(port: u16, base: &Path) -> Child {
    drop(MetaStore::open_sqlite(base, "perf", false).unwrap());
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
    cmd.spawn().expect("spawn meta-server")
}

fn wait_listen(port: u16, child: &mut Child) {
    for _ in 0..400 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        if child.try_wait().ok().flatten().is_some() {
            panic!("meta-server exited while starting");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("meta-server never listened on {port}");
}

/// 一次完整的新连接成本：`connect` + `M_OPEN` 握手 + 一次 `getattr` + 拆掉。
fn one_conn(port: u16) -> Result<(), String> {
    let m = RemoteMeta::new(&format!("127.0.0.1:{port}"), "perf")
        .map_err(|e| format!("handshake: {e}"))?;
    m.getattr(ROOT_INO)
        .map(|_| ())
        .ok_or_else(|| "getattr: None".to_string())
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// 一趟的读数：`(串行每连接 µs, 并发每连接 µs, 稳态每请求 µs)`。三档共用同一个服务端，
/// 所以必须在同一趟里采，否则两个数字来自两个现场。
fn one_pass(port: u16) -> (f64, f64, f64) {
    let t0 = Instant::now();
    for _ in 0..CONNS {
        one_conn(port).expect("serial churn must not fail at a normal fd budget");
    }
    let serial = t0.elapsed().as_secs_f64() * 1e6 / CONNS as f64;

    // 并发档：`FAN` 条线程各自 churn `FAN_ROUNDS` 次，按总墙钟/总次数算。
    let t1 = Instant::now();
    let js: Vec<_> = (0..FAN)
        .map(|_| {
            let port = port.to_string();
            std::thread::spawn(move || {
                for _ in 0..FAN_ROUNDS {
                    let p: u16 = port.parse().unwrap();
                    one_conn(p).expect("concurrent churn must not fail");
                }
            })
        })
        .collect();
    for j in js {
        j.join().expect("churn thread");
    }
    let fan = t1.elapsed().as_secs_f64() * 1e6 / (FAN * FAN_ROUNDS) as f64;

    // 稳态档：一条连接复用，量纯请求成本。
    let m = RemoteMeta::new(&format!("127.0.0.1:{port}"), "perf").expect("steady connect");
    let t2 = Instant::now();
    for _ in 0..STEADY {
        assert!(m.getattr(ROOT_INO).is_some(), "steady getattr");
    }
    let steady = t2.elapsed().as_secs_f64() * 1e6 / STEADY as f64;
    drop(m);
    (serial, fan, steady)
}

/// 三档参照列。断言只管「量具本身成立」（所有往返都拿到应答、每连接成本为正），
/// 数字比较留给 ADR——回归判定标准是「趟间极差能否容下两档之差」，那句话必须由人
/// 拿着两趟实跑读数说，而不是由一条阈值替人说。
#[test]
#[ignore]
fn connection_setup_reference_column() {
    let dir = tempfile::Builder::new()
        .prefix("grovefs_churn_")
        .tempdir()
        .unwrap();
    let base: PathBuf = dir.path().to_path_buf();
    let port = free_port();
    let mut child = serve(port, &base);
    wait_listen(port, &mut child);

    let bin = server_bin();
    // 第一趟不进数字：实测 2026-11-29 头一趟的 8 路并发是 212 µs/连接，后面六趟全在
    // 54–63 µs，极差因此撑到 158 µs（中位 58 µs）——超过本量具自己的可用性判据，整个
    // 参照列不可用。具体是哪一层在升温（服务端页缓存、视图引擎、客户端首帧）没有在这
    // 一轮里拆开测，所以只说「第一趟不可比」，不编原因。暖机趟只跑一次，丢弃。
    let (w0, w1, w2) = one_pass(port);
    println!("CHURN :: warmup (discarded) serial={w0:.2} us fan={w1:.2} us steady={w2:.3} us");
    let mut serial = Vec::new();
    let mut fan = Vec::new();
    let mut steady = Vec::new();
    for p in 0..PASSES {
        let (s, f, st) = one_pass(port);
        serial.push(s);
        fan.push(f);
        steady.push(st);
        println!(
            "CHURN :: pass{p} new_conn_serial={s:.2} us  new_conn_fan{FAN}={f:.2} us  \
             steady_getattr={st:.3} us  bin={bin}"
        );
    }
    let spread = |v: &[f64]| {
        let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        (lo, hi, hi - lo)
    };
    let (slo, shi, ssd) = spread(&serial);
    let (flo, fhi, fsd) = spread(&fan);
    let (tlo, thi, tsd) = spread(&steady);
    println!(
        "CHURN :: SUMMARY bin={bin} passes={PASSES} conns/pass={CONNS}+{FAN}x{FAN_ROUNDS} steady/pass={STEADY} \
         serial_med={:.2}us [{:.2}..{:.2} spread {:.2}] fan_med={:.2}us [{:.2}..{:.2} spread {:.2}] \
         steady_med={:.3}us [{:.3}..{:.3} spread {:.3}]",
        median(&serial),
        slo,
        shi,
        ssd,
        median(&fan),
        flo,
        fhi,
        fsd,
        median(&steady),
        tlo,
        thi,
        tsd
    );
    assert!(median(&serial) > 0.0, "a connection cannot cost 0 µs");
    assert!(median(&fan) > 0.0);
    assert!(median(&steady) > 0.0);
    // 量具自身的可用性判据：趟间极差小于中位的一半。极差比这还大时，两档之差
    // 无法被分辨，报出来的数字不能进 ADR。
    for (name, v, d) in [
        ("serial", median(&serial), ssd),
        ("fan", median(&fan), fsd),
    ] {
        assert!(
            d < v * 0.5,
            "趟间极差 ({name}: {d:.2} µs) 大于中位的一半，参照列不可用"
        );
    }

    let _ = child.kill();
    let _ = child.wait();
}

// ---------------------------------------------------------------------------
// 两平面的并发形状参照列
// ---------------------------------------------------------------------------
//
// `ADR-0009` §4 ③ 那一列（epoll 面的请求比线程面慢 ≈+86%）只在**一个形状**上测：8 条连接
// 各自串行一问一答。那句话说的是「这个形状下两平面差多少」，而不是「两平面在任意负载
// 下差多少」——后者需要把并发扫开，因为这里同时变了三件事：在飞请求数、每条连接拿到应答
// 的跳数、以及 `GROVEFS_META_WORKERS` 那把门（默认 8）会不会先饱和。
//
// 所以本列同时跑三个臂：
// 1. `epoll8w`：默认形状（2 条循环 + 8 worker），与 `ADR-0009` 那一列直接可比；
// 2. `epoll32w`：把 worker 调到 32，回答「那一列里的队头阻塞是不是工人数而不是帧循环」；
// 3. `threads`：`GROVEFS_META_THREADS=1` 退回每连接一线程。
//
// 两种争用形状各扫一档并发：
// * **独立视图**（每连接自己的 SQLite 树）：排除跨连接锁串行污染，量的是平面本身；
// * **同一视图**（所有连接挂同一个 view）：真实部署的形状——一个 view 被多台机同时挂载。
//
// 跑法（不需要换二进制，三个臂是三个服务端实例）：
//
// ```text
//   cargo test --release --test conn_churn -- --ignored plane_shape_reference_column --nocapture
// ```

/// 独立视图档扫到的并发度。再往上就要为 128 份 SQLite 树付建立成本，量的就不再是稳态。
const FAN_INDEP: [usize; 3] = [1, 8, 32];
/// 同视图档多扫一层 128：一台 meta-server 上几十上百个挂载是常见形状。
const FAN_SAME: [usize; 4] = [1, 8, 32, 128];
/// 每个形状的目标总请求数：连接越宽、每连接次数越少，让一个形状的成本保持同一量级。
const SHAPE_OPS: usize = 20_000;

/// 一个臂：服务端的一个具体形状。名字直接进读数行，事后能拿着它重现。
struct Arm {
    label: &'static str,
    threads: bool,
    workers: Option<u32>,
}

const ARMS: [Arm; 3] = [
    Arm {
        label: "epoll8w",
        threads: false,
        workers: None,
    },
    Arm {
        label: "epoll32w",
        threads: false,
        workers: Some(32),
    },
    Arm {
        label: "threads",
        threads: true,
        workers: None,
    },
];

/// 拉起一个指定平面的服务端。视图先就地建好：`M_OPEN` 拒绝一个没有树的视图名。
fn serve_plane(port: u16, base: &Path, views: &[String], arm: &Arm) -> Child {
    std::fs::create_dir_all(base).unwrap();
    for v in views {
        drop(MetaStore::open_sqlite(base, v, false).unwrap());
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
    if arm.threads {
        cmd.env("GROVEFS_META_THREADS", "1");
    }
    if let Some(w) = arm.workers {
        cmd.env("GROVEFS_META_WORKERS", w.to_string());
    }
    cmd.spawn().expect("spawn meta-server")
}

/// 平面必须被服务端自己说出来，不能只信环境变量：一个被忽略的开关会让三个臂量到同一个
/// 形状，而数字看起来仍然合理。`epoll` 臂等它那行接管横幅；线程臂没有对应的正面横幅，所以
/// 它的证据是「起步横幅已刷到最后一行（不配 `--control-listen` 时就是 `views are created
/// explicitly` 那行）且没有一处声称接管」。Rust 的 stdout 是行缓冲的，重定向到文件也是一行
/// 一行落，所以「刷到哪行」可判；而接管决策就落在 `listen` 之后、第一条连接之前，所以上下文
/// 里 `wait_listen` 已经过了才开始读，不算拿「端口未就绪」当借口。
fn assert_plane(base: &Path, arm: &Arm) {
    let needle = "mount plane on epoll";
    let booted = "views are created explicitly";
    for _ in 0..400 {
        let log = std::fs::read_to_string(base.join("meta.log")).unwrap_or_default();
        if !arm.threads {
            if log.contains(needle) {
                return;
            }
        } else if log.contains(booted) {
            // 线程面没有正面文案，它的证据只能是「没有接管声明」。而 takeover 的决策与横幅
            // 都落在 serve 起步处（端口已通），所以这里给一段 settle 再读。一句话不押在
            // 这一次 sleep 上：整轮跑完还有 [`recheck_thread_plane`] 把同一句再核一遍。
            std::thread::sleep(Duration::from_millis(300));
            let log = std::fs::read_to_string(base.join("meta.log")).unwrap_or_default();
            assert!(
                !log.contains(needle),
                "arm {} asked for the thread plane but the server claimed {needle}",
                arm.label
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("arm {} never announced its plane (see {})", arm.label, base.display());
}

/// 跑完复查线程臂：整个测量期间它都没声称接管过挂载面。
fn recheck_thread_plane(base: &Path, arm: &Arm) {
    if !arm.threads {
        return;
    }
    let log = std::fs::read_to_string(base.join("meta.log")).unwrap_or_default();
    assert!(
        !log.contains("mount plane on epoll"),
        "arm {} served the whole run but then claimed the epoll plane",
        arm.label
    );
}

/// 一个形状一次的读数：`views.len()` 条连接并发，每做 `requests` 次 `getattr`，返
/// 回 µs/请求。握手在栅栏之前，计时窗口里只有稳态请求，所以这一列量的是「已经在飞的挂载
/// 彼此竞争时一次请求多少钱」，不是连接成本（那一列在
/// [`connection_setup_reference_column`] 里）。主线程也算栅栏的一员，它的 `wait()` 就是
/// 释放时刻，所以窗口起点比第一条请求早不了多少（亚 µs 级）。
fn run_shape(port: u16, views: &[String], requests: usize) -> f64 {
    let n = views.len();
    let bar = std::sync::Arc::new(std::sync::Barrier::new(n + 1));
    let js: Vec<_> = views
        .iter()
        .cloned()
        .map(|view| {
            let bar = bar.clone();
            let addr = format!("127.0.0.1:{port}");
            std::thread::spawn(move || {
                let m = RemoteMeta::new(&addr, &view).expect("plane shape: handshake");
                bar.wait();
                let mut hits = 0usize;
                for _ in 0..requests {
                    if m.getattr(ROOT_INO).is_some() {
                        hits += 1;
                    }
                }
                assert_eq!(hits, requests, "every getattr must answer (view {view})");
            })
        })
        .collect();
    let t0 = Instant::now();
    bar.wait();
    for j in js {
        j.join().expect("plane shape thread");
    }
    t0.elapsed().as_secs_f64() * 1e6 / (n * requests) as f64
}

/// 三臂 × 两种争用形状 × [`PASSES`] 趟（首趟丢弃），逐臂报中位与极差。这一列和上面那
/// 列同一纪律：断言只管量具本身成立（所有往返都拿到应答、趟间极差容得下读数），两臂之差
/// 由人拿着实读数说，不由阈值替人说。
#[test]
#[ignore]
fn plane_shape_reference_column() {
    let dir = tempfile::Builder::new()
        .prefix("grovefs_plane_")
        .tempdir()
        .unwrap();
    let root = dir.path().to_path_buf();

    // 视图集合：独立视图档用前 N 个名字，同视图档全用同一个。三臂各自一份 meta-dir，
    // 所以每个臂都把整批视图建在自己的盘上。
    let max_indep = *FAN_INDEP.iter().max().unwrap();
    let names: Vec<String> = (0..max_indep).map(|i| format!("p{i}")).collect();
    let shared = "perf".to_string();
    let mut all = names.clone();
    all.push(shared.clone());

    struct Live {
        port: u16,
        base: PathBuf,
        child: Child,
    }
    let mut live = Vec::new();
    for arm in ARMS.iter() {
        let port = free_port();
        let base = root.join(arm.label);
        let mut child = serve_plane(port, &base, &all, arm);
        wait_listen(port, &mut child);
        assert_plane(&base, arm);
        live.push(Live {
            port,
            base,
            child,
        });
    }

    // 形状表：(是否独立视图, 连接数)。
    let mut shapes = Vec::new();
    for n in FAN_INDEP {
        shapes.push((true, n));
    }
    for n in FAN_SAME {
        shapes.push((false, n));
    }

    let mut res: std::collections::BTreeMap<(usize, bool, usize), Vec<f64>> =
        std::collections::BTreeMap::new();

    for p in 0..=PASSES {
        let warmup = p == 0;
        for &(indep, n) in shapes.iter() {
            let views: Vec<String> = if indep {
                names[..n].to_vec()
            } else {
                vec![shared.clone(); n]
            };
            let requests = (SHAPE_OPS / n).max(1);
            // 臂序逐趟奇偶互换，避开固定的冷热偏序。
            let order: Vec<usize> = if (p + n) % 2 == 0 {
                (0..ARMS.len()).collect()
            } else {
                (0..ARMS.len()).rev().collect()
            };
            for ai in order {
                let arm = &ARMS[ai];
                let us = run_shape(live[ai].port, &views, requests);
                if warmup {
                    if ai == 0 && indep {
                        println!("PLANE :: warmup pass discarded");
                    }
                    continue;
                }
                println!(
                    "PLANE :: pass{p} mode={} n={n} arm={} us={:.3} kops={:.1}",
                    if indep { "indep" } else { "same" },
                    arm.label,
                    us,
                    1.0 / us * 1e6
                );
                res.entry((ai, indep, n)).or_default().push(us);
            }
        }
    }

    let spread = |v: &[f64]| {
        let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        hi - lo
    };
    println!("PLANE :: SUMMARY shapes={:?} passes={PASSES} ops/shape={SHAPE_OPS}", shapes.len());
    // 一个格子可不可引用，不由它的中位说，由它的趟间极差说。极差撑到中位一半以上时，
    // 该形状的「两臂差几倍」无法被分辨——这是一条读数，不是量具坏了，所以先全部报完
    // 再判，不把后面的格子藏在第一个不可用的格子前面。
    let mut unusable: Vec<String> = Vec::new();
    for &(indep, n) in shapes.iter() {
        let mut line = format!(
            "PLANE :: SUMMARY mode={} n={n:3} ",
            if indep { "indep" } else { "same" }
        );
        for (ai, arm) in ARMS.iter().enumerate() {
            let v = &res[&(ai, indep, n)];
            let med = median(v);
            let sd = spread(v);
            assert!(med > 0.0, "a request cannot cost 0 us");
            let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
            let hi = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let flag = if sd >= med * 0.5 { "~" } else { "" };
            if sd >= med * 0.5 {
                unusable.push(format!("{}/{} n={n}", arm.label, if indep { "indep" } else { "same" }));
            }
            // 方括号里必须是**实测到的最小/最大**，不是「以中位为中心、宽度等于极差」的
            // 带——后者看起来完全像实测极差，却把最坏那一趟藏到了另一侧，拿它引用就是
            // 拿一个构造量当读数。
            line.push_str(&format!(
                "{}{}={:.3}us [{:.3}..{:.3}] ",
                flag, arm.label, med, lo, hi
            ));
        }
        let th = median(&res[&(2, indep, n)]);
        let e8 = median(&res[&(0, indep, n)]);
        let e32 = median(&res[&(1, indep, n)]);
        line.push_str(&format!(
            "| epoll8w/threads={:.2}x epoll32w/threads={:.2}x",
            e8 / th,
            e32 / th
        ));
        println!("{line}");
    }
    println!("PLANE :: UNRESOLVED (spread >= half of median): {unusable:?}");
    // 锚点：与 `ADR-0009` §4 ③ 同族的那一格（独立视图、n=8）与两个单连接锚点必须可用，
    // 否则本列连「最窄的形状上两平面差多少」都回答不了。其余格子不可用不判红，它们在
    // 输出里带 `~` 前缀、并进 UNRESOLVED 清单，由 ADR 逐格说哪一格能引用。
    for &(ai, indep, n) in &[(0usize, true, 8usize), (2, true, 8), (0, true, 1), (2, true, 1), (0, false, 1), (2, false, 1)] {
        let v = &res[&(ai, indep, n)];
        assert!(
            spread(v) < median(v) * 0.5,
            "锚点格子不可用（arm {} mode {} n {}），整列失去可比性",
            ARMS[ai].label,
            if indep { "indep" } else { "same" },
            n
        );
    }

    for (l, arm) in live.iter_mut().zip(ARMS.iter()) {
        recheck_thread_plane(&l.base, arm);
        let _ = l.child.kill();
        let _ = l.child.wait();
    }
}

