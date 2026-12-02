//! GroveFS 元数据的 **treedb** 后端 —— 实验 spike（treedb 仓的 `DESIGN.md` §10 阶段 B）。
//!
//! 整个模块只在 `--features treedb` 下存在，入口是
//! `meta-server --meta-store treedb://host:port`。默认后端路径（SQLite / PG）逐字节
//! 不变：本文件不被编译时，`StoreKind` 里也没有 `Treedb` 之外的 treedb 痕迹。
//!
//! 这里**不做 SQL 翻译**：每个 [`MetaProvider`] 方法映射成一条或几条 treedb 二进制
//! op（[`treedb::engine::model::Op`]）。语义边界按 treedb 仓 `DESIGN.md` §5 划分 ——
//! fd/open 状态、字节本体都留在 grovefs 侧，引擎只管名字空间与引用账本。
//!
//! ## 单位与形状上的三处翻译
//!
//! | grovefs | treedb | 处理 |
//! |---|---|---|
//! | `NodeInfo.{atime,mtime,ctime}` 是 epoch **秒** | `Node` 里是 **毫秒** | 进出各折一次（[`ms_to_s`] / [`s_to_ms`]） |
//! | `data_ref: Option<String>`（形如 `1:4096:dev0`） | `DataRef = Vec<u8>`，空串 = 没有内容 | 字节直通，空串 ↔ `None` |
//! | 富 errno 会被压进 `MetaError` 的 6 个变体 | 引擎回裸 POSIX errno | [`Fail::to_meta`] 一张显式映射表，未知码归 `Db` 并带上原文 |
//!
//! ## 这一层实际动用的引擎面
//!
//! 引擎的 op 面是 51 条（treedb 仓 `DESIGN.md` §4.2，三档 22/22/7），本适配层只调其中
//! **13 条**：视图面 `CreateView`/`DropView`/`ListViews`，树面 `Lookup`/`Getattr`/
//! `Setattr`/`Create`/`Mkdir`/`Symlink`/`Unlink`/`Rmdir`/`Rename`/`ReadDirPlus`。条数与上一版
//! 一样，但最后一项换过：目录列表走 `ReadDirPlus`，不再走 `ReadDir`。理由是 `ReadDir`
//! 一页只给名字，属性得逐条 `Getattr` 回头补 —— 一页 1000 条就是 1 次列表 + 16 次批量属性
//! （一批 64 条）= 17 次往返。实测两臂对照（同一份 `du` 走完一棵 3000 条的树，
//! 配方 `.build-bin/bench_treedb_readdir.sh`）：引擎应用的 op 数 **3006 → 6**；把引擎放到
//! 每段 2 ms 延迟的 TCP 代理后面，墙钟 **256 ms → 52 ms**；同机 loopback 上则量不出差别
//! （28 ms vs 24 ms，在噪声里）。这项收益的单位是往返，本机测试恰好把它藏起来，所以
//! 两个数都要写。
//!
//! 本层不调用的那些不是白做的：控制面（api_key/审计）在 treedb 档还在走 meta 侧的
//! 本地 SQLite，搬进引擎通用表（`Table*`/`Row*`）的路线见 treedb 仓 `DESIGN.md` §10
//! 阶段 C 4 —— 那四组专用 op `Key*`/`Audit*`/`Def*`/`Place*` 已在 M4（引擎 v0.6.0）
//! 从内核删掉，接口面只剩通用表；`Lock*`
//! 只有整 inode 形状，给不了 POSIX 记录锁；`WalFetch`/`SnapFetch` 是异步副本，不是
//! 这里要的同步提升。
//!
//! ## 硬链接：已从「接不了」清单除名（引擎 v0.5.0 起有 `Op::Link`，本仓 pin v0.10.0）
//!
//! - `link_node` 把它透传给引擎：一个 inode 挂第二条目录项，`nlink`/释放判定全在
//!   引擎侧（`Op::Unlink` 的应答带 `freed`，nlink>1 时为空 = 还有人持有），接入层
//!   不做本地引用计数。
//!   矩阵逐标签重放过来的形状由 36 条基线 + 硬链接正反两面与本夹具自检组成，配方
//!   `.build-bin/test_treedb_matrix.sh` 用一次真 `ln` 探测后端有没有这个 op：有就跑
//!   13 条真断言（10 条正题 + EEXIST/ENOENT/不动 dentry 三条拒绝），没有才落 10 条
//!   SKIP。板上 `FEATURES_TREEDB=1` 走 `treedbmatrix` 那一行。
//!
//! ## 其余明确接不了的东西（spike 的诚实边界，见 treedb 仓 `DESIGN.md` §5.3 / §8）
//!
//! - **引擎的认证与加密面已接，入口是环境变量**：`GROVEFS_TREEDB_KEY_FILE=/path` 给密钥
//!   文件路径（与 `GROVEFS_JOIN_KEY_FILE` / `GROVEFS_ROSTER_KEY_FILE` 同规：密钥字节
//!   永远不进 argv），设了就对每条连接跑双向握手并协商记录层（`Client::connect_auth`
//!   在 v9 默认接着发 `SecureBegin`：认证之后整条线是 ChaCha20-Poly1305 AEAD 记录，
//!   引擎拒了加密就算建连失败，不静默降级），没设就不握手、线保持明文。
//!   读不动密钥时**每次 open 都失败**，不降级成不认证。为什么不走
//!   `treedb://` URI 参数：`serve()` 解析完就把 `StoreKind::Treedb` 的 payload 定成了
//!   裸 `host:port`，`server_ext.rs` 里有十处操作者可见的文案在插 `{addr}`；要带
//!   query 就得改那个文件——而它是另一个主题正在动的地方。
//! - **POSIX 记录锁**：引擎的锁 key 是 `(view, ino, owner)`，**没有字节区间**，也就
//!   没有合并/拆分和 `release-all-of-owner`。`lock_op` 一律回 `EPERM`（`flock` 在这
//!   个后端上可见地失败），`get_lock` 回 `None`。给错语义比给不了更糟。
//! - **字节数不变量**：grovefs 的 size 权威在 data plane（`backend.len(key)`），元数据
//!   行的 `size` 只在没有 data_ref 时当兜底，truncate 也不回写它。于是引擎 `refs`
//!   账本里的 `bytes` 恒为 0：按 count 的 GC 判定不受影响，但**别拿这个后端的字节数
//!   做容量规划**。
//! - **view 名 > 25 字节**：`layout::valid_view_name` 不卡长度，引擎卡（`VIEW_NAME_MAX`），
//!   超了在 `view create` 处报错。
//! - **HA / 快照 / GC 聚合**：`backup_to_bytes` 直接拒绝，`serve()` 里
//!   `--role standby / --peer / --witness` 与这个后端互斥（同 PG）。那三条说的是 grovefs
//!   自己的**控制面**热备，别把它和引擎的 `treedb-standby` 混成一件：后者的 `host:port`
//!   **可以**进 `--meta-store` 逗号列表（这是唯一能让只读副本被 grovefs 读到的形状），
//!   内核靠 `EngineStats.replica` 把它排除于新树放置与账本计数，不靠命名约定
//!   （判据与实测见 `docs/adr/0004-treedb-load-aware-placement.md`）。

#![cfg(feature = "treedb")]

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use treedb::engine::model::{
    errno, Kind, Node, Op, Reply, RENAME_NOREPLACE, SA_ATIME, SA_DATA_REF, SA_GID, SA_MODE,
    SA_MTIME, SA_UID,
};
use treedb::net::auth::Key;
use treedb::net::Client;

use crate::meta::{LockConflict, LockType, MetaError, MetaProvider, NodeInfo, NodeKind};

/// `--meta-store` 的这个 scheme。后面只接 `host:port`，不接 path/query。
pub const SCHEME: &str = "treedb://";
/// 没写地址时的落点，与 `treedb-server` 的 `--listen` 默认值一致。
pub const DEFAULT_ADDR: &str = "127.0.0.1:7777";
/// 每个 store 握几条长连接。op 之间没有事务关系，round-robin 出去就是并行；
/// 一条连接同时只能有一个在飞的请求（`Client::call` 是一问一答）。
const DEFAULT_CONNS: usize = 4;
/// 拨号超时。数据目录在本机，1 s 足够；超了说明服务端没起来，早报错比挂着好。
const CONNECT_TIMEOUT_MS: u64 = 3_000;
/// `ReadDir` 一页取多少条（引擎侧上限 4096，协议里 `limit=0` 表示 1000）。
const PAGE: u32 = 1000;
/// 一批 `Getattr` 塞进一次 pipeline 的条数。自从分页改走 `ReadDirPlus`，它
/// 只服务一件事：补回 `NodeAttr` 不带的那个字段（symlink 目标），见 [`TreedbStore::attrs`]。
const ATTR_BATCH: usize = 64;

/// 这个 `--meta-store` URI 是不是指向 treedb。
pub fn is_treedb_store(uri: &str) -> bool {
    uri.starts_with(SCHEME)
}

/// `treedb://host:port` → `host:port`。裸 `treedb://` 用默认地址。
/// 错误串里绝不回显 URI 之外的东西：这个地址没有凭据，但它会进 banner 与日志。
pub fn parse_addr(uri: &str) -> Result<String, String> {
    let rest = uri
        .strip_prefix(SCHEME)
        .ok_or_else(|| format!("not a {SCHEME} uri"))?;
    if rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return Err(format!(
            "{SCHEME} takes HOST:PORT items (got '{rest}'); a multi-instance set is a comma list of bare host:port, not a path or query"
        ));
    }
    if rest.is_empty() {
        return Ok(DEFAULT_ADDR.to_string());
    }
    // 让 std 去判 host:port 的合法性，别在这儿写第二套解析器。
    rest.parse::<std::net::SocketAddr>()
        .map_err(|e| format!("{SCHEME}{rest}: {e}"))?;
    Ok(rest.to_string())
}

/// 引擎握手密钥的来源。这个环境变量给的是**路径**，密钥字节本身永远不进
/// argv —— 与 `GROVEFS_JOIN_KEY_FILE`、`GROVEFS_ROSTER_KEY_FILE` 同规。
pub const KEY_FILE_ENV: &str = "GROVEFS_TREEDB_KEY_FILE";

/// 进程内解析一次密钥。三档语义，第三档是这个函数存在的全部理由：
///
/// - 未设置 / 空串 → `None`：不握手。引擎没配 `--auth-key-file` 时就该这么搭档。
/// - 设了且读得动 → `Some`。
/// - 设了但读不动（文件缺失、长度不对、全零）→ **每次 open 都拿这个错误失败**。
///   这一档绝不能降级成 `None`：那会把「密钥配错」变成悄悄不认证，运维只能在
///   引擎那一边的 EADV 海里找原因。fail-closed 的方向是当场报错，不是装死。
fn auth_key() -> Result<Option<Arc<Key>>, String> {
    static KEY: OnceLock<Result<Option<Arc<Key>>, String>> = OnceLock::new();
    match KEY.get_or_init(|| {
        let path = match std::env::var(KEY_FILE_ENV) {
            Ok(p) if !p.trim().is_empty() => p,
            // 没设、或者设成空串：都算「这个部署不要认证」。
            _ => return Ok(None),
        };
        // 错误串里只给路径与引擎的原文，不给密钥字节。
        match Key::load(std::path::Path::new(&path)) {
            Ok(k) => Ok(Some(Arc::new(k))),
            Err(e) => Err(format!("{KEY_FILE_ENV}={path}: {e}")),
        }
    }) {
        Ok(k) => Ok(k.clone()),
        Err(e) => Err(e.clone()),
    }
}

