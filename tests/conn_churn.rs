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
