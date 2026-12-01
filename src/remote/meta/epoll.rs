//! meta-server 挂载面 / 治理面的 **epoll 事件循环**，替代「一连接一线程」。
//!
//! 形状照 treedb 仓 `src/net/server.rs` 的单线程事件循环（`epoll_create` / `epoll_set`
//! / `epoll_mod` / 轮末统一写出 / 读侧背压摘 `EPOLLIN`），因为要解决的是同一件事：绝大
//! 多数 socket 在绝大多数时间里没有任何事可做，而线程模型让每一个「没事可做」都占一条
//! OS 线程 + 8 MiB 栈。挂载数一上去，付的是虚存、调度与 `threads-max`，不是吞吐。
//!
//! 有一处**必须与 treedb 不同**，不能照搬：本层的请求处理本身就是阻塞的——引擎往返
//! （treedb round-trip / SQLite / PG）、`--witness` 的仲裁器同步投票、`--sync-repl` 的推
//! 备库，都可能是几十毫秒到秒级的阻塞调用。treedb 敢把 op 摊在事件循环里，是因为它唯一
//! 的阻塞（fsync）交给了独立的 committer 线程；这里没有那样干净的分界。后两类 HA 阻塞
//! 已收敛成有界预算（仲裁扇出提前收口 + 单飞、推送槽与 connect 各有上限，超限即降级），
//! 所以「worker 可以下场阻塞」才是个成立的假设——预算与残差见
//! `docs/adr/0005-write-path-blocking-budget.md`。引擎往返那一类仍靠下面的背压兜。所以形状是：
//!
//! ```text
//!   循环线程（LOOPS 条，各自一个 epoll）
//!     └─ 独占 socket：accept / read / 帧切分 / 写队列 flush / 连接生命周期 / 超时
//!          攒出一个完整请求帧 ──► 有界 worker 通道（GROVEFS_META_WORKERS 条，默认 8）
//!                                   └─ 只做后端调用，应答帧塞回该连接的写队列
//! ```
//!
//! 三条不变量，也是这套改造的全部意义：
//!
//! 1. **循环线程从不下场处理请求**，只做 `read`/`write`/`epoll_*`。它对 [`Inner`] 的加锁
//!    只覆盖内存操作（入队 / 出队 / 拷贝一帧），任何系统调用都不在锁内发生——否则一个
//!    慢后端调用就能把整条循环上的所有连接钉住，那比原模型更糟。
//! 2. **worker 从不碰 socket**：入参是切好的 `(op, body)`，出参是帧字节，连接只经
//!    [`Handle`] 的队列访问。`sock`/`buf` 两个字段住在 [`Conn`] 本体而不是 `Inner` 里，
//!    所以这条是类型层面的事实，不靠自觉。于是 worker 数 = 同时在飞的后端调用数，与连接
//!    数无关。
//! 3. **一条连接同时最多一个在飞请求**：协议每连接严格 FIFO、没有 request id
//!    （`remote/proto.rs` 的契约），`busy` 未清时新帧只排队。今天一连接一线程本来就是串行
//!    的，这里只是把既有约束写进类型。
//!
//! 收益落在**空闲**上：挂上不写的挂载、还没到点的续租、订阅连接、半开的对端，从「一条线
//! 程」变成「一份缓冲区」。订阅路径尤其值——原来为了等一次 `read` 返回 EOF 而永久挂着线
//! 程（`server_ext.rs` 的 `serve_subscriber`），现在读端就是 epoll 本身。
//!
//! 只在 Linux + `native` 编译：`libc` 是 optional 依赖，remote-only / Windows 客户端构建
//! 绝不能碰到本模块（仓内 platform.rs 分层的既有约束）。非 Linux、或显式
//! `GROVEFS_META_THREADS=1` 时，走 `server_ext` 里保留的原线程路径。
//!
//! 每个端口（挂载面、治理面）各起一组：`spawn` 一次 = LOOPS 条循环 + 一档 worker 池。
//! 两面本来就是不同的信任边界（firewall 可分），共用循环只会让治理面的慢调用去拖累
//! 挂载面。测试里一个进程会起多个 meta-server，所以池是 `spawn` 的局部物，不是全局量。

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::io::{self, IoSlice, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::io::{AsRawFd, FromRawFd, IntoRawFd, RawFd};
use std::panic;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::server_ext::{
    accept_window, claim_reserve, note_fd_refusal, refill_reserve, rst, MetaRuntime,
};

/// 每轮 `epoll_wait` 最多取回的事件数（treedb 同值）。
const MAX_EVENTS: usize = 1024;
/// `epoll_wait` 超时（毫秒）。到点只做收尾（超时裁决 + 脏队列排空）。worker 产出应答另有
/// wake eventfd 即时叫醒，所以这个值只决定收尾粒度，不决定延迟。
const TICK: i32 = 200;
/// 单循环每轮最多 accept 的条数：backlog 里可能一次来很多，但不能让 accept 饿死已有连接
/// 的读写。
const ACCEPT_BURST: usize = 64;
/// 帧体上限。协议层的 `proto::MAX_FRAME`（256 MiB）管「别把服务器撑爆」，这里的 8 MiB 管
/// 另一头：挂载面的请求帧都很小（最大的是批量属性与目录页），一个永远攒不齐的大帧头不该
/// 把缓冲区养到 256 MiB。数据面不在本循环里。
const READ_CAP: usize = 8 << 20;
/// 读缓冲高水位：到了就先摘 `EPOLLIN`（帧多半没攒齐），下一轮再看。
const READ_HOLD: usize = 6 << 20;
/// 单连接写队列上限（帧数 / 字节数），任一越界即断连。今天的等价物是
/// `BROADCAST_SEND_TIMEOUT`：发送阻塞 2s 后 broadcast 把这个订阅者摘掉。语义保持不变（推
/// 的是失效事件，客户端本来就会靠属性 TTL 收敛），只是从「拖慢写线程 2 秒」变成「不拖累
/// 任何人，直接摘」。
const OUT_FRAMES: usize = 512;
const OUT_BYTES: usize = 16 << 20;
/// 单连接待派发队列上限。线程模型下这个背压是 TCP 窗口自带的（没读走的字节留在内核
/// 里），换成先切帧再排队就必须显式给一个，否则一个发疯的客户端可以把服务端的内存吃掉。
/// 实际不会靠近这个数：每连接一问一答，客户端不在同一个 socket 上管线发送
/// （`remote/proto.rs` 的契约），越限只可能是协议滥用。
const IN_FRAMES: usize = 512;
/// 攒不齐一整帧的容忍时间。今天的阻塞 `read` 对半截帧没有上限——收到帧头第一个字节之后
/// 那条线程可以挂到天荒地老，keepalive 也管不了「慢速发送」。这里补一个显式截止；凑齐一
/// 帧就刷新，正常客户端不受影响。
const PARTIAL_DEADLINE: Duration = Duration::from_secs(60);
/// 治理面 pinned 会话的空洞上限，与既有 `GOV_PINNED_IDLE` 同值：那条路径今天就靠 socket
/// 读超时实现，这里把它搬进循环执行，不改语义。工作连接与订阅连接**故意不裁空闲**——它们
/// 的半开回收走 keepalive（2026-11-17 固化的既有语义）。
const GOV_IDLE: Duration = Duration::from_secs(300);
/// worker 数默认值 = 同时在飞的后端调用上限。8 与一挂载 fuser `--threads` 默认 4 同量级，
/// 几十倍挂载下仍然够，且远低于任何后端的并发承受线。`GROVEFS_META_WORKERS` 覆盖。
const DEFAULT_WORKERS: usize = 8;
/// 每端口的事件循环条数。>1 才吃得满多核的 accept 与读写；连接归属由 accept 落点决定，
/// 循环之间不需要协调。对外可见只为让 `serve_runtime` 启动时能报出真实形状。
pub const LOOPS: usize = 2;
/// 派发队列满时的等待上限。宁可一次请求失败让客户端的池重拨，也不要无界排队把延迟拖到
/// 不可控——与 treedb `--max-conn` 满员即「接受后立刻关掉」同一取舍。
const DISPATCH_WAIT: Duration = Duration::from_millis(50);
/// 单次 `read` 的搬运块大小。
const READ_CHUNK: usize = 32 * 1024;

// ---------------------------------------------------------------------------
// epoll 原语
// ---------------------------------------------------------------------------

fn last_os() -> io::Error {
    io::Error::last_os_error()
}

fn epoll_create() -> io::Result<RawFd> {
    let ep = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
    if ep < 0 {
        return Err(last_os());
    }
    Ok(ep)
}

/// 首次注册。ADD 撞 EEXIST 退化成 MOD：一条 fd 的「第一次挂」与「已经挂着」都可能走到这
/// 里，判别的代价比多一次 `epoll_ctl` 高。
fn epoll_set(ep: RawFd, fd: RawFd, want_write: bool) -> io::Result<()> {
    let mut ev = unsafe { std::mem::zeroed::<libc::epoll_event>() };
    ev.events = libc::EPOLLIN as u32 | if want_write { libc::EPOLLOUT as u32 } else { 0 };
    // `epoll_event.data` is a union; libc flattens it to a `u64` field that covers the
    // `fd` member (an fd never exceeds `i32`).
    ev.u64 = fd as u64;
    if unsafe { libc::epoll_ctl(ep, libc::EPOLL_CTL_ADD, fd, &mut ev) } < 0
        && unsafe { libc::epoll_ctl(ep, libc::EPOLL_CTL_MOD, fd, &mut ev) } < 0
    {
        return Err(last_os());
    }
    Ok(())
}

/// 纯 MOD（fd 必须已注册）。与 `epoll_set` 的差别就是不拿 ADD 去撞 EEXIST。
/// `want_read = false` 只出现在读侧背压：epoll 是**电平触发**的，缓冲到水位时我们主动不
/// 读，若不把 `EPOLLIN` 摘掉，`epoll_wait` 每轮都会立刻把同一个 fd 报回来空转。
fn epoll_mod(ep: RawFd, fd: RawFd, want_write: bool, want_read: bool) -> io::Result<()> {
    let mut ev = unsafe { std::mem::zeroed::<libc::epoll_event>() };
    ev.events = if want_read { libc::EPOLLIN as u32 } else { 0 }
        | if want_write { libc::EPOLLOUT as u32 } else { 0 };
    ev.u64 = fd as u64;
    if unsafe { libc::epoll_ctl(ep, libc::EPOLL_CTL_MOD, fd, &mut ev) } < 0 {
        return Err(last_os());
    }
    Ok(())
}

fn ev_wake() -> io::Result<RawFd> {
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 {
        return Err(last_os());
    }
    Ok(fd)
}

fn drain_eventfd(fd: RawFd) {
    let mut buf = [0u8; 8];
    let _ = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
}

fn poke_eventfd(fd: RawFd) {
    let one: [u8; 8] = 1u64.to_le_bytes();
    let _ = unsafe { libc::write(fd, one.as_ptr() as *const libc::c_void, one.len()) };
}

// ---------------------------------------------------------------------------
// 连接
// ---------------------------------------------------------------------------

/// 连接扮演哪种角色。首帧判角色，与今天 `handle_meta_conn` 的写法一致；治理端口的首帧
/// 必须是 `OP_CONTROL`，所以 `from_gov` 在 accept 落点就定了。
///
/// 与 `server_ext::Role`（Primary / Standby，HA 角色）无关，故特意叫 `ConnRole`。
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum ConnRole {
    /// 还没看过首帧。
    Handshake,
    /// 挂载面工作连接（`M_OPEN` 之后的元数据请求）。
    Work,
    /// 订阅者：只出不进，帧由别的线程塞进写队列。
    Push,
    /// 对端复制 / 心跳控制连接。
    Peer,
    /// 治理面。
    Gov,
}

/// worker 可见的连接状态。循环也读它，但只在内存操作的极短临界区里（不变量 1）。
struct Inner {
    /// 已切好、待派发的完整请求帧。协议一问一答，长度实践上不是 0 就是 1。
    q: VecDeque<(u8, Vec<u8>)>,
    /// 待写出的完整应答 / 事件帧。
    out: VecDeque<Vec<u8>>,
    role: ConnRole,
    /// 有一个请求正在 worker 手上。
    busy: bool,
    /// 步骤函数判死：写队列排空后收尾。应答不能因为「处理完要关」被丢在队列里，所以
    /// 不是立刻摘除，而是先写干净（见 [`EventLoop::retire`]）。
    dying: bool,
    /// 订阅登记（id + 注册的桶名），连接结束时据此摘 `subs`。
    sub: Option<(u64, Vec<String>)>,
    /// 这条连接的会话（`MetaSession` / `GovSession`）。类型对本模块未知，故擦除；不变量
    /// 3 保证同一时刻只有一个 worker 取得走它，所以「取出—处理—放回」不需要额外同步。
    sess: Option<Box<dyn Any + Send>>,
    /// 最近一次收到完整帧的时刻，治理面据此执行 [`GOV_IDLE`]。
    last_frame: Instant,
    /// `buf` 里有半截帧时的截止时刻。
    partial: Option<Instant>,
    /// epoll 掩码里当前真的挂着 `EPOLLOUT` / 摘掉了 `EPOLLIN` 吗。与目标态一致时一次
    /// `epoll_ctl` 都不付——小应答恰恰几乎永远本轮就写完。
    masked_write: bool,
    held_read: bool,
}

/// 一条连接。`sock` 与 `buf` 只属于它所在的循环线程（不变量 1），故放在 `Conn` 而不是
/// `Inner`：worker 拿不到它们。
///
/// 生命周期由 `Arc` 决定：循环摘掉两份引用后，若还有 worker 持着句柄，fd 会晚一点才关；
/// 那时全局表里已查不到这条连接，worker 的写出被静默丢弃——正是想要的结果（客户端已走）。
pub struct Conn {
    sock: TcpStream,
    fd: RawFd,
    /// 本连接唯一 id。fd 号会被复用，跨「摘除—重连」窗口的迟到写出必须靠它挡住。
    id: u64,
    inner: Mutex<Inner>,
    /// 已收到、尚未凑成整帧的字节。仅循环线程读写（故在 `Conn` 不在 `Inner`），但连接本体
    /// 是 `Arc`，所以下内部可变。加锁顺序永远 `buf` 先、`inner` 后，以免与 `sync_interest`
    /// 互相反方向拿锁。
    buf: Mutex<Vec<u8>>,
}

/// 全局连接表 + 每循环的脏队列与 wake fd。循环与 worker 唯一的交汇点就在这里，
/// 且每次持锁都只是哈希查找与队列进出。
///
/// 脏队列**按循环分开**：一条连接只由 accept 它的那个循环写 socket，若共用一个队列，
/// 别的循环会把不属于自己的 fd 从队列里取走并丢弃，那条连接就再也等不到 EPOLLOUT。
struct Shared {
    conns: Mutex<HashMap<RawFd, (u64, Arc<Conn>)>>,
    dirty: Vec<Mutex<Vec<RawFd>>>,
    wakes: Vec<RawFd>,
    next_id: AtomicU64,
    pool: Pool,
}

impl Shared {
    fn find(&self, fd: RawFd, id: u64) -> Option<Arc<Conn>> {
        locked(&self.conns)
            .get(&fd)
            .filter(|(cid, _)| *cid == id)
            .map(|(_, c)| c.clone())
    }

    /// worker 的「这条连接有东西要写」：入它所属循环的脏队列 + 叫醒那条循环。
    fn mark_dirty(&self, fd: RawFd, loop_id: usize) {
        locked(&self.dirty[loop_id]).push(fd);
        poke_eventfd(self.wakes[loop_id]);
    }
}

/// worker 手里的连接句柄：能读请求、能写应答、能改角色，碰不到 socket。
#[derive(Clone)]
pub struct Handle {
    shared: Arc<Shared>,
    fd: RawFd,
    id: u64,
    loop_id: usize,
    from_gov: bool,
}

impl Handle {
    fn conn(&self) -> Option<Arc<Conn>> {
        self.shared.find(self.fd, self.id)
    }

    /// 这条连接来自哪个端口（治理面的首帧必须是 `OP_CONTROL`）。判据是循环的属性
    /// 而非连接的属性——一条循环只听一个端口，所以 accept 落点即答案，不必查表。
    pub fn gov_plane(&self) -> bool {
        self.from_gov
    }

    pub fn role(&self) -> Option<ConnRole> {
        self.conn().map(|c| locked(&c.inner).role)
    }

    pub fn set_role(&self, r: ConnRole) {
        if let Some(c) = self.conn() {
            locked(&c.inner).role = r;
        }
    }

    /// 取出会话（连接已摘、或类型不对时 `None`）。锁在返回前就放掉，所以下一步的
    /// `sink()` 重新加锁不会自死锁。
    pub fn take_session<T: Any + Send>(&self) -> Option<T> {
        let c = self.conn()?;
        let mut g = locked(&c.inner);
        g.sess
            .take()
            .and_then(|b| b.downcast::<T>().ok())
            .map(|b| *b)
    }

    pub fn put_session<T: Any + Send>(&self, v: T) {
        if let Some(c) = self.conn() {
            locked(&c.inner).sess = Some(Box::new(v));
        }
    }

    /// 订阅登记完成后记下 (id, buckets)：角色切成只出不进，连接被摘时据此清 `subs`。
    pub fn note_sub(&self, id: u64, buckets: Vec<String>) {
        if let Some(c) = self.conn() {
            let mut g = locked(&c.inner);
            g.sub = Some((id, buckets));
            g.role = ConnRole::Push;
        }
    }

    /// 追加一帧应答/事件。`false` = 连接已摘，或写队列越限（客户端不再收）——调用方应当
    /// 就此收手，与今天 broadcast 摘掉不收敛的订阅者同语义。
    pub fn push(&self, frame: Vec<u8>) -> bool {
        let Some(c) = self.conn() else { return false };
        let ok = {
            let mut g = locked(&c.inner);
            let bytes: usize = g.out.iter().map(|f| f.len()).sum();
            if g.out.len() >= OUT_FRAMES || bytes > OUT_BYTES {
                false
            } else {
                g.out.push_back(frame);
                true
            }
        };
        if ok {
            self.shared.mark_dirty(self.fd, self.loop_id);
        } else {
            self.kill();
        }
        ok
    }

    /// 步骤函数判死：先把已排好的应答写完，再由循环收尾。
    pub fn kill(&self) {
        let Some(c) = self.conn() else { return };
        locked(&c.inner).dying = true;
        self.shared.mark_dirty(self.fd, self.loop_id);
    }

    pub fn is_dying(&self) -> bool {
        self.conn().is_none_or(|c| locked(&c.inner).dying)
    }

    /// 一次应答的暂存出口。写出的字节在 [`FrameSink::finish`] 之前不落队列，于是「一帧」
    /// 的边界由编码函数决定，而不是由 socket 的短写决定——非阻塞 socket 上把一帧劈成两半
    /// 是不可接受的（协议没有分帧边界之外的续传概念）。
    pub fn sink(&self) -> FrameSink<'_> {
        FrameSink {
            h: self,
            buf: Vec::new(),
        }
    }

    /// 取这条连接的下一帧；没有就交还派发权（清 `busy`）。取帧与清位在同一把锁里完成，
    /// 所以「队列非空但没人处理」的窗口不存在（循环的派发走的是同一把锁）。
    fn next_frame(&self) -> Option<(u8, Vec<u8>)> {
        let c = self.conn()?;
        let mut g = locked(&c.inner);
        if g.dying {
            g.q.clear();
            g.busy = false;
            return None;
        }
        let next = g.q.pop_front();
        if next.is_none() {
            g.busy = false;
        }
        next
    }
}

