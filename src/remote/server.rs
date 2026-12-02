//! The remote data service: a small accept loop that decodes request frames
//! from [`super::client::RemoteBackend`] and executes them against an inner
//! [`StorageBackend`] (typically the on-disk [`crate::backend::local::LocalBackend`]
//! living on the cluster node).
//!
//! This is the server half of the "central cluster stores data, clients mount
//! over the network" topology. One thread per connection; the heavy lifting is
//! the shared `backend`, which is `Send + Sync`.

use super::proto;
use crate::backend::StorageBackend;
use libc::{EACCES, EINVAL, EIO, ENOSYS, EROFS};
use parking_lot::RwLock;
use std::io::{self, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// Arbiter lease granted for a fence claim when the client does not specify one
/// (a bare `[u64 epoch]` OP_FENCE). Kept above the client's renew cadence so a
/// live primary renews comfortably before expiry; the meta-side fail-safe bound
/// (`WITNESS_FENCE_GRACE`) matches, so both sides of the fence agree on one
/// upper bound.
const DEFAULT_LEASE_MS: u64 = 3_000;

/// Arbiter wall clock in ms since the UNIX epoch. It is only ever compared
/// against itself (grant vs expiry, both computed here), so a wall-clock jump
/// shifts both sides together; cross-node safety rests on the standard bounded
/// lease-skew assumption, not on absolute time.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// This node's hostname for the startup banner: data roots carry the SAME
/// paths across machines in typical deployments, so the listen line alone
/// cannot tell which node a log came from. Best-effort: falls back to the
/// `HOSTNAME` env, then `<unknown>`, rather than refusing to start.
fn node_hostname() -> String {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) } == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let h = String::from_utf8_lossy(&buf[..end]).into_owned();
        if !h.is_empty() {
            return h;
        }
    }
    std::env::var("HOSTNAME").unwrap_or_else(|_| "<unknown>".to_string())
}

/// What [`Fence::lease`] should do after reading the token under the SHARED gate:
/// answer straight away (no token change), or upgrade to EXCLUSIVE and drain.
enum Verdict {
    Answer((u64, u64, bool)),
    Promote,
}

/// Monotonic fencing token held by the witness (the `data-server`).
///
/// A node folds its HA epoch in via [`Fence::claim`]; the arbiter hands back the
/// value it held *before* the fold. That `prev` is what makes the verdict
/// unambiguous: `prev < sent` means this node's claim raised the token, so it
/// now holds the highest epoch and may serve; `prev >= sent` means an equal-or-
/// higher epoch was already recorded (a peer won, or a tie on the same value),
/// so the caller is fenced and must stand down. Returning `prev` rather than the
/// post-fold `max` is deliberate: with `max` a claim of `E` against an existing
/// `E` is indistinguishable from winning a fresh `E`, which would let two nodes
/// both believe they hold the token.
///
/// When backed by a path the token is persisted (temp-file + fsync + rename) on
/// every *increase*, so a witness restart cannot drop the epoch back to 0 and
/// resurrect a long-deposed primary. Persistence is best-effort: an in-memory
/// max still guards the running process, and a failed write is logged, never
/// silently swallowed as "safe".
///
/// A reader-writer `gate` linearizes admission against promotion. Write-intent
/// ops hold it SHARED across their epoch check AND the backend write, so they
/// run concurrently with each other (no throughput loss); a promotion claim
/// takes it EXCLUSIVE, so it waits for every in-flight write to drain before
/// folding a higher epoch. A RENEW (`sent == cur`) stays SHARED — it moves no
/// token, so draining for it would only stall the cluster's routine heartbeats
/// (see [`Fence::lease`]). Because the witness and the storage live in this one
/// process, that drain is exactly what makes a fenced-then-promoted primary's
/// writes never physically overlap a stale epoch's writes on the same object —
/// closing the torn-write window at its implementation root, not just bounding
/// it. The residual (an ex-primary still SERVING until it learns it was fenced)
/// is the promotion-waits-lease-expiry question, which needs a quorum clock and
/// is out of scope for this single-arbiter fence.
pub struct Fence {
    cur: AtomicU64,
    path: Option<PathBuf>,
    /// Serializes the rare persist-on-increase writes across conn threads.
    persist: Mutex<()>,
    /// Drain gate: shared for write-intent ops (check+write), exclusive for a
    /// promotion claim. See the type docs.
    gate: RwLock<()>,
    /// Arbiter-side monotonic clock (ms since UNIX epoch) at which the CURRENT
    /// token holder's lease expires. A promotion (strictly higher epoch) is
    /// granted only after this instant passes, so two nodes can never hold a
    /// live lease at once — the non-overlap that lets a primary trust a locally
    /// cached lease instead of re-proving at the arbiter before every write.
    /// Advanced/refreshed only under `gate`, so it is consistent with `cur`.
    lease_until_ms: AtomicU64,
}

impl Fence {
    /// Volatile token, resets to 0 on restart — used by tests and any data-server
    /// started without a fence store path.
    pub fn new_in_memory() -> Self {
        Self {
            cur: AtomicU64::new(0),
            path: None,
            persist: Mutex::new(()),
            gate: RwLock::new(()),
            lease_until_ms: AtomicU64::new(0),
        }
    }

    /// Persistent token backed by `path`. The stored value is loaded at startup
    /// so it survives a data-server restart; a missing/corrupt file reads as 0.
    pub fn with_store(path: PathBuf) -> Self {
        let init = std::fs::read(&path)
            .ok()
            .and_then(|b| String::from_utf8_lossy(&b).trim().parse::<u64>().ok())
            .unwrap_or(0);
        Self {
            cur: AtomicU64::new(init),
            path: Some(path),
            persist: Mutex::new(()),
            gate: RwLock::new(()),
            // A restarted witness starts with no live lease; the persisted token
            // still fences lower claims, and the first lease request re-grants
            // after the (now-past) zero deadline.
            lease_until_ms: AtomicU64::new(0),
        }
    }

    /// Fold `sent` into the monotonic max and return the value held *before*
    /// this claim (`prev`). See the type docs for the win/fence rule.
    ///
    /// Takes the gate EXCLUSIVELY for the whole fold+persist: a promotion is
    /// linearized AFTER every in-flight write-intent op (which holds the gate
    /// shared across its own check+write) has drained. So once this returns with
    /// a raised token, no lower-epoch write can still be landing on the backend —
    /// the new primary's subsequent writes cannot interleave a stale one.
    pub fn claim(&self, sent: u64) -> u64 {
        let _gate = self.gate.write();
        let prev = self.cur.fetch_max(sent, Ordering::SeqCst);
        if sent > prev {
            if let Some(p) = &self.path {
                self.persist_current(p);
            }
        }
        prev
    }