fn conn_count() -> usize {
    std::env::var("GROVEFS_TREEDB_CONNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| (1..=64).contains(n))
        .unwrap_or(DEFAULT_CONNS)
}

fn ms_to_s(ms: i64) -> i64 {
    // 负值只可能是 0/未设置；向零取整，别让一个 -1ms 变成 -1s。
    if ms <= 0 {
        0
    } else {
        ms / 1000
    }
}

fn s_to_ms(s: i64) -> i64 {
    s.saturating_mul(1000)
}

fn key_to_str(k: &[u8]) -> Option<String> {
    if k.is_empty() {
        None
    } else {
        // 键是 grovefs 自己写进去的 UTF-8 字符串；不是就按 lossy 读回来，
        // 宁可让 GC 报一个对不上的键，也不要在读路径上 panic。
        Some(String::from_utf8_lossy(k).into_owned())
    }
}

fn kind_of(k: Kind) -> NodeKind {
    match k {
        Kind::Dir => NodeKind::Dir,
        Kind::Symlink => NodeKind::Symlink,
        Kind::File => NodeKind::Regular,
    }
}

/// 引擎那条 inode → FUSE 侧看到的 [`NodeInfo`]。
fn info_of(n: &Node) -> NodeInfo {
    NodeInfo {
        id: n.ino as i64,
        parent_id: n.parent as i64,
        name: String::from_utf8_lossy(&n.name).into_owned(),
        kind: kind_of(n.kind),
        data_ref: key_to_str(&n.data_ref),
        link_target: if n.kind == Kind::Symlink {
            key_to_str(&n.link)
        } else {
            None
        },
        mode: n.mode,
        uid: n.uid,
        gid: n.gid,
        mtime: ms_to_s(n.mtime),
        atime: ms_to_s(n.atime),
        ctime: ms_to_s(n.ctime),
        nlink: n.nlink as u64,
        size: n.size,
    }
}

/// 一次调用的失败面。两种失败**必须**分开：
///
/// - [`Fail::Code`]：引擎按 POSIX 语义答了一个 errno。provider 需要原始码来分流
///   （`EISDIR` → 改走 `Rmdir`，`EEXIST` → 改走 `ListViews`），所以不能一上来就
///   压成 [`MetaError`]。
/// - [`Fail::Db`]：传输/协议/协议外应答。到 API 边界就是 `MetaError::Db`，
///   上层看到的是 EIO。
struct Fail {
    code: Option<u16>,
    msg: String,
}

/// 一条「不该出现在这条路径上」的应答 → 操作者读得懂的串。
///
/// 为什么不直接 `{other:?}`：那样会把引擎的拒绝文案打成字节数组（真实样本：
/// `Err { code: 68, msg: [97, 117, 116, …] }`），而没人能在日志里反解那串数 ——
/// 「没配密钥就被引擎拒了」这条第一手线索就是这么丢掉的。
fn unexpected(what: &str, r: &Reply) -> String {
    match r {
        Reply::Err { code, msg } => format!(
            "{what}: engine refused with errno {code} ({})",
            String::from_utf8_lossy(msg)
        ),
        other => format!("{what}: unexpected reply {other:?}"),
    }
}

impl Fail {
    fn code(code: u16, msg: Vec<u8>) -> Fail {
        Fail {
            code: Some(code),
            msg: String::from_utf8_lossy(&msg).into_owned(),
        }
    }
    fn db(msg: impl Into<String>) -> Fail {
        Fail {
            code: None,
            msg: msg.into(),
        }
    }

    /// treedb 的富 errno → grovefs 那 6 个 `MetaError` 变体。这张表就是
    /// 「协议表达能力被压扁」的地方：ESTALE/ELOOP/EXDEV 这些到 `Db` 里，
    /// 上层统一给 EIO。要恢复语义得先扩 `MetaError`（见 treedb 仓 DESIGN.md §10）。
    fn to_meta(&self) -> MetaError {
        match self.code.unwrap_or(0) {
            errno::EEXIST => MetaError::Exists,
            errno::ENOENT => MetaError::NotFound,
            errno::ENOTEMPTY => MetaError::NotEmpty,
            errno::ENOTDIR | errno::EISDIR => MetaError::TypeMismatch,
            errno::EPERM | errno::EBUSY | errno::EACCES | errno::EROFS => MetaError::OpNotPermitted,
            errno::EINVAL => MetaError::BadParentCycle,
            0 => MetaError::Db(format!("treedb: {}", self.msg)),
            c => MetaError::Db(format!("treedb: errno {c} ({})", self.msg)),
        }
    }
}

impl From<Fail> for MetaError {
    fn from(f: Fail) -> MetaError {
        f.to_meta()
    }
}

impl From<Fail> for io::Error {
    fn from(f: Fail) -> io::Error {
        io::Error::other(format!("treedb: {}", f.msg))
    }
}

/// 列目录失败绝不能静默退化成「这个目录是空的」：`ls` 会少条目、`du` 会少
/// 用量、`gc check` 会把还在的树看成不存在。`MetaProvider` 的签名回的是
/// `Vec`，没有失败通道，所以唯一能做的事是把这件事打到 stderr 上。
///
/// `ENOENT`/`ENOTDIR` 除外 —— 那是并发 rename/rmdir 的正常竞态，天天都在发生，
/// 一并打出来只会把真信号淹掉。
fn log_list_failure(op: &str, parent: i64, f: &Fail) {
    if matches!(f.code, Some(errno::ENOENT) | Some(errno::ENOTDIR)) {
        return;
    }
    eprintln!(
        "treedb {op}: listing ino {parent} failed ({}) — the listing is INCOMPLETE, not empty",
        f.msg
    );
}

/// 一个 base view 在 treedb 里的句柄。`MetaStore::Treedb` 唯一持有的东西。
pub struct TreedbStore {
    addr: String,
    view: String,
    /// 引擎里的 view id，open 时解析好。id 从 1 起发、且 drop 后永不复用
    /// （`dropped_view_id_is_never_reused_across_reopen`），所以一个活的 store
    /// 句柄上的 id 不会漂。
    view_id: u32,
    /// round-robin 的长连接池。`Client` 内含 `TcpStream`，不是 `Sync`，所以每条
    /// 连接各自一把锁：一个 op 锁一条，`N` 条给 `N` 路并发。
    conns: Vec<Mutex<Client>>,
    /// 握手密钥，`None` = 不认证。重连路径要靠它重建同一条连接，所以存在句柄上，
    /// 而不是每次重读环境变量：进程中途改 env 不该改变一个已有 store 的语义。
    key: Option<Arc<Key>>,
    rr: AtomicUsize,
    readonly: bool,
    /// 见模块头的「HA」条目：这个后端拒绝 `--role standby/--peer/--witness`，
    /// epoch 因此没有消费者，留个进程内计数只为让 `get_epoch()` 有个诚实的值。
    epoch: Arc<AtomicI64>,
    /// 同 SQLite 本地档：数据面不被 fence 门控，恒 0。
    fence: Arc<AtomicU64>,
}

/// `treedb://` URI → 地址**表**。单地址 `treedb://host:port` 原样一条；逗号列表
/// `treedb://h1:p1,h2:p2` 展开成多实例路由集（顺序即注册表顺序，也是负载选点
/// 打平时的优先级）。每一项都过一次 [`parse_addr`]，坏项整串拒绝 —— 半张路由表
/// 比没有路由表更糟。
pub fn parse_addrs(uri: &str) -> Result<Vec<String>, String> {
    let rest = uri
        .strip_prefix(SCHEME)
        .ok_or_else(|| format!("not a {SCHEME} uri"))?;
    let mut out = Vec::new();
    for part in rest.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue; // 尾逗号 / 连续逗号：容忍空白，不容忍坏地址
        }
        let a = parse_addr(&format!("{SCHEME}{part}"))?;
        if !out.contains(&a) {
            out.push(a);
        }
    }
    if out.is_empty() {
        out.push(DEFAULT_ADDR.to_string());
    }
    Ok(out)
}

/// FNV-1a，与 PG 档哈希回退同一枚硬币（见 `pg_store` 的 unplaced 路由）：同一视图
/// 名在任何进程、任何重启下都落同一台实例，无需放置账本也能重算。
fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 纯粹的名字哈希落点：只在**问不到负载**时兜底（见 [`plan_placement`]）。
/// 它不是策略而是退路 —— 挂失的引擎无论按什么规则选都建不成树，这里的
/// 确定性只保证「兜底路径本身仍然可复现」。
fn hash_home(addrs: &[String], view: &str) -> String {
    let i = (fnv1a(view) as usize).wrapping_rem(addrs.len().max(1));
    addrs[i].clone()
}

/// 一台实例的负载快照：一次连接里问 `ListViews` + `Stats` 两件事。treedb 没有
/// 放置表，「哪台忙」只能问引擎自己 —— 这也是当前能拿到的唯一冷热信号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceLoad {
    pub addr: String,
    /// 这台是否答上了查询。`false` 时 `names` 为空且**不参与选点**：把一个
    /// 答不上来的引擎当最闲的，等于把新树放进一台不知道存不存在的机器。
    pub reachable: bool,
    /// 只读副本（`treedb-standby` 那一档）：树在它上有清单、写全被拒。放新树
    /// 上去等于建一棵永远写不进的树，所以它是硬性排除项而非低权重项。
    pub replica: bool,
    /// 该实例当前的节点总数（结构存量，重启不丢）。
    pub nodes: u64,
    /// 该实例累计写 op 数。引擎重启归零，因此只能当次级键（见
    /// [`pick_least_loaded`] 第 4 条）。
    pub writes_total: u64,
    /// 这台持有的视图名 —— 顺带取回，省掉 store.info 的第二轮 sweep。
    pub names: Vec<String>,
}

impl InstanceLoad {
    /// 这台的树数。用清单长度而不是 `Stats.views`：前者与 `view list`、与控制台
    /// 上显示的数字是同一个来源，两处不一致时以能点名的那份为准。
    pub fn trees(&self) -> u64 {
        self.names.len() as u64
    }
}

/// 落点 + 为什么。`how` 要进 `view create` 的报告行和 `view.plan` 的答复：
/// 均衡规则一旦变成黑箱，运维就没法回答「这台为什么空着」。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub addr: String,
    pub how: &'static str,
    /// 选点依据的数字（`"3 trees / 410 nodes / 993 writes"`）。单实例集与
    /// 兜底路径下为 `None` —— 前者没得比，后者的数字本来就不可信。
    pub detail: Option<String>,
}

/// 纯选点：在 `loads` 里挑最闲一台的下标。判据按重要性排：
/// 1. 副本与不可达的一律不候选 —— 放上去就是建一棵写不进的树，或者建到
///    一台无从验证的机器上；
/// 2. **树数**最少：与 PG 档 `place_new_view` 的「放置行数最少」同一口径，而
///    且是重启后仍然成立的那个数；
/// 3. **节点数**最少：同为存量口径，用来在两棵「树数相同但一大一小」的实例
///    之间选小的一方 —— 单看树数会把一棵百万节点的树当成空实例；
/// 4. **累计写 op** 最少：唯一带冷热含义的数，但引擎重启归零，只能当次级键，
///    否则刚重启的实例会被判成最闲而被灌满；
/// 5. serve set 顺序：前四项全等时保持稳定，同一份账必然算出同一个落点。
fn pick_least_loaded(loads: &[InstanceLoad]) -> Option<usize> {
    loads
        .iter()
        .enumerate()
        .filter(|(_, l)| l.reachable && !l.replica)
        .min_by_key(|(i, l)| (l.trees(), l.nodes, l.writes_total, *i))
        .map(|(i, _)| i)
}