/// [`Handle::sink`]：一次应答的暂存区，`io::Write` 的形状让 `server_ext` 里
/// `proto::send_response(&mut w, ..)` 的既有写法不必改一个字。
pub struct FrameSink<'a> {
    h: &'a Handle,
    buf: Vec<u8>,
}

impl Write for FrameSink<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(b);
        Ok(b.len())
    }
    /// 必须自己实现：`io::Write` 的默认 `write_vectored` 只消费第一个非空 slice，而
    /// `proto::send_framed` 正是拿 `write_vectored` 循环推进的——不覆盖它，帧头会被
    /// 反复追加、负载永远进不来（一个静默的协议损坏）。
    fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        let n = bufs.iter().map(|b| b.len()).sum();
        for b in bufs {
            self.buf.extend_from_slice(b);
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl FrameSink<'_> {
    /// 把攒到的字节作为一个写队列项入队；之后由循环负责写 socket。一帧、两帧合一都不影
    /// 响正确性——线上是自描述的分帧，客户端按头切。
    pub fn finish(&mut self) -> io::Result<()> {
        let frame = std::mem::take(&mut self.buf);
        if frame.is_empty() {
            return Ok(());
        }
        if self.h.push(frame) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "meta epoll: connection gone or write queue full",
            ))
        }
    }
}

/// 步骤函数：处理一帧，产出应答，可能更新角色。签名里没有 socket。
/// `Err`/`Ok(())` 之后的收尾由 `Handle::kill` 显式表达——步骤函数想断连就 `kill`，
/// 想继续就返回 `Ok(())`；返回 `Err` 视同 `kill`（与今天 `handle_meta_conn` 用错误
/// 结束一条连接一致）。
pub type Step = Arc<dyn Fn(&Arc<MetaRuntime>, &Handle, u8, &[u8]) -> io::Result<()> + Send + Sync>;

// ---------------------------------------------------------------------------
// worker 池
// ---------------------------------------------------------------------------

struct Job {
    h: Handle,
    op: u8,
    body: Vec<u8>,
}

/// 一档 worker。`spawn`  each 端口一份，所以测试里多个 meta-server 不会共用一条通道、
/// 更不会拿到别人的 `Arc<MetaRuntime>`。
struct Pool {
    tx: Vec<mpsc::SyncSender<Job>>,
    rr: AtomicU64,
}

pub fn worker_count() -> usize {
    std::env::var("GROVEFS_META_WORKERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| (1..=1024).contains(n))
        .unwrap_or(DEFAULT_WORKERS)
}

/// 被这一层接住的帧派发 panic 数。故意是**进程级**而不是 per-runtime：它回答的问题是
/// 「这个进程的 worker 池有没有在吞 panic」，而 worker 池本来就是每端口一份、随实例生灭
/// 的进程资源；同一进程里跑两台 meta-server（测试的常态）时，一条平面上的 panic 与另一
/// 条平面上的 panic 对运维是同一个信号——「这台机器上有 handler 在炸」。
/// 随进程归零，与 `SweepStats` 同理：它数的是本进程接住过几次。
static FRAME_PANICS: AtomicU64 = AtomicU64::new(0);

/// `store.info` 的 `framePanics`：本进程的帧派发隔离层接住过多少次 panic。零之外的每个
/// 增量都对应 stderr 上一行点名单条连接的诊断，所以这一枚数与日志能相互印证。
pub fn frame_panics() -> u64 {
    FRAME_PANICS.load(Ordering::Relaxed)
}

/// panic 载荷 → 一行可 grep 的文本。`&str`/`String` 覆盖了 `panic!("…")` 与
/// `unwrap`/`expect` 两类绝大多数来源；其余形状只可能是 `panic_any`，那就明说「读不出内容」
/// 而不是假装能报出类型名（把「读不出」写成「没有内容」会让那行诊断变成噪音）。
fn panic_text(p: &(dyn Any + Send)) -> String {
    // 折叠所有空白：一个 `panic!("…\n…")` 变成两行就会破坏上面那条单行纪律，而换行本身
    // 不含信息。
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(s) = p.downcast_ref::<&'static str>() {
        flat(s)
    } else if let Some(s) = p.downcast_ref::<String>() {
        flat(s)
    } else {
        "<panic payload: neither &str nor String>".to_string()
    }
}