    /// Acquire the gate SHARED for the duration of a write-intent op's epoch
    /// check AND its backend dispatch. Concurrent writes stay parallel; a
    /// [`Fence::claim`] cannot slip between the check and the write.
    pub fn write_gate(&self) -> parking_lot::RwLockReadGuard<'_, ()> {
        self.gate.read()
    }

    /// Lease-aware claim: fold `sent` into the monotonic token AND hold a
    /// time-bounded, NON-OVERLAPPING lease of `ttl_ms` for the resulting holder.
    /// Returns `(prev, granted_until_ms, granted)`, same tuple as before.
    ///
    /// Rules:
    /// - `sent < cur` (stale) and `sent == cur` (renew) are decided under the gate
    ///   SHARED (upgradable read); only a real PROMOTION takes it EXCLUSIVE.
    /// - `sent > cur` (promotion): grant ONLY if no live incumbent lease blocks
    ///   it — `cur == 0` (cold start) or the arbiter clock is already at/past
    ///   `lease_until_ms`. Otherwise refuse (`granted = false`) and hand back the
    ///   incumbent's expiry so the caller knows how long to wait. This is the
    ///   non-overlap guarantee: the arbiter physically cannot hand a lease to a
    ///   second node while the first is live, so a holder can trust a locally
    ///   cached lease instead of re-proving per write.
    ///
    /// Why the renew must NOT drain: a live primary re-claims its epoch at every
    /// witness once per `REPL_INTERVAL` (500 ms), and each of those is a
    /// `sent == cur` call. Taking the EXCLUSIVE gate for them meant every routine
    /// heartbeat had to wait for all in-flight data-plane writes to land before
    /// answering — a periodic, cluster-wide write stall whose length was the
    /// slowest open write on the node. The token does not move on a renew, so
    /// there is nothing for a write to be linearized against: the shared gate
    /// still excludes a concurrent promotion (which needs EXCLUSIVE), so `cur`
    /// cannot move between our load and our store, and two concurrent renews
    /// both extend their own epoch, which is idempotent. A promotion keeps the
    /// full drain, and still persists the advanced token before answering.
    pub fn lease(&self, sent: u64, ttl_ms: u64) -> (u64, u64, bool) {
        let gate = self.gate.upgradable_read();
        match self.decide(&gate, sent, ttl_ms) {
            // Non-promotion verdicts need no drain: answer under the shared gate.
            Verdict::Answer(v) => v,
            Verdict::Promote => {
                // Upgrading instead of drop-then-write keeps us first in line: no
                // peer promotion can fold a different epoch between reading `cur`
                // here and taking the gate exclusively (other readers cannot
                // promote, they would need the same exclusive gate). `promote`
                // re-reads anyway, which costs nothing and keeps it correct alone.
                let _gate = parking_lot::RwLockUpgradableReadGuard::upgrade(gate);
                self.promote(sent, ttl_ms)
            }
        }
    }

    /// The `sent <= cur` half of [`Fence::lease`] — no token change, so no drain.
    /// `_gate` is only carried to make the holding of the shared lock explicit at
    /// the call site; it is what excludes a concurrent [`Fence::promote`].
    fn decide(
        &self,
        _gate: &parking_lot::RwLockUpgradableReadGuard<'_, ()>,
        sent: u64,
        ttl_ms: u64,
    ) -> Verdict {
        let cur = self.cur.load(Ordering::SeqCst);
        if sent > cur {
            return Verdict::Promote;
        }
        let held_until = self.lease_until_ms.load(Ordering::SeqCst);
        if sent < cur {
            return Verdict::Answer((cur, held_until, false));
        }
        let until = now_ms() + ttl_ms;
        self.lease_until_ms.store(until, Ordering::SeqCst);
        Verdict::Answer((cur, until, true))
    }

    /// The `sent > cur` half, run under the EXCLUSIVE gate: drain in-flight
    /// writes, enforce non-overlap, fold, persist, then grant.
    fn promote(&self, sent: u64, ttl_ms: u64) -> (u64, u64, bool) {
        let now = now_ms();
        let cur = self.cur.load(Ordering::SeqCst);
        let held_until = self.lease_until_ms.load(Ordering::SeqCst);
        if sent < cur {
            return (cur, held_until, false);
        }
        if sent == cur {
            // A concurrent promotion already folded our epoch: this is a renew.
            let until = now + ttl_ms;
            self.lease_until_ms.store(until, Ordering::SeqCst);
            return (cur, until, true);
        }
        if cur != 0 && now < held_until {
            return (cur, held_until, false);
        }
        let prev = self.cur.fetch_max(sent, Ordering::SeqCst);
        let until = now + ttl_ms;
        self.lease_until_ms.store(until, Ordering::SeqCst);
        if sent > prev {
            if let Some(p) = &self.path {
                self.persist_current(p);
            }
        }
        (prev, until, true)
    }

    /// Current held token (no fold). Read on the data-plane hot path to gate
    /// write-intent ops against a stale epoch, and by diagnostics/tests.
    pub fn peek(&self) -> u64 {
        self.cur.load(Ordering::SeqCst)
    }

    fn persist_current(&self, path: &PathBuf) {
        // Hold the lock AND sample `cur` under it: write the authoritative
        // monotonic max, not this call's `sent`. Persisting `sent` could let a
        // concurrent higher claim land first and then be overwritten by this
        // lower value, regressing the durable token below an epoch already
        // granted (a deposed primary could then reclaim after a restart).
        // `cur` only rises via fetch_max, so sampling it here yields a value
        // >= every fold that has taken effect.
        let _g = self.persist.lock();
        let v = self.cur.load(Ordering::SeqCst);
        let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
        let r = (|| -> io::Result<()> {
            std::fs::write(&tmp, v.to_string())?;
            std::fs::File::open(&tmp)?.sync_all()?;
            std::fs::rename(&tmp, path)
        })();
        if let Err(e) = r {
            // Honest degrade: the in-memory max still fences within this
            // process; only a restart could lose this last bump. Never claim
            // durability we did not achieve.
            eprintln!("data-server: fence token persist failed ({e}); in-memory max still authoritative for this process");
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

pub struct DataServer {
    listen: String,
    /// Display-only copy of the `--data-dir` list, echoed at startup so an operator
    /// reading one node's log can tell WHICH disks this node serves and on
    /// WHICH host they live — root paths repeat across machines (the same
    /// `/data/gfs1/grove` name exists on several nodes), so a bare listen line
    /// is ambiguous in a multi-node cluster log. Placement itself is decided
    /// by the backend, not here.
    roots: Vec<PathBuf>,
    backend: Arc<dyn StorageBackend>,
    token: String,
    /// Optional per-caller credential gate (`--require-api-key`). When set, every
    /// `OP_OPEN` must present a live key from this store whose scope admits the
    /// mount plane — turning data access into revocable, attributable
    /// credentials instead of one static cluster token. The store is the same
    /// `api_keys.db` the MCP server and `grovefs apikey` manage (see
    /// [`crate::apikeys`]); an empty presentation is simply refused.
    keys: Option<Arc<crate::apikeys::ApiKeyStore>>,
    /// Shared fencing-witness token (HA). Serves two gates: `OP_FENCE` folds a
    /// node's epoch in and echoes the previously-held value, so the data-server
    /// acts as the third arbiter that tells a stale ex-primary to stand down even
    /// when the two meta nodes cannot see each other; and every write-intent
    /// content frame carries the client's epoch, which this token gates directly
    /// — a frame whose epoch lags the held token is refused with `EROFS` before
    /// its bytes reach the backend (see [`handle_conn`]).
    fence: Arc<Fence>,
    /// This node's stable member id, echoed in every `OP_OPEN` ack's `VAL` so a
    /// [`crate::backend::ShardedBackend`] client can pin a logical chunk to WHO
    /// this server is rather than its position in the caller's `--data-servers`
    /// list. Defaults to [`proto::NO_MEMBER_ID`] (started without `--member-id`),
    /// which tells the client to keep placing by list position.
    member_id: u64,
    /// Shared HMAC key for verifying the Data-Access Capability
    /// (`--data-access-key`). `Some` => every `OP_OPEN` must present a capability
    /// minted by a genuine meta-server holding the same key; `None` => data access
    /// is gated by token / api-key alone (the pre-DAC, byte-for-byte behavior).
    /// See [`crate::remote::dac`].
    data_access_key: Option<Vec<u8>>,
}

impl DataServer {
    /// A server that accepts any `OP_OPEN` (empty token) — the original,
    /// LAN-trusted behavior for clients started without a token.
    pub fn new(listen: &str, backend: Arc<dyn StorageBackend>) -> Self {
        Self {
            listen: listen.to_string(),
            roots: Vec::new(),
            backend,
            token: String::new(),
            keys: None,
            fence: Arc::new(Fence::new_in_memory()),
            member_id: proto::NO_MEMBER_ID,
            data_access_key: None,
        }
    }

    /// A server that only serves clients presenting `token` on the `OP_OPEN`
    /// handshake. With a non-empty token, an unauthorized host on the LAN can
    /// no longer read/write arbitrary objects by key (previously the keyspace
    /// was only guarded by the randomness of the object names themselves).
    pub fn with_token(listen: &str, backend: Arc<dyn StorageBackend>, token: &str) -> Self {
        Self {
            listen: listen.to_string(),
            roots: Vec::new(),
            backend,
            token: token.to_string(),
            keys: None,
            fence: Arc::new(Fence::new_in_memory()),
            member_id: proto::NO_MEMBER_ID,
            data_access_key: None,
        }
    }

    /// Additionally require a `grovefs apikey` credential (scope `mount` or
    /// `any`) on every `OP_OPEN`. Independent of the static token: when both
    /// are configured a client must satisfy both, so a leaked cluster token
    /// alone no longer buys access to the keyspace.
    pub fn with_api_keys(mut self, store: crate::apikeys::ApiKeyStore) -> Self {
        self.keys = Some(Arc::new(store));
        self
    }

    /// Back the fencing token with a durable file at `path` (loaded if it
    /// already exists). Called by the data-server CLI so a witness restart does
    /// not zero the epoch and let a deposed primary sneak back in as writer.
    pub fn with_fence_store(mut self, path: PathBuf) -> Self {
        self.fence = Arc::new(Fence::with_store(path));
        self
    }

    /// Record the `--data-dir` list for the startup banner (display only; the
    /// backend already owns the real roots).
    pub fn with_roots(mut self, roots: &[PathBuf]) -> Self {
        self.roots = roots.to_vec();
        self
    }

    /// Set this node's stable `--member-id`, echoed in the `OP_OPEN` ack so a
    /// striping client places chunks by member identity instead of list order.
    /// Members of one striped cluster must use DISTINCT ids; a stripe with any
    /// duplicate (or an id left at the `NO_MEMBER_ID` default) is treated by the
    /// client as positional placement.
    pub fn with_member_id(mut self, id: u64) -> Self {
        self.member_id = id;
        self
    }

    /// Require a Data-Access Capability on every `OP_OPEN`, verified under
    /// `key` (the same secret a `--data-access-key` meta-server signs with).
    /// Independent of the static token and api-key gate: when several are
    /// configured a client must satisfy all of them. This is the data-server
    /// half of refusing to be armed by a rogue meta-server — a caller that
    /// never passed a genuine meta `M_OPEN` has no capability to present and is
    /// turned away (see [`crate::remote::dac`]). Unset keeps behavior
    /// byte-for-byte unchanged.
    pub fn with_data_access_key(mut self, key: Vec<u8>) -> Self {
        self.data_access_key = Some(key);
        self
    }

    /// Blocks forever serving connections.
    pub fn serve(&self) -> io::Result<()> {
        let listener = crate::platform::bind_listener(&self.listen)?;
        println!(
            "data-server listening on {} (host {}, {}, {})",
            self.listen,
            node_hostname(),
            crate::cli_style::plural(self.roots.len(), "data root", "data roots"),
            self.roots
                .iter()
                .map(|r| r.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        if self.keys.is_some() {
            println!("data-server: api-key auth REQUIRED (present `mount --api-key`, minted by `grovefs apikey create --for mount|any`); a revoke closes live connections on the next op");
        }
        if self.data_access_key.is_some() {
            println!("data-server: Data-Access Capability REQUIRED on OP_OPEN (a meta-server started with the same --data-access-key mints it); a client admitted by a different/rogue meta is refused");
        }
        serve_auth_keys(
            listener,
            self.backend.clone(),
            &self.token,
            self.fence.clone(),
            self.keys.clone(),
            self.member_id,
            self.data_access_key.clone(),
        );
        Ok(())
    }
}

/// Accept loop over an already-bound listener (spawns a thread per connection),
/// no access token — the no-auth variant used by tests and single-host setups.
pub fn serve_on(listener: TcpListener, backend: Arc<dyn StorageBackend>) {
    serve_auth_keys(
        listener,
        backend,
        "",
        Arc::new(Fence::new_in_memory()),
        None,
        proto::NO_MEMBER_ID,
        None,
    )
}

/// Accept loop with an access token (`""` disables the check) and a shared
/// fencing-witness token.
pub fn serve_on_auth(
    listener: TcpListener,
    backend: Arc<dyn StorageBackend>,
    token: &str,
    fence: Arc<Fence>,
) {
    serve_auth_keys(
        listener,
        backend,
        token,
        fence,
        None,
        proto::NO_MEMBER_ID,
        None,
    )
}

/// Accept loop that additionally REQUIRES a Data-Access Capability on every
/// `OP_OPEN`, verified under `dac_key` (the `data-server --data-access-key`
/// path). Independent of `token`: when both are set a client must satisfy both.
/// The test/embedded counterpart of the CLI flag; see [`crate::remote::dac`].
pub fn serve_on_dac(
    listener: TcpListener,
    backend: Arc<dyn StorageBackend>,
    token: &str,
    dac_key: Vec<u8>,
) {
    serve_auth_keys(
        listener,
        backend,
        token,
        Arc::new(Fence::new_in_memory()),
        None,
        proto::NO_MEMBER_ID,
        Some(dac_key),
    )
}

/// Accept loop that advertises a stable `member_id` in every `OP_OPEN` ack, so
/// a striping client places chunks by identity. Mirrors [`serve_on`] (no auth,
/// in-memory fence) with the id plumbed through — the test/embedded counterpart
/// of `data-server --member-id`.
pub fn serve_on_member(listener: TcpListener, backend: Arc<dyn StorageBackend>, member_id: u64) {
    serve_auth_keys(
        listener,
        backend,
        "",
        Arc::new(Fence::new_in_memory()),
        None,
        member_id,
        None,
    )
}

/// Accept loop with the full auth surface: an optional static token and an
/// optional per-caller API-key store. `member_id` is echoed in every `OP_OPEN`
/// ack so a striping client can place chunks by identity (see
/// [`DataServer::with_member_id`]); pass [`proto::NO_MEMBER_ID`] for positional
/// placement.
fn serve_auth_keys(
    listener: TcpListener,
    backend: Arc<dyn StorageBackend>,
    token: &str,
    fence: Arc<Fence>,
    keys: Option<Arc<crate::apikeys::ApiKeyStore>>,
    member_id: u64,
    data_access_key: Option<Vec<u8>>,
) {
    let token = token.to_string();
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                // One thread per connection: a half-open peer must not pin it
                // forever — keepalive breaks the blocked read in ~2 min.
                crate::remote::enable_tcp_keepalive(&s);
                let backend = backend.clone();
                let token = token.clone();
                let fence = fence.clone();
                let keys = keys.clone();
                let dac_key = data_access_key.clone();
                thread::spawn(move || {
                    if let Err(e) = handle_conn(s, backend, &token, fence, keys, member_id, dac_key)
                    {
                        // A client hanging up is normal; log only real protocol errors.
                        if e.kind() != io::ErrorKind::UnexpectedEof {
                            eprintln!("conn error: {e}");
                        }
                    }
                });
            }
            Err(e) => eprintln!("accept failed: {e}"),
        }
    }
}

fn handle_conn(
    stream: TcpStream,
    backend: Arc<dyn StorageBackend>,
    token: &str,
    fence: Arc<Fence>,
    keys: Option<Arc<crate::apikeys::ApiKeyStore>>,
    member_id: u64,
    data_access_key: Option<Vec<u8>>,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut reader = BufReader::new(stream.try_clone()?);
    // Keep the stream for writing; reader owns a clone.
    let mut writer = stream;

    // Mandatory handshake before any data-plane op is served. Empty server token
    // accepts any presented one, so clients that never set a secret keep working.
    let (op, body) = proto::recv_request(&mut reader)?;
    if op != proto::OP_OPEN {
        proto::send_response(&mut writer, EIO, 0, &[])?;
        return Ok(());
    }
    let mut i = 0usize;
    let presented = proto::get_key(&body, &mut i).unwrap_or_default();
    // Optional api key appended by newer clients (an old client omits it, which
    // only fails when the server actually demands one — same layout rule as the
    // meta plane's uid field).
    let api_key = proto::get_key(&body, &mut i).unwrap_or_default();
    // Optional Data-Access Capability appended by a DAC-aware client. Only read
    // (and required) when this server runs in verify mode; an old client omits
    // it, and a server without the feature never looks for it.
    let dac = proto::get_key(&body, &mut i).unwrap_or_default();
    if !token.is_empty() && presented != token {
        proto::send_response(
            &mut writer,
            EACCES,
            0,
            b"data-server rejected the access token",
        )?;
        return Ok(());
    }
    // Data-Access Capability gate (`--data-access-key`): a caller must present a
    // capability a genuine meta-server minted, so this node refuses to be armed
    // by a rogue/foreign meta whose clients still hold the (shared) cluster
    // token. Refusal cause goes in the payload as elsewhere, but a forged,
    // missing and expired capability all collapse to one message (probing them
    // apart would be a free oracle) — see [`crate::remote::dac::verify`].
    if let Some(key) = &data_access_key {
        if crate::remote::dac::verify(key, &dac, crate::remote::dac::now_secs())
            != crate::remote::dac::Verdict::Valid
        {
            proto::send_response(
                &mut writer,
                EACCES,
                0,
                b"data-server requires a Data-Access Capability minted by this cluster's meta-server (start that meta-server with the same --data-access-key, and mount against it)",
            )?;
            return Ok(());
        }
    }
    let mut authed: Option<crate::apikeys::AuthedKey> = None;
    if let Some(store) = &keys {
        match store.authenticate_mount(&api_key) {
            Ok(a) => {
                let _ = store.log_call(Some(&a), "data", "OP_OPEN", true, "");
                authed = Some(a);
            }
            Err(e) => {
                // Refuse, and say why in the payload so `mount` prints the actual
                // cause (missing key vs wrong secret vs revoked) instead of EACCES.
                let _ = store.log_call(None, "data", "OP_OPEN", false, &e);
                proto::send_response(&mut writer, EACCES, 0, e.as_bytes())?;
                return Ok(());
            }
        }
    }
    // Handshake ack. `VAL` carries this node's stable member id (`NO_MEMBER_ID`
    // when unconfigured) so a striping client can pin chunk placement to identity
    // instead of the caller's list order.
    proto::send_response(&mut writer, 0, member_id, &[])?; // handshake ack

    // Live-credential re-check: one store lookup per connection per
    // `KEY_RECHECK` window (a control-plane query, off the per-byte hot path),
    // so `grovefs apikey revoke` closes an ESTABLISHED data connection instead
    // of only refusing the next mount — and so does an elapsed `--ttl`, since
    // [`crate::apikeys::ApiKeyStore::live_state`] reports both as not live. The
    // same tick refreshes the key's CURRENT `ro` flag, so `apikey set-ro`
    // hot-swaps content-write verdicts without a reconnect. Only checked when
    // traffic arrives: an idle socket holds no access. The next client op sees
    // the refusal and, because its credential was accepted at setup, tears its
    // mount down cleanly (see [`super::signal_auth_loss`]).
    let mut next_check = std::time::Instant::now() + crate::apikeys::KEY_RECHECK;
    // A read-only key (`apikey create --ro`) may not write content either. The
    // meta plane already gated the tree by view binding; here the object keys
    // are content-addressed and view-agnostic, so the one credential axis the
    // data plane can enforce is read-only — a hard cap that holds even if a
    // client mounted without `-o ro`. EROFS mirrors the fencing gate (a
    // read-only verdict, not an auth loss, so the client keeps its mount).
    // Mutable because the re-check tick above re-reads it from the store.
    let mut key_ro = authed.as_ref().map(|a| a.ro).unwrap_or(false);

    loop {
        let (op, body) = match proto::recv_request(&mut reader) {
            Ok(v) => v,
            Err(e) => {
                // UnexpectedEof = client closed the pool socket; clean exit.
                if e.kind() == io::ErrorKind::UnexpectedEof {
                    return Ok(());
                }
                return Err(e);
            }
        };
        if let (Some(store), Some(a)) = (&keys, &authed) {
            if std::time::Instant::now() >= next_check {
                match store.live_state(&a.id, crate::apikeys::Scope::Mount) {
                    None => {
                        // Name the REAL cause (expired / revoked / re-scoped) rather
                        // than the old blanket "revoked": this sentence is what the
                        // mount prints on stderr and what `apikey calls` stores, and
                        // an expired key is extended, not re-minted.
                        let why = store.dead_reason(&a.id, crate::apikeys::Scope::Mount);
                        let _ = store.log_call(Some(a), "data", "OP_OPEN", false, &why);
                        let _ = proto::send_response(&mut writer, EACCES, 0, why.as_bytes());
                        return Ok(());
                    }
                    // Still live: adopt the CURRENT ro flag (an `apikey set-ro`
                    // lands here, on the same ≤1s tick that carries a revoke).
                    Some(state) => key_ro = state.ro,
                }
                next_check = std::time::Instant::now() + crate::apikeys::KEY_RECHECK;
            }
        }
        // Fencing witness: fold the sender's epoch into the monotonic token and
        // echo back the value held BEFORE this claim (`prev`). Never touches the
        // storage backend; a monotonic CAS (plus optional persist) is all the
        // arbitration needs. Handled before the key-parsing dispatch.
        if op == proto::OP_FENCE {
            let mut fi = 0usize;
            let sender = proto::read_u64(&body, &mut fi).unwrap_or(0);
            let ttl = proto::read_u64(&body, &mut fi).unwrap_or(DEFAULT_LEASE_MS);
            // val = prev (old held token: the fence verdict for the caller);
            // data = [u64 granted_until_ms][u8 granted] carries the lease window.
            let (prev, until, granted) = fence.lease(sender, ttl);
            let mut d = Vec::with_capacity(9);
            d.extend_from_slice(&until.to_be_bytes());
            d.push(u8::from(granted));
            proto::send_response(&mut writer, 0, prev, &d)?;
            continue;
        }
        // Data-plane fencing gate. A write-intent op carries a leading
        // `[u64 epoch]` (the fence token its client learned from the primary).
        // If the arbiter's token is HIGHER, this client is aligned with a
        // since-fenced stale primary, so refuse the content write itself —
        // closing the window a plain write() would otherwise slip through by
        // bypassing the meta-plane gate. Inert while the token is 0 (no witness
        // has claimed), so non-fenced deployments are unaffected. On accept we
        // strip the 8-byte prefix so `dispatch` sees the unchanged body layout.
        //
        // The shared gate is held across BOTH the token check and the backend
        // write, so a concurrent promotion (which takes the gate exclusively)
        // cannot fold a higher epoch between them: an admitted write is
        // linearized entirely before, or entirely after, any promotion. This is
        // what turns "bounded window" into "no torn write" on this node.
        if proto::is_data_write(op) {
            if key_ro {
                proto::send_response(&mut writer, EROFS, 0, &[])?;
                continue;
            }
            if body.len() < 8 {
                proto::send_response(&mut writer, EIO, 0, &[])?;
                continue;
            }
            let epoch = u64::from_be_bytes(body[0..8].try_into().unwrap());
            let _gate = fence.write_gate();
            if fence.peek() > epoch {
                proto::send_response(&mut writer, EROFS, 0, &[])?;
                continue;
            }
            let (status, val, data) = dispatch(&*backend, op, &body[8..]);
            proto::send_response(&mut writer, status, val, &data)?;
            continue;
        }
        let (status, val, data) = dispatch(&*backend, op, &body);
        proto::send_response(&mut writer, status, val, &data)?;
    }
}

/// Execute one operation, returning (errno_status, scalar_value, payload).
fn dispatch(backend: &dyn StorageBackend, op: u8, body: &[u8]) -> (i32, u64, Vec<u8>) {
    // statfs has no key operand, so handle it before the shared key parse.
    if op == proto::OP_STATFS {
        return match backend.statvfs() {
            Ok(s) => {
                let mut d = Vec::with_capacity(56);
                for v in [
                    s.tblocks,
                    s.bfree,
                    s.bavail,
                    s.files,
                    s.ffree,
                    s.bsize,
                    s.namemax as u64,
                ] {
                    d.extend_from_slice(&v.to_be_bytes());
                }
                (0, 0, d)
            }
            Err(e) => (errno(&e), 0, Vec::new()),
        };
    }
    // Batch stat reads N keys from the body itself, so handle before the
    // shared single-key parse (same pattern as OP_STATFS above).
    if op == proto::OP_BATCH_LEN {
        let mut bi = 0usize;
        let count = match proto::read_u32(body, &mut bi) {
            Ok(n) => n as usize,
            Err(_) => return (EIO, 0, Vec::new()),
        };
        // The count is a raw u32 the peer chose, and `count * 8` is allocated
        // eagerly below, so it has to be checked against the bytes that are
        // actually here FIRST: each entry needs at least its 2-byte key prefix,
        // so a larger number is a malformed frame rather than a batch, and
        // honouring it is a one-frame way to make a data-server allocate 34 GiB
        // and abort. Same reasoning as `proto::MAX_FRAME` (and the
        // `(n as usize).min(LIST_LIMIT_MAX)` clamp on `OP_LIST` just below),
        // applied inside the frame. Legitimate `du` asks are bounded by the
        // frame it sent, so this never trims a real batch.
        if count > (body.len() - bi) / proto::MIN_KEY_ENTRY {
            return (EINVAL, 0, Vec::new());
        }
        let mut data = Vec::with_capacity(count * 8);
        for _ in 0..count {
            let k = match proto::get_key(body, &mut bi) {
                Ok(k) => k,
                Err(_) => return (EIO, 0, Vec::new()),
            };
            let sz = backend.len(&k).unwrap_or(0);
            data.extend_from_slice(&sz.to_be_bytes());
        }
        let total: u64 = data
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_be_bytes(*c))
            .sum();
        return (0, total, data);
    }

    // Enumeration is the third op with no single-key operand: the request
    // carries its own cursor, and the response carries a whole page.
    if op == proto::OP_LIST {
        let mut li = 0usize;
        let limit = match proto::read_u32(body, &mut li) {
            Ok(n) => (n as usize).min(crate::backend::LIST_LIMIT_MAX),
            Err(_) => return (EIO, 0, Vec::new()),
        };
        let cursor = match proto::get_key(body, &mut li) {
            Ok(c) => c,
            Err(_) => return (EIO, 0, Vec::new()),
        };
        let cur = if cursor.is_empty() {
            None
        } else {
            Some(cursor.as_str())
        };
        return match backend.list_objects(cur, limit) {
            Ok(page) => {
                let mut d = Vec::with_capacity(4 + page.rows.len() * 72);
                proto::put_u32(&mut d, page.rows.len() as u32);
                for r in &page.rows {
                    proto::put_key(&mut d, &r.key);
                    proto::put_u64(&mut d, r.size);
                    proto::put_u64(&mut d, r.mtime_secs as u64);
                }
                proto::put_key(&mut d, page.next.as_deref().unwrap_or(""));
                (0, page.rows.len() as u64, d)
            }
            // A backend that cannot enumerate says so with a distinct errno
            // rather than a generic EIO: "this node's storage cannot be walked"
            // is a different fact from "the walk failed", and an auditor must
            // refuse to draw a verdict in either case.
            Err(e) if e.kind() == io::ErrorKind::Unsupported => (ENOSYS, 0, Vec::new()),
            Err(e) => (errno(&e), 0, Vec::new()),
        };
    }

    let mut i = 0usize;
    let key = match proto::get_key(body, &mut i) {
        Ok(k) => k,
        Err(_) => return (EIO, 0, Vec::new()),
    };
    // A key becomes a PATH inside every backend (`<root>/blocks/<bucket>/join(key)`),
    // and `join` lets an absolute operand replace the root and a `..` component
    // climb out of it. This is the frame boundary, i.e. the one place a key can be
    // arbitrary, so it is judged against the same rule the local backend applies
    // (`crate::backend::is_object_key`) rather than trusting the client to only
    // ask for keys it was handed. EINVAL and not EACCES: the request does not name
    // something forbidden, it is not a name at all.
    if !crate::backend::is_object_key(&key) {
        return (EINVAL, 0, Vec::new());
    }
    match op {
        proto::OP_CREATE => err_only(backend.create(&key)),
        proto::OP_LEN => match backend.len(&key) {
            Ok(n) => (0, n, Vec::new()),
            Err(e) => (errno(&e), 0, Vec::new()),
        },
        proto::OP_FSYNC => err_only(backend.fsync(&key)),
        proto::OP_REMOVE => err_only(backend.remove(&key)),
        proto::OP_TRUNC => {
            // A missing length field used to default to `0`, so a frame truncated
            // anywhere in the last 8 bytes became "truncate the object to zero
            // bytes" — the request was malformed, the effect was destructive. The
            // same `OP_WRITE` discipline applies here: a field we cannot read is
            // an error, never an operation.
            let new_len = match proto::read_u64(body, &mut i) {
                Ok(n) => n,
                Err(_) => return (EIO, 0, Vec::new()),
            };
            err_only(backend.truncate(&key, new_len))
        }
        proto::OP_READ => {
            let offset = match proto::read_u64(body, &mut i) {
                Ok(o) => o,
                Err(_) => return (EIO, 0, Vec::new()),
            };
            let len = match proto::read_u32(body, &mut i) {
                Ok(n) => n as usize,
                Err(_) => return (EIO, 0, Vec::new()),
            };
            // See `proto::MAX_READ_REQ`: the backend reserves `len` bytes before
            // it has seen the object, so an unbounded u32 ask is a remote
            // allocation request. Refused rather than trimmed — a trimmed answer
            // is a short read, and a short read is EOF to the caller.
            if len > proto::MAX_READ_REQ {
                return (EINVAL, 0, Vec::new());
            }
            match backend.read(&key, offset, len) {
                Ok(data) => {
                    let n = data.len() as u64;
                    (0, n, data)
                }
                Err(e) => (errno(&e), 0, Vec::new()),
            }
        }
        proto::OP_WRITE => {
            let offset = match proto::read_u64(body, &mut i) {
                Ok(o) => o,
                Err(_) => return (EIO, 0, Vec::new()),
            };
            // Remaining bytes are the write payload (avoid one copy).
            let data = &body[i..];
            match backend.write(&key, offset, data) {
                Ok(n) => (0, n as u64, Vec::new()),
                Err(e) => (errno(&e), 0, Vec::new()),
            }
        }
        _ => (ENOSYS, 0, Vec::new()),
    }
}