/// 问一遍 serve set 的负载。某台答不上来记 `reachable: false` 而不是整轮失败 ——
/// 一台挂了不该让 `view create` 连选点都做不了（对齐 [`find_tree_home`] 的故障隔离）。
///
/// 探测并行：一台黑洞主机要等满 [`CONNECT_TIMEOUT_MS`] 才判死，串行就是 N 个超时
/// 相加；并行后整轮墙上时间 = 最慢那台。结果仍按 `addrs` 顺序返回，所以选点的
/// 「平局取靠前一台」不依赖谁先答。
pub fn engine_load(addrs: &[String]) -> Vec<InstanceLoad> {
    if addrs.len() < 2 {
        return addrs.iter().map(|a| probe_load(a)).collect();
    }
    std::thread::scope(|sc| {
        let handles = addrs
            .iter()
            .map(|a| {
                std::thread::Builder::new()
                    .name("treedb-load".to_string())
                    .spawn_scoped(sc, || probe_load(a))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| {
                // 起不起得来线程是本地资源问题，不该把整轮探测变成 panic；
                // 退回串行，慢一点但一定给出答案。
                eprintln!("treedb load probe: thread spawn failed ({e}); probing serially");
                e
            })
            .ok();
        match handles {
            Some(hs) => hs
                .into_iter()
                .zip(addrs.iter())
                // 一条探测线程 panic 只让那一台记为不可达（`probe_load` 本身
                // 不 panic，这里是给未知故障兜底），不能让整轮选点失效。
                .map(|(h, a)| {
                    h.join().unwrap_or_else(|_| InstanceLoad {
                        addr: a.clone(),
                        reachable: false,
                        replica: false,
                        nodes: 0,
                        writes_total: 0,
                        names: Vec::new(),
                    })
                })
                .collect(),
            None => addrs.iter().map(|a| probe_load(a)).collect(),
        }
    })
}

/// 单台探测，也是 store.info 逐项刷新的入口（改了引擎、没改路由时只重问一台）。
/// 两问共用一条连接：`ListViews` 走只读档、`Stats` 走控制档，都不建树。
pub fn probe_load(addr: &str) -> InstanceLoad {
    let mut out = InstanceLoad {
        addr: addr.to_string(),
        reachable: false,
        replica: false,
        nodes: 0,
        writes_total: 0,
        names: Vec::new(),
    };
    let key = match auth_key() {
        Ok(k) => k,
        Err(_) => return out,
    };
    let mut c = match Client::connect_auth(addr, CONNECT_TIMEOUT_MS, key.as_deref()) {
        Ok(c) => c,
        Err(_) => return out,
    };
    let names = match c.call(&Op::ListViews) {
        Ok(Reply::Views(v)) => v
            .into_iter()
            .map(|(n, _, _)| String::from_utf8_lossy(&n).into_owned())
            .collect::<Vec<_>>(),
        _ => return out,
    };
    // `Stats` 失败不推翻「这台可达」：清单已经拿到了。只把两个计数留在 0，
    // 选点于是退化到按树数决定 —— 少一个键不会选错方向，只会粗一点。
    let (nodes, writes, replica) = match c.call(&Op::Stats) {
        Ok(Reply::Stats(s)) => (s.nodes, s.writes_total, s.replica),
        _ => (0, 0, false),
    };
    out.reachable = true;
    out.names = names;
    out.nodes = nodes;
    out.writes_total = writes;
    out.replica = replica;
    out
}

/// 新视图（或 fork 树）落在哪台：**负载感知**的最闲实例（判据见
/// [`pick_least_loaded`]）。单实例集恒回唯一项，所以这是旧形状的自然退化而非特判。
///
/// 已存在的视图**不问这里** —— 引擎自己的 `ListViews` 才是权威
/// （[`find_tree_home`]），本函数只回答「还没有的地方放哪」。这条分工是安全的
/// 前提：改选点规则不会让任何一棵已存在的树读丢，因此可以随时换判据而不必先有
/// `view move`（treedb 档目前没有服务端搬迁）。
///
/// 旧规则是纯名字哈希：`hash % N` 对「建树那一刻」之外的负载一无所知，一台
/// 挂了三棵大视图、另一台空着，新树照样按哈希扔给前者 —— 多实例的写吞吐
/// 天花板于是从来摊不平。哈希在这里剩下的唯一价值是「问不到负载时的兜底」。
pub fn plan_placement(addrs: &[String], view: &str) -> Placement {
    if addrs.len() == 1 {
        return Placement {
            addr: addrs[0].clone(),
            how: "only instance",
            detail: None,
        };
    }
    let loads = engine_load(addrs);
    if let Some(i) = pick_least_loaded(&loads) {
        let l = &loads[i];
        return Placement {
            addr: l.addr.clone(),
            // 把依据写成一行数字：报告行是运维在建之前唯一能看到分布的地方。
            how: "least loaded",
            detail: Some(format!(
                "{} trees / {} nodes / {} writes",
                l.trees(),
                l.nodes,
                l.writes_total
            )),
        };
    }
    // 没有一台可写（全不可达，或全是只读副本）：退回顾名字哈希。不在此处报错
    // 是因为紧接着的 `TreedbStore::open` 会给出那台真实失败的原因，比这里编一个
    // 更准；`how` 保留这条退路，让报告行不假装均衡过。
    Placement {
        addr: hash_home(addrs, view),
        how: "no writable engine reachable",
        detail: None,
    }
}

/// 账本里的一行：一个被 sweep 过的地址。注册表名字可能没有（单条
/// `--meta-store` 没有操作者文件时就是这样）—— 那时仍要报出地址，否则 Storage
/// 页会少掉一台真在承载树的引擎。
#[derive(Clone, Debug)]
pub struct LedgerRow {
    pub name: Option<String>,
    pub addr: String,
    /// 在 `--meta-store` 的路由集里：新树只落它，读取也只走它。
    pub serving: bool,
    pub load: InstanceLoad,
}

/// treedb 档的放置账本。treedb 没有放置表，所以这里数的不是「有没有行」而是
/// 「这棵树的落点能不能被说清」：每个桶是一类**不同的**说不清，混成一桶就查不出
/// 是配置漏了注册、还是引擎挂了、还是有人绕过服务器手建了树。
#[derive(Clone, Debug, Default)]
pub struct TreedbLedger {
    /// 正常放置：路由集内、可达、有注册名、且不与别台重名的树数。
    pub placed_trees: u64,
    /// 路由集内的地址持有树，但注册表里没有任何名字指向它：控制台点不出这台，
    /// `--pg-instance` 也选不了它。
    pub unnamed_home: Vec<String>,
    /// 注册表里有名、但本服务器不路由过去的实例：库存而非落点，它上面的树在这里
    /// 根本读不到（`view create` 点名它会被拒）。
    pub off_serving: Vec<String>,
    /// 路由集内答不上来的地址：它们的树数**不可知**，不能当 0。
    pub unreachable: Vec<String>,
    /// 同一个名字落在两台**可写**实例上：违背「一名一树」，读取在
    /// [`find_tree_home`] 处直接 Err。副本上的影子名不算冲突，从 `placed_trees`
    /// 里也不重复计数。
    pub duplicates: Vec<String>,
}

/// 一次 sweep 覆盖「注册表 ∪ serve set」，行与账本同出。拆成两个函数各 sweep 一遍
/// 会造出两处互相矛盾的实例数 —— 一个规则两处实现的老毛病，一个入口挡掉。
pub fn storage_census(base: &std::path::Path, addrs: &[String]) -> (Vec<LedgerRow>, TreedbLedger) {
    let book = treedb_registry(base).unwrap_or_default();
    // 探测顺序：先 serve set（选点与读取只看它），再补注册表里多出的库存行，
    // 于是行序稳定，且「平局取靠前一台」与 `engine_load` 看到的是同一份顺序。
    let mut probe: Vec<String> = addrs.to_vec();
    for (_, a) in &book {
        if !probe.iter().any(|x| x == a) {
            probe.push(a.clone());
        }
    }
    let loads = engine_load(&probe);
    let rows: Vec<LedgerRow> = loads
        .iter()
        .map(|l| LedgerRow {
            name: book
                .iter()
                .find(|(_, a)| a == &l.addr)
                .map(|(n, _)| n.clone()),
            addr: l.addr.clone(),
            serving: addrs.iter().any(|s| s == &l.addr),
            load: l.clone(),
        })
        .collect();

    // 同名多机只在 serve set 内的**可写**可达实例之间判：`treedb-standby` 上每棵
    // 树都是主机的影子，把它算成冲突会把「装了热备」误报成「部署被写坏」，而
    // [`find_tree_home`] 也正是这么放行的 —— 一处判据两处不一致比判据本身更坑。
    // 库存行上的同名属于另一个部署的读取路径，报出来只会把别人的树误当成本机的冲突。
    let mut duplicates: Vec<String> = Vec::new();
    {
        let mut seen: Vec<String> = Vec::new();
        for r in rows
            .iter()
            .filter(|r| r.serving && r.load.reachable && !r.load.replica)
        {
            for n in &r.load.names {
                if seen.contains(n) && !duplicates.contains(n) {
                    duplicates.push(n.clone());
                } else if !seen.contains(n) {
                    seen.push(n.clone());
                }
            }
        }
    }

    let mut ledger = TreedbLedger {
        duplicates,
        ..Default::default()
    };
    for r in &rows {
        if !r.serving {
            if let Some(n) = &r.name {
                ledger.off_serving.push(n.clone());
            }
            continue;
        }
        if !r.load.reachable {
            ledger.unreachable.push(r.addr.clone());
            continue;
        }
        if r.load.replica {
            // 副本的树是主机的整台拷贝，主机那一行已经计过一次；再计会让「装了
            // 热备」在账面上凭空翻倍。它作为实例行仍然可见，只是不持有放置。
            continue;
        }
        let trees = r
            .load
            .names
            .iter()
            .filter(|n| !ledger.duplicates.contains(n))
            .count();
        if trees == 0 {
            continue;
        }
        match &r.name {
            // 有名字的地址才是「说得清的落点」；没名字的那台单列，数字不混进
            // placed —— 否则账面上「都放置好了」，而控制台上一台都看不见。
            Some(_) => ledger.placed_trees += trees as u64,
            None => ledger.unnamed_home.push(r.addr.clone()),
        }
    }
    (rows, ledger)
}

/// 这台引擎已经持有 `view` 的那一项地址；`Ok(None)` = 全**可达**表都没有这棵树。
/// 逐台 `ListViews`：treedb 没有放置表，引擎的清单就是唯一的真账 —— 哈希只决定
/// 新建落点，从不决定读取路径，所以「手工在某台建过树」也不会读丢。
/// 故障隔离：某台读不到**不连坐**其余实例——只要有一台**可达**且持有这棵树就返回
/// 它（对齐「kill 一个实例,其余实例上的视图仍可正常读写」）。只有在**没有任何可达
/// 实例**报告持有、且确有实例不可达时才 Err：此时「找不到」不能等价于「不存在」,
/// 否则 `store_for` 会在另一台上按可写句柄把一棵本已存在的树当新的重建。全部可达
/// 且无人持有 = 真 `None`。
///
/// 同名出现在多台可达实例上时分两种，必须分开：把 `treedb-standby` 接进 `--meta-store`
/// 逗号列表后，主机上的**每一棵树**在副本上都有影子，这不是「部署被旁路写坏」，而是
/// 装了热备的必然结果；此时写必须落主，副本只是拷贝。所以多命中时再问一次 `Stats`
/// 判副本，可写者唯一就放行它。只有**两台以上都可写**才是真的契约违背（对齐 PG 档
/// dangling 的 REFUSED 纪律）。多花的那一轮 `Stats` 只在多命中路径上，常见的「树在
/// 一台」仍是一次 `ListViews` 就返回，不给 `store_for` 的快路径加往返。
pub fn find_tree_home(addrs: &[String], view: &str) -> Result<Option<String>, String> {
    let mut hits: Vec<&String> = Vec::new();
    let mut down: Vec<&String> = Vec::new();
    // 拒因要随行：把一台实例判成「不可达」的那条错误，正是运维要看的下一句——
    // 引擎开了鉴权而 grovefs 没带 key、key 文件读不出来、握手被引擎拒，是三种
    // 完全不同的故障，只有地址列表分不开它们。原来这里 `let _ = e` 把错误整条
    // 丢掉，剩下的文案只能让用户去猜。同一份错误在多台实例上重复时只留一份，
    // 内嵌换行折成一行（单行消息不许带换行，见 cli_style 的换行守卫）。
    let mut why: Vec<String> = Vec::new();
    for a in addrs {
        match TreedbStore::list_views(a) {
            Ok(vs) => {
                if vs.iter().any(|v| v == view) {
                    hits.push(a);
                }
            }
            Err(e) => {
                down.push(a);
                let line = e.to_string().replace('\n', " | ");
                if !why.contains(&line) {
                    why.push(line);
                }
            }
        }
    }
    if hits.len() > 1 {
        return resolve_duplicate_hits(view, &hits);
    }
    match hits.len() {
        1 => Ok(Some(hits[0].clone())),
        0 if down.is_empty() => Ok(None),
        _ => Err(format!(
            "view '{view}' is not on any reachable treedb instance, but {} could not be read ({} of {}) — refusing to treat an unreadable engine as a missing tree: {}",
            down.len(),
            down.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
            addrs.len(),
            why.join("; "),
        )),
    }
}

/// 一个名字出现在多台可达实例上：按 `Stats.replica` 把它们分成主机与副本。
/// 恰好一台可写 → 那就是家；零台可写（全副本，或第二轮反而全失联）→ 回一个说得出
/// 原因的错误，绝不能挑一台副本去开可写句柄；两台以上可写 → 契约违背。
fn resolve_duplicate_hits(view: &str, hits: &[&String]) -> Result<Option<String>, String> {
    let join = |v: &[&String]| v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    let mut primaries: Vec<&String> = Vec::new();
    let mut replicas: Vec<&String> = Vec::new();
    let mut silent: Vec<&String> = Vec::new();
    for a in hits {
        let l = probe_load(a);
        if !l.reachable {
            silent.push(a);
        } else if l.replica {
            replicas.push(a);
        } else {
            primaries.push(a);
        }
    }
    match primaries.len() {
        1 => Ok(Some(primaries[0].clone())),
        0 => Err(format!(
            "view '{view}' is reported only by instances that are not writable treedb primaries ({} of them are read-only replicas: {}) — a standby holds a whole-engine copy of its primary's trees, so this name must be resolved against the primary; point --meta-store at the primary{}",
            replicas.len(),
            join(&replicas),
            if silent.is_empty() {
                String::new()
            } else {
                format!("; {} also stopped answering on the second read", join(&silent))
            }
        )),
        _ => Err(format!(
            "view '{view}' exists on multiple writable treedb instances ({}) — one tree per name is the contract; reconcile by hand",
            join(&primaries)
        )),
    }
}

/// 全表的视图名并集（排序去重）：`view list` 的 physical 半边。某台读不到就报错，
/// 不把半个清单当全数交给调用方 —— 与删除守卫同一条「证据缺失即拒绝」。
pub fn list_views_all(addrs: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for a in addrs {
        for v in TreedbStore::list_views(a).map_err(|e| format!("treedb list views at {a}: {e}"))? {
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// 同一台实例内的树复制：`view fork` 在 treedb 档的种子。源树逐目录 `readdir`
/// 走一遍（`NodeInfo` 自带 kind/data_ref/link_target/mode/uid/gid），目标树按同样
/// 的父 ino 形状重建。跨实例在调用处就拒绝（基与 fork 必须同机，同 PG 档的
/// graft 守卫）；硬链接本来就没有（`link_node` 回 EPERM），树里也就不可能有。
pub fn copy_tree(base: &str, dest: &str, addr: &str) -> io::Result<crate::meta::ForkStats> {
    let src = TreedbStore::open(addr, base, true)?;
    let dst = TreedbStore::open(addr, dest, false)?;
    // 引擎的 root ino 恒 1（`resolve_or_create_view` 里已验），与 ROOT_INO 同值。
    let root = crate::meta::ROOT_INO;
    let mut st = crate::meta::ForkStats { nodes: 0, blobs: 0 };
    let mut keys: Vec<String> = Vec::new();
    let mut stack: Vec<(i64, i64)> = vec![(root, root)];
    while let Some((s_ino, d_ino)) = stack.pop() {
        for e in src.readdir(s_ino) {
            match e.kind {
                crate::meta::NodeKind::Dir => {
                    let n = dst
                        .create_node(d_ino, &e.name, true, None, e.mode, e.uid, e.gid)
                        .map_err(|m| {
                            io::Error::other(format!("fork seed mkdir {dest}/{}: {m}", e.name))
                        })?;
                    st.nodes += 1;
                    stack.push((e.id, n));
                }
                crate::meta::NodeKind::Symlink => {
                    let t = e.link_target.clone().unwrap_or_default();
                    dst.create_symlink(d_ino, &e.name, &t, e.uid, e.gid)
                        .map_err(|m| {
                            io::Error::other(format!("fork seed symlink {dest}/{}: {m}", e.name))
                        })?;
                    st.nodes += 1;
                }
                _ => {
                    if let Some(k) = e.data_ref.as_deref().filter(|k| !k.is_empty()) {
                        // 与 SQLite/PG 档同义：distinct 内容键 = 新树与基共持的对象。
                        if !keys.iter().any(|x| x == k) {
                            keys.push(k.to_string());
                        }
                    }
                    dst.create_node(
                        d_ino,
                        &e.name,
                        false,
                        e.data_ref.as_deref(),
                        e.mode,
                        e.uid,
                        e.gid,
                    )
                    .map_err(|m| {
                        io::Error::other(format!("fork seed create {dest}/{}: {m}", e.name))
                    })?;
                    st.nodes += 1;
                }
            }
        }
    }
    st.blobs = keys.len() as i64;
    Ok(st)
}

/// 逐页走完一个目录，游标只按引擎给的 `next` 前进。
///
/// 两条不能含混的语义，都是 `page()` 会**丢行**带出来的（`nlink == 0` 那一档，
/// 见 [`TreedbStore::page`] 的注释）：
///
/// 1. **空页不等于到底。** 旧实现以「这页交回来 0 条」收尾，于是一整页刚好全被
///    丢光时，后面几千个名字会静悄悄地不见——`readdir` 少条目是没有任何报错机会
///    的那种错。现在收尾只认引擎的 `end`。
/// 2. **游标不能按交付数反推。** 旧实现 `off += got.len()`，丢一行就少进一格，
///    下一轮把已经消费过的行重读一遍（顶层表现为目录里出现重名）。`next` 是引擎
///    按**原始行**算的（treedb `apply.rs`：`next = off + inos.len()`，过滤在客户端
///    这一侧），所以它是唯一正确的推进量。
///
/// 代价如实说：`readdir_page` 的入参 `offset` 来自内核，内核数的是**交付**条数。
/// 丢过行之后拿它当原始游标会偏早几格，于是恢复扫描可能重发已有条目——POSIX 允许
/// readdir 重复，不允许整个漏掉，所以偏早是对的一侧。
///
/// 抽成自由函数而不是方法，只为了让这两条纪律能在没有真引擎的主机上被断言：
/// 正常 API 造不出「dentry 比 inode 新」那一档，而它恰恰是这套换算唯一会走到的
/// 分支。真引擎那一腿由 `tests/import_treedb.rs`（需要活的 `treedb-server`，无则
/// 自跳过）覆盖无丢行的常规形状。
fn walk_pages<F>(
    mut off: u64,
    want: usize,
    page_max: u32,
    mut fetch: F,
) -> Result<Vec<NodeInfo>, Fail>
where
    F: FnMut(u64, u32) -> Result<(Vec<NodeInfo>, u64, bool), Fail>,
{
    let mut out = Vec::new();
    loop {
        let room = want.saturating_sub(out.len());
        if room == 0 {
            return Ok(out);
        }
        // 每轮仍按 `PAGE` 行去问：`room` 只用来不把要的条目多取回来。
        let lim = room.min(page_max as usize) as u32;
        let (got, next, end) = fetch(off, lim)?;
        out.extend(got);
        if end || out.len() >= want {
            return Ok(out);
        }
        if next <= off {
            // 没到底却又不肯前进：协议违约。报错（调用方记一条日志）比原地
            // 打转或默默截断都好——后两者会把一次卡死藏成一句「目录就这么大」。
            return Err(Fail::db(format!(
                "treedb ReadDirPlus: page cursor did not advance at row {off}"
            )));
        }
        off = next;
    }
}

impl TreedbStore {
    /// 连接 + 把 view 对上号。`readonly` 档绝不在远端建树：只查，查不到就失败
    /// （standby 不该有创建权）。
    pub fn open(addr: &str, view: &str, readonly: bool) -> io::Result<Self> {
        // 先定密钥再拨号：配错了要在第一条连接之前就报清楚，别让「连上了
        // 但每个 op 都 EADV」变成现场症状。
        let key = auth_key().map_err(io::Error::other)?;
        let n = conn_count();
        let mut conns = Vec::with_capacity(n);
        for _ in 0..n {
            let c = Client::connect_auth(addr, CONNECT_TIMEOUT_MS, key.as_deref())
                .map_err(|e| io::Error::other(format!("treedb connect {addr}: {e}")))?;
            conns.push(Mutex::new(c));
        }
        let mut st = TreedbStore {
            addr: addr.to_string(),
            view: view.to_string(),
            view_id: 0,
            conns,
            key,
            rr: AtomicUsize::new(0),
            readonly,
            epoch: Arc::new(AtomicI64::new(0)),
            fence: Arc::new(AtomicU64::new(0)),
        };
        // 建在第一个 store 上的 view 由这里负责；`view create` 走的是同一个入口。
        st.view_id = if readonly {
            st.lookup_view_id()?.ok_or_else(|| {
                io::Error::other(format!("treedb: view '{view}' does not exist (readonly)"))
            })?
        } else {
            st.resolve_or_create_view()?
        };
        Ok(st)
    }

    /// 删掉一个 view 的整棵树。返回 `Ok(false)` = 本来就没有。
    pub fn drop_view(addr: &str, view: &str) -> io::Result<bool> {
        let key = auth_key().map_err(io::Error::other)?;
        let mut c = Client::connect_auth(addr, CONNECT_TIMEOUT_MS, key.as_deref())
            .map_err(|e| io::Error::other(format!("treedb connect {addr}: {e}")))?;
        match c.call(&Op::DropView {
            name: view.as_bytes().to_vec(),
        }) {
            Ok(Reply::Ok) => Ok(true),
            Ok(Reply::Err {
                code: errno::ENOENT,
                ..
            }) => Ok(false),
            Ok(Reply::Err { code, msg }) => Err(io::Error::other(format!(
                "treedb DropView '{view}': errno {code} ({})",
                String::from_utf8_lossy(&msg)
            ))),
            Ok(other) => Err(io::Error::other(unexpected("treedb DropView", &other))),
            Err(e) => Err(io::Error::other(format!("treedb DropView '{view}': {e}"))),
        }
    }

    /// 这个 treedb 实例里现存的 view 名（`view list` 在 treedb 档下的权威来源）。
    pub fn list_views(addr: &str) -> io::Result<Vec<String>> {
        let key = auth_key().map_err(io::Error::other)?;
        let mut c = Client::connect_auth(addr, CONNECT_TIMEOUT_MS, key.as_deref())
            .map_err(|e| io::Error::other(format!("treedb connect {addr}: {e}")))?;
        match c.call(&Op::ListViews) {
            Ok(Reply::Views(v)) => Ok(v
                .into_iter()
                .map(|(name, _, _)| String::from_utf8_lossy(&name).into_owned())
                .collect()),
            Ok(other) => Err(io::Error::other(unexpected("treedb ListViews", &other))),
            Err(e) => Err(io::Error::other(format!("treedb ListViews: {e}"))),
        }
    }

    /// URI → 地址；不是 treedb scheme 时给 `None`。
    pub fn addr_of(uri: &str) -> Result<Option<String>, String> {
        if is_treedb_store(uri) {
            parse_addr(uri).map(Some)
        } else {
            Ok(None)
        }
    }

    // ---------------------------------------------------------------- 传输层

    /// 取一条连接的索引。round-robin 不做负载判定：连接数是个位数，
    /// 真正决定并行度的是「同一刻有几条不在等应答」。
    fn slot(&self) -> usize {
        self.rr.fetch_add(1, Ordering::Relaxed) % self.conns.len()
    }

    /// 发一个 op、收它的应答。传输失败时**只对只读 op** 重连重试一次：
    /// 写 op 的失败可能发生在「引擎已提交、应答没读到」之后，重发就是二次生效
    /// （`Create` 变 `EEXIST`、`RefUp` 把计数加两遍）。写失败让调用方看到 EIO。
    fn xcall(&self, op: &Op) -> Result<Reply, Fail> {
        let i = self.slot();
        let mut g = self.conns[i].lock();
        match g.call(op) {
            Ok(r) => Ok(r),
            Err(e) if op.is_readonly() => {
                let again =
                    Client::connect_auth(&self.addr, CONNECT_TIMEOUT_MS, self.key.as_deref());
                let last = match again {
                    Ok(c) => {
                        *g = c;
                        match g.call(op) {
                            Ok(r) => return Ok(r),
                            Err(e2) => e2.to_string(),
                        }
                    }
                    Err(re) => format!("{e}; reconnect: {re}"),
                };
                Err(Fail::db(format!("treedb transport: {last}")))
            }
            Err(e) => Err(Fail::db(format!("treedb transport: {e}"))),
        }
    }

    /// 一次 pipeline：同一批回包按请求顺序返回，长度与入参一致。
    fn xpipe(&self, ops: &[Op]) -> Result<Vec<Reply>, Fail> {
        let i = self.slot();
        let mut g = self.conns[i].lock();
        // pipeline 里可能混着写（attrs 批取混着 Setattr 的场景本 spike 没有），
        // 所以一律不自动重试。
        g.pipeline(ops)
            .map_err(|e| Fail::db(format!("treedb pipeline: {e}")))
    }

    /// 把 [`Reply::Err`] 变成 [`Fail`]，其余原样交出。
    fn val(r: Reply) -> Result<Reply, Fail> {
        match r {
            Reply::Err { code, msg } => Err(Fail::code(code, msg)),
            other => Ok(other),
        }
    }

    fn want_node(r: Reply) -> Result<Node, Fail> {
        match Self::val(r)? {
            Reply::Node(n) => Ok(n),
            other => Err(Fail::db(unexpected("treedb: expected Node", &other))),
        }
    }

    fn want_freed(r: Reply) -> Result<Option<String>, Fail> {
        match Self::val(r)? {
            Reply::NodeRef(d) => Ok(key_to_str(&d)),
            other => Err(Fail::db(unexpected(
                "treedb: expected NodeRef (GC 线索)",
                &other,
            ))),
        }
    }

    fn want_ok(r: Reply) -> Result<(), Fail> {
        match Self::val(r)? {
            Reply::Ok | Reply::Pong => Ok(()),
            other => Err(Fail::db(unexpected("treedb: expected Ok", &other))),
        }
    }

    // ---------------------------------------------------------------- 视图

    fn lookup_view_id(&self) -> Result<Option<u32>, Fail> {
        let want = self.view.as_bytes();
        match self.xcall(&Op::ListViews) {
            Ok(Reply::Views(v)) => Ok(v
                .into_iter()
                .find(|(n, _, _)| n == want)
                .map(|(_, id, _)| id)),
            Ok(r) => Err(Fail::db(format!("treedb ListViews: {r:?}"))),
            Err(e) => Err(e),
        }
    }

    /// `CreateView`，名字已存在就退回查 id —— 这正是 grovefs「同一个 view 第二次
    /// open」的常见路径，不是错误。
    fn resolve_or_create_view(&self) -> Result<u32, Fail> {
        let op = Op::CreateView {
            name: self.view.as_bytes().to_vec(),
        };
        match self.xcall(&op) {
            Ok(Reply::View { id, root }) => {
                // 引擎的 root ino 恒 1，grovefs 的 `ROOT_INO` 也是 1。不是 1 就说明
                // 两边假设漂了，后面每条路径解析都会错，必须在这里拦住。
                if root != crate::meta::ROOT_INO as u64 {
                    return Err(Fail::db(format!(
                        "treedb: view root ino {root} != grovefs ROOT_INO"
                    )));
                }
                Ok(id)
            }
            Ok(Reply::Err {
                code: errno::EEXIST,
                ..
            }) => self
                .lookup_view_id()?
                .ok_or_else(|| Fail::db("treedb: CreateView said EEXIST but ListViews has no row")),
            Ok(other) => Err(Fail::db(unexpected("treedb CreateView", &other))),
            Err(e) => Err(e),
        }
    }

    fn vid(&self) -> u32 {
        self.view_id
    }

    /// 写路径的统一闸门：只读档不碰引擎。
    fn gate_write(&self) -> Result<(), Fail> {
        if self.readonly {
            Err(Fail::code(
                errno::EROFS,
                "readonly store".as_bytes().to_vec(),
            ))
        } else {
            Ok(())
        }
    }

    // ---------------------------------------------------------------- 名字空间

    /// 一页目录：一条 `ReadDirPlus` 同时拿回 ino/kind/name/属性四个平行数组。
    ///
    /// 以前这里是 `ReadDir` + ⌈N/64⌉ 批 `Getattr`（那一批走 pipeline，不是逐条
    /// 往返，但一页仍然要多个往返、多张应答帧）。引擎自协议 v3 就有带属性的那一
    /// 档，本层 pin 的版本里始终有 —— 换过来之后一整页只有**一次**往返。
    ///
    /// 要补的唯一例外是符号链接：`NodeAttr` 为了不让每条重付 ino/kind/name 三份
    /// 字节，索性不带 `link`（treedb 仓 `DESIGN.md` §4.2），所以这一页里的 symlink
    /// 还得各取一次属性。数据目录里 symlink 罕见，这个补丁通常整页为空。
    ///
    /// 取**原始游标** `offset` 处起的 `limit` 行，并附上引擎给的下一页游标。
    ///
    /// 返回的是 `(可交付条目, 引擎的 next, 引擎的 end)`：`next`/`end` 必须原样
    /// 交给调用方，因为这一层会丢行（下面 `nlink == 0` 那一档），「交付了几条」
    /// 与「消费了几行」不是一回事。游标的换算纪律在 [`walk_pages`] 里。
    fn page(
        &self,
        parent: i64,
        offset: u64,
        limit: u32,
    ) -> Result<(Vec<NodeInfo>, u64, bool), Fail> {
        let op = Op::ReadDirPlus {
            view: self.vid(),
            parent: parent as u64,
            offset,
            limit,
        };
        let (inos, kinds, names, attrs, next, end) = match Self::val(self.xcall(&op)?)? {
            Reply::DirentsPlus {
                inos,
                kinds,
                names,
                attrs,
                next,
                end,
            } => (inos, kinds, names, attrs, next, end),
            other => return Err(Fail::db(unexpected("treedb ReadDirPlus", &other))),
        };
        // 四条数组同长是引擎侧的承诺（少一项就是整页错位，那比一个零属性糟得多），
        // 但这是一份跨版本的线协议，宁可在这里当断言查一遍，也不要拿越界下标去索引。
        if kinds.len() != inos.len() || attrs.len() != inos.len() || names.len() != inos.len() {
            return Err(Fail::db(format!(
                "treedb DirentsPlus: parallel arrays disagree ({} ino / {} kind / {} attr / {} name)",
                inos.len(),
                kinds.len(),
                attrs.len(),
                names.len()
            )));
        }
        let mut out = Vec::with_capacity(inos.len());
        let mut links: Vec<u64> = Vec::new();
        for i in 0..inos.len() {
            // `nlink == 0` 只可能是引擎那档「dentry 比 inode 新」的兜底零值（真节点
            // 至少有一条名字）。按 POSIX「readdir 可以返回刚消失的名字」走宽松一侧：
            // 这一条整个不交，绝不回半个条目 —— 与 `ReadDir` + `Getattr` 那版的
            // `filter_map` 行为一致。
            if attrs[i].nlink == 0 {
                continue;
            }
            let kind = Kind::from_code(kinds[i]).map_err(|e| {
                Fail::db(format!(
                    "treedb DirentsPlus: kind byte {} at row {i}: {e}",
                    kinds[i]
                ))
            })?;
            let kind = kind_of(kind);
            if matches!(kind, NodeKind::Symlink) {
                links.push(inos[i]);
            }
            let a = &attrs[i];
            out.push(NodeInfo {
                id: inos[i] as i64,
                parent_id: parent,
                name: String::from_utf8_lossy(names.get(i)).into_owned(),
                kind,
                data_ref: key_to_str(&a.data_ref),
                link_target: None,
                mode: a.mode,
                uid: a.uid,
                gid: a.gid,
                mtime: ms_to_s(a.mtime),
                atime: ms_to_s(a.atime),
                ctime: ms_to_s(a.ctime),
                nlink: a.nlink as u64,
                size: a.size,
            });
        }
        if !links.is_empty() {
            let filled: HashMap<i64, Option<String>> = self
                .attrs(&links)?
                .into_iter()
                .map(|n| (n.id, n.link_target))
                .collect();
            for n in out.iter_mut() {
                if matches!(n.kind, NodeKind::Symlink) {
                    n.link_target = filled.get(&n.id).cloned().flatten();
                }
            }
        }
        Ok((out, next, end))
    }

    /// 从原始游标 `off` 起连取若干页，直到凑满 `want` 条**可交付**条目或引擎说到底。
    ///
    /// 这一层存在的理由全在 `page()` 会丢行：一整页都被丢光时，「这页没货」不等于
    /// 「目录到底」，按交付条数反推游标又会把同一批行重读一遍。两条都通到
    /// [`walk_pages`]，那里有可跑的断言。
    fn pages_run(&self, parent: i64, off: u64, want: usize) -> Result<Vec<NodeInfo>, Fail> {
        walk_pages(off, want, PAGE, |o, lim| self.page(parent, o, lim))
    }

    /// 一批 ino 的属性，按 [`ATTR_BATCH`] 分块走 pipeline。
    ///
    /// `page()` 改走 `ReadDirPlus` 之后，这是全文件唯一还在逐条取属性的地方，而且
    /// 只在「这一页里有符号链接」时才被调用 —— 为的是 `NodeAttr` 故意不带
    /// 的 `link` 字段。
    fn attrs(&self, inos: &[u64]) -> Result<Vec<NodeInfo>, Fail> {
        let mut out = Vec::with_capacity(inos.len());
        for chunk in inos.chunks(ATTR_BATCH) {
            let ops: Vec<Op> = chunk
                .iter()
                .map(|&ino| Op::Getattr {
                    view: self.vid(),
                    ino,
                })
                .collect();
            for r in self.xpipe(&ops)? {
                if let Ok(n) = Self::want_node(r) {
                    out.push(info_of(&n));
                }
                // 取不到属性的 ino 直接消失：目录项比 inode 新（并发 unlink）时
                // 这就是正确行为，别拿一个假属性去填 FUSE 回复。
            }
        }
        Ok(out)
    }

    fn page_all(&self, parent: i64) -> Result<Vec<NodeInfo>, Fail> {
        // usize::MAX = 「要多少有多少」：`walk_pages` 每轮只按 `PAGE` 行去问引擎，
        // 什么时候停由引擎的 `end` 说，不由这里的预算说。
        self.pages_run(parent, 0, usize::MAX)
    }

    /// 建一条 inode。`Reply::Node` 已带全属性，所以 `*_with_attr` 不必二次读。
    fn create(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<Node, Fail> {
        self.gate_write()?;
        let v = self.vid();
        let name = name.as_bytes().to_vec();
        let op = if is_dir {
            Op::Mkdir {
                view: v,
                parent: parent as u64,
                name,
                mode,
                uid,
                gid,
            }
        } else {
            Op::Create {
                view: v,
                parent: parent as u64,
                name,
                mode,
                uid,
                gid,
            }
        };
        Self::want_node(self.xcall(&op)?)
    }

    /// 把内容对象键挂到 inode 上（引擎侧记账，见 `SA_DATA_REF`）。
    fn attach(&self, ino: i64, data_ref: &str) -> Result<Node, Fail> {
        let op = Op::Setattr {
            view: self.vid(),
            ino: ino as u64,
            valid: SA_DATA_REF,
            mode: 0,
            uid: 0,
            gid: 0,
            size: 0,
            atime: 0,
            mtime: 0,
            data_ref: data_ref.as_bytes().to_vec(),
            ref_bytes: 0,
        };
        Self::want_node(self.xcall(&op)?)
    }

    /// grovefs 的一个 `unlink` covers 文件与目录，引擎里是 `Unlink`/`Rmdir` 两条
    /// op 且各自有 EISDIR/ENOTDIR 守卫。先按文件试，撞 EISDIR 再按目录试：
    /// 常见路径一次往返，代价是「删目录」两次往返。
    ///
    /// 分流必须读**应答里的** `Reply::Err`，不能读 `xcall` 的 `Err`：引擎答的
    /// POSIX errno 是一条成功的传输（`Ok(Reply::Err{..})`），只有传输/协议故障
    /// 才是 `Err`，而那种 `Fail` 的 `code` 恒为 `None`（见 [`Fail`] 的文档）。
    /// 写错一层的代价是整条 `Rmdir` 分支永不触发 —— `want_freed` 会把那枚
    /// EISDIR 压成 [`MetaError::TypeMismatch`]，挂载口再把它答成 `ENOTDIR`，
    /// 于是 treedb 档的每一次 `rmdir` 都删不掉任何东西。
    /// （`create_view` 里对 EEXIST 的分流就是这个形状。）
    fn unlink_any(&self, parent: i64, name: &str) -> Result<Option<String>, Fail> {
        self.gate_write()?;
        let v = self.vid();
        let n = name.as_bytes().to_vec();
        let op = Op::Unlink {
            view: v,
            parent: parent as u64,
            name: n.clone(),
        };
        match self.xcall(&op)? {
            Reply::Err {
                code: errno::EISDIR,
                ..
            } => Self::want_freed(self.xcall(&Op::Rmdir {
                view: v,
                parent: parent as u64,
                name: n,
            })?),
            other => Self::want_freed(other),
        }
    }

    /// 属性类写入的公共部分：`Setattr` 只带自己那一位 valid。
    /// 参数就是 FUSE setattr 掩码的形状（同 `engine.rs`/`pg_store.rs` 的对应方法），
    /// 不为过 clippy 的 arity 线而拆散它。
    #[allow(clippy::too_many_arguments)]
    fn setattr(&self, ino: i64, valid: u32, mode: u32, uid: u32, gid: u32, atime: i64, mtime: i64) {
        if self.readonly {
            return;
        }
        let op = Op::Setattr {
            view: self.vid(),
            ino: ino as u64,
            valid,
            mode,
            uid,
            gid,
            size: 0,
            atime,
            mtime,
            data_ref: Vec::new(),
            ref_bytes: 0,
        };
        // 与 SQLite/PG 档一致：这些方法在 trait 里就没有返回位，属性写失败
        // 只能靠上层下一次 getattr 自己发现。
        let _ = self.xcall(&op).and_then(Self::want_ok);
    }
}

impl MetaProvider for TreedbStore {
    fn lookup(&self, parent: i64, name: &str) -> Option<NodeInfo> {
        let op = Op::Lookup {
            view: self.vid(),
            parent: parent as u64,
            name: name.as_bytes().to_vec(),
        };
        self.xcall(&op)
            .ok()
            .and_then(|r| Self::want_node(r).ok())
            .map(|n| info_of(&n))
    }

    fn getattr(&self, ino: i64) -> Option<NodeInfo> {
        let op = Op::Getattr {
            view: self.vid(),
            ino: ino as u64,
        };
        self.xcall(&op)
            .ok()
            .and_then(|r| Self::want_node(r).ok())
            .map(|n| info_of(&n))
    }

    fn readdir(&self, parent: i64) -> Vec<NodeInfo> {
        match self.page_all(parent) {
            Ok(v) => v,
            Err(f) => {
                log_list_failure("readdir", parent, &f);
                Vec::new()
            }
        }
    }

    fn readdir_page(&self, parent: i64, offset: usize, limit: usize) -> Vec<NodeInfo> {
        if limit == 0 {
            return Vec::new();
        }
        let lim = limit.min(u32::MAX as usize) as u32;
        match self.pages_run(parent, offset as u64, lim as usize) {
            Ok(v) => v,
            Err(f) => {
                log_list_failure("readdir_page", parent, &f);
                Vec::new()
            }
        }
    }

    /// 引擎的 `ReadDir` 就是 `offset/limit` 分页（offset = 已返回条目数），
    /// 与这里要的页语义同形，所以照 PG 档一样开。
    fn supports_paged_readdir(&self) -> bool {
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn create_node(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<i64, MetaError> {
        self.create_node_with_attr(parent, name, is_dir, data_ref, mode, uid, gid)
            .map(|n| n.id)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_node_with_attr(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<NodeInfo, MetaError> {
        let mut n = self.create(parent, name, is_dir, mode, uid, gid)?;
        if let Some(k) = data_ref.filter(|k| !k.is_empty()) {
            n = self.attach(n.ino as i64, k).map_err(|f| f.to_meta())?;
        }
        Ok(info_of(&n))
    }

    fn create_symlink(
        &self,
        parent: i64,
        name: &str,
        target: &str,
        uid: u32,
        gid: u32,
    ) -> Result<i64, MetaError> {
        self.create_symlink_with_attr(parent, name, target, uid, gid)
            .map(|n| n.id)
    }

    fn create_symlink_with_attr(
        &self,
        parent: i64,
        name: &str,
        target: &str,
        uid: u32,
        gid: u32,
    ) -> Result<NodeInfo, MetaError> {
        self.gate_write().map_err(|f| f.to_meta())?;
        let op = Op::Symlink {
            view: self.vid(),
            parent: parent as u64,
            name: name.as_bytes().to_vec(),
            target: target.as_bytes().to_vec(),
            uid,
            gid,
        };
        let n = self
            .xcall(&op)
            .and_then(Self::want_node)
            .map_err(|f| f.to_meta())?;
        Ok(info_of(&n))
    }

    /// `Op::Link`（引擎 v0.5.0 起）：一个 inode 的第二条目录项。`link(2)` 不改属主
    /// 也不改任何 inode 属性，引擎侧只做 dentry 复制与 `nlink` +1；`ln` 在只读名字
    /// 空间上的失败同样可见（`gate_write`），绝不返回「成功了但其实又建了一条
    /// dentry」。
    fn link_node(&self, src_ino: i64, new_parent: i64, new_name: &str) -> Result<i64, MetaError> {
        self.gate_write().map_err(|f| f.to_meta())?;
        let op = Op::Link {
            view: self.vid(),
            ino: src_ino as u64,
            parent: new_parent as u64,
            name: new_name.as_bytes().to_vec(),
        };
        self.xcall(&op)
            .and_then(Self::want_node)
            .map(|n| n.ino as i64)
            .map_err(|f| f.to_meta())
    }

    fn unlink(&self, parent: i64, name: &str) -> Result<Option<String>, MetaError> {
        self.unlink_any(parent, name).map_err(|f| f.to_meta())
    }

    fn rename(
        &self,
        parent: i64,
        name: &str,
        new_parent: i64,
        new_name: &str,
        noreplace: bool,
    ) -> Result<Option<String>, MetaError> {
        self.gate_write().map_err(|f| f.to_meta())?;
        let op = Op::Rename {
            view: self.vid(),
            old_parent: parent as u64,
            old_name: name.as_bytes().to_vec(),
            new_parent: new_parent as u64,
            new_name: new_name.as_bytes().to_vec(),
            flags: if noreplace { RENAME_NOREPLACE } else { 0 },
        };
        // 应答里的 GC 线索与 SQLite/PG 档的 `Ok(Some(key))` 同位：调用方拿它去
        // `backend.remove(key)`。判定在引擎侧与删 dentry 同 op 完成，所以没有
        // 「先 unlink 再问引用数」那个窗口。
        self.xcall(&op)
            .and_then(Self::want_freed)
            .map_err(|f| f.to_meta())
    }

    fn set_mode(&self, ino: i64, mode: u32) {
        self.setattr(ino, SA_MODE, mode, 0, 0, 0, 0);
    }

    fn set_uid_gid(&self, ino: i64, uid: u32, gid: u32) {
        self.setattr(ino, SA_UID | SA_GID, 0, uid, gid, 0, 0);
    }

    fn set_times(&self, ino: i64, atime: Option<i64>, mtime: Option<i64>) {
        if atime.is_none() && mtime.is_none() {
            return;
        }
        // 引擎的 Setattr 是「valid 位说改哪个就改哪个」，一次调用带两位。
        let mut valid = 0u32;
        let (mut a, mut m) = (0i64, 0i64);
        if let Some(x) = atime {
            valid |= SA_ATIME;
            a = s_to_ms(x);
        }
        if let Some(x) = mtime {
            valid |= SA_MTIME;
            m = s_to_ms(x);
        }
        self.setattr(ino, valid, 0, 0, 0, a, m);
    }

    fn touch_mtime(&self, ino: i64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.set_times(ino, None, Some(now));
    }

    /// 锁：见模块头。这里**不给语义**，给一个诚实的失败。
    fn lock_op(
        &self,
        _ino: i64,
        _owner: u64,
        _start: u64,
        _end: u64,
        _ty: LockType,
        _pid: u32,
        _sid: u64,
    ) -> Result<Option<LockConflict>, MetaError> {
        Err(Fail::code(
            errno::EPERM,
            b"treedb locks are per-inode, not per byte-range; POSIX record locks are not served here".to_vec(),
        )
        .to_meta())
    }

    /// 与 `lock_op` 一致：既然从不授予锁，`F_GETLK` 也就没有阻塞者。
    fn get_lock(
        &self,
        _ino: i64,
        _owner: u64,
        _start: u64,
        _end: u64,
        _ty: LockType,
    ) -> Option<LockConflict> {
        None
    }

    fn release_locks_of_owner(&self, _owner: u64) {}

    fn renew_locks(&self, _sid: u64) {}

    fn fence_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.fence)
    }

    /// 整棵树走一遍（`du` / `gc check` 的服务侧数据源）。每目录一次 `ReadDir`
    /// 分页 + 批 `Getattr`，所以千级目录是几十次往返 —— 够用，但不是 PG 档那种
    /// 一条 SQL 的量级。
    fn dump_tree(&self) -> Vec<(i64, i64, String, bool, Option<String>)> {
        let mut out = Vec::new();
        let root = crate::meta::ROOT_INO;
        let mut queue = vec![root];
        // 迭代而不是递归：目录深度是调用方给的输入，栈不该由它决定。
        while let Some(dir) = queue.pop() {
            let entries = match self.page_all(dir) {
                Ok(v) => v,
                Err(f) => {
                    // `dump_tree` 没有失败通道（trait 签名只回 `Vec`），所以「少了
                    // 一条子树」至少要被听见：`du` 拿这份 dump 算用量，静默返回
                    // 局部结果就是少报。
                    eprintln!(
                        "treedb dump_tree: listing ino {dir} failed ({}) — the dump is INCOMPLETE",
                        f.msg
                    );
                    break;
                }
            };
            for e in entries {
                if e.kind == NodeKind::Dir {
                    queue.push(e.id);
                }
                let is_dir = e.is_dir();
                out.push((e.id, e.parent_id, e.name, is_dir, e.data_ref));
            }
        }
        out
    }
}

/// `MetaStore` 上那几个非 trait 的方法（HA/池/备份）在 treedb 档下的回答。
impl TreedbStore {
    pub fn get_epoch(&self) -> i64 {
        self.epoch.load(Ordering::Relaxed)
    }

    pub fn set_epoch(&self, e: i64) -> io::Result<()> {
        self.epoch.store(e, Ordering::Relaxed);
        self.fence.store(e.max(0) as u64, Ordering::Relaxed);
        Ok(())
    }

    /// 与 PG 档同一条消息：原生 HA 是 SQLite 的 `VACUUM INTO`，这里没有对应物。
    pub fn backup_to_bytes(&self) -> io::Result<Vec<u8>> {
        Err(io::Error::other(
            "GroveFS-native HA snapshot is SQLite-only; treedb has no snapshot shipping yet \
             (single instance, its own WAL + checkpoint)",
        ))
    }

    /// treedb 的连接是 open 时定死的 `GROVEFS_TREEDB_CONNS` 条，没有「burst 之后
    /// 缩回地板」这回事，所以 sweeper 问的时候答 0，但**别**据此关掉回收线程：
    /// 这个后端真正的资源回收单位是整个 store（`rt.evict()`）。
    pub fn shrink_pools(&self) -> usize {
        0
    }

    /// 诊断用：地址、view id、连接数。给 banner 与 `view info` 留一个可读出口。
    pub fn describe(&self) -> String {
        format!(
            "treedb {} view='{}' id={} conns={}",
            self.addr,
            self.view,
            self.view_id,
            self.conns.len()
        )
    }
}

// ---- managed instance registry (the console's treedb plane) ---------------
//
// treedb 仍是 EXPERIMENTAL。`StoreKind::Treedb(addrs)` 装的是 `--meta-store`
// 逗号列表展开出的**路由集**：新树按名字哈希落其中一台（[`plan_placement`]），
// 已存在的树逐台问引擎（[`find_tree_home`]）；grovefs 仍没有服务端 treedb 搬迁。
// 注册表文件本身面向网页端：
//
// - 控制面（view 定义、api key、web 账号）留在**本地 SQLite**，所以没有哪一条
//   注册表记录是 PG 意义上的 `control`——每张卡片 `control:false`；地址属于本
//   meta-server serving 集合的那些是 **serving**（本机新树的候选落点）。
// - 注册/编辑/删除都在网页端完成；删除守卫**如实拒绝**而非假装迁移：serving 记录
//   删不掉（要换它得改 `--meta-store` 重启），其余记录只要该服务器还报有视图就
//   删不掉（没有搬迁通道），空清单且非 serving 才允许遗忘。
// - 与 PG 档一致，证据缺失即拒绝：读不到某服务器的视图清单 = 无法证明它是空的，
//   于是拒绝删除，而不是放行。

/// 受管 treedb 注册表在 `--meta-dir` 下的文件名。
pub const TREEDB_REGISTRY_FILE: &str = "treedb_instances.conf";

/// 本 base 下受管注册表的路径。
pub fn treedb_registry_path(base: &std::path::Path) -> std::path::PathBuf {
    base.join(TREEDB_REGISTRY_FILE)
}

/// 与 PG 档同一套实例名规则：1-24 个 `[A-Za-z0-9_-]`。放置行、日志、卡片都按
/// 这个名字引用一台服务器，绝不用 URI。
fn valid_treedb_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 24
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 拨一次并列出视图，用来证明一个 `host:port` 真的是活的 treedb 服务器（走与
/// 其它连接相同的 `GROVEFS_TREEDB_KEY_FILE` 认证）。返回视图数，省得调用方
/// 再拨一次。错误串只点名地址与引擎原文。
fn probe_treedb_addr(addr: &str) -> Result<usize, String> {
    let a = addr.trim();
    if a.is_empty() {
        return Err("a treedb instance address is HOST:PORT (got empty)".to_string());
    }
    a.parse::<std::net::SocketAddr>()
        .map_err(|e| format!("treedb address '{a}': {e}"))?;
    let views = TreedbStore::list_views(a)
        .map_err(|e| format!("cannot reach a treedb server at {a}: {e}"))?;
    Ok(views.len())
}

/// 读注册表：按文件顺序返回 `(name, addr)`。文件不存在 = 空清单（serving 条目在
/// 启动时由 [`adopt_treedb_spec`] 收养进来）。
pub fn treedb_registry(base: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    let path = treedb_registry_path(base);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, addr)) = line.split_once('=') else {
            return Err(format!(
                "bad line '{line}' in {} (expected `name = host:port`)",
                path.display()
            ));
        };
        out.push((name.trim().to_string(), addr.trim().to_string()));
    }
    Ok(out)
}

/// 原子重写注册表：tmp + rename。注释头写清楚路由语义只覆盖 `--meta-store` 里的
/// 地址，其余条目是清单，免得后来者以为加一行就能让新视图落过去。
fn write_treedb_registry(base: &std::path::Path, insts: &[(String, String)]) -> Result<(), String> {
    let path = treedb_registry_path(base);
    let mut text = "# GroveFS-managed treedb instance registry — edited by the web console's\n\
        # storage page (`storage.*`, admin only). treedb is EXPERIMENTAL: the meta-server\n\
        # places new trees on the least-loaded writable engine of the `--meta-store` address\n\
        # set only; other\n\
        # lines here are inventory. Existing trees always resolve by engine listing.\n\
        # The control plane stays in local SQLite.\n"
        .to_string();
    for (name, addr) in insts {
        text.push_str(&format!("{name} = {addr}\n"));
    }
    let tmp = path.with_extension("conf.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

/// 在册名字之外挑一个不冲突的名字：原名可用就用原名，否则加 `-2`、`-3`…
/// 后缀不得突破 `valid_treedb_name` 的 24 字符上限，所以必要时截短词干。
///
/// 这不是防御性装饰：注册表按**名字**寻址（`storage.update/remove/preview` 都是
/// `find(|(n, _)| n == name)` 取第一条），两条同名行等于把后面的那台服务器从所有
/// 写动词面前藏起来，网页端也把两张卡片折叠成一个键。
fn unique_name(taken: &[String], desired: &str) -> String {
    if !taken.iter().any(|n| n == desired) {
        return desired.to_string();
    }
    for i in 2u32..1000 {
        let suffix = format!("-{i}");
        let stem: String = desired
            .chars()
            .take(24usize.saturating_sub(suffix.len()))
            .collect();
        let cand = format!("{stem}{suffix}");
        if !taken.iter().any(|n| n == &cand) {
            return cand;
        }
    }
    // 一千条同名行不会发生，但服务端路径绝不 panic：退回原名，让调用方的重名
    // 守卫（`treedb_add`）去拒绝，而不是悄悄写下一条冲突行。
    desired.to_string()
}

/// 确保本机 serving 地址在册：首次启动时收养，第一个叫 `primary`，后续地址取
/// 不冲突的名字（旧版把每条都写成 `primary`，见 [`unique_name`]）。已有文件保持
/// 为准（网页端编辑跨重启存活）。返回是否真的写了文件（供 banner 判新）。
pub fn adopt_treedb_spec(base: &std::path::Path, addr: &str) -> Result<bool, String> {
    let addr = addr.trim();
    let mut insts = treedb_registry(base)?;
    if insts.iter().any(|(_, a)| a == addr) {
        return Ok(false);
    }
    let taken: Vec<String> = insts.iter().map(|(n, _)| n.clone()).collect();
    let name = unique_name(&taken, "primary");
    insts.insert(0, (name, addr.to_string()));
    write_treedb_registry(base, &insts)?;
    Ok(true)
}

/// 修历史遗留的重名：保留每条名字的第一次出现，之后的依次加后缀。返回
/// `(旧名, 新名)` 供启动日志点名——操作员手改过的那本书以他为准，这里只把
/// 无法寻址的重复项分开，不改任何地址、不删任何行。
pub fn treedb_repair_names(base: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    let insts = treedb_registry(base)?;
    let mut taken: Vec<String> = Vec::new();
    let mut fixed = Vec::new();
    let mut out = Vec::new();
    for (name, addr) in insts {
        let keep = unique_name(&taken, &name);
        if keep != name {
            fixed.push((name.clone(), keep.clone()));
        }
        taken.push(keep.clone());
        out.push((keep, addr));
    }
    if !fixed.is_empty() {
        write_treedb_registry(base, &out)?;
    }
    Ok(fixed)
}

/// `storage.add`（treedb 档）：校验名字 + 试连列视图，然后追加。**登记**这台服务器，
/// 但放置集由启动时的 `--meta-store` 定死，新增行不会开始接收新视图（那是重启级改动）。
pub fn treedb_add(base: &std::path::Path, name: &str, addr: &str) -> Result<String, String> {
    let name = name.trim();
    if !valid_treedb_name(name) {
        return Err(format!(
            "instance name '{name}' must be 1-24 chars of [A-Za-z0-9_-]"
        ));
    }
    let mut insts = treedb_registry(base)?;
    if insts.iter().any(|(n, _)| n == name) {
        return Err(format!(
            "instance '{name}' already exists — edit it instead (storage.update)"
        ));
    }
    let views = probe_treedb_addr(addr)?;
    let addr = addr.trim().to_string();
    insts.push((name.to_string(), addr.clone()));
    write_treedb_registry(base, &insts)?;
    Ok(format!(
        "instance '{name}' registered at {addr} ({views} view(s) reported); placement targets come from --meta-store at start — this row is inventory until the server is restarted with it"
    ))
}

/// `storage.update`（treedb 档）：把一条名字指到新的 `host:port`。serving 集合里
/// 的地址由 `--meta-store` 在启动时定死，不能从网页端就地改（会让运行中的服务器与
/// 记录分叉）；那是一次重启级别的改动。renaming 走 add + 手工 + remove，不在此。
pub fn treedb_update(
    base: &std::path::Path,
    serving: &[String],
    name: &str,
    addr: &str,
) -> Result<String, String> {
    let mut insts = treedb_registry(base)?;
    let Some(idx) = insts.iter().position(|(n, _)| n == name.trim()) else {
        return Err(format!("instance '{name}' is not in the registry"));
    };
    if insts[idx].1 == addr.trim() {
        return Err(format!(
            "instance '{}' already uses this address — nothing to change",
            name.trim()
        ));
    }
    if serving.iter().any(|s| *s == insts[idx].1) {
        return Err(format!(
            "instance '{}' is an address this meta-server routes to (from --meta-store) — re-point it by restarting with a different --meta-store, not from the console",
            name.trim()
        ));
    }
    probe_treedb_addr(addr)?;
    insts[idx].1 = addr.trim().to_string();
    write_treedb_registry(base, &insts)?;
    Ok(format!(
        "instance '{}' now points at {}",
        name.trim(),
        addr.trim()
    ))
}

/// `storage.remove`（treedb 档）：跑守卫后删行。serving 集合内的记录删不掉；只要目标
/// 服务器还报有视图就删不掉（没有搬迁通道，删了就是把树孤立）；证据读不到也拒绝。
/// 空清单且非 serving 才允许遗忘，删后重读验证文件确已生效。
pub fn treedb_remove(
    base: &std::path::Path,
    serving: &[String],
    name: &str,
) -> Result<String, String> {
    let insts = treedb_registry(base)?;
    let name = name.trim();
    let Some((_, addr)) = insts.iter().find(|(n, _)| n == name) else {
        return Err(format!("instance '{name}' is not in the registry"));
    };
    let addr = addr.clone();
    if serving.contains(&addr) {
        return Err(format!(
            "instance '{name}' is an address this meta-server routes to (treedb at {addr}) — its trees are the ones served here, and grovefs ships no server-side treedb move; retire it by restarting with a different --meta-store"
        ));
    }
    // 证据缺失即拒绝：读不到清单 = 无法证明它是空的，那就不能遗忘它。
    let views = TreedbStore::list_views(&addr).map_err(|e| {
        format!("cannot read the view list of treedb at {addr} to guard the removal: {e}")
    })?;
    if !views.is_empty() {
        let shown: Vec<&str> = views.iter().take(20).map(String::as_str).collect();
        return Err(format!(
            "instance '{name}' (treedb at {addr}) still hosts {} ({}) — treedb relocation is not wired (no server-side move), so every view must be dropped on that server by hand before it can be forgotten; the guard REFUSES rather than strand a tree",
            crate::cli_style::plural(views.len(), "view", "views"),
            shown.join(", ")
        ));
    }
    let kept: Vec<(String, String)> = insts.into_iter().filter(|(n, _)| n != name).collect();
    write_treedb_registry(base, &kept)?;
    if treedb_registry(base)?.iter().any(|(n, _)| n == name) {
        return Err(format!(
            "'{name}' is still in the registry after the rewrite — {} did not persist",
            treedb_registry_path(base).display()
        ));
    }
    Ok(format!("instance '{name}' removed (it hosted no views)"))
}

/// `storage.preview`（treedb 档）：删除前的预览卡片——视图清单、数量、serving/control
/// 标志、canDelete 与拒绝理由，以及那条固定免责（控制面在本地 SQLite）。读不到清单
/// 与 PG 档同规则：报 blocked，而非给一张看着干净的预览。
pub fn treedb_preview(
    base: &std::path::Path,
    serving: &[String],
    name: &str,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let insts = treedb_registry(base)?;
    let Some((_, addr)) = insts.iter().find(|(n, _)| n == name.trim()) else {
        return Err(format!("instance '{name}' is not in the registry"));
    };
    let is_serving = serving.contains(addr);
    let note = "treedb is EXPERIMENTAL: control plane stays in local SQLite; new trees hash across the --meta-store address set; there is no server-side move yet";
    match TreedbStore::list_views(addr) {
        Ok(views) => {
            let block = if is_serving {
                "this address is in the set the meta-server routes to — its trees are served here, and treedb has no server-side move"
            } else if !views.is_empty() {
                "treedb relocation is not wired — drop these views on the server by hand first"
            } else {
                ""
            };
            Ok(json!({
                "backend": "treedb",
                "managed": true,
                "instance": name.trim(),
                "uri": format!("{SCHEME}{addr}"),
                "serving": is_serving,
                "control": false,
                "views": views,
                "viewCount": views.len(),
                "canDelete": !is_serving && views.is_empty(),
                "blockReason": block,
                "note": note,
            }))
        }
        Err(e) => Ok(json!({
            "backend": "treedb",
            "managed": true,
            "instance": name.trim(),
            "uri": format!("{SCHEME}{addr}"),
            "serving": is_serving,
            "control": false,
            "views": serde_json::Value::Null,
            "viewCount": serde_json::Value::Null,
            "canDelete": false,
            "blockReason": format!("cannot reach treedb at {addr} to verify it hosts no views: {e}"),
            "note": note,
        })),
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    fn dir(tag: &str) -> std::path::PathBuf {
        let d =
            std::env::temp_dir().join(format!("grovefs-treedb-reg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 收养把一个空目录变成含 serving 条目的清单，且**幂等**：地址已在册就不再写。
    #[test]
    fn adopt_seeds_the_serving_address_once() {
        let d = dir("adopt");
        assert!(treedb_registry(&d).unwrap().is_empty());
        assert!(adopt_treedb_spec(&d, "127.0.0.1:7777").unwrap());
        let insts = treedb_registry(&d).unwrap();
        assert_eq!(
            insts,
            vec![("primary".to_string(), "127.0.0.1:7777".to_string())]
        );
        // 再收养同一地址不写文件（不重复插行）。
        assert!(!adopt_treedb_spec(&d, "127.0.0.1:7777").unwrap());
        assert_eq!(treedb_registry(&d).unwrap().len(), 1);
        // 换一个地址收养 → 追加，serving 判定靠地址匹配而非位置；名字必须
        // 不冲突（注册表按名字寻址，重名等于把一台服务器藏起来）。
        assert!(adopt_treedb_spec(&d, "127.0.0.1:7778").unwrap());
        let insts = treedb_registry(&d).unwrap();
        assert_eq!(insts.len(), 2);
        assert_eq!(
            insts,
            vec![
                ("primary-2".to_string(), "127.0.0.1:7778".to_string()),
                ("primary".to_string(), "127.0.0.1:7777".to_string()),
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 历史遗留的重名书（旧版 adopt 把每个 serving 地址都写成 `primary`）在启动
    /// 时被自愈：第一条保留原名，后续加后缀，地址与行序不动，且幂等。
    #[test]
    fn repair_splits_duplicated_names() {
        let d = dir("dup");
        write_treedb_registry(
            &d,
            &[
                ("primary".to_string(), "127.0.0.1:7777".to_string()),
                ("primary".to_string(), "127.0.0.1:7778".to_string()),
                ("primary".to_string(), "127.0.0.1:7779".to_string()),
            ],
        )
        .unwrap();
        let fixed = treedb_repair_names(&d).unwrap();
        assert_eq!(
            fixed,
            vec![
                ("primary".to_string(), "primary-2".to_string()),
                ("primary".to_string(), "primary-3".to_string()),
            ]
        );
        assert_eq!(
            treedb_registry(&d).unwrap(),
            vec![
                ("primary".to_string(), "127.0.0.1:7777".to_string()),
                ("primary-2".to_string(), "127.0.0.1:7778".to_string()),
                ("primary-3".to_string(), "127.0.0.1:7779".to_string()),
            ]
        );
        // 名字已经唯一 → 再跑一次不写文件、不产生改名记录。
        assert!(treedb_repair_names(&d).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn registry_path_is_under_base() {
        let d = dir("path");
        assert_eq!(treedb_registry_path(&d), d.join(TREEDB_REGISTRY_FILE));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 名字校验：非法名不拨号即拒；重名拒。没有 treedb 服务器在听，所以合法名 +
    /// 新地址会卡在试连那一步——错误文案点名 `cannot reach`。
    #[test]
    fn add_validates_name_before_connecting() {
        let d = dir("add");
        adopt_treedb_spec(&d, "127.0.0.1:1").unwrap();
        let err = treedb_add(&d, "bad name!", "127.0.0.1:1").unwrap_err();
        assert!(err.contains("1-24 chars"), "{err}");
        let err = treedb_add(&d, "primary", "127.0.0.1:1").unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        let err = treedb_add(&d, "ok1", "not-an-addr").unwrap_err();
        assert!(err.contains("treedb address"), "{err}");
        // 合法名 + 无监听地址 → 试连失败，没写任何东西。
        let err = treedb_add(&d, "ok2", "127.0.0.1:1").unwrap_err();
        assert!(err.contains("cannot reach"), "{err}");
        assert_eq!(treedb_registry(&d).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// serving 条目的地址不能就地改；未知名字也拒。两条守卫都在拨号之前，离线可测。
    #[test]
    fn update_refuses_serving_and_unknown() {
        let d = dir("upd");
        adopt_treedb_spec(&d, "127.0.0.1:7777").unwrap();
        let serving = ["127.0.0.1:7777".to_string()];
        let err = treedb_update(&d, &serving, "primary", "127.0.0.1:9999").unwrap_err();
        assert!(err.contains("routes to"), "{err}");
        let err = treedb_update(&d, &serving, "ghost", "127.0.0.1:9999").unwrap_err();
        assert!(err.contains("not in the registry"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// serving 记录删不掉——守卫在拨号之前触发，离线可断言。
    #[test]
    fn remove_refuses_the_serving_instance() {
        let d = dir("rm");
        adopt_treedb_spec(&d, "127.0.0.1:7777").unwrap();
        let serving = ["127.0.0.1:7777".to_string()];
        let err = treedb_remove(&d, &serving, "primary").unwrap_err();
        assert!(err.contains("routes to"), "{err}");
        let err = treedb_remove(&d, &serving, "ghost").unwrap_err();
        assert!(err.contains("not in the registry"), "{err}");
        // 非 serving 但读不到清单 → 证据缺失拒绝，而不是放行（端口 1 无监听，
        // 与 `add_validates_name_before_connecting` 同一先例；adopt 插首位并按
        // 在册名字取名，所以第二条叫 `primary-2`）。
        adopt_treedb_spec(&d, "127.0.0.1:1").unwrap();
        let err = treedb_remove(&d, &serving, "primary-2").unwrap_err();
        assert!(err.contains("cannot read the view list"), "{err}");
        // 两条现在各自可寻址：`primary` 仍是那条 serving。
        let err = treedb_remove(&d, &serving, "primary").unwrap_err();
        assert!(err.contains("routes to"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 多实例路由集：逗号列表展开、去重、保序；坏项整串拒绝；兜底落点按名字
    /// 哈希确定且可重算（无账本持久化的前提就是这条确定性）。
    #[test]
    fn parse_addrs_and_plan_placement() {
        let a = parse_addrs("treedb://127.0.0.1:7777,10.0.0.2:7777").unwrap();
        assert_eq!(a, vec!["127.0.0.1:7777", "10.0.0.2:7777"]);
        // 去重 + 空白容忍。
        let b = parse_addrs("treedb:// 127.0.0.1:7777 ,127.0.0.1:7777,").unwrap();
        assert_eq!(b, vec!["127.0.0.1:7777"]);
        assert!(parse_addrs("treedb://127.0.0.1:7777,not-an-addr").is_err());
        // 单实例退化：所有名字都落唯一项，而且不去探测网络（这一条必须不花
        // 上一秒才能给 `view create` 用）。
        let one = parse_addrs("treedb://127.0.0.1:7777").unwrap();
        let p = plan_placement(&one, "anything");
        assert_eq!(
            (p.addr.as_str(), p.how),
            ("127.0.0.1:7777", "only instance")
        );
        assert_eq!(p.detail, None);
        // 兜底哈希的确定性与真正分散（负载选点本身的判据由
        // `pick_least_loaded_*` 三条单测覆盖，不靠网络）。
        let (mut hits0, mut hits1) = (0, 0);
        for i in 0..24 {
            let name = format!("view{i}");
            let h = hash_home(&a, &name);
            assert_eq!(h, hash_home(&a, &name));
            if h == a[0] {
                hits0 += 1;
            } else {
                hits1 += 1;
            }
        }
        assert!(
            hits0 > 0 && hits1 > 0,
            "placement must spread: {hits0}/{hits1}"
        );
    }

    fn load(addr: &str, trees: usize, nodes: u64, writes: u64) -> InstanceLoad {
        InstanceLoad {
            addr: addr.to_string(),
            reachable: true,
            replica: false,
            nodes,
            writes_total: writes,
            names: (0..trees).map(|i| format!("{addr}-{i}")).collect(),
        }
    }

    /// 主判据是树数：树数少的一方胜出，即使它节点更多。
    #[test]
    fn pick_least_loaded_prefers_fewest_trees() {
        let loads = vec![load("a", 3, 10, 10), load("b", 1, 400, 400)];
        assert_eq!(pick_least_loaded(&loads), Some(1));
        // 树数相同时比节点：一台一棵百万文件的树不应该被认为是空实例。
        let loads = vec![load("a", 2, 1_000_000, 5), load("b", 2, 20, 9)];
        assert_eq!(pick_least_loaded(&loads), Some(1));
        // 树、节点都相同时才比累计写 op。
        let loads = vec![load("a", 2, 20, 900), load("b", 2, 20, 3)];
        assert_eq!(pick_least_loaded(&loads), Some(1));
    }

    /// 副本与不可达的实例不是候选项 —— 它们不是「较忙」，而是根本不能接受新的
    /// 可写树。一台只读副本看起来永远最闲（它自己的 writes_total 不涨），所以
    /// 这条排除是判据能成立的前提而不是锦上添花。
    #[test]
    fn pick_least_loaded_excludes_replicas_and_dead_engines() {
        let mut replica = load("r", 0, 0, 0);
        replica.replica = true;
        let mut down = load("d", 0, 0, 0);
        down.reachable = false;
        let loads = vec![replica, down, load("w", 7, 7000, 7000)];
        assert_eq!(pick_least_loaded(&loads), Some(2));
        // 全不候选 = 没有地方可放，交回调用方走兜底（不赌一台写不进的引擎）。
        assert_eq!(pick_least_loaded(&loads[..2]), None);
        assert_eq!(pick_least_loaded(&[]), None);
    }

    /// 平局取 serve set 里靠前的一台：同一份账算两次必须得同一个落点（否则
    /// 「预览落点和真正落点」会打架）。
    #[test]
    fn pick_least_loaded_breaks_ties_by_serve_order() {
        let loads = vec![load("x", 2, 20, 20), load("y", 2, 20, 20)];
        assert_eq!(pick_least_loaded(&loads), Some(0));
        let flipped = vec![loads[1].clone(), loads[0].clone()];
        assert_eq!(pick_least_loaded(&flipped), Some(0));
    }

    /// 故障隔离降级：一台读不到不连坐其余实例。两台端口皆无监听（1、2），
    /// 没有任何可达实例报告持有 → 不能当成「不存在」（否则 `store_for` 会在幸存
    /// 实例上把一棵本已存在的树当新的重建），而是 Err 指名不可读的那几台。
    #[test]
    fn find_tree_home_refuses_when_nothing_is_reachable() {
        let addrs = vec!["127.0.0.1:1".to_string(), "127.0.0.1:2".to_string()];
        let err = find_tree_home(&addrs, "anything").unwrap_err();
        assert!(err.contains("not on any reachable"), "{err}");
        assert!(err.contains("could not be read"), "{err}");
    }
}

/// [`walk_pages`] 的游标纪律。这里不需要真引擎：丢行这件事止于「引擎答了
/// 一行零属性」，而 `page()` 把它过滤成什么形状、引擎给的 `next` 怎么用，都是
/// 本层的算术。真引擎那一腿（无丢行的常规形状）在 `tests/import_treedb.rs`。
#[cfg(test)]
mod readdir_cursor_tests {
    use super::{walk_pages, NodeInfo, NodeKind};

    fn ni(id: i64) -> NodeInfo {
        NodeInfo {
            id,
            parent_id: 1,
            name: format!("n{id}"),
            kind: NodeKind::Regular,
            data_ref: None,
            link_target: None,
            mode: 0o644,
            uid: 0,
            gid: 0,
            mtime: 0,
            atime: 0,
            ctime: 0,
            nlink: 1,
            size: 0,
        }
    }

    /// 走通就交条目。不走 `.expect()`：`Fail` 没有 `Debug`，报错只能取它的
    /// `msg` 字段（那也正是运维要看的那串字）。
    fn ok(r: Result<Vec<NodeInfo>, super::Fail>) -> Vec<NodeInfo> {
        match r {
            Ok(v) => v,
            Err(f) => panic!("the walk must not fail: {}", f.msg),
        }
    }

    /// 一整页都被丢光不等于目录到底：旧实现拿 `got.is_empty()` 收尾，于是这一页
    /// 之后的名字一个都不剩——而且 `readdir` 少条目连一次报错的机会都没有。
    #[test]
    fn a_page_whose_rows_all_vanish_does_not_end_the_listing() {
        let mut seen = Vec::new();
        let mut pages = vec![(vec![], 1000u64, false), (vec![ni(7), ni(8)], 1002, true)].into_iter();
        let got = ok(walk_pages(0, usize::MAX, 1000, |off, lim| {
            seen.push((off, lim));
            let (v, next, end) = pages.next().expect("the walk outran the scripted pages");
            Ok((v, next, end))
        }));
        assert_eq!(
            got.iter().map(|n| n.id).collect::<Vec<_>>(),
            vec![7, 8],
            "空页后面的条目必须照样交回来"
        );
        // 第二次从引擎给的 1000 起，而不是从 0 重扫。
        assert_eq!(seen, vec![(0, 1000), (1000, 1000)]);
    }

    /// 每页 3 行、交回 2 条（丢 1 行）。游标必须落在 0/3/6/9：旧算法
    /// `off += got.len()` 会得到 0/2/4/6，后两页把已经消费过的行重读一遍，
    /// 顶层就是目录里出现重名。
    #[test]
    fn the_cursor_advances_by_rows_consumed_not_entries_delivered() {
        let mut left = 4u64;
        let mut seen = Vec::new();
        let got = ok(walk_pages(0, usize::MAX, 3, |off, lim| {
            assert_eq!(lim, 3, "预算宽松时按整页去问");
            seen.push(off);
            if left == 0 {
                return Ok((vec![], off, true));
            }
            left -= 1;
            let a = off as i64;
            // 交回本页的第 1、3 行，丢掉中间那条（`nlink == 0` 那一档）。
            Ok((vec![ni(a), ni(a + 2)], off + 3, left == 0))
        }));
        assert_eq!(seen, vec![0, 3, 6, 9], "游标只能按引擎消费的行数前进");
        assert_eq!(got.len(), 8, "4 页 × 每页交回 2 条");
        let ids: Vec<i64> = got.iter().map(|n| n.id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "条目不能重复: {ids:?}");
    }

    /// 没到底却又不肯前进的游标是协议违约：报错（调用方记一条日志）比原地
    /// 打转或默默截断都好。
    #[test]
    fn a_cursor_that_refuses_to_advance_is_an_error_not_a_hang() {
        let r = walk_pages(0, usize::MAX, 1000, |off, _lim| {
            Ok((vec![ni(off as i64)], off, false))
        });
        let msg = match r {
            Ok(v) => panic!("游标不前进却成功了: {} 条", v.len()),
            Err(f) => f.msg,
        };
        assert!(msg.contains("did not advance"), "{msg}");
    }

    /// `want` 是硬预算：既不超额取回（fs_impl 靠「短页 = 到底」判目录穷尽，多
    /// 交一条就会让下一轮从一个错位的游标重新开始），也不超额预分配。
    #[test]
    fn the_budget_caps_both_the_fetch_size_and_the_walk() {
        let mut seen = Vec::new();
        let got = ok(walk_pages(0, 5, 1000, |off, lim| {
            seen.push((off, lim));
            let v: Vec<NodeInfo> = (0..lim as i64).map(|k| ni(off as i64 + k)).collect();
            Ok((v, off + lim as u64, false))
        }));
        assert_eq!(got.len(), 5);
        assert_eq!(seen, vec![(0, 5)], "一页就够预算时不该多跑一趟 RPC");
    }
}