/// 取一把本模块的 `Mutex`，**带毒也照取**。
///
/// 这不是图省事：[`guarded`] 把 unwind 挡住之后，剩下的唯一传染路径就是「panic 在持锁期间
/// 发生 → 锁带毒 → 别的连接取同一把锁时跟着 panic」。要连接级隔离就得把这条路也堵掉。
///
/// 为什么在本文件里安全：每一把锁保护的都只是容器与位标（`Shared::conns` 是一张
/// `HashMap<fd, (id, Arc<Conn>)>`、`Conn::inner`/`Conn::buf` 是队列加几个布尔/时刻、
/// `dirty` 是 `Vec<RawFd>`），所有临界区都是一次 O(1) 的进出或一次赋值，没有跨语句的不变
/// 量需要「中途失败就不算完成」来保护。换句话说：半程状态在这里的定义就是「某个字节多/少
/// 一条队列项」，而那种状态在并发下本来就合法（另一条线程随时可能刚 push 完）。真需要
/// 原子多步的地方（引擎往返、放置行改写）不在这层，它们返回 `io::Result` 并自己回滚。
fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 一帧派发的隔离层。`false` = 这条连接该收手（步骤函数返回 `Err`，或它 panic 了），
/// 与 [`Pool::serve`] 原有的「`Err` 视同 `kill`」同一语义；`true` = 可以继续取下一帧。
///
/// 为什么必须有这层：worker 线程一死，它那条 `mpsc::SyncSender` 通道里排着的请求再没人
/// 取，那条循环上的连接会一直等一个不会再来的应答（现象是「部分挂载永久挂起」而不是
/// 「服务报错」）；更要紧的是本文件的锁全是 `std::sync::Mutex`，panic 若在持锁期间发生，
/// 锁带着毒留下，之后**别的连接**取同一把锁也 panic ——一次连接级故障就此放大成整平面故障。
/// 所以两半都要：这里挡住 unwind 让 worker 活着，[`locked`] 让毒化不再传染。
fn guarded<F>(h: &Handle, op: u8, f: F) -> bool
where
    F: FnOnce() -> io::Result<()>,
{
    match panic::catch_unwind(panic::AssertUnwindSafe(f)) {
        Ok(Ok(())) => true,
        // 编码失败/后端抛错：不再读这条连接的后续帧，让循环收尾。
        Ok(Err(_)) => false,
        Err(payload) => {
            let n = FRAME_PANICS.fetch_add(1, Ordering::Relaxed) + 1;
            // 一行、点名 op 与连接，且带累计序号：多行诊断会照抄进日志与文档示例
            // （`ADR §7` 的单行形状约束），而「第几次」让两次独立故障在同一份日志里
            // 仍可分辨。panic 内容原样跟在后面 —— 吞掉它才是真的查不下去。
            eprintln!(
                "meta epoll: frame op={op} on fd {} panicked, connection dropped (caught #{n}): {}",
                h.fd,
                panic_text(payload.as_ref())
            );
            false
        }
    }
}

/// 被循环线程自己那一层接住的 panic 数。进程级，与 [`FRAME_PANICS`] 同理：它回答的是
/// 「这个进程的挂载循环有没有在吞 panic」。计数点只有 [`note_loop_panic`] 一处，所以一行
/// 诊断恰好是一次递增（`ADR-0010` 立的记账纪律）。
///
/// 与 `FRAME_PANICS` 分开的理由和 `fdRefusals`/`spawnRefusals` 分开一样：两种 panic 的
/// 损伤面不同——帧 panic 只该掉一条连接，循环 panic 本来会带走那一格上**所有**连接。
/// 合成一枚数就没法从 `store.info` 分辨是哪一层在炸。
static LOOP_PANICS: AtomicU64 = AtomicU64::new(0);

/// `store.info` 的 `loopPanics`：本进程的循环线程隔离层接住过多少次 panic。
pub fn loop_panics() -> u64 {
    LOOP_PANICS.load(Ordering::Relaxed)
}

/// 循环侧的一行诊断 + 一次递增。`action` 说的是**这层真做掉了什么**：恢复得动的写
/// `connection dropped`，只能放弃这一轮的写 `round abandoned`——把没做的修状态写成做了，
/// 比不接住 panic 更难查。`fd` 在整轮步骤（`sweep`）里没有归属，那时省略这段。
///
/// 载荷收的是 `catch_unwind` 那个 `Box` 本身而不是它的引用：`&(dyn Any + Send)` 可以由
/// 「指向 Box 外层」的引用满足，那时两个 `downcast_ref` 全部失效，诊断就退化成「读不出
/// 内容」（本轮实跑就是这个形状，见 `panic_payloads_reach_the_log_as_one_line` 补的那一条）。
///
/// 单行形状沿用 [`panic_text`]：换行的 panic 载荷会把这一行变成两行，而日志与文档示例
/// 都按一行抄。返回的就是日志里那个序号（计数唯一处就是这一行）。
fn note_loop_panic(
    stage: &str,
    fd: Option<RawFd>,
    action: &str,
    payload: Box<dyn Any + Send>,
) -> u64 {
    let n = LOOP_PANICS.fetch_add(1, Ordering::Relaxed) + 1;
    let at = match fd {
        Some(f) => format!(" on fd {f}"),
        None => String::new(),
    };
    eprintln!(
        "meta epoll: loop step {stage}{at} panicked, {action} (caught #{n}): {}",
        panic_text(payload.as_ref())
    );
    n
}

/// 测试注入点：置 `1` 后，循环线程在**派发某一帧之前**炸一次（自己清零，所以一次注入只
/// 对应一次 panic 与一行诊断）。产品代码里没有这个形状，被测的是 [`EventLoop::conn_step`]
/// 那层闸与它后面的「循环还活着」——注入只能放在循环自己的路径上，worker 侧的同类形状
/// 已经由 `guarded` 那几条用例钉住（`ADR-0009` §1）。
#[cfg(test)]
static LOOP_FAULT: AtomicU64 = AtomicU64::new(0);
/// 只认这个 op 节：用例之外的任何连接都不会发它，所以全局开关不会波及别人。
#[cfg(test)]
const LOOP_FAULT_OP: u8 = 0xBB;

impl Pool {
    /// 起 `workers` 条后端 worker。线程创建失败（`EAGAIN`、cgroup 线程数上限）一律上抛，
    /// 不在这里 abort 整个挂载平面。失败时本函数已建好的 sender 随栈退出丢掉，通道一关，
    /// 先起起来的 worker 跑完 `for job in r` 自然收摊，不会留下没人喂的线程。
    fn start(
        rt: &Arc<MetaRuntime>,
        step: &Step,
        workers: usize,
        depth: usize,
    ) -> io::Result<Pool> {
        let mut tx = Vec::with_capacity(workers);
        for k in 0..workers {
            let (s, r) = mpsc::sync_channel::<Job>(depth);
            tx.push(s);
            let rt = rt.clone();
            let step = step.clone();
            thread::Builder::new()
                .name(format!("meta-worker{k}"))
                .spawn(move || {
                    for job in r {
                        Pool::serve(&rt, &step, job);
                    }
                })
                .map_err(|e| io::Error::new(e.kind(), format!("spawn meta-worker{k}: {e}")))?;
        }
        Ok(Pool {
            tx,
            rr: AtomicU64::new(0),
        })
    }

    /// 处理一个请求帧，然后接着处理这条连接上已经攒到的下一帧：客户端在管线发送时省掉
    /// 一次「归还—再派发」的通道往返。所有等待都在锁外。
    ///
    /// 每帧都过 [`guarded`]：一条连接的 panic 只杀这一条连接，worker 回到 `for job in r`
    /// 继续取它通道里的下一个请求。接住的次数进 [`frame_panics`]（`store.info` 的
    /// `framePanics`）并打一行点名 op/fd 的诊断。
    fn serve(rt: &Arc<MetaRuntime>, step: &Step, job: Job) {
        let h = job.h;
        let mut op = job.op;
        let mut body = job.body;
        loop {
            if h.is_dying() {
                break;
            }
            if !guarded(&h, op, || (step)(rt, &h, op, &body)) {
                h.kill();
                break;
            }
            match h.next_frame() {
                Some((o, b)) => {
                    op = o;
                    body = b;
                }
                None => break,
            }
        }
    }