fn err_only(r: io::Result<()>) -> (i32, u64, Vec<u8>) {
    match r {
        Ok(()) => (0, 0, Vec::new()),
        Err(e) => (errno(&e), 0, Vec::new()),
    }
}

fn errno(e: &io::Error) -> i32 {
    e.raw_os_error().unwrap_or(EIO)
}

#[cfg(test)]
mod tests {
    use super::Fence;
    // The wire-decoding tests below need the dispatcher and its errno imports;
    // the pre-existing `Fence` cases only pulled in the one name they used.
    use super::{dispatch, proto, EINVAL, EIO};
    use std::path::PathBuf;

    /// A fresh claim wins: `prev` (0) < sender, and the token advances.
    #[test]
    fn claim_returns_prev_and_advances() {
        let f = Fence::new_in_memory();
        assert_eq!(f.claim(1), 0); // won: nobody was at/above 1
        assert_eq!(f.claim(2), 1); // won: prev 1 < 2
        assert_eq!(f.peek(), 2);
    }

    /// Re-claiming our own epoch is a monotonic no-op (prev == sent); a primary
    /// holds the top when `prev > mine` is false.
    #[test]
    fn reclaim_is_monotonic_noop() {
        let f = Fence::new_in_memory();
        assert_eq!(f.claim(5), 0);
        assert_eq!(f.claim(5), 5); // prev == 5, token unchanged
        assert_eq!(f.peek(), 5);
    }