    /// 轮转派发。满则等一小段，还满就报失败，由循环断这条连接。
    fn send(&self, h: &Handle, op: u8, mut body: Vec<u8>) -> bool {
        let n = self.tx.len();
        if n == 0 {
            return false;
        }
        let start = Instant::now();
        let mut tries = 0usize;
        loop {
            let k = (self.rr.fetch_add(1, Ordering::Relaxed) as usize) % n;
            match self.tx[k].try_send(Job {
                h: h.clone(),
                op,
                body,
            }) {
                Ok(()) => return true,
                Err(mpsc::TrySendError::Full(j)) => {
                    body = j.body;
                    tries += 1;
                    // 每个 worker 通道都撞过一次、且已超过 DISPATCH_WAIT 才放弃。
                    if tries >= n && start.elapsed() >= DISPATCH_WAIT {
                        return false;
                    }
                    thread::sleep(Duration::from_micros(150));
                }
                // 池已随进程退出而解散：没有「等一下就好」这回事。
                Err(mpsc::TrySendError::Disconnected(j)) => {
                    let _ = j;
                    return false;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 事件循环
// ---------------------------------------------------------------------------

struct EventLoop {
    ep: RawFd,
    /// 本循环监听的端口（accept 落点即 `from_gov` 的判据）。
    listen_fd: RawFd,
    from_gov: bool,
    wake_fd: RawFd,
    id: usize,
    conns: HashMap<RawFd, Arc<Conn>>,
    events: Vec<libc::epoll_event>,
    shared: Arc<Shared>,
    rt: Arc<MetaRuntime>,
    buf: [u8; READ_CHUNK],
    /// 测试用：置 `true` 后本循环的 `retire` 在摘订阅登记那一步炸一次。需随循环分，
    /// 不能是全局量：fd 号码是全进程复用的，别的用例恰好拿到同一个号就会被误伤。
    #[cfg(test)]
    sub_fault: bool,
}

/// 起 `LOOPS` 条循环 + 一档 worker 池，返回循环线程的 join 句柄。
///
/// 不接管调用者的 listener：每条循环自己 `try_clone` 一份并交出 fd 所有权，所以本函数
/// 返回 `Err` 时 listener 原封不动，`serve_runtime` 可以退回线程形状。成功后调用者丢掉
/// 自己的那份也没关系——dup 出来的 fd 指向同一个 open file description，socket 不会关。
///
/// 三个可能失败的步骤（建唤醒 fd、dup listener、起 worker 池）都排在任何循环线程起起来
/// 之前，失败时把前面的步骤逐项收回，listener 原封不动，`serve_runtime` 可以退回线程形状。
/// 循环自身的 `spawn` 是第四个窗口，只能打印着继续：已有一条在 accept 时再返回 `Err` 会让
/// 调用方也起一个 accept 循环，两条路同时抢同一个端口；一条都没起来才 `Err`（那时没人
/// 在 accept，退回是安全的）。线程创建失败绝不 `expect`：一次 `EAGAIN`（或 cgroup 线程上限）
/// 不该拖掉整个进程。调用方拿到句柄后必须 join：循环就是服务本体，`spawn` 返回不等于“可以退场”。
pub fn spawn(
    listener: &TcpListener,
    from_gov: bool,
    rt: Arc<MetaRuntime>,
    step: Step,
) -> io::Result<Vec<thread::JoinHandle<()>>> {
    let workers = worker_count();
    let depth = (workers * 64).max(256);
    let mut wake_fds = Vec::with_capacity(LOOPS);
    for _ in 0..LOOPS {
        match ev_wake() {
            Ok(fd) => wake_fds.push(fd),
            Err(e) => {
                for fd in wake_fds {
                    let _ = unsafe { libc::close(fd) };
                }
                return Err(e);
            }
        }
    }
    let mut clones = Vec::with_capacity(LOOPS);
    for _ in 0..LOOPS {
        match listener.try_clone() {
            Ok(l) => clones.push(l),
            Err(e) => {
                for fd in wake_fds {
                    let _ = unsafe { libc::close(fd) };
                }
                return Err(e);
            }
        }
    }
    // worker 池排在 Shared 之前建：失败时唤醒 fd 还是本函数独占的，能像上面两步一样收回。
    let pool = match Pool::start(&rt, &step, workers, depth) {
        Ok(p) => p,
        Err(e) => {
            for fd in &wake_fds {
                let _ = unsafe { libc::close(*fd) };
            }
            return Err(e);
        }
    };
    let shared = Arc::new(Shared {
        conns: Mutex::new(HashMap::new()),
        dirty: (0..LOOPS).map(|_| Mutex::new(Vec::new())).collect(),
        wakes: wake_fds.clone(),
        next_id: AtomicU64::new(1),
        pool,
    });
    let plane = if from_gov { "control" } else { "meta" };
    let mut joins = Vec::with_capacity(LOOPS);
    let mut fail_kind = io::ErrorKind::Other;
    for (id, (wake_fd, l)) in wake_fds.into_iter().zip(clones).enumerate() {
        let shared = shared.clone();
        let rt = rt.clone();
        let spawned = thread::Builder::new()
            .name(format!("{plane}-loop{id}"))
            .spawn(move || {
                // 最外面这一层护的是「循环线程不该带着一堆连接消失」：线程一死，它已 accept
                // 的连接再没人应答，而 dup 出来的 listener 仍占着端口（shutdown 只在 stop
                // 路径上跑）——客户端拿到的是「连上了但永远静默」，正是 `ADR-0010` 花一份
                // 决策消掉的那个形状。`run` 里的三层闸挡住了可预见的炸点，这里挡的是启动
                // 本身（`EventLoop::new` 的三个 `?` 之外若真抛了 panic）与没预料到的形状。
                let body = panic::catch_unwind(panic::AssertUnwindSafe(|| {
                    let mut lp = match EventLoop::new(l, from_gov, id, wake_fd, shared, rt) {
                        Ok(v) => v,
                        Err(e) => {
                            eprintln!("meta epoll: {plane} loop {id} failed to start: {e}");
                            return;
                        }
                    };
                    if let Err(e) = lp.run() {
                        eprintln!("meta epoll: {plane} loop {id} exited: {e}");
                    }
                }));
                if let Err(payload) = body {
                    note_loop_panic(
                        "thread",
                        None,
                        "loop stopped for this port; a restart is not attempted",
                        payload,
                    );
                }
            });
        match spawned {
            Ok(h) => joins.push(h),
            Err(e) => {
                // 循环之间是同一 listener、同一 pool 的对等复制，少一条只是少一份并发，
                // 已起起来的照样接全部连接；所以这里打印并继续，绝不 `expect` 掉进程。
                // 那条没起来的循环的唤醒 fd 不能关——`shared.wakes` 里存的是同一个号码，
                // 别的循环还会往里 poke。
                fail_kind = e.kind();
                eprintln!("meta epoll: {plane} loop {id} could not start: {e}");
            }
        }
    }
    if joins.is_empty() {
        // 一条都没起来 = 平面根本没在 accept：必须返回 `Err` 让调用方退回线程形状，
        // 不能交出一个空句柄数组假装接管成功。此时闭包都已丢掉，`shared` 是唯一持有者，
        // 唤醒 fd 可以安全收回（线程创建本来就失败，fallback 也起不了循环）。
        for fd in &shared.wakes {
            let _ = unsafe { libc::close(*fd) };
        }
        return Err(io::Error::new(
            fail_kind,
            format!("no {plane} epoll loop could start ({LOOPS} tried): thread creation failed"),
        ));
    }
    Ok(joins)
}

/// [`EventLoop::new`] 启动期间已拿到手、但还没交到 `EventLoop` 名下的两只裸 fd。
///
/// 本文件其余的 fd 都有 `TcpStream`/`TcpListener` 替它拿着，只有这两只没有：`epoll_create1`
/// 返回的就是个号码，而 `into_raw_fd` 把 listener 那份 dup 的持有者丢掉了。所以
/// 「启动失败时把前面的步骤逐项收回」（`spawn` 里对唤醒 fd 与 worker 池已经守着的同
/// 一条纪律）在这里只能显式做，而显式做最容易漏一步，于是交给一个 `Drop`。
///
/// `wake_fd` 故意不在里面：它的号码同时存在于 `Shared::wakes`，别的循环还会往里 poke，
/// 本循环无权关掉它（与 [`spawn`] 的「那条没起来的循环的唤醒 fd 不能关」同一条）。
struct StartFds {
    ep: RawFd,
    listen: RawFd,
}

impl StartFds {
    /// 启动成功：交出两只 fd 的所有权，`Drop` 不再收回。
    fn disarm(self) -> (RawFd, RawFd) {
        let taken = (self.ep, self.listen);
        std::mem::forget(self);
        taken
    }
}

impl Drop for StartFds {
    fn drop(&mut self) {
        for fd in [self.ep, self.listen] {
            let _ = unsafe { libc::close(fd) };
        }
    }
}

impl EventLoop {
    /// 建一只循环：`epoll` 实例 + 已 dup 的 listener + 本循环的唤醒 fd。
    ///
    /// 任何一步失败都不留下裸 fd（见 [`StartFds`]）——`into_raw_fd` 之后 listener 那份
    /// dup 已经没有 Rust 持有者，漏掉一次就是永久少一只 fd，而且那只 fd 还继续占着端口。
    fn new(
        listener: TcpListener,
        from_gov: bool,
        id: usize,
        wake_fd: RawFd,
        shared: Arc<Shared>,
        rt: Arc<MetaRuntime>,
    ) -> io::Result<Self> {
        let ep = epoll_create()?;
        if let Err(e) = listener.set_nonblocking(true) {
            let _ = unsafe { libc::close(ep) };
            return Err(e);
        }
        let fds = StartFds {
            ep,
            listen: listener.into_raw_fd(),
        };
        // 两只 fd 从这里开始归 `fds` 管：注册失败就整批收回，成功才 `disarm` 交出去。
        if let Err(e) = epoll_set(fds.ep, fds.listen, false)
            .and_then(|_| epoll_set(fds.ep, wake_fd, false))
        {
            return Err(e); // `fds` 在此 drop：两只一起关
        }
        let (ep, listen_fd) = fds.disarm();
        Ok(Self {
            ep,
            listen_fd,
            from_gov,
            wake_fd,
            id,
            conns: HashMap::new(),
            events: vec![unsafe { std::mem::zeroed() }; MAX_EVENTS],
            shared,
            rt,
            buf: [0u8; READ_CHUNK],
            #[cfg(test)]
            sub_fault: false,
        })
    }

    fn run(&mut self) -> io::Result<()> {
        loop {
            if !self.tick()? {
                return Ok(());
            }
        }
    }

    /// 一轮，带整轮兜底（层 3）。`false` = 本循环该收摊（停机路径已走完）。
    ///
    /// 放弃一轮不会留下无人负责的连接：`epoll_wait` 是电平触发，没处理完的事件下一轮还会
    /// 报回来，`TICK=200ms` 就是重试间隔。这层存在的意义只有一件——线程不死。
    fn tick(&mut self) -> io::Result<bool> {
        match panic::catch_unwind(panic::AssertUnwindSafe(|| self.tick_inner())) {
            Ok(r) => r,
            Err(payload) => {
                note_loop_panic("round", None, "abandoned; the loop continues", payload);
                Ok(true)
            }
        }
    }

    fn tick_inner(&mut self) -> io::Result<bool> {
        // 每轮先试着把预留拿回来：它的价值就在「手上刚好有一只空闲 fd」，而唯一能
        // 保证这一点的时机是本轮 accept 之前——否则一只刚被释放的 fd 会被一笔正常连接
        // 花掉，下一笔就拒不动了（实测见 `server_ext::claim_reserve`）。
        refill_reserve();
        let n = unsafe {
            libc::epoll_wait(
                self.ep,
                self.events.as_mut_ptr(),
                self.events.len() as i32,
                TICK,
            )
        };
        if n < 0 {
            let e = last_os();
            if e.kind() == io::ErrorKind::Interrupted {
                return Ok(true);
            }
            return Err(e);
        }
        // `epoll_wait` 的返回上界本来就是 `events.len()`；取 min 是把「下面的下标不会越界」
        // 写死，而不是依赖一个内核约定。
        for i in 0..(n as usize).min(self.events.len()) {
            let fd = self.events[i].u64 as RawFd;
            let bits = self.events[i].events;
            if fd == self.listen_fd {
                self.round_step("accept", Some(fd), |s| s.accept());
                continue;
            }
            if fd == self.wake_fd {
                drain_eventfd(fd);
                continue;
            }
            let err_hup = bits & (libc::EPOLLHUP as u32 | libc::EPOLLERR as u32) != 0;
            let readable = bits & libc::EPOLLIN as u32 != 0 || err_hup;
            let writable = bits & libc::EPOLLOUT as u32 != 0;
            // 一条事件里读写可能同时成立（HUP + 还有东西要写）：先写后读，写的失败
            // 不该掩盖读侧的收尾判定。
            if writable {
                self.conn_step("write", fd, |s| s.on_writable(fd));
            }
            if readable && self.conns.contains_key(&fd) {
                self.conn_step("read", fd, |s| s.on_readable(fd));
            }
        }
        self.flush_dirty();
        self.round_step("sweep", None, |s| s.sweep());
        // 停机检查放在轮末：`epoll_wait` 的超时是 TICK=200ms，所以一次 `stop()`
        // 最迟 200ms 内被看见，不需要额外的唤醒通道。生产里没人置这个标志，付出
        // 只是每轮一次 relaxed 级别的原子读。
        if self.rt.stopping() {
            // 收摊也在这层之内：`shutdown` 中途真炸了，下一轮还会走到这里重试（逐条
            // `retire` 对已摘掉的连接是 no-op，见该方法上的说明）。
            self.shutdown()?;
            return Ok(false);
        }
        Ok(true)
    }

    /// 层 1：按 fd 的一步（读 / 写 / 排脏里的单个连接）。
    ///
    /// 这一格的损伤范围就是那一条连接，所以恢复动作也是现成的那一条：`retire` —— 它是
    /// 唯一把两份表与订阅登记一起摘掉的入口，摘完之后 fd 关闭、对端拿到 RST。比「接住
    /// 之后继续跑」可证，正是 `ADR-0009` §6 当时缺的那一句：那里担心的是循环的 fd 表与
    /// wake 对已经不一致，而按 fd 收口后这两样都不需要猜。
    ///
    /// 恢复动作自己再炸就往上交给层 3；那种形状在单测里被 `retire` 的顺序钉住（见
    /// [`EventLoop::retire`]），所以一次事件仍然只对应一行诊断。
    fn conn_step<F>(&mut self, stage: &str, fd: RawFd, f: F)
    where
        F: FnOnce(&mut Self),
    {
        let Err(payload) = panic::catch_unwind(panic::AssertUnwindSafe(|| f(self))) else {
            return;
        };
        let action = if self.conns.contains_key(&fd) {
            self.retire_fd(fd);
            "connection dropped"
        } else {
            // fd 已不在本循环手上：可能刚被 worker 判死收走，也可能这一格根本没拿到过它。
            // 那种情况下写「connection dropped」就是假账，所以分开报。
            "nothing of ours left to drop"
        };
        note_loop_panic(stage, Some(fd), action, payload);
    }

    /// 层 2：没有单一 fd 归属的一步（`accept`、`sweep`）。炸在这一格里修不了什么状态，
    /// 所以只记账并继续下一轮——两样工作下一轮都会重做（listen fd 电平触发，backlog 还在；
    /// `sweep` 每轮从头算一遍 deadline），放弃一轮不会留下无人负责的连接。
    fn round_step<F>(&mut self, stage: &str, fd: Option<RawFd>, f: F)
    where
        F: FnOnce(&mut Self),
    {
        if let Err(payload) = panic::catch_unwind(panic::AssertUnwindSafe(|| f(self))) {
            note_loop_panic(stage, fd, "round abandoned; the loop continues", payload);
        }
    }

    /// 收摊：逐条 `retire` 本循环手上的连接，再关掉**本循环独占**的 fd。
    ///
    /// 关 listener 是关键那一步——不关的话端口仍被 bind，拨过来的是「连上但没人应答」，
    /// 客户端会挂在上面而不是拿到拒绝；对测试要的「这台 host 没了」完全是另一种现象。
    ///
    /// 逐条 `retire`（而不是 `conns.clear()`）是另一关键：`retire` 是唯一会把
    /// `Shared::conns` 和 `rt.subs` 两处登记一起摘掉的入口。只丢本地表的话，订阅表里的
    /// `Handle` 仍持有 `Arc<Shared>`，`Shared.pool` 的 sender 就永不归零，worker 卡在
    /// `for job in r` 上不退出，它们那份 `Arc<MetaRuntime>` 也就永不释放——PG 后端的
    /// 连接池跟着活到进程结束（实测 2026-11-28：本文件每跑一例多漏 8 条会话，10 例之后
    /// 顶穿 `max_connections`）。
    ///
    /// `wake_fd` **故意不关**：`Shared::wakes` 存的是同一批号码，别的循环还可能往里 poke
    /// （与 `spawn` 失败路径里「那条没起来的循环的唤醒 fd 不能关」同一条纪律），关掉就会
    /// 让写进已复用 fd 号的风险进来。它随 `Shared` 一起回收。
    fn shutdown(&mut self) -> io::Result<()> {
        let fds: Vec<RawFd> = self.conns.keys().copied().collect();
        for fd in fds {
            if let Some(c) = self.conns.get(&fd).cloned() {
                self.retire(&c);
            }
        }
        self.conns.clear();
        unsafe {
            let _ = libc::close(self.listen_fd);
            let _ = libc::close(self.ep);
        }
        self.listen_fd = -1;
        self.ep = -1;
        Ok(())
    }

    fn accept(&mut self) {
        for _ in 0..ACCEPT_BURST {
            // 预留是全进程一只，本面每条循环都在 accept 同一个 listener：一次拒绝里
            // `close(预留)` 腾出的那个号，可能被另一条循环的普通 accept 花掉，还回来
            // 就再也补不上预留了（实测见 `server_ext::accept_window`）。所以普通
            // accept 也要占住这个窗口——占一次系统调用，不多占。
            let raw = {
                let _window = accept_window();
                unsafe {
                    libc::accept4(
                        self.listen_fd,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                    )
                }
            };
            if raw < 0 {
                let e = last_os();
                match e.raw_os_error() {
                    // EAGAIN == EWOULDBLOCK on Linux: backlog already drained, normal end.
                    Some(libc::EAGAIN) => {}
                    // fd 耗尽：比线程模型温和得多（那时先撞的是线程上限），但必须显式记一
                    // 笔——静默丢连接是最难查的故障形状。这里不只在日志上记一笔：用预留的
                    // 那只 fd 把这条从 backlog 里取出来立刻 RST，客户端拿到明确失败而不是
                    // 永远等不到应答（见 [`open_reserve`]）。
                    Some(libc::EMFILE) | Some(libc::ENFILE) => {
                        self.reject_over_limit(&e);
                        return;
                    }
                    _ => eprintln!("meta accept failed: {e}"),
                }
                return;
            }
            // `accept4` 成功才包 TcpStream：失败返回 -1，`from_raw_fd(-1)` 是 UB。
            let sock = unsafe { TcpStream::from_raw_fd(raw) };
            let fd = sock.as_raw_fd();
            if let Err(e) = Conn::tune(&sock) {
                eprintln!("meta epoll: tune accepted socket: {e}");
                continue;
            }
            if let Err(e) = epoll_set(self.ep, fd, false) {
                eprintln!("meta epoll: register fd {fd}: {e}");
                continue;
            }
            let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
            let c = Arc::new(Conn {
                sock,
                fd,
                id,
                inner: Mutex::new(Inner {
                    q: VecDeque::new(),
                    out: VecDeque::new(),
                    role: ConnRole::Handshake,
                    busy: false,
                    dying: false,
                    sub: None,
                    sess: None,
                    last_frame: Instant::now(),
                    partial: None,
                    masked_write: false,
                    held_read: false,
                }),
                // 已收到、尚未凑成整帧的字节。仅循环线程读写，但连接是 `Arc`，所以走
                // 内部可变——与 `inner` 一样，只在循环线程的短临界区里持有（不变量 1），
                // 且加锁顺序永远是 `buf` 先、`inner` 后。
                buf: Mutex::new(Vec::new()),
            });
            self.conns.insert(fd, c.clone());
            locked(&self.shared.conns).insert(fd, (id, c));
        }
    }

    /// fd 撞上限时把这一条**明确拒掉**。见 [`claim_reserve`]：手上没有空闲 fd 就 accept
    /// 不出这条连接，更没法拒它——所以先付掉预留换一次 `accept4` 的机会，取出来立刻
    /// RST，再把预留拿回来。预留付不起时退回旧形状（只记一行日志），不假装能拒绝。
    ///
    /// 为什么不能什么都不做：内核已经替应用做完三次握手，连接停在 backlog 里电平触发地
    /// 可读；不取出来既不进展也不报错，现象是「客户端连上了却永远等不到应答」（实测于
    /// ADR-0010 §2）。
    fn reject_over_limit(&mut self, e: &io::Error) {
        // 整个「付预留 → accept → RST → 放掉 → 补预留」必须是一段不分开的窗口，否则
        // 腾出来的号会被别的循环拿去接一笔真连接，预留就此有去无回。
        let _window = accept_window();
        let mut slot = claim_reserve();
        if slot < 0 {
            // 手上没预留：先补一次再说（上一笔拒绝的 socket 那时可能还没 `drop`）。
            refill_reserve();
            slot = claim_reserve();
        }
        if slot < 0 {
            eprintln!("meta accept failed: {e} (fd limit; raise LimitNOFILE)");
            return;
        }
        unsafe {
            let _ = libc::close(slot);
        }
        let raw = unsafe {
            libc::accept4(
                self.listen_fd,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            )
        };
        if raw < 0 {
            // 预留也没换来连接：backlog 已空（别的循环刚取走）或真的一个空闲都没有。
            // 补回预留，退回旧形状——至少这条的错号还在日志里，不拿 RST 去假装成功。
            let again = last_os();
            refill_reserve();
            eprintln!("meta accept failed: {again} (fd limit; raise LimitNOFILE)");
            return;
        }
        // `from_raw_fd` 拿回所有权：`rst` 挂上 `SO_LINGER(on, 0)`，下面 `drop` 就发 RST。
        let sock = unsafe { TcpStream::from_raw_fd(raw) };
        rst(&sock);
        let n = note_fd_refusal();
        eprintln!(
            "meta epoll: fd limit reached, connection reset (refused #{n}; raise LimitNOFILE)"
        );
        // 先还 fd、再补预留：`sock` 还活着时进程仍然满员，这时预留补不上，下一笔就
        // 拒不动了（本项第一版实测就是这个形状：只成功拒掉一两笔，之后退回旧形状）。
        drop(sock);
        refill_reserve();
    }

    fn on_readable(&mut self, fd: RawFd) {
        let Some(c) = self.conns.get(&fd).cloned() else {
            return;
        };
        let mut frames: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut dead = !self.read_into(&c);
        // 无论读侧是否判死（`READ_CAP` 触顶、对端已关），已到位的整帧都要先切出来：半开
        // 关闭的最后一帧应答还得发出去。切帧顺带刷新 `last_frame` / 清半截帧截止。
        if c.take_frames(&mut frames).is_err() {
            dead = true;
        }
        if dead {
            self.retire(&c);
            return;
        }
        let mut drop_now = false;
        for (op, body) in frames {
            #[cfg(test)]
            if op == LOOP_FAULT_OP && LOOP_FAULT.swap(0, Ordering::Relaxed) == 1 {
                // 注入点就在循环自己的派发前——跳不过 `conn_step`，因为调用方就是它。
                panic!("the loop thread blew up between taking a frame and dispatching it");
            }
            if !self.dispatch(&c, op, body) {
                drop_now = true;
                break;
            }
        }
        if drop_now {
            self.retire(&c);
        } else if let Err(e) = self.sync_interest(&c) {
            eprintln!("meta epoll: interest fd {fd}: {e}");
            self.retire(&c);
        }
    }

    /// 读进本线程独占的 `buf`。电平触发下不必读到 EAGAIN（下一轮还会报），但读满水位就
    /// 先回去切帧、下一轮再看。返回 `false` = 对端已关或出错。
    ///
    /// socket 走 `&TcpStream` 的 `Read` 实现（std 对 `&TcpStream` 也实现了 `Read`/`Write`），
    /// 所以连接可以留在 `Arc` 里不必 `ArcMut`。
    fn read_into(&mut self, c: &Conn) -> bool {
        let mut sock: &TcpStream = &c.sock;
        loop {
            let room = {
                let b = locked(&c.buf);
                if b.len() >= READ_CAP {
                    return false;
                }
                (READ_HOLD - b.len()).min(self.buf.len())
            };
            if room == 0 {
                // 到水位：外层会切一次帧，下一轮再由 `sync_interest` 摘着 `EPOLLIN`。
                return true;
            }
            match sock.read(&mut self.buf[..room]) {
                Ok(0) => return false,
                Ok(n) => {
                    locked(&c.buf).extend_from_slice(&self.buf[..n]);
                    let mut g = locked(&c.inner);
                    if g.partial.is_none() {
                        g.partial = Some(Instant::now() + PARTIAL_DEADLINE);
                    }
                    drop(g);
                    if n < room {
                        return true;
                    }
                }
                Err(e) => match e.kind() {
                    io::ErrorKind::WouldBlock => return true,
                    io::ErrorKind::Interrupted => continue,
                    _ => return false,
                },
            }
        }
    }

    /// 把一帧交给 worker。同连接已在飞时只排队（协议每连接 FIFO）。返回 `false` = 派发
    /// 不上（worker 队列排满）或已判死，调用方收尾。
    fn dispatch(&mut self, c: &Conn, op: u8, body: Vec<u8>) -> bool {
        let take = {
            let mut g = locked(&c.inner);
            if g.dying {
                return false;
            }
            // 订阅连接只出不进：客户端在订阅后不该再发请求（今天 `serve_subscriber`
            // 也是收到就丢）。留在循环里丢，比让 worker 空跑一趟便宜。
            if g.role == ConnRole::Push {
                return true;
            }
            if g.q.len() >= IN_FRAMES {
                return false;
            }
            g.q.push_back((op, body));
            if g.busy {
                None
            } else {
                g.busy = true;
                g.q.pop_front()
            }
        };
        let Some((op, body)) = take else {
            return true;
        };
        let h = Handle {
            shared: self.shared.clone(),
            fd: c.fd,
            id: c.id,
            loop_id: self.id,
            from_gov: self.from_gov,
        };
        if self.shared.pool.send(&h, op, body) {
            return true;
        }
        locked(&c.inner).busy = false;
        eprintln!("meta epoll: worker queue full, dropping fd {}", c.fd);
        false
    }

    fn on_writable(&mut self, fd: RawFd) {
        let Some(c) = self.conns.get(&fd).cloned() else {
            return;
        };
        if !self.flush(&c) {
            self.retire(&c);
            return;
        }
        if self.sync_interest(&c).is_err() {
            self.retire(&c);
        }
    }

    /// 把写队列刷进 socket。`false` = 连接已死。`write` 在锁**外**：锁只护住「取队首的
    /// 副本」与「按实际写出的字节裁剪队列」这两段内存操作（不变量 1）。
    fn flush(&mut self, c: &Conn) -> bool {
        let mut sock: &TcpStream = &c.sock;
        loop {
            let front = {
                let g = locked(&c.inner);
                g.out.front().cloned()
            };
            let Some(front) = front else { return true };
            match sock.write(&front[..]) {
                Ok(0) => return false,
                Ok(n) => {
                    let mut g = locked(&c.inner);
                    if n >= front.len() {
                        g.out.pop_front();
                    } else if let Some(f) = g.out.front_mut() {
                        f.drain(..n);
                    }
                    if n < front.len() {
                        return true; // 还会报 EPOLLOUT
                    }
                }
                Err(e) => match e.kind() {
                    io::ErrorKind::WouldBlock => return true,
                    io::ErrorKind::Interrupted => continue,
                    _ => return false,
                },
            }
        }
    }

    /// 排脏：逐条过层 1（[`EventLoop::one_dirty`]）。
    ///
    /// 外层这一次兜底护的是另一件事：本轮要排的号码已从 `dirty` 里 `take` 走，如果循环在
    /// 两格之间炸掉（只剩「恢复动作自己再炸」这一条路，见 [`EventLoop::conn_step`]），那
    /// 批没跑完的号码不能跟着 `pending` 一起丢——应答已经压在连接队列里了，没人再排就
    /// 永远不出去，现象和 `ADR-0010` 修掉的「连上却等不到应答」同形。所以按下标走，炸的
    /// 时候知道断在哪一格，把剩下的原样放回脏队列（下一轮 `poke` 不必重发，本循环每轮都
    /// 会再排一次）。
    fn flush_dirty(&mut self) {
        let pending = {
            let mut g = locked(&self.shared.dirty[self.id]);
            if g.is_empty() {
                return;
            }
            std::mem::take(&mut *g)
        };
        let mut at = 0usize;
        let caught = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            while at < pending.len() {
                let fd = pending[at];
                at += 1;
                self.conn_step("dirty", fd, |s| s.one_dirty(fd));
            }
        }));
        if let Err(payload) = caught {
            if at < pending.len() {
                let left = pending.len() - at;
                locked(&self.shared.dirty[self.id]).extend_from_slice(&pending[at..]);
                note_loop_panic(
                    "dirty flush",
                    None,
                    &format!("round abandoned; {left} unflushed fds re-queued"),
                    payload,
                );
            } else {
                note_loop_panic("dirty flush", None, "round abandoned", payload);
            }
        }
    }

    /// 脏队列里的一格：能写就写，写干了且已判死就收尾。
    fn one_dirty(&mut self, fd: RawFd) {
        let Some(c) = self.conns.get(&fd).cloned() else {
            return;
        };
        if locked(&c.inner).out.is_empty() {
            // 判死且已写干净：收尾。
            if locked(&c.inner).dying {
                self.retire(&c);
            }
            return;
        }
        if !self.flush(&c) {
            self.retire(&c);
            return;
        }
        if self.sync_interest(&c).is_err() {
            self.retire(&c);
        }
    }

    /// 把掩码对齐到「有东西要写 + 读侧允许继续」。与当前记录一致时一次 `epoll_ctl` 不付。
    fn sync_interest(&self, c: &Conn) -> io::Result<()> {
        // `buf` 先于 `inner`：与 `read_into`/`take_frames` 同一方向，不会反序互锁。
        let held_read = locked(&c.buf).len() >= READ_HOLD;
        let mut g = locked(&c.inner);
        let want_write = !g.out.is_empty();
        if g.masked_write != want_write || g.held_read != held_read {
            epoll_mod(self.ep, c.fd, want_write, !held_read)?;
            g.masked_write = want_write;
            g.held_read = held_read;
        }
        Ok(())
    }

    /// 超时裁决：只裁「治理会话空洞」与「攒不齐的半截帧」，外加把已判死且写干净的连接
    /// 收尾。见 [`GOV_IDLE`] 上方的说明。
    fn sweep(&mut self) {
        let now = Instant::now();
        let mut dead = Vec::new();
        for (fd, c) in self.conns.iter() {
            let buffered = locked(&c.buf).len();
            let g = locked(&c.inner);
            if g.dying && g.out.is_empty() {
                dead.push(*fd);
                continue;
            }
            let gov_idle =
                g.role == ConnRole::Gov && !g.busy && now.duration_since(g.last_frame) > GOV_IDLE;
            let stale_partial =
                buffered > 0 && g.q.is_empty() && g.partial.is_some_and(|d| now >= d);
            if gov_idle || stale_partial {
                dead.push(*fd);
            }
        }
        for fd in dead {
            if let Some(c) = self.conns.get(&fd).cloned() {
                self.retire(&c);
            }
        }
    }

    /// 摘掉一条连接：两份表里去掉、订阅登记摘掉，然后靠 `Arc` 关 fd。
    /// 先摘全局表再动别的，是为了让并发的 worker 写出立刻变成「无处可去」，而不是写进一
    /// 条即将关闭的连接。
    ///
    /// 顺序也是层 1 能拿它当恢复动作的原因：前两步不可失败（`HashMap::remove` 不分配），
    /// 第三步是唯一可炸的（`subs_remove` 走跨连接共享的注册表），它单独包了一层 `catch`，
    /// 所以无论它有没有炸，下面的 `force_close` 都会跑到——fd 必有去处、对端必有信号。留在
    /// 注册表里的那一项指向的是一条已关的连接，代价比「fd 泄漏 + 客户端永久挂起」小得多。
    fn retire(&mut self, c: &Conn) {
        let fd = c.fd;
        if self.conns.remove(&fd).is_none() {
            return;
        }
        locked(&self.shared.conns).remove(&fd);
        let sub = locked(&c.inner).sub.clone();
        let unsub = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            if self.sub_fault {
                panic!("the unsubscribe step blew up while retiring fd {fd}");
            }
            if let Some((id, buckets)) = sub {
                super::server_ext::subs_remove(&self.rt, id, &buckets);
            }
        }));
        if let Err(payload) = unsub {
            note_loop_panic(
                "unsubscribe",
                Some(fd),
                "subscription entry left behind; socket closed anyway",
                payload,
            );
        }
        // 没写完的字节不再强求：`SO_LINGER { onoff=1, linger=0 }` 让 close 发 RST 而不是
        // FIN，既不泄漏 fd，也不会让对端把「半截帧 + 优雅关闭」当成一个可用应答
        // （那会伪装成协议错误）。今天往已关 socket 写也会丢这一帧，形状相同。
        c.force_close();
    }

    /// 按 fd 摘掉一条连接（层 1 的恢复动作）。号码不在本循环手上就等于没这回事。
    fn retire_fd(&mut self, fd: RawFd) {
        if let Some(c) = self.conns.get(&fd).cloned() {
            self.retire(&c);
        }
    }
}

impl Conn {
    fn tune(sock: &TcpStream) -> io::Result<()> {
        sock.set_nodelay(true)?;
        sock.set_nonblocking(true)?;
        crate::remote::enable_tcp_keepalive(sock);
        Ok(())
    }

    /// 立即关闭：先挂 `SO_LINGER(on, 0)`，`drop` 时即发 RST。
    fn force_close(&self) {
        rst(&self.sock);
    }

    /// 从缓冲区切出尽可能多的完整请求帧。够一帧才消费，不够就把字节留着等下一轮。
    /// `Err` = magic 不对或声明的 body 超过 [`READ_CAP`]，调用方断连。
    fn take_frames(&self, sink: &mut Vec<(u8, Vec<u8>)>) -> io::Result<()> {
        let mut b = locked(&self.buf);
        let mut cut = 0usize;
        loop {
            let buf = &b[cut..];
            if buf.len() < 9 {
                break;
            }
            if buf[0..4] != crate::remote::proto::MAGIC.to_be_bytes()[..] {
                if cut > 0 {
                    b.drain(..cut);
                }
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "proto: bad magic",
                ));
            }
            let op = buf[4];
            let blen = u32::from_be_bytes([buf[5], buf[6], buf[7], buf[8]]) as usize;
            if blen > READ_CAP {
                if cut > 0 {
                    b.drain(..cut);
                }
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("meta epoll: request body_len {blen} exceeds cap {READ_CAP}"),
                ));
            }
            if buf.len() < 9 + blen {
                break;
            }
            sink.push((op, b[cut + 9..cut + 9 + blen].to_vec()));
            cut += 9 + blen;
        }
        b.drain(..cut);
        drop(b);
        if !sink.is_empty() {
            let mut g = locked(&self.inner);
            g.last_frame = Instant::now();
            g.partial = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一条真连接对：`Conn` 持 `TcpStream`，而 `retire`/写队列的语义都按真 fd 走，所以
    /// 夹具不造假 fd（`-1` 或已关的号码会把「写出被静默丢弃」这条路径测成另一个东西）。
    /// 返回的 client 端必须被调用方活着持有：它一 drop，服务端那份就得到 EOF。
    fn conn_pair(shared: &Arc<Shared>, loop_id: usize) -> (Handle, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let client = TcpStream::connect(addr).unwrap();
        let (sock, _) = l.accept().unwrap();
        let fd = sock.as_raw_fd();
        let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
        let c = Arc::new(Conn {
            sock,
            fd,
            id,
            inner: Mutex::new(Inner {
                q: VecDeque::new(),
                out: VecDeque::new(),
                role: ConnRole::Handshake,
                busy: false,
                dying: false,
                sub: None,
                sess: None,
                last_frame: Instant::now(),
                partial: None,
                masked_write: false,
                held_read: false,
            }),
            buf: Mutex::new(Vec::new()),
        });
        locked(&shared.conns).insert(fd, (id, c));
        let h = Handle {
            shared: shared.clone(),
            fd,
            id,
            loop_id,
            from_gov: false,
        };
        // 循环本体用不上（这里不跑 `EventLoop`），但 listener 必须比它的 accepted socket
        // 活得久，否则 accept 出来的那份会先失效。
        std::mem::forget(l);
        (h, client)
    }

    fn fixture(n: usize) -> (Arc<Shared>, Vec<Handle>, Vec<TcpStream>) {
        let shared = Arc::new(Shared {
            conns: Mutex::new(HashMap::new()),
            dirty: (0..n.max(1)).map(|_| Mutex::new(Vec::new())).collect(),
            wakes: (0..n.max(1)).map(|_| ev_wake().unwrap()).collect(),
            next_id: AtomicU64::new(1),
            pool: Pool {
                tx: Vec::new(),
                rr: AtomicU64::new(0),
            },
        });
        let mut hs = Vec::new();
        let mut keep = Vec::new();
        for _ in 0..n {
            let (h, client) = conn_pair(&shared, 0);
            hs.push(h);
            keep.push(client);
        }
        (shared, hs, keep)
    }

    /// 隔离层本身：一次 panic 只该终结这一帧，且必须记账。
    ///
    /// 这一枚计数器是进程量（见 [`FRAME_PANICS`] 上的说明），而 lib 的单测同进程并行跑，
    /// 所以这里断的是「本用例至少加了一次」，不是「恰好等于某个绝对值」——后者会把自己
    /// 变成 flake 源，而前者正是运维要看的那件事。
    #[test]
    fn a_panicking_frame_is_caught_counted_and_confined() {
        let (_s, h, _keep) = fixture(2);
        let before = frame_panics();
        let ok = guarded(&h[0], 7, || panic!("the handler lost its shape"));
        assert!(!ok, "a panicking frame must end its connection, exactly like an Err");
        assert!(
            frame_panics() > before,
            "a swallowed panic that is not counted is the failure shape this whole layer exists to remove"
        );

        // 同一平面的另一条连接照常可用：它等的就是同一个 worker 池，池必须还活着。
        assert!(!h[1].is_dying());
        assert!(guarded(&h[1], 8, || Ok(())), "a clean frame must still dispatch");
        assert!(h[1].push(b"pong".to_vec()));
        assert_eq!(locked(&h[1].conn().unwrap().inner).out.len(), 1);

        // `Err` 与 panic 走同一条收尾：本文件的既有语义（`Err` 视同 `kill`）没被改掉。
        assert!(!guarded(&h[1], 9, || Err(io::Error::other("backend said no"))));
    }

    /// 毒化这条路也必须堵住：否则「一条连接的 panic」会变成「整平面停摆」。
    ///
    /// 复现的是最坏的真实形状——handler 在**持着锁的时候**炸。此时 `std` 会把锁标毒，
    /// 而本文件的每一处 `lock()` 都会被 [`locked`] 放行，所以后续连接照常工作。
    #[test]
    fn a_panic_while_holding_a_lock_does_not_poison_the_plane() {
        let (_s, h, _keep) = fixture(2);
        let c0 = h[0].conn().unwrap();
        let caught = guarded(&h[0], 11, || {
            // 故意用 `unwrap` 取锁：要测的就是「这一把锁被 panic 毒掉了」之后的世界。
            let _g = c0.inner.lock().unwrap();
            panic!("mid-lock failure");
        });
        assert!(!caught);
        // 锁已带毒。下面每一处都取同一把 `Conn::inner`：任何一处仍走 `unwrap` 就会 panic，
        // 而 panic 会从 worker 里冒出来——本用例不需要另加断言，它就是加在这些调用上的。
        // 顺序也故意：先证明未判死的连接还能取帧（`next_frame` 对 dying 连接清空队列是
        // 产品语义，不能拿它当「锁坏了」的证据），再 kill。
        locked(&c0.inner).q.push_back((3, b"x".to_vec()));
        let (op, body) = h[0]
            .next_frame()
            .expect("the poisoned lock must still hand out its frame");
        assert_eq!((op, body.as_slice()), (3u8, &b"x"[..]));
        h[0].kill();
        assert!(h[0].is_dying());
        assert!(h[1].push(vec![1, 2]));
        assert_eq!(locked(&h[1].conn().unwrap().inner).out.len(), 1);

        // 另一把共用的锁同理：`Shared::conns` 被 worker 与每条循环共拿，它毒掉的话
        // 「查不到连接」会被误当成「连接已摘」，那是比报错更槽的输出。
        let shared = h[0].shared.clone();
        let caught = guarded(&h[1], 12, || {
            let _g = shared.conns.lock().unwrap();
            panic!("mid-registry failure");
        });
        assert!(!caught);
        assert!(h[0].conn().is_some(), "the registry must still resolve live fds");
        assert!(h[1].conn().is_some());
    }

    /// `panic_text`：诊断必须一行，且不能把「读不出载荷」写成「没有内容」。
    #[test]
    fn panic_payloads_reach_the_log_as_one_line() {
        let s: Box<dyn Any + Send> = Box::new("first line\nsecond line");
        assert_eq!(panic_text(s.as_ref()), "first line second line");
        let owned: Box<dyn Any + Send> = Box::new("  trimmed  ".to_string());
        assert_eq!(panic_text(owned.as_ref()), "trimmed");
        let odd: Box<dyn Any + Send> = Box::new(7u8);
        let text = panic_text(odd.as_ref());
        assert!(text.starts_with("<panic payload"), "{text}");
        assert!(!text.contains('\n'), "{text}");

        // 真实 `panic!` 的载荷，不是手工装的 `Box`：两扇门拿到的就是这一种。上面三条
        // 各自都能 `Box::new(...)` 进对应的分支，所以它们测不出「把 `&Box<dyn Any + Send>`
        // 当成载荷交进去」——那种写法在类型上能过（自动 coerce 成 `&dyn Any + Send`），但
        // vtable 指向外层 `Box`，两个 `downcast_ref` 全失败，诊断就只剩
        // 「读不出内容」。本轮实跑到的就是这个形状（`note_loop_panic` 的签名因此收
        // `Box` 本身）。
        let real = panic::catch_unwind(|| panic!("the plane blew up at frame {n}", n = 7))
            .expect_err("a panicking closure must not return");
        assert_eq!(panic_text(real.as_ref()), "the plane blew up at frame 7");
    }

    fn frame(op: u8, body: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&crate::remote::proto::MAGIC.to_be_bytes());
        v.push(op);
        v.extend_from_slice(&(body.len() as u32).to_be_bytes());
        v.extend_from_slice(body);
        v
    }

    /// 端到端：真循环 + 真 worker 池 + 真 socket，一条连接的 panic 不许影响另一条。
    ///
    /// `Step` 本来就是 `spawn` 的入参（生产用 `meta_epoll_step`，这里用一条会炸的），
    /// 所以走的是产品同一条派发链：`accept → 切帧 → 通道 → worker → guarded → retire`。
    /// 被测的是产品代码，注入点只是那个步骤函数本身。
    #[test]
    fn the_plane_keeps_serving_after_one_connection_panics() {
        let dir = tempfile::Builder::new()
            .prefix("yf_panic_plane_")
            .tempdir()
            .unwrap();
        let (raw, stop) = super::super::server_ext::test_rt_stoppable(dir.path());
        let rt = Arc::new(raw);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let step: Step = Arc::new(|_rt, h, op, _body| {
            if op == 0xAA {
                // 模拟一条 handler 在最普通的地方炸掉：写应答的路上，队列已有半帧。
                h.push(b"never arrives".to_vec());
                panic!("a mount's handler blew up");
            }
            h.push(b"pong".to_vec());
            Ok(())
        });
        let joins = spawn(&listener, false, rt.clone(), step).unwrap();
        drop(listener);
        let before = frame_panics();

        // (1) 会炸的那条：帧发出去，等到的是「连接被摘」，不是一个应答。
        let mut bad = TcpStream::connect(addr).unwrap();
        bad.write_all(&frame(0xAA, b"")).unwrap();
        let mut sink = [0u8; 32];
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let n = bad.read(&mut sink).unwrap_or(0);
            if n == 0 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the panicking connection was never dropped; it answered {n} bytes"
            );
        }

        // (2) 另一条：同一个 worker 池、同一档通道，必须照常拿到应答。这一条就是
        // 「worker 线程还活着」的全部意义——它死了的话，这里永远读不到字节。
        let mut good = TcpStream::connect(addr).unwrap();
        good.write_all(&frame(0x01, b"")).unwrap();
        good.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let n = good.read(&mut sink).unwrap();
        assert_eq!(&sink[..n], b"pong", "a healthy mount went unanswered");

        // (3) 记账：接住过几次，与 stderr 那行点名单条连接的诊断是同一件事。
        assert!(
            frame_panics() > before,
            "the drop was silent: no counter, no line, no evidence an operator can act on"
        );

        // 收摊：停机标志现在由循环每轮查（`EventLoop::run` 末尾），所以这里停得下来，
        // 端口也会真的关掉——与本仓「实例必须可停」的既有纪律同一条。
        stop.stop();
        for j in joins {
            j.join().unwrap();
        }
        assert!(
            TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err(),
            "{addr} still accepts connections after the loops returned"
        );
    }

    /// 一条能单独驱动的循环：真 listener、真 epoll fd、真已连上的客户端，但不起线程也不建
    /// worker 池——层 1/层 2 的用例测的是循环侧的那两扇门，派发不在里面。返回的 `Shared`
    /// 用来断「共享表里的登记也一起收干净」（那正是 `ADR-0009` §6 担心的不一致状态），
    /// `client` 必须被调用方活着持有：它一 drop，服务端那份就得到 EOF。
    fn solo_loop(base: &std::path::Path) -> (EventLoop, Arc<Shared>, TcpStream) {
        let (raw, _stop) = super::super::server_ext::test_rt_stoppable(base);
        let rt = Arc::new(raw);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let shared = Arc::new(Shared {
            conns: Mutex::new(HashMap::new()),
            dirty: (0..LOOPS).map(|_| Mutex::new(Vec::new())).collect(),
            wakes: (0..LOOPS).map(|_| ev_wake().unwrap()).collect(),
            next_id: AtomicU64::new(1),
            pool: Pool {
                tx: Vec::new(),
                rr: AtomicU64::new(0),
            },
        });
        let wake = shared.wakes[0];
        let mut lp = EventLoop::new(listener, false, 0, wake, shared.clone(), rt).unwrap();
        // `accept` 走的是产品代码（不造假 fd）；backlog 入队正常上比 connect 返回晚不到
        // 一个调度点，重试只是不让本用例变成flake。
        for _ in 0..100 {
            lp.accept();
            if !lp.conns.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!lp.conns.is_empty(), "the pending connection never reached accept");
        (lp, shared, client)
    }

    /// 层 1：循环线程在一条连接上炸，只该带走这一条连接。
    ///
    /// 这里钉的是三件事：两份表都认不出这个 fd 了、对端拿到的是 RST 而不是「永远静默」、
    /// 以及调用方（循环本体）不会跟着死——最后一项在层 1 的形状里就是「本函数返回了」，
    /// 真线程版本的同一件事由 `the_plane_keeps_serving_after_the_loop_itself_panics` 钉。
    #[test]
    fn a_panic_in_a_loop_step_drops_exactly_that_connection() {
        let dir = tempfile::Builder::new()
            .prefix("yf_loop_step_")
            .tempdir()
            .unwrap();
        let (mut lp, shared, mut client) = solo_loop(dir.path());
        let fd = *lp.conns.keys().next().unwrap();
        let before = loop_panics();

        lp.conn_step("read", fd, |_| {
            panic!("the loop thread blew up while reading a frame")
        });

        assert!(!lp.conns.contains_key(&fd), "the local fd table still knows it");
        assert!(
            !locked(&shared.conns).contains_key(&fd),
            "the shared registry still knows it: a worker could still write to a dead fd"
        );
        assert!(
            loop_panics() > before,
            "the caught panic was silent: no counter, no line, nothing an operator can act on"
        );
        // 对端必须拿到信号。读超时设上，否则「没被收走」会表现为永久阻塞而不是失败。
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut sink = [0u8; 8];
        match client.read(&mut sink) {
            Ok(n) => panic!("the dropped connection answered {n} bytes"),
            Err(e) => assert_eq!(
                e.kind(),
                io::ErrorKind::ConnectionReset,
                "a dropped connection must reset its peer, not hang it"
            ),
        }
        // 恢复动作不碰别人：一个空表的循环仍然可用。
        let mut ran = false;
        lp.conn_step("read", 12345, |s| {
            ran = true;
            let _ = s;
        });
        assert!(ran, "the gate must stay transparent on a clean step");
    }

    /// 层 2：没有单一 fd 归属的一格（`accept`、`sweep`）只记账，不假装修状态。
    #[test]
    fn a_panic_in_a_round_step_leaves_the_loop_running() {
        let dir = tempfile::Builder::new()
            .prefix("yf_loop_round_")
            .tempdir()
            .unwrap();
        let (mut lp, _shared, _client) = solo_loop(dir.path());
        let live = lp.conns.len();
        let before = loop_panics();

        lp.round_step("sweep", None, |_| panic!("the timeout sweep blew up"));

        assert!(loop_panics() > before);
        assert_eq!(
            lp.conns.len(),
            live,
            "an abandoned round must not pretend it retired anything"
        );
        // 下一轮照常：这一层的承诺是「循环继续」，不是「什么都没发生」。
        let mut ran = 0;
        lp.round_step("sweep", None, |s| {
            ran += 1;
            let _ = s;
        });
        assert_eq!(ran, 1, "a clean round must still run after a caught panic");
    }

    /// `retire` 可作为层 1 的恢复动作，靠的是它自己的顺序：订阅登记那一步炸了也必须走到
    /// `force_close`——fd 必有去处、对端必有信号。留下的是注册表里一项指向已关连接的条目，
    /// 那个代价比「fd 泄漏 + 客户端永久挂起」小。
    ///
    /// 走 `retire_fd` 而不是 `retire`：层 1 手里也只有 fd，而且调用方的那份 `Arc` 一 live，
    /// socket 就还不会关（那不是产品缺陷，是 `Arc` 的语义），本用例要测的正是「没人持着
    /// 这条连接时，它确实被关掉了」。
    #[test]
    fn retiring_still_closes_the_socket_when_the_unsubscribe_step_panics() {
        let dir = tempfile::Builder::new()
            .prefix("yf_loop_retire_")
            .tempdir()
            .unwrap();
        let (mut lp, shared, mut client) = solo_loop(dir.path());
        let fd = *lp.conns.keys().next().unwrap();
        lp.sub_fault = true;
        let before = loop_panics();

        lp.retire_fd(fd);
        lp.sub_fault = false;

        assert!(
            loop_panics() > before,
            "the swallowed unsubscribe panic must be counted, not hidden"
        );
        assert!(!lp.conns.contains_key(&fd));
        assert!(!locked(&shared.conns).contains_key(&fd));
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut sink = [0u8; 8];
        let e = client
            .read(&mut sink)
            .expect_err("the socket must be closed even though the unsubscribe step blew up");
        assert_eq!(e.kind(), io::ErrorKind::ConnectionReset);
    }

    /// 一只 fd 背后面那个文件的身份（`(st_dev, st_ino)`）。`fstat` 失败（号码已关）就
    /// 没有身份可比。对 socket 与 epoll 实例同样适用：两者在内核里都是可 stat 的对象。
    fn identity(fd: RawFd) -> Option<(u64, u64)> {
        let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
        if unsafe { libc::fstat(fd, &mut st) } == 0 {
            Some((st.st_dev, st.st_ino))
        } else {
            None
        }
    }

    /// 这只号码现在是不是仍指回 `was`。被复用成别的对象时答 `false`——而那正是本用例
    /// 要的判据形状。用「号码空不空」（`fcntl(F_GETFD)`）则不行：376 条用例并行跑时，
    /// 刚释放的号会在几微秒里被别的测试占走（实测撞响过一次），而号码被占走与新号
    /// 撞上都只会让 `fstat` 给出另一个身份，不会假报成「仍是我们那只」。
    fn is_still(fd: RawFd, was: &(u64, u64)) -> bool {
        identity(fd) == Some(*was)
    }

    /// [`StartFds`] 是 `EventLoop::new` 唯一的失败收回入口，所以它必须把**取到的每一只**
    /// 都关掉：少关一只，就是每次启动失败永久少一只 fd。
    #[test]
    fn the_start_guard_closes_every_fd_it_took() {
        let mut pipe = [0 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (ep, listen) = (pipe[0], pipe[1]);
        let (e_id, l_id) = (
            identity(ep).expect("the fixture pipe is statable"),
            identity(listen).expect("the fixture pipe is statable"),
        );

        drop(StartFds { ep, listen });
        assert!(
            !is_still(ep, &e_id),
            "the guard left the epoll fd behind on a failed start"
        );
        assert!(
            !is_still(listen, &l_id),
            "the guard left the dup'd listener behind: it keeps holding the port"
        );

        // `disarm` 是成功路径：它必须交出而非关掉。
        assert_eq!(unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (k, l) = StartFds {
            ep: pipe[0],
            listen: pipe[1],
        }
        .disarm();
        let (k_id, l_id2) = (identity(k), identity(l));
        assert!(
            k_id.is_some() && l_id2.is_some(),
            "disarm must not close what it handed over"
        );
        let _ = unsafe { libc::close(k) };
        let _ = unsafe { libc::close(l) };
    }

    /// 生产路径上的那一半：`EventLoop::new` 在**最后一步**注册失败时，真的要把已经交出
    /// 的 listener fd 还回去。注入方式是真号码失效——把 `wake_fd` 递成 `-1`，`epoll_ctl`
    /// 必然 `EBADF`，而前两步都已经拿到了 fd。`ep` 那一只在上面那个用例里钉。
    #[test]
    fn a_loop_that_fails_to_register_gives_the_listener_fd_back() {
        let dir = tempfile::Builder::new()
            .prefix("yf_loop_fdback_")
            .tempdir()
            .unwrap();
        let (raw, _stop) = super::super::server_ext::test_rt_stoppable(dir.path());
        let shared = Arc::new(Shared {
            conns: Mutex::new(HashMap::new()),
            dirty: (0..LOOPS).map(|_| Mutex::new(Vec::new())).collect(),
            wakes: Vec::new(),
            next_id: AtomicU64::new(1),
            pool: Pool {
                tx: Vec::new(),
                rr: AtomicU64::new(0),
            },
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let listen_fd = listener.as_raw_fd();
        let id = identity(listen_fd).expect("the fixture listener is statable");

        // `EventLoop` 没有 `Debug`（它握着裸 fd 与运行时），所以拿不上 `expect_err`。
        let e = match EventLoop::new(listener, false, 0, -1, shared, Arc::new(raw)) {
            Ok(_) => panic!("a -1 wake fd cannot be registered"),
            Err(e) => e,
        };
        assert_eq!(e.raw_os_error(), Some(libc::EBADF));
        assert!(
            !is_still(listen_fd, &id),
            "the failed start kept the dup'd listener open: it goes on holding the port"
        );
    }

    /// 记账纪律：计数只有一个入口（[`note_loop_panic`]），所以日志里的 `caught #<n>`
    /// 就是计数器值本身。与 `ADR-0009` 对 `framePanics`、`ADR-0010` 对 `fdRefusals` 要求的
    /// 是同一件事。
    ///
    /// 「至少 +1」而不是「恰好 +1」：本枚计数器是进程量，而同进程并行的其他几条循环用例
    /// 也在加它（与 [`FRAME_PANICS`] 那几条用例同一条纪律）。能断死的只有「只有一个入口」
    /// 这一件：那由编译器保证——没有其他写 `LOOP_PANICS` 的地方。
    #[test]
    fn each_loop_panic_moves_the_counter_it_is_logged_under() {
        let payload: Box<dyn Any + Send> = Box::new("one step blew up");
        let a = note_loop_panic("read", Some(7), "connection dropped", payload);
        let b = note_loop_panic(
            "sweep",
            None,
            "round abandoned",
            Box::new("the sweep blew up"),
        );
        assert!(b > a, "loop ordinals never go backwards");
        assert!(
            loop_panics() >= b,
            "the ordinal handed to the log line must come from the same counter `store.info` reports"
        );
    }

    /// 端到端：真循环 + 真 worker 池 + 真 socket，循环线程自己炸一次之后，平面照服。
    ///
    /// 与 `the_plane_keeps_serving_after_one_connection_panics` 的区别正在「谁的线程」：
    /// 那一条测的是 worker 侧（`guarded`），这一条的注入点在循环侧的 `on_readable` 里，
    /// 所以它钉的是层 1 的闸加「循环没退出」。最后那个 `join().unwrap()` 是关键：线程
    /// 带 panic 退出会让 `join` 返回 `Err`，那时 unwrap 自己就FAIL。
    #[test]
    fn the_plane_keeps_serving_after_the_loop_itself_panics() {
        let dir = tempfile::Builder::new()
            .prefix("yf_loop_plane_")
            .tempdir()
            .unwrap();
        let (raw, stop) = super::super::server_ext::test_rt_stoppable(dir.path());
        let rt = Arc::new(raw);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let step: Step = Arc::new(|_rt, h, _op, _body| {
            h.push(b"pong".to_vec());
            Ok(())
        });
        let joins = spawn(&listener, false, rt.clone(), step).unwrap();
        drop(listener);
        let before = loop_panics();

        LOOP_FAULT.store(1, Ordering::Relaxed);
        let mut bad = TcpStream::connect(addr).unwrap();
        bad.write_all(&frame(LOOP_FAULT_OP, b"")).unwrap();
        bad.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut sink = [0u8; 32];
        loop {
            match bad.read(&mut sink) {
                // FIN 与 RST 都算「这条被收走了」：两者都不是静默挂起。
                Ok(0) => break,
                Ok(n) => panic!(
                    "the connection whose loop step panicked answered {n} bytes; the fault never fired"
                ),
                Err(e) => match e.kind() {
                    io::ErrorKind::ConnectionReset => break,
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => assert!(
                        Instant::now() < deadline,
                        "the panicking connection was never dropped: it neither answered nor closed"
                    ),
                    other => panic!("unexpected failure reading the panicked connection: {other}"),
                },
            }
        }
        LOOP_FAULT.store(0, Ordering::Relaxed);
        // 计数要等：层 1 先把连接收走再写那行诊断（「connection dropped」得在事情真
        // 发生了之后说），所以对端拿到 RST 时，循环可能还没来得及递增。
        let seen = Instant::now() + Duration::from_secs(10);
        while loop_panics() <= before && Instant::now() < seen {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            loop_panics() > before,
            "the loop swallowed a panic without counting it"
        );

        // 循环还活着：新连接能拿答，而且连着两次——第一次可能刚好落在另一条循环上。
        let mut good = TcpStream::connect(addr).unwrap();
        good.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        for i in 0..2 {
            good.write_all(&frame(0x01, b"")).unwrap();
            let n = good
                .read(&mut sink)
                .unwrap_or_else(|e| panic!("healthy request #{i} got no answer: {e}"));
            assert_eq!(&sink[..n], b"pong", "healthy request #{i} went unanswered");
        }

        stop.stop();
        for j in joins {
            j.join()
                .expect("a loop thread died instead of being caught by its gates");
        }
        assert!(
            TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err(),
            "{addr} still accepts connections after the loops returned"
        );
    }

    /// 与 `conn_step` 同形的直调：只少了那一层 `catch_unwind`。基准的 `bare` 臂走它，
    /// 是为了两臂除了闸本身以外逐字节相同（同样是一个泛型 `FnOnce` 的调用，不会被内联
    /// 成不同的形状）。
    fn bare_step<F: FnOnce(&mut EventLoop)>(s: &mut EventLoop, _stage: &str, _fd: RawFd, f: F) {
        f(s);
    }

    /// 参照列（`#[ignore]`，不进板子的断言计数）：循环侧这道闸每事件的净代价。
    ///
    /// 两臂在同一构建里交错取趟：`guarded` 走 [`EventLoop::conn_step`]（一步不炸），
    /// `bare` 走 [`bare_step`]。所以量的是「一层带毒也照跑的 `catch_unwind`」在
    /// 无 panic 路径上的代价，而不是两台机器的差别。数字只与当轮其他读数放在一起才有
    /// 意义，所以不进回归门。
    #[test]
    #[ignore]
    fn the_loop_gate_costs_what_a_clean_step_does_not() {
        let dir = tempfile::Builder::new()
            .prefix("yf_loop_gate_cost_")
            .tempdir()
            .unwrap();
        let (mut lp, _shared, _client) = solo_loop(dir.path());
        let fd = *lp.conns.keys().next().unwrap();
        const N: u32 = 2_000_000;
        let mut g = Vec::new();
        let mut b = Vec::new();
        for pass in 0..3 {
            // 交错取趟：先跑的那一臂不会独占热的分支预测与页表。
            for _ in 0..N {
                lp.conn_step("bench", fd, |s| { std::hint::black_box(&s); });
            }
            let tg = Instant::now();
            for _ in 0..N {
                lp.conn_step("bench", fd, |s| { std::hint::black_box(&s); });
            }
            let guarded = tg.elapsed().as_nanos() as f64 / N as f64;
            for _ in 0..N {
                bare_step(&mut lp, "bench", fd, |s| { std::hint::black_box(&s); });
            }
            let tb = Instant::now();
            for _ in 0..N {
                bare_step(&mut lp, "bench", fd, |s| { std::hint::black_box(&s); });
            }
            let bare = tb.elapsed().as_nanos() as f64 / N as f64;
            let delta = guarded - bare;
            g.push(guarded);
            b.push(bare);
            println!(
                "GATE :: pass{pass} guarded={guarded:.3} ns/event bare={bare:.3} ns/event delta={delta:+.3} ns",
            );
        }
        g.sort_by(|x, y| x.partial_cmp(y).unwrap());
        b.sort_by(|x, y| x.partial_cmp(y).unwrap());
        let d = g[1] - b[1];
        println!(
            "GATE :: SUMMARY guarded={} ns bare={} ns delta={:+} ns (n={N}/趟, 3 趟中位)",
            g[1],
            b[1],
            d,
        );
        // 判据不是「代价小于某个数」而是「代价可分辨」：分辨不出就不必要拿它当门。
        // 中位数必须落在同一量级上，否则这台机器本轮不宜取数（整板还在跑就会把两臂
        // 拉开），这里故意不打 FAIL 而是让读数自己说话。
        assert!(lp.conns.contains_key(&fd), "the bench step must not touch the connection");
    }
}