    /// The tie the post-fold-max protocol could not distinguish: two nodes at
    /// epoch 4 both promote to candidate 5. The first wins (`prev 4 < 5`); the
    /// second sees `prev == 5` and is fenced. This is exactly what prevents a
    /// double-primary when an arbiter recovers and both halves race to promote.
    #[test]
    fn tie_fences_the_later_claimer() {
        let f = Fence::new_in_memory();
        assert_eq!(f.claim(4), 0); // node holds epoch 4
        let a = f.claim(5); // A promotes to 5
        let b = f.claim(5); // B tries the same 5
        assert!(a < 5, "first claimer of 5 wins (prev {a} < 5)");
        assert!(b >= 5, "second claimer of 5 is fenced (prev {b} >= 5)");
    }

    /// A stale/lower claim can never drag the token backwards.
    #[test]
    fn stale_claim_does_not_regress() {
        let f = Fence::new_in_memory();
        assert_eq!(f.claim(9), 0);
        assert_eq!(f.claim(3), 9); // stale node re-claims 3 -> sees prev 9 (fenced)
        assert_eq!(f.peek(), 9);
    }

    /// Durability: a path-backed token survives a reload (simulating a witness
    /// restart), so a deposed primary cannot reclaim the old low epoch, and the
    /// token never resets to 0.
    #[test]
    fn durable_token_survives_reload() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "grovefs_fence_test_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        {
            let f = Fence::with_store(path.clone());
            assert_eq!(f.claim(7), 0);
        }
        // "Restart": a brand-new Fence reads the persisted value, not 0.
        let f2 = Fence::with_store(path.clone());
        assert_eq!(f2.peek(), 7);
        assert_eq!(f2.claim(7), 7); // stale primary re-claims 7 -> prev 7, not a win
        assert_eq!(f2.claim(3), 7); // lower epoch fully fenced
        let _ = std::fs::remove_file(&path);
    }

    /// The drain gate: a promotion claim must wait until every in-flight
    /// write-intent op (holding the gate shared across its check+write) has
    /// finished before it folds a higher epoch. This is what guarantees a
    /// stale-epoch write can never land on the backend *during* a promotion —
    /// the torn-write window at its implementation root.
    #[test]
    fn claim_drains_inflight_writes_before_promoting() {
        use std::sync::mpsc;
        use std::time::Duration;
        let f = std::sync::Arc::new(Fence::new_in_memory());
        assert_eq!(f.claim(5), 0); // node holds epoch 5

        // Simulate an in-flight write: hold the gate shared, as handle_conn does
        // across its epoch check + backend dispatch.
        let held = f.write_gate();

        // A concurrent promotion runs on another thread and signals completion.
        let (tx, rx) = mpsc::channel::<u64>();
        let f2 = f.clone();
        let promoter = std::thread::spawn(move || {
            let prev = f2.claim(6);
            let _ = tx.send(prev);
        });

        // While the write gate is held, the claim MUST be blocked draining it —
        // it cannot have returned yet.
        assert!(
            rx.recv_timeout(Duration::from_millis(120)).is_err(),
            "promotion must wait for the in-flight write to drain"
        );

        // Release the "write"; now the promotion may proceed.
        drop(held);
        let prev = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("claim proceeds after drain");
        promoter.join().unwrap();
        assert_eq!(prev, 5, "won the fold: prev 5 < 6, token now 6");
        assert_eq!(f.peek(), 6);
    }

    /// Non-overlap is the whole point of the lease: while one holder's lease is
    /// live the arbiter refuses to hand the token to a strictly-higher claimant,
    /// so a primary can trust a locally cached lease instead of re-proving per
    /// write. A same-epoch claim renews; a lower one is fenced.
    #[test]
    fn lease_blocks_overlapping_promotion_until_expiry() {
        let f = Fence::new_in_memory();
        // Cold start: first grant at epoch 5 (cur was 0).
        let (prev, _until, granted) = f.lease(5, 60_000);
        assert_eq!((prev, granted), (0, true), "cold grant at epoch 5");
        assert_eq!(f.peek(), 5);
        // A competing higher epoch is REFUSED while the 5 lease is live — the
        // arbiter cannot have two live holders at once.
        let (prev, _, granted) = f.lease(6, 60_000);
        assert_eq!(
            (prev, granted),
            (5, false),
            "promotion blocked by live lease"
        );
        assert_eq!(f.peek(), 5, "token unchanged by the refused promotion");
        // The holder renews its own epoch: granted, token stays 5.
        let (prev, _, granted) = f.lease(5, 60_000);
        assert_eq!((prev, granted), (5, true), "renew own lease");
        // A stale lower epoch is fenced outright.
        let (prev, _, granted) = f.lease(4, 60_000);
        assert_eq!((prev, granted), (5, false), "stale epoch fenced");
    }

    /// The renew path must NOT drain: a live primary re-claims its own epoch at
    /// every witness once per `REPL_INTERVAL` (500 ms), and each of those is a
    /// `sent == cur` call. Holding the exclusive gate for them meant a routine
    /// heartbeat stalled the node's entire write surface for as long as its slowest
    /// open write. A promotion keeps the drain; a renew and a stale verdict answer
    /// while that same write is still in flight.
    #[test]
    fn lease_renew_answers_without_draining_writes() {
        use std::sync::mpsc;
        use std::sync::Arc;
        use std::time::Duration;
        let f = Arc::new(Fence::new_in_memory());
        assert!(f.lease(5, 0).2, "cold grant at epoch 5");
        // `ttl_ms` is 0 throughout so the lease window never blocks the promotion
        // asserted at the end; the drain behaviour under test is independent of it.

        // An in-flight data-plane write: the SHARED gate, as `handle_conn` holds it
        // across its epoch check plus the backend dispatch.
        let held = f.write_gate();

        let (tx, rx) = mpsc::channel();
        let f2 = f.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f2.lease(5, 0));
        });
        let (prev, _, granted) = rx
            .recv_timeout(Duration::from_millis(300))
            .expect("a same-epoch renew must answer while a write is in flight");
        assert_eq!((prev, granted), (5, true), "renew grants its own epoch");

        let (tx, rx) = mpsc::channel();
        let f3 = f.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f3.lease(4, 0));
        });
        let (prev, _, granted) = rx
            .recv_timeout(Duration::from_millis(300))
            .expect("a stale verdict reads the token, it does not wait for writes");
        assert_eq!((prev, granted), (5, false), "stale epoch fenced");

        // The half that must NOT regress: a real promotion still drains.
        let (tx, rx) = mpsc::channel();
        let f4 = f.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f4.lease(6, 0));
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(120)).is_err(),
            "promotion must still wait for the in-flight write to drain"
        );
        drop(held);
        let (prev, _, granted) = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("promotion proceeds once the write lands");
        assert_eq!((prev, granted), (5, true), "won after the drain");
        assert_eq!(f.peek(), 6);
    }

    /// With a zero-length lease the incumbent expires immediately, so the next
    /// higher claim is granted — demonstrating the expiry path deterministically
    /// without sleeping.
    #[test]
    fn lease_promotes_once_incumbent_expired() {
        let f = Fence::new_in_memory();
        assert!(f.lease(5, 0).2, "cold grant");
        let (prev, _, granted) = f.lease(6, 60_000);
        assert_eq!(
            (prev, granted),
            (5, true),
            "expired lease lets the promote through"
        );
        assert_eq!(f.peek(), 6);
    }

    /// A scratch data backend, unique per test process so parallel `cargo test`
    /// threads cannot collide.
    fn scratch_backend(tag: &str) -> (PathBuf, crate::backend::local::LocalBackend) {
        let mut dir = std::env::temp_dir();
        dir.push(format!("grovefs_wire_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let be = crate::backend::local::LocalBackend::new(&dir).unwrap();
        (dir, be)
    }

    /// H1: `OP_TRUNC` used to read its length with `unwrap_or(0)`, so a frame
    /// whose last 8 bytes were lost became "truncate the object to zero" — a
    /// malformed request turned into a destructive one. A field that cannot be
    /// decoded is now an error, and the object keeps its bytes.
    #[test]
    fn a_short_op_trunc_frame_is_refused_not_applied() {
        use crate::backend::StorageBackend;
        let (dir, be) = scratch_backend("trunc");
        let key = "obj1";
        be.create(key).unwrap();
        be.write(key, 0, b"hello world").unwrap();

        // The well-formed frame still works, so a red run below cannot be
        // blamed on the op being dead in general.
        let mut ok = Vec::new();
        proto::put_key(&mut ok, key);
        proto::put_u64(&mut ok, 5);
        assert_eq!(dispatch(&be, proto::OP_TRUNC, &ok).0, 0);
        assert_eq!(be.len(key).unwrap(), 5);

        // Key present, length field missing: refuse, and change nothing.
        let mut broken = Vec::new();
        proto::put_key(&mut broken, key);
        let (st, _, _) = dispatch(&be, proto::OP_TRUNC, &broken);
        assert_eq!(st, EIO, "a frame with no length field must not be accepted");
        assert_eq!(
            be.len(key).unwrap(),
            5,
            "a refused frame must leave the object alone"
        );

        // A partially present length field (3 of 8 bytes) is equally refused.
        let mut torn = broken.clone();
        torn.extend_from_slice(&[0, 0, 0]);
        assert_eq!(dispatch(&be, proto::OP_TRUNC, &torn).0, EIO);
        assert_eq!(be.len(key).unwrap(), 5);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// H7: the key on the wire becomes a PATH inside the backend
    /// (`<root>/blocks/<bucket>/join(key)`), and `join` honours an absolute operand
    /// and a `..`. The frame decoder is where a client-controlled name arrives, so
    /// it is where the single-component rule is enforced — with EINVAL, because the
    /// request is not a name at all rather than a name the server denies.
    #[test]
    fn a_key_that_escapes_the_bucket_is_refused_at_the_frame() {
        use crate::backend::StorageBackend;
        let (dir, be) = scratch_backend("keyshape");
        let victim = std::env::temp_dir().join(format!(
            "grovefs_wire_h7_{}.bin",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&victim);

        for key in ["..", "../../escape", "blocks/aa", victim.to_str().unwrap()] {
            for op in [proto::OP_CREATE, proto::OP_WRITE, proto::OP_REMOVE, proto::OP_LEN] {
                let mut body = Vec::new();
                proto::put_key(&mut body, key);
                proto::put_u64(&mut body, 0);
                proto::put_u32(&mut body, 1);
                let (st, _, _) = dispatch(&be, op, &body);
                assert_eq!(st, EINVAL, "op {op} accepted the key {key:?}");
            }
        }
        assert!(
            !victim.exists(),
            "an absolute key still reached {}",
            victim.display()
        );

        // Control: a real object key answers normally, so a red run above cannot
        // be the op being dead.
        be.create("obj3").unwrap();
        be.write("obj3", 0, b"abcd").unwrap();
        let mut body = Vec::new();
        proto::put_key(&mut body, "obj3");
        let (st, n, _) = dispatch(&be, proto::OP_LEN, &body);
        assert_eq!((st, n), (0, 4));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same discipline on the read path: a frame missing `offset`/`len`
    /// answered as offset 0 / len 0, which handed a caller bytes it never asked
    /// for instead of reporting the framing error.
    #[test]
    fn a_short_op_read_frame_is_refused_not_served() {
        use crate::backend::StorageBackend;
        let (dir, be) = scratch_backend("read");
        let key = "obj2";
        be.create(key).unwrap();
        be.write(key, 0, b"abcdefgh").unwrap();

        let mut ok = Vec::new();
        proto::put_key(&mut ok, key);
        proto::put_u64(&mut ok, 2);
        proto::put_u32(&mut ok, 4);
        let (st, n, data) = dispatch(&be, proto::OP_READ, &ok);
        assert_eq!((st, n, data.as_slice()), (0, 4, &b"cdef"[..]));

        // Drop the length field: no silent `len = 0` empty answer.
        let mut nolen = Vec::new();
        proto::put_key(&mut nolen, key);
        proto::put_u64(&mut nolen, 2);
        let (st, _, _) = dispatch(&be, proto::OP_READ, &nolen);
        assert_eq!(st, EIO, "a read with no length field is a framing error");

        // Drop the offset field too: still refused rather than "read from 0".
        let mut nooff = Vec::new();
        proto::put_key(&mut nooff, key);
        assert_eq!(dispatch(&be, proto::OP_READ, &nooff).0, EIO);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `OP_BATCH_LEN` reserved `count * 8` bytes from a raw u32 the peer chose,
    /// before checking that any keys were sent at all. Four bytes on the wire
    /// therefore asked a data-server to allocate 34 GiB — which is not a slow
    /// request but an abort of the process, taken by anything that cleared the
    /// token gate (and with no `--token`, that is every TCP peer). The declared
    /// count must be one the frame could physically carry.
    #[test]
    fn a_batch_len_count_beyond_the_frame_is_refused_not_allocated() {
        use crate::backend::StorageBackend;
        let (dir, be) = scratch_backend("batchlen");
        be.create("b1").unwrap();
        be.write("b1", 0, b"xyz").unwrap();

        // Control: a real batch answers every key in order, missing ones as 0.
        let mut ok = Vec::new();
        proto::put_u32(&mut ok, 2);
        proto::put_key(&mut ok, "b1");
        proto::put_key(&mut ok, "absent");
        let (st, total, data) = dispatch(&be, proto::OP_BATCH_LEN, &ok);
        assert_eq!((st, total, data.len()), (0, 3, 16));

        // A count with nothing behind it: refused as a framing error. (Before the
        // gate this reached the reserve and answered EIO only after allocating.)
        let mut bogus = Vec::new();
        proto::put_u32(&mut bogus, u32::MAX);
        assert_eq!(dispatch(&be, proto::OP_BATCH_LEN, &bogus).0, EINVAL);

        // One entry declared, zero sent: still EINVAL rather than the EIO the
        // per-key parse would have produced, so the guard is what answered.
        let mut one = Vec::new();
        proto::put_u32(&mut one, 1);
        assert_eq!(dispatch(&be, proto::OP_BATCH_LEN, &one).0, EINVAL);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `OP_READ`'s length field was the same story on the other side of the
    /// 256 MiB frame cap: `LocalBackend::read` builds `vec![0u8; len]` before it
    /// looks at the file, so one frame could make the server allocate and zero up
    /// to 4 GiB for an 8-byte object. Over `proto::MAX_READ_REQ` is refused —
    /// deliberately not trimmed, because a short answer is end-of-file to the
    /// caller and would report an object as ended with bytes still behind it.
    #[test]
    fn an_op_read_beyond_the_protocol_cap_is_refused_not_trimmed() {
        use crate::backend::StorageBackend;
        let (dir, be) = scratch_backend("readcap");
        let key = "obj4";
        be.create(key).unwrap();
        be.write(key, 0, b"abcdefgh").unwrap();

        // Every legitimate ask still lands, up to and including the cap: the
        // chunking client never declares more than READ_CHUNK (1 MiB), and the
        // boundary case proves the cap is inclusive. An ask shorter than the
        // object is served short (that is what a read means); an ask longer is
        // served to EOF.
        for len in [4u32, 1 << 20, proto::MAX_READ_REQ as u32] {
            let mut body = Vec::new();
            proto::put_key(&mut body, key);
            proto::put_u64(&mut body, 0);
            proto::put_u32(&mut body, len);
            let want = (len as usize).min(8);
            let (st, n, data) = dispatch(&be, proto::OP_READ, &body);
            assert_eq!((st, n), (0, want as u64), "an ask of {len} bytes must be served");
            assert_eq!(data, &b"abcdefgh"[..want]);
        }

        // One byte past the cap, and the largest the field can state.
        for len in [proto::MAX_READ_REQ as u32 + 1, u32::MAX] {
            let mut body = Vec::new();
            proto::put_key(&mut body, key);
            proto::put_u64(&mut body, 0);
            proto::put_u32(&mut body, len);
            let (st, n, data) = dispatch(&be, proto::OP_READ, &body);
            assert_eq!((st, n, data.len()), (EINVAL, 0, 0), "{len} bytes is refused");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
