//! The `MetaServer` half of [`crate::remote::meta`]: role/HA state, the
//! central runtime that owns per-view [`MetaEngine`]s, the accept/serve loops,
//! snapshot replication and the control-plane handlers. Gated behind `native`
//! — clients (including the Windows `grovefs-win` mount from the sibling
//! `grovefs-client` repo) compile only
//! [`RemoteMeta`] from the parent module.

use super::*;
use crate::meta::{MetaEngine, MetaStore};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize};

/// One cached physical tree: the engine plus the stamp of its last resolve.
type CachedTree = (Arc<MetaStore>, Arc<AtomicU64>);

/// The physical-tree cache: base view → engine + last-resolve stamp.
type TreeCache = Arc<Mutex<HashMap<String, CachedTree>>>;

/// One cached provider: what a derived view name resolves to, plus its stamp.
type CachedProvider = (Arc<dyn MetaProvider>, Arc<AtomicU64>);

/// The derived-view cache: client-visible name → provider + last-resolve stamp.
type ProviderCache = Arc<Mutex<HashMap<String, CachedProvider>>>;
/// HA role of a meta-server node. `Primary` serves reads + writes and ships
/// snapshots to its `peer`; `Standby` serves reads + event subscriptions from
/// the replicated copy and rejects write-intent ops with [`E_ROFS`]. The
/// *configured* role is only the starting point — the live role in [`HaState`]
/// flips on promotion (standby -> primary) and demotion (ex-primary -> standby).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Primary,
    Standby,
}

impl Role {
    fn as_u8(self) -> u8 {
        match self {
            Role::Primary => 0,
            Role::Standby => 1,
        }
    }
    fn from_u8(v: u8) -> Role {
        if v == 1 {
            Role::Standby
        } else {
            Role::Primary
        }
    }
}

/// Mutable HA coordination shared by the accept loop, the replication sender and
/// the standby's promotion watchdog. `None` wherever HA is unconfigured, which
/// keeps a plain meta-server behaving exactly as before: one authoritative
/// read-write node, no replication, no read-only gate.
struct HaState {
    /// Live role; read per request to gate write-intent ops.
    role: AtomicU8,
    /// Monotonic fencing epoch. A promoted standby bumps it so a recovered,
    /// stale ex-primary can be told to stand down instead of double-writing.
    epoch: AtomicI64,
    /// When the standby last heard a heartbeat from the primary; the watchdog
    /// promotes once this goes stale (primary presumed dead).
    last_peer: Mutex<Instant>,
    /// Local monotonic instant by which this node's arbiter lease is trusted as
    /// exclusive authority. Renewed on every successful lease grant (startup,
    /// promotion, and the replicator tick); set to `now` (expired) whenever we
    /// lose the lease or get fenced. A primary admits a write if this is still in
    /// the future — no arbiter round-trip on the hot path.
    lease_deadline: Mutex<Instant>,
    /// Arbiter re-proof single-flight. `fenced_for_write` runs once per write whose
    /// cached lease has lapsed, so a burst of writes arriving while the arbiters are
    /// slow used to mean one full fan-out PER WRITE — `n` probe threads each, every
    /// one of them holding a meta worker for the whole probe window. The first
    /// arriver takes the slot and does the round-trip; the rest join its verdict on
    /// `proof_cv`. Not a skip: every write is still admitted only on a proof at most
    /// one probe window old.
    proof_running: AtomicBool,
    /// Paired with [`HaState::proof_running`] so a woken follower re-reads the
    /// published verdict rather than the flag (the leader sets role/lease BEFORE it
    /// touches this mutex, which is what makes the check-then-wait raceless).
    proof_mu: Mutex<()>,
    proof_cv: parking_lot::Condvar,
}

impl HaState {
    fn new(initial: Role) -> Arc<Self> {
        Arc::new(Self {
            role: AtomicU8::new(initial.as_u8()),
            epoch: AtomicI64::new(0),
            last_peer: Mutex::new(Instant::now()),
            // No lease yet: the first write (or the startup register) must prove
            // authority at the arbiter before the local fast path is trusted.
            lease_deadline: Mutex::new(Instant::now()),
            proof_running: AtomicBool::new(false),
            proof_mu: Mutex::new(()),
            proof_cv: parking_lot::Condvar::new(),
        })
    }
    fn role(&self) -> Role {
        Role::from_u8(self.role.load(Ordering::SeqCst))
    }
    fn set_role(&self, r: Role) {
        self.role.store(r.as_u8(), Ordering::SeqCst);
    }
    /// True while our cached arbiter lease is still trusted.
    fn lease_valid(&self) -> bool {
        Instant::now() < *self.lease_deadline.lock()
    }
    /// Reset the local lease window after a grant, trimming [`WITNESS_LEASE_SLACK`]
    /// so we stop serving before the arbiter could hand the lease to a peer.
    fn lease_renew(&self) {
        *self.lease_deadline.lock() = Instant::now() + WITNESS_LEASE - WITNESS_LEASE_SLACK;
    }
    /// Drop the lease immediately (fenced / demoted): forces the next write back
    /// through the synchronous arbiter proof.
    fn lease_clear(&self) {
        *self.lease_deadline.lock() = Instant::now();
    }
    /// Release the single-flight slot and wake everyone joined on it. Takes
    /// `proof_mu` around the flag clear so a follower holding that mutex cannot
    /// miss the notification.
    fn proof_done(&self) {
        let _g = self.proof_mu.lock();
        self.proof_running.store(false, Ordering::SeqCst);
        self.proof_cv.notify_all();
    }
}

/// Which metadata backend a [`MetaServer`] should drive. The default
/// ([`StoreKind::Sqlite`]) keeps the historical embedded-SQLite path (one db per
/// view under `<base>/meta/`, HA snapshot shipping via `VACUUM INTO`).
/// [`StoreKind::Pg`] routes every view through
/// [`MetaStore::Pg`]/[`crate::pg_store::PgEngine`] against the given libpq-style
/// connection URI; per-view isolation is via a PG schema (`grovefs_v_<hex>`)
/// instead of a separate db. PG deployments rely on PostgreSQL's own
/// replication/logical decoding for durability, so GroveFS-native HA
/// (`--role standby`/`--peer`/`--witness`) is rejected at `serve()` time and
/// [`MetaStore::backup_to_bytes`] reports unsupported for this variant.
///
/// The third kind, behind `--features treedb`, is the EXPERIMENTAL engine
/// (`--meta-store treedb://host:port`): trees live inside a treedb server, and
/// — unlike the PG backend — the CONTROL plane stays in local SQLite under
/// `--meta-dir`, because treedb has no table for view definitions, api keys or
/// web grants yet. That split is what [`StoreKind::control_uri`] encodes;
/// nothing else may assume "not SQLite" means "control lives remote".
#[derive(Clone, Debug)]
pub enum StoreKind {
    Sqlite,
    Pg(String),
    /// `treedb://host:port[,host:port…]` — the parsed address TABLE, resolved
    /// once at `with_store()`. New trees hash across this list; existing trees
    /// resolve by asking every engine (`find_tree_home`), never by recomputing
    /// the hash.
    #[cfg(feature = "treedb")]
    Treedb(Vec<String>),
}

impl StoreKind {
    /// Where the CONTROL plane (api keys, web accounts, view definitions,
    /// placement) lives: `Some(uri)` means shared tables inside that PostgreSQL
    /// store, `None` means the local SQLite files and `meta/views/` under
    /// `--meta-dir`. A treedb backend returns `None` deliberately — the engine
    /// serves trees, not credentials — so every control-plane site keeps working
    /// over a treedb deployment without knowing treedb exists.
    pub(crate) fn control_uri(&self) -> Option<&str> {
        match self {
            StoreKind::Pg(u) => Some(u.as_str()),
            StoreKind::Sqlite => None,
            #[cfg(feature = "treedb")]
            StoreKind::Treedb(_) => None,
        }
    }

    /// Backend name as the startup banner states it. Lower-case, stable, and
    /// argument-free on purpose: the URI is NEVER part of this, because a
    /// `postgres://user:pw@host/db` URI embeds a credential and the banner goes
    /// to stdout, which on a systemd deployment lands in the journal — a
    /// world-readable log. Operators who need the URI have it in their own
    /// command line / unit file already.
    pub(crate) fn backend_name(&self) -> &'static str {
        match self {
            StoreKind::Sqlite => "sqlite",
            StoreKind::Pg(_) => "postgres",
            #[cfg(feature = "treedb")]
            StoreKind::Treedb(_) => "treedb",
        }
    }

    /// Where a view's tree physically lives under this backend, in the one line
    /// an operator needs when the banner's `base` path is misleading — under
    /// SQLite `base` is the tree's home, under the others it is a config-only
    /// directory holding nothing but view definitions and logs. A `file:`
    /// registry names itself (a PATH, never a credential).
    pub(crate) fn backend_layout(&self) -> String {
        match self {
            StoreKind::Sqlite => "one db file per view under <base>/meta/".to_string(),
            StoreKind::Pg(u) if u.starts_with("file:") => format!(
                "one schema per view in PostgreSQL; instances from registry {u}; <base> holds no trees"
            ),
            StoreKind::Pg(_) => {
                "one schema per view in PostgreSQL; <base> holds no trees".to_string()
            }
            #[cfg(feature = "treedb")]
            StoreKind::Treedb(_) => {
                "one tree per view in a treedb server (a comma-list --meta-store places new trees on the least-loaded writable instance, existing ones resolve by engine listing); <base> holds definitions and keys only"
                    .to_string()
            }
        }
    }
}

/// The `storage` block of `store.info`: what the backend is, which instances
/// exist, and where each view is placed.
///
/// Only a PostgreSQL book and a comma-list `--meta-store treedb://a,b` have more
/// than one entry; SQLite is one embedded store, and a single treedb URI names
/// one instance. What every arm ships is what the deployment ACTUALLY addresses,
/// so the page never draws a grid the operator does not run.
///
/// URIs are returned VERBATIM (credentials included): `store.info` is
/// Super-only, and this page exists so an operator can verify the real
/// connection string. `redact_uri` still guards logs, refusals and the CLI.
///
/// `managed` says whether the console may EDIT this registry: true only for
/// the spec `serve()` adopted to `<base>/instances.conf` — an operator-owned
/// `file:` registry (or a bare inline spec that was never adopted, e.g. on a
/// node whose start refused) stays read-only to the storage page.
///
/// The treedb arm also hands back the tree census its ONE sweep counted, so
/// `store.info` cannot answer "how many base views" from a second walk of the
/// engines that disagrees with the instance cards below it — and so a dark engine
/// degrades that count into a labelled lower bound instead of failing the whole
/// snapshot, which is the page an operator opens DURING that outage.
struct StorageReport {
    snap: serde_json::Value,
    /// treedb only: `(every tree name a serving engine reported, the serving
    /// addresses that did not answer)`. `None` on SQLite and PG, whose tree list
    /// comes from the control store rather than from an engine an outage can
    /// silence.
    trees: Option<(Vec<String>, Vec<String>)>,
}

fn storage_snapshot(store: &StoreKind, base: &Path) -> StorageReport {
    use serde_json::json;
    let managed = match store {
        StoreKind::Pg(spec) => crate::pg_store::is_managed_spec(spec, base),
        _ => false,
    };
    match store {
        StoreKind::Pg(spec) => match crate::pg_store::instance_report(spec) {
            Ok(report) => StorageReport {
                snap: json!({
                "backend": "postgres",
                "instances": report
                    .instances
                    .iter()
                    .map(|i| json!({
                        "name": i.name,
                        "control": i.control,
                        "uri": i.uri,
                        "placedViews": i.placed_views,
                    }))
                    .collect::<Vec<_>>(),
                "placement": report.placement,
                "instanceError": report.error,
                // The storage page's CRUD affordance, and the staged control
                // handover (a `@control-pending=` line) if one is waiting
                // for the next start.
                "managed": managed,
                "pendingControl": crate::pg_store::pending_control_note(base),
                }),
                trees: None,
            },
            // An unreadable registry still names the deployment: keep one row
            // from the raw spec so the page renders and the error is visible.
            Err(e) => StorageReport {
                snap: json!({
                "backend": "postgres",
                "instances": [{
                    "name": "postgres",
                    "control": true,
                    "uri": spec,
                    "placedViews": null,
                }],
                "placement": {},
                "instanceError": e,
                "managed": managed,
                "pendingControl": null,
                }),
                trees: None,
            },
        },
        StoreKind::Sqlite => StorageReport {
            snap: json!({
            "backend": "sqlite",
            "instances": [{
                "name": "local",
                "control": true,
                "uri": null,
                "placedViews": null,
            }],
            "placement": {},
            "instanceError": null,
            "managed": false,
            "pendingControl": null,
            }),
            trees: None,
        },
        #[cfg(feature = "treedb")]
        StoreKind::Treedb(addrs) => {
            // treedb's registry lists every ROUTED address (a comma-list
            // --meta-store spreads new trees across them by load; reads resolve
            // per engine). No row is `control` (the control plane is local
            // SQLite); a row whose address is in the serving set is `serving`
            // (this server's trees).
            //
            // ONE sweep answers rows and ledger together, and it is parallel:
            // the serial per-row `list_views` this replaces meant a registry row
            // pointing at a black-holed host stalled the whole snapshot for the
            // full connect timeout, and the page would have shown a count that
            // contradicted the ledger.
            let (rows, ledger) = crate::treedb_store::storage_census(base, addrs);
            // The same view -> instance-name map PG ships, so the console's
            // generic "which instance holds this view" path and treedb's own
            // `viewNames` lookup cannot ever disagree.
            let mut placement = serde_json::Map::new();
            // A replica's listing is its primary's shadow, so it must not answer
            // "where does view X live" — and the first writable row wins rather
            // than the last, because the standby is usually listed after the
            // primary it copies (`find_tree_home` resolves the same way).
            for r in rows
                .iter()
                .filter(|r| r.serving && r.load.reachable && !r.load.replica)
            {
                if let Some(n) = &r.name {
                    for v in &r.load.names {
                        placement
                            .entry(v.clone())
                            .or_insert_with(|| serde_json::Value::String(n.clone()));
                    }
                }
            }
            // The census the rest of `store.info` reports as `views`: names from
            // the SERVING set only (an inventory row is another deployment's
            // tree), deduped exactly as `view list --physical` dedupes. A
            // replica's names are its primary's, so they fold in rather than
            // double the count.
            let mut trees: Vec<String> = Vec::new();
            for r in rows.iter().filter(|r| r.serving && r.load.reachable) {
                for v in &r.load.names {
                    if !trees.contains(v) {
                        trees.push(v.clone());
                    }
                }
            }
            trees.sort();
            let down: Vec<&str> = ledger.unreachable.iter().map(|s| s.as_str()).collect();
            StorageReport {
                snap: json!({
                "backend": "treedb",
                "instances": rows
                    .iter()
                    .map(|r| {
                        // An unreadable engine reports NO count, not zero: "0
                        // trees" and "could not ask" are different facts, and the
                        // page must not turn an outage into an empty instance.
                        let known = r.load.reachable;
                        json!({
                            "name": r.name,
                            "control": false,
                            "serving": r.serving,
                            "uri": format!("treedb://{}", r.addr),
                            "placedViews": known.then(|| r.load.trees() as usize),
                            "viewNames": known.then(|| r.load.names.clone()),
                            // What the balancer actually reads before picking a
                            // home, shipped per row so an operator can see WHY a
                            // new tree went where it went.
                            "reachable": known,
                            "replica": r.load.replica,
                            "nodes": known.then_some(r.load.nodes),
                            "writes": known.then_some(r.load.writes_total),
                        })
                    })
                    .collect::<Vec<_>>(),
                "placement": placement,
                "instanceError": if down.is_empty() {
                    serde_json::Value::Null
                } else {
                    serde_json::Value::String(format!(
                        "{} serving treedb address(es) did not answer: {} — their tree counts are unknown, not zero",
                        down.len(),
                        down.join(", ")
                    ))
                },
                // The ledger: which trees have a home this server can NAME, and
                // the four distinct ways one can not. Buckets are disjoint by
                // construction (see `TreedbLedger`).
                "ledger": json!({
                    "placedTrees": ledger.placed_trees,
                    "unnamedHome": ledger.unnamed_home,
                    "offServing": ledger.off_serving,
                    "unreachable": ledger.unreachable,
                    "duplicates": ledger.duplicates,
                }),
                // Server-owned registry (a single --meta-store has no operator
                // file to own), so the storage page may EDIT it; the two caveats
                // below are what the panel must surface next to every card.
                "managed": true,
                "pendingControl": null,
                "experimental": true,
                "controlPlane": "local SQLite",
                "routingNote": format!(
                    "treedb places new trees on the least-loaded writable engine among {} serving address(es); other entries are inventory, not placement targets",
                    addrs.len()
                ),
                }),
                trees: Some((trees, ledger.unreachable.clone())),
            }
        }
    }
}

/// Everything a connection thread needs to serve a node. Wrapped in `Arc` so the
/// accept loop hands one to each spawned thread and the HA background threads
/// share the same cache / role / peer view.
///
/// `pub(super)` only because the sibling [`epoll`] module names it in its step-function
/// signature; nothing outside `remote::meta` can see it.
pub(super) struct MetaRuntime {
    base: PathBuf,
    /// The shutdown flags this process's accept loops and sweeper poll; see
    /// [`ServerStop`] and [`MetaServer::stop_handle`].
    stop: ServerStop,
    token: String,
    /// Shared HMAC key for minting the Data-Access Capability
    /// (`--data-access-key`). `Some` => every accepted `M_OPEN` ships a
    /// capability the client must replay on its data-plane `OP_OPEN`; `None` =>
    /// the ack carries none and the data plane is gated by token / api-key
    /// alone (byte-for-byte unchanged). See [`crate::remote::dac`].
    data_access_key: Option<Vec<u8>>,
    /// Capability lifetime in seconds; `0` = never expires. See
    /// [`Self::data_access_key`] and [`crate::remote::dac`].
    data_access_ttl: u64,
    /// Per-caller credential gate for `M_OPEN` and live sessions; `None` keeps
    /// the static-token/LAN-trusted behavior byte-for-byte.
    keys: Option<Arc<crate::apikeys::ApiKeyStore>>,
    /// base view → (physical engine, last-resolve ms stamp). Engines are
    /// opened lazily by [`store_for`] and retired by the idle sweeper
    /// ([`evict_idle`]) once neither a mounted session nor recent traffic
    /// pins them; under the PG backend eviction is what releases the
    /// per-view pooled connections back to `max_connections`.
    cache: TreeCache,
    subs: Subscribers,
    ha: Option<Arc<HaState>>,
    peer: Option<String>,
    /// Invalidation events a primary has produced but not yet relayed to the
    /// standby; drained by the replicator each cycle and shipped as `M_FORWARD`.
    /// Drained/broadcast on the standby side to its own subscribers.
    forward: Mutex<Vec<(String, Vec<Event>)>>,
    /// Opt-in synchronous replication (L2). When set, every committed mutating
    /// op on the primary blocks until the standby has durably renamed the
    /// pushed snapshot and ACKed. RPO drops from ~`REPL_INTERVAL` to 0 for
    /// those ops; write latency gains ~one control-channel round-trip plus a
    /// `VACUUM INTO` fsync. Network partitions/overruns degrade to async with
    /// a warn (never lie about RPO).
    sync_repl: bool,
    /// Serializes sync-repl pushes onto one control socket: concurrent write
    /// ops queue here so a single request/response sequence stays coherent
    /// (the standby echoes ACK per frame; interleaving would corrupt framing).
    standby_push: Mutex<()>,
    /// Fencing witness address(es): a comma-separated list of `data-server`
    /// `host:port` arbiters, `None` when unset. When present, the promotion
    /// watchdog and the replicator consult them as a MAJORITY quorum
    /// ([`witness_quorum`], [`quorum_size`]) and FAIL SAFE if they cannot form a
    /// lease quorum (primary self-demotes, standby refuses to promote). A primary
    /// holds a time-bounded LEASE at each arbiter ([`WITNESS_LEASE`]), renewed in
    /// the replicator tick, and admits a mutating op from a cheap local lease check
    /// rather than re-proving at the arbiters on every write
    /// ([`MetaRuntime::fenced_for_write`]): a grant is authoritative only once a
    /// strict majority hold it, and each arbiter refuses overlapping leases, so a
    /// majority lease is itself proof of exclusive authority, and the double-write
    /// window is bounded by the lease safety margin, not by write frequency. Losing
    /// a minority of arbiters neither freezes writes (a quorum is still reachable)
    /// nor resurrects a stale primary (a quorum still fences it); `N=1` behaves
    /// exactly as a single witness used to.
    /// The meta gate alone cannot stop content bytes: `fs_impl::write` lands on
    /// the storage backend before the debounced meta touch, so the DATA plane is
    /// fenced independently — clients stamp their epoch onto write-intent frames
    /// and the witness data-server refuses a stale one. The data-server holds the
    /// fence check and the backend write atomically against a promotion (a claim
    /// drains in-flight writes), so a stale-epoch write can never land
    /// concurrently with the new primary's: content torn-writes are closed on the
    /// arbiter node, not merely bounded (see [`crate::remote::server`]'s data-plane gate
    /// and [`crate::remote::client::RemoteBackend`]).
    witness: Option<String>,
    /// Pre-shared key that authenticates the HA control channel (`--ha-peer-key`,
    /// set on BOTH halves). When present, every `M_PING` / `M_PUSH` / `M_FORWARD`
    /// body carries an HMAC-SHA256 tag over `op || body` as its last 32 bytes and a
    /// frame that does not verify is refused before one byte of it is interpreted.
    /// When absent the historical shape stands: the first frame's OP CODE is the
    /// only thing that granted `Peer` identity, so any host able to reach the port
    /// could ship an `M_PUSH` snapshot over the standby's view dbs, freeze its
    /// promotion watchdog and inflate its fencing epoch. `Some` holds an
    /// already-expanded MAC subkey (see [`HA_PEER_MAC_DOMAIN`]), never the raw flag
    /// value, so reusing one secret across DAC / join / peer cannot make a tag
    /// valid in two channels.
    ha_peer_key: Option<[u8; 32]>,
    /// Which metadata backend `engine_for` should open against (see
    /// [`StoreKind`]). `Pg(_)` disables the GroveFS-native HA paths by
    /// construction: `serve()` rejects the `--role standby`/`--peer`/`--witness`
    /// flags for a PG store, and sync-repl / replicator ticks never fire.
    store: StoreKind,
    /// The CONTROL plane this node reads view definitions, aliases and forks
    /// through — the SAME store `grovefs view`/`mcp`/`apikey` write to, so a
    /// mount resolves against one system of record. Under
    /// [`StoreKind::Sqlite`] it is the local `<base>/meta/views/*.layout` file
    /// directory; under [`StoreKind::Pg`] it is the shared `grovefs_control`
    /// schema (definitions live in PG, not on any node's disk). Physical trees
    /// still open through [`store_for`] per [`StoreKind`]; only the
    /// definition/alias/fork/hot-reload-ticket reads are routed here.
    control: Arc<dyn crate::mcp::ControlStore>,
    /// Server-side **derived views**: client-visible name → resolved provider
    /// (the physical `MetaStore` itself, or a [`LayoutMeta`] lens over another
    /// store's tree, defined by the control store's `<name>` definition). The
    /// cache the wire loop dispatches against. Each entry carries the same
    /// last-resolve stamp as [`MetaRuntime::cache`]: a busy lens over a base
    /// keeps the WHOLE base group resident, so eviction only fires when the
    /// physical tree and every derived name on it have gone idle together.
    views: ProviderCache,
    /// Derived view name → physical base view name. Physical views map to
    /// themselves, so subscribers and snapshot pushes can always resolve the
    /// tree a name actually reads. Populated by [`view_provider`].
    bases: Arc<Mutex<HashMap<String, String>>>,
    /// Derived view name → the control store's content stamp (file
    /// `size:mtime`, PG row write-version `xmin`) of the definition the cached
    /// provider was built from. Presence marks a cache entry as DERIVED, which
    /// lets `view_provider` hot-reload it: an edited definition (different
    /// stamp) evicts the cached lens so live mounts converge on the new shape
    /// without a remount. Physical entries are absent here and never re-checked.
    defs: Arc<Mutex<HashMap<String, String>>>,
    /// Idle window (ms) for the engine sweeper; 0 disables eviction entirely
    /// (entries stay resident for the process lifetime — the pre-sweeper
    /// behavior every existing test relies on).
    engine_idle_ms: u64,
    /// `--audit-retention DUR`, as spelled by the operator; `None` = the audit
    /// table is append-only (the behavior before the flag existed). A Mutex
    /// because `audit.retention.set` changes it at RUNTIME — the reaper
    /// re-reads it every pass, so a new window needs no restart.
    audit_retention: Mutex<Option<String>>,
    /// The account-key store that gates the CONTROL port, when
    /// `--control-listen` is set. Deliberately separate from [`Self::keys`]: the
    /// mount gate (`--require-api-key`) and the governance gate are two
    /// entrances with different credential scopes, and enabling one must never
    /// silently enable the other.
    ctl_keys: Option<Arc<crate::apikeys::ApiKeyStore>>,
    /// The web console's sign-in accounts and their delegation to base views,
    /// built with the control port (same routing rule as [`Self::ctl_keys`]:
    /// control-plane state follows the metadata backend). `None` without a
    /// control port — there is then nothing that can authenticate an actor.
    /// Every governance call re-reads it, so a revoked grant bites on the NEXT
    /// call rather than at the next login.
    web_auth: Option<Arc<crate::webauth::WebAuthStore>>,
    /// Staged-transfer handle → the principal that minted it. A handle is a
    /// file name under `<base>/meta/.xfer/`, and staged dumps are per-tenant
    /// content (one view's whole metadata tree), so a delegated account must
    /// not be able to pull a chunk out of a dump it did not stage — not even by
    /// guessing a handle, which is only `pid` + a timestamp. Entries live as long
    /// as the transfer; [`Self::prune_xfer_owners`] drops the ones whose file is
    /// gone. A restart loses them, which is already true of the staged files
    /// themselves (the reply says so), and an unknown handle is then only
    /// reachable by a super principal.
    xfer_owner: Mutex<HashMap<String, String>>,
    /// Multi-meta-server **view sharding**: the ring this process belongs to, or
    /// `None` when it serves every view itself (the historical deployment).
    /// `Some` makes `M_OPEN` ask the control plane which instance owns the view
    /// and redirect (`E_SHARD`) when it is not this one, and makes the
    /// tree-mutating governance verbs refuse to act on a peer's view instead of
    /// creating a second tree under the same name. See [`super::shard`].
    shard: Option<super::shard::Shard>,
    /// What this instance's placement sweep has already dropped, reported by
    /// `store.info` beside the ring it acts on. See [`SweepStats`].
    sweep: SweepStats,
}

impl MetaRuntime {
    /// True once a [`ServerStop`] handle told this instance to come down. Only
    /// the accept loops, the sweeper and the `serve_runtime` fall-through read
    /// it, and nothing in a production run ever sets it.
    pub(super) fn stopping(&self) -> bool {
        self.stop.is_stopping()
    }

    /// True when someone took a stop handle, which is what licenses the
    /// polling-shaped accept fallback (see [`ServerStop`]).
    fn stop_armed(&self) -> bool {
        self.stop.is_armed()
    }

    /// Effective role: always Primary for a plain (non-HA) node.
    fn role(&self) -> Role {
        self.ha.as_ref().map(|h| h.role()).unwrap_or(Role::Primary)
    }

    /// Drop every cached engine: physical stores, derived-view providers and
    /// the name→base map. Called whenever the on-disk trees or the role change
    /// underneath the cache (HA promote/demote, witness fence, replicated
    /// snapshot install) so the next op re-opens against fresh state.
    fn evict(&self) {
        self.cache.lock().clear();
        self.views.lock().clear();
        self.bases.lock().clear();
        self.defs.lock().clear();
    }

    /// Record that `who` minted the staged-transfer `handle`, and forget the
    /// handles whose staging file is already gone (a client that staged a dump
    /// and never came back for chunk 2 would otherwise leave a row forever).
    /// Pruning here rather than on a timer costs one `stat` per abandoned
    /// transfer, at the moment the map is already being touched.
    fn claim_xfer(&self, handle: &str, who: &str) {
        let mut m = self.xfer_owner.lock();
        if m.len() > 64 {
            let dir = crate::meta::xfer_dir(&self.base);
            m.retain(|h, _| dir.join(h).exists());
        }
        m.insert(handle.to_string(), who.to_string());
    }

    /// Refuse a staged transfer that belongs to a different principal. An admin
    /// (a control-key operator, or a console admin) may reach any handle: the
    /// recovery path "an admin finishes a colleague's stuck import" is worth
    /// more than the isolation between handles, and an admin can read the
    /// staging file off the disk anyway. A handle with NO recorded owner (a
    /// transfer started before a server restart) is treated the same way — the
    /// file exists and only a trusted caller can name it.
    fn xfer_guard(&self, handle: &str, who: &crate::webauth::Principal) -> Result<(), String> {
        match self.xfer_owner.lock().get(handle) {
            Some(owner) if owner.as_str() != who.account.as_str() && !who.is_super() => Err(format!(
                "transfer handle '{handle}' was staged by another account — a delegated user may \
                 only continue transfers it started; re-run the command under your own sign-in"
            )),
            _ => Ok(()),
        }
    }

    /// A finished or aborted transfer releases its ownership row.
    fn release_xfer(&self, handle: &str) {
        self.xfer_owner.lock().remove(handle);
    }

    /// Physical tree a client-visible view name resolves to. Derived views
    /// return their `base`; plain/physical names return themselves. Only
    /// meaningful after [`view_provider`] has resolved the name once.
    fn physical_base(&self, view: &str) -> String {
        self.bases
            .lock()
            .get(view)
            .cloned()
            .unwrap_or_else(|| view.to_string())
    }

    /// Is `view` a DERIVED (virtual) view name — i.e. served through a
    /// `meta/views/<view>.layout` definition rather than its own physical db?
    /// Such views mount read-only: they are a centrally defined presentation,
    /// every write belongs to the original (base) view. Fresh per op because
    /// the wire loop re-resolves [`view_provider`] (which repopulates `bases`)
    /// before consulting this.
    fn is_derived(&self, view: &str) -> bool {
        self.defs.lock().contains_key(view)
    }

    /// Synchronous data-plane fencing re-proof, run before a mutating op is
    /// dispatched on a primary that has `--witness` configured. With a live
    /// majority arbiter lease this is a cheap local check and returns without any
    /// network round-trip: while a quorum of arbiters hold our (non-overlapping)
    /// lease they cannot have granted it to a peer, so a valid lease *is* proof of
    /// exclusive authority. Only when the lease is missing or expired (first write
    /// after startup or a failover, or no quorum has been reachable for a lease)
    /// does it re-prove at the arbiters synchronously — a quorum reporting
    /// `prev > mine` means a peer has promoted past us, so we demote to standby and
    /// this op (and every later write, via the standby gate) is refused `E_ROFS`.
    ///
    /// The replicator tick renews the lease every [`REPL_INTERVAL`], so in steady
    /// state no write pays an arbiter round-trip. The double-write window is
    /// bounded by the lease safety margin, not by write frequency: a peer can
    /// only take the token after our lease lapses, and we stop trusting it
    /// [`WITNESS_LEASE_SLACK`] before that.
    ///
    /// Deliberately NOT fenced on a witness *error*: a transient arbiter blip must
    /// not fail every single write. Sustained unreachability is still handled by
    /// the async fail-safe in the replicator ([`WITNESS_FENCE_GRACE`]), which
    /// self-demotes after the grace window. Returns `true` only on a proven fence.
    ///
    /// Latency of this call is bounded twice over: one probe window for the leader
    /// ([`WITNESS_PROBE_TIMEOUT`], and the fan-out returns as soon as a majority has
    /// answered rather than when the slowest arbiter gives up) and [`PROOF_JOIN_WAIT`]
    /// for anyone joining it. That budget is what makes a blocking call acceptable on
    /// a worker thread at all — see `docs/adr/0005-write-path-blocking-budget.md`.
    fn fenced_for_write(&self) -> bool {
        let (Some(ha), Some(w)) = (&self.ha, &self.witness) else {
            return false;
        };
        if ha.role() != Role::Primary {
            return false; // standby gate already refuses writes
        }
        if ha.lease_valid() {
            return false; // live lease proves exclusive authority, no round-trip
        }
        let addrs = split_addrs(w);
        let q = quorum_size(addrs.len());
        // Single-flight: one thread does the fan-out, the rest join its verdict.
        // Unbounded per-write fan-out is how one slow witness used to occupy every
        // meta worker at once (`n` probe threads per write, per write) and turn a
        // blip into a node-wide mount failure. Joining is NOT skipping: a write is
        // still admitted only on a proof at most one probe window old, and a join
        // that expires yields the same "no fresh proof" verdict a probe error does.
        let deadline = Instant::now() + PROOF_JOIN_WAIT;
        let mut joined = false;
        loop {
            // Verdict first, slot second — and re-read on EVERY round. A leader
            // publishes role/lease before it releases the slot, so anything it proved
            // is visible here; re-checking is what stops a woken follower from
            // winning the freed slot and firing a second fan-out for the same burst.
            if ha.lease_valid() {
                if joined {
                    stats::count(stats::Counter::HaProofJoin, 1);
                }
                return false;
            }
            if ha.role() != Role::Primary {
                if joined {
                    stats::count(stats::Counter::HaProofJoin, 1);
                }
                return true; // the leader proved the fence; this op refuses as well
            }
            if ha
                .proof_running
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                let fenced = self.arbiter_reproof(ha, &addrs, q);
                ha.proof_done();
                return fenced;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // A stuck leader, not a slow arbiter (the leader bounds itself).
                stats::count(stats::Counter::HaProofStale, 1);
                return false;
            }
            let mut guard = ha.proof_mu.lock();
            if !ha.proof_running.load(Ordering::SeqCst) {
                drop(guard);
                if joined {
                    // A proof finished while we were queued and proved NEITHER a
                    // fence nor a lease (below quorum, or every arbiter silent).
                    // Re-proving inside the same burst is what we are here to stop:
                    // the arbiters are no more reachable for us now than they were
                    // a moment ago, and the async tick owns that case.
                    stats::count(stats::Counter::HaProofStale, 1);
                    return false;
                }
                continue; // we never waited: still this burst's first prover
            }
            let expired = ha.proof_cv.wait_for(&mut guard, left);
            joined = true;
            if expired.timed_out() {
                stats::count(stats::Counter::HaProofStale, 1);
                return false;
            }
        }
    }

    /// The arbiter round-trip itself, run by whoever holds the single-flight slot.
    /// Applies the verdict to `ha` and reports whether we are fenced; the caller
    /// owns releasing the slot ([`HaState::proof_done`]).
    fn arbiter_reproof(&self, ha: &Arc<HaState>, addrs: &[String], q: usize) -> bool {
        let mine = ha.epoch.load(Ordering::SeqCst);
        let res = witness_quorum(
            addrs,
            &self.token,
            mine,
            WITNESS_LEASE,
            WITNESS_PROBE_TIMEOUT,
        );
        if res.fenced(q) {
            ha.set_role(Role::Standby);
            ha.epoch.store(res.prev_max, Ordering::SeqCst);
            ha.lease_clear();
            self.evict();
            stats::count(stats::Counter::HaFencing, 1);
            eprintln!("meta HA: fenced at write time (a quorum of {q}/{} arbiters holds {} > our {mine}); demoted to standby, op refused", addrs.len(), res.prev_max);
            true
        } else {
            // A majority still holds our lease: resume the fast path. Otherwise
            // (below lease quorum but no majority proves a peer ahead) we neither
            // renew nor demote here — the async tick fail-safe owns that case.
            if res.leased(q) {
                ha.lease_renew();
            }
            false
        }
    }
}

/// A handle that can bring a running [`MetaServer::serve()`] down.
///
/// It exists for one reason: the sharding suite has to make a ring member GO
/// AWAY, and a port that was never bound is a different failure from a home that
/// was serving and stopped — the first gives a transport error on a cold socket,
/// the second is what an operator sees when a host dies mid-mount
/// (`tests/shard_routing.rs`, the `HOME NODE GOING DOWN` case). An operator
/// shutting a meta-server down with a signal never touches this: the process
/// simply exits and the kernel closes the sockets.
///
/// Nothing changes until `stop()` is called. `stop_handle()` ARMS the server,
/// which is the marker the thread-per-connection fallback reads: a blocked
/// `incoming()` cannot observe a flag, so an armed server polls its listener with
/// a bounded timeout instead. The epoll plane needs no marker — its
/// [`super::epoll`] tick is already 200 ms — so an armed-and-stopped instance
/// closes its listening sockets within one tick and `serve()` returns `Ok(())`.
///
/// The promise is that NOTHING OF THE INSTANCE OUTLIVES `stop()`, because a
/// background thread that keeps a clone of the runtime also keeps its PG
/// connection pools, and a test suite's cases are then billed for servers they
/// already stopped. The two long sleepers a `--control-listen` instance always
/// has (the engine/placement sweeper and the audit reaper) therefore sleep in
/// slices and check the flag between them. The HA replicator and the promotion
/// watchdog sleep on their own intervals and do NOT check it yet — a stop in an
/// HA deployment leaves those two until the process exits, which is what the
/// partition cases of the HA suite have to settle against — `.build-bin/test_ha.sh`
/// segment 13, whose black-hole socket is the fixture; the closed record at the
/// foot of `tests/shard_routing.rs` keeps the reasoning for why a kill seam
/// cannot stand in for it.
#[derive(Clone)]
pub struct ServerStop {
    stopping: Arc<AtomicBool>,
    armed: Arc<AtomicBool>,
}

impl ServerStop {
    /// The shape every runtime gets when nobody asked for a handle: never armed,
    /// never stopping, so both accept loops keep their historical blocking shape
    /// byte-for-byte.
    fn never() -> Self {
        Self {
            stopping: Arc::new(AtomicBool::new(false)),
            armed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Arm this server and hand out a clone of the handle (see
    /// [`MetaServer::stop_handle`]). Idempotent: asking twice arms nothing extra.
    fn armed(&self) -> ServerStop {
        self.armed.store(true, Ordering::SeqCst);
        self.clone()
    }

    /// Tell the instance to come down. Every loop notices within one tick; wait
    /// for the serving thread yourself if you need the ports provably closed.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    fn is_armed(&self) -> bool {
        self.armed.load(Ordering::SeqCst)
    }
}

/// Central metadata authority. Holds one [`MetaEngine`] per view, opened on
/// demand against an EXISTING `<base>/meta/<view>/<view>.db` (a missing one is
/// refused, never created), shared across all connection threads, so
/// every client mounting the same view sees one consistent tree. Serving a whole
/// view from a single engine means SQLite writes are serialized in-process by
/// the engine's own mutex — no cross-process divergence by construction.
///
/// With `--role`/`--peer` it additionally runs as one half of a two-node
/// primary/standby pair (see [`MetaServer::with_ha`]).
pub struct MetaServer {
    listen: String,
    base: PathBuf,
    token: String,
    /// Shared HMAC key for the Data-Access Capability (`--data-access-key`),
    /// moved into [`MetaRuntime`] at `serve()`. `None` (default) issues no
    /// capability, leaving the data plane gated by token / api-key only.
    data_access_key: Option<Vec<u8>>,
    /// Capability lifetime in seconds (`--data-access-ttl`); `0` = never expires.
    data_access_ttl: u64,
    /// Optional per-caller credential gate (`--require-api-key`), backed by the
    /// same `<base>/meta/_control/api_keys.db` `grovefs apikey` / `grovefs mcp`
    /// use.
    keys: Option<Arc<crate::apikeys::ApiKeyStore>>,
    role: Role,
    peer: Option<String>,
    sync_repl: bool,
    witness: Option<String>,
    /// Expanded `--ha-peer-key` (see [`MetaRuntime::ha_peer_key`]); carried into
    /// the runtime by `serve()`.
    ha_peer_key: Option<[u8; 32]>,
    store: StoreKind,
    /// Set when `--meta-store` named a scheme this binary cannot provide (any
    /// `scheme://` URI other than the PostgreSQL ones). `serve()` refuses on a
    /// non-empty value, which is what keeps an unsupported backend from being
    /// silently served by SQLite.
    store_unavailable: Option<String>,
    /// Idle engine eviction window (ms); see [`MetaRuntime::engine_idle_ms`].
    engine_idle_ms: u64,
    /// `--audit-retention DUR`: how long `mcp_calls` rows live, as the
    /// operator spelled it (`90d`). `None` (the default) keeps today's
    /// append-forever behavior — nothing is deleted unless it is asked for.
    /// See [`reap_audit`].
    audit_retention: Option<String>,
    /// Optional REMOTE CONTROL PLANE address (`--control-listen HOST:PORT`).
    /// Empty/unset keeps the process exactly as before: no governance port, no
    /// admin credentials, nothing new to firewall.
    control_listen: Option<String>,
    /// `--control-plane postgres://…`: run the CONTROL plane (view definitions,
    /// api keys, accounts, audit, both placement tables) in PostgreSQL while the
    /// VIEW TREES stay on another backend (`--meta-store sqlite`/`treedb://…`).
    /// Unset keeps the historical coupling — the control plane FOLLOWS the tree
    /// backend, which is right for every deployment that does not shard.
    /// Sharding requires it: N processes cannot route by a placement table only
    /// one of them can see. See [`MetaServer::with_control_plane`].
    control_plane: Option<String>,
    /// `--shard-ring m1=host:port,m2=host:port`: the OTHER meta-server processes
    /// in this deployment. `None` (default) is the historical single-process
    /// server — no routing, no placement reads, no new failure mode. See
    /// [`MetaServer::with_sharding`] and [`super::shard`].
    shard_ring: Option<String>,
    /// `--shard-id NAME`: which ring entry THIS process is. `None` falls back to
    /// matching `--advertise-addr` against the ring.
    shard_id: Option<String>,
    /// `--advertise-addr`, kept for the ring identity fallback only (the
    /// manager's registration path takes its own copy in the CLI).
    shard_advertise: Option<String>,
    /// `--shard-sweep-secs` (ms): how often a sharded instance re-reads the
    /// placement table to notice it was deposed. Only read when a ring is
    /// configured; see [`super::shard::Shard::sweep_ms`].
    shard_sweep_ms: u64,
    /// The install-time web-console owner (`--admin-user` +
    /// `--admin-password-file`), held as account + password ONLY for the length
    /// of `serve()` — it is hashed into the account store and then dropped, and
    /// never reaches `MetaRuntime`. `None` seeds nothing: an existing store keeps
    /// exactly the accounts it already has.
    admin_account: Option<(String, String)>,
    /// The other half of every [`Self::stop_handle`] this builder hands out: the
    /// SAME flags travel into `MetaRuntime` at `serve()`, so a handle taken
    /// before the server thread starts still controls it afterwards.
    stop: ServerStop,
}

/// Default idle-engine eviction window for a builder-constructed `MetaServer`
/// (5 minutes). The CLI passes the parsed `--engine-idle-secs` explicitly;
/// embedders get this default, `0` via the builder turns the sweeper off.
const DEFAULT_ENGINE_IDLE_MS: u64 = 300_000;

/// Upper bound on the primary's wait for a standby ACK under `--sync-repl`.
/// Chosen to comfortably exceed a loopback or LAN `VACUUM INTO` + rename cycle
/// (~1–5ms typically) while still being short enough that a wedged standby
/// does not stall the meta plane beyond one client-side retry window.
const SYNC_REPL_ACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

impl MetaServer {
    /// A server that accepts any `M_OPEN` (empty token) — the original, LAN-
    /// trusted behavior.
    pub fn new(listen: &str, base: &Path) -> Self {
        Self {
            listen: listen.to_string(),
            base: base.to_path_buf(),
            token: String::new(),
            data_access_key: None,
            data_access_ttl: 0,
            keys: None,
            role: Role::Primary,
            peer: None,
            sync_repl: false,
            witness: None,
            ha_peer_key: None,
            store: StoreKind::Sqlite,
            store_unavailable: None,
            engine_idle_ms: DEFAULT_ENGINE_IDLE_MS,
            audit_retention: None,
            control_listen: None,
            control_plane: None,
            shard_ring: None,
            shard_id: None,
            shard_advertise: None,
            shard_sweep_ms: super::shard::DEFAULT_SHARD_SWEEP_MS,
            admin_account: None,
            stop: ServerStop::never(),
        }
    }

    /// A server that only serves clients presenting `token` on the `M_OPEN`
    /// handshake. With a non-empty token, unknown/unauthorized callers can no
    /// longer open arbitrary view trees over the LAN.
    pub fn with_token(listen: &str, base: &Path, token: &str) -> Self {
        Self {
            listen: listen.to_string(),
            base: base.to_path_buf(),
            token: token.to_string(),
            data_access_key: None,
            data_access_ttl: 0,
            keys: None,
            role: Role::Primary,
            peer: None,
            sync_repl: false,
            witness: None,
            ha_peer_key: None,
            store: StoreKind::Sqlite,
            store_unavailable: None,
            engine_idle_ms: DEFAULT_ENGINE_IDLE_MS,
            audit_retention: None,
            control_listen: None,
            control_plane: None,
            shard_ring: None,
            shard_id: None,
            shard_advertise: None,
            shard_sweep_ms: super::shard::DEFAULT_SHARD_SWEEP_MS,
            admin_account: None,
            stop: ServerStop::never(),
        }
    }

    /// Additionally demand a `grovefs apikey` credential (scope `mount` or
    /// `any`) on every `M_OPEN`, so mount admission becomes per-caller and
    /// revocable rather than one static cluster secret. Independent of the
    /// token: with both configured, a client must satisfy both. The store is
    /// re-consulted for LIVE connections (`ApiKeyStore::is_live`, once per
    /// `KEY_RECHECK` window per session), so `grovefs apikey revoke` closes an
    /// established mount instead of only refusing the next one.
    pub fn with_api_keys(mut self, store: crate::apikeys::ApiKeyStore) -> Self {
        self.keys = Some(Arc::new(store));
        self
    }

    /// Enable Data-Access Capability issuance: every accepted `M_OPEN` mints an
    /// HMAC-signed token under `key` and ships it to the client, which must
    /// replay it to a `data-server` configured with the SAME key. This is the
    /// meta-server half of closing the "rogue meta reusing a legit data-server"
    /// hole (see [`crate::remote::dac`]); `ttl_secs = 0` mints non-expiring
    /// capabilities (the robust default for long-lived mounts), a nonzero TTL
    /// bounds the replay window at the cost of a remount once it lapses.
    /// Unset (the default) issues nothing and leaves behavior byte-for-byte
    /// unchanged.
    pub fn with_data_access_key(mut self, key: Vec<u8>, ttl_secs: u64) -> Self {
        self.data_access_key = Some(key);
        self.data_access_ttl = ttl_secs;
        self
    }

    /// Expose the REMOTE CONTROL PLANE on a second listener
    /// (`--control-listen HOST:PORT`): governance calls (`view`/`apikey`/`refs`)
    /// arrive as framed requests and are executed HERE, by the process that
    /// already owns the metadata store — so an operator on any machine needs an
    /// admin-scope account key instead of a database URI.
    ///
    /// The port always authenticates (the server opens the key store itself and
    /// demands `Scope::Admin`); there is no unauthenticated mode. Unset keeps
    /// this process byte-for-byte identical to a server without the feature.
    pub fn with_control_listen(mut self, addr: Option<String>) -> Self {
        self.control_listen = addr.filter(|a| !a.trim().is_empty());
        self
    }

    /// Split the CONTROL plane off the tree backend: `--control-plane
    /// postgres://…` puts definitions, keys, accounts, audit and the placement
    /// tables in PostgreSQL while `--meta-store` decides where the TREES live.
    ///
    /// Two names that were one until now (`store.info` reports both, and the
    /// banner says which is which), because sharding needs a system of record
    /// that every instance can read: a placement table inside one node's local
    /// SQLite is that node's private opinion. Under a PG `--meta-store` the
    /// control plane is already remote, so this flag is for the SQLite and
    /// treedb tree backends — and it is refused against a PG store rather than
    /// silently splitting `grovefs_control` across two databases, which no
    /// other code path in this repo supports.
    pub fn with_control_plane(mut self, uri: Option<String>) -> Self {
        self.control_plane = uri.filter(|a| !a.trim().is_empty());
        self
    }

    /// Declare the meta-server ring this process is part of. `id` names its own
    /// entry (`--shard-id`: a node name, a positional index or an address); when
    /// absent, `advertise` (`--advertise-addr`) picks the ring member that
    /// carries that address. Validity — a PostgreSQL control plane must exist,
    /// and the ring must contain this process — is checked once here, so a
    /// mistake fails the start rather than the first mount.
    pub fn with_sharding(
        mut self,
        ring: Option<String>,
        id: Option<String>,
        advertise: Option<String>,
    ) -> Self {
        self.shard_ring = ring.filter(|a| !a.trim().is_empty());
        self.shard_id = id.filter(|a| !a.trim().is_empty());
        self.shard_advertise = advertise.filter(|a| !a.trim().is_empty());
        self
    }

    /// Set the install-time web-console owner: the account `grovefs web` logs in
    /// as the first time. Only meaningful together with
    /// [`MetaServer::with_control_listen`] (that is where the account store is
    /// opened); `serve()` calls [`crate::webauth::bootstrap_owner`], which
    /// creates the row when the store is EMPTY, treats a same-named existing
    /// admin as an idempotent no-op (a systemd restart re-reads the unit file) —
    /// and REFUSES to mint a second owner into a store that already has one.
    /// Accounts after that are created by an admin in the console/CLI, so this
    /// flag is an install-time credential, not a per-boot one.
    pub fn with_admin_account(mut self, account: Option<String>, password: Option<String>) -> Self {
        self.admin_account = match (account, password) {
            (Some(a), Some(p)) => Some((a, p)),
            _ => None,
        };
        self
    }

    /// Configure this node's HA role and its peer's address. A `Primary` with a
    /// `peer` periodically ships consistent snapshots of every view db to that
    /// peer and heartbeats its epoch; a `Standby` serves reads read-only from the
    /// replicated copy, rejects writes with [`E_ROFS`], and promotes itself if the
    /// primary's heartbeats stop. Called with `peer = None` and `role = Primary`
    /// this is a plain single-node server (unchanged behavior).
    pub fn with_ha(mut self, role: Role, peer: Option<String>) -> Self {
        self.role = role;
        self.peer = peer.filter(|p| !p.is_empty());
        self
    }

    /// Enable synchronous replication for mutating ops (L2). Ignored unless
    /// HA is configured (`--peer`). When the standby is unreachable or slow,
    /// each op waits up to [`SYNC_REPL_ACK_TIMEOUT`] and then degrades to the
    /// existing async path with a single-line warn (so RPO is honestly bounded
    /// by `REPL_INTERVAL` again rather than silently reported as 0).
    pub fn with_sync_repl(mut self, yes: bool) -> Self {
        self.sync_repl = yes;
        self
    }

    /// Point this node at one or more fencing witnesses (comma-separated
    /// `data-server` `host:port` arbiters) that both HA halves can reach. Each
    /// arbitrates a time-bounded, NON-OVERLAPPING LEASE on the node's epoch (the
    /// data-server's `Fence`, probed via [`witness_probe_one`] and aggregated by
    /// [`witness_quorum`]): authority is proven only when a strict majority
    /// ([`quorum_size`]) of them grant, and each grants one only after its current
    /// holder's has expired, so two nodes can never hold authority at once — and
    /// because two majorities always intersect, a same-value promotion race is won
    /// by exactly one node. A live primary renews its lease every tick and admits a
    /// mutating op from a cheap LOCAL lease check ([`MetaRuntime::fenced_for_write`])
    /// — a valid majority lease *is* proof of exclusive authority, so no arbiter
    /// fan-out is needed per write (one per renewal, amortized across the window). A
    /// node whose lease a majority denies (a quorum holds `prev >= its epoch`) has
    /// been fenced and stands down. The quorum is used fail-safe: a node that
    /// *cannot form a lease quorum* for [`WITNESS_FENCE_GRACE`] (one lease) gives up
    /// write authority (primary self-demotes, standby won't promote), trading
    /// availability so a partition never leaves an *unbounded* double-primary. The
    /// double-write window is bounded by the lease safety margin
    /// [`WITNESS_LEASE_SLACK`] — a peer can only take the token after our lease
    /// lapses, and we stop trusting it that much earlier — not by write frequency.
    /// Losing a MINORITY of arbiters neither freezes writes (a quorum is still
    /// reachable) nor resurrects a stale primary (a quorum still fences it); `N=1`
    /// behaves exactly as a single witness used to. (A transient arbiter error is
    /// NOT treated as fenced here; the async fail-safe still owns sustained
    /// outages.) That meta proof alone cannot stop content bytes (`fs_impl::write`
    /// hits the storage backend before the debounced meta touch), so the DATA plane
    /// is fenced too: a mounted client stamps its live epoch onto every write-intent
    /// frame and the witness data-server refuses one whose epoch lags its token,
    /// closing the last gap a stale primary could otherwise write through. That
    /// content gate only bites on a data-server whose token the quorum actually
    /// raises, i.e. one IN the `--witness` list: deploy the witness co-located with
    /// the storage clients write to (the intended topology), otherwise a content
    /// store OUTSIDE the witness set keeps a zero token, its data-plane gate stays
    /// inert, and only the meta-plane fence protects it. Each
    /// witness data-server persists the token (`<root>/.fence_token`), so losing a
    /// minority of those stores cannot resurrect a deposed primary. Without
    /// `--witness`, HA keeps best-effort peer-only fencing, which a strict two-node
    /// split-brain can defeat — deploy a witness (an ODD number, 3 is the robust
    /// default) for safety.
    pub fn with_witness(mut self, addr: Option<String>) -> Self {
        self.witness = addr.filter(|a| !a.is_empty());
        self
    }

    /// Require HA control frames to prove knowledge of `raw` (see
    /// [`MetaRuntime::ha_peer_key`]). Empty means off, which is the historical
    /// behavior and still what a node without the flag does. The key is expanded
    /// once here rather than per frame; nothing about a handshake leaks it, since
    /// the tag is computed over the frame the sender is already putting on the
    /// wire (no challenge, so there is nothing for an attacker to answer).
    pub fn with_ha_peer_key(mut self, raw: &[u8]) -> Self {
        self.ha_peer_key = if raw.is_empty() {
            None
        } else {
            Some(crate::crypto::hmac_sha256(raw, HA_PEER_MAC_DOMAIN))
        };
        self
    }

    /// Choose the metadata backend. `uri` accepts:
    /// * `None` or `"sqlite"` — the default embedded-SQLite backend, one db per
    ///   view under `<base>/meta/`.
    /// * `postgres://user:pw@host:port/db` (or `postgresql://...`) — the
    ///   PostgreSQL backend, one PG schema per view. A comma list
    ///   (`postgres://…,postgres://…`) or a `file:/abs/path` INSTANCE REGISTRY
    ///   (one `name = postgres://…` per line, the first entry = control plane;
    ///   keeps credentials out of argv and names instances stably enough for
    ///   the placement table) spreads view trees across several databases —
    ///   see [`crate::pg_store::resolve_view_uri`]. Combined with
    ///   `--role/--peer/--witness` at `serve()` time this returns an
    ///   [`io::ErrorKind::InvalidInput`] because GroveFS-native HA snapshot
    ///   shipping (`VACUUM INTO`) is a SQLite-specific mechanism; run PG with
    ///   PostgreSQL's own streaming/logical replication instead.
    ///
    /// Any OTHER `scheme://` URI is not silently demoted to SQLite: it is
    /// remembered and refused by `serve()`. Falling back would start a server
    /// that stores metadata somewhere other than where the operator said, which
    /// is the one outcome a `--meta-store` flag must never produce.
    ///
    /// * `treedb://host:port` — EXPERIMENTAL (`--features treedb`) metadata
    ///   engine, one treedb view per GroveFS base view. Only the TREE side moves
    ///   there; definitions, keys and accounts stay in local SQLite, so
    ///   `--meta-dir` still means something under this scheme.
    pub fn with_store(mut self, uri: Option<String>) -> Self {
        match uri {
            Some(u) if crate::pg_store::is_pg_store(&u) => {
                self.store = StoreKind::Pg(u);
            }
            #[cfg(feature = "treedb")]
            Some(u) if crate::treedb_store::is_treedb_store(&u) => {
                // A malformed address is refused exactly like an unknown scheme:
                // `serve()` reports it, the server never starts on a default.
                // The URI is a comma LIST since multi-instance placement landed:
                // one item keeps the historical single-engine shape exactly.
                match crate::treedb_store::parse_addrs(&u) {
                    Ok(addrs) => self.store = StoreKind::Treedb(addrs),
                    Err(e) => {
                        self.store_unavailable = Some(format!(
                            "`{u}` is not a valid --meta-store treedb address: {e}"
                        ));
                        self.store = StoreKind::Sqlite;
                    }
                }
            }
            Some(u) if u.contains("://") => {
                self.store_unavailable = Some(format!(
                    "`{u}` is not a --meta-store scheme this build serves: GroveFS metadata lives in SQLite (the local trees under --meta-dir) or PostgreSQL (`--meta-store postgres://…`)"
                ));
                self.store = StoreKind::Sqlite;
            }
            _ => self.store = StoreKind::Sqlite,
        }
        self
    }

    /// Evict idle per-view engines after `secs` seconds without a mounted
    /// session or traffic (0 = never evict). Under a PG backend this bounds
    /// resident connections to RECENTLY USED views instead of every view
    /// opened since start — the difference between "views a server can host"
    /// and PG's `max_connections`.
    pub fn with_engine_idle_secs(mut self, secs: u64) -> Self {
        self.engine_idle_ms = secs.saturating_mul(1000);
        self
    }

    /// Re-read the shard placement table every `secs` seconds; `None` keeps
    /// [`super::shard::DEFAULT_SHARD_SWEEP_MS`]. `Some(0)` is refused at
    /// start-up, not honored: the sweep is the ONLY thing that makes a deposed
    /// instance stop writing a tree whose row now names a peer, so "never" would
    /// be a split write rather than an idle-timeout-style opt-out. A move is a
    /// human action, so the coarse unit is seconds; lowering it costs one
    /// PK-less table read per interval, raising it widens the window in which
    /// BOTH instances still hold the tree open. Only meaningful with
    /// [`MetaServer::with_sharding`] — without a ring nothing sweeps.
    pub fn with_shard_sweep_secs(mut self, secs: Option<u64>) -> Self {
        self.shard_sweep_ms = secs
            .unwrap_or(super::shard::DEFAULT_SHARD_SWEEP_MS / 1000)
            .saturating_mul(1000);
        self
    }

    /// Bound the audit trail's growth (`--audit-retention`). Takes the duration
    /// TEXT rather than seconds so the cutoff is always resolved against the
    /// server's clock at sweep time (a fixed cutoff computed at startup would
    /// drift into "keep everything" on a long-lived process), and so
    /// `store.info` can show the operator what was actually configured.
    pub fn with_audit_retention(mut self, window: Option<String>) -> Self {
        self.audit_retention = window;
        self
    }

    /// Hand out the handle that can end a later [`Self::serve()`] — the test seam
    /// for "this ring member went away". Taking one arms the server's accept
    /// fallback to poll its listener; the flags start clear, so nothing happens
    /// until the caller says [`ServerStop::stop`].
    pub fn stop_handle(&self) -> ServerStop {
        self.stop.armed()
    }

    pub fn serve(&self) -> io::Result<()> {
        // A --meta-store scheme this binary cannot serve is refused rather than
        // downgraded: see `with_store`.
        if let Some(msg) = &self.store_unavailable {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, msg.clone()));
        }
        // PG does not exercise the GroveFS-native HA pipeline: the
        // `VACUUM INTO` snapshot mechanism and the fencing-witness lease are
        // SQLite-specific. Refuse the combination at startup instead of letting
        // a caller assume `--peer` still replicates (it silently wouldn't).
        if !matches!(self.store, StoreKind::Sqlite)
            && (self.peer.is_some() || self.witness.is_some() || self.role == Role::Standby)
        {
            let (scheme, remedy) = match &self.store {
                StoreKind::Pg(_) => (
                    "postgres://…",
                    "Run PostgreSQL's own streaming / logical replication for HA, \
                     or keep the meta-server single-instance under PG.",
                ),
                // The guard above already excluded SQLite, and the arms cover
                // every non-Sqlite variant this build has; naming that here
                // rather than with a catch-all is what stops a future variant
                // from silently borrowing another backend's remedy text.
                StoreKind::Sqlite => unreachable!("HA refusal is built per non-Sqlite store"),
                #[cfg(feature = "treedb")]
                StoreKind::Treedb(_) => (
                    "treedb://…",
                    "treedb recovers from its own WAL and snapshots, but GroveFS-native \
                     snapshot shipping is not implemented for it — run the meta-server single-instance.",
                ),
            };
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "--meta-store {scheme} cannot be combined with --role standby / --peer / --witness: \
                     GroveFS-native HA snapshot shipping is SQLite-only. \
                     {remedy}"
                ),
            ));
        }
        // The PG spec goes through the managed-registry layer FIRST (see
        // `pg_store::adopt_inline_spec`): an inline comma list is adopted
        // once into `<base>/instances.conf` — first instance named
        // `control` — and the server runs on `file:` from then on, so the
        // console's storage page has ONE system of record to edit while
        // `expand_store_spec`'s read-per-resolution keeps changes hot. A
        // staged control handover is applied HERE, before any listener
        // exists and before the control plane opens: the only moment no
        // request can write to the old plane while its tables are copied.
        let mut store = self.store.clone();
        if let StoreKind::Pg(spec) = &store {
            let adopted =
                crate::pg_store::adopt_inline_spec(&self.base, spec).map_err(io::Error::other)?;
            if adopted != spec.trim() {
                println!(
                    "meta-server: --meta-store adopted into the managed registry {} (first instance named 'control')",
                    crate::pg_store::managed_registry_path(&self.base).display()
                );
            }
            store = StoreKind::Pg(adopted);
            let handover =
                crate::pg_store::apply_pending_control(&self.base).map_err(io::Error::other)?;
            if let Some(h) = &handover {
                println!(
                    "meta-server: control plane migrated to instance '{}' — {} copied, {} rows verified against grovefs_control on the source",
                    h.target,
                    crate::cli_style::plural(h.tables, "table", "tables"),
                    h.rows
                );
            }
        }
        // treedb keeps the SAME adoption idea with a real routing table now: a
        // comma-list --meta-store places NEW trees on its least loaded
        // instances, while every read asks the engines themselves. The registry
        // still mirrors those serving addresses for the console, plus any
        // operator-added inventory rows.
        #[cfg(feature = "treedb")]
        if let StoreKind::Treedb(addrs) = &store {
            let mut seeded = false;
            for addr in addrs {
                if crate::treedb_store::adopt_treedb_spec(&self.base, addr)
                    .map_err(io::Error::other)?
                {
                    seeded = true;
                }
            }
            if seeded {
                println!(
                    "meta-server: treedb registry {} seeded with the serving address(es) (treedb is EXPERIMENTAL — control plane stays in local SQLite, no server-side move yet)",
                    crate::treedb_store::treedb_registry_path(&self.base).display()
                );
            }
            // An older build adopted EVERY serving address as `primary`, and the
            // registry addresses instances by NAME — a duplicated row is a server
            // no console verb can reach. Split the names at start (addresses and
            // row order untouched) and say so, since the operator's book changed.
            let renamed = crate::treedb_store::treedb_repair_names(&self.base)
                .map_err(io::Error::other)?;
            for (old, new) in &renamed {
                println!(
                    "meta-server: treedb registry renamed the duplicated instance '{old}' to '{new}' — instances are addressed by name",
                );
            }
        }
        // ---- the control plane, which may now be a DIFFERENT store ----------
        // Historically the control plane FOLLOWS the tree backend: a PG store put
        // `grovefs_control` in that same database, anything else used the local
        // files. `--control-plane postgres://…` names it explicitly instead, so a
        // deployment can keep its trees on SQLite or treedb and still have ONE
        // system of record for definitions, keys, accounts and placement — which
        // is what a meta-server ring needs (N processes cannot route by a table
        // only one of them can read). `store.info` reports the two separately for
        // the same reason.
        let ctl_uri = match (&self.control_plane, store.control_uri()) {
            (None, existing) => existing.map(str::to_owned),
            (Some(u), None) => Some(u.clone()),
            (Some(u), Some(existing)) => {
                if u.trim() != existing.trim() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "--control-plane is not needed with a --meta-store postgres://…: the \
                     control plane is already that store's first instance ('{}'), and a \
                     second one would split grovefs_control across two databases. Move it \
                     with `storage.set_control`, or drop --control-plane.",
                            crate::pg_store::expand_store_spec(existing)
                                .map(|b| b.control().name.clone())
                                .unwrap_or_else(|_| "control".into())
                        ),
                    ));
                }
                Some(existing.to_owned())
            }
        };
        // SQLite trees live under `<base>/meta`, one directory each; a PG store
        // writes nothing locally, so creating that directory would be a
        // misleading footprint (an empty `meta/` on a host that has no local
        // metadata at all). Under treedb the directory IS still needed — the
        // control plane stayed local.
        if store.control_uri().is_none() {
            // Refusing an unmigrated flat store at STARTUP is the point: a
            // replica that booted against a flat store would serve "no views"
            // and let an operator create trees beside the ones it cannot read.
            if let Err(msg) = crate::meta::layout_guard(&self.base) {
                return Err(io::Error::other(msg));
            }
            std::fs::create_dir_all(crate::meta::meta_dir(&self.base))?;
        }
        // The CONTROL port's own credential store. Built here (and only here)
        // so `--control-listen` is self-contained: it does NOT reuse
        // `--require-api-key`'s store object but the same physical rows, and it
        // does NOT turn on the mount gate. A control port without a key store
        // would be an unauthenticated administrator entrance, which is why
        // there is no "open" mode for it at all.
        let (ctl_keys, web_auth, admin_note) = match &self.control_listen {
            None => (None, None, None),
            Some(_) => {
                let store_uri = ctl_uri.as_deref();
                let keys = Arc::new(
                    crate::apikeys::ApiKeyStore::open_for(&self.base, store_uri)
                        .map_err(io::Error::other)?,
                );
                let web = Arc::new(
                    crate::webauth::WebAuthStore::open_for(&self.base, store_uri)
                        .map_err(io::Error::other)?,
                );
                // Install-time owner (`--admin-user` + `--admin-password-file`).
                // Seeded HERE, by the process that owns the store, because a
                // governance entrance that could mint its own administrator has
                // no gate; the rule `bootstrap_owner` applies (and why a restart
                // must not fail on a flag a unit file keeps re-reading) is stated
                // there.
                let note = match &self.admin_account {
                    Some((account, password)) => Some(
                        crate::webauth::bootstrap_owner(&web, account, password)
                            .map_err(io::Error::other)?,
                    ),
                    None => None,
                };
                (Some(keys), Some(web), note)
            }
        };
        let listener = crate::platform::bind_listener(&self.listen)?;
        println!(
            "meta-server listening on {} (base {}, role {:?}{})",
            self.listen,
            self.base.display(),
            self.role,
            self.peer
                .as_ref()
                .map(|p| format!(", peer {p}"))
                .unwrap_or_default()
        );
        // Second banner line: the backend. `base` alone used to imply the engine
        // (a SQLite base IS the trees); with two backends it no longer does,
        // and an operator debugging "where did my tree go" must be able to tell
        // from the log. Printed as its own line rather than folded into the
        // listening line so the historical `…(base …, role …)` transcript shape
        // that operators already grep for is unchanged.
        println!(
            "meta-server: metadata backend {} — {}",
            store.backend_name(),
            store.backend_layout()
        );
        // Name the split when there IS one: `--control-plane` means the line above
        // describes the TREES only, and the definitions, keys, accounts and
        // placement an operator is about to edit live in PostgreSQL. No URI in the
        // log — it embeds a password and the journal is world-readable.
        if self.control_plane.is_some() {
            println!(
                "meta-server: control plane is PostgreSQL (grovefs_control) — view definitions, \
                 api keys, accounts, audit and both placement tables live there; trees stay on {}",
                store.backend_name()
            );
        }
        // Instance registry, NAMES only (URIs embed passwords and the banner
        // lands in the journal): an operator running a multi-instance
        // deployment must see at startup which instance carries the control
        // plane and whether every registry line parsed. An unreadable
        // registry fails the start — a server that cannot answer "where does
        // view X live" must not come up looking healthy.
        if let StoreKind::Pg(spec) = &store {
            let book = crate::pg_store::expand_store_spec(spec).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidInput, format!("--meta-store: {e}"))
            })?;
            if book.instances.len() > 1 {
                println!(
                    "meta-server: {} [{}] — control plane on '{}', view homes recorded in grovefs_control.view_placement (`view create` balances; `--pg-instance` pins)",
                    crate::cli_style::plural(book.instances.len(), "PG instance", "PG instances"),
                    book.names(),
                    book.control().name
                );
            }
            // Say it out loud whenever the page can edit this registry: an
            // operator must know from the journal whether instance changes
            // made in the console persist here (managed) or belong to a file
            // they own (read-only) — the storage page shows the same flag.
            if crate::pg_store::is_managed_spec(spec, &self.base) {
                println!(
                    "meta-server: instance registry is console-managed ({}) — the storage page can add/edit/relocate/remove without a restart; control handovers apply at the next start",
                    crate::pg_store::managed_registry_path(&self.base).display()
                );
            }
        }
        if self.keys.is_some() {
            // Same honesty line as the data plane: an operator reading the log
            // must know why the next mount got refused.
            println!("meta-server: api-key auth REQUIRED (present `mount --api-key`, minted by `grovefs apikey create --for mount|any`); a revoke closes live mounts on their next op");
        }
        // State the gate explicitly: a new base view must be created first
        // (`view create` / `view import`), and a typo is refused
        // instead of silently becoming an empty tree.
        println!("meta-server: views are created explicitly — M_OPEN refuses a name with no existing tree or definition (`grovefs view --meta-dir <dir> create --view <name>`); no empty tree is ever auto-created");
        // HA coordination is live only when a peer was configured or we start as
        // a standby; otherwise `ha = None` preserves single-node semantics.
        let ha = if self.peer.is_some() || self.role == Role::Standby {
            Some(HaState::new(self.role))
        } else {
            None
        };
        // The control port is the one entrance on this server that used to
        // authenticate nobody — `handle_meta_conn` reads the first op code and
        // `M_PING`/`M_PUSH` alone were enough to be treated as the peer. With a
        // key configured `control_step` now refuses an untagged frame; without one
        // it still accepts it, so say plainly that the deployment is running the
        // open shape and what an attacker on the network can do with it.
        if ha.is_some() && self.peer.is_some() && self.ha_peer_key.is_none() {
            eprintln!(
                "meta HA: WARNING the replication control channel is UNAUTHENTICATED — whoever \
                 can reach this port can `M_PUSH` a snapshot over this node's view dbs and \
                 rewrite its fencing epoch; set --ha-peer-key / GROVEFS_HA_PEER_KEY to the same \
                 value on both halves to require every control frame to carry an HMAC tag"
            );
        }
        // The control plane FOLLOWS the metadata backend: a PG store reads view
        // definitions/aliases/forks from the shared `grovefs_control` schema, a
        // SQLite store from the local `meta/views` dir — one system of record per
        // backend, never a local file the PG deployment would ignore.
        // The `mut` is only reassigned by the treedb clause below: without the
        // feature the plain binding already holds the final value, so keep the
        // default profile's build warning-neutral instead of forking the let.
        #[cfg_attr(not(feature = "treedb"), allow(unused_mut))]
        let mut control = crate::mcp::control_store_for(&self.base, ctl_uri.as_deref())
            .map_err(io::Error::other)?;
        #[cfg(feature = "treedb")]
        if matches!(store, StoreKind::Treedb(_)) && ctl_uri.is_none() {
            // The SAME local file plane, but defs place as if trees lived in the
            // engine: there are no local db files for the tree-home scan, so a
            // fork def would otherwise fall flat and a member def would never
            // anchor inside its base (see `FileControlStore::with_engine_trees`).
            control = std::sync::Arc::new(
                crate::mcp::FileControlStore::new(&self.base).with_engine_trees(),
            );
        }
        // ---- multi-meta-server view sharding (`--shard-ring`) ---------------
        // The ring is where PROCESS-level scale-out lives: each entry is another
        // `meta-server`, and `grovefs_control.meta_placement` records which one
        // serves which view. Building it here — before any listener accepts — is
        // what turns a typo into a failed start instead of a mount that cannot be
        // routed. A ring without a PostgreSQL control plane is refused outright:
        // every member must read the same placement table, and a node's local
        // SQLite is not readable by its peers. Orthogonal to `--peer`/`--witness`
        // (one ring member MAY be an HA pair; see [`super::shard::MetaNode`]).
        let shard = match &self.shard_ring {
            None => None,
            Some(ring) => {
                let ctl = ctl_uri.clone().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "--shard-ring needs a PostgreSQL control plane, because every instance \
                     has to read the same placement table: add \
                     `--control-plane postgres://user:pw@host:port/db` (or use \
                     `--meta-store postgres://…`, whose first instance is one)",
                    )
                })?;
                // The spec may be a `file:` instance registry (what a bare
                // `--meta-store postgres://…` is adopted into), which is a PATH,
                // not something to dial: the placement table lives in the
                // registry's CONTROL instance, the same entry
                // [`crate::apikeys::ApiKeyStore::open_pg`] binds.
                let ctl = match crate::pg_store::expand_store_spec(&ctl) {
                    Ok(book) => book.control().uri.clone(),
                    // Not a PostgreSQL spec at all — nothing else can be a
                    // control plane, so keep the text and let the first
                    // connection report what could not be parsed.
                    Err(_) => ctl,
                };
                let s = super::shard::Shard::new(
                    ring,
                    self.shard_id.as_deref(),
                    self.shard_advertise.as_deref(),
                    ctl,
                    super::shard::store_fingerprint(&store),
                )
                .map_err(io::Error::other)?
                .with_sweep_ms(self.shard_sweep_ms);
                if s.sweep_ms() == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "--shard-sweep-secs 0 cannot be honored on a sharded instance: the \
                     sweep is what makes the instance a `view move` took a tree from STOP \
                     writing that tree, so never sweeping is a split write, not an opt-out \
                     (`--engine-idle-secs 0` may say \"never\" because an idle engine costs \
                     nothing; a stale placement verdict costs the data)",
                    ));
                }
                println!(
                    "meta-server: sharded across {} — this instance is '{}' ({}), placement in \
                     grovefs_control.meta_placement (`M_OPEN` redirects a view it does not serve)",
                    crate::cli_style::plural(s.nodes().len(), "meta-server", "meta-servers"),
                    s.me().name,
                    s.me().addr
                );
                if s.sweep_ms() != super::shard::DEFAULT_SHARD_SWEEP_MS {
                    // Only when it differs: the default is already in the line
                    // above ("`M_OPEN` redirects…") and the `view move` reply
                    // quotes the window, so a shout on every start would be
                    // noise — but a NON-default interval changes how long two
                    // instances may both hold a moved tree, and that must be
                    // visible in the log the operator reads after a restart.
                    println!(
                        "meta-server: placement re-read every {} (`--shard-sweep-secs`); a deposed \
                     instance drops a moved view within that window",
                        sweep_span_text(s.sweep_ms())
                    );
                }
                Some(s)
            }
        };
        let rt = Arc::new(MetaRuntime {
            base: self.base.clone(),
            stop: self.stop.clone(),
            token: self.token.clone(),
            data_access_key: self.data_access_key.clone(),
            data_access_ttl: self.data_access_ttl,
            keys: self.keys.clone(),
            cache: Arc::new(Mutex::new(HashMap::new())),
            subs: Arc::new(Mutex::new(HashMap::new())),
            ha: ha.clone(),
            peer: self.peer.clone(),
            forward: Mutex::new(Vec::new()),
            sync_repl: self.sync_repl && self.peer.is_some(),
            standby_push: Mutex::new(()),
            witness: self.witness.clone(),
            ha_peer_key: self.ha_peer_key,
            store,
            control,
            views: Arc::new(Mutex::new(HashMap::new())),
            bases: Arc::new(Mutex::new(HashMap::new())),
            defs: Arc::new(Mutex::new(HashMap::new())),
            engine_idle_ms: self.engine_idle_ms,
            audit_retention: Mutex::new(self.audit_retention.clone()),
            ctl_keys,
            web_auth,
            xfer_owner: Mutex::new(HashMap::new()),
            shard,
            sweep: SweepStats::default(),
        });
        if rt.sync_repl {
            println!("meta-server: synchronous replication ON (RPO=0 for mutating ops, ACK timeout {SYNC_REPL_ACK_TIMEOUT:?})");
        }
        // ---- remote control plane (governance over the wire) -----------------
        //
        // Bound BEFORE the filesystem port accepts anything, so a typo in
        // `--control-listen` fails the start instead of leaving an operator
        // with a server that looks up but refuses every governance call. The
        // listener is a SECOND port on purpose: an admin entrance must be
        // separable by firewall/netns from the mount plane, and a mount
        // session must never be able to reach a governance op.
        if let Some(addr) = &self.control_listen {
            let cl = crate::platform::bind_listener(addr).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "cannot bind --control-listen {addr}: {e} (the control port is a second \
                     listener beside --listen; pick a free address, e.g. 127.0.0.1:50154)"
                    ),
                )
            })?;
            println!(
                "meta-server: CONTROL plane listening on {addr} (admin-scope api keys only; \
                 every call is audited as method=control — mint with `grovefs apikey create \
                 --for admin --owner <account>` on this host)"
            );
            // The web console's account store came up with this port, so say
            // what it holds: an operator must be able to tell "the install flag
            // seeded the first owner" from "the flag was ignored because one
            // already exists" without opening a browser.
            if let Some(note) = &admin_note {
                println!("meta-server: web accounts — {note}");
            }
            println!(
                "meta-server: web console sign-ins are verified HERE (`grovefs web --control-server {}`); \
                 accounts and their base-view delegation live in {}",
                addr,
                match &self.store {
                    StoreKind::Pg(_) => "grovefs_control.web_accounts/web_grants",
                    StoreKind::Sqlite => "meta/_control/web_accounts.db",
                    #[cfg(feature = "treedb")]
                    StoreKind::Treedb(_) => {
                        "meta/_control/web_accounts.db (local: treedb serves trees, not accounts)"
                    }
                }
            );
            let crt = rt.clone();
            thread::spawn(move || gov_accept(cl, crt));
            // Audit retention. The console deployment has a default window
            // (main.rs hands us `90d` when `--control-listen` is on), because an
            // append-only table that only ever grows is not a usable audit
            // trail. The pass runs ONCE AT START (when a window is set) so a
            // restart trims a backlog immediately, then wakes on a fixed tick
            // and RE-READS the window every time — `audit.retention.set` from
            // the console takes effect on the next tick without a restart, and
            // `never` disarms the sweep live. The DELETE is indexed
            // (`mcp_calls_ts`), so each pass is a range scan, not a sweep.
            {
                let ar = rt.clone();
                let had_window = ar.audit_retention.lock().is_some();
                if had_window {
                    let w = ar.audit_retention.lock().clone().unwrap_or_default();
                    println!(
                        "meta-server: audit rows older than --audit-retention {w} are swept at start; the window is live-editable (`audit.retention.set` / the console's Audit page), and `grovefs apikey purge --before {w}` runs the same cut on demand",
                    );
                }
                thread::spawn(move || {
                    let mut window_started = Instant::now();
                    if had_window {
                        // Trim a backlog before the first nap: an operator who
                        // restarts with a shorter window expects it applied now.
                        let w = ar.audit_retention.lock().clone().unwrap_or_default();
                        reap_audit(&ar, &w);
                    }
                    loop {
                        // Sliced sleep with a stop check, for the reason the
                        // sweeper now spells out above: this thread holds its own
                        // clone of the runtime, and under a PG backend the runtime
                        // owns the control-plane pools. Measured 2026-11-28, the
                        // single 60 s sleep per tick meant a STOPPED instance kept
                        // ~8 sessions open until it woke — one `--control-listen`
                        // node per test case, and ten cases later the shared
                        // PostgreSQL had no slots left. Nothing changes for a
                        // running server: the cadence is still 60 s.
                        let mut left = 60_000u64;
                        while left > 0 && !ar.stopping() {
                            let slice = left.min(200);
                            thread::sleep(std::time::Duration::from_millis(slice));
                            left -= slice;
                        }
                        if ar.stopping() {
                            break;
                        }
                        let window = match ar.audit_retention.lock().clone() {
                            Some(w) => w,
                            None => continue,
                        };
                        // Tick floor 5 min: a `10m` window must not delete on
                        // every wake; a long window keeps the historical ~/24
                        // cadence (never more often than needed, never less
                        // often than hourly at the default).
                        let every = crate::apikeys::duration_secs(&window)
                            .ok()
                            .flatten()
                            .map(|s| (s / 24).clamp(300, 3_600) as u64)
                            .unwrap_or(3_600);
                        if window_started.elapsed() < std::time::Duration::from_secs(every) {
                            continue;
                        }
                        window_started = Instant::now();
                        reap_audit(&ar, &window);
                    }
                });
            }
        }
        // Fail LOUD on a malformed witness list. `split_addrs` collapses a
        // degenerate input (e.g. a lone comma) to a single bogus entry, which
        // would otherwise silently degrade to "arbiter unreachable -> fail-safe
        // standby" and look exactly like a real partition. An entry without a
        // `host:port` colon cannot connect, so warn that it counts as a dead
        // arbiter; and note an even N so a redundant node is not chosen by
        // accident (odd N is the robust shape for a majority quorum).
        if let Some(w) = &rt.witness {
            let addrs = split_addrs(w);
            let malformed: Vec<&String> = addrs.iter().filter(|a| !a.contains(':')).collect();
            if !malformed.is_empty() {
                eprintln!(
                    "meta HA: WARNING --witness entries {malformed:?} are not host:port; they will be probed as unreachable arbiters (fail-safe), which is almost certainly a misconfiguration rather than a partition"
                );
            }
            let n = addrs.len();
            if n > 1 && n.is_multiple_of(2) {
                eprintln!(
                    "meta HA: --witness lists {n} (even) arbiters; a lease quorum needs {}/{} grants — an odd count is recommended so no arbiter is redundant and no tie can strand the quorum",
                    quorum_size(n),
                    n
                );
            }
        }
        if let Some(ha) = &ha {
            // Seed fencing below what a peer may already know after a restart.
            ha.epoch.store(max_epoch_on_disk(&rt), Ordering::SeqCst);
            // If we start as Primary and a witness is configured, register our
            // epoch there before serving: a higher value means the peer already
            // promoted past us while we were down, so we boot straight into
            // standby instead of opening a write window on the first tick.
            if self.role == Role::Primary {
                if let Some(w) = &rt.witness {
                    let mine = ha.epoch.load(Ordering::SeqCst);
                    let addrs = split_addrs(w);
                    let q = quorum_size(addrs.len());
                    let res =
                        witness_quorum(&addrs, &rt.token, mine, WITNESS_LEASE, CONTROL_TIMEOUT);
                    if res.fenced(q) {
                        ha.set_role(Role::Standby);
                        ha.epoch.store(res.prev_max, Ordering::SeqCst);
                        rt.evict();
                        println!("meta HA: starting as standby (a quorum of {q}/{} arbiters holds {} > our on-disk {mine}; peer already promoted)", addrs.len(), res.prev_max);
                    } else if res.leased(q) {
                        // Majority granted our lease: establish the initial lease so
                        // the first writes take the fast path; the tick renews it.
                        ha.lease_renew();
                        println!("meta HA: registered fencing epoch {mine} at witness quorum ({q}/{} arbiters)", addrs.len());
                    } else {
                        // Cannot form a lease quorum (too few arbiters reachable,
                        // or a live incumbent lease still blocks us at a majority).
                        // Fail-safe: with a peer configured we cannot prove we are
                        // not the stale half, so boot read-only; the watchdog
                        // promotes only once a quorum is reachable again. A lone
                        // node (no peer) has no double-write risk, so serve.
                        if rt.peer.is_some() {
                            ha.set_role(Role::Standby);
                            rt.evict();
                            eprintln!("meta HA: only {}/{} arbiters reachable at startup (need quorum {q}); fail-safe starting as standby (cannot prove exclusive authority against a configured peer)", res.reachable, addrs.len());
                        } else {
                            eprintln!("meta HA: cannot obtain a lease quorum ({q}/{}) at startup; no peer configured, serving as primary (fencing not applicable to a lone node)", addrs.len());
                        }
                    }
                }
            }
            if rt.peer.is_some() {
                start_replicator(rt.clone());
            }
            start_promotion_watchdog(rt.clone(), ha.clone());
        }
        serve_runtime(listener, rt);
        Ok(())
    }
}

/// Accept loop split out so tests can bind an ephemeral port and know the addr.
pub fn serve_on_meta(listener: TcpListener, base: PathBuf) {
    serve_on_meta_auth(listener, base, "")
}

/// Accept loop with an access token (`""` disables the check). Single-node
/// (no HA), the shape every test server uses.
pub fn serve_on_meta_auth(listener: TcpListener, base: PathBuf, token: &str) {
    serve_on_meta_full(listener, base, token, None, 0);
}

/// Accept loop that mints a Data-Access Capability under `dac_key` on every
/// accepted `M_OPEN` (the `meta-server --data-access-key` path), so a test can
/// drive a real meta→client→data admission without a FUSE mount. See
/// [`crate::remote::dac`].
pub fn serve_on_meta_dac(
    listener: TcpListener,
    base: PathBuf,
    token: &str,
    dac_key: Vec<u8>,
    dac_ttl: u64,
) {
    serve_on_meta_full(listener, base, token, Some(dac_key), dac_ttl);
}

fn serve_on_meta_full(
    listener: TcpListener,
    base: PathBuf,
    token: &str,
    dac_key: Option<Vec<u8>>,
    dac_ttl: u64,
) {
    // SQLite-only helper (single-node path): the control plane is the local
    // `meta/views` dir, matching `store: StoreKind::Sqlite`.
    let control = crate::mcp::file_control_store(&base);
    let rt = Arc::new(MetaRuntime {
        base,
        stop: ServerStop::never(),
        token: token.to_string(),
        data_access_key: dac_key,
        data_access_ttl: dac_ttl,
        keys: None,
        cache: Arc::new(Mutex::new(HashMap::new())),
        subs: Arc::new(Mutex::new(HashMap::new())),
        ha: None,
        peer: None,
        forward: Mutex::new(Vec::new()),
        sync_repl: false,
        standby_push: Mutex::new(()),
        witness: None,
        ha_peer_key: None,
        store: StoreKind::Sqlite,
        control,
        views: Arc::new(Mutex::new(HashMap::new())),
        bases: Arc::new(Mutex::new(HashMap::new())),
        defs: Arc::new(Mutex::new(HashMap::new())),
        // Plain LAN-trusted test server: keep engines resident (no sweeper),
        // exactly the pre-eviction behavior.
        engine_idle_ms: 0,
        audit_retention: Mutex::new(None),
        ctl_keys: None,
        web_auth: None,
        xfer_owner: Mutex::new(HashMap::new()),
        shard: None,
        sweep: SweepStats::default(),
    });
    serve_runtime(listener, rt);
}

/// Hand one plane's listener to the epoll event loops.
///
/// `Ok(handles)` means the loops took it over (they hold their own `try_clone` of the fd,
/// so the caller's `TcpListener` may drop — the socket stays open while a dup lives); the
/// handles are the loops themselves, and the caller MUST join them: an accept loop used to
/// be this function's caller's own infinite loop, so returning early would let a
/// `meta-server` main exit while its sockets are still open. `Err` means the caller must
/// serve it the old way. `GROVEFS_META_THREADS=1` is the operator's escape hatch back to
/// thread-per-connection, for A/B-ing the two planes on one host.
#[cfg(all(feature = "native", target_os = "linux"))]
fn epoll_takeover(
    listener: &TcpListener,
    from_gov: bool,
    rt: Arc<MetaRuntime>,
) -> io::Result<Vec<thread::JoinHandle<()>>> {
    if std::env::var("GROVEFS_META_THREADS").ok().as_deref() == Some("1") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "GROVEFS_META_THREADS=1",
        ));
    }
    let step: super::epoll::Step = Arc::new(meta_epoll_step);
    let joins = super::epoll::spawn(listener, from_gov, rt, step)?;
    let plane = if from_gov { "control" } else { "mount" };
    println!(
        "meta-server: {plane} plane on epoll ({} loops, {} backend workers; GROVEFS_META_THREADS=1 for the thread-per-connection shape)",
        joins.len(),
        super::epoll::worker_count()
    );
    Ok(joins)
}

/// The epoll plane's per-frame step: run the SAME handler body the thread plane runs
/// (`meta_open` / `meta_work` / `control_step` / `gov_one`), but write the response into
/// the connection's frame queue instead of onto its socket.
///
/// Nothing here blocks on I/O toward the client — the socket is owned by the loop, and a
/// connection that cannot drain is retired by it rather than waited on here. Blocking
/// toward the BACKEND is what a worker is for, which is why this runs on the pool.
#[cfg(all(feature = "native", target_os = "linux"))]
fn meta_epoll_step(
    rt: &Arc<MetaRuntime>,
    h: &super::epoll::Handle,
    op: u8,
    body: &[u8],
) -> io::Result<()> {
    use super::epoll::ConnRole;
    let role = match h.role() {
        Some(r) => r,
        // The loop retired this connection while its frame was in flight: the client is
        // gone, and there is nothing to answer.
        None => return Ok(()),
    };
    let mut sink = h.sink();
    match role {
        ConnRole::Handshake => {
            if h.gov_plane() {
                h.set_role(ConnRole::Gov);
                let mut sess: Option<GovSession> = None;
                let keep = gov_one(&mut sink, rt, &mut sess, op, body)?;
                sink.finish()?;
                if let Some(s) = sess {
                    h.put_session(s);
                }
                if !keep {
                    h.kill();
                }
                return Ok(());
            }
            match op {
                M_OPEN => {
                    let sess = meta_open(&mut sink, rt, body)?;
                    sink.finish()?;
                    match sess {
                        // `meta_open` answers one way or the other; a refusal means the
                        // handshake failed and the socket is done, exactly as on a thread.
                        Some(s) => {
                            h.set_role(ConnRole::Work);
                            h.put_session(s);
                        }
                        None => h.kill(),
                    }
                }
                M_PING | M_PUSH => {
                    h.set_role(ConnRole::Peer);
                    let ha = match &rt.ha {
                        // A non-HA node never expects control traffic; ignore it.
                        None => {
                            h.kill();
                            return Ok(());
                        }
                        Some(x) => x.clone(),
                    };
                    let keep = control_step(&mut sink, rt, &ha, op, body)?;
                    sink.finish()?;
                    if !keep {
                        h.kill();
                    }
                }
                _ => {
                    proto::send_response(&mut sink, E_DB, 0, &[])?;
                    sink.finish()?;
                    h.kill();
                }
            }
        }
        ConnRole::Work => {
            let mut sess = match h.take_session::<MetaSession>() {
                Some(s) => s,
                None => {
                    h.kill();
                    return Ok(());
                }
            };
            if op == M_SUBSCRIBE {
                // A derived subscriber registers under its own name AND its physical base,
                // as `serve_subscriber` did on the thread plane; the connection then goes
                // send-only (`ConnRole::Push`), which is what that thread's blocking
                // `recv_request` loop was standing in for.
                let view = sess.view.clone();
                h.put_session(sess);
                epoll_register_subscriber(rt, h, &view);
                return Ok(());
            }
            let keep = meta_work(&mut sink, rt, &mut sess, op, body)?;
            sink.finish()?;
            h.put_session(sess);
            if !keep {
                h.kill();
            }
        }
        ConnRole::Peer => {
            let ha = match &rt.ha {
                None => {
                    h.kill();
                    return Ok(());
                }
                Some(x) => x.clone(),
            };
            let keep = control_step(&mut sink, rt, &ha, op, body)?;
            sink.finish()?;
            if !keep {
                h.kill();
            }
        }
        ConnRole::Gov => {
            let mut sess: Option<GovSession> = h.take_session();
            let keep = gov_one(&mut sink, rt, &mut sess, op, body)?;
            sink.finish()?;
            match sess {
                Some(s) => h.put_session(s),
                // A session that ended (revoked, or its last pinned request) takes the
                // socket with it; the caller was answered before either happened.
                None => h.kill(),
            }
            if !keep {
                h.kill();
            }
        }
        // A subscriber sends no requests; the loop drops its frames before dispatching.
        ConnRole::Push => {}
    }
    Ok(())
}

/// Register an epoll-plane subscriber: ack first, then hand the connection's queue to
/// every bucket. The order is the reverse of `serve_subscriber`'s (register, ack) and
/// deliberately so — on the thread plane a concurrent broadcast could land an event frame
/// BEFORE the subscribe ack, and the client would read the event as its handshake reply.
/// Here both go through one FIFO queue, so the ack is always first.
#[cfg(all(feature = "native", target_os = "linux"))]
fn epoll_register_subscriber(rt: &Arc<MetaRuntime>, h: &super::epoll::Handle, view: &str) {
    let buckets = subscribe_buckets(rt, view);
    let mut sink = h.sink();
    let _ = proto::send_response(&mut sink, 0, 0, &[]);
    if sink.finish().is_err() {
        return;
    }
    let id = NEXT_SUB.fetch_add(1, Ordering::Relaxed);
    h.note_sub(id, buckets.clone());
    let sink = Arc::new(Mutex::new(SubSink::Fd(h.clone())));
    let mut reg = rt.subs.lock();
    for b in &buckets {
        reg.entry(b.clone())
            .or_default()
            .insert(id, Arc::clone(&sink));
    }
}

/// How a sweep interval is spelled in the text an operator reads: whole seconds
/// when it divides evenly (`5s`, not `5000 ms`), milliseconds below that — an
/// embedder may set 250 ms, and `250 / 1000` would say "0s".
fn sweep_span_text(ms: u64) -> String {
    if ms >= 1_000 && ms.is_multiple_of(1_000) {
        format!("{}s", ms / 1_000)
    } else {
        format!("{ms} ms")
    }
}

/// The base each placement name folds to, read in ONE pass over the definitions.
///
/// This is [`def_routing_base`]'s rule — and therefore [`shard_routing_key`]'s —
/// applied to the whole table at once instead of one control-plane read per row:
/// `store.info` is the page an operator opens while a deployment looks wrong, and
/// it must not cost a query per placement row to answer.
///
/// The one shape the bulk walk does not reach is a def whose TREE is gone: the
/// file store enumerates definitions by walking the tree list, so a stray def
/// stays invisible here and is counted under its own name — which is what the
/// row's own text says anyway, and a name with no tree is not a second tree.
fn shard_base_fold(rt: &MetaRuntime) -> HashMap<String, String> {
    let mut fold = HashMap::new();
    for (name, text) in rt.control.list_defs().unwrap_or_default() {
        let def = LayoutRules::parse_def(&text).ok();
        if let Some(base) = def_routing_base(def.as_ref()) {
            fold.insert(name, base.to_string());
        }
    }
    fold
}

/// The ring half of `store.info`'s shard block, folded out of the placement rows.
///
/// `views` counts PHYSICAL BASE TREES, not rows: a lens sitting beside its base
/// names one tree, and the per-row tally this replaces said two. The fold is
/// [`shard_routing_key`]'s, read in bulk through [`shard_base_fold`], so the page
/// and the router cannot disagree about what "a view" is. `rows` keeps the raw
/// count anyway — a derived row in the table is the ADR-0006 §2 breakage, and
/// folding the number away would hide that finding too.
///
/// A row naming a node the ring does not define belongs to NOBODY's tally: it
/// would disappear from every `views`/`rows` count while a mount of that name
/// still refuses with "does not define", so it surfaces as `orphanViews`.
///
/// Pure — no store access, `base_of` injected — so the three verdicts above are
/// testable without a control plane. The READ error is the caller's to ship
/// rather than a zero here: "every instance holds 0 views" reported off an
/// unreadable table is the shape of a false alarm.
fn shard_ring_report(
    nodes: &[super::shard::MetaNode],
    me: &str,
    rows: &[(String, String, String)],
    base_of: impl Fn(&str) -> String,
) -> serde_json::Map<String, serde_json::Value> {
    let named: std::collections::HashSet<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
    let orphans: Vec<String> = rows
        .iter()
        .filter(|(_, m, _)| !named.contains(m.as_str()))
        .map(|(v, m, _)| format!("{v} → {m}"))
        .collect();
    let per_node = nodes
        .iter()
        .map(|n| {
            let mine: Vec<&(String, String, String)> =
                rows.iter().filter(|r| r.1 == n.name).collect();
            let bases: std::collections::HashSet<String> =
                mine.iter().map(|r| base_of(&r.0)).collect();
            serde_json::json!({
                "name": n.name,
                "addr": n.addr,
                "views": bases.len(),
                "rows": mine.len(),
                "here": n.name == me,
                "lastUpdatedAt": newest_stamp(&mine),
            })
        })
        .collect::<Vec<_>>();
    let mut out = serde_json::Map::new();
    out.insert("nodes".into(), serde_json::json!(per_node));
    out.insert("placementRows".into(), serde_json::json!(rows.len()));
    out.insert("orphanViews".into(), serde_json::json!(orphans));
    out
}

/// The newest `updated_at` among `rows`, compared as INSTANTS and shipped as the
/// text the table holds. `Shard` writes `chrono::Local::now().to_rfc3339()`, so
/// the string carries a UTC offset and text order is not time order across zones;
/// the original text goes out because that is what an operator greps for in a
/// peer's log. A value that will not parse (a hand-edited row) sorts below every
/// real one and is still reported rather than dropped.
fn newest_stamp(rows: &[&(String, String, String)]) -> Option<String> {
    rows.iter()
        .max_by_key(|(_, _, at)| stamp_instant(at))
        .map(|(_, _, at)| at.clone())
}

fn stamp_instant(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .map(|d| d.timestamp_micros())
        .unwrap_or(i64::MIN)
}

/// What the placement sweep remembers about itself, for `store.info`.
///
/// `stats` counts the same drops, but the telemetry registry only fills once
/// `stats::enable()` is called — which is a MOUNT flag (`--stats` /
/// `GROVEFS_STATS=1` in `main.rs`), and a meta-server process never sets it. So
/// the two questions an operator actually asks at 3am ("has the sweep ever fired
/// HERE", "when") need a sink that is on by construction: this tally, reported
/// in every shard block, plus the named line the ticker prints when it drops
/// something.
///
/// Held per runtime, like the cache it counts: a restart legitimately resets it,
/// because what it counts is this process's engines.
#[derive(Default)]
struct SweepStats {
    /// Base views dropped because the table named another instance.
    evicted: AtomicU64,
    /// When the last drop happened, in the SAME text the placement table writes
    /// (`chrono::Local::now().to_rfc3339()`) — an operator greps the two against
    /// each other. `None` while nothing has ever been dropped here, which is a
    /// different answer from a timestamp of zero.
    last_at: Mutex<Option<String>>,
}

impl SweepStats {
    /// Record one sweep that dropped `evicted` trees. Only called when there is
    /// something to record — a sweep that found nothing must not move the
    /// instant, or `lastEvictedAt` would degenerate into "the ticker ran".
    fn record(&self, evicted: usize, at: &str) {
        self.evicted.fetch_add(evicted as u64, Ordering::Relaxed);
        *self.last_at.lock() = Some(at.to_string());
    }

    fn total(&self) -> u64 {
        self.evicted.load(Ordering::Relaxed)
    }

    fn last_at(&self) -> Option<String> {
        self.last_at.lock().clone()
    }
}

/// How many frame dispatches this process's isolation layer caught a panic in.
///
/// `null` on the shapes that have no epoll plane at all (non-Linux, or a build
/// without `native`) — "this build cannot dispatch a frame that way" is a
/// different answer from "the plane never panicked", and an operator reading
/// `0` on a box that runs the thread plane would be lied to. Under
/// `GROVEFS_META_THREADS=1` the thread plane serves instead, and a panic there
/// already costs exactly one connection (it kills that thread), which is the
/// same fact `framePanics` reports for the epoll shape.
fn frame_panics_report() -> Option<u64> {
    #[cfg(all(feature = "native", target_os = "linux"))]
    {
        Some(super::epoll::frame_panics())
    }
    #[cfg(not(all(feature = "native", target_os = "linux")))]
    {
        None
    }
}

/// How many times this process's *loop-side* isolation layer caught a panic in the
/// event loop itself (accept / read / write / sweep), as opposed to in a worker's
/// frame dispatch (`framePanics`). The two are separate because the blast radius
/// is separate: an uncaught frame panic costs one connection's answer, an
/// uncaught loop panic costs every connection that loop was holding — while the
/// port stays bound and the peer just waits.
///
/// Same `null` rule as [`frame_panics_report`]: shapes with no epoll plane have
/// no loop thread to guard, and reporting `0` there would be a different lie.
fn loop_panics_report() -> Option<u64> {
    #[cfg(all(feature = "native", target_os = "linux"))]
    {
        Some(super::epoll::loop_panics())
    }
    #[cfg(not(all(feature = "native", target_os = "linux")))]
    {
        None
    }
}

// --- REFUSALS AT A RESOURCE LIMIT -----------------------------------------
//
// Two limits can be spent at the exact moment the kernel hands over a new
// connection, and an operator's next action differs between them, so they get
// two counters instead of one:
//
// * `EMFILE`/`ENFILE` from `accept` -> `fdRefusals` -> "raise `LimitNOFILE`";
// * the OS refusing a connection thread -> `spawnRefusals` -> "the thread
//   budget is the wall" (`LimitNPROC`, `RLIMIT_AS`, a cgroup `pids.max`).
//
// Both are process-wide and shared by the two planes (epoll loops and
// thread-per-connection), for the same reason `framePanics` is process-wide:
// the question being answered is about this process, not about which loop was
// unlucky enough to see the wall. Neither counter measures availability — a
// refusal is still a refused client. What they pin down is the FAILURE SHAPE:
// every one of them also prints exactly one stderr line naming the cause, so
// "we hit the ceiling" is something an operator can read from `store.info`
// instead of having to have been watching the log when it happened, and the
// shape this file guarantees (refuse explicitly, never accept-into-a-void) is
// checkable rather than assumed.
static FD_REFUSALS: AtomicU64 = AtomicU64::new(0);
static SPAWN_REFUSALS: AtomicU64 = AtomicU64::new(0);

/// The process-wide reserve slot; see [`claim_reserve`] and [`refill_reserve`].
static RESERVE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// `store.info`'s `fdRefusals`: new connections refused at the fd ceiling.
pub(super) fn fd_refusals() -> u64 {
    FD_REFUSALS.load(Ordering::Relaxed)
}

/// `store.info`'s `spawnRefusals`: new connections refused because no thread
/// could be started for them (the thread-per-connection shape only).
pub(super) fn spawn_refusals() -> u64 {
    SPAWN_REFUSALS.load(Ordering::Relaxed)
}

/// Count one refusal and return its ordinal — the `refused #<n>` in the stderr
/// line, so log and counter can be reconciled by eye.
fn note_refusal(c: &AtomicU64) -> u64 {
    c.fetch_add(1, Ordering::Relaxed) + 1
}

/// The fd-ceiling count for the shared counter. The epoll plane's accept path
/// calls this from [`crate::remote::meta::epoll`].
pub(super) fn note_fd_refusal() -> u64 {
    note_refusal(&FD_REFUSALS)
}

/// One spare fd, held for the moment it is needed: `/dev/null` read-only, so it
/// costs nothing to keep and never blocks.
///
/// Why a refusal needs it: with `EMFILE` already hit the process holds every fd
/// it is allowed, so `accept` cannot even run — there is no number to put the
/// new socket into. The kernel has finished the three-way handshake by then and
/// the connection sits in the backlog, level-triggered readable: not taking it
/// neither progresses nor errors, and the client sees "connected, then nothing,
/// forever". Measured 2026-11-29 (`RLIMIT_NOFILE=128`, real `M_OPEN` handshake
/// plus one `getattr` per connection): the 86th connection got no answer within
/// 5 s while the server stayed alive. Paying the reserve buys exactly one
/// `accept`, which is then answered with an RST (see [`rst`]), and the reserve
/// is refilled. A `-1` return means even the reserve could not be opened; the
/// callers then log the refusal they could not send instead of pretending.
pub(super) fn open_reserve() -> std::os::unix::io::RawFd {
    // A literal path: the `CString` cannot fail, and if it somehow did the only
    // honest answer is "no reserve".
    let c = match std::ffi::CString::new("/dev/null") {
        Ok(v) => v,
        Err(_) => return -1,
    };
    unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) }
}

/// The reserve, ONE per process (`-1` = none in hand). Every accept loop in the
/// process — both planes, `LOOPS` loops each — claims the same slot, for two
/// reasons:
///
/// * the cost is one fd and it must not multiply with the loop count;
/// * one slot can only be spent once. Per-loop reserves measured 2026-11-29
///   (`tests/fd_pressure.rs`, `RLIMIT_NOFILE=128`) turned into the shape they are
///   meant to remove: loop A paid its reserve to accept a real connection, could
///   not refill it (the ceiling again, the slot now belongs to that connection)
///   and so could no longer refuse anything — every later client hung.
///
/// A refusal is therefore: [`accept_window`] → `claim_reserve` (the only free slot
/// we own) → `accept` → RST → `drop` → `refill_reserve`. The net cost is zero,
/// which is why one slot serves the whole process.
pub(super) fn claim_reserve() -> std::os::unix::io::RawFd {
    RESERVE.swap(-1, Ordering::AcqRel)
}

/// Take back a reserve if any slot is free, and — this is the part that decides
/// whether refusals stay possible — do it BEFORE the next `accept` can spend that
/// slot on a real connection. Called once per event-loop tick and on the idle
/// sleep of the stoppable accept loops; a refusal path also calls it once before
/// giving up, and every refusal path calls it INSIDE [`accept_window`] after it
/// has dropped the socket it reset.
///
/// What it honestly cannot do: manufacture a slot. With the ceiling held by live
/// connections and no fd ever released, there is no `accept` at all, so the
/// refusal degrades to the log line the callers print. That is the boundary of
/// this trick, stated rather than papered over.
pub(super) fn refill_reserve() {
    if RESERVE.load(Ordering::Relaxed) >= 0 {
        return;
    }
    let fd = open_reserve();
    if fd < 0 {
        return; // still at the ceiling; whoever frees a slot next tick claims it
    }
    // Only the empty case may be filled: a competing loop got there first, and
    // the extra fd we just opened must go back or the reserve itself becomes the
    // leak it was meant to prevent.
    if RESERVE
        .compare_exchange(-1, fd, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        unsafe {
            let _ = libc::close(fd);
        }
    }
}

/// The fd-affording window: one lock, held across any sequence that frees an fd
/// and expects to be the one that gets it back.
///
/// Why it is needed: closing the reserve makes exactly ONE descriptor free, and
/// `accept` is not the only thing in the process that wants a number. With two
/// event loops per plane both accepting from the same listener, the slot freed by
/// loop A's `close(reserve)` was taken by loop B's ordinary `accept4` — a real
/// connection, kept open by a live mount, so the number never came back. A
/// measured run on 2026-11-29 (`tests/fd_pressure.rs`, `RLIMIT_NOFILE=128`,
/// `GROVEFS_META_THREADS` off) refused 5 connections and then went back to the
/// very shape the reserve exists to remove: `attempts=86`, `NO ANSWER WITHIN
/// 5000ms`, and a stderr full of `accept failed: Too many open files ... (fd
/// limit; raise LimitNOFILE)` — the fallback lines, printed because there was no
/// reserve left to pay for a refusal.
///
/// So: an ordinary `accept` takes it for the duration of the one syscall, and a
/// refusal takes it for `close → accept → RST → drop → refill`. Inside that
/// window nothing else in the accept path can spend the freed number, which is
/// what makes `refill_reserve` after a refusal succeed. Neither holder can block
/// while holding it (the listener is non-blocking on every path that takes it),
/// and the lock is never nested, so the cost is one uncontended mutex per
/// connection setup.
///
/// Poison is ignored on purpose: a panic inside an accept would otherwise leave
/// the window permanently held and the port permanently deaf, which is a worse
/// failure than the one that panicked.
pub(super) fn accept_window() -> std::sync::MutexGuard<'static, ()> {
    static WINDOW: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WINDOW
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Make this socket send **RST** rather than FIN on its next `drop`/`close`, so
/// the peer's `connect`/first read fails with `ECONNRESET` instead of waiting on
/// a connection that will never be answered. Same technique the epoll plane uses
/// for a connection it must retire with bytes still queued.
pub(super) fn rst(sock: &TcpStream) {
    use std::os::unix::io::AsRawFd;
    let l = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    let _ = unsafe {
        libc::setsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            &l as *const libc::linger as *const libc::c_void,
            std::mem::size_of::<libc::linger>() as libc::socklen_t,
        )
    };
}

/// Did this error mean "no fd left to put a socket into" (`EMFILE` per process,
/// `ENFILE` system-wide)? `ErrorKind` is not specific enough here — both map to
/// `Other` on the std versions this crate is built against.
fn over_fd_limit(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::EMFILE) | Some(libc::ENFILE)
    )
}

/// Take one connection out of the backlog and refuse it explicitly. See
/// [`open_reserve`] for why this is impossible without a paid-for fd; without
/// the rescue the client's only signal is a timeout.
///
/// `plane` is the log-line name (`"meta"`, `"control"`). Works for both the
/// blocking `incoming()` shape and the stoppable non-blocking one: the error we
/// are reacting to only occurs when a connection IS pending, so the extra
/// `accept` cannot park the loop.
fn refuse_over_limit(listener: &TcpListener, plane: &str, e: &io::Error) {
    // The window FIRST: paying the reserve only buys the refusal if no other
    // accept spends the freed number before ours does (see [`accept_window`]).
    // A refusal reached from the blocking `incoming()` loop is the one shape
    // that is only partly covered: that loop's own accept sits inside the
    // iterator and cannot take the window (it would hold it while parked), so
    // another thread blocked in `incoming()` could still be handed the freed
    // number. It costs one legitimate connection, and the next tick's
    // `refill_reserve` takes the reserve back; what must never happen — the
    // reserve going out to a real connection for good — needs two loops
    // accepting from the same listener, which is the event-loop shape covered
    // above.
    let _window = accept_window();
    let mut slot = claim_reserve();
    if slot < 0 {
        refill_reserve();
        slot = claim_reserve();
    }
    if slot < 0 {
        eprintln!("{plane} accept failed: {e} (fd limit; raise LimitNOFILE)");
        return;
    }
    unsafe {
        let _ = libc::close(slot);
    }
    match listener.accept() {
        // `s` drops at the end of the arm, which is where the RST goes out.
        Ok((s, _)) => {
            rst(&s);
            let n = note_fd_refusal();
            eprintln!("{plane}: fd limit reached, connection reset (refused #{n}; raise LimitNOFILE)");
        }
        // The reserve bought no socket after all (something else in the process
        // took the freed slot first, or the peer gave up). Keep the real errno in
        // the log; do not claim a reset that was never sent.
        Err(again) => {
            eprintln!("{plane} accept failed: {again} (fd limit; raise LimitNOFILE)")
        }
    }
    refill_reserve();
}

/// One thread for one accepted connection — but only if the OS hands one over.
///
/// `thread::spawn` PANICS when it cannot allocate a thread, and a panic inside
/// an accept loop costs the whole plane: the loop thread dies, the listener it
/// owns drops, the port stops answering for everyone instead of for the one
/// client that could not be served. So the failure is handled here instead:
/// reset that socket (the caller gets `ECONNRESET` rather than a handshake that
/// is never answered), log the cause once, count it in [`SPAWN_REFUSALS`], and
/// let the loop keep running at reduced capacity.
///
/// The fd is handed over as a number and re-wrapped INSIDE the thread on
/// purpose: on the error path `spawn` drops its closure, and a closure owning a
/// `TcpStream` would drop it there — a FIN, which is precisely the silent shape
/// this function exists to prevent. Owning the number lets the caller reset it.
/// `into_raw_fd` makes this the only owner, so exactly one of the two paths
/// reclaims it.
fn spawn_conn(plane: &str, s: TcpStream, run: impl FnOnce(TcpStream) + Send + 'static) -> bool {
    use std::os::unix::io::{FromRawFd, IntoRawFd};
    let fd = s.into_raw_fd();
    let task = move || run(unsafe { TcpStream::from_raw_fd(fd) });
    match thread::Builder::new().spawn(task) {
        Ok(_) => true,
        Err(e) => {
            let sock = unsafe { TcpStream::from_raw_fd(fd) };
            rst(&sock);
            let n = note_refusal(&SPAWN_REFUSALS);
            eprintln!(
                "{plane}: cannot start a connection thread ({e}); connection reset (refused #{n})"
            );
            false
        }
    }
}

/// How many `view → instance` pairs one sweep line may name. Past that the
/// count is the fact and the names are noise, so the tail collapses.
const EVICT_LINE_PAIRS: usize = 8;

/// The dropped trees spelled out: each base view and the instance the table now
/// points at. `residentEngines` that will not fall used to be answered by
/// restarting the process with instrumentation; this line is what says so
/// without that.
fn evicted_line_text(evicted: &[(String, String)]) -> String {
    let mut parts: Vec<String> = evicted
        .iter()
        .take(EVICT_LINE_PAIRS)
        .map(|(v, m)| format!("{v} → {m}"))
        .collect();
    let rest = evicted.len().saturating_sub(EVICT_LINE_PAIRS);
    if rest > 0 {
        parts.push(format!("+{rest} more"));
    }
    parts.join(", ")
}

/// Drop the cached trees this instance no longer serves.
///
/// A cross-instance move rewrites ONE ROW, and the instance that used to hold
/// the tree keeps its engine open: an established mount re-resolves through that
/// cache on every op, so without this sweep the deposed process would keep
/// writing to a tree the placement table no longer points at. The in-process
/// `view move` path solves this by calling [`MetaRuntime::evict`] directly, and
/// cannot — it is a different process. So the row is the message and the ticker
/// is the delivery: the window is one sweep interval, on a sharded deployment
/// only. Returns the dropped base views with the instance the table now names
/// for each, which is what the sweep line and `rt.sweep` are built from.
fn evict_misplaced(rt: &MetaRuntime) -> Vec<(String, String)> {
    let Some(sh) = &rt.shard else {
        return Vec::new();
    };
    let map = match sh.placement_map() {
        Ok(m) => m,
        // A control plane that will not answer says nothing: keep serving what is
        // open rather than dropping live trees on a transient error.
        Err(_) => return Vec::new(),
    };
    let me = sh.me().name.clone();
    let out: Vec<(String, String)> = rt
        .cache
        .lock()
        .keys()
        .filter_map(|v| {
            let home = map.get(v)?;
            if home == &me {
                return None;
            }
            Some((v.clone(), home.clone()))
        })
        .collect();
    if out.is_empty() {
        return out;
    }
    let names: Vec<String> = out.iter().map(|(v, _)| v.clone()).collect();
    let (mut cache, mut views, mut bases, mut defs) = (
        rt.cache.lock(),
        rt.views.lock(),
        rt.bases.lock(),
        rt.defs.lock(),
    );
    let hit = |name: &str| names.iter().any(|v| v == name);
    // A derived name (lens/fork/bias) follows its BASE: the base tree moved, so
    // every shape built on it belongs to the other instance too. (`derived` is
    // collected first because it filters `bases`, which the loop then mutates.)
    let derived: Vec<String> = bases
        .iter()
        .filter(|(_, base)| hit(base))
        .map(|(name, _)| name.clone())
        .collect();
    for name in derived {
        views.remove(&name);
        bases.remove(&name);
        defs.remove(&name);
    }
    for v in &names {
        cache.remove(v);
        views.remove(v);
        bases.remove(v);
        defs.remove(v);
    }
    drop((cache, views, bases, defs));
    rt.sweep.record(out.len(), &chrono::Local::now().to_rfc3339());
    crate::stats::count(crate::stats::Counter::ShardEvicted, out.len() as u64);
    out
}

fn serve_runtime(listener: TcpListener, rt: Arc<MetaRuntime>) {
    // One ticker carries two jobs: engine eviction (an idle view releases its
    // WHOLE pool) and pool reaping (a burst above the warm floor is shed back).
    // The second is what makes a mounted view's idle writers reclaimable at
    // all — eviction can never reach a mounted view, sessions pin the engine.
    // Reaping is only worth a thread on a PG backend; SQLite holds no
    // per-view PG backends, so the pre-eviction "no sweeper" behavior of the
    // LAN-trusted test server (`engine_idle_ms == 0`) stays exactly as it was.
    let pg_reap = matches!(rt.store, StoreKind::Pg(_)) && crate::pg_store::pool_idle_ms() > 0;
    if rt.engine_idle_ms > 0 || pg_reap || rt.shard.is_some() {
        let sw = rt.clone();
        thread::spawn(move || loop {
            // Sweep at half the window each job is configured with, bounded to
            // 1s–60s, and take the SHORTER of the two: eviction wants to land
            // within ≤1.5× its idle window, and a reaper that sleeps longer
            // than the reap TTL would stretch an operator's `--pg-pool-idle-secs
            // 5` into a minute of held burst connections.
            let evict = if sw.engine_idle_ms > 0 {
                (sw.engine_idle_ms / 2).clamp(1_000, 60_000)
            } else {
                u64::MAX
            };
            let reap = (crate::pg_store::pool_idle_ms() / 2).clamp(1_000, 60_000);
            let mut nap = evict.min(reap);
            if let Some(sh) = &sw.shard {
                // `--shard-sweep-secs`, read off the ring: a never-sweeping shard
                // is refused at start-up, so this is always a real interval.
                nap = nap.min(sh.sweep_ms());
            }
            // Sleep in slices, not in one `nap`: this thread holds its own clone of
            // the runtime, and under a PG backend the runtime owns the per-view
            // connection pools. Measured 2026-11-28, a single 60 s sleep per tick
            // meant a stopped instance kept ~8 control-plane sessions open until it
            // woke — ten cases of that walks this suite through
            // `max_connections`. With slices a stop is seen within 200 ms.
            let mut left = nap;
            while left > 0 && !sw.stopping() {
                let slice = left.min(200);
                thread::sleep(std::time::Duration::from_millis(slice));
                left = left.saturating_sub(slice);
            }
            if sw.stopping() {
                // A coming-down instance stops sweeping as well: the threads that
                // answer requests are already leaving, and another eviction line
                // after them would only be noise in a test log.
                break;
            }
            let gone = evict_idle(&sw);
            if gone > 0 {
                println!(
                    "meta-server: evicted {} (>{}s idle, no sessions)",
                    crate::cli_style::plural(gone, "idle engine", "idle engines"),
                    sw.engine_idle_ms / 1000
                );
            }
            let shed = reap_pools(&sw);
            if shed > 0 {
                // Per-view windows may differ (a `view pool --idle-secs` override
                // beats the process value), so the line names the process default
                // as what it is: the floor of the sweep interval, not the TTL that
                // necessarily fired.
                println!(
                    "meta-server: reaped {} back to their warm floor (process window {}s, per-view overrides honored)",
                    crate::cli_style::plural(shed, "idle PG pool connection", "idle PG pool connections"),
                    crate::pg_store::pool_idle_ms() / 1000
                );
            }
            let lost = evict_misplaced(&sw);
            if !lost.is_empty() {
                // Name the trees and the instance the table sent them to: a
                // bare count is the question "which view, and where did it go",
                // and the answer used to cost a read of a peer's table plus a
                // guess about this process's cache.
                println!(
                    "meta-server: dropped {} the placement table now names another instance for: {} (`view move --to-meta`)",
                    crate::cli_style::plural(lost.len(), "cached tree", "cached trees"),
                    evicted_line_text(&lost),
                );
            }
        });
    }
    // The epoll plane owns both directions of a connection (read, frame split, write,
    // lifetime), so the per-connection thread disappears: an idle mount, a subscriber
    // waiting for an invalidation and a half-open peer cost a buffer, not an OS thread
    // with an 8 MiB stack. On failure (or `GROVEFS_META_THREADS=1`, or a non-Linux host)
    // fall through to the historical shape below, which stays supported.
    //
    // The join is not ceremony: `serve_runtime` is the meta-server's foreground service,
    // and the caller's `for stream in listener.incoming()` loop is what used to keep the
    // process alive. Ownership of the sockets moves to the loop threads, so this thread
    // parks on them. If they ever do return (a loop that could not start, an exit we did
    // not expect) the ORIGINAL listener is still open — `spawn` only ever dup'd it — so
    // falling through resumes service on the historical shape instead of letting the
    // process go quietly deaf.
    #[cfg(all(feature = "native", target_os = "linux"))]
    if let Ok(joins) = epoll_takeover(&listener, false, rt.clone()) {
        for j in joins {
            let _ = j.join();
        }
        if rt.stopping() {
            // Not a degraded plane — somebody asked this instance to come down.
            // Falling through would resume service on the ORIGINAL listener,
            // re-opening a port the caller just watched close.
            return;
        }
        eprintln!(
            "meta-server: mount plane event loops exited; resuming thread-per-connection accept"
        );
    }
    accept_loop_meta(listener, rt);
}

/// The shape [`accept_loop_meta`] / [`accept_loop_gov`] take once a
/// [`ServerStop`] handle was handed out. A blocking `incoming()` can never
/// observe the shutdown flag, so an armed server waits on its listener with a
/// short timeout instead: the cost is one 5 ms sleep per idle tick INSIDE A TEST,
/// and the gain is that `stop()` actually ends the loop, after which the
/// caller's owned listener drops — which is what closes the port a mount then
/// fails to dial. `true` = served until stopped; `false` = could not arm, and
/// the caller must keep the historical blocking shape instead of going deaf.
fn accept_loop_stoppable(
    listener: &TcpListener,
    rt: Arc<MetaRuntime>,
    plane: &str,
    on_conn: impl Fn(TcpStream, Arc<MetaRuntime>),
) -> bool {
    if let Err(e) = listener.set_nonblocking(true) {
        // Cannot poll without going non-blocking: say so loudly and hand service
        // back to the historical shape rather than pretending a stop will land.
        eprintln!("meta {plane}: cannot arm the stoppable accept loop: {e}");
        return false;
    }
    // The refusal slot is process-wide and lives in `RESERVE`; this loop only
    // tries to hold on to it while it has nothing to do, so a released fd is
    // claimed for refusing before some other accept can spend it on a real
    // connection.
    while !rt.stopping() {
        // The window covers the syscall itself, not the connection handling
        // after it, so an idle loop never holds it and a refusal in the other
        // plane waits one `accept` at most.
        let got = {
            let _window = accept_window();
            listener.accept()
        };
        match got {
            Ok((s, _)) => on_conn(s, rt.clone()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                refill_reserve();
                thread::sleep(std::time::Duration::from_millis(5));
            }
            // The fd ceiling: a pending connection the loop cannot be handed a
            // number for. Refuse it explicitly rather than leaving it in the
            // backlog, where the client's only signal is a timeout.
            Err(e) if over_fd_limit(&e) => refuse_over_limit(listener, plane, &e),
            Err(e) => eprintln!("meta {plane} accept failed: {e}"),
        }
    }
    true
}

/// The thread-per-connection mount plane: one thread per accepted socket, for as long as
/// that socket lives. Kept for `GROVEFS_META_THREADS=1`, for non-Linux builds, and as the
/// fallback if the event loops cannot start.
fn accept_loop_meta(listener: TcpListener, rt: Arc<MetaRuntime>) {
    if rt.stop_armed()
        && accept_loop_stoppable(&listener, rt.clone(), "meta", |s, rt| {
            crate::remote::enable_tcp_keepalive(&s);
            spawn_conn("meta", s, move |s| {
                if let Err(e) = handle_meta_conn(s, rt) {
                    if e.kind() != io::ErrorKind::UnexpectedEof {
                        eprintln!("meta conn error: {e}");
                    }
                }
            });
        })
    {
        return;
    }
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                // One thread per connection (mount work socket, event
                // subscriber, HA peer): a half-open peer must not pin the
                // thread, the mount's `subs` entry and thus the view's engine
                // (PG: 8 writers + 4 readers) forever — keepalive breaks the
                // blocked read in ~2 min so the existing cleanup chain
                // (subscriber removal → idle eviction) can run.
                crate::remote::enable_tcp_keepalive(&s);
                let rt = rt.clone();
                spawn_conn("meta", s, move |s| {
                    if let Err(e) = handle_meta_conn(s, rt) {
                        if e.kind() != io::ErrorKind::UnexpectedEof {
                            eprintln!("meta conn error: {e}");
                        }
                    }
                });
            }
            Err(e) if over_fd_limit(&e) => refuse_over_limit(&listener, "meta", &e),
            Err(e) => eprintln!("meta accept failed: {e}"),
        }
    }
}

// ---------------------------------------------------------------------------
// REMOTE CONTROL PLANE (governance over the wire)
// ---------------------------------------------------------------------------
//
// Why a second listener instead of a new op on the filesystem port: an admin
// entrance must be separable from the mount plane by firewall/netns, and a
// mount session must never be able to reach a governance op. Why in THIS
// process: it is the only one that holds the backend connection (a PG URI) or
// the local `<meta-dir>`, so the operator's credential replaces a database
// password. Every call is authenticated as `Scope::Admin` and audited.
//
// The framing is one request / one response per governance verb (see
// `proto::OP_CONTROL`). A caller that sends `"pin": true` gets its credential
// kept on the socket, so its later requests skip the connect, the thread spawn
// and the two store queries an authentication costs; a caller that sends
// nothing gets the classic one-request connection, which is what every CLI
// invocation still asks for. The session is bounded on purpose
// ([`GOV_PINNED_REQUESTS`], [`GOV_PINNED_IDLE`]) so an identity cannot outlive
// the process that opened it, and it is re-checked against the store on the
// same [`crate::apikeys::KEY_RECHECK`] tick a live mount is.
fn gov_accept(listener: TcpListener, rt: Arc<MetaRuntime>) {
    // Same two planes here, and the governance port is served by its own loops: an admin
    // call that waits on the control store must not be able to delay a mount's frames.
    // As on the mount plane this thread parks on the loops for the life of the process —
    // it is the thread `serve_on_meta_auth` spawned to BE the accept loop.
    #[cfg(all(feature = "native", target_os = "linux"))]
    if let Ok(joins) = epoll_takeover(&listener, true, rt.clone()) {
        for j in joins {
            let _ = j.join();
        }
        if rt.stopping() {
            // Same rule as the mount plane: a stop is not a failed takeover.
            return;
        }
        eprintln!(
            "meta-server: control plane event loops exited; resuming thread-per-connection accept"
        );
    }
    accept_loop_gov(listener, rt);
}

/// The thread-per-connection governance plane (see [`accept_loop_meta`]). A pinned admin
/// session is held open BETWEEN requests by design, so each one carries a thread until
/// [`GOV_PINNED_IDLE`] or keepalive ends it; the epoll plane enforces the same bound in
/// its sweep instead.
fn accept_loop_gov(listener: TcpListener, rt: Arc<MetaRuntime>) {
    if rt.stop_armed()
        && accept_loop_stoppable(&listener, rt.clone(), "control", |s, rt| {
            crate::remote::enable_tcp_keepalive(&s);
            spawn_conn("control", s, move |s| {
                if let Err(e) = handle_gov_conn(s, &rt) {
                    if e.kind() != io::ErrorKind::UnexpectedEof {
                        eprintln!("control conn error: {e}");
                    }
                }
            });
        })
    {
        return;
    }
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                // Keepalive on top of the read bound in `handle_gov_conn`: a
                // pinned connection is held open by design, so the timeout is
                // what stops a gateway that died mid-session from pinning a
                // thread forever, and keepalive is what notices the host itself
                // went away (~2 min).
                crate::remote::enable_tcp_keepalive(&s);
                let rt = rt.clone();
                spawn_conn("control", s, move |s| {
                    if let Err(e) = handle_gov_conn(s, &rt) {
                        if e.kind() != io::ErrorKind::UnexpectedEof {
                            eprintln!("control conn error: {e}");
                        }
                    }
                });
            }
            Err(e) if over_fd_limit(&e) => refuse_over_limit(&listener, "control", &e),
            Err(e) => eprintln!("control accept failed: {e}"),
        }
    }
}

/// One governance response: `STATUS 0` with an `{ok,r}` / `{ok:false,e}`
/// envelope in the body. Failures are NEVER a transport-level status, so a
/// caller can tell "the op said no" from "the server went away".
fn gov_reply<W: Write>(s: &mut W, result: serde_json::Value, err: Option<&str>) -> io::Result<()> {
    gov_reply_pinned(s, result, err, false)
}

/// [`gov_reply`] plus the answer to a pinning caller's question "may I send
/// another request on this socket?". `pinned` is only ever ADDED when true, so
/// the envelope a one-shot caller parses — and every caller built before
/// sessions existed — is byte-identical to the old one, and silence means no.
fn gov_reply_pinned<W: Write>(
    s: &mut W,
    result: serde_json::Value,
    err: Option<&str>,
    pinned: bool,
) -> io::Result<()> {
    let mut env = match err {
        Some(e) => serde_json::json!({"ok": false, "e": e}),
        None => serde_json::json!({"ok": true, "r": result}),
    };
    if pinned {
        env["pinned"] = serde_json::json!(true);
    }
    let data = serde_json::to_vec(&env).unwrap_or_default();
    proto::send_response(s, 0, 0, &data)
}

/// The caller behind one governance connection, decided from the request body.
///
/// Two shapes arrive on this port and they must not be confused:
///
/// - **an operator** — an admin-scope account key and NO `account` field. That
///   key already means full governance everywhere in GroveFS (`grovefs view`,
///   `grovefs apikey`, MCP), so it keeps exactly those rights and is attributed
///   by key owner;
/// - **a console user** — the SAME admin key (the gateway holds it; it is the
///   only credential that can reach this port) plus `account`, the signed-in
///   web account. That account is re-read from the store on every call and the
///   ACL below applies to it.
///
/// The trust boundary is therefore the admin key, not the `account` field: a
/// process that can read the key could name anyone, but it can already do
/// everything the key permits, so nothing is gained. What the field buys is
/// ATTRIBUTION and per-user LIMITATION — which is the whole point of putting a
/// console in front of this port: many people, few shared credentials, and each
/// person's reach bounded by their delegations. `grovefs web` is the only thing
/// that ever sets it, and it refuses to start without the key.
fn gov_actor(
    rt: &Arc<MetaRuntime>,
    account: &str,
    authed: &crate::apikeys::AuthedKey,
) -> Result<crate::webauth::Principal, String> {
    if account.is_empty() {
        return Ok(crate::webauth::Principal::operator(
            authed.owner.as_deref().unwrap_or(&authed.label),
        ));
    }
    let store = rt.web_auth.as_deref().ok_or_else(|| {
        "this server has no web account store, so it cannot accept an `account` on a control call \
         (start the meta-server with --control-listen; sign-ins are checked by that process)"
            .to_string()
    })?;
    crate::webauth::Principal::lookup(store, account)
}

/// Verify a console sign-in HERE, where the password digests live. The gateway
/// deliberately cannot check a password: it holds no digests, so the answer to
/// "is this the right password" has to come from the store, and the store is
/// only open in the process that owns it. Returns the same shape a successful
/// `login` reply needs, and one identical refusal for "no such account" and
/// "wrong password".
fn gov_login(rt: &Arc<MetaRuntime>, a: &serde_json::Value) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let store = rt.web_auth.as_deref().ok_or_else(|| {
        "this server has no web account store — start it with --control-listen to get sign-ins"
            .to_string()
    })?;
    let account = crate::webauth::normalize_account(&req_str(a, "account")?)?;
    let password = req_str(a, "password")?;
    let ok = store.login(&account, &password)?;
    Ok(json!({
        "account": ok.account,
        "role": ok.role.as_str(),
        "bases": ok.bases,
    }))
}

/// One retention pass: drop `mcp_calls` rows older than the window, and say so
/// only when rows actually went (a sweep that prints every ~hour would bury the
/// startup lines that matter). A refusal is reported because the next pass will
/// hit the same wall — an operator wants to know the table is not being trimmed.
/// Returns how many rows actually went, so `audit.retention.set` can report the
/// real cut instead of re-counting AFTER the delete (which always reads zero).
fn reap_audit(rt: &Arc<MetaRuntime>, window: &str) -> usize {
    let Some(keys) = rt.ctl_keys.as_ref() else {
        return 0;
    };
    let Ok(cutoff) = crate::apikeys::cutoff_from_age(window) else {
        eprintln!(
            "meta-server: --audit-retention '{window}' is not a duration (use 45m, 24h, 90d…); no audit sweep is running"
        );
        return 0;
    };
    match keys.purge_calls_older_than(&cutoff) {
        Ok(0) => 0,
        Ok(n) => {
            println!(
                "meta-server: audit retention '{window}' dropped {} older than {cutoff}",
                crate::cli_style::plural(n, "mcp_calls row", "mcp_calls rows")
            );
            n
        }
        Err(e) => {
            eprintln!("meta-server: audit retention sweep failed: {e}");
            0
        }
    }
}

/// Requests one pinned governance session answers before the server closes the
/// socket for its caller's next request to reopen, and how long it may stay
/// silent first. Both are bounds on an identity held on someone else's behalf;
/// the client is always answered before a connection ends, so nothing is ever
/// lost to a bound — the next call simply opens a socket and pays one
/// authentication again.
const GOV_PINNED_REQUESTS: usize = 512;
const GOV_PINNED_IDLE: Duration = Duration::from_secs(300);

/// The credential one governance connection answers for once its caller asked
/// to be pinned. Holding it is the entire saving: an authenticated request costs
/// two store queries (an `api_keys` SELECT plus the `last_used_at` UPDATE), and
/// a session does not repeat them per request.
struct GovSession {
    authed: crate::apikeys::AuthedKey,
    /// The next liveness re-check, on the cadence the mount plane keeps.
    check: Instant,
    /// Requests answered so far, against [`GOV_PINNED_REQUESTS`].
    served: usize,
}

/// Serve one governance connection: the classic one request / one response for a
/// caller that does not ask to be pinned, a bounded loop for one that does.
///
/// Both directions of a version skew are handled on purpose, not by luck:
/// - an OLD client against this server sends one request, reads the reply and
///   closes; the next read here hits EOF and the thread exits, which is the same
///   ending it always had with one extra `recv`;
/// - a reply to a caller that did not ask to be pinned carries no `pinned`
///   field, so a newer client never pools it. No second request is ever written
///   into a socket the server has already forgotten, so no op can be lost to the
///   skew.
fn handle_gov_conn(mut sock: TcpStream, rt: &Arc<MetaRuntime>) -> io::Result<()> {
    let _ = sock.set_nodelay(true);
    // A pinned session is held open BETWEEN requests by design, so it must not
    // be held open forever by an accident: a caller that vanishes mid-session
    // costs one thread until this fires, and nothing after it.
    let _ = sock.set_read_timeout(Some(GOV_PINNED_IDLE));
    let mut sess: Option<GovSession> = None;
    loop {
        let (op_code, body) = match proto::recv_request(&mut sock) {
            Ok(v) => v,
            // Silence past the idle bound, or a client that went away between
            // requests: both are a normal end of life, not an error to print.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::UnexpectedEof
                ) =>
            {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if gov_one(&mut sock, rt, &mut sess, op_code, &body)? {
            continue;
        }
        return Ok(());
    }
}

/// Answer ONE governance request on `sock`; `Ok(true)` means the connection may
/// carry another. Every other outcome has been replied to and closes the socket
/// — a wrong op code, an unreadable body, a caller the store will not
/// authenticate, a session that just served its last request.
///
/// The order of the gates is the one this handler has always had and it matters:
/// credential first (nothing is audited as anybody until somebody is proven),
/// then the sign-in case, then the console account's delegations, then the op.
fn gov_one<W: Write>(
    sock: &mut W,
    rt: &Arc<MetaRuntime>,
    sess: &mut Option<GovSession>,
    op_code: u8,
    body: &[u8],
) -> io::Result<bool> {
    if op_code != proto::OP_CONTROL {
        gov_reply(
            sock,
            serde_json::Value::Null,
            Some(&format!(
                "this port speaks governance only (expected op {}, got {op_code}) — a mount must use --listen",
                proto::OP_CONTROL
            )),
        )?;
        return Ok(false);
    }
    let req: serde_json::Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            gov_reply(
                sock,
                serde_json::Value::Null,
                Some(&format!("malformed control request: {e}")),
            )?;
            return Ok(false);
        }
    };
    // "Keep my credential on this socket." Only the gateway's pool asks; a CLI
    // leaves the field off and gets the one-request connection it expects.
    let want_pin = req.get("pin").and_then(|v| v.as_bool()).unwrap_or(false);
    let op = req.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let args = req.get("a").cloned().unwrap_or(serde_json::Value::Null);
    // The web console's per-user attribution: WHO signed in, and from where. Only
    // the `account` half is checked against the store; `ip` is a label, taken
    // from the gateway's own view of the socket (it is the gateway that sees the
    // browser, not this server), and it is recorded verbatim so an audit line
    // cannot be made to look like someone else's by a crafted value that happens
    // to parse — it is a string in a detail column, nothing more.
    let account = req.get("account").and_then(|v| v.as_str()).unwrap_or("");
    let ip = req.get("ip").and_then(|v| v.as_str()).unwrap_or("");
    let actor = |owner: &str| {
        if account.is_empty() {
            owner.to_string()
        } else {
            format!("{account}@{ip}")
        }
    };
    let Some(keys) = rt.ctl_keys.as_ref() else {
        gov_reply(
            sock,
            serde_json::Value::Null,
            Some(
                "this meta-server has no control plane (start it with --control-listen HOST:PORT)",
            ),
        )?;
        return Ok(false);
    };
    // A session that already exists is re-verified on the KEY_RECHECK tick and
    // not per request: `apikey revoke` and an elapsed `--ttl` therefore reach a
    // pooled connection on the first request after the window, which is the
    // promise the mount plane already makes to a live mount. The refusal is the
    // handshake's own sentence, and the session ends with it.
    if let Some(p) = sess.as_mut() {
        if Instant::now() >= p.check {
            match keys.revalidate_live(&p.authed.id, crate::apikeys::Scope::Admin) {
                Ok(()) => p.check = Instant::now() + crate::apikeys::KEY_RECHECK,
                Err(e) => {
                    let _ = keys.log_call(
                        Some(&p.authed),
                        "control",
                        op,
                        false,
                        &format!("account={} {e}", actor("-")),
                    );
                    gov_reply(sock, serde_json::Value::Null, Some(&e))?;
                    return Ok(false);
                }
            }
        }
    }
    // Who is asking: the identity this socket pinned on an earlier request, or
    // the credential presented now. Cloned out first, so the borrow of `sess`
    // has ended before the pin below writes it.
    let pinned = sess.as_ref().map(|p| p.authed.clone());
    let authed = match pinned {
        Some(a) => a,
        None => {
            match keys.authenticate_admin(req.get("k").and_then(|v| v.as_str()).unwrap_or("")) {
                Ok(a) => {
                    if want_pin {
                        *sess = Some(GovSession {
                            authed: a.clone(),
                            check: Instant::now() + crate::apikeys::KEY_RECHECK,
                            served: 0,
                        });
                    }
                    a
                }
                Err(e) => {
                    // An unauthenticated attempt is audited too (keyless), so a wrong
                    // or revoked credential is visible in `apikey calls` instead of
                    // only in the operator's terminal.
                    let _ = keys.log_call(None, "control", op, false, &e);
                    gov_reply(sock, serde_json::Value::Null, Some(&e))?;
                    return Ok(false);
                }
            }
        }
    };
    // Whether this socket may carry another request, decided BEFORE the op runs
    // because every reply below owes the caller that answer. `served` counts the
    // request being answered now.
    let keep = match sess.as_mut() {
        Some(p) => {
            p.served += 1;
            p.served < GOV_PINNED_REQUESTS
        }
        None => false,
    };
    // Sign-in is the one call made BEFORE there is a principal to authorize, so
    // it is answered here and never reaches `control_dispatch` — where an
    // unaccountable caller would have no rule to be judged by.
    if op == "login" {
        let out = gov_login(rt, &args);
        // A failed sign-in is audited against the KEY (there is no verified
        // account yet) and names the account tried, so `apikey calls` shows the
        // attempts and not just the successes. It must NOT echo the password.
        let detail = match &out {
            Ok(v) => format!(
                "account={} role={}",
                actor("-"),
                v.get("role").and_then(|r| r.as_str()).unwrap_or("?")
            ),
            Err(e) => format!(
                "account={} {e}",
                if account.is_empty() { "-" } else { account }
            ),
        };
        let _ = keys.log_call(Some(&authed), "control", "login", out.is_ok(), &detail);
        return match out {
            Ok(v) => {
                gov_reply_pinned(sock, v, None, keep)?;
                Ok(keep)
            }
            Err(e) => {
                gov_reply_pinned(sock, serde_json::Value::Null, Some(&e), keep)?;
                Ok(keep)
            }
        };
    }
    let who = match gov_actor(rt, account, &authed) {
        Ok(w) => w,
        Err(e) => {
            let _ = keys.log_call(
                Some(&authed),
                "control",
                op,
                false,
                &format!("account={} {e}", actor("-")),
            );
            // An account that cannot be resolved is that ACCOUNT's problem, not
            // the socket's: the credential is fine, so another account's next
            // click on the same pooled connection must not pay for a reconnect.
            gov_reply_pinned(sock, serde_json::Value::Null, Some(&e), keep)?;
            return Ok(keep);
        }
    };
    let owner = authed.owner.as_deref().unwrap_or(&authed.label);
    match control_dispatch(rt, op, &args, &who) {
        Ok(v) => {
            // A mint is the one control op that leaves a NEW credential behind.
            // `api_keys.created_by` records the ACCOUNT that minted it, but
            // nothing ever recorded which KEY did — so the question a reader
            // asks of the audit log afterwards ("what has this key created?")
            // had no source at all. Name the child in the row that already
            // holds the parent; the id is the store's primary key, never the
            // secret, so this adds no credential to the log.
            //
            // `apikey.secret` joins the list for the same reason and the
            // opposite direction: reading a credential back is the one verb whose
            // whole point is a secret leaving the store, and an operator
            // investigating a leaked key needs to see which account asked for it
            // and which key answered. Note the two ops read the SAME `id` field
            // with DIFFERENT meaning — the child minted, the row opened — so the
            // UI parses this link only off `apikey.create` (see
            // `console/src/utils/audit.ts`), where guessing from an `id` alone
            // would invent a mint that never happened.
            let minted = if op == "apikey.create" || op == "apikey.secret" {
                v.get("id")
                    .and_then(|x| x.as_str())
                    .map(|id| format!(" key={id}"))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let _ = keys.log_call(
                Some(&authed),
                "control",
                op,
                true,
                &format!("account={}{}", actor(owner), minted),
            );
            gov_reply_pinned(sock, v, None, keep)?;
        }
        Err(e) => {
            let _ = keys.log_call(
                Some(&authed),
                "control",
                op,
                false,
                &format!("account={} {e}", actor(owner)),
            );
            // A governance refusal is an ANSWER, not a broken connection: the
            // op said no, the socket did not, so it stays pooled.
            gov_reply_pinned(sock, serde_json::Value::Null, Some(&e), keep)?;
        }
    }
    Ok(keep)
}

fn req_str(a: &serde_json::Value, name: &str) -> Result<String, String> {
    a.get(name)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("control call is missing the '{name}' argument"))
}

/// The graft plan as it arrives over the wire: an array of `{"src":…,"dst":…}`
/// objects. Parsed strictly — a malformed entry is refused rather than skipped,
/// because a silently dropped plan line would graft a subset the operator never
/// asked for and still report success.
fn graft_items(a: &serde_json::Value) -> Result<Vec<crate::meta::GraftItem>, String> {
    let arr = a
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "control call is missing the 'items' array".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, ent) in arr.iter().enumerate() {
        let src = ent
            .get("src")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("graft item #{i}: missing 'src'"))?;
        let dst = ent
            .get("dst")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("graft item #{i}: missing 'dst'"))?;
        out.push(crate::meta::GraftItem {
            src: src.to_string(),
            dst: dst.to_string(),
        });
    }
    Ok(out)
}

/// Seed a just-created tree from a manifest that arrived as text. Returns the
/// suffix appended to the creation report, or an empty string when there was no
/// manifest. The uid/gid recorded are the SERVER's, because the files are
/// materialized here — the operator's ids describe a different machine.
fn seed_if_manifest(
    meta: &dyn crate::meta::MetaProvider,
    be: Option<&dyn crate::backend::StorageBackend>,
    manifest: Option<&str>,
) -> Result<String, String> {
    let Some(text) = manifest else {
        return Ok(String::new());
    };
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let (dirs, files) = crate::mcp::seed_tree_from_text(meta, be, text, uid, gid)?;
    Ok(format!(
        "\napplied seed manifest: {} and {} created; names that already existed were left alone",
        crate::cli_style::plural(dirs as usize, "dir", "dirs"),
        crate::cli_style::plural(files as usize, "file", "files")
    ))
}

fn is_striped(dr: &str) -> bool {
    dr.starts_with('s') && dr.matches(':').count() >= 2
}

/// Free every object the ledger just released, from `droot`. Shared by the two
/// teardown arms so a striped key (which a plain root cannot reach) is reported
/// rather than half-deleted in one branch and not the other.
fn free_unbooked(rep_refs: &[String], droot: &Path) -> String {
    let (mut freed, mut missing, mut failed) = (0usize, 0usize, 0usize);
    match crate::backend::open_local(droot) {
        Ok(be) => {
            for dr in rep_refs {
                if is_striped(dr) {
                    failed += 1;
                    continue;
                }
                if be.len(dr).is_err() {
                    missing += 1;
                    continue;
                }
                match be.remove(dr) {
                    Ok(()) => freed += 1,
                    Err(_) => failed += 1,
                }
            }
        }
        Err(e) => {
            return format!(
                "cannot open data root {} to free {}: {e} — the tree is gone and its bookings are released, so those bytes are unreferenced now; free them through the data-server or a mount",
                droot.display(),
                crate::cli_style::plural(rep_refs.len(), "released object", "released objects")
            )
        }
    }
    format!(
        "{} freed from {}, {missing} not found under that data root (they live on another store?), {failed} could not be freed (striped keys move through a data-server)",
        crate::cli_style::plural(freed, "object", "objects"),
        droot.join("blocks").display()
    )
}

/// What one governance op demands of its caller. Stated as data, in one match,
/// and evaluated BEFORE the op runs: the console's buttons are a convenience,
/// this is the gate. An op that is not listed here is REFUSED rather than
/// defaulted, so adding a verb to `control_dispatch` without saying who may
/// call it fails loudly instead of silently becoming an open endpoint.
enum Gate {
    /// Nothing beyond a valid sign-in: the caller's own identity and state.
    Self_,
    /// An administrator only. The reason is quoted to the caller, because the
    /// console shows it in the refusal — "why can't I click that" should not
    /// need a Slack message to answer.
    Super(&'static str),
    /// Must govern the existing view named by this arg.
    Base(&'static str),
    /// Must govern every existing view named by these args.
    Bases(&'static [&'static str]),
    /// (Re)defines the view named by `name` from the text in `text`: must govern
    /// what the name already is (if anything) and what the new text is OVER.
    Define {
        name: &'static str,
        text: &'static str,
    },
    /// Forks the base in `base` under the name in `name`: must govern the base,
    /// and the name if it already exists.
    Create {
        base: &'static str,
        name: &'static str,
    },
    /// Must have staged the transfer handle named by this arg (an admin may
    /// finish anyone's transfer).
    Handle(&'static str),
    /// Must own the api key named by this arg (or be an admin).
    Key(&'static str),
    /// Must be an admin, or the account named by the `account` arg.
    SelfAccount,
    /// An uploaded dump being installed: the handle must be the caller's, and
    /// the target is a NEW base view (admin) unless `as_fork` names a base the
    /// caller governs (then it is that caller's fork). Stated as one gate
    /// because the two cases share the same args and only an admin may create a
    /// base view from anywhere.
    Import,
}

/// The access rule for one op. Kept adjacent to `control_dispatch`'s match: the
/// two lists are the same list, and a diff that adds an arm without adding a
/// line here is the mistake this shape exists to catch.
fn gates(op: &str) -> Result<Vec<Gate>, String> {
    let g = match op {
        "whoami" | "login" => vec![Gate::Self_],
        // Deployment-wide reads and writes.
        "info" => vec![Gate::Self_],
        "store.info" | "account.list" | "account.create" | "account.role" | "account.disable"
        | "account.delete" | "grant.add" | "grant.remove" | "grant.list" => {
            vec![Gate::Super("this describes the deployment, not one view")]
        }
        "account.passwd" => vec![Gate::SelfAccount],
        // View definition reads/writes.
        "def.list" | "physical.list" => vec![Gate::Self_],
        "def.get" | "stamp" | "physical.has" | "fork.has" | "def.remove" | "fork.drop" => {
            vec![Gate::Base("name")]
        }
        "view.stats" => vec![Gate::Base("view")],
        "view.export" => vec![Gate::Base("view")],
        "def.put" => vec![Gate::Define {
            name: "name",
            text: "text",
        }],
        "fork.create" => vec![Gate::Create {
            base: "base",
            name: "name",
        }],
        "fork.graft" => vec![Gate::Bases(&["dst", "src"])],
        // Chunked portable dumps: the name is checked when the handle is minted
        // (`view.export`, `view.import.commit`), the later chunks are guarded by
        // handle OWNERSHIP, which is the only thing that still identifies a
        // caller mid-transfer.
        "view.export.chunk" | "view.export.done" | "view.import.put" | "view.import.abort" => {
            vec![Gate::Handle("handle")]
        }
        "view.import.begin" => vec![Gate::Self_],
        "view.import.commit" => vec![Gate::Import],
        // Placement, refcounts and content-byte GC cross every tenant.
        "view.create" => vec![Gate::Super(
            "a new base view picks a storage home (PG or treedb instance / data root), which is a deployment decision",
        )],
        "view.plan" => vec![Gate::Super(
            "it reveals which storage home a new tree would be placed on",
        )],
        "view.rm_base" | "refs.rebuild" | "gc.scan" | "gc.apply" => vec![Gate::Super(
            "it destroys or rewrites state shared by more views than the caller's own",
        )],
        "view.move_meta" => vec![Gate::Super(
            "it decides which meta-server instance serves a view, which is a deployment decision",
        )],
        // Credentials: an admin sees all; a delegated account may hold keys for
        // its own views only (enforced in the arms, which is where the scope and
        // owner of a key are known).
        "apikey.create" | "apikey.list" | "apikey.calls" => vec![Gate::Self_],
        "apikey.revoke" | "apikey.delete" | "apikey.set_ro" | "apikey.rotate" | "apikey.update"
        | "apikey.secret" => vec![Gate::Key("id")],
        // Trimming the audit trail is the one verb that destroys OTHER keys'
        // history, so it cannot be delegated to the account whose actions it
        // records. SUPER only — but since the layout-v3/retention work the
        // console DOES expose it (the Audit page's purge-now button): the
        // admin who owns the deployment is allowed to trim its trail from the
        // UI, and only that account.
        "apikey.purge" => vec![Gate::Super(
            "it deletes audit rows belonging to every credential in the deployment",
        )],
        // The retention WINDOW is a policy knob, not history destruction:
        // reading it is part of the store overview, changing it decides when
        // OTHER credentials' rows die, so both are super-only.
        "audit.retention.get" => vec![Gate::Super(
            "the retention window governs every credential's audit rows",
        )],
        "audit.retention.set" => vec![Gate::Super(
            "it decides when audit rows belonging to every credential in the deployment die",
        )],
        // The storage plane: instance CRUD edits the managed registry (which
        // every view route resolves through), relocate moves a tree between
        // databases, set_control restages the system of record. None of it
        // is per-view, all of it is deployment-wide — Super only, and the
        // server-side guards (`pg_store::registry_*`) refuse an unsafe
        // removal rather than the gate being the only check.
        "storage.add" | "storage.update" | "storage.remove" | "storage.preview"
        | "storage.set_control" | "storage.relocate" => {
            vec![Gate::Super(
                "it changes where EVERY view's metadata lives, not just one view's",
            )]
        }
        other => {
            return Err(format!(
                "control op '{other}' has no access rule (unknown, or added to the dispatcher \
                 without one) — refusing. Known ops: info, whoami, login, def.list/get/put/remove, \
                 stamp, physical.list/has, fork.has/create/drop/graft, view.create/stats/plan/export/import, \
                 view.rm_base/move_meta, refs.rebuild, gc.scan/apply, apikey.create/list/revoke/delete/rotate/set_ro/update/secret/calls/purge, \
                 audit.retention.get/set, storage.add/update/remove/preview/set_control/relocate, \
                 account.list/create/passwd/role/disable/delete, grant.list/add/remove"
            ));
        }
    };
    Ok(g)
}

/// Is `op` one this plane knows and has RULED on? Exported for
/// [`crate::web`]'s startup test: the console's whitelist and this table are two
/// lists of the same ops kept in two files, and a name that drifts between them
/// is either a dead button or a promise the console cannot keep.
pub fn control_op_known(op: &str) -> bool {
    gates(op).is_ok()
}

/// The tree question as THIS backend answers it, handed to the governance name
/// resolver.
///
/// `webauth` cannot call [`physical_tree_exists`] by itself: it is passed a
/// `&dyn ControlStore`, and under `treedb://` that store's own `has_physical`
/// looks for a local `meta/<name>/<name>.db` file the deployment never writes —
/// the trees are inside the engine. The result was that `grant bob test1100` on
/// a live treedb base was refused with "view 'test1100' has neither a definition
/// nor a tree" while `view list` on the same page showed the view mounted and
/// written (found 2026-11-26 on the fdb4 box, where `grant.list` had been
/// permanently empty for exactly this reason). Same funnel, same answer as
/// `view list`, so the two can no longer disagree.
fn tree_probe(rt: &MetaRuntime) -> impl Fn(&str) -> Result<bool, String> + '_ {
    move |n| physical_tree_exists(rt, n)
}

/// `Principal::manages` against the backend's own tree answer.
fn governs(rt: &MetaRuntime, who: &crate::webauth::Principal, name: &str) -> bool {
    let ask = tree_probe(rt);
    who.manages_tree(rt.control.as_ref(), name, &ask)
        .unwrap_or(false)
}

/// The refusal sentence, resolved the same way, so a denial never quotes the
/// control store's blind answer as its reason.
fn govern_refusal(rt: &MetaRuntime, who: &crate::webauth::Principal, name: &str) -> String {
    let ask = tree_probe(rt);
    who.refusal_tree(rt.control.as_ref(), name, &ask)
}

/// `webauth::resolve_base` against the backend's own tree answer: the base a
/// grant is STORED under must be the base `view list` says exists.
fn resolve_base_rt(rt: &MetaRuntime, name: &str) -> Result<String, String> {
    let ask = tree_probe(rt);
    crate::webauth::resolve_base_tree(rt.control.as_ref(), name, &ask)
}

/// Refuse unless `who` governs `name`. `allow_new` is for the verbs that CREATE
/// the name (`def put`, `fork create`): a delegated account may not overwrite a
/// view that belongs to someone else, but a name that has neither a definition
/// nor a tree yet belongs to whoever makes it — otherwise the one thing a
/// delegate must be able to do (build a lens on its own base) would be impossible.
fn may_govern(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
    name: &str,
    allow_new: bool,
) -> Result<(), String> {
    if who.is_super() {
        return Ok(());
    }
    if governs(rt, who, name) {
        return Ok(());
    }
    if allow_new {
        // An unresolvable name that does not exist yet is free to claim. One that
        // resolves to a base the caller does not hold is NOT, and neither is a
        // broken chain: `manages` already refused it.
        if !(rt.control.has_def(name)? || physical_tree_exists(rt, name)?) {
            return Ok(());
        }
    }
    Err(govern_refusal(rt, who, name))
}

/// Does this principal see this credential row? Its own, or bound to a view it
/// governs — the second half matters because a key outlives the account that
/// minted it, and the person who has to clean it up is whoever owns the tree.
fn key_visible(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
    k: &crate::apikeys::KeyInfo,
) -> bool {
    if who.is_super() {
        return true;
    }
    if k.owner.as_deref() == Some(who.account.as_str()) {
        return true;
    }
    match &k.view {
        Some(v) => governs(rt, who, v),
        None => false,
    }
}

/// The api key row `id`, if it exists at all. Read as a row rather than as an
/// owner string because the refusal has to name the key, and because "no such
/// key" and "a key with no owner column value" are different answers.
fn key_row(rt: &Arc<MetaRuntime>, id: &str) -> Result<Option<crate::apikeys::KeyInfo>, String> {
    let keys = rt
        .ctl_keys
        .as_ref()
        .ok_or_else(|| "this server has no control key store".to_string())?;
    Ok(keys.list()?.into_iter().find(|k| k.id == id))
}

/// Enforce `gates(op)` against `who`. Every refusal names what the caller may
/// do instead, because the console renders this string to a user who is looking
/// at a button they just pressed.
fn authorize(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
    op: &str,
    a: &serde_json::Value,
) -> Result<(), String> {
    for gate in gates(op)? {
        match gate {
            Gate::Self_ => {}
            Gate::Super(reason) => {
                if !who.is_super() {
                    return Err(format!(
                        "account '{}' is not an administrator, and '{op}' is not per-view governance: {reason} — an admin must run it (or grant you the base view it acts on)",
                        who.account
                    ));
                }
            }
            Gate::Base(arg) => may_govern(rt, who, &req_str(a, arg)?, false)?,
            Gate::Bases(args) => {
                for arg in args {
                    may_govern(rt, who, &req_str(a, arg)?, false)?;
                }
            }
            Gate::Define { name, text } => {
                let name = req_str(a, name)?;
                let text = req_str(a, text)?;
                let def = crate::layout::LayoutRules::parse_def(&text).map_err(|e| {
                    format!("cannot govern '{name}': the new definition is unreadable: {e}")
                })?;
                let parent = match def {
                    crate::layout::ViewDef::Derived(b, _) | crate::layout::ViewDef::Fork(b) => b,
                    crate::layout::ViewDef::Alias(r) => r,
                };
                // Over a base the caller does not hold, a lens is a way to read
                // someone else's tree; the name itself is checked separately so
                // an existing view cannot be re-pointed by a non-owner.
                may_govern(rt, who, &parent, false)?;
                may_govern(rt, who, &name, true)?;
            }
            Gate::Create { base, name } => {
                may_govern(rt, who, &req_str(a, base)?, false)?;
                may_govern(rt, who, &req_str(a, name)?, true)?;
            }
            Gate::Handle(arg) => rt.xfer_guard(&req_str(a, arg)?, who)?,
            Gate::Key(arg) => {
                let id = req_str(a, arg)?;
                if !who.is_super() {
                    match key_row(rt, &id)? {
                        // An id with no row is the op's own "nothing revoked"
                        // answer; the ACL has nothing to say about it.
                        None => {}
                        Some(k) if k.owner.as_deref() == Some(who.account.as_str()) => {}
                        Some(k) => {
                            return Err(format!(
                                "api key '{id}' ('{}') belongs to {}— its owner or an administrator must change it",
                                k.label,
                                match &k.owner {
                                    Some(a) => format!("account '{a}' "),
                                    None => "no account (a pre-account key) ".to_string(),
                                }
                            ));
                        }
                    }
                }
            }
            Gate::SelfAccount => {
                let acc = crate::webauth::normalize_account(&req_str(a, "account")?)?;
                if !who.is_super() && acc != who.account {
                    return Err(format!(
                        "account '{}' may change its own password, not '{acc}' — an admin acts on other accounts",
                        who.account
                    ));
                }
            }
            Gate::Import => {
                rt.xfer_guard(&req_str(a, "handle")?, who)?;
                let view = req_str(a, "view")?;
                match a.get("as_fork").and_then(|v| v.as_str()) {
                    Some(base) => {
                        may_govern(rt, who, base, false)?;
                        may_govern(rt, who, &view, true)?;
                    }
                    // No `as_fork` means this dump becomes a BASE view, which is
                    // `view.create` by another door.
                    None => {
                        if !who.is_super() {
                            return Err(format!(
                                "account '{}' cannot import a new base view '{view}' — an admin must create base views; to import a copy of a view you govern, pass as_fork=<your base>",
                                who.account
                            ));
                        }
                        may_govern(rt, who, &view, true)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// The view names a principal may see. An admin's list is returned untouched —
/// no `resolve_base` per name — which is the common case and keeps the
/// deployment-wide listing exactly as cheap as it was before accounts existed.
fn visible(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
    names: Vec<String>,
) -> Vec<String> {
    if who.is_super() {
        return names;
    }
    names
        .into_iter()
        // A name that fails to resolve is hidden rather than reported: to a
        // delegate it is not theirs either way, and a broken chain elsewhere in
        // the deployment is not information this listing needs to leak.
        .filter(|n| governs(rt, who, n))
        .collect()
}

fn control_dispatch(
    rt: &Arc<MetaRuntime>,
    op: &str,
    a: &serde_json::Value,
    who: &crate::webauth::Principal,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    authorize(rt, who, op, a)?;
    match op {
        // What this server IS. An administrator sees the deployment: backend,
        // its self-description, the local base dir. A delegated account sees
        // only its own reach — `describe` names storage hosts and `base` names
        // server paths, and neither is anything a view manager needs to do a
        // job while holding the keys of one tree.
        "info" => {
            if who.is_super() {
                Ok(json!({
                    "backend": rt.control.backend(),
                    // Where the TREES are, which `--control-plane` splits from
                    // the field above. `RemoteControlStore` reads this at connect
                    // so `view list` can call a local tree a tree instead of
                    // naming a PostgreSQL schema that does not exist.
                    "metadataBackend": rt.store.backend_name(),
                    "describe": rt.control.describe(),
                    "base": rt.base.display().to_string(),
                    "actor": who.account,
                    "role": who.role.as_str(),
                }))
            } else {
                Ok(json!({
                    "backend": rt.control.backend(),
                    "actor": who.account,
                    "role": who.role.as_str(),
                    "bases": who.bases,
                }))
            }
        }
        // The whole deployment seen from the control plane: for the console's
        // overview page. Deployment-wide numbers are exactly what a delegated
        // account must not read about someone else's tree, so `Super`.
        "store.info" => {
            let live: usize = rt.subs.lock().values().map(|m| m.len()).sum();
            let engines = rt.cache.lock().len();
            let views = rt.views.lock().len();
            // A key past its deadline can no longer authenticate, so it is not
            // "live" in any sense an operator means. The two counts are still
            // reported apart: "4 rows expired and sit in the table" is the
            // fact that needs acting on, and a single number would hide it.
            let key_rows = rt.ctl_keys.as_ref().and_then(|k| k.list().ok());
            let (keys, expired_keys) = match &key_rows {
                Some(v) => (
                    Some(
                        v.iter()
                            .filter(|r| r.revoked_at.is_none() && !r.expired)
                            .count(),
                    ),
                    Some(
                        v.iter()
                            .filter(|r| r.revoked_at.is_none() && r.expired)
                            .count(),
                    ),
                ),
                None => (None, None),
            };
            let accounts = rt
                .web_auth
                .as_ref()
                .and_then(|w| w.list().ok().map(|v| v.len()));
            // The physical trees, listed once and reused: `views` counts them,
            // and the PG ledger subtracts its placed-row set from them to name
            // the hash-routed remainder (`unplaced`) apart from rows that point
            // at a retired instance (`dangling`).
            //
            // Under treedb this comes out of the SAME sweep the storage block
            // below builds, and an address that did not answer no longer fails
            // the call: the strict `physical_tree_list` belongs to `view list
            // --physical` and the delete guards, where half a list must never be
            // taken for the whole one, whereas a page that documents WHICH
            // engines are missing is exactly what an operator opens while one is
            // down. `trees_silent` travels with the count so it reads as a lower
            // bound and not as a total.
            let store_report = storage_snapshot(&rt.store, &rt.base);
            let (trees, trees_silent): (Vec<String>, Vec<String>) = match store_report.trees {
                Some(pair) => pair,
                None => (physical_tree_list(rt)?, Vec::new()),
            };
            // The HA configuration, reported only when there IS one.
            //
            // `role` above is `Primary` on every plain node — that is what
            // [`MetaRuntime::role`] guarantees — so the word alone carries no
            // information an operator can act on, and on a configured pair it is
            // only half of it: "Primary" does not say whether the peer is alive,
            // how far replication ran, or whether the arbiter lease that admits
            // writes is still held. So when HA is unconfigured this stays `null`
            // (the console says so in words) and when it is on, the snapshot
            // ships the four facts that decide whether the pair is healthy.
            // Monotonic instants are shipped as elapsed SECONDS because the wire
            // has no unit for an `Instant`.
            let ha = rt.ha.as_ref().map(|h| {
                json!({
                    "peer": rt.peer,
                    "epoch": h.epoch.load(Ordering::SeqCst),
                    "lastPeerSec": h.last_peer.lock().elapsed().as_secs(),
                    "leaseValid": h.lease_valid(),
                    "syncRepl": rt.sync_repl,
                    "witness": rt.witness,
                })
            });
            // The meta-server RING, reported only when there IS one — the same
            // shape as the HA block above, for the same reason: `null` means
            // "this process serves every view", and a table of one row would read
            // like a sharded deployment that lost its peers. Node NAMES and
            // addresses travel (an address is what a client was redirected to, so
            // it is not a secret), a backend URI never does — the fingerprint
            // column is already credential-free.
            let shard = rt.shard.as_ref().map(|sh| match sh.placement_audit() {
                Ok(rows) => {
                    // The router's own fold, so the page and a redirect cannot
                    // disagree about what one view is. A definition that cannot
                    // be read is not a second tree either: count the name itself
                    // and let the row's own text say what it names.
                    let fold = shard_base_fold(rt);
                    let base_of = |v: &str| {
                        fold.get(v)
                            .cloned()
                            .unwrap_or_else(|| v.to_string())
                    };
                    let mut block = shard_ring_report(sh.nodes(), &sh.me().name, &rows, base_of);
                    block.insert("self".into(), json!(sh.me().name));
                    block.insert("addr".into(), json!(sh.me().addr));
                    block.insert("ring".into(), json!(sh.origin()));
                    block.insert("backend".into(), json!(sh.store_fingerprint()));
                    // How often this instance re-reads the table: the number that
                    // says how long a row naming another instance may still be
                    // served from here (`--shard-sweep-secs`).
                    block.insert("sweepMs".into(), json!(sh.sweep_ms()));
                    // Whether the placement table sits in the SAME database as
                    // the trees (`--meta-store postgres://…`, which is its own
                    // control plane) or in one the operator named apart
                    // (`--control-plane`, with SQLite or treedb trees). Both
                    // sides go through [`resolved_control_uri`] first: a bare
                    // `--meta-store` URI is adopted into a managed registry, so
                    // the raw spec and the URI `Shard` dialed are two spellings
                    // of one database.
                    block.insert(
                        "controlPlane".into(),
                        json!(if resolved_control_uri(rt.store.control_uri()).as_deref()
                            == Some(sh.control_uri())
                        {
                            "tree backend"
                        } else {
                            "separate --control-plane"
                        }),
                    );
                    // The sweep window made VISIBLE: trees this process still
                    // holds open while the table names somebody else as their
                    // home. Exactly one entry per `view move` until the next sweep
                    // is the normal state and `evict_misplaced` is what clears it;
                    // a name that never leaves this list is the split write the
                    // sweep exists to prevent — which is the question an operator
                    // used to answer by reading the log of a restarted process.
                    let home: HashMap<&str, &str> =
                        rows.iter().map(|(v, m, _)| (v.as_str(), m.as_str())).collect();
                    let me = sh.me().name.as_str();
                    let mismatch: Vec<String> = rt
                        .cache
                        .lock()
                        .keys()
                        .filter(|k| home.get(k.as_str()).map(|h| *h != me).unwrap_or(false))
                        .cloned()
                        .collect();
                    block.insert("homeMismatch".into(), json!(mismatch));
                    // What the sweep has ALREADY done here, not just what it is
                    // waiting to close: the tally a `stats` registry that this
                    // process never enables cannot provide.
                    block.insert("evictedTotal".into(), json!(rt.sweep.total()));
                    block.insert("lastEvictedAt".into(), json!(rt.sweep.last_at()));
                    // The pool's own accounting, for the one question a
                    // `max_connections` argument cannot answer locally: did this
                    // process hold its two sessions, or did mount traffic make it
                    // connect more? `warmSessions` is the standing-by count and
                    // must never exceed `warmSessionCap`; `coldOpens` and
                    // `warmHits` partition every use; `shedSessions` counts the
                    // returns that were closed instead of hoarded, so a nonzero
                    // value says "more mounts than two were in flight here" while
                    // proving the ceiling still held.
                    let dial = sh.pool_dial();
                    block.insert("warmSessions".into(), json!(dial.warm));
                    block.insert("warmSessionCap".into(), json!(dial.cap));
                    block.insert("coldOpens".into(), json!(dial.cold_opens));
                    block.insert("warmHits".into(), json!(dial.warm_hits));
                    block.insert("shedSessions".into(), json!(dial.shed));
                    serde_json::Value::Object(block)
                }
                Err(e) => {
                    let mut block = serde_json::Map::new();
                    block.insert("self".into(), json!(sh.me().name));
                    block.insert("addr".into(), json!(sh.me().addr));
                    block.insert("backend".into(), json!(sh.store_fingerprint()));
                    block.insert("error".into(), json!(e));
                    serde_json::Value::Object(block)
                }
            });
            Ok(json!({
                // `backend` is the CONTROL-plane backend; `metadataBackend` is
                // where the TREES live. They differ on a treedb deployment,
                // whose control plane stays in local SQLite (`backend` =
                // "sqlite") while its trees sit in the engine (`metadataBackend`
                // = "treedb"). The console must key the base-directory label and
                // layout note off `metadataBackend`, never off `backend`, or a
                // treedb box is mislabelled "metadata root".
                "backend": rt.control.backend(),
                "metadataBackend": rt.store.backend_name(),
                "describe": rt.control.describe(),
                "base": rt.base.display().to_string(),
                // The NODE's HA role (`MetaRuntime::role`), NOT the web account's
                // role — the same word means two things on this page, so the
                // console labels both. `None` below means HA is unconfigured.
                "role": format!("{:?}", rt.role()),
                "ha": ha,
                "shard": shard,
                "views": trees.len(),
                // How many serving engines were too quiet to be asked: with this
                // set nonzero, `views` above counts only what answered. A number
                // an operator acts on has to say whether it is complete.
                "viewsUnlistedFor": if trees_silent.is_empty() {
                    serde_json::Value::Null
                } else {
                    serde_json::Value::from(trees_silent.len())
                },
                "definitions": rt.control.list_defs()?.len(),
                "accounts": accounts,
                "liveKeys": keys,
                "expiredKeys": expired_keys,
                "liveSessions": live,
                "residentEngines": engines,
                "residentViews": views,
                // Did a handler ever blow up inside a worker thread, and did the
                // plane keep serving? Without this the only way to learn that a
                // panic was swallowed is to have been watching stderr when it
                // happened; the counter and the one-line-per-panic log entry
                // name the same events, so each proves the other.
                "framePanics": frame_panics_report(),
                // Same fact for the loop thread itself rather than a worker: the
                // line on stderr names the step and the fd, this number says
                // whether the plane ever caught one. See `loop_panics_report`.
                "loopPanics": loop_panics_report(),
                // Did the plane refuse new connections instead of leaving them
                // unanswered? These two are the same fact `framePanics` is for
                // panics: one line on stderr per event naming the cause, and a
                // number here so an operator can tell "we are at the fd ceiling"
                // from "the network is down" without having been watching the log
                // when it happened. See the `FD_REFUSALS` block above.
                "fdRefusals": fd_refusals(),
                "spawnRefusals": spawn_refusals(),
                // What the audit trail costs this deployment, as configured:
                // `null` means rows are kept until an operator purges them by
                // hand, which is the fact the console's audit page should say
                // out loud rather than leave as a silently growing table.
                // Registry instances as the overview shows them: NAMES plus
                // each one's placed-view count (never URIs — those embed
                // passwords, and this reply crosses the governance wire).
                // One read feeds both console faces: `view create` maps the
                // names into its dropdown and sees which pick is least loaded,
                // the overview lists the same ledger the balancer uses. A
                // non-PG backend is `null` (there is no book to show); a PG
                // spec whose registry or control plane cannot be read right
                // now degrades to NAMES-only via `expand_store_spec` — counts
                // missing beats failing the whole snapshot over one panel.
                "pgInstances": match &rt.store {
                    StoreKind::Pg(spec) => match crate::pg_store::placement_ledger(spec, &trees) {
                        Ok((rows, unplaced, dangling)) => Some(json!({
                            "instances": rows.iter().map(|r| json!({
                                "name": r.name,
                                "views": r.views,
                                "control": r.control,
                            })).collect::<Vec<_>>(),
                            "unplaced": unplaced,
                            "dangling": dangling,
                        })),
                        Err(_) => crate::pg_store::expand_store_spec(spec)
                            .ok()
                            .map(|b| json!({
                                "instances": b.instances.iter().map(|i| json!({
                                    "name": i.name,
                                    "views": null,
                                    "control": i.name == b.control().name,
                                })).collect::<Vec<_>>(),
                                "unplaced": null,
                                "dangling": null,
                            })),
                    },
                    _ => None,
                },
                // The banner's own second line, shipped so the console can
                // say what `base` MEANS here instead of labelling every
                // backend's directory "metadata root": under SQLite the base
                // holds the trees; under PG/treedb it holds no trees at all.
                "backendLayout": rt.store.backend_layout(),
                // Live value: `audit.retention.set` moves it without a restart.
                "auditRetention": rt.audit_retention.lock().clone(),
                // What the metadata store IS (sqlite / one PG / a PG book /
                // treedb) and where each view lives inside it.
                "storage": store_report.snap,
            }))
        }
        // A delegated caller's list is its own definitions: the same lens/fork
        // chain `may_govern` judges writes by, so what a user can SEE and what
        // a user can TOUCH cannot drift apart.
        "def.list" => {
            let defs = rt.control.list_defs()?;
            if who.is_super() {
                return Ok(json!(defs));
            }
            Ok(json!(visible_pairs(rt, who, defs)))
        }
        "def.get" => {
            let name = req_str(a, "name")?;
            Ok(json!(rt.control.get_def_raw(&name)?))
        }
        "def.put" => {
            let name = req_str(a, "name")?;
            let text = req_str(a, "text")?;
            // The kind-prefix naming convention (bias_/lens_) is enforced on
            // EVERY entrance that writes a def, this raw editor included, so
            // the console cannot create what the CLI refuses.
            crate::mcp::check_def_name_kind(&name, &text)?;
            rt.control.put_def(&name, &text)?;
            // A cached lens built from the OLD text must not keep serving: the
            // same eviction the local CLI relies on for hot reload.
            rt.evict();
            Ok(serde_json::Value::Null)
        }
        "def.remove" => {
            let name = req_str(a, "name")?;
            let removed = rt.control.remove_def(&name)?;
            rt.evict();
            Ok(json!(removed))
        }
        "stamp" => Ok(json!(rt.control.stamp(&req_str(a, "name")?))),
        "physical.list" => {
            let v = physical_tree_list(rt)?;
            Ok(json!(visible(rt, who, v)))
        }
        "physical.has" => Ok(json!(physical_tree_exists(rt, &req_str(a, "name")?)?)),
        "fork.has" => Ok(json!(fork_tree_exists(rt, &req_str(a, "name")?)?)),
        // The tree-copy verbs. They are served HERE — by the process that owns
        // the store — instead of being refused, because the copy reads and
        // writes nothing but the metadata store this server is already the only
        // holder of. Whether a backend CAN fork is the backend's own verdict
        // (PG has no per-view snapshot path),
        // and that verdict travels back verbatim rather than being re-invented
        // on the operator's machine.
        "fork.create" => {
            let base = req_str(a, "base")?;
            let name = req_str(a, "name")?;
            let seed = a.get("seed").and_then(|v| v.as_bool()).unwrap_or(true);
            // `with_def`: record `fork <base>` in the same call that builds the
            // tree. The CLI's `view fork` sequences the two itself (and prints the
            // definition it wrote), so it does not pass this flag and its behaviour
            // is untouched; the console does, because a browser can be closed
            // between two requests and leave a tree whose name resolves to nothing
            // — the one intermediate state that has no self-service repair.
            let with_def = a
                .get("with_def")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let text = format!("fork {base}\n");
            if with_def && rt.control.has_def(&name)? {
                return Err(format!(
                    "view '{name}' already has a definition — this call would overwrite it"
                ));
            }
            let st = match &rt.store {
                #[cfg(feature = "treedb")]
                // A treedb fork is an ENGINE-side tree copy: the file store's
                // `fork_view_with` scans local db files, and under this backend
                // the trees are not there. The fork seeds on its BASE's
                // instance (the same cross-instance refusal the PG tier's
                // graft gate encodes); `physical_tree_exists` above already
                // proved the base lives somewhere in the routing set.
                StoreKind::Treedb(addrs) => {
                    // An engine-side duplicate is the honest refusal here (the
                    // file store's own duplicate gates all key on local db
                    // files, which this backend has none of).
                    if crate::treedb_store::find_tree_home(addrs, &name)?.is_some() {
                        return Err(format!(
                            "view '{name}' already exists in treedb — remove it first"
                        ));
                    }
                    if seed {
                        let home = crate::treedb_store::find_tree_home(addrs, &base)?
                            .ok_or_else(|| format!("no base tree '{base}' in the treedb instances"))?;
                        crate::treedb_store::copy_tree(&base, &name, &home)
                            .map_err(|e| format!("treedb fork seed: {e}"))?
                    } else {
                        let home = crate::treedb_store::plan_placement(addrs, &name).addr;
                        // A writable open creates the (empty) view — the same
                        // "the store owns its tree" contract as `view create`.
                        let dst = crate::treedb_store::TreedbStore::open(&home, &name, false)
                            .map_err(|e| format!("treedb fork create: {e}"))?;
                        drop(dst);
                        crate::meta::ForkStats { nodes: 0, blobs: 0 }
                    }
                }
                // `instance` (`view fork --pg-instance`): the registry name of
                // the instance the fork's TREE is placed on; absent keeps the
                // fork next to its base. `pg_instance` is accepted as the same
                // alias `view create` takes.
                _ => rt.control.create_fork_tree(
                    &base,
                    &name,
                    seed,
                    a.get("instance")
                        .and_then(|v| v.as_str())
                        .or_else(|| a.get("pg_instance").and_then(|v| v.as_str())),
                )?,
            };
            if with_def {
                // Tree first, definition second, and the tree goes back if the
                // definition cannot be written: the reverse order is what strands
                // a name that resolves to a missing tree.
                if let Err(e) = rt.control.put_def(&name, &text) {
                    #[cfg(feature = "treedb")]
                    if let StoreKind::Treedb(addrs) = &rt.store {
                        // Roll the engine tree back, directory-free by the same
                        // scan that found it; the file arm's rollback would
                        // unlink local db files that never existed here.
                        if let Ok(Some(home)) = crate::treedb_store::find_tree_home(addrs, &name) {
                            let _ = crate::treedb_store::TreedbStore::drop_view(&home, &name);
                        }
                        rt.evict();
                        return Err(format!("cannot record the fork definition for '{name}': {e}"));
                    }
                    rt.control.destroy_fork_tree(&name);
                    rt.evict();
                    return Err(format!("cannot record the fork definition for '{name}': {e}"));
                }
            }
            // A cached engine for `name` could only be a stale tree handle.
            rt.evict();
            Ok(json!({
                "nodes": st.nodes,
                "blobs": st.blobs,
                "definition": if with_def { serde_json::Value::from(text) } else { serde_json::Value::Null },
            }))
        }
        "fork.drop" => {
            let name = req_str(a, "name")?;
            #[cfg(feature = "treedb")]
            if let StoreKind::Treedb(addrs) = &rt.store {
                // The def is already gone (remove_def runs first); drop the
                // engine tree on whichever instance actually holds it. No tree
                // anywhere is not an error — the file arm only fails on a real
                // unlink failure, not on a tree that is already gone.
                if let Some(home) = crate::treedb_store::find_tree_home(addrs, &name)? {
                    crate::treedb_store::TreedbStore::drop_view(&home, &name)
                        .map_err(|e| format!("cannot drop treedb view '{name}' at {home}: {e}"))?;
                }
                rt.evict();
                return Ok(serde_json::Value::Null);
            }
            rt.control.drop_fork_tree(&name)?;
            rt.evict();
            Ok(serde_json::Value::Null)
        }
        "fork.graft" => {
            let dst = req_str(a, "dst")?;
            let src = req_str(a, "src")?;
            let items = graft_items(a)?;
            let dest = a.get("dest").and_then(|v| v.as_str()).unwrap_or("/");
            let skip = a
                .get("skip_existing")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let st = rt.control.graft_tree(&dst, &src, &items, dest, skip)?;
            rt.evict();
            Ok(json!({
                "nodes": st.nodes,
                "dirs": st.dirs,
                "blobs": st.blobs,
                "skipped": st.skipped,
            }))
        },
        // The portable-dump verbs. `export`/`import` used to be refused here
        // because they looked like "move a file on the operator's machine". They
        // are served now, and the dump travels over this port in CHUNKS: the
        // operator's `--out`/`--in` stay local paths, the tree stays here, and
        // neither side ever holds a whole dump in memory. What moves is
        // metadata only — the `data_ref` keys — so no byte of content crosses
        // the wire in either direction (see `view.export` in the reply for the
        // explicit note the CLI prints).
        "view.export" => view_export_stage(rt, &req_str(a, "view")?, who),
        "view.export.chunk" => {
            let handle = req_str(a, "handle")?;
            let offset = a.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
            let max = a.get("max").and_then(|v| v.as_u64()).unwrap_or(XFER_CHUNK);
            view_export_chunk(rt, &handle, offset, max)
        }
        "view.export.done" => view_xfer_drop(rt, &req_str(a, "handle")?),
        "view.import.begin" => view_import_begin(rt, who),
        "view.import.put" => {
            let handle = req_str(a, "handle")?;
            let offset = a.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
            let text = req_str(a, "text")?;
            view_import_put(rt, &handle, offset, &text)
        }
        "view.import.commit" => view_import_commit(rt, a),
        "view.import.abort" => view_xfer_drop(rt, &req_str(a, "handle")?),
        "view.create" => {
            let view = req_str(a, "view")?;
            // The manifest travels as TEXT: the file lives on the operator's
            // machine, the tree lives here, and the same `mkdir`/`touch` lines
            // are interpreted by the process that owns the store.
            let manifest = a.get("manifest").and_then(|v| v.as_str());
            // Same semantics as the CLI's `view create --pg-instance`: an
            // explicit instance name pins the home, otherwise least-loaded. The
            // field is called `instance` now because the book is no longer a
            // PostgreSQL-only thing — a treedb deployment has a named registry too
            // (`treedb_instances.conf`, managed from the Storage page) — but
            // `pg_instance` keeps working as the alias the CLI already sends.
            let pg_instance = a
                .get("instance")
                .and_then(|v| v.as_str())
                .or_else(|| a.get("pg_instance").and_then(|v| v.as_str()));
            if !crate::layout::valid_view_name(&view) {
                return Err(format!("invalid view name '{view}'"));
            }
            if rt.control.has_def(&view)? {
                return Err(format!(
                    "view '{view}' already has a derived/alias/fork definition — choose a different base name (`view list` shows it)"
                ));
            }
            if physical_tree_exists(rt, &view)? {
                return Err(format!(
                    "view '{view}' already exists — remove it first (`view rm --name {view} --base`)"
                ));
            }
            // Sharded deployment: the placement row is written BEFORE the tree,
            // for the same reason a PG home row is — it is what tells every other
            // instance (and a concurrent creator) that this name is taken. A row
            // naming a PEER is a refusal, never a redirect: creating a second
            // tree behind one name is the one outcome no later verb repairs.
            if let Some(sh) = &rt.shard {
                match sh.route(&view) {
                    Ok(super::shard::Home::Mine) => {}
                    Ok(super::shard::Home::Other(node)) => {
                        crate::stats::count(crate::stats::Counter::ShardRefuse, 1);
                        return Err(format!(
                            "view '{view}' is placed on meta-server '{}' (mount address {}) — run `view create` \
                             against THAT instance's own --control-listen port, or move the placement here \
                             first (`view move --view {view} --to-meta {}`, against the control port you \
                             are talking to)",
                            node.name, node.addr, sh.me().name
                        ));
                    }
                    Err(e) => {
                        crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
                        return Err(format!("view create: {e}"));
                    }
                }
            }
            let report = match &rt.store {
                StoreKind::Pg(uri) => {
                    // Place BEFORE the first open: the home row decides which
                    // instance every later resolve binds this view to.
                    let (home, _) = crate::pg_store::place_new_view(uri, &view, pg_instance)
                        .map_err(|e| format!("view create: {e}"))?;
                    let eng = crate::pg_store::PgEngine::open(uri, &view, false)
                        .map_err(|e| format!("view create: {e}"))?;
                    // A PG deployment's bytes are owned by the data servers, so
                    // there is no local root to write a manifest file into.
                    let note = seed_if_manifest(&eng, None, manifest)?;
                    format!(
                        "created BASE view '{view}' (schema grovefs_v_<hex>) on instance '{home}'{note}"
                    )
                }
                StoreKind::Sqlite => {
                    let mp = crate::meta::ensure_view_db_path(&rt.base, &view)
                        .map_err(|e| format!("cannot create tree home for '{view}': {e}"))?;
                    if mp.exists() {
                        // The `has_physical` check above refused a duplicate; this
                        // is the race door, worded identically on purpose.
                        return Err(format!(
                            "view '{view}' already exists — remove it first (`view rm --name {view} --base`)"
                        ));
                    }
                    let eng = crate::meta::MetaEngine::open(&mp)
                        .map_err(|e| format!("view create: {e}"))?;
                    // SQLite IS the local byte root: `blocks/` sits beside
                    // `meta/`, so a `touch` line can create its object here.
                    let be = crate::backend::open_local(&rt.base).ok();
                    let note = seed_if_manifest(&eng, be.as_deref(), manifest)?;
                    format!("created BASE view '{view}' at {}{note}", mp.display())
                }
                #[cfg(feature = "treedb")]
                StoreKind::Treedb(addrs) => {
                    // No duplicate probe here: the `physical_tree_exists` gate
                    // above already asked EVERY engine, so a name that exists
                    // anywhere was refused before reaching this branch. (It used
                    // to be re-checked here because that gate only looked at
                    // local db files — two lists answering one question, the
                    // pattern this funnel removes.)
                    //
                    // An instance name pins the home exactly as `--pg-instance`
                    // does for PG. Without one the pick is load-aware — the
                    // least loaded writable engine — and it only ever decides
                    // where a NEW tree goes, so reads still re-derive the home
                    // from the engine's own list, never from this rule. The
                    // operator keeps the right to choose the disk a tree lands
                    // on, and the Storage page offers the names.
                    let (home, home_note) = match pg_instance {
                        None => {
                            let p = crate::treedb_store::plan_placement(addrs, &view);
                            (
                                p.addr,
                                match p.detail {
                                    Some(d) => format!(" ({}: {d})", p.how),
                                    None if p.how == "only instance" => String::new(),
                                    None => format!(" ({})", p.how),
                                },
                            )
                        }
                        Some(want) => {
                            let book = crate::treedb_store::treedb_registry(&rt.base)
                                .unwrap_or_default();
                            let named = book
                                .iter()
                                .find(|(n, _)| n == want)
                                .map(|(_, addr)| addr.clone());
                            let addr: String = match named {
                                None => return Err(format!(
                                    "no treedb instance named '{want}' — the registry defines {} (the Storage page lists them)",
                                    if book.is_empty() {
                                        "none".to_string()
                                    } else {
                                        book.iter().map(|(n, _)| format!("'{n}'")).collect::<Vec<_>>().join(", ")
                                    }
                                )),
                                Some(addr) if !addrs.iter().any(|x| x == &addr) => return Err(format!(
                                    "treedb instance '{want}' points at {addr}, which this server's --meta-store does not route to — it cannot hold a view later reads would find",
                                )),
                                Some(addr) => {
                                    // Naming a replica is a plausible typo — the
                                    // Storage page shows the instance, and the
                                    // engine does answer `ListViews` on it. But a
                                    // tree created there takes no writes at all,
                                    // so refuse while the reason is still
                                    // explainable. An instance that does not
                                    // answer is NOT refused here: the open below
                                    // reports the real connection error, which
                                    // beats inventing one from a stale guess.
                                    let l = crate::treedb_store::probe_load(&addr);
                                    if l.reachable && l.replica {
                                        return Err(format!(
                                            "treedb instance '{want}' is a read-only replica ({addr}) — a standby copies its primary's trees and creates none of its own; name the primary instead",
                                        ));
                                    }
                                    addr
                                }
                            };
                            // An operator-named home is its own reason: say so
                            // instead of letting "least loaded" claim a pick it
                            // did not make.
                            (addr, format!(" (named '{want}')"))
                        }
                    };
                    let eng = crate::meta::MetaStore::open_treedb(&home, &view, false)
                        .map_err(|e| format!("view create: {e}"))?;
                    // The def-home marker: trees live in the engine, but the
                    // base still gets its `meta/<view>/` directory — family
                    // (fork/bias/lens) defs slot inside it, and the placement
                    // scan reads existence from it.
                    std::fs::create_dir_all(crate::meta::view_dir(&rt.base, &view))
                        .map_err(|e| {
                            format!("cannot create def home for '{view}': {e}")
                        })?;
                    // Like PG: the bytes belong to the data servers, so there is
                    // no local root a manifest `touch` line could write into.
                    let note = seed_if_manifest(&eng, None, manifest)?;
                    // Say WHICH instance the pick chose and on what grounds when
                    // nobody pinned one: "in treedb" alone leaves the operator
                    // guessing where the tree went, and the next question is
                    // always that one.
                    let on = crate::treedb_store::treedb_registry(&rt.base)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|(_, addr)| addr == &home)
                        .map(|(n, _)| format!("instance '{n}' at {home}"))
                        .unwrap_or_else(|| home.clone());
                    format!("created BASE view '{view}' in treedb on {on}{home_note}{note}")
                }
            };
            rt.evict();
            Ok(json!(report))
        }
        // "Then which instance does the default pick?" — answered by the SAME
        // function the create arm calls, so the console can NAME the instance
        // instead of guessing it from view counts. A count cannot predict
        // treedb's rule (which engine is least loaded right now), and a second
        // implementation of the rule in the front end is the two-lists-answering-
        // one-question pattern this file keeps removing. Pure: nothing is opened,
        // nothing is written — `plan_placement` only reads engine stats.
        "view.plan" => {
            let view = req_str(a, "view")?;
            if !crate::layout::valid_view_name(&view) {
                return Err(format!("invalid view name '{view}'"));
            }
            match &rt.store {
                #[cfg(feature = "treedb")]
                StoreKind::Treedb(addrs) => {
                    // A name the engine already serves is PLACED, so report
                    // where it lives rather than where a new name with the same
                    // spelling would be put.
                    let (addr, exists, rule, detail) =
                        match crate::treedb_store::find_tree_home(addrs, &view)? {
                            Some(h) => (h, true, "already placed", None),
                            None => {
                                let p = crate::treedb_store::plan_placement(addrs, &view);
                                (p.addr, false, p.how, p.detail)
                            }
                        };
                    let named = crate::treedb_store::treedb_registry(&rt.base)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|(_, x)| x == &addr)
                        .map(|(n, _)| n);
                    // The whole census travels with the answer: the create dialog
                    // shows the distribution, which is the only way an operator
                    // can see that the balance worked before creating anything.
                    let load: Vec<serde_json::Value> = crate::treedb_store::engine_load(addrs)
                        .into_iter()
                        .map(|l| {
                            json!({
                                "addr": l.addr,
                                "trees": l.trees(),
                                "nodes": l.nodes,
                                "writes": l.writes_total,
                                "replica": l.replica,
                                "reachable": l.reachable,
                            })
                        })
                        .collect();
                    Ok(json!({
                        "backend": "treedb",
                        "rule": rule,
                        "detail": detail,
                        "addr": addr,
                        "instance": named,
                        "exists": exists,
                        "serving": addrs.len(),
                        "load": load,
                    }))
                }
                StoreKind::Pg(_) => Ok(json!({
                    "backend": "postgres",
                    "rule": "least loaded",
                    "addr": null,
                    "instance": null,
                    "exists": physical_tree_exists(rt, &view)?,
                    "serving": serde_json::Value::Null,
                })),
                StoreKind::Sqlite => Ok(json!({
                    "backend": "sqlite",
                    "rule": "the local metadata root",
                    "addr": null,
                    "instance": null,
                    "exists": physical_tree_exists(rt, &view)?,
                    "serving": serde_json::Value::Null,
                })),
            }
        }
        "view.rm_base" => {
            let view = req_str(a, "view")?;
            let data_root = a.get("data_root").and_then(|v| v.as_str());
            // Destroying a tree is the home instance's job, for the inverse of
            // the create reason: a peer that deleted the ROW of a view whose
            // tree is still alive elsewhere leaves a name whose mounts now
            // resolve to "no placement" — a dangling tree with no owner.
            //
            // `peek_forget`, never `route`: the bootstrap arm of `route` WRITES a
            // row for the instance that asked, and a destroy is refused before it
            // can touch a tree, so the verb that must never claim a name is exactly
            // the one that would claim it silently. With `route()` a repeated
            // `view rm` for a name whose tree is already gone pinned the row to the
            // peer that was nagging, and every later answer about that name then
            // came from a process holding nothing.
            if let Some(sh) = &rt.shard {
                match sh.peek_forget(&view) {
                    Ok(super::shard::Home::Mine) => {}
                    Ok(super::shard::Home::Other(node)) => {
                        crate::stats::count(crate::stats::Counter::ShardRefuse, 1);
                        return Err(format!(
                            "view '{view}' is placed on meta-server '{}' (mount address {}) — run `view rm` \
                             against THAT instance's own --control-listen port: only the process holding \
                             the tree can delete it (`--base` is what frees its bytes)",
                            node.name, node.addr
                        ));
                    }
                    Err(e) => {
                        crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
                        return Err(format!("view rm: {e}"));
                    }
                }
            }
            let report = view_rm_base(rt, &view, data_root)?;
            // The tree is gone, so its row must not outlive it. Best-effort by
            // design — see [`super::shard::Shard::forget`].
            if let Some(sh) = &rt.shard {
                sh.forget(&view);
            }
            Ok(report)
        }
        "view.move_meta" => view_move_meta(rt, a),
        "refs.rebuild" => refs_rebuild(rt),
        "gc.scan" => gc_audit(rt, false, a),
        "gc.apply" => gc_audit(rt, true, a),
        "apikey.create" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let label = req_str(a, "label")?;
            let scope = crate::apikeys::Scope::parse(&req_str(a, "scope")?)?;
            let view = a
                .get("view")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let ro = a.get("ro").and_then(|v| v.as_bool()).unwrap_or(false);
            // Whitespace is not a remark: trim once and let a blank field be
            // NULL in the store (and so an empty cell in the console) rather
            // than a run of spaces that looks like an answer.
            let note = a
                .get("note")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string);
            // A typo in `ttl` is refused HERE, so it cannot silently become a
            // key that never expires.
            let expires_at = match a.get("ttl").and_then(|v| v.as_str()) {
                Some(t) => crate::apikeys::expires_from_ttl(t)?,
                None => None,
            };
            let mut owner = a
                .get("owner")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if !who.is_super() {
                use crate::apikeys::Scope;
                // A delegated account mints credentials for a view it governs,
                // on the two planes a view is actually used from. `admin` is
                // this port's own scope and `any` admits more than a view
                // manager may hand out: a key that can govern the deployment
                // would make the caller's delegation irrelevant, which is the
                // one thing the ACL exists to prevent.
                if scope == Scope::Admin || scope == Scope::Any {
                    return Err(format!(
                        "account '{}' may mint `--for mount` or `--for mcp` keys, not `--for {}`: \
                     those scopes govern the whole deployment, and only an administrator may \
                     hand that out",
                        who.account,
                        scope.as_str()
                    ));
                }
                // Unbound (`view: None`) would let the key mount EVERY tree — the
                // binding is not a nicety here, it is the delegation itself.
                let v = match &view {
                    Some(v) => v.clone(),
                    None => {
                        return Err(format!(
                            "account '{}' must name the view a key is bound to (`view=<name>'): \
                     an unbound key reaches every tree in the deployment",
                            who.account
                        ))
                    }
                };
                may_govern(rt, who, &v, false)?;
                // Attributed to the minter, whatever the caller claimed: the
                // console's "my keys" list and `apikey revoke`'s ownership test
                // both read this column, so it cannot be pointed at a colleague.
                owner = Some(who.account.clone());
            }
            let (id, full) = keys.create_extended(
                &label,
                scope,
                view.as_deref(),
                ro,
                owner.as_deref(),
                note.as_deref(),
                expires_at.as_deref(),
                Some(who.account.as_str()),
            )?;
            Ok(json!({
                "id": id,
                "key": full,
                "label": label,
                "scope": scope.as_str(),
                "owner": owner,
                "note": note,
                "expires_at": expires_at,
                "created_by": who.account,
                // Whether the registry can hand this secret back later. The
                // console needs it to say the truth when it closes the dialog:
                // "shown once" and "Reveal reads it back" are different
                // promises, and only the store knows which one it just made.
                "stored": keys.keeps_copies(),
            }))
        }
        "apikey.list" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let rows: Vec<serde_json::Value> = keys
                .list()?
                .into_iter()
                // An admin's list is every row (unchanged); a delegated
                // account's is its own keys plus the keys bound to its views,
                // so it can rotate and revoke what its trees are mounted with
                // without seeing a stranger's credential.
                .filter(|k| key_visible(rt, who, k))
                .map(|k| {
                    json!({
                        "id": k.id,
                        "owner": k.owner,
                        "label": k.label,
                        "scope": k.scope,
                        "view": k.view,
                        "ro": k.ro,
                        "created_at": k.created_at,
                        "last_used_at": k.last_used_at,
                        "revoked_at": k.revoked_at,
                        // The bookkeeping columns. `expired` is the store's own
                        // verdict (the same comparison the handshake makes), so
                        // a console cannot render a key as live that will be
                        // refused on its next mount.
                        "note": k.note,
                        "expires_at": k.expires_at,
                        "expired": k.expired,
                        "created_by": k.created_by,
                        "secret_hint": k.secret_hint,
                        // Whether Reveal has anything to return for this row. A
                        // flag, never the blob: `list` reaches every screen, and
                        // wrapped credentials do not belong in a table payload.
                        "secret_available": k.secret_available,
                    })
                })
                .collect();
            Ok(json!(rows))
        }
        "apikey.revoke" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            Ok(json!(keys.revoke(&req_str(a, "id")?)?))
        }
        // Hard cleanup. The access rule is revoke's (`Gate::Key`): the owner or
        // a super admin, never a mere viewer of the bound view. The audit rows
        // the key wrote stay in `mcp_calls`; only the credential row is removed.
        "apikey.delete" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            Ok(json!(keys.delete(&req_str(a, "id")?)?))
        }
        // Replace the secret of one VISIBLE active key (the `Gate::Key` rule
        // above is what enforces that; it is revoke's and set_ro's rule). The
        // reply shape mirrors `apikey.create` — a plaintext key for one-time
        // display — because the operation it spares is "revoke, re-mint, and
        // re-point every binding by hand".
        "apikey.rotate" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let id = req_str(a, "id")?;
            let row = keys
                .list()?
                .into_iter()
                .find(|k| k.id == id)
                .ok_or_else(|| format!("no api key with id '{id}'"))?;
            if !key_visible(rt, who, &row) {
                return Err(format!(
                    "account '{}' may not rotate '{id}': the key belongs to another account \
                     and is not bound to a view it governs",
                    who.account
                ));
            }
            let full = keys
                .rotate(&id)?
                .ok_or_else(|| "api key is revoked — rotate revives nothing, revoke is final".to_string())?;
            Ok(json!({
                "id": id,
                "key": full,
                "label": row.label,
                "scope": row.scope,
                "owner": row.owner,
                // Same reason as in `apikey.create`: rotation rewrote the
                // wrapped copy under this process's material, so the store is
                // the one that can say whether the secret now on screen is
                // recoverable.
                "stored": keys.keeps_copies(),
            }))
        }
        "apikey.set_ro" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let ro = a.get("ro").and_then(|v| v.as_bool()).unwrap_or(false);
            Ok(json!(keys.set_ro(&req_str(a, "id")?, ro)?))
        }
        // Read back one VISIBLE credential's stored copy — the verb that exists
        // because a show-once secret is an operational problem: a lost
        // `<id>:<secret>` used to mean `apikey rotate`, which replaces a
        // credential clients are still holding. `Gate::Key` is rotate's and
        // revoke's rule (its owner, or a super admin), and the call is audited
        // with the target id (` key=<id>`), so "who pulled this credential out
        // of the store, and from which account" is answerable afterwards.
        //
        // A copy that cannot be opened is NOT an error: "the row predates the
        // wrapped copy" is a fact about the row, and a console forced to render
        // it as a failure would report a broken deployment where nothing is
        // broken. The reply says which of the four states this row is in.
        "apikey.secret" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let id = req_str(a, "id")?;
            let row = keys
                .list()?
                .into_iter()
                .find(|k| k.id == id)
                .ok_or_else(|| format!("no api key with id '{id}'"))?;
            if !key_visible(rt, who, &row) {
                return Err(format!(
                    "account '{}' may not read back '{id}': the key belongs to another account \
                     and is not bound to a view it governs",
                    who.account
                ));
            }
            let verdict = keys.reveal(&id)?;
            Ok(json!({
                "id": id,
                "available": verdict.recoverable().is_some(),
                // The credential, or null; and the sentence for why not, from
                // the one place those sentences are written
                // (`apikeys::StoredSecret`).
                "key": verdict.recoverable(),
                "why": verdict.refusal(),
                "label": row.label,
                "scope": row.scope,
                "owner": row.owner,
                "view": row.view,
            }))
        }
        // Edit the BOOKKEEPING of one visible active key: its remark and/or its
        // deadline. Deliberately nothing else — `scope` and the view binding
        // decide what a credential can reach, and moving those under a live
        // mount is revoke-and-re-mint territory (see `apikey.rotate`'s rule for
        // why the identity fields survive a secret change). `Gate::Key` is what
        // keeps a delegated account out of a stranger's key.
        "apikey.update" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let id = req_str(a, "id")?;
            let note = a
                .get("note")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .map(str::to_string);
            // Three distinct cases, and the console must be able to express all
            // of them: absent `ttl` = leave the deadline alone, `ttl: "never"` =
            // remove it, `ttl: "7d"` = set a new one.
            let expires_at = match a.get("ttl").and_then(|v| v.as_str()) {
                Some(t) => Some(crate::apikeys::expires_from_ttl(t)?),
                None => None,
            };
            if note.is_none() && expires_at.is_none() {
                return Err(
                    "apikey.update needs `note` and/or `ttl` — the rest of a key is fixed when it \
                     is minted (scope and view binding are, because a live mount must not have \
                     its reach moved under it)"
                        .to_string(),
                );
            }
            if !keys.update_fields(&id, note.as_deref(), expires_at.as_ref().map(Option::as_deref))? {
                return Err(format!(
                    "nothing updated for api key '{id}': no ACTIVE row — the id is unknown, or the \
                     key is revoked (revoke is final). A key that merely EXPIRED is extended here, \
                     with a new `ttl`"
                ));
            }
            Ok(json!({
                "ok": true,
                "id": id,
                "note": note,
                "expires_at": expires_at.flatten(),
            }))
        }
        "apikey.calls" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let limit = a.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            let mine = who.is_super();
            // A delegated account's audit window is its own activity. Reading
            // more rows and filtering here (rather than pushing the predicate
            // into SQL) keeps one `recent_calls` for both backends; the window
            // is widened so a tenant with a busy deployment still sees `limit`
            // of ITS lines instead of a mostly-empty page.
            let want = if mine { limit } else { limit.saturating_mul(20).min(5000) };
            let owned: Vec<String> = if mine {
                Vec::new()
            } else {
                keys.list()?
                    .into_iter()
                    .filter(|k| key_visible(rt, who, k))
                    .map(|k| k.id)
                    .collect()
            };
            let tag = format!("account={} ", who.account);
            let rows: Vec<serde_json::Value> = keys
                .recent_calls(want)?
                .into_iter()
                .filter(|c| {
                    mine
                        || c.key_id.as_deref().is_some_and(|id| owned.iter().any(|k| k == id))
                        || c.detail.starts_with(&tag)
                        || c.detail.contains(&format!("account={}@", who.account))
                })
                .take(limit)
                .map(|c| {
                    json!({
                        "ts": c.ts,
                        "key_id": c.key_id,
                        "key_label": c.key_label,
                        "method": c.method,
                        "tool": c.tool,
                        "ok": c.ok,
                        "detail": c.detail,
                    })
                })
                .collect();
            Ok(json!(rows))
        }
        // Bound the audit trail's growth. `--before` is a duration (`90d`), NOT a
        // timestamp: the cutoff is computed against THIS process's clock, which
        // is the same clock that stamped every `ts` in the table (the rule
        // `apikey.update --ttl` already follows — a client measuring an age
        // against its own wall clock is how a purge cuts the wrong line).
        "apikey.purge" => {
            let keys = rt
                .ctl_keys
                .as_ref()
                .ok_or_else(|| "no control key store".to_string())?;
            let before = req_str(a, "before")?;
            let cutoff = crate::apikeys::cutoff_from_age(&before)?;
            let dry = a
                .get("dryRun")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let older = keys.count_calls_older_than(&cutoff)?;
            let deleted = if dry {
                0
            } else {
                keys.purge_calls_older_than(&cutoff)?
            };
            Ok(json!({
                "before": before,
                "cutoff": cutoff,
                "older": older,
                "deleted": deleted,
                "dryRun": dry,
            }))
        }
        // The audit-retention window, live: `store.info` shows the same value,
        // `audit.retention.set` moves it, and the background reaper picks the
        // new value up on its next tick (no restart). `never`/`0` disarms the
        // sweep; a duration (`90d`) both sets the window AND cuts immediately
        // against the new cutoff — an operator who shortens retention means
        // "trim to that now", the same contract as the startup pass.
        "audit.retention.get" => Ok(json!({
            "retention": rt.audit_retention.lock().clone(),
        })),
        "audit.retention.set" => {
            let w = req_str(a, "retention")?;
            let eff = match w.trim() {
                "never" | "0" => None,
                other => {
                    let secs = crate::apikeys::duration_secs(other)
                        .map_err(|e| format!("retention: {e}"))?
                        .ok_or_else(|| "retention: expected a duration (45m, 24h, 90d) or 'never'".to_string())?;
                    if secs < 60 {
                        return Err("retention: shorter than a minute is not a retention window".to_string());
                    }
                    Some(other.to_string())
                }
            };
            *rt.audit_retention.lock() = eff.clone();
            let trimmed = match &eff {
                // Reap right now against the new cutoff and report how many rows
                // actually went — `never` only stops the sweeps, it deletes
                // nothing that already sits in the table (disarming is not
                // destroying), so it reports zero.
                Some(window) => reap_audit(rt, window),
                None => 0,
            };
            Ok(json!({ "retention": eff, "trimmedNow": trimmed }))
        }
        // The storage plane: the console's instance CRUD against the
        // managed registry (`<base>/instances.conf`, adopted from
        // `--meta-store` at first start). All Super (see `gates`), all
        // guarded server-side — the registry is the router's own source of
        // truth, so `expand_store_spec` re-reads it per resolution and an
        // added instance is routable immediately while a REMOVED one must
        // first give up every placed view (the guard refuses otherwise).
        "storage.add" | "storage.update" | "storage.remove" | "storage.preview"
        | "storage.set_control" | "storage.relocate" => {
            let spec = match &rt.store {
                StoreKind::Pg(s) => s.clone(),
                StoreKind::Sqlite => {
                    return Err("this deployment's metadata lives in local SQLite files — there is no instance registry to manage".to_string())
                }
                #[cfg(feature = "treedb")]
                StoreKind::Treedb(addrs) => {
                    // The registry now MIRRORS a routing table: every --meta-store
                    // address is serving (new trees hash across them, reads
                    // resolve per engine), inventory rows are probe-protected
                    // additions. Add/update/remove act on the file; set_control/
                    // relocate are REFUSED because the engine cannot honor them —
                    // the honest experimental boundary, not a stub.
                    let serving: &[String] = addrs;
                    let name = req_str(a, "instance").unwrap_or_default();
                    return match op {
                        "storage.add" => {
                            let name = req_str(a, "name")?;
                            let uri = req_str(a, "uri")?;
                            let addr = uri
                                .strip_prefix(crate::treedb_store::SCHEME)
                                .unwrap_or(uri.as_str());
                            let msg = crate::treedb_store::treedb_add(&rt.base, &name, addr)?;
                            Ok(json!({ "ok": true, "msg": msg }))
                        }
                        "storage.update" => {
                            let uri = req_str(a, "uri")?;
                            let addr = uri
                                .strip_prefix(crate::treedb_store::SCHEME)
                                .unwrap_or(uri.as_str());
                            let msg =
                                crate::treedb_store::treedb_update(&rt.base, serving, &name, addr)?;
                            Ok(json!({ "ok": true, "msg": msg }))
                        }
                        "storage.remove" => {
                            // `treedb_remove` refuses the serving entry outright and
                            // refuses any entry that still reports views, so a
                            // removable instance is by construction viewless — the
                            // "no active mounts" check is subsumed (a view cannot be
                            // mounted here if it is not even on this server).
                            let msg = crate::treedb_store::treedb_remove(&rt.base, serving, &name)?;
                            Ok(json!({ "ok": true, "msg": msg }))
                        }
                        "storage.preview" => {
                            crate::treedb_store::treedb_preview(&rt.base, serving, &name)
                        }
                        "storage.set_control" => Err(
                            "treedb has no in-engine control plane to hand over — the control plane (view definitions, api keys, web accounts) is LOCAL SQLITE for every treedb deployment, so there is nothing to designate. storage.set_control applies to a PostgreSQL store only"
                                .to_string(),
                        ),
                        "storage.relocate" => Err(
                            "treedb view relocation across instances is not wired yet (EXPERIMENTAL): grovefs ships no server-side treedb move, so an instance cannot be emptied from the console. Drop the views on that server by hand, then remove it"
                                .to_string(),
                        ),
                        _ => unreachable!("the arm's op set is exact"),
                    };
                }
            };
            if !crate::pg_store::is_managed_spec(&spec, &rt.base) {
                return Err(
                    "the instance registry is not server-managed (a --meta-store file the operator owns) — edit that file instead; the storage page is read-only here"
                        .to_string(),
                );
            }
            let name = req_str(a, "instance").unwrap_or_default();
            match op {
                "storage.add" => {
                    let name = req_str(a, "name")?;
                    let uri = req_str(a, "uri")?;
                    let msg = crate::pg_store::registry_add(&rt.base, &name, &uri)?;
                    Ok(json!({ "ok": true, "msg": msg }))
                }
                "storage.update" => {
                    let uri = req_str(a, "uri")?;
                    let msg = crate::pg_store::registry_update(&rt.base, &name, &uri)?;
                    Ok(json!({ "ok": true, "msg": msg }))
                }
                "storage.remove" => {
                    let msg = crate::pg_store::registry_remove(&spec, &rt.base, &name)?;
                    Ok(json!({ "ok": true, "msg": msg }))
                }
                // The deletion preview: affected views + node/ref counts +
                // the grovefs_refs consistency scan. Read-only, so an
                // operator-facing call the dialog runs before ANY confirm.
                "storage.preview" => {
                    let mut v = crate::pg_store::remove_preview(&spec, &name)?;
                    if let Some(p) = v.as_object_mut() {
                        p.insert("managed".into(), json!(true));
                    }
                    Ok(v)
                }
                "storage.set_control" => {
                    let msg = crate::pg_store::set_control(&rt.base, &name)?;
                    Ok(json!({ "ok": true, "msg": msg, "restartRequired": true }))
                }
                // One view off one instance onto another — the verb the
                // console loops over to empty an instance before deleting
                // it. `move_view` flips the placement row last, so a failed
                // copy changes nothing; a COMPLETED move must still evict
                // this server's cached engine, or a live mount keeps writing
                // to the retired source schema (EIO at best, a split tree
                // at worst). Mounted sessions on OTHER machines follow the
                // same flip on their next resolve.
                "storage.relocate" => {
                    let view = req_str(a, "view")?;
                    let to = req_str(a, "to")?;
                    let keep = a
                        .get("keepSource")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    // The same guard the CLI's `view move` runs: a mount on
                    // THIS host keeps its pooled connection to the source
                    // schema open across the flip — move it after unmount.
                    // Sessions on other machines re-resolve per op, and the
                    // reply states what this server cannot see.
                    if let Some(mp) = mounted_here(&view) {
                        return Err(format!(
                            "view '{view}' is mounted on this host at {mp} — unmount it before relocating, or the mount keeps writing to the source schema"
                        ));
                    }
                    let rep = crate::pg_store::relocate(&spec, &view, &to, keep)?;
                    // A COMPLETED move must drop this server's cached engine
                    // (and the lenses built on it), or a later op on a warm
                    // mount writes into the retired source schema. In-flight
                    // ops keep their own Arc clones — the reopen path is the
                    // same one HA/fence eviction already exercises.
                    let evicted = evict_group(rt, &view);
                    Ok(json!({
                        "ok": true,
                        "move": rep,
                        "evicted": evicted,
                        "note": if evicted > 0 {
                            "this server's cached engines for the view were dropped, so the next op re-opens on the target"
                        } else {
                            "no cached engine for the view needed dropping here; mounts on OTHER machines follow the placement row on their next resolve"
                        },
                    }))
                }
                _ => unreachable!("the arm's op set is exact"),
            }
        }
        // The console's own plane: sign-in identity, accounts and their base-view
        // delegation, and the per-view detail page. Every one of these is judged
        // by `gates` above, exactly like the view verbs.
        "whoami" | "account.list" | "account.create" | "account.passwd" | "account.role"
        | "account.disable" | "account.delete" | "grant.list" | "grant.add" | "grant.remove"
        | "view.stats" => web_dispatch(rt, who, op, a),
        other => Err(format!(
            "unknown control op '{other}' (known: info, store.info, whoami, def.list/get/put/remove, stamp, physical.list/has, fork.has/create/drop/graft, view.create/stats/plan/export/import, view.rm_base/move_meta, refs.rebuild, gc.scan/apply, apikey.create/list/revoke/delete/rotate/set_ro/update/calls/purge, audit.retention.get/set, storage.add/update/remove/preview/set_control/relocate, account.list/create/passwd/role/disable/delete, grant.list/add/remove)"
        )),
    }
}

/// `list_defs` yields `(name, text)` pairs; the visibility rule is the same as
/// [`visible`]'s, applied to the name.
fn visible_pairs(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
    defs: Vec<(String, String)>,
) -> Vec<(String, String)> {
    defs.into_iter()
        .filter(|(n, _)| governs(rt, who, n))
        .collect()
}

/// The JSON shape of one account row: what the console lists and edits. NEVER
/// includes the password digest — there is no such field on `AccountInfo`, which
/// is why a list can be handed to any admin without thinking about it.
fn acct_json(a: &crate::webauth::AccountInfo) -> serde_json::Value {
    use serde_json::json;
    json!({
        "account": a.account,
        "role": a.role,
        "created_at": a.created_at,
        "disabled_at": a.disabled_at,
        "last_login_at": a.last_login_at,
        "bases": a.bases,
    })
}

/// The account, delegation and view-detail verbs the web console is built from.
/// `authorize` has already decided that this caller may run `op`; what is decided
/// HERE is the shape, and the invariants that are not access rules:
///
/// - a password is checked against the policy before it is stretched, and the
///   digest is never returned or logged;
/// - an account store's last enabled admin cannot be demoted, disabled or
///   deleted, because that locks every future sign-in out of the deployment;
/// - a delegation is always stored against the BASE a name resolves to, so
///   granting a lens cannot create a grant that never matches.
fn web_dispatch(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
    op: &str,
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    use crate::webauth::{self, Role};
    use serde_json::json;
    // Every verb below needs the account store, so it is bound once and its
    // absence is a refusal of the whole plane rather than of one op: a server
    // without `--control-listen` has no accounts, and saying that here is what
    // stops each arm from inventing its own version of the same complaint.
    let s = rt.web_auth.as_deref().ok_or_else(|| {
        "this server has no web account store (it needs --control-listen) — accounts and \
         delegations live beside the control plane's api keys".to_string()
    })?;
    match op {
        "whoami" => Ok(json!({
            "account": who.account,
            "role": who.role.as_str(),
            "super": who.is_super(),
            "bases": who.bases,
        })),
        "account.list" => {
            let rows: Vec<serde_json::Value> = s.list()?.iter().map(acct_json).collect();
            Ok(json!(rows))
        }
        "account.create" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let password = req_str(a, "password")?;
            // Named before the policy check and before the store's own UNIQUE
            // error: the console's form needs to say "that name is taken", and a
            // raw `UNIQUE constraint failed: web_accounts.account` is the backend
            // leaking into a person's face. A race still lands on the constraint,
            // which is the real guard.
            if let Some(cur) = s.get(&account)? {
                return Err(if cur.disabled_at.is_some() {
                    format!("a web account '{account}' already exists and is disabled — enable it (`web enable --account {account}`) rather than creating it again")
                } else {
                    format!("a web account '{account}' already exists — change its password with `web passwd --account {account}` if that is what is intended")
                });
            }
            let role = match a.get("role").and_then(|v| v.as_str()) {
                Some(r) => Role::parse(r)?,
                // The conservative default: a new account manages nothing until
                // it is delegated, so creating one cannot accidentally create an
                // administrator.
                None => Role::User,
            };
            webauth::check_password(&account, &password)?;
            s.create(&account, &webauth::hash_password(&password), role)?;
            Ok(json!({
                "account": account,
                "role": role.as_str(),
                "bases": Vec::<String>::new(),
                "note": if role == Role::Admin {
                    "this account governs the whole deployment — an admin's grants are not read"
                } else {
                    "delegate a base view before this account can manage anything"
                },
            }))
        }
        "account.passwd" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let password = req_str(a, "password")?;
            webauth::check_password(&account, &password)?;
            if !s.set_password(&account, &webauth::hash_password(&password))? {
                return Err(format!("no web account '{account}'"));
            }
            Ok(json!({"account": account, "passwordChanged": true}))
        }
        "account.role" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let role = Role::parse(&req_str(a, "role")?)?;
            let cur = s
                .get(&account)?
                .ok_or_else(|| format!("no web account '{account}'"))?;
            // Guarded on the way DOWN only, and against the number that matters:
            // an ENABLED admin. A deployment whose last admin is disabled is
            // already locked out and cannot be reached by this call at all.
            if role != Role::Admin
                && cur.role == Role::Admin.as_str()
                && cur.disabled_at.is_none()
                && s.active_admins()? <= 1
            {
                return Err(format!(
                    "'{account}' is the only enabled administrator — create a second admin and \
                     verify you can sign in as it before demoting this one"
                ));
            }
            if !s.set_role(&account, role)? {
                return Err(format!("no web account '{account}'"));
            }
            Ok(json!({"account": account, "role": role.as_str()}))
        }
        "account.disable" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let disabled = a.get("disabled").and_then(|v| v.as_bool()).unwrap_or(true);
            let cur = s
                .get(&account)?
                .ok_or_else(|| format!("no web account '{account}'"))?;
            if disabled
                && cur.role == Role::Admin.as_str()
                && cur.disabled_at.is_none()
                && s.active_admins()? <= 1
            {
                return Err(format!(
                    "'{account}' is the only enabled administrator — disabling it locks every \
                     sign-in out of the deployment; enable a second admin first"
                ));
            }
            if !s.set_disabled(&account, disabled)? {
                return Err(format!("no web account '{account}'"));
            }
            Ok(json!({"account": account, "disabled": disabled}))
        }
        "account.delete" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let cur = s
                .get(&account)?
                .ok_or_else(|| format!("no web account '{account}'"))?;
            if cur.role == Role::Admin.as_str()
                && cur.disabled_at.is_none()
                && s.active_admins()? <= 1
            {
                return Err(format!(
                    "'{account}' is the only enabled administrator — it cannot be deleted out of \
                     the last lock on the deployment"
                ));
            }
            // Its credentials outlive it on purpose (see `WebAuthStore::delete`),
            // so the reply has to say what still needs doing rather than let a
            // clean-looking success hide live mounts attributed to nobody.
            let keys = rt
                .ctl_keys
                .as_ref()
                .map(|k| {
                    k.list()
                        .map(|rows| {
                            rows.iter()
                                .filter(|r| {
                                    r.owner.as_deref() == Some(account.as_str())
                                        && r.revoked_at.is_none()
                                        // An expired row needs no revoking — it
                                        // already cannot authenticate.
                                        && !r.expired
                                })
                                .count()
                        })
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            if !s.delete(&account)? {
                return Err(format!("no web account '{account}'"));
            }
            Ok(json!({
                "account": account,
                "deleted": true,
                "liveKeys": keys,
                "note": if keys > 0 {
                    format!(
                        "{} still minted by this account are NOT revoked — revoke them explicitly if they should stop working",
                        crate::cli_style::plural(keys, "api key", "api keys")
                    )
                } else {
                    "its grants are gone; it minted no live api keys".to_string()
                },
            }))
        }
        "grant.list" => {
            let filter = a.get("account").and_then(|v| v.as_str());
            let rows: Vec<serde_json::Value> = s
                .list_grants()?
                .into_iter()
                .filter(|g| filter.is_none_or(|f| g.account == f))
                .map(|g| {
                    json!({
                        "account": g.account,
                        "base_view": g.base_view,
                        "perm": g.perm,
                        "granted_at": g.granted_at,
                        "granted_by": g.granted_by,
                    })
                })
                .collect();
            Ok(json!(rows))
        }
        "grant.add" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let named = req_str(a, "base")?;
            if s.get(&account)?.is_none() {
                return Err(format!(
                    "no web account '{account}' — create it first (`grovefs web account create`)"
                ));
            }
            // Stored against the BASE the name resolves to. A grant on a lens
            // would be a row that matches nothing (the ACL resolves outward from
            // any name to its base), so normalizing here turns a mistake into a
            // working grant and says what it did.
            let base = resolve_base_rt(rt, &named)?;
            s.grant(&account, &base, Some(&who.account))?;
            Ok(json!({
                "account": account,
                "base": base,
                "asNamed": base == named,
                "grantedBy": who.account,
            }))
        }
        "grant.remove" => {
            let account = webauth::normalize_account(&req_str(a, "account")?)?;
            let named = req_str(a, "base")?;
            let base = resolve_base_rt(rt, &named).unwrap_or_else(|_| named.clone());
            // Removing the delegation an active session relies on takes effect on
            // that session's NEXT call (the principal is re-read per request), so
            // there is nothing to expire and nothing to invalidate here.
            let removed =
                s.ungrant(&account, &base)? || (base != named && s.ungrant(&account, &named)?);
            Ok(json!({"account": account, "base": base, "removed": removed}))
        }
        // The per-view page. Deliberately built from the CONTROL plane's own
        // answers (definitions, trees, stamps, keys, live sessions) instead of
        // walking the tree: a node/blob count would open an engine and read
        // every row, which on a large PG view is not something a page load may
        // do. `view export` and the mount's own `du` are the paths that cost
        // that, and they are explicit.
        "view.stats" => {
            let view = req_str(a, "view")?;
            let def = rt.control.get_def_raw(&view)?;
            let kind = match &def {
                Some(text) => {
                    let parsed = crate::layout::LayoutRules::parse_def(text)
                        .map_err(|e| format!("bad view definition '{view}': {e}"))?;
                    match parsed {
                        crate::layout::ViewDef::Derived(_, _) => "derived",
                        crate::layout::ViewDef::Fork(_) => "fork",
                        crate::layout::ViewDef::Alias(_) => "alias",
                    }
                }
                None if physical_tree_exists(rt, &view)? => "base",
                None => "none",
            };
            let base = resolve_base_rt(rt, &view).ok();
            // The view's FAMILY: every name that resolves to this same base.
            // Only computed for a base name (a delegate's own view list is
            // small, and this is one resolve per name).
            let mut family: Vec<String> = Vec::new();
            if base.as_deref() == Some(view.as_str()) {
                let mut names: Vec<String> = physical_tree_list(rt)?;
                names.extend(rt.control.list_defs()?.into_iter().map(|(n, _)| n));
                // The two listings OVERLAP by design: a fork has a definition
                // (`fork <base>`) and a tree of its own, so it appears on both
                // sides. A family is a set of names — a repeated one would
                // render as two rows for one view and double the resolve work.
                names.sort();
                names.dedup();
                for n in names {
                    if n != view
                        && resolve_base_rt(rt, &n)
                            .ok()
                            .as_deref()
                            == Some(view.as_str())
                    {
                        family.push(n);
                    }
                }
                family.sort();
            }
            let keys = rt.ctl_keys.as_ref().and_then(|k| {
                k.list().ok().map(|rows| {
                    rows.iter()
                        .filter(|r| r.view.as_deref() == Some(view.as_str()))
                        .count()
                })
            });
            let sessions = rt.subs.lock().get(&view).map(|m| m.len()).unwrap_or(0);
            let resident = rt
                .cache
                .lock()
                .contains_key(base.as_deref().unwrap_or(&view))
                || rt.views.lock().contains_key(&view);
            // Which instance hosts this view's schema. Read-only by
            // construction: the placement map, never `resolve_view_home`
            // (whose migration bootstrap can WRITE a row). A multi-instance
            // view with no row is hash-routed, and `null` is the honest answer.
            let instance = match &rt.store {
                StoreKind::Pg(spec) => match crate::pg_store::instance_report(spec) {
                    Ok(report) if report.instances.len() == 1 => {
                        Some(report.instances[0].name.clone())
                    }
                    Ok(report) => report.placement.get(&view).cloned(),
                    Err(_) => None,
                },
                StoreKind::Sqlite => Some("local".to_string()),
                #[cfg(feature = "treedb")]
                StoreKind::Treedb(_) => Some("treedb".to_string()),
            };
            Ok(json!({
                "name": view,
                "kind": kind,
                "base": base,
                "definition": def,
                "stamp": rt.control.stamp(&view),
                "tree": physical_tree_exists(rt, &view)?,
                "forkTree": fork_tree_exists(rt, &view)?,
                "family": family,
                "keys": keys,
                "sessions": sessions,
                "resident": resident,
                "instance": instance,
            }))
        }
        other => Err(format!(
            "control_dispatch routed an unknown account op '{other}'"
        )),
    }
}

// ---- portable dumps over the wire (export / import) -----------------------
//
// A dump is metadata only (ids, names, inodes, `data_ref` keys), yet it can be
// large — one line per node. So it moves in CHUNKS through a staging file under
// `<base>/meta/.xfer/`, a dot-prefixed directory that the tree enumerator never
// reads as a view; `refs rebuild` therefore cannot see a staged dump as a tree.
// Handles are MINTED HERE, so a client
// cannot name a path at all; the chunk boundary is always a line boundary, so a
// chunk is always valid UTF-8 and a row is never split across two messages.

/// Default chunk size for one request/reply body (4 MiB). The client asks for
/// what it wants; this is only the server's default.
const XFER_CHUNK: u64 = 4 << 20;

fn xfer_dir(rt: &MetaRuntime) -> std::path::PathBuf {
    crate::meta::xfer_dir(&rt.base)
}

/// Strict handle check: minted by [`new_xfer_handle`], so anything else is a
/// client trying to name a path. `..`, separators and dots are all refused.
fn xfer_path(rt: &MetaRuntime, handle: &str) -> Result<std::path::PathBuf, String> {
    let ok = !handle.is_empty()
        && handle.len() <= 96
        && handle
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !ok {
        return Err(format!(
            "malformed transfer handle '{handle}' — handles are minted by the server"
        ));
    }
    Ok(xfer_dir(rt).join(handle))
}

fn new_xfer_handle(prefix: char) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{}-{nanos}", std::process::id())
}

/// Drop staging files nobody finished. Best effort and deliberately age-gated:
/// a transfer that is in flight MUST survive, so only files older than this are
/// removed (a crashed client is the case this exists for).
fn sweep_xfer(dir: &std::path::Path) {
    const STALE: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let Ok(md) = ent.metadata() else { continue };
        let old = md
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE);
        if old {
            let _ = std::fs::remove_file(ent.path());
        }
    }
}

/// Refuse to export a name that has no tree of its own, before any staging file
/// exists — the same guard both other arms apply, stated by name.
fn refuse_virtual_for_export(view: &str, definition: Option<&str>) -> Result<(), String> {
    let Some(text) = definition else {
        return Ok(());
    };
    match crate::layout::LayoutRules::parse_def(text)
        .map_err(|e| format!("bad view definition '{view}': {e}"))?
    {
        crate::layout::ViewDef::Alias(real) => Err(format!(
            "'{view}' is a pure alias of real view '{real}' — export '{real}' instead (an alias \
             has no metadata tree of its own)"
        )),
        crate::layout::ViewDef::Derived(base, _) => Err(format!(
            "'{view}' is a derived (virtual) view over '{base}' — export '{base}' instead (a \
             derived view has no metadata tree of its own)"
        )),
        crate::layout::ViewDef::Fork(_) => Ok(()),
    }
}

/// Render one view's tree into a staging file and hand the client a handle. The
/// CLI then pulls it in chunks; a failure here leaves no file behind (every
/// backend's dump writes beside its destination and renames).
fn view_export_stage(
    rt: &Arc<MetaRuntime>,
    view: &str,
    who: &crate::webauth::Principal,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    if !crate::layout::valid_view_name(view) {
        return Err(format!("invalid view name '{view}'"));
    }
    let definition = rt.control.get_def_raw(view)?;
    refuse_virtual_for_export(view, definition.as_deref())?;
    // Refused BEFORE any staging file or handle exists: the dump readers below
    // are SQLite/PG-shaped SQL, and a treedb tree has no equivalent yet.
    #[cfg(feature = "treedb")]
    if matches!(rt.store, StoreKind::Treedb(_)) {
        return Err(
            "view export/import is not implemented for a treedb store — treedb snapshots its \
             own directory (`treedb snapshot`), which is the durable dump of these trees"
                .to_string(),
        );
    }
    let dir = xfer_dir(rt);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    sweep_xfer(&dir);
    let handle = new_xfer_handle('x');
    let path = xfer_path(rt, &handle)?;
    // Ownership is recorded the moment the handle exists, so the chunk pulls
    // that follow (each on its own connection, with no session to carry an
    // identity) are still served only to the principal that staged the dump.
    rt.claim_xfer(&handle, &who.account);
    let st = match &rt.store {
        StoreKind::Sqlite => crate::meta::export_view(&rt.base, view, &path, true)?,
        StoreKind::Pg(uri) => {
            crate::pg_store::export_view(uri, view, &path, true, definition.clone())?
        }
        #[cfg(feature = "treedb")]
        // The guard above already refused treedb, and naming the variant here
        // instead of with a catch-all is what keeps a future backend from
        // quietly reusing SQLite's dump reader.
        StoreKind::Treedb(_) => unreachable!("export is refused for a treedb store above"),
    };
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("cannot stat staged export {handle}: {e}"))?
        .len();
    Ok(json!({
        "handle": handle,
        "size": size,
        "nodes": st.nodes,
        "blobs": st.blobs,
        "kind": st.kind,
    }))
}

/// Hand back one chunk of a staged export, ending on a line boundary.
fn view_export_chunk(
    rt: &Arc<MetaRuntime>,
    handle: &str,
    offset: u64,
    max: u64,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    use std::io::{Read, Seek, SeekFrom};
    let path = xfer_path(rt, handle)?;
    let mut f = std::fs::File::open(&path).map_err(|e| {
        format!(
            "no staged export '{handle}' ({e}) — a staged dump does not survive a server restart; \
             re-run `view export`"
        )
    })?;
    let total = f
        .metadata()
        .map_err(|e| format!("cannot stat staged export {handle}: {e}"))?
        .len();
    if offset > total {
        return Err(format!(
            "chunk offset {offset} is past the end of the staged export ({total} bytes)"
        ));
    }
    f.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("cannot seek staged export {handle}: {e}"))?;
    let want = max.clamp(1, 64 << 20).min(total - offset);
    let mut buf = vec![0u8; want as usize];
    f.read_exact(&mut buf)
        .map_err(|e| format!("cannot read staged export {handle}: {e}"))?;
    let mut next = offset + buf.len() as u64;
    let mut eof = next >= total;
    if !eof {
        // Never split a row (or a UTF-8 sequence): cut at the last newline.
        // A single row longer than the window grows the read to its end.
        while !eof && !buf.contains(&b'\n') && buf.len() < (64 << 20) {
            let mut more = vec![0u8; (buf.len().max(1 << 10)).min((total - next) as usize)];
            let n = f
                .read(&mut more)
                .map_err(|e| format!("cannot read staged export {handle}: {e}"))?;
            buf.extend_from_slice(&more[..n]);
            next = offset + buf.len() as u64;
            eof = next >= total;
        }
        if !eof {
            let cut = buf
                .iter()
                .rposition(|&b| b == b'\n')
                .map(|p| p + 1)
                .unwrap_or(buf.len());
            buf.truncate(cut);
            next = offset + buf.len() as u64;
        }
    }
    let text = String::from_utf8(buf)
        .map_err(|e| format!("staged export '{handle}' is not valid UTF-8: {e}"))?;
    Ok(json!({"text": text, "next": next, "eof": next >= total}))
}

/// Mint a handle for an upload. The file starts empty; every `put` must arrive
/// at exactly the current length, so a retried or reordered chunk fails loudly
/// instead of silently corrupting the dump.
fn view_import_begin(
    rt: &Arc<MetaRuntime>,
    who: &crate::webauth::Principal,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let dir = xfer_dir(rt);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    sweep_xfer(&dir);
    let handle = new_xfer_handle('i');
    let path = xfer_path(rt, &handle)?;
    rt.claim_xfer(&handle, &who.account);
    std::fs::File::create(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    Ok(json!({"handle": handle}))
}

fn view_import_put(
    rt: &Arc<MetaRuntime>,
    handle: &str,
    offset: u64,
    text: &str,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    use std::io::Write;
    let path = xfer_path(rt, handle)?;
    let have = std::fs::metadata(&path)
        .map_err(|e| {
            format!("no upload staged as '{handle}' ({e}) — call `view.import.begin` first")
        })?
        .len();
    if have != offset {
        return Err(format!(
            "upload '{handle}' is at {} but this chunk starts at {offset} — the \
             previous chunk did not land; restart the import",
            crate::cli_style::plural(have as usize, "byte", "bytes")
        ));
    }
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let size = have + text.len() as u64;
    Ok(json!({"size": size}))
}

/// Install the uploaded dump, then (for `--as-fork`) record the fork definition.
/// The definition write is part of the SAME verdict: if it fails, the imported
/// tree is torn down again rather than left as a base view the operator believes
/// is a fork.
fn view_import_commit(
    rt: &Arc<MetaRuntime>,
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let view = req_str(a, "view")?;
    let handle = req_str(a, "handle")?;
    let path = xfer_path(rt, &handle)?;
    let replace = a.get("replace").and_then(|v| v.as_bool()).unwrap_or(false);
    let as_fork = a
        .get("as_fork")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if !crate::layout::valid_view_name(&view) {
        return Err(format!("invalid view name '{view}'"));
    }
    if rt.control.get_def_raw(&view)?.is_some() {
        return Err(format!(
            "view '{view}' already has a definition — remove it first (`view rm --name {view}`) \
             before importing"
        ));
    }
    if let Some(base) = &as_fork {
        if !crate::layout::valid_view_name(base) {
            return Err(format!("invalid base view name '{base}'"));
        }
        if base == &view {
            return Err("fork name must differ from its base".to_string());
        }
        if rt.control.get_def_raw(base)?.is_some() {
            return Err(format!(
                "base '{base}' is governed by a definition (alias/derived/fork) — fork the \
                 physical base tree instead"
            ));
        }
        if !physical_tree_exists(rt, base)? {
            return Err(format!(
                "no physical base tree '{base}' — import the base first, or omit --as-fork"
            ));
        }
    }
    let st =
        match &rt.store {
            StoreKind::Sqlite => crate::meta::import_view(&rt.base, &view, &path, replace)?,
            StoreKind::Pg(uri) => crate::pg_store::import_view(uri, &view, &path, replace)?,
            #[cfg(feature = "treedb")]
            // No dump reader for treedb (see `view_export_stage`): the tree can only
            // be created empty and written through a mount.
            StoreKind::Treedb(_) => return Err(
                "view export/import is not implemented for a treedb store — create the base with \
                 `view create` and write it through a mount"
                    .to_string(),
            ),
        };
    if let Some(base) = &as_fork {
        if let Err(e) = rt.control.put_def(&view, &format!("fork {base}\n")) {
            let rollback = drop_imported_tree(rt, &view);
            return Err(format!(
                "imported the tree but cannot record `fork {base}` for '{view}': {e}; {rollback}"
            ));
        }
    }
    rt.evict();
    let _ = std::fs::remove_file(&path);
    rt.release_xfer(&handle);
    Ok(json!({
        "nodes": st.nodes,
        "blobs": st.blobs,
        "kind": st.kind,
        "replaced": st.replaced,
        "as_fork": as_fork,
    }))
}

/// Undo a just-imported tree (the `--as-fork` rollback). Bytes are NOT touched:
/// they are still named by whatever the source tree is, and the ledger follows
/// the trees that exist.
fn drop_imported_tree(rt: &Arc<MetaRuntime>, view: &str) -> String {
    match &rt.store {
        StoreKind::Sqlite => {
            for ext in crate::meta::TREE_DB_EXTS {
                let _ = std::fs::remove_file(crate::meta::view_db_with_ext(&rt.base, view, ext));
            }
            let _ = std::fs::remove_dir(crate::meta::view_dir(&rt.base, view));
            let _ = crate::meta::rebuild_ledger(&rt.base);
            "the imported tree was removed again".to_string()
        }
        StoreKind::Pg(uri) => match crate::pg_store::PgEngine::remove_view(uri, view) {
            Ok(_) => "the imported tree was removed again".to_string(),
            Err(e) => format!(
                "the imported tree could NOT be removed ({e}) — drop schema for '{view}' by hand"
            ),
        },
        #[cfg(feature = "treedb")]
        StoreKind::Treedb(addrs) => {
            match crate::treedb_store::find_tree_home(addrs, view)
                .ok()
                .flatten()
            {
                Some(home) => match crate::treedb_store::TreedbStore::drop_view(&home, view) {
                    Ok(_) => "the imported tree was removed again".to_string(),
                    Err(e) => format!(
                        "the imported tree could NOT be removed ({e}) — drop view '{view}' in treedb at {home} by hand"
                    ),
                },
                // Nothing to undo: the copy never landed on any instance.
                None => "nothing to roll back".to_string(),
            }
        }
    }
}

fn view_xfer_drop(rt: &Arc<MetaRuntime>, handle: &str) -> Result<serde_json::Value, String> {
    let path = xfer_path(rt, handle)?;
    let _ = std::fs::remove_file(&path);
    rt.release_xfer(handle);
    Ok(serde_json::Value::Null)
}

/// `view move --to-meta NAME`: hand this view's SERVING DUTY to THIS instance.
///
/// It runs against the TARGET's control port, not the source's, because the
/// target is the process that has to answer for the tree afterwards: a row that
/// names an instance which cannot open the tree is worse than no move at all.
/// So the first thing it does is the same existence probe a mount would make
/// ([`physical_tree_exists`]), and a "no" is a refusal — never a fresh empty
/// tree behind a name that already has content somewhere.
///
/// What moves is the ROW, not the bytes. Under `--meta-store postgres://…` or
/// `treedb://…` the tree already lives in a database this process can reach; the
/// placement table decides which PROCESS serves it, which is the lever for meta
/// workers, engine pools and one host's connection limit. A SQLite tree has no
/// such shared home — the file is on the old host's disk — so that deployment
/// still needs the byte path (`view export` / `view import`), and the refusal
/// says so rather than flipping a row that would serve nothing.
fn view_move_meta(rt: &MetaRuntime, a: &serde_json::Value) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let view = req_str(a, "view")?;
    if !crate::layout::valid_view_name(&view) {
        return Err(format!("invalid view name '{view}'"));
    }
    let sh = rt.shard.as_ref().ok_or_else(|| {
        "this meta-server was started without --shard-ring, so it serves every view \
         itself — there is no other instance to move between"
         .to_string()
    })?;
    // The CLI names the node it meant; THIS process is the one answering. A
    // mismatch means an operator pointed at the wrong port, and adopting anyway
    // would place the view on a process nobody asked about, so it is refused —
    // with the name this instance answers to, which is what they need to fix the
    // command.
    if let Some(want) = a.get("to").and_then(|v| v.as_str()) {
        let want = want.trim();
        if !want.is_empty() && !want.eq_ignore_ascii_case(sh.me().name.as_str()) {
            crate::stats::count(crate::stats::Counter::ShardRefuse, 1);
            return Err(format!(
                "this meta-server is ring node '{}', not '{want}' — run `view move --view {view} \
                 --to-meta {want}` against THAT instance's --control-server",
                sh.me().name
            ));
        }
    }
    let prev = sh.placement_map().unwrap_or_default().remove(&view);
    if prev.as_deref() == Some(sh.me().name.as_str()) {
        return Ok(json!(format!(
            "view '{view}' is already placed on '{}' — nothing to move",
            sh.me().name
        )));
    }
    if !physical_tree_exists(rt, &view)? {
        // Name the node the row still points at, because that is the instance
        // whose operator has to be in the conversation about the bytes.
        let from = prev.clone().unwrap_or_else(|| "its current home".into());
        return Err(match &rt.store {
            StoreKind::Sqlite => format!(
                "view '{view}' has no tree on this host — a SQLite tree lives in one instance's \
                 <base>/meta/ ({from}), so move it with `view export` there and `view import` \
                 here, then `view move --to-meta`",
            ),
            _ => format!(
                "view '{view}' has no tree reachable from this instance's backend ({}) — the \
                 placement row can name a process, it cannot conjure a tree; point this instance's \
                 --meta-store at the database that holds it",
                sh.store_fingerprint()
            ),
        });
    }
    if let Err(e) = sh.adopt(&view) {
        crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
        return Err(format!("view move: {e}"));
    }
    // This process now serves the tree, and may have held a verdict about it from
    // when it did not (a cached "not mine", or an engine opened against a backend
    // it has since been told to stop using). Drop the caches so the next resolve
    // reads the row it just wrote; the deposed peer learns from the same table on
    // its own sweep.
    rt.evict();
    Ok(json!(match prev {
        Some(from) => format!(
            "moved view '{view}' from meta-server '{from}' to '{}' ({}); mounts now resolve \
             here, and '{}' drops its cached tree within {}",
            sh.me().name,
            sh.store_fingerprint(),
            from,
            sweep_span_text(sh.sweep_ms())
        ),
        None => format!(
            "placed view '{view}' on '{}' ({})",
            sh.me().name,
            sh.store_fingerprint()
        ),
    }))
}

fn view_rm_base(
    rt: &Arc<MetaRuntime>,
    view: &str,
    data_root: Option<&str>,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    if !crate::layout::valid_view_name(view) {
        return Err(format!("invalid view name '{view}'"));
    }
    if rt.control.has_def(view)? {
        return Err(format!(
            "'{view}' is governed by a view definition — remove it first with `view rm --name {view}` (without --base)"
        ));
    }
    for (dname, text) in rt.control.list_defs()? {
        let dep = match crate::layout::LayoutRules::parse_def(&text) {
            Ok(crate::layout::ViewDef::Derived(b, _)) => b == view,
            Ok(crate::layout::ViewDef::Fork(b)) => b == view,
            Ok(crate::layout::ViewDef::Alias(r)) => r == view,
            Err(_) => false,
        };
        if dep {
            return Err(format!(
                "view '{dname}' is governed by a definition over base '{view}' — remove it first (`view rm --name {dname}`)"
            ));
        }
    }
    // Mounts on THIS host are visible, mounts on client machines are not —
    // stated in the reply rather than silently assumed away.
    if let Some(mp) = mounted_here(view) {
        return Err(format!(
            "view '{view}' is mounted ON THE SERVER HOST at {mp} — unmount it first; mounts on other machines are not visible from here, stop them too"
        ));
    }
    let droot = data_root
        .map(PathBuf::from)
        .unwrap_or_else(|| rt.base.clone());
    let report = match &rt.store {
        StoreKind::Pg(uri) => {
            let rep = crate::pg_store::PgEngine::remove_view(uri, view)?;
            let bytes = free_unbooked(&rep.unbooked_refs, &droot);
            format!(
                "removed base view '{view}' from {}: {} gone, {} no longer held by any view{}; {bytes}",
                crate::pg_store::redact_uri(uri),
                crate::cli_style::plural(rep.entries as usize, "node", "nodes"),
                crate::cli_style::plural(rep.unbooked, "object", "objects"),
                if rep.still_held > 0 {
                    format!(", {} still held by other views", rep.still_held)
                } else {
                    String::new()
                }
            )
        }
        StoreKind::Sqlite => {
            let rm = crate::meta::remove_base_view(&rt.base, view)?;
            let (mut stayed, mut refs) = (0usize, Vec::new());
            for dr in &rm.blob_refs {
                if crate::meta::ledger_holds(&rt.base, dr).unwrap_or(true) {
                    stayed += 1;
                    continue;
                }
                refs.push(dr.clone());
            }
            let bytes = free_unbooked(&refs, &droot);
            format!(
                "removed base view '{view}': {} gone, {} dropped, {stayed} still held by other views; {bytes}",
                crate::cli_style::plural(rm.nodes as usize, "node", "nodes"),
                crate::cli_style::plural(rm.blob_refs.len(), "blob reference", "blob references")
            )
        }
        #[cfg(feature = "treedb")]
        StoreKind::Treedb(addrs) => {
            // treedb keeps the holder count inside the tree itself, so there is
            // no separate ledger to consult and nothing to report about refs
            // that other views still hold: dropping a view frees exactly its own
            // rows. The BYTES are a data server's business, as under PG.
            let home = crate::treedb_store::find_tree_home(addrs, view)?
                .ok_or_else(|| format!("no base tree '{view}' in the treedb instances"))?;
            crate::treedb_store::TreedbStore::drop_view(&home, view)
                .map_err(|e| format!("cannot drop treedb view '{view}' at {home}: {e}"))?;
            // The base's def-home marker goes with it once nothing remains
            // inside: member defs were refused above unless they were removed,
            // so an empty directory here is only noise.
            let _ = std::fs::remove_dir(crate::meta::view_dir(&rt.base, view));
            format!(
                "removed base view '{view}' from treedb at {home}; content objects are not touched — they belong to the data servers"
            )
        }
    };
    // Drop cached engines: the tree they point at no longer exists.
    rt.evict();
    Ok(json!(report))
}

fn refs_rebuild(rt: &Arc<MetaRuntime>) -> Result<serde_json::Value, String> {
    use serde_json::json;
    match &rt.store {
        StoreKind::Pg(uri) => {
            let rep = crate::pg_store::rebuild_ledger(uri)?;
            Ok(json!(format!(
                "refs ledger rebuilt in {}: {}, {}, {}; {} corrected, {} deleted",
                crate::pg_store::redact_uri(uri),
                crate::cli_style::plural(rep.trees, "tree", "trees"),
                crate::cli_style::plural(rep.refs, "content key", "content keys"),
                crate::cli_style::plural(rep.holders as usize, "holder unit", "holder units"),
                crate::cli_style::plural(rep.rows_fixed, "row", "rows"),
                crate::cli_style::plural(rep.rows_deleted, "row", "rows")
            )))
        }
        StoreKind::Sqlite => {
            let n = crate::meta::rebuild_ledger(&rt.base).map_err(|e| e.to_string())?;
            Ok(json!(format!(
                "refs ledger rebuilt at {}: {n} holder entries across the surviving views",
                crate::meta::control_db_path(&rt.base, "refs").display()
            )))
        }
        #[cfg(feature = "treedb")]
        // There is no ledger to rebuild: treedb derives the holder count from
        // the live tree inside each op, so a stale count is not a state it can
        // reach. Refusing beats rewriting rows the engine owns.
        StoreKind::Treedb(_) => Err(
            "`refs rebuild` has nothing to do for a treedb store: holder counts are maintained \
             inside the engine, never in a separate ledger"
                .to_string(),
        ),
    }
}

/// What this server's store says its trees name, in the one shape the audit
/// judges: the same [`crate::gc::Picture`] the offline scan builds from
/// `meta/<view>/`. Reading the trees WHERE THEY LIVE is the whole reason this runs
/// on the server — an operator's machine has neither the local trees nor the
/// PG schemas, only the admin key.
fn gc_picture(rt: &Arc<MetaRuntime>) -> Result<crate::gc::Picture, String> {
    match &rt.store {
        StoreKind::Sqlite => crate::gc::picture_sqlite(&rt.base),
        StoreKind::Pg(uri) => {
            let p = crate::pg_store::reference_picture(uri)?;
            Ok(crate::gc::Picture {
                refs: crate::gc::Refs::from_keys(p.trees, p.refs.into_keys()),
                ledger: crate::gc::Ledger::from_keys(
                    p.booked.into_iter().filter(|(_, h)| *h > 0).map(|(k, _)| k),
                ),
            })
        }
        // An empty Picture is NOT an acceptable answer here: every byte would
        // look unreferenced and an audit that trusts it would delete live data.
        // treedb can dump its trees (`dump_tree` feeds `du`), but the ledger
        // side has no aggregate query yet, so the audit refuses to judge.
        #[cfg(feature = "treedb")]
        StoreKind::Treedb(_) => Err(
            "gc audit is not implemented for a treedb store — it would report every object as \
             garbage, which is worse than refusing"
                .to_string(),
        ),
    }
}

/// Walk ONE data server's object pages to the end.
///
/// A server that cannot enumerate (an older build, or a backend with no
/// listing) ABORTS the audit: reporting a healthy-looking zero for bytes nobody
/// listed is the one answer worse than an error.
fn list_server(
    be: &crate::remote::client::RemoteBackend,
    addr: &str,
) -> Result<Vec<crate::backend::ObjectRow>, String> {
    use crate::backend::StorageBackend;
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = be.list_objects(cursor.as_deref(), 4096).map_err(|e| {
            format!(
                "data server {addr} cannot enumerate its objects ({e}) — refusing to audit bytes nobody listed"
            )
        })?;
        out.extend(page.rows);
        match page.next {
            // A cursor that does not advance would make this loop re-judge the
            // same keys forever, so it is an error rather than a retry.
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            Some(next) => {
                return Err(format!(
                    "data server {addr} repeated page cursor '{next}' — it cannot enumerate a stable walk, so the audit would see the same objects twice"
                ))
            }
            None => return Ok(out),
        }
    }
}

/// The control-plane half of `gc`: the TREES are read here, where they live
/// (this server's backend), and the OBJECTS are listed from the data servers
/// named in the request — so `gc` works from any machine holding an admin key,
/// for every backend, instead of demanding a local `<data-dir>` that only exists
/// on the server host.
///
/// Two limits are reported, never papered over: the silence proof covers THIS
/// server's own sessions plus mounts on this host (a client machine's mount is
/// invisible here, exactly as it is to `view rm --base`), and the grace window
/// is judged with this host's clock against the data servers' file mtimes.
/// Reclaim deletes only orphans older than the window, through the same
/// [`crate::gc::audit`] verdict the offline scan uses; a ledger-held key is never
/// touched.
fn gc_audit(
    rt: &Arc<MetaRuntime>,
    apply: bool,
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    use crate::backend::StorageBackend;
    use serde_json::json;
    let servers: Vec<String> = a
        .get("data_servers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if servers.is_empty() {
        return Err(
            "gc needs at least one `--data-servers HOST:PORT`: the bytes are owned by the data \
             servers, not by the machine that runs this audit"
                .to_string(),
        );
    }
    let token = a
        .get("data_token")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let api_key = a
        .get("data_api_key")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let grace = crate::gc::parse_age(
        a.get("older_than")
            .and_then(|v| v.as_str())
            .unwrap_or("24h"),
    )?;
    let force = a.get("force").and_then(|v| v.as_bool()).unwrap_or(false);

    let pic = gc_picture(rt)?;
    // Silence, as far as THIS server can see it: every live mount session it
    // serves, plus a mount of the same view on its own host.
    let sessions: Vec<(String, usize)> = rt
        .subs
        .lock()
        .iter()
        .filter(|(_, m)| !m.is_empty())
        .map(|(v, m)| (v.clone(), m.len()))
        .collect();
    let mounts: Vec<String> = pic
        .refs
        .views
        .iter()
        .filter_map(|v| mounted_here(v).map(|mp| format!("{v} at {mp}")))
        .collect();
    if apply && (!sessions.is_empty() || !mounts.is_empty()) {
        let mut live: Vec<String> = sessions
            .iter()
            .map(|(v, n)| {
                format!(
                    "{v} ({} on this server)",
                    crate::cli_style::plural(*n, "live session", "live sessions")
                )
            })
            .collect();
        live.extend(mounts.iter().cloned());
        return Err(format!(
            "gc --apply refused: this deployment is in use — {}; stop those mounts first (reclaim \
             must run offline, and a mount on another machine is not visible from here, so stop it too)",
            live.join("; ")
        ));
    }

    let mut objects: Vec<(String, u64, std::time::SystemTime)> = Vec::new();
    let mut backends: Vec<crate::remote::client::RemoteBackend> = Vec::new();
    for addr in &servers {
        let be = crate::remote::client::RemoteBackend::new_with_creds(addr, token, api_key)
            .map_err(|e| format!("cannot reach data server {addr}: {e}"))?;
        for row in list_server(&be, addr)? {
            let mtime = std::time::UNIX_EPOCH + Duration::from_secs(row.mtime_secs.max(0) as u64);
            objects.push((row.key, row.size, mtime));
        }
        backends.push(be);
    }
    let aud = crate::gc::audit(objects, &pic, grace);
    // The same wrong-root guard the offline scan applies: a data server that
    // shares ZERO object with any tree here is almost always the wrong
    // deployment's bytes, and deleting there would kill another store.
    if aud.objects > 0 && !pic.refs.keys.is_empty() && aud.matched == 0 && !force {
        return Err(format!(
            "gc: no object of the data servers {} appears in any view tree on this server ({}, \
             {}) — wrong --data-servers? Nothing was deleted; pass \
             --force only if this is expected",
            servers.join(","),
            crate::cli_style::plural(aud.objects, "object", "objects"),
            crate::cli_style::plural(pic.refs.keys.len(), "referenced key", "referenced keys")
        ));
    }
    let reclaimed = if apply {
        let mut rec = crate::gc::Reclaimed::default();
        for c in &aud.orphans {
            if c.within_grace {
                rec.within_grace += 1;
                continue;
            }
            // The key could have landed on any server AND any of its roots; ask
            // EVERY backend to drop it — a server that has it reclaims it, one
            // that has not answers "already gone". An Ok from the FIRST server
            // alone proved nothing about the others (and their roots), which is
            // exactly how a planted mis-rooted orphan stayed on disk while the
            // report claimed it freed. Held keys never get here.
            let mut last = String::new();
            let mut gone = true;
            for be in &backends {
                if let Err(e) = be.remove(&c.key) {
                    gone = false;
                    last = e.to_string();
                }
            }
            if gone {
                rec.deleted += 1;
                rec.bytes = rec.bytes.saturating_add(c.size);
            } else {
                rec.failed.push(format!("{}: {last}", c.key));
            }
        }
        Some(rec)
    } else {
        None
    };

    let meta = match &rt.store {
        StoreKind::Sqlite => rt.base.display().to_string(),
        StoreKind::Pg(_) => "PostgreSQL (one schema per view; the URI is never echoed)".to_string(),
        #[cfg(feature = "treedb")]
        StoreKind::Treedb(addrs) => format!("treedb://{} (one tree per view)", addrs.join(",")),
    };
    let cand = |c: &crate::gc::Judged| {
        json!({
            "key": c.key,
            "size": c.size,
            "age_secs": crate::gc::age_secs(c.mtime),
            "kind": c.kind_str(),
            "within_grace": c.within_grace,
        })
    };
    Ok(json!({
        "backend": rt.control.backend(),
        "meta_root": meta,
        "data_roots": servers,
        "views": pic.refs.views,
        "referenced_keys": pic.refs.keys.len(),
        "striped_layouts": pic.refs.striped.len(),
        "objects": aud.objects,
        "object_bytes": aud.objects_bytes,
        "matched_objects": aud.matched,
        "orphans": aud.orphans.iter().map(cand).collect::<Vec<_>>(),
        "orphan_bytes": aud.orphan_bytes(),
        "reclaimable": aud.reclaimable(),
        "reclaimable_bytes": aud.reclaimable_bytes(),
        "within_grace": aud.within_grace(),
        "ledger_held": aud.held.iter().map(cand).collect::<Vec<_>>(),
        "ledger_held_bytes": aud.held_bytes(),
        "skipped": Vec::<String>::new(),
        "grace_secs": grace.as_secs(),
        "applied": reclaimed.is_some(),
        "deleted": reclaimed.as_ref().map(|r| r.deleted).unwrap_or(0),
        "deleted_bytes": reclaimed.as_ref().map(|r| r.bytes).unwrap_or(0),
        "delete_failed": reclaimed.as_ref().map(|r| r.failed.clone()).unwrap_or_default(),
        "live_sessions": sessions
            .iter()
            .map(|(v, n)| json!({"view": v, "sessions": n}))
            .collect::<Vec<_>>(),
        "server_mounts": mounts,
        "note": "the silence proof covers this server's sessions and mounts on its host; a mount on another machine is invisible here, and the grace window is judged with this host's clock against the data servers' mtimes",
    }))
}

/// The first mountpoint on THIS host whose FUSE source is `grovefs:<view>`.
/// Same predicate `view rm --base` uses locally; kept here because the server
/// must refuse to delete a tree out from under its own mount table.
fn mounted_here(view: &str) -> Option<String> {
    let content = std::fs::read_to_string("/proc/mounts").ok()?;
    let tag = format!("grovefs:{view}");
    for l in content.lines() {
        let mut it = l.split_whitespace();
        let (Some(dev), Some(mp)) = (it.next(), it.next()) else {
            continue;
        };
        if dev == tag {
            return Some(mp.replace("\\040", " "));
        }
    }
    None
}

/// Millisecond epoch clock for the engine-cache idle stamps. Coarse is fine:
/// the only consumer compares it against a seconds-scale idle window.
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Ask every cached engine to shed the burst connections it is holding above
/// its warm floor, and total up what closed. Handles are cloned out under the
/// cache lock and called after it is released — reaping talks to PostgreSQL,
/// and no dispatch path may wait on that behind this lock.
///
/// Deliberately NOT gated on idleness: a mounted view whose burst has already
/// passed is exactly the case eviction cannot serve (sessions pin the engine),
/// and its idle writers are the ones costing `max_connections` right now.
fn reap_pools(rt: &MetaRuntime) -> usize {
    let engines: Vec<Arc<MetaStore>> = rt
        .cache
        .lock()
        .values()
        .map(|(store, _)| store.clone())
        .collect();
    engines.iter().map(|s| s.shrink_pools()).sum()
}

/// Retire engine cache entries for base views nobody is using: no mounted
/// session (subscriber) AND no dispatch within `engine_idle_ms`. This is what
/// lets one meta-server host far more views than the PG backend could keep
/// CONNECTED: a reclaimed engine closes its pooled writers/readers, and the
/// next op re-opens against the same tree — the reopen path is the one already
/// exercised wholesale by the HA/fence `MetaRuntime::evict` flush.
///
/// The sweeper itself is backend-agnostic (it drops cache entries; it does not
/// know what an engine holds), and that is the right seam, but WHAT it frees
/// differs per backend and the difference is not cosmetic: under PG a dropped
/// entry closes the view's whole pool — warm floor and any burst connections
/// retained above it — which is why the knob is the PG scalability gate at all.
/// See [`MetaServer::with_engine_idle_secs`]. No branch is needed here
/// precisely because eviction is "forget the entry, reopen on next op" for both
/// stores. Burst shedding without eviction is the job of [`reap_pools`].
///
/// In-flight ops are safe by construction: they hold their own `Arc` clones, so
/// removing a map entry only releases the CONNECTIONS once the last clone
/// drops; an op dispatching into a just-evicted view transparently rebuilds
/// the entry. Returns the number of base views evicted.
fn evict_idle(rt: &MetaRuntime) -> usize {
    if rt.engine_idle_ms == 0 {
        return 0;
    }
    let now = now_millis();
    let idle = rt.engine_idle_ms;
    let is_idle = |st: &AtomicU64| now.saturating_sub(st.load(Ordering::Relaxed)) >= idle;
    // One nested scope: no other path holds two of these maps at once (every
    // dispatch uses statement-scoped guards), so the sweeper cannot deadlock
    // against it.
    let subs = rt.subs.lock();
    let mut cache = rt.cache.lock();
    let mut views = rt.views.lock();
    let mut bases = rt.bases.lock();
    let mut defs = rt.defs.lock();
    // base → client names resolved onto it (lenses/aliases/forks and, per
    // `bases` semantics, the physical name itself).
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for (name, b) in bases.iter() {
        groups.entry(b.clone()).or_default().push(name.clone());
    }
    let candidates: Vec<String> = cache
        .iter()
        .filter(|(_b, (_s, st))| is_idle(st))
        .map(|(b, _)| b.clone())
        .collect();
    let mut gone = 0;
    for base in candidates {
        let mut names = groups.remove(&base).unwrap_or_default();
        if !names.contains(&base) {
            names.push(base.clone());
        }
        // The whole group must be idle: any busy provider entry (a lens being
        // traversed, a mounted physical view) pins the shared engine.
        if names
            .iter()
            .any(|n| views.get(n.as_str()).is_some_and(|(_p, st)| !is_idle(st)))
        {
            continue;
        }
        // Mounted sessions pin the tree even when nobody types anything.
        if subs.get(base.as_str()).is_some_and(|m| !m.is_empty()) {
            continue;
        }
        cache.remove(&base);
        for n in &names {
            views.remove(n.as_str());
            bases.remove(n.as_str());
            defs.remove(n.as_str());
        }
        gone += 1;
    }
    gone
}

/// Evict ONE base view's engine group — the physical entry plus every
/// derived name (lens/alias/fork) resolved onto it — with no idle check.
/// Used after a placement flip (`storage.relocate`): the route changed
/// NOW, so waiting for the sweeper's idle window would keep a warm engine
/// open against the retired source schema. Mirrors `evict_idle`'s removal
/// set exactly (cache + the name→provider/base/def maps); in-flight ops
/// hold their own `Arc` clones and finish safely on the old handle.
fn evict_group(rt: &MetaRuntime, base: &str) -> usize {
    let mut cache = rt.cache.lock();
    let mut views = rt.views.lock();
    let mut bases = rt.bases.lock();
    let mut defs = rt.defs.lock();
    let names: Vec<String> = bases
        .iter()
        .filter(|(_, b)| **b == *base)
        .map(|(n, _)| n.clone())
        .collect();
    let had = cache.remove(base).is_some() as usize;
    for n in names {
        views.remove(n.as_str());
        bases.remove(n.as_str());
        defs.remove(n.as_str());
    }
    had
}

/// Open (or reuse) the authoritative PHYSICAL engine for a base view name.
/// A HA standby opens its replicated copy strictly read-only (so a stray
/// write is refused at the SQLite layer, not merely discouraged); a primary
/// opens read-write. Under [`StoreKind::Pg`] the standby/readonly path never
/// fires (`serve()` refuses the combination), so `readonly` is passed through
/// as `false` — the same for [`StoreKind::Treedb`], which is refused against
/// `--role standby` at startup. Keyed by the on-disk tree name — derived display
/// views live in [`MetaRuntime::views`] and are resolved by [`view_provider`].
fn store_for(rt: &MetaRuntime, view: &str) -> io::Result<Arc<MetaStore>> {
    let mut m = rt.cache.lock();
    if let Some((e, stamp)) = m.get_mut(view) {
        stamp.store(now_millis(), Ordering::Relaxed);
        return Ok(e.clone());
    }
    let store = match &rt.store {
        StoreKind::Sqlite => {
            let readonly = rt.role() == Role::Standby;
            MetaStore::open_sqlite(&rt.base, view, readonly)
                .map_err(|e| io::Error::other(e.to_string()))?
        }
        StoreKind::Pg(uri) => MetaStore::open_pg(uri, view, false).map_err(|e| {
            // The URI carries the PG password and this error travels back to
            // the caller (and into the audit `detail` column), so report it
            // redacted — the account and host are what identify the home,
            // the secret never is.
            io::Error::other(format!(
                "pg open for view='{view}' uri='{}': {e}",
                crate::pg_store::redact_uri(uri)
            ))
        })?,
        #[cfg(feature = "treedb")]
        // Opening a treedb store resolves the view id and, for a writable
        // handle, creates the tree when it is missing — which `M_OPEN` must
        // never do (the banner promises no empty tree is ever auto-created).
        // So existence is confirmed against the engine's own list first; the
        // result is cached per view like every other backend, so this costs one
        // `ListViews` per cold view, not one per mount.
        StoreKind::Treedb(addrs) => {
            // The engine list is the only ledger: `find_tree_home` answers
            // existence and placement in the same per-instance sweep, so a cold
            // mount costs one `ListViews` per serving address, not one per op.
            let home = crate::treedb_store::find_tree_home(addrs, view)
                .map_err(io::Error::other)?
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!(
                            "no base tree '{view}' in the treedb instances ({}) — create it (`view create`)",
                            addrs.join(", ")
                        ),
                    )
                })?;
            MetaStore::open_treedb(&home, view, false).map_err(|e| {
                io::Error::other(format!("treedb open for view='{view}' at {home}: {e}"))
            })?
        }
    };
    let engine = Arc::new(store);
    m.insert(
        view.to_string(),
        (engine.clone(), Arc::new(AtomicU64::new(now_millis()))),
    );
    Ok(engine)
}

/// Scan the control plane once for PURE ALIAS definitions, returning
/// alias-name → real-view-name. Malformed and non-alias entries are ignored
/// here — derived/physical resolution goes through [`view_provider`], which
/// parses each definition it needs. Called on every M_OPEN: mounts are rare
/// and the definition set is small control-plane config, so a full read is
/// cheaper than maintaining an invalidation protocol for it. The scan hits
/// whichever system of record this node is bound to (local `meta/views` dir
/// under SQLite, `grovefs_control.view_defs` under PG) — never a path-specific
/// file the backend would ignore.
fn load_aliases(store: &dyn crate::mcp::ControlStore) -> io::Result<HashMap<String, String>> {
    store
        .load_alias_map()
        .map_err(|e| io::Error::other(format!("cannot read view definitions: {e}")))
}

/// Does `name` own a PHYSICAL tree on the backend this server actually serves
/// — asked WHERE THE TREES LIVE?
///
/// Under SQLite the answer is a `meta/<name>/<name>.db` file and the control
/// store sees it directly. Under `treedb://` it is a view inside the engine and
/// the control store (local files beside `--meta-dir`) cannot see it AT ALL, so
/// the engine's own listing is the only honest source — the same listing
/// [`store_for`] gates on, so the two can never disagree about what exists.
///
/// This exists as one function because its callers used to ask differently:
/// [`view_exists`] consulted the engine while the derived-view branch of
/// [`view_provider`] consulted local files, and a lens over a treedb base was
/// refused with "its base has no physical tree (local files)" even though the
/// base had been mounted and written seconds earlier (found 2026-11-22 by
/// `test_govtime_treedb.sh` — a suite that is not part of the CANON board, which
/// is exactly why it had never been replayed against this backend). Every site
/// that answers "does this name have a tree?" or "which names have trees?" goes
/// through here now, so the mount path, `view list`, `view create`'s duplicate
/// check and the governance gates cannot drift apart again.
///
/// The FORK branch of [`view_provider`] is deliberately NOT one of them: a fork
/// owns an independent tree, which under treedb would be an engine view created
/// by `view create` rather than a copy of the base — answering from the engine
/// there would serve a live tree under a name its caller believes it cloned.
fn physical_tree_exists(rt: &MetaRuntime, name: &str) -> Result<bool, String> {
    // `rt.control` is a `dyn` object, so its trait methods resolve without an
    // import; the concrete `FileControlStore` below needs the trait in scope.
    use crate::mcp::ControlStore;
    #[cfg(feature = "treedb")]
    if let StoreKind::Treedb(addrs) = &rt.store {
        // A duplicated name (Err) answers "exists" too — the caller is refusing
        // a create or reporting a listing, and either way the name IS taken.
        return crate::treedb_store::find_tree_home(addrs, name).map(|o| o.is_some());
    }
    // `--control-plane postgres://…` splits the two roles: definitions,
    // credentials and placement are PostgreSQL's, while the TREES stay this
    // host's `meta/<name>/<name>.db` files. The PG store's `has_physical` looks
    // for a schema, so it would report every local tree as missing — refusing a
    // mount on the very instance that owns it. Ask the file layout instead.
    if local_trees_behind_remote_registry(rt) {
        return crate::mcp::FileControlStore::new(&rt.base).has_physical(name);
    }
    rt.control.has_physical(name)
}

/// True when this process keeps its trees in the local `--meta-dir` layout while
/// its control store points somewhere else (the `--control-plane` split): every
/// "does this tree exist / which trees are here" question then belongs to the
/// files, not to the registry that holds the definitions.
fn local_trees_behind_remote_registry(rt: &MetaRuntime) -> bool {
    matches!(rt.store, StoreKind::Sqlite) && rt.control.backend() != "sqlite"
}

/// Does a FORK own a tree here? The same split rule as [`physical_tree_exists`]:
/// under `--control-plane` the definition is the registry's business and the
/// bytes are the local files'.
fn fork_tree_exists(rt: &MetaRuntime, name: &str) -> Result<bool, String> {
    use crate::mcp::ControlStore;
    if local_trees_behind_remote_registry(rt) {
        return crate::mcp::FileControlStore::new(&rt.base).has_fork_tree(name);
    }
    rt.control.has_fork_tree(name)
}

/// The same question in the plural: every name that currently owns a physical
/// tree on this backend. See [`physical_tree_exists`] for why the engine has to
/// be asked under `treedb://`.
fn physical_tree_list(rt: &MetaRuntime) -> Result<Vec<String>, String> {
    use crate::mcp::ControlStore;
    #[cfg(feature = "treedb")]
    if let StoreKind::Treedb(addrs) = &rt.store {
        return crate::treedb_store::list_views_all(addrs);
    }
    if local_trees_behind_remote_registry(rt) {
        return crate::mcp::FileControlStore::new(&rt.base).list_physical();
    }
    rt.control.list_physical()
}

/// Where a store spec's CONTROL plane actually is, with a managed registry
/// (`<base>/instances.conf`, which `--meta-store postgres://…` is adopted into)
/// resolved to its control instance's URI. `crate::control::shared` applies the
/// same expansion; this is the read-only form, and a spec that cannot be read
/// right now falls back to its own text rather than inventing an answer.
fn resolved_control_uri(spec: Option<&str>) -> Option<String> {
    let raw = spec?;
    Some(
        crate::pg_store::expand_store_spec(raw)
            .map(|book| book.control().uri.clone())
            .unwrap_or_else(|_| raw.to_string()),
    )
}

/// Does `view` already exist here — as a governed definition (derived / fork /
/// alias) or as a physical tree — WITHOUT creating anything? This is the probe
/// `M_OPEN` gates with, and it must stay non-creating: calling
/// [`view_provider`] first would already have materialized
/// `meta/<view>/<view>.db` (or a PG schema) via [`store_for`].
///
/// Backend-agnostic by construction: the definition question goes to the control
/// store that follows the metadata backend (a `meta/views/*.layout` file / a
/// `meta/<name>/<name>.db` tree directory under SQLite, a `grovefs_control`
/// definition row / `information_schema.schemata` row under PG), and the tree
/// question goes to [`physical_tree_exists`].
fn view_exists(rt: &MetaRuntime, view: &str) -> io::Result<bool> {
    if !crate::layout::valid_view_name(view) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("bad view name '{view}'"),
        ));
    }
    let control = &*rt.control;
    if control.has_def(view).map_err(io::Error::other)? {
        return Ok(true);
    }
    physical_tree_exists(rt, view).map_err(io::Error::other)
}

/// The ONE rule for "which name does the placement table key this definition
/// under", stated here because three callers need the same answer and a fork in
/// the spellings is a routing bug waiting to be written:
///
/// * [`shard_routing_key`] — what `M_OPEN` looks a row up by;
/// * [`shard_base_fold`] — what `store.info` counts trees by, in bulk;
/// * [`view_provider`] — which opens the engine the name resolves to.
///
/// A definition that renders or seeds ANOTHER tree folds to that tree: a DERIVED
/// (lens) view has no storage of its own at all, and a FORK, whose own metadata
/// tree is seeded from the base and whose content bytes are shared with it
/// through the cross-view ledger, must live where its base lives — routing a
/// fork by its own name would let a move of the base strand the fork's tree on
/// the instance the base left. An ALIAS resolves to its base before the table is
/// consulted and so folds to nothing here; a malformed or absent definition is
/// not a routing key either — the caller keeps the name it was given.
fn def_routing_base(def: Option<&ViewDef>) -> Option<&str> {
    match def? {
        ViewDef::Derived(b, _) | ViewDef::Fork(b) => Some(b.as_str()),
        ViewDef::Alias(_) => None,
    }
}

/// The name the shard placement table is keyed by for a client-visible `view`.
///
/// ADR-0006 §2: the sharding key is the PHYSICAL BASE view name — the storage
/// identity — after alias resolution and after lens/fork expansion, because one
/// tree may be rendered under several names and every one of them must route to
/// the instance holding that tree. A derived definition's base is physical by
/// construction (`view_provider` refuses a lens over a lens, and `def.put`
/// refuses it too), so one definition hop is the whole fold. A malformed or
/// unreadable definition routes as its own name; the name-shape and
/// explicit-creation gates refuse it before the table is touched, and nothing
/// those gates refuse writes a row any more — the claim is made only once every
/// refusal gate has passed ([`super::shard::Shard::place_if_absent`], called
/// from [`meta_open`] below the gates and above `view_provider`).
fn shard_routing_key(rt: &MetaRuntime, view: &str) -> io::Result<String> {
    let def = rt.control.get_def(view).map_err(io::Error::other)?;
    Ok(def_routing_base(def.as_ref())
        .unwrap_or(view)
        .to_string())
}

/// Resolve the provider a client-visible `view` name is served from. Two
/// shapes:
/// - **physical view** (no definition for `view` in the control store): the
///   authoritative store itself, exactly as before — one db, one tree.
/// - **derived view** (a definition is present): `LayoutRules::parse_def`
///   yields `(base, rules)`; the provider is a server-side [`LayoutMeta`] lens
///   over the base tree's store. One copy of bytes and metadata, a different
///   presentation per view name — clients mount `--view <name>` with no local
///   rules file, and the SAME derived name from any machine shows the SAME
///   shape (the lens is one shared server-side instance, so virtual inodes and
///   display paths are consistent across its subscribers).
///
/// Deliberate limits (documented honestly): no nesting — a derived view's
/// `base` must name a physical tree, and a derived name cannot shadow a
/// physical db (checked at define time and here). Derived views are display
/// customization, NOT a security boundary; hard isolation stays view + API-key/token.
/// They are, however, READ-ONLY by contract: the M_OPEN ack flags them so the
/// client mounts kernel read-only, and the per-op gate above refuses every
/// write-intent op for a derived name — mutations belong to the original
/// (physical) view, so a virtual shape can never be half-edited through.
fn view_provider(rt: &MetaRuntime, view: &str) -> io::Result<Arc<dyn MetaProvider>> {
    let control = &*rt.control;
    // Bind the cached clone FIRST: an `if let Some(p) = rt.views.lock()...`
    // would keep the guard alive through the whole block (temporary lifetime
    // rules), and the eviction path below locks `views` again — a non-reentrant
    // mutex would self-deadlock the connection.
    let cached = rt.views.lock().get(view).map(|(p, stamp)| {
        stamp.store(now_millis(), Ordering::Relaxed);
        p.clone()
    });
    if let Some(p) = cached {
        // Hot reload: a cached DERIVED entry is only served while its
        // definition is unchanged in the control store (a file `size:mtime`, a
        // PG row `xmin`; a cheap probe per op is
        // negligible next to a FUSE round trip). An edited definition evicts the
        // lens and every live
        // mount of the name converges on the next op — bounded by the client's
        // attr/dentry TTL (≤2s), no remount needed. A *removed* definition
        // intentionally does NOT yank the shape out from under established
        // mounts: they keep the lens they opened with (names only change meaning
        // at M_OPEN for deletes). Physical entries (no `defs` row) are never
        // re-checked — a definition appearing out-of-band for an already-
        // resolved physical name would ambiguously shadow its db, so it is
        // deliberately ignored.
        let stale = rt
            .defs
            .lock()
            .get(view)
            .is_some_and(|seen| control.defs_changed(view, seen));
        if !stale {
            return Ok(p);
        }
        rt.views.lock().remove(view);
        rt.defs.lock().remove(view);
    }
    if !crate::layout::valid_view_name(view) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad view name"));
    }
    let def_text = control.get_def_raw(view).map_err(io::Error::other)?;
    let def = def_text
        .as_deref()
        .map(LayoutRules::parse_def)
        .transpose()
        .map_err(io::Error::other)?;
    let (provider, base): (Arc<dyn MetaProvider>, String) = match def {
        Some(ViewDef::Fork(_)) => {
            // A FORK owns an independent metadata tree (a local `<name>.db`
            // under SQLite, a `grovefs_v_<hex>` schema under PG — both seed it in
            // one transaction). The
            // definition only records which physical view seeded it. It is
            // resolved like a physical store (same cache, same subscriptions) but
            // deliberately NOT recorded in `defs`: `is_derived` stays false, so
            // structure writes are admitted while the client-side ack flag
            // (below) keeps content writes out. Routing is the exception to the
            // "serves like a physical view" sentence: the placement table keys a
            // fork by its BASE (`def_routing_base`), because the fork's content
            // refs resolve through the base's store and a fork served away from
            // its base would be a tree whose bytes live on another instance.
            // (That is the meta-server ring's table. A PostgreSQL fork's TREE
            // may sit on another instance — `view fork --pg-instance` — while
            // its ledger holds stay booked with the base.)
            if !physical_tree_exists(rt, view).map_err(io::Error::other)? {
                return Err(io::Error::other(format!(
                    "fork view '{view}' has no tree in {} — removed out-of-band?",
                    control.describe()
                )));
            }
            let store = store_for(rt, view)?;
            (
                Arc::clone(&store) as Arc<dyn MetaProvider>,
                view.to_string(),
            )
        }
        Some(ViewDef::Alias(_)) => {
            return Err(io::Error::other(
                "alias definitions are resolved before view_provider and cannot be served as a tree",
            ));
        }
        Some(ViewDef::Derived(b, rules)) => {
            if b == view {
                return Err(io::Error::other("view definition base equals its own name"));
            }
            // The base must be a physical tree: no lens over a lens, which would
            // also make eviction/subscription resolution ambiguous.
            if control.has_def(&b).map_err(io::Error::other)? {
                return Err(io::Error::other(
                    "derived view cannot build on another derived view",
                ));
            }
            // Never create the base as a side effect of mounting the lens: a
            // published definition whose base was never created is a
            // provisioning mistake, and `store_for` below would otherwise leave
            // an empty `meta/<base>/<base>.db` (or PG schema) behind.
            if !physical_tree_exists(rt, &b).map_err(io::Error::other)? {
                return Err(io::Error::other(format!(
                    "derived view '{view}': its base '{b}' has no physical tree in {} — create the base first (`grovefs view create --view {b}`), then mount `{view}` again",
                    control.describe()
                )));
            }
            if physical_tree_exists(rt, view).map_err(io::Error::other)? {
                // a physical tree named `view` exists — the name would be ambiguous
                return Err(io::Error::other("view name shadows a physical db"));
            }
            let store = store_for(rt, &b)?;
            // Record the exact content stamp the lens was built from AFTER
            // parsing, so a concurrent edit shows up as stale on the next check
            // (eventually convergent, never serves a shape newer than its
            // recorded stamp).
            if let Some(stamp) = control.stamp(view) {
                rt.defs.lock().insert(view.to_string(), stamp);
            }
            (Arc::new(LayoutMeta::new(store, rules)), b)
        }
        None => {
            let store = store_for(rt, view)?;
            (
                Arc::clone(&store) as Arc<dyn MetaProvider>,
                view.to_string(),
            )
        }
    };
    rt.bases.lock().insert(view.to_string(), base);
    rt.views.lock().insert(
        view.to_string(),
        (provider.clone(), Arc::new(AtomicU64::new(now_millis()))),
    );
    Ok(provider)
}

/// Does `view` carry a `fork <base>` definition? Read per `M_OPEN` from the
/// control store (mounts are rare and the definition set is small
/// control-plane config). A fork's own metadata tree is writable, but its
/// CONTENT is not — the bytes are shared with the base view through the
/// cross-view ledger, so uploading belongs to a base view. The server cannot
/// gate bytes (they bypass the meta plane), so it tells the client via ack byte
/// [2] and the FUSE layer refuses `write` / truncate with EROFS. Honest
/// boundary: a raw protocol client that skips the FUSE layer can still write to
/// the data plane. (PG has no fork backend, so no fork definition can exist
/// there and this always resolves false.)
fn is_fork_def(store: &dyn crate::mcp::ControlStore, view: &str) -> io::Result<bool> {
    Ok(matches!(
        store.get_def(view).map_err(io::Error::other)?,
        Some(ViewDef::Fork(_))
    ))
}

// --- server-side invalidation event bus ------------------------------------

/// A pending kernel-cache invalidation the server pushes to a view's other
/// mounts after a successful mutating op, so peers converge without waiting a
/// TTL and without `--no-cache`.
#[derive(Clone)]
enum Event {
    /// Drop the cached dentry `(parent, name)` so the next lookup re-fetches
    /// (covers create / unlink / rename / symlink / link).
    Entry { parent: i64, name: String },
    /// Drop cached attrs + page cache for `ino` (content or attr changed; this
    /// is what makes a peer's `write` -> `touch_mtime` visible immediately).
    Inode { ino: i64 },
}

/// Where a subscriber's event frames go.
///
/// Two planes, two answers, one registry: `broadcast` runs on op threads and on the
/// replicator, and it must not care whether the subscriber's socket is owned by a
/// dedicated thread (which may block on it) or by an epoll loop (which must never be
/// driven from here).
enum SubSink {
    /// Thread plane: write the socket directly, under the 2s bound below.
    Tcp(TcpStream),
    /// Epoll plane: append to the connection's frame queue; its loop owns the socket.
    #[cfg(all(feature = "native", target_os = "linux"))]
    Fd(super::epoll::Handle),
}

impl SubSink {
    /// Push one event. An error means this subscriber is done, and `broadcast` prunes it.
    fn send_event(&mut self, ev: &Event) -> io::Result<()> {
        match self {
            SubSink::Tcp(s) => send_event(s, ev),
            #[cfg(all(feature = "native", target_os = "linux"))]
            SubSink::Fd(h) => {
                let mut f = h.sink();
                send_event(&mut f, ev)?;
                // A `false` from the queue push (connection gone, or its write queue blew
                // past its bound) already retired it inside the loop; report the failure so
                // the registry entry goes with it.
                f.finish()
            }
        }
    }
}

/// Per-view set of event sinks (write halves), keyed by a connection id
/// so each subscriber can unregister exactly its own handle when its connection ends —
/// at EOF on the thread plane, when its fd is retired on the epoll plane ([`subs_remove`]).
/// Each sink is a per-subscriber `Arc<Mutex<SubSink>>` shared across every
/// bucket it registered under (its own view + physical base), so concurrent
/// broadcasts serialize only against the SAME socket (preserving frame
/// atomicity), never against the whole registry.
type Subscribers = Arc<Mutex<HashMap<String, HashMap<u64, Arc<Mutex<SubSink>>>>>>;

/// Drop one subscriber's sink from every bucket it registered under. The mirror of the
/// removal `serve_subscriber` used to run after its blocking read returned EOF.
pub(super) fn subs_remove(rt: &MetaRuntime, id: u64, buckets: &[String]) {
    let mut reg = rt.subs.lock();
    for b in buckets {
        if let Some(map) = reg.get_mut(b) {
            map.remove(&id);
        }
    }
}

/// Monotonic id handed to each subscriber connection.
static NEXT_SUB: AtomicU64 = AtomicU64::new(1);

/// Upper bound on how long a push to one subscriber may block the broadcasting
/// op thread. A client that stops draining its subscribe socket is dropped
/// (pruned) after this rather than stalling event delivery — it then converges
/// via its attribute TTL. Bounded so a single laggy peer can't wedge a writer.
const BROADCAST_SEND_TIMEOUT: Duration = Duration::from_secs(2);

/// Push `events` to every subscriber of `view`.
///
/// The registry lock is held ONLY to snapshot the current sinks (cheap map
/// clone of `Arc` handles); the actual socket writes happen outside it, each
/// under that subscriber's own mutex. So a slow or wedged subscriber can no
/// longer block broadcasts to other views, new subscribe/unsubscribe, or the
/// whole event bus — the failure mode the previous single global lock-across-
/// send created. Dead/timed-out sinks are pruned opportunistically.
fn broadcast(subs: &Subscribers, view: &str, events: &[Event]) {
    if events.is_empty() {
        return;
    }
    let sinks: Vec<(u64, Arc<Mutex<SubSink>>)> = {
        let reg = subs.lock();
        match reg.get(view) {
            Some(map) => map.iter().map(|(id, s)| (*id, Arc::clone(s))).collect(),
            None => return,
        }
    };
    let mut dead: Vec<u64> = Vec::new();
    for (id, sink) in sinks {
        let mut s = sink.lock();
        for ev in events {
            if s.send_event(ev).is_err() {
                // A sink that can't be drained (write-timeout on a subscriber
                // that stopped reading, or a dropped socket) is pruned; count it
                // so a slow/leaky subscriber shows up as a growing signal.
                stats::count(stats::Counter::BroadcastTimeout, 1);
                dead.push(id);
                break;
            }
        }
    }
    if !dead.is_empty() {
        let mut reg = subs.lock();
        if let Some(map) = reg.get_mut(view) {
            for id in dead {
                map.remove(&id);
            }
        }
    }
}

/// Enrich source-coordinate entry events into display-coordinate events for
/// every derived view that uses `phys` as its base. A derived subscriber
/// registers under BOTH its own name and the base, so the existing broadcast
/// to `phys` hits it; however the event's `(parent, name)` is a SOURCE
/// coordinate. For a relocated entry rendered under a SYNTHESIZED dir the
/// source coordinate addresses no dentry, leaving a ≤2s stale window. This
/// helper calls `display_targets` on each derived lens and pushes the extra
/// display-coordinate events (Entry + Inode) into the derived bucket.
fn broadcast_derived_display(rt: &MetaRuntime, phys: &str, events: &[Event]) {
    let derived: Vec<String> = rt
        .bases
        .lock()
        .iter()
        .filter(|(_, b)| b.as_str() == phys)
        .map(|(n, _)| n.clone())
        .filter(|n| n.as_str() != phys)
        .collect();
    for dname in derived {
        // Only enrich if this bucket has actual subscribers.
        let has_subs = rt.subs.lock().get(&dname).is_some_and(|m| !m.is_empty());
        if !has_subs {
            continue;
        }
        let prov = rt.views.lock().get(&dname).map(|(p, _)| p.clone());
        let Some(prov) = prov else { continue };
        let mut extra: Vec<Event> = Vec::new();
        for ev in events {
            if let Event::Entry { parent, name } = ev {
                for (p, dn) in prov.display_targets(*parent, name) {
                    extra.push(Event::Entry {
                        parent: p,
                        name: dn,
                    });
                    // Flush the display parent's cached listing (synthesized
                    // dirs have fixed mtime → pages never self-invalidate).
                    extra.push(Event::Inode { ino: p });
                    prov.flush_listing(p);
                }
                // This very server renders the lens for its derived
                // subscribers, materializing each shaped listing (see
                // `LayoutMeta::listing`). The mutation reached the kernel
                // caches above, but nothing told the provider it renders with,
                // so without this the subscriber's next READDIR would be served
                // the pre-event rows straight out of the lens's own cache.
                prov.flush_listing(*parent);
            }
        }
        broadcast(&rt.subs, &dname, &extra);
    }
}

fn send_event<W: Write>(s: &mut W, ev: &Event) -> io::Result<()> {
    match ev {
        Event::Entry { parent, name } => {
            let mut d = Vec::new();
            proto::put_key(&mut d, name);
            proto::send_response(s, EV_ENTRY, *parent as u64, &d)
        }
        Event::Inode { ino } => proto::send_response(s, EV_INODE, *ino as u64, &[]),
    }
}

/// Serialize an event batch for the primary->standby `M_FORWARD` relay. Wire
/// shape mirrors [`send_event`]: a u32 count then, per event, a kind byte and
/// its payload (Entry: parent + name; Inode: ino).
fn put_events(buf: &mut Vec<u8>, events: &[Event]) {
    proto::put_u32(buf, events.len() as u32);
    for ev in events {
        match ev {
            Event::Entry { parent, name } => {
                buf.push(0);
                put_i64(buf, *parent);
                proto::put_key(buf, name);
            }
            Event::Inode { ino } => {
                buf.push(1);
                put_i64(buf, *ino);
            }
        }
    }
}

/// Inverse of [`put_events`]; cursor `i` starts just past the view key.
fn events_from(body: &[u8], i: &mut usize) -> io::Result<Vec<Event>> {
    let count = proto::read_u32(body, i)? as usize;
    let mut out = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        match get_u8(body, i)? {
            0 => {
                let parent = get_i64(body, i)?;
                let name = proto::get_key(body, i)?;
                out.push(Event::Entry { parent, name });
            }
            _ => {
                let ino = get_i64(body, i)?;
                out.push(Event::Inode { ino });
            }
        }
    }
    Ok(out)
}

/// Events to emit when an existing inode's *content or attributes* changed
/// (write / truncate / chmod / chown / utimes / touch).
///
/// We push BOTH an inode and an entry invalidation:
/// - `Event::Inode` -> `inval_inode(ino,0,-1)` drops the peer's cached pages and
///   marks its attrs stale.
/// - `Event::Entry` -> `inval_entry(parent,name)` drops the peer's dentry so the
///   next access re-runs `lookup`, which rebuilds the attr with the *live* size
///   (read from the data backend). Without the entry drop, some kernels keep
///   serving a read truncated to the OLD cached size after an overwrite grew the
///   file, so a peer sees a short prefix of the new content instead of all of it.
///
/// The parent/name are resolved server-side from the authoritative engine, so
/// the writer's `touch_mtime(ino)` call site needs no extra context.
fn inode_change_events(engine: &dyn MetaProvider, ino: i64) -> Vec<Event> {
    let mut evs = vec![Event::Inode { ino }];
    if let Some(n) = engine.getattr(ino) {
        if !n.name.is_empty() {
            evs.push(Event::Entry {
                parent: n.parent_id,
                name: n.name,
            });
        }
    }
    evs
}

/// Serve a subscriber connection: register its write half under every bucket
/// name (`view` itself plus, for derived views, its physical base), ack, then
/// block on reads until the client disconnects and unregister from all of
/// them. Other threads deliver events to the registered handle via [`broadcast`].
fn serve_subscriber(
    mut reader: BufReader<TcpStream>,
    mut writer: TcpStream,
    buckets: &[String],
    subs: &Subscribers,
) -> io::Result<()> {
    let id = NEXT_SUB.fetch_add(1, Ordering::Relaxed);
    let handle = writer.try_clone()?;
    // Bound the push so a subscriber that stops draining can't wedge the
    // broadcasting thread (see BROADCAST_SEND_TIMEOUT); a past-timeout send
    // errors and the sink is pruned by broadcast().
    handle.set_write_timeout(Some(BROADCAST_SEND_TIMEOUT))?;
    // One shared per-subscriber sink across every bucket it registers under, so
    // concurrent broadcasts to THIS socket serialize (frame atomicity) while
    // other views' delivery stays independent of the global registry lock.
    let sink = Arc::new(Mutex::new(SubSink::Tcp(handle)));
    for b in buckets {
        subs.lock()
            .entry(b.clone())
            .or_default()
            .insert(id, Arc::clone(&sink));
    }
    proto::send_response(&mut writer, 0, 0, &[])?; // subscribe ack
                                                   // The client sends no further requests here; drain until it hangs up.
    let result = loop {
        match proto::recv_request(&mut reader) {
            Ok(_) => continue,
            Err(e) => {
                break if e.kind() == io::ErrorKind::UnexpectedEof {
                    Ok(())
                } else {
                    Err(e)
                };
            }
        }
    };
    for b in buckets {
        if let Some(map) = subs.lock().get_mut(b) {
            map.remove(&id);
        }
    }
    result
}

/// What one established mount session carries between requests.
///
/// Under the thread-per-connection plane these were plain locals of
/// `handle_meta_conn`'s work loop; under the epoll plane a connection is served by
/// whichever worker picks up its next frame, so the same three facts have to live on
/// the connection instead of on a stack. Nothing here is secret beyond what the
/// handshake already evaluated: it is the resolved view, the credential the caller
/// authenticated as (when the server demands keys at all) and the two live-credential
/// verdicts that `KEY_RECHECK` refreshes.
struct MetaSession {
    view: String,
    authed: Option<crate::apikeys::AuthedKey>,
    /// Re-read from the store on the recheck tick, so `apikey set-ro` hot-swaps this
    /// mount's write verdict without a reconnect.
    key_ro: bool,
    next_key_check: Instant,
}

/// Run the `M_OPEN` handshake and write its ack (or the refusal) to `w`.
///
/// `Some(session)` means the caller was admitted and the ack is out; `None` means a
/// refusal was answered and the connection is done — the same verdict the single
/// threaded handler expressed with `return Ok(())`. Every gate, in this order, is the
/// one this handshake has always had: cluster token, per-caller credential, alias, view
/// binding, explicit creation, resolution.
fn meta_open<W: Write>(
    w: &mut W,
    rt: &MetaRuntime,
    body: &[u8],
) -> io::Result<Option<MetaSession>> {
    let mut i = 0usize;
    let mut view = proto::get_key(body, &mut i).unwrap_or_default();
    let presented = proto::get_key(body, &mut i).unwrap_or_default();
    // Optional presenting uid appended by the client handshake (older clients
    // omit it -> uid 0, recorded as such in the call audit).
    let uid = proto::read_u32(body, &mut i).unwrap_or(0);
    // Optional api key appended by newer clients (an old client omits it, so it
    // only fails when this server actually demands one).
    let api_key = proto::get_key(body, &mut i).unwrap_or_default();
    // The name the client mounted, kept alongside the post-alias real name so a
    // view-bound key can be checked against either (bind to the tree or to its
    // public alias).
    let presented_name = view.clone();
    // Enforce the shared secret when one is configured; an empty server token
    // means no auth at all (trusted LAN).
    if !rt.token.is_empty() && presented != rt.token {
        proto::send_response(w, E_AUTH, 0, b"meta-server rejected the access token")?;
        return Ok(None);
    }
    // Per-caller credential gate (`--require-api-key`), checked right after the
    // cluster token and BEFORE any view/alias resolution: it decides WHO may
    // connect, never WHICH view. A refusal carries its cause in the payload so
    // the client prints the reason (missing key / wrong secret / revoked /
    // wrong scope) instead of a bare E_AUTH.
    let mut authed: Option<crate::apikeys::AuthedKey> = None;
    if let Some(store) = &rt.keys {
        match store.authenticate_mount(&api_key) {
            Ok(a) => {
                let _ = store.log_call(
                    Some(&a),
                    "meta",
                    "M_OPEN",
                    true,
                    &format!("view='{}' uid={}", view, uid),
                );
                authed = Some(a);
            }
            Err(e) => {
                let _ = store.log_call(
                    None,
                    "meta",
                    "M_OPEN",
                    false,
                    &format!("view='{view}': {e}"),
                );
                proto::send_response(w, E_AUTH, 0, e.as_bytes())?;
                return Ok(None);
            }
        }
    }
    // Name-shape gate: a view name is ONE safe path element (and, under a PG
    // backend, the seed of a schema identifier), so a name that can never name a
    // tree is refused here — before the control-plane reads below, not after one
    // of them has answered with a database's own error text. Found by the bare
    // socket probe that sends `''`, `'  '` and `'../evil'` as mount names: those
    // used to reach the placement table and the tree-opening path, and the caller
    // got a reply about Postgres instead of about its name. Same rule and same
    // sentence as every governance verb (`layout::valid_view_name` /
    // `view_name_error`), so the CLI and the wire cannot disagree about what a
    // legal name is. `E_DB`, like the existence gate: this is a statement about
    // the name, not about the caller's credentials.
    if !crate::layout::valid_view_name(&view) {
        let why = crate::layout::view_name_error(&view);
        eprintln!("meta: M_OPEN view='{view}' refused: {why}");
        if let Some(store) = &rt.keys {
            let _ = store.log_call(
                authed.as_ref(),
                "meta",
                "M_OPEN",
                false,
                &format!("view='{view}': {why}"),
            );
        }
        proto::send_response(w, E_DB, 0, why.as_bytes())?;
        return Ok(None);
    }
    // PURE ALIAS resolution (name governance): an `alias <real>` definition
    // in meta/views/ makes the alias the public mount surface for a physical
    // view. The swap happens BEFORE the view-binding check and every downstream
    // engine/bucket decision, so the alias simply IS the real view — a key bound
    // to the real name keeps working through it, and the full
    // tree stays writable (no rules, so no read-only flag). Conversely, once
    // a real name is governed by ANY alias, mounting it directly is refused:
    // the mapping is the entry point — which is the whole point, letting an
    // operator rotate public names freely while the storage identity stays
    // unexposed. Rescanned per M_OPEN (a small control-plane read; mount
    // establishment is rare); established connections are untouched — deleting
    // an alias reopens the real name only for new mounts.
    let aliases = load_aliases(&*rt.control)?;
    if let Some(real) = aliases.get(&view) {
        view = real.clone();
    } else if aliases.values().any(|r| r == &view) {
        proto::send_response(
            w,
            E_AUTH,
            0,
            format!(
                "view '{view}' is governed by an alias — mount the alias name instead (`grovefs view list` shows it)"
            )
            .as_bytes(),
        )?;
        return Ok(None);
    }
    // View binding (`apikey create --view NAME`): a bound key may only open the
    // physical view it names — or an alias that resolves to it, and equally the
    // alias name itself, so an operator can bind to whichever name is the mount
    // surface. Checked AFTER alias resolution so it holds against the real tree
    // (grants written for the physical name keep working through a rotated
    // alias). An unbound key (`view: None`, a system-level credential) admits any
    // view and skips this entirely. Refusal is E_AUTH (it is an access-decision
    // failure, not a data error).
    if let Some(a) = &authed {
        if let Some(bound) = &a.view {
            if bound != &view && bound != &presented_name {
                if let Some(store) = &rt.keys {
                    let _ = store.log_call(
                        authed.as_ref(),
                        "meta",
                        "M_OPEN",
                        false,
                        &format!("view='{view}': key bound to view '{bound}'"),
                    );
                }
                proto::send_response(
                    w,
                    E_AUTH,
                    0,
                    format!(
                        "permission denied: this api key is bound to view '{bound}', not '{view}'"
                    )
                    .as_bytes(),
                )?;
                return Ok(None);
            }
        }
    }
    // Shard routing gate: under `--shard-ring`, the placement table decides
    // WHICH meta-server process serves this view. It runs before the
    // explicit-creation probe on purpose — with a shared control plane a view
    // DEFINITION is visible from every instance, so `view_exists` is true here
    // even when the tree is not, and the non-home answer must be a redirect
    // (`E_SHARD`, carrying the home address) rather than the empty tree this
    // process would otherwise hand out.
    //
    // What it routes is the PHYSICAL BASE name, not the name the client typed
    // (ADR-0006 §2, §5.6 — the sharding key is the storage identity): a lens or
    // a fork is a presentation over one base tree, so it lives where that tree
    // lives. Routing the visible name would pin a second row beside the base's,
    // and the two could name different instances — after which the derived view
    // mounts nowhere and no governance verb removes the row (`def.remove` and
    // `view rm_base` both key off the base). Aliases were folded above, so the
    // only shapes left are a physical name (routes as itself) or a derived one
    // (routes as its base).
    //
    // And this gate READS. A refused `M_OPEN` — malformed name, unknown name, a
    // base that was never created, an anonymous socket probe — must leave no row
    // behind; the row used to be written HERE by the bootstrap pin, which made
    // one garbage `M_OPEN` enough to mis-route a name forever and to grow the
    // shared table without bound. The claim is made below, once every refusal
    // gate has passed, by [`super::shard::Shard::place_if_absent`].
    // Computed even when sharding is off: a non-sharded deployment costs one
    // definition read here (the same read `view_exists` and `view_provider` are
    // about to make), and the value is what the placement row must be keyed by
    // further down. Aliases are already folded above, so the only shapes here
    // are a physical name (its own key) or a derived one (keyed by its base).
    let shard_key = shard_routing_key(rt, &view)?;
    if let Some(sh) = &rt.shard {
        match sh.peek(&shard_key) {
            Ok(super::shard::Home::Mine) => {}
            Ok(super::shard::Home::Other(node)) => {
                crate::stats::count(crate::stats::Counter::ShardRedirect, 1);
                if let Some(store) = &rt.keys {
                    let _ = store.log_call(
                        authed.as_ref(),
                        "meta",
                        "M_OPEN",
                        true,
                        &format!("view='{view}': redirected to meta-server '{}'", node.name),
                    );
                }
                proto::send_response(w, E_SHARD, 0, node.addr.as_bytes())?;
                return Ok(None);
            }
            Err(e) => {
                crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
                eprintln!("meta: M_OPEN view='{view}' shard placement refused: {e}");
                if let Some(store) = &rt.keys {
                    let _ = store.log_call(
                        authed.as_ref(),
                        "meta",
                        "M_OPEN",
                        false,
                        &format!("view='{view}': {e}"),
                    );
                }
                proto::send_response(w, E_DB, 0, e.as_bytes())?;
                return Ok(None);
            }
        }
    }
    // Explicit-creation gate: refuse a name that does not ALREADY exist. This
    // must run BEFORE `view_provider`, because that call is what materializes
    // the tree: by the time it fails (or succeeds with an empty tree),
    // `meta/<view>/<view>.db` (or a PG schema) is already on disk — the one side
    // effect this gate exists to prevent. The probe is non-creating and
    // backend-agnostic (`has_def` / `has_physical` on the control store).
    //
    // Placement after the binding check is deliberate: an out-of-scope key is
    // still reported as an access decision first (`E_AUTH`, with the reason),
    // and only a caller entitled to this view learns whether it exists. The
    // refusal is `E_DB` (a data-plane fact, not a credential one) WITH a
    // readable payload, which the client prints instead of a bare EIO; it is
    // also recorded in the API-key audit log when a key store is configured.
    let why = match view_exists(rt, &view) {
        Ok(true) => String::new(),
        Ok(false) => {
            // Fill the placeholders with the concrete store root and the real
            // view name, so a remote operator gets a command they can paste on
            // the meta-server host rather than `--meta-dir <meta-dir> --view
            // <name>` (which they must mentally expand) (§6-5).
            let root = rt.base.display();
            let hint = match &rt.store {
                // Under treedb the CONTROL store is local SQLite, so naming it
                // in the hint would tell the operator to create a db file this
                // server never reads: a treedb base tree is made through the
                // server's own governance port.
                #[cfg(feature = "treedb")]
                StoreKind::Treedb(addrs) => format!(
                    "a treedb base view is a tree inside the engine(s) at {}: create it against this meta-server (`grovefs view --control-server <host:port> --api-key <admin-key> create --view {view}`)",
                    addrs.join(", ")
                ),
                _ if matches!(rt.store, StoreKind::Pg(_)) => format!(
                    "a PG base view is a schema: create it first with `grovefs view --meta-store postgres://… --meta-dir {root} create --view {view}`, or restore the schema from a dump"
                ),
                _ => format!(
                    "create it first: `grovefs view --meta-dir {root} create --view {view}` (or seed a tree with `grovefs view import`)"
                ),
            };
            // `view` is the POST-ALIAS real name; name the alias the caller
            // actually mounted too, so "pub does not exist" never reads as
            // if the alias itself were unknown.
            // The store that was actually asked about: the TREES, not the
            // registry — `--control-plane` can put the two in different places
            // — and not the one holding the credentials.
            let backend = rt.store.backend_name();
            let where_ = if presented_name != view {
                format!("{backend}; mounted as alias '{presented_name}' -> '{view}'")
            } else {
                backend.to_string()
            };
            format!(
                "view '{view}' does not exist on this meta-server ({where_}): no tree and no definition — views are created explicitly, so unknown names are refused instead of becoming an empty tree; {hint}"
            )
        }
        Err(e) => format!("view '{view}': cannot verify existence: {e}"),
    };
    if !why.is_empty() {
        eprintln!("meta: M_OPEN view='{view}' refused: {why}");
        if let Some(store) = &rt.keys {
            let _ = store.log_call(
                authed.as_ref(),
                "meta",
                "M_OPEN",
                false,
                &format!("view='{view}': {why}"),
            );
        }
        proto::send_response(w, E_DB, 0, why.as_bytes())?;
        return Ok(None);
    }
    // Bootstrap the placement row for a view this instance is ABOUT to serve.
    // Two constraints fix the position, and they pull in opposite directions:
    //
    //   * it must come AFTER every refusal gate, so a mount that is not going to
    //     happen never writes (the row is what an anonymous probe used to grow
    //     for free, and once written it mis-routes the name forever);
    //   * it must come BEFORE `view_provider`, which is what materializes the
    //     tree. A peer resolving the same unplaced name concurrently would
    //     otherwise build a second copy behind one name — for a SQLite tree, two
    //     divergent histories under the same mount. So the row is the claim on
    //     the name, exactly as the old pre-gate `route()` pin intended; what
    //     changed is that only a mount which got this far may make it.
    //
    // For a derived name the claim is keyed by the BASE (ADR-0006 §2), which is
    // why it checks the base's own existence first: a lens published over a base
    // that was never created must not place a row for a view that has no storage
    // anywhere — `view_provider` is going to refuse that mount one step below.
    //
    // Best-effort: a control plane that cannot answer this one INSERT costs the
    // bootstrap row, not the mount (the tree is real and this process serves it),
    // and the next successful `M_OPEN` writes it. Loudly counted and logged,
    // because the row is what makes a later `view move` and a peer's routing
    // decision true.
    if let Some(sh) = &rt.shard {
        let base_exists = shard_key == view || view_exists(rt, &shard_key).unwrap_or(false);
        if base_exists {
            if let Err(e) = sh.place_if_absent(&shard_key) {
                crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
                eprintln!("meta: M_OPEN view='{shard_key}' placement not recorded: {e}");
            }
            // The other half of the same statement about this name: a row that
            // already points HERE but was stamped by an older binary with a
            // registry PATH. The gate above accepted it because the databases
            // behind that path are this instance's; saying so in the current
            // shape is what stops the next `--meta-dir` change from refusing it
            // (ADR-0008). Written only here, only once per view, and never for
            // a row that names a peer.
            if let Err(e) = sh.fold_stale_stamp(&shard_key) {
                crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
                eprintln!("meta: M_OPEN view='{shard_key}' backend stamp not folded: {e}");
            }
        }
    }
    // Validate the view resolves (physical db or a parseable derived-view
    // definition) before acking. We deliberately do NOT hold this provider for
    // the whole connection: under HA a fresh replicated snapshot evicts the
    // cached engine, so live connections must re-resolve it per op to observe
    // the swap (see the loop below). We only keep the paging capability it
    // reports (a stable property of the store kind — SQLite/PG page, a derived
    // lens does not) as one ack byte, dropping the provider Arc immediately.
    let paged_cap = match view_provider(rt, &view) {
        Ok(e) => {
            let c = e.supports_paged_readdir() as u8;
            drop(e);
            c
        }
        Err(e) => {
            eprintln!("meta: M_OPEN view='{view}' resolve failed: {e}");
            // Carry the cause so the client can print it (a bare E_DB looks
            // like EIO at the FUSE layer). An empty payload would be the old
            // behavior; there is no reason to hide a server-side reason from
            // the operator who just tried to mount.
            let why = format!("view '{view}' cannot be opened on this meta-server: {e}");
            proto::send_response(w, E_DB, 0, why.as_bytes())?;
            return Ok(None);
        }
    };
    // Handshake ack. Echo this node's current fencing epoch in `val` (0 when HA
    // is not configured) so the client can stamp its data-plane writes with the
    // token its (primary) meta-server holds — the arbiter then accepts writes that
    // match the live token and refuses a stale primary's clients (see
    // `proto::is_data_write`). Re-fetched on every (re)handshake, so failover to a
    // promoted node refreshes the client's epoch automatically.
    let open_epoch = rt
        .ha
        .as_ref()
        .map(|h| h.epoch.load(Ordering::SeqCst) as u64)
        .unwrap_or(0);
    // The ack body carries three flag bytes:
    //   [0] nonzero when `view` is a DERIVED (virtual) view OR the presenting
    //       key is read-only (`apikey create --ro`) — the client mounts
    //       read-only so writes fail locally with EROFS instead of round-tripping
    //       to a gate (the per-op gate below stays authoritative regardless);
    //   [1] nonzero when the server pages directory listings in its own store,
    //       unlocking the small M_READDIRP RPC + READDIRPLUS on the client;
    //   [2] nonzero when `view` is a FORK: the metadata tree is writable but
    //       CONTENT writes are refused client-side with EROFS (bytes are shared
    //       with the base view).
    let client_ro = rt.is_derived(&view) || authed.as_ref().map(|a| a.ro).unwrap_or(false);
    let content_ro = is_fork_def(&*rt.control, &view)?;
    // The definition this mount resolved to, so the client can print its startup
    // contract up front instead of discovering EROFS on its
    // first write. Resolved against `presented_name` — the name the caller typed,
    // since `view` is already the post-alias real name: `[3]` is the name to
    // address the tree by (the presented name for a derived lens or a fork, each
    // of which owns/renders under the name it was mounted by; the real view for
    // an alias) and `[4]` the public entry name that alias stands behind — the
    // BASE of a derived/fork definition otherwise, empty for a bare physical
    // name. `[5]` says which kind it is: a DERIVED lens and a read-only API KEY
    // both set flag byte [0], and only one of them means "write to the base
    // view". All three are read unconditionally by the client, so a body without
    // them is a build mismatch, not an optional tail.
    let (resolved, def_base, kind) = match rt
        .control
        .get_def(&presented_name)
        .map_err(io::Error::other)?
    {
        Some(ViewDef::Fork(b)) => (presented_name.clone(), b, "fork"),
        Some(ViewDef::Derived(b, _)) => (presented_name.clone(), b, "derived"),
        Some(ViewDef::Alias(_)) => (view.clone(), presented_name.clone(), "alias"),
        None => (presented_name.clone(), String::new(), "physical"),
    };
    // The ack body: three flag bytes, the two definition names and the
    // definition kind above, then — only when this node mints Data-Access
    // Capabilities (`--data-access-key`), a u16-length-prefixed capability the
    // client must replay to its data-server. The capability stays LAST so the
    // client can keep reading it as "whatever bytes remain"; a data-server NOT
    // in verify mode likewise ignores it. The capability proves this session
    // passed a genuine meta `M_OPEN`, so a rogue meta that lacks the shared key
    // cannot arm the honest data plane (see [`crate::remote::dac`]).
    let mut ack = vec![client_ro as u8, paged_cap, content_ro as u8];
    proto::put_key(&mut ack, &resolved);
    proto::put_key(&mut ack, &def_base);
    proto::put_key(&mut ack, kind);
    if let Some(key) = &rt.data_access_key {
        let expiry = if rt.data_access_ttl == 0 {
            0
        } else {
            crate::remote::dac::now_secs().saturating_add(rt.data_access_ttl)
        };
        proto::put_key(&mut ack, &crate::remote::dac::issue(key, expiry));
    }
    proto::send_response(w, 0, open_epoch, &ack)?;
    let key_ro = authed.as_ref().map(|a| a.ro).unwrap_or(false);
    let next_key_check = Instant::now() + crate::apikeys::KEY_RECHECK;
    Ok(Some(MetaSession {
        view,
        authed,
        key_ro,
        next_key_check,
    }))
}

/// Answer ONE metadata request on an established session, writing exactly one response
/// frame to `w`. `Ok(false)` means the connection is finished (a credential that died
/// between requests); `Ok(true)` means the caller was answered and may send another.
///
/// The gates run in the order this loop always had — live credential, read-only key,
/// standby role, zero-window fence, provider re-resolve, derived-view fence — and the
/// re-resolve per op is what lets a live mount observe a freshly replicated snapshot.
fn meta_work<W: Write>(
    w: &mut W,
    rt: &MetaRuntime,
    s: &mut MetaSession,
    op: u8,
    body: &[u8],
) -> io::Result<bool> {
    if let (Some(store), Some(a)) = (&rt.keys, &s.authed) {
        if Instant::now() >= s.next_key_check {
            let live = store.live_state(&a.id, crate::apikeys::Scope::Mount);
            match live {
                None => {
                    // The real cause, in the handshake's own words: a mount
                    // cut off by an elapsed `--ttl` must not be told its key
                    // was revoked (one repair is `apikey update --ttl`, the
                    // other is re-minting). This sentence is also what the
                    // client prints on stderr and what the audit row stores.
                    let why = store.dead_reason(&a.id, crate::apikeys::Scope::Mount);
                    let _ = store.log_call(
                        Some(a),
                        "meta",
                        "M_OPEN",
                        false,
                        &format!("view='{}': {why}", s.view),
                    );
                    let _ = proto::send_response(w, E_AUTH, 0, why.as_bytes());
                    return Ok(false);
                }
                // Still live: adopt the CURRENT ro flag (an `apikey set-ro`
                // lands here, on the same ≤1s tick that carries a revoke).
                Some(state) => s.key_ro = state.ro,
            }
            s.next_key_check = Instant::now() + crate::apikeys::KEY_RECHECK;
        }
    }
    // Read-only credential: refuse a write-intent op from an `--ro` key.
    // Uses E_NOTPERM (not E_ROFS) so the client's `err_from_code` maps to
    // `MetaError::OpNotPermitted` → `EPERM` at the FUSE reply, distinct
    // from an HA-standby's E_ROFS failover signal.
    if is_write_op(op) && s.key_ro {
        proto::send_response(w, E_NOTPERM, 0, &[])?;
        return Ok(true);
    }
    // Read-only gate: a HA standby (or a demoted ex-primary) refuses
    // write-intent ops. Reads + subscriptions are still served from the
    // replicated snapshot; the client treats E_ROFS as a failover signal.
    if rt.role() == Role::Standby && is_write_op(op) {
        proto::send_response(w, E_ROFS, 0, &[])?;
        return Ok(true);
    }
    // Zero-window fencing (only with --witness): a write-intent op on a
    // primary synchronously re-proves exclusive authority at the arbiter, so
    // a just-fenced ex-primary refuses on its very NEXT write rather than
    // within one async replicator tick. No-op when no witness is configured.
    if is_write_op(op) && rt.fenced_for_write() {
        proto::send_response(w, E_ROFS, 0, &[])?;
        return Ok(true);
    }
    // Sharded deployment: a mount that was already open when `view move --to-meta`
    // handed its view to another instance must not be served a RE-OPENED tree here.
    // The placement sweep drops the tree from this process, so the next op is a
    // cache miss — and resolving that miss would materialize a second copy of a name
    // the ring says a peer owns (for a SQLite tree, silent divergence). So hang up
    // instead, carrying the new home's address: the client re-handshakes (see
    // [`RemoteMeta::round_trip`]), the fresh `M_OPEN` is redirected, and the op is
    // retried THERE — the mount follows the view with no unmount. Gated on the miss,
    // so an op that a resident engine serves costs a hash lookup and no query.
    if let Some(sh) = &rt.shard {
        // Only a MISS consults the table: a resident engine is proof this process
        // was home when the mount opened, and the sweep below is what removes it
        // when that stops being true.
        if !rt.views.lock().contains_key(&s.view) {
            let base = rt
                .bases
                .lock()
                .get(&s.view)
                .cloned()
                .unwrap_or_else(|| s.view.clone());
            match sh.peek(&base) {
                Ok(super::shard::Home::Other(node)) => {
                    crate::stats::count(crate::stats::Counter::ShardRedirect, 1);
                    if let Some(store) = &rt.keys {
                        let _ = store.log_call(
                            s.authed.as_ref(),
                            "meta",
                            "M_SHARD",
                            true,
                            &format!(
                                "view='{base}': moved to meta-server '{}', this mount follows it",
                                node.name
                            ),
                        );
                    }
                    proto::send_response(w, E_SHARD, 0, node.addr.as_bytes())?;
                    return Ok(false);
                }
                Err(e) => {
                    crate::stats::count(crate::stats::Counter::ShardPlacementErr, 1);
                    eprintln!("meta-server: placement probe for view='{base}': {e}");
                    proto::send_response(w, E_DB, 0, e.as_bytes())?;
                    return Ok(true);
                }
                Ok(super::shard::Home::Mine) => {}
            }
        }
    }
    // Re-resolve the provider each op: cheap while cached, and picks up a
    // freshly installed snapshot after a replication push evicted the old one.
    let engine = match view_provider(rt, &s.view) {
        Ok(e) => e,
        Err(_) => {
            proto::send_response(w, E_DB, 0, &[])?;
            return Ok(true);
        }
    };
    // Derived-view read-only gate: a virtual view is a server-defined
    // PRESENTATION over the base tree — writes belong to the original
    // (physical) view only. Evaluated after the per-op re-resolve so the
    // name→base map is fresh (a `view define`/`rm` in flight converges
    // within this same ≤TTL window as the shape itself). Current clients
    // never reach it (the mount is kernel read-only from the handshake
    // flag); it stands as the authoritative gate for old or rogue clients.
    // Deliberately E_NOTPERM (→ EPERM at FUSE), never E_ROFS, which the
    // client reads as an HA failover signal.
    if is_write_op(op) && rt.is_derived(&s.view) {
        proto::send_response(w, E_NOTPERM, 0, &[])?;
        return Ok(true);
    }
    let (status, val, data, events) = dispatch_meta(&*engine, op, body);
    // Synchronous replication (L2): commit the op to the standby BEFORE
    // acking the client. If the push/ACK window is exceeded we fall through
    // and emit a warn so operators see the degraded RPO honestly. Non-HA
    // or standby roles skip this entirely (their `rt.sync_repl` is false).
    if rt.sync_repl && status == 0 && is_write_op(op) && rt.role() == Role::Primary {
        push_snapshot_now(rt, &s.view);
    }
    proto::send_response(w, status, val, &data)?;
    if status == 0 && !events.is_empty() {
        broadcast(&rt.subs, &s.view, &events);
        // A lens write changed the PHYSICAL tree too; plain subscribers of
        // the base view converge on the same push (coordinate mismatches
        // in relocated spots simply miss, which is harmless).
        let base = rt.physical_base(&s.view);
        if base != s.view {
            broadcast(&rt.subs, &base, &events);
        }
        // Push display-coordinate invalidations to derived subscribers
        // whose lens renders relocated entries under synthesized dirs.
        broadcast_derived_display(rt, &base, &events);
        // Under HA, also queue the batch for relay to the standby's own
        // subscribers so a client mounted to the standby converges too. The
        // replicator drains this each cycle (<= one REPL_INTERVAL lag).
        if rt.peer.is_some() && rt.role() == Role::Primary {
            rt.forward.lock().push((s.view.clone(), events));
        }
    }
    Ok(true)
}

/// Buckets a subscriber of `view` registers under: its own name plus, for a derived
/// view, the physical base — so a plain write another client makes to the same tree
/// still reaches this subscriber (the extra coordinates simply miss at the kernel).
fn subscribe_buckets(rt: &MetaRuntime, view: &str) -> Vec<String> {
    let base = rt.physical_base(view);
    let mut buckets = vec![view.to_string()];
    if base != view {
        buckets.push(base);
    }
    buckets
}

/// Serve one mount-plane connection on a dedicated thread: the historical shape, kept
/// as the fallback for `GROVEFS_META_THREADS=1` and for every non-Linux build. The
/// epoll plane runs the same three bodies (`meta_open`, the subscriber registration,
/// `meta_work`) through a frame queue instead of a socket.
fn handle_meta_conn(stream: TcpStream, rt: Arc<MetaRuntime>) -> io::Result<()> {
    stream.set_nodelay(true)?;
    // The mount-plane thread shape usually hits the fd ceiling HERE rather than
    // in `accept`: serving one of these connections costs two fds (the socket,
    // plus a clone for the buffered reader), so the second one is what runs out
    // first. That is the same wall the accept loops refuse at, so it is refused
    // the same way — reset and counted — instead of letting the client's first
    // read discover what the kernel does with a socket that still holds unread
    // bytes. The governance plane needs no such branch: `handle_gov_conn` reads
    // and writes the same socket, so it costs one fd and walls at `accept`.
    let reader_sock = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            if over_fd_limit(&e) {
                rst(&stream);
                let n = note_fd_refusal();
                eprintln!(
                    "meta: fd limit reached, connection reset (refused #{n}; raise LimitNOFILE)"
                );
            }
            return Err(e);
        }
    };
    let mut reader = BufReader::new(reader_sock);
    let mut writer = stream;

    // First frame distinguishes a client from a peer's replication control
    // connection: clients always open with `M_OPEN { view, token, uid, api_key }`;
    // the peer opens directly with `M_PING`/`M_PUSH` (never bound to a view).
    let (op, body) = proto::recv_request(&mut reader)?;
    if op == M_PING || op == M_PUSH {
        return handle_control_conn(&mut reader, &mut writer, &rt, op, body);
    }
    if op != M_OPEN {
        proto::send_response(&mut writer, E_DB, 0, &[])?;
        return Ok(());
    }
    let mut sess = match meta_open(&mut writer, &rt, &body)? {
        Some(s) => s,
        None => return Ok(()),
    };
    // Distinguish a subscriber (becomes an event sink, sends no requests) from a
    // work connection (metadata ops) by peeking the next frame.
    let (op, body) = proto::recv_request(&mut reader)?;
    if op == M_SUBSCRIBE {
        let buckets = subscribe_buckets(&rt, &sess.view);
        return serve_subscriber(reader, writer, &buckets, &rt.subs);
    }
    let mut pending = Some((op, body));
    loop {
        let (op, body) = match pending.take() {
            Some(v) => v,
            None => match proto::recv_request(&mut reader) {
                Ok(v) => v,
                Err(e) => {
                    if e.kind() == io::ErrorKind::UnexpectedEof {
                        return Ok(());
                    }
                    return Err(e);
                }
            },
        };
        if !meta_work(&mut writer, &rt, &mut sess, op, &body)? {
            return Ok(());
        }
    }
}

/// Domain separator for the HA peer MAC: the raw `--ha-peer-key` value is expanded
/// through this label before use, so a secret that an operator reuses for the
/// Data-Access Capability or a manager join key cannot validate a frame in the
/// other channel (and a future change to this scheme cannot silently be a replay
/// of the old one).
const HA_PEER_MAC_DOMAIN: &[u8] = b"grovefs/ha-peer-frame/v1";

/// HMAC-SHA256, the tag length appended to a signed control frame.
const HA_PEER_MAC_LEN: usize = 32;

/// Put one HA control frame on the wire: the body, plus the peer tag when this
/// node has a peer key. Tagging `op` as well as the body is what stops a frame
/// captured for one op from being replayed as another (a `M_PING` re-sent as a
/// `M_PUSH` would otherwise carry a valid MAC over snapshot bytes).
fn peer_seal(key: &Option<[u8; 32]>, op: u8, body: &[u8]) -> Vec<u8> {
    let Some(k) = key else {
        return body.to_vec();
    };
    let mac = crate::crypto::hmac_sha256(k, &[&[op], body].concat());
    let mut out = Vec::with_capacity(body.len() + HA_PEER_MAC_LEN);
    out.extend_from_slice(body);
    out.extend_from_slice(&mac);
    out
}

/// The frame's payload, but only if its tag verifies under `key`. `None` means
/// refuse — there is no path through here that returns a partially checked body,
/// because every caller's next step is to act on the frame (bump an epoch, rename
/// a view db), and "the tag was missing but the rest parsed" must not be an
/// option once a key is configured.
fn peer_verify<'a>(key: &'a Option<[u8; 32]>, op: u8, body: &'a [u8]) -> Option<&'a [u8]> {
    let Some(k) = key else {
        return Some(body);
    };
    if body.len() < HA_PEER_MAC_LEN {
        return None;
    }
    let (payload, mac) = body.split_at(body.len() - HA_PEER_MAC_LEN);
    if !crate::crypto::ct_eq(mac, &crate::crypto::hmac_sha256(k, &[&[op], payload].concat())) {
        return None;
    }
    Some(payload)
}

/// Answer ONE replication / heartbeat frame on a peer control connection. `Ok(false)`
/// is the `_ =>` arm's "unknown op": the connection is answered once and finished, as it
/// has always been. `M_PUSH` installs a snapshot, which BLOCKS on the db rename — under
/// the epoll plane that is precisely what makes it a worker's job and not the loop's.
fn control_step<W: Write>(
    w: &mut W,
    rt: &MetaRuntime,
    ha: &Arc<HaState>,
    op: u8,
    body: &[u8],
) -> io::Result<bool> {
    // Whoever reaches this port used to BE the peer: the caller picked this
    // function purely from the first frame's op code, so an unauthenticated host
    // could overwrite the standby's view dbs through `M_PUSH` or inflate its
    // fencing epoch through `M_PING` (which then fences the real primary on its
    // next promotion). With `--ha-peer-key` set the frame must prove it first, and
    // it must do so BEFORE any field of it is read.
    let body = match peer_verify(&rt.ha_peer_key, op, body) {
        Some(b) => b,
        None => {
            stats::count(stats::Counter::HaPeerReject, 1);
            proto::send_response(w, E_AUTH, 0, b"HA peer frame failed authentication")?;
            return Ok(false);
        }
    };
    match op {
        M_PING => {
            let mut i = 0usize;
            let sender_epoch = get_i64(body, &mut i).unwrap_or(0);
            let my_epoch = ha.epoch.load(Ordering::SeqCst);
            match ha.role() {
                Role::Standby => {
                    // The primary is alive (it just pinged us); defer promotion.
                    *ha.last_peer.lock() = Instant::now();
                    if sender_epoch > my_epoch {
                        ha.epoch.store(sender_epoch, Ordering::SeqCst);
                    }
                    proto::send_response(w, 0, ha.epoch.load(Ordering::SeqCst) as u64, &[])?;
                }
                Role::Primary => {
                    // We are the primary (perhaps promoted). A peer pinging with
                    // a lower epoch is a stale ex-primary: tell it to stand down.
                    let status = if sender_epoch < my_epoch { E_EPOCH } else { 0 };
                    proto::send_response(w, status, my_epoch as u64, &[])?;
                }
            }
        }
        M_PUSH => {
            let mut i = 0usize;
            let view = proto::get_key(body, &mut i).unwrap_or_default();
            // Layout v3: a family-nested tree's home travels with the
            // frame (appended between the name and the image). An old
            // peer omits it — or the "key" decodes into snapshot bytes
            // that can never pass `valid_push_rel` — so the receiver
            // falls back to resolving `f(name)` with no rel.
            let mut j = i;
            let rel = match proto::get_key(body, &mut j) {
                Ok(r) if valid_push_rel(&view, &r) => {
                    i = j;
                    Some(r)
                }
                _ => None,
            };
            let snap = body[i..].to_vec();
            // Only a standby installs pushes; a node that has promoted (or a
            // plain primary) is authoritative and rejects the stale copy.
            if ha.role() == Role::Standby && install_snapshot(rt, &view, &rel, &snap).is_ok() {
                proto::send_response(w, 0, 0, &[])?;
            } else {
                proto::send_response(w, E_EPOCH, ha.epoch.load(Ordering::SeqCst) as u64, &[])?;
            }
        }
        M_FORWARD => {
            // Relay from the primary: deliver to this node's own subscribers
            // so standby-mounted clients converge (batched, <= one tick).
            let mut i = 0usize;
            let view = proto::get_key(body, &mut i).unwrap_or_default();
            if let Ok(evs) = events_from(body, &mut i) {
                broadcast(&rt.subs, &view, &evs);
                broadcast_derived_display(rt, &view, &evs);
            }
            proto::send_response(w, 0, 0, &[])?;
        }
        _ => {
            proto::send_response(w, E_DB, 0, &[])?;
            return Ok(false);
        }
    }
    Ok(true)
}

/// Serve a replication / heartbeat control connection initiated by the peer, on the
/// thread plane. Frames are handled request/response on one socket: `M_PING {
/// sender_epoch }` refreshes the standby's heartbeat and returns our epoch (or
/// [`E_EPOCH`] if the sender is a stale ex-primary that must stand down); `M_PUSH { view,
/// snapshot }` installs a replicated view db atomically (standby only).
fn handle_control_conn(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    rt: &Arc<MetaRuntime>,
    first_op: u8,
    first_body: Vec<u8>,
) -> io::Result<()> {
    let ha = match &rt.ha {
        // A non-HA node never expects control traffic; ignore it.
        None => return Ok(()),
        Some(h) => h.clone(),
    };
    let mut op = first_op;
    let mut body = first_body;
    loop {
        if !control_step(writer, rt, &ha, op, &body)? {
            return Ok(());
        }
        match proto::recv_request(reader) {
            Ok((o, b)) => {
                op = o;
                body = b;
            }
            Err(e) => {
                return if e.kind() == io::ErrorKind::UnexpectedEof {
                    Ok(())
                } else {
                    Err(e)
                };
            }
        }
    }
}

/// Atomically replace the view tree's db (`meta/<view>/<view>.db`, or since
/// layout v3 `meta/<base>/<view>/<view>.db` when the frame carries a family
/// rel) with a replicated snapshot
/// and drop every cached engine so the next read opens the fresh copy (derived
/// views built on any base are re-resolved too — a snapshot swap is rare and
/// a full evict is the cheap, correct hammer). The snapshot is
/// a complete `VACUUM INTO` image (self-contained, rollback-journal), so the old
/// WAL/shm side files are removed rather than left to shadow it.
///
/// The standby does not hold definitions, so a name-only frame resolves
/// `f(name)` at the top level — which is why a v3 sender APPENDS the tree's
/// relative home (`tree_home_rel_dir`) after the view name, and why that rel
/// passes [`valid_push_rel`] before it steers anything: every segment is a
/// legal view name and the last one IS the view, so a peer can name a family
/// home but can never escape `meta/` or point the write at the reserved
/// slots. A frame without a (valid) rel — an old primary, or a pre-v3 push of
/// a top-level tree — keeps the pure `f(name)` behavior.
fn install_snapshot(
    rt: &MetaRuntime,
    view: &str,
    rel: &Option<String>,
    snap: &[u8],
) -> io::Result<()> {
    if !crate::layout::valid_view_name(view) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad view name"));
    }
    if let Err(msg) = crate::meta::layout_guard(&rt.base) {
        return Err(io::Error::other(msg));
    }
    let dir = match rel.as_deref().filter(|r| valid_push_rel(view, r)) {
        Some(r) => {
            let d = crate::meta::meta_dir(&rt.base).join(r);
            std::fs::create_dir_all(&d)?;
            d
        }
        None => {
            crate::meta::ensure_view_db_path(&rt.base, view)?;
            crate::meta::view_dir(&rt.base, view)
        }
    };
    let path = dir.join(format!("{view}.db"));
    // The staging file sits in the tree's OWN directory: rename is only atomic
    // within one filesystem, and a per-tree directory is now that unit.
    let tmp = dir.join(format!("{view}.db.push.tmp"));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(snap)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, &path)?; // same-fs rename is atomic
    rt.evict(); // force a reopen of the fresh copy (and any derived lens) on next access
    let _ = std::fs::remove_file(format!("{}.db-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}.db-shm", path.display()));
    Ok(())
}

/// A replication frame's relative tree home: `""` (top level), or path
/// segments that are each a legal view name — the LAST one equal to the view
/// itself, the middle ones additionally allowed to be the `forks/` separator
/// (that is the grouped layout's real shape). The last-segment equality is
/// what makes a forged rel both useless (it can only plant
/// `<x>/<view>/<view>.db`-shaped homes, which is the layout's invariant
/// anyway) and easy to refuse; `..`, dots, slashes and the WRITE-relevant
/// reserved slots (`views`, `_control`) all die on `valid_view_name`.
fn valid_push_rel(view: &str, rel: &str) -> bool {
    if rel.is_empty() {
        return true;
    }
    let segs: Vec<&str> = rel.split('/').collect();
    segs.last().copied() == Some(view)
        && segs[..segs.len() - 1]
            .iter()
            .all(|s| *s == crate::meta::FORKS_SUBDIR || crate::layout::valid_view_name(s))
        && crate::layout::valid_view_name(view)
}

/// Names of the view trees currently on disk. Goes through the one enumerator,
/// so the control-plane files in `_control/` cannot be listed as views here (or
/// anywhere else) even if a fourth store is ever added to that slot.
fn list_users(base: &Path) -> Vec<String> {
    crate::meta::list_view_trees(base)
}

/// Highest epoch persisted across this node's view trees (0 if none). Seeds the
/// in-memory fencing epoch at startup so a restart never moves it backwards.
fn max_epoch_on_disk(rt: &MetaRuntime) -> i64 {
    let mut max = 0i64;
    for name in list_users(&rt.base) {
        let p = crate::meta::view_db_path(&rt.base, &name);
        if let Ok(eng) = MetaEngine::open_ex(&p, true) {
            max = max.max(eng.get_epoch());
        }
    }
    max
}

/// One of the [`DNS_MAX_INFLIGHT`] resolver seats. Released when the OS call
/// returns — not when our caller stops waiting — so a resolver that never answers
/// keeps holding its seat and further lookups get refused instead of minting one
/// thread per write.
struct DnsSlot;

/// Peer names currently inside `getaddrinfo`.
static DNS_INFLIGHT: AtomicUsize = AtomicUsize::new(0);

impl DnsSlot {
    fn try_acquire() -> Option<Self> {
        loop {
            let cur = DNS_INFLIGHT.load(Ordering::Relaxed);
            if cur >= DNS_MAX_INFLIGHT {
                return None;
            }
            // CAS, not `fetch_add` then undo: the cap is the invariant, and a
            // load-check-then-act counter is observably above it under a burst.
            if DNS_INFLIGHT
                .compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                return Some(DnsSlot);
            }
        }
    }
}

impl Drop for DnsSlot {
    fn drop(&mut self) {
        DNS_INFLIGHT.fetch_sub(1, Ordering::Release);
    }
}

/// Resolve a `host:port` peer without ever waiting on the resolver.
///
/// Numeric literals short-circuit — the deployment shape the docs push, and free
/// here in the literal sense: no thread, no seat, no budget spent. Anything else
/// runs `getaddrinfo` on a detached thread we stop waiting for after
/// [`DNS_RESOLVE_BUDGET`], because `std` gives the resolver no deadline of its own
/// and a hostname peer used to be an unbounded stall sitting on a meta worker
/// BEFORE the connect budget could even start running. Refused (over the cap) and
/// timed out both take the same verdict as every other budget on this path: "we
/// have no address for this peer right now", never "this peer fenced us".
fn resolve_bounded(peer: &str) -> io::Result<SocketAddr> {
    if let Ok(sa) = peer.parse::<SocketAddr>() {
        return Ok(sa);
    }
    let Some(slot) = DnsSlot::try_acquire() else {
        stats::count(stats::Counter::HaNameStall, 1);
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("peer name lookup deferred ({DNS_MAX_INFLIGHT} already stuck in the resolver)"),
        ));
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let host = peer.to_string();
    thread::spawn(move || {
        let _slot = slot;
        let resolved = host
            .to_socket_addrs()
            .and_then(|mut it| {
                it.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "peer did not resolve")
                })
            })
            .map_err(|e| io::Error::new(e.kind(), format!("peer {host} did not resolve ({e})")));
        let _ = tx.send(resolved);
    });
    match rx.recv_timeout(DNS_RESOLVE_BUDGET) {
        Ok(r) => r,
        Err(_) => {
            stats::count(stats::Counter::HaNameStall, 1);
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("peer name lookup exceeded {DNS_RESOLVE_BUDGET:?} (deploy an IP literal)"),
            ))
        }
    }
}

/// Connect to a `host:port` peer under an explicit budget. A bare
/// `TcpStream::connect` runs the OS SYN-retry schedule — minutes on a FILTERED port
/// (as opposed to a refused one) — which is tolerable on a background thread and
/// fatal on the write path. Name resolution is bounded separately by
/// [`resolve_bounded`], so a hostname peer costs at most [`DNS_RESOLVE_BUDGET`] +
/// `budget`; an IP literal costs only `budget`. See
/// `docs/adr/0005-write-path-blocking-budget.md`.
fn connect_bounded(peer: &str, budget: Duration) -> io::Result<TcpStream> {
    let sock = resolve_bounded(peer)?;
    TcpStream::connect_timeout(&sock, budget)
}

/// Synchronous replication push (L2). Called from the primary's dispatch
/// thread AFTER `dispatch_meta` committed a mutating op and BEFORE the client
/// sees its response. Serializes on `rt.standby_push` (concurrent writers queue up
/// to `SYNC_PUSH_SLOT_WAIT`, then degrade to async), takes a consistent snapshot
/// via `VACUUM INTO`, and issues a dedicated `M_PUSH` on a fresh control socket;
/// the standby's existing install-snapshot-then-ACK path
/// (`handle_control_conn` -> `M_PUSH`) does
/// fsync + atomic rename before it replies, so a status-0 response *is* the
/// durability witness (RPO=0 for this op).
///
/// Failure modes degrade to async on purpose, never to false success:
/// * peer down / connection refused -> warn, return, the periodic replicator
///   will retry on its next tick (behavior identical to no `--sync-repl`).
/// * ACK timeout / transport error -> warn, return.
/// * Standby demoted (E_EPOCH) -> demote ourselves, mirroring the async path.
///
/// The client's write still succeeded locally; the warn is the honest signal
/// that RPO for this op has fallen back to `REPL_INTERVAL`.
fn push_snapshot_now(rt: &MetaRuntime, view: &str) {
    let peer = match &rt.peer {
        Some(p) => p.clone(),
        None => return,
    };
    let ha = match &rt.ha {
        Some(h) => h.clone(),
        None => return,
    };
    // A mutating op on a DERIVED view must ship the snapshot of the PHYSICAL
    // tree it reads — and be named as such, or the standby would install a db
    // file under the derived label.
    let base = rt.physical_base(view);
    let snap =
        match store_for(rt, &base).and_then(|s| s.backup_to_bytes().map_err(io::Error::other)) {
            Ok(s) => s,
            Err(_) => return,
        };
    // Serialize pushes: the standby must see a coherent snapshot sequence and
    // the control protocol is a strict request/response stream. BOUNDED, because
    // the guard spans the whole peer round-trip: an unbounded `lock()` here turns
    // one slow standby into a node-wide write stall — every mutating op on every
    // view queues behind it, each one holding a meta worker. Losing the slot costs
    // THIS op its RPO=0, the same honest degradation every other push failure makes,
    // and the periodic replicator closes the gap on its next tick.
    let Some(_g) = rt.standby_push.try_lock_for(SYNC_PUSH_SLOT_WAIT) else {
        eprintln!(
            "meta sync-repl: push slot busy >{SYNC_PUSH_SLOT_WAIT:?} (a prior snapshot is still in flight); degraded to async for this op"
        );
        stats::count(stats::Counter::HaSyncPushDegrade, 1);
        return;
    };
    let mut conn = match connect_bounded(&peer, SYNC_PUSH_CONNECT) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "meta sync-repl: peer {peer} unreachable ({e}); degraded to async for this op"
            );
            stats::count(stats::Counter::HaSyncPushDegrade, 1);
            return;
        }
    };
    let _ = conn.set_read_timeout(Some(SYNC_REPL_ACK_TIMEOUT));
    let _ = conn.set_write_timeout(Some(SYNC_REPL_ACK_TIMEOUT));
    // Layout v3: the tree's family home ("") for a top-level tree, so a
    // standby nests a replicated fork beside its base instead of at the top.
    let rel = crate::meta::tree_home_rel_dir(&rt.base, &base);
    let mut body = Vec::with_capacity(base.len() + 2 + rel.len() + 2 + snap.len());
    proto::put_key(&mut body, &base);
    proto::put_key(&mut body, &rel);
    body.extend_from_slice(&snap);
    if proto::send_request(&mut conn, M_PUSH, &peer_seal(&rt.ha_peer_key, M_PUSH, &body)).is_err() {
        eprintln!("meta sync-repl: M_PUSH send to {peer} failed; degraded to async for this op");
        return;
    }
    match proto::recv_response(&mut conn) {
        Ok((0, _, _)) => {} // durable ACK
        Ok((E_EPOCH, peer_epoch, _)) => {
            // Standby has already promoted past us: stand down (same path as
            // the periodic replicator's heartbeat handling).
            ha.set_role(Role::Standby);
            ha.epoch.store(
                (peer_epoch as i64).max(ha.epoch.load(Ordering::SeqCst)),
                Ordering::SeqCst,
            );
            rt.evict();
            *ha.last_peer.lock() = Instant::now();
            eprintln!("meta sync-repl: demoted to standby (peer epoch {peer_epoch})");
        }
        Ok((E_AUTH, _, _)) => {
            // A key mismatch on the two halves: the standby is alive and answering,
            // it just will not accept anything from us. Say so instead of the bare
            // status number, which reads like a standby problem.
            eprintln!(
                "meta sync-repl: standby refused our push as unauthenticated (E_AUTH); \
                 --ha-peer-key does not match on the two halves; degraded to async for this op"
            );
            stats::count(stats::Counter::HaSyncPushDegrade, 1);
        }
        Ok((st, _, _)) => {
            eprintln!("meta sync-repl: standby ACK status={st}; degraded to async for this op");
        }
        Err(_) => {
            eprintln!("meta sync-repl: standby ACK timeout after {SYNC_REPL_ACK_TIMEOUT:?}; degraded to async for this op");
        }
    }
}

/// Consult ONE fencing arbiter (a `data-server` at `addr` `host:port`). This is
/// the single-node probe; [`witness_quorum`] fans it out over the configured
/// arbiter set and applies majority logic.
///
/// Protocol: open a TCP connection, complete the `OP_OPEN` token handshake, then
/// send a single `OP_FENCE` frame carrying `my_epoch`. The data-server folds it
/// into a monotonic token (`fetch_max`) and echoes back the value it held
/// *before* the fold — `prev`. One call is simultaneously a *claim* (our epoch is
/// recorded at the witness) and a *verdict read*. The caller interprets `prev`:
///   * To **win** leadership at `X` (become/maintain the top): `prev < X` — our
///     claim raised the token, nobody was at-or-above us.
///   * **Fenced** at `X`: `prev >= X` — an equal-or-higher epoch already lives at
///     the witness (a peer won, or a same-value tie), so we must stand down.
///
/// Using `prev` (not the post-fold max) is what makes a tie on `X` resolve
/// against the later claimer instead of letting both nodes think they hold it.
///
/// Errors (unreachable witness, auth failure, timeout) are surfaced to the
/// caller. With a witness configured the caller treats *unreachable* as "cannot
/// prove exclusive authority" and fails safe (primary self-demotes after a grace,
/// standby refuses promotion) — see [`WITNESS_FENCE_GRACE`].
///
/// Returns `(prev, granted)`: `prev` is the token the arbiter held before this
/// call (the fence verdict — `prev > my_epoch` means a peer is already ahead),
/// and `granted` says whether the arbiter issued us a live lease for `my_epoch`
/// after the fold. A promotion is granted only once no higher-or-live incumbent
/// lease blocks it, so `granted` is the arbiter's own non-overlap guarantee.
fn witness_probe_one(
    addr: &str,
    token: &str,
    my_epoch: i64,
    ttl: Duration,
    timeout: Duration,
) -> io::Result<(i64, bool)> {
    // Bound every hop of this probe: `resolve_bounded` caps the lookup, a bare
    // `TcpStream::connect` has no timeout and can hang on a blackholed arbiter for
    // the OS default, and the read/write timeouts cover the round-trip itself. The
    // fan-out additionally stops waiting at its own deadline, so a probe that
    // overshoots is simply a vote we did not get.
    let sock = resolve_bounded(addr)?;
    let mut conn = TcpStream::connect_timeout(&sock, timeout)?;
    conn.set_read_timeout(Some(timeout))?;
    conn.set_write_timeout(Some(timeout))?;
    let mut reader = BufReader::new(conn.try_clone()?);
    // Handshake: present our access token (empty server token accepts any).
    let mut hb = Vec::new();
    proto::put_key(&mut hb, token);
    proto::send_request(&mut conn, proto::OP_OPEN, &hb)?;
    let (st, _, _) = proto::recv_response(&mut reader)?;
    if st != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("arbiter {addr} rejected token (status {st})"),
        ));
    }
    // Fence claim + lease: fold our epoch, ask for a `ttl` lease, and get back
    // the previously-held token plus whether the arbiter granted the lease and
    // when it expires (the caller only needs the granted bit; the expiry is the
    // arbiter's own clock used to enforce non-overlap).
    let mut fb = Vec::new();
    proto::put_u64(&mut fb, my_epoch as u64);
    proto::put_u64(&mut fb, ttl.as_millis() as u64);
    proto::send_request(&mut conn, proto::OP_FENCE, &fb)?;
    let (_, prev, data) = proto::recv_response(&mut reader)?;
    // Response data = [u64 granted_until_ms][u8 granted]; a truncated payload is
    // read as not-granted so an unexpected arbiter reply fails safe (closed).
    let granted = data.len() >= 9 && data[8] == 1;
    Ok((prev as i64, granted))
}

/// Number of independent arbiter grants needed to hold write authority: a strict
/// majority of the `n` configured arbiters. `n == 1` yields `1`, so a single
/// `--witness` behaves exactly as before — the quorum path is a strict superset,
/// never a regression. Recommend an odd `n` (1, 3, 5) so no tie is possible.
fn quorum_size(n: usize) -> usize {
    n / 2 + 1
}

/// Aggregated verdict from probing every arbiter once, classified against the
/// caller's epoch. Kept free of I/O (built by [`classify`]) so the majority logic
/// is deterministically unit-testable.
#[derive(Debug, Default, PartialEq, Eq)]
struct Quorum {
    /// Arbiters we personally lifted to `epoch` this round (`prev < epoch` AND
    /// granted). Reaching a majority of these is the EXCLUSIVE right to promote:
    /// two nodes cannot both do so, because their majority sets intersect and
    /// only the first claimer advances the shared arbiter (the later one sees
    /// `prev == epoch` — a renew, not an advance).
    advances: usize,
    /// Arbiters already at `epoch` that renewed our lease (`prev == epoch`).
    held: usize,
    /// Arbiters holding a strictly higher token (`prev > epoch`): a peer is ahead
    /// there. A majority of these proves we have been fenced.
    ahead: usize,
    /// Highest `prev` seen across reachable arbiters (never below our own epoch),
    /// used to adopt the leader's epoch so our future candidates stay monotonic.
    prev_max: i64,
    /// Arbiters we could talk to at all this round.
    reachable: usize,
}

impl Quorum {
    /// We may serve as primary at `epoch`: a majority holds our (renewed or just
    /// advanced) lease.
    fn leased(&self, q: usize) -> bool {
        self.advances + self.held >= q
    }
    /// We newly won leadership at `epoch`. Promotion requires ADVANCING a
    /// majority, not merely holding one — this is what fences same-value ties so
    /// exactly one node seizes a fresh epoch.
    fn won(&self, q: usize) -> bool {
        self.advances >= q
    }
    /// A peer provably holds a majority at a strictly higher epoch: stand down.
    fn fenced(&self, q: usize) -> bool {
        self.ahead >= q
    }
}

/// Classify reachable arbiter replies `(prev, granted)` against `epoch` into a
/// [`Quorum`]. Pure, for deterministic testing. `reachable` is the reply count;
/// arbiters that errored are simply absent (a vote we did not get).
fn classify(replies: &[(i64, bool)], epoch: i64) -> Quorum {
    let mut q = Quorum {
        prev_max: epoch,
        reachable: replies.len(),
        ..Default::default()
    };
    for &(prev, granted) in replies {
        if prev > epoch {
            q.ahead += 1;
        } else if granted {
            if prev < epoch {
                q.advances += 1;
            } else {
                q.held += 1;
            }
        }
        // `granted == false && prev <= epoch`: a live incumbent lease at an equal
        // or lower token blocks us at this arbiter — counts as neither.
        q.prev_max = q.prev_max.max(prev);
    }
    q
}

/// Probe every configured arbiter CONCURRENTLY and aggregate a [`Quorum`]. This
/// is what turns the single witness into a majority-fencing quorum: authority
/// needs `quorum_size(n)` grants, so losing a minority of arbiters — or their
/// token stores — neither freezes writes (B) nor lets a stale primary resurrect
/// (C). `n == 1` short-circuits to a single in-line probe (no threads, identical
/// to the pre-quorum behavior).
///
/// The round ends on the FIRST of: a decided majority, every probe settled, or
/// `timeout` — not on the slowest arbiter. Decided means `fenced(q) || leased(q)`,
/// and both predicates are monotone in the votes received (each reply can only
/// increase a bucket), so an early verdict can never be revoked by a late one.
/// Soundness of stopping early on `leased`/`won` is quorum intersection, the same
/// argument the promotion path relies on: a peer holding a higher epoch had to
/// advance a majority itself, so at least one arbiter is shared and would answer
/// `prev > epoch` here, keeping us below `leased`. What an early exit does give up
/// is a straggler's contribution to `prev_max` — a lower adopted epoch after a
/// fence, which the next quorum round (or a refused claim at that arbiter) corrects.
/// Deliberately detached probe threads: a `thread::scope` join would block on
/// exactly the straggler we are trying to stop waiting for, and each probe bounds
/// itself (connect, read and write all take `timeout`).
fn witness_quorum(
    addrs: &[String],
    token: &str,
    epoch: i64,
    ttl: Duration,
    timeout: Duration,
) -> Quorum {
    if addrs.len() == 1 {
        return match witness_probe_one(&addrs[0], token, epoch, ttl, timeout) {
            Ok((prev, granted)) => classify(&[(prev, granted)], epoch),
            Err(_) => classify(&[], epoch),
        };
    }
    let q = quorum_size(addrs.len());
    let (tx, rx) = std::sync::mpsc::channel::<(i64, bool)>();
    let deadline = Instant::now() + timeout;
    for a in addrs {
        let (tx, a, token) = (tx.clone(), a.clone(), token.to_string());
        thread::spawn(move || {
            // An errored probe sends nothing: it is a vote we did not get, which is
            // how it was already counted when the caller joined every thread.
            if let Ok(v) = witness_probe_one(&a, &token, epoch, ttl, timeout) {
                let _ = tx.send(v);
            }
        });
    }
    drop(tx);
    let mut replies: Vec<(i64, bool)> = Vec::with_capacity(addrs.len());
    while replies.len() < addrs.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(v) => {
                replies.push(v);
                let res = classify(&replies, epoch);
                if res.fenced(q) || res.leased(q) {
                    return res;
                }
            }
            // Deadline reached, or every probe settled without reaching a majority.
            Err(_) => break,
        }
    }
    classify(&replies, epoch)
}

/// A streak of heartbeat attempts that got no answer from a configured peer.
///
/// It exists because the alternative was silence: until this state was tracked,
/// a primary whose peer went away printed NOTHING on the async path. The tick
/// failed, `continue`d, and the only observable difference between "the standby
/// is catching up" and "the standby has not seen a snapshot in an hour" was the
/// mtime of a file on another host. A `--sync-repl` deployment does warn (per
/// op, because an op is waiting); an async one ships in the background, and
/// background is exactly where an operator cannot see a stall.
///
/// The shape of the message is the point: `why` names WHICH half of the
/// transport failed, so a killed peer (`Connection refused`) and a partitioned
/// one (the socket accepted the frame and said nothing) do not read the same.
/// Those two are different events with different remedies, and a log line that
/// blurs them sends the operator to the wrong one.
struct QuietPeer {
    /// When THIS streak started, i.e. the age of the replication stall.
    since: Instant,
    /// Attempts made since, so the reminder says how much was tried.
    attempts: u32,
    /// When the last line was printed. The tick runs every [`REPL_INTERVAL`], so
    /// warning per attempt would be ~2 lines a second about a peer that is simply
    /// down — a real outage that reads as a log flood gets its own grep trained
    /// away from it.
    last_said: Instant,
}

/// How often a sustained stall repeats in the log after its first line.
const PEER_QUIET_REPEAT: Duration = Duration::from_secs(20);

/// The reason text for a peer that holds the connection open and says nothing.
///
/// It is a function and not a literal at the call site because the whole value of
/// the warning is that this sentence and the connect-failure sentence are never
/// interchangeable, and that claim has to be pinned somewhere cheaper than a
/// 20-second e2e wait.
fn quiet_why_silent() -> String {
    format!("the connection stayed open and said nothing for {CONTROL_TIMEOUT:?}")
}

/// Decide what (if anything) to say about one more failed heartbeat, and what the
/// streak looks like afterwards.
///
/// Pure on `now` so the throttle — the part that keeps an outage from becoming a
/// log flood — can be tested without waiting out 20 seconds or reading a wall
/// clock. The FIRST failure is always said: an operator wants the moment the
/// replica stopped advancing, not the average over the next window.
fn quiet_step(
    quiet: Option<QuietPeer>,
    peer: &str,
    why: &str,
    now: Instant,
) -> (QuietPeer, Option<String>) {
    match quiet {
        None => (
            QuietPeer {
                since: now,
                attempts: 1,
                last_said: now,
            },
            Some(format!(
                "meta HA: peer {peer} is not answering heartbeats ({why}); replication is idle from here on — a failover of THIS node would lose everything newer than the last snapshot it shipped (re-said every {PEER_QUIET_REPEAT:?} while it stays quiet)"
            )),
        ),
        Some(q) if now.duration_since(q.last_said) >= PEER_QUIET_REPEAT => (
            QuietPeer {
                attempts: q.attempts + 1,
                last_said: now,
                ..q
            },
            Some(format!(
                "meta HA: peer {peer} still not answering heartbeats ({why}): replication idle for {:?}, {} attempts",
                now.duration_since(q.since),
                q.attempts + 1
            )),
        ),
        // Within the repeat window: count the attempt, keep the prose down.
        Some(q) => (
            QuietPeer {
                attempts: q.attempts + 1,
                ..q
            },
            None,
        ),
    }
}

/// Record one failed heartbeat, printing whatever [`quiet_step`] decided on.
fn peer_quiet(quiet: Option<QuietPeer>, peer: &str, why: String) -> QuietPeer {
    stats::count(stats::Counter::HaPeerQuiet, 1);
    let (q, msg) = quiet_step(quiet, peer, &why, Instant::now());
    if let Some(m) = msg {
        eprintln!("{m}");
    }
    q
}

/// The peer answered: close the streak, and say so — a stall that ends without a
/// line in the log leaves the operator guessing WHEN replication resumed.
fn peer_back(quiet: Option<QuietPeer>, peer: &str) {
    let Some(q) = quiet else { return };
    eprintln!(
        "meta HA: peer {peer} is answering heartbeats again after {:?} ({} idle attempts); replication resumed",
        q.since.elapsed(),
        q.attempts
    );
}

/// The warning's own contract: said once at the moment it happens, repeated on a
/// window, and never mixed up between the two ways a peer stops answering.
///
/// `.build-bin/test_ha.sh` section 13 proves the e2e half (a real black-holed
/// socket versus a refused one). What it cannot prove cheaply is the THROTTLE —
/// watching a stall for 20 s to see whether the second line ever arrives would
/// make the suite depend on a wall clock for a state machine. So the state
/// machine is tested here, on instants the test supplies.
#[cfg(test)]
mod peer_quiet_tests {
    use super::*;

    const PEER: &str = "127.0.0.1:15999";

    /// The first failed heartbeat is said immediately, and says what it costs.
    #[test]
    fn a_stall_is_announced_the_moment_it_starts() {
        let t = Instant::now();
        let (q, said) = quiet_step(None, PEER, &quiet_why_silent(), t);
        assert_eq!(q.attempts, 1);
        let line = said.expect("the first failure must be said, not merely counted");
        // An operator reading this has to learn three things from one line: which
        // peer, that REPLICATION (not just a ping) is idle, and that the cost is
        // a growing RPO — which is why it is not phrased as a retry notice.
        assert!(line.contains(PEER), "{line}");
        assert!(line.contains("replication is idle"), "{line}");
        assert!(line.contains("a failover of THIS node"), "{line}");
    }

    /// Attempts keep counting inside the repeat window; prose does not.
    #[test]
    fn a_stall_is_re_said_on_the_window_and_not_before_it() {
        let t = Instant::now();
        let (mut q, first) = quiet_step(None, PEER, "connect failed: Connection refused", t);
        assert!(first.is_some());
        // Ten ticks at `REPL_INTERVAL` cadence: counted, silent. A tick is 500 ms
        // and a refused connect returns immediately, so a dead peer used to be a
        // 2-lines-per-second log flood waiting for anyone to add a warning — the
        // window is what makes the warning affordable.
        for _ in 0..9 {
            let at = t + Duration::from_millis(500);
            let (n, said) = quiet_step(Some(q), PEER, "connect failed: Connection refused", at);
            q = n;
            assert!(
                said.is_none(),
                "a stall must not be repeated inside {PEER_QUIET_REPEAT:?}: {said:?}"
            );
        }
        assert_eq!(
            q.attempts, 10,
            "every attempt counts even when only the first speaks"
        );
        // The attempt that crosses the window speaks, and says how long the
        // replica has been aging — the number an operator needs to judge data loss.
        let since = q.since;
        let (q2, said) =
            quiet_step(Some(q), PEER, "connect failed: Connection refused", t + PEER_QUIET_REPEAT);
        let line = said.expect("a 20 s-old stall must be repeated once");
        assert!(line.contains("still not answering"), "{line}");
        assert!(line.contains("11 attempts"), "{line}");
        assert_eq!(q2.attempts, 11);
        assert_eq!(
            q2.since, since,
            "the reminder measures the STREAK, not the last line"
        );
    }

    /// A killed peer and a partitioned one must not read the same.
    ///
    /// They are different incidents with different remedies — restart a host, or
    /// chase the device that completes handshakes and drops data — and one shared
    /// sentence would send the operator to whichever guess the log happened to
    /// make for them.
    #[test]
    fn the_two_transport_halves_never_share_a_sentence() {
        let t = Instant::now();
        let silent = quiet_why_silent();
        let partition = quiet_step(None, PEER, &silent, t).1.expect("said");
        let killed = quiet_step(None, PEER, "connect failed: Connection refused (os error 111)", t)
            .1
            .expect("said");
        assert_ne!(partition, killed);
        assert!(partition.contains("said nothing"), "{partition}");
        assert!(!partition.contains("connect failed"), "{partition}");
        assert!(killed.contains("connect failed"), "{killed}");
        assert!(!killed.contains("said nothing"), "{killed}");
        // The silence names the bound that released it, so the reader can tie the
        // line to `CONTROL_TIMEOUT` instead of to a retry counter.
        assert!(
            silent.contains(&format!("{CONTROL_TIMEOUT:?}")),
            "{silent}"
        );
    }
}

/// Primary-side replication sender. Every [`REPL_INTERVAL`] it heartbeats its
/// epoch to the peer and ships a consistent snapshot of every view db.
///
/// Honest limits: this is an ASYNC archival copy, so `RPO ~= REPL_INTERVAL` —
/// writes committed just before a crash may not have been pushed and are lost on
/// failover. If the peer reports a higher epoch ([`E_EPOCH`]) we are a stale
/// ex-primary and demote ourselves to standby.
fn start_replicator(rt: Arc<MetaRuntime>) {
    thread::spawn(move || {
        let peer = match &rt.peer {
            Some(p) => p.clone(),
            None => return,
        };
        let ha = match &rt.ha {
            Some(h) => h.clone(),
            None => return,
        };
        // Optional third arbiter: re-claim our epoch at the witness every tick,
        // so a meta<->meta partition (where the peer M_PING path is blind) still
        // fences a stale primary that a peer has promoted past.
        let witness = rt.witness.clone();
        let token = rt.token.clone();
        // When we first failed to reach a configured witness; drives the
        // fail-safe grace so a sustained arbiter outage (not a blip) costs
        // availability instead of risking a double-write.
        let mut witness_fail: Option<Instant> = None;
        // Streak of heartbeat attempts that got no answer. Tracked so a stalled
        // replication is a LOGGED event instead of an absence: the async path used
        // to `continue` in silence, which made a partition indistinguishable from
        // an idle-but-healthy standby (see [`QuietPeer`]).
        let mut quiet: Option<QuietPeer> = None;
        // Last time the peer answered our heartbeat with E_AUTH (a key mismatch).
        // Rate-limited by [`PEER_QUIET_REPEAT`] for the same reason the quiet-peer
        // line is: a dead channel is worth saying loudly, not every five seconds.
        let mut auth_refused: Option<Instant> = None;
        loop {
            thread::sleep(REPL_INTERVAL);
            if ha.role() != Role::Primary {
                witness_fail = None; // the promotion watchdog owns us while standby
                continue;
            }
            // Witness fencing (independent of peer reachability). We re-claim our
            // epoch at the arbiter quorum every tick: a majority reporting
            // `prev > mine` means a peer promoted past us and we stand down; a
            // majority holding our lease means we still lead. If a witness set is
            // configured but we cannot form a lease quorum for WITNESS_FENCE_GRACE
            // we can no longer *prove* exclusive authority, and a partitioned peer
            // may have promoted without us seeing it — so we FAIL SAFE and self-demote
            // rather than keep writing into a possible double-primary. Losing a
            // minority of arbiters is tolerated (the quorum still renews).
            if let Some(w) = &witness {
                let mine = ha.epoch.load(Ordering::SeqCst);
                let addrs = split_addrs(w);
                let q = quorum_size(addrs.len());
                let res = witness_quorum(&addrs, &token, mine, WITNESS_LEASE, CONTROL_TIMEOUT);
                if res.fenced(q) {
                    witness_fail = None;
                    ha.set_role(Role::Standby);
                    ha.epoch.store(res.prev_max, Ordering::SeqCst);
                    ha.lease_clear();
                    rt.evict();
                    *ha.last_peer.lock() = Instant::now();
                    stats::count(stats::Counter::HaFencing, 1);
                    eprintln!("meta HA: demoted to standby (a quorum of {q}/{} arbiters holds {} > our {mine})", addrs.len(), res.prev_max);
                    continue;
                }
                if res.leased(q) {
                    // Still the majority holder: renew the lease so writes keep
                    // taking the local fast path instead of paying a round-trip.
                    witness_fail = None;
                    ha.lease_renew();
                } else {
                    // Cannot reach or hold a lease quorum: a partitioned peer may
                    // have promoted without us seeing it, so FAIL SAFE after the
                    // grace — a blip costs nothing, a sustained outage costs
                    // availability instead of risking a double-write.
                    let now = Instant::now();
                    let fenced = match witness_fail {
                        Some(t) => t.elapsed() >= WITNESS_FENCE_GRACE,
                        None => {
                            witness_fail = Some(now);
                            false
                        }
                    };
                    if fenced {
                        ha.set_role(Role::Standby);
                        ha.lease_clear();
                        rt.evict();
                        *ha.last_peer.lock() = now;
                        stats::count(stats::Counter::HaQuorumRefuse, 1);
                        eprintln!("meta HA: cannot form lease quorum ({}/{} reachable, need {q}) >{WITNESS_FENCE_GRACE:?}; fail-safe self-demote to standby (cannot prove exclusive authority; refusing to keep writing)", res.reachable, addrs.len());
                        continue;
                    }
                    eprintln!("meta HA: cannot form lease quorum ({}/{} reachable, need {q}); within grace, holding primary", res.reachable, addrs.len());
                }
            }
            let mut conn = match connect_bounded(&peer, CONTROL_TIMEOUT) {
                Ok(c) => c,
                Err(e) => {
                    // A refused/timed-out dial: the peer is GONE, which is the one
                    // event the OS reports unambiguously.
                    quiet = Some(peer_quiet(
                        quiet.take(),
                        &peer,
                        format!("connect failed: {e}"),
                    ));
                    continue; // peer down: nothing to ship this cycle
                }
            };
            let _ = conn.set_read_timeout(Some(CONTROL_TIMEOUT));
            let _ = conn.set_write_timeout(Some(CONTROL_TIMEOUT));
            let mut hb = Vec::new();
            put_i64(&mut hb, ha.epoch.load(Ordering::SeqCst));
            if proto::send_request(&mut conn, M_PING, &peer_seal(&rt.ha_peer_key, M_PING, &hb)).is_err() {
                quiet = Some(peer_quiet(
                    quiet.take(),
                    &peer,
                    "the heartbeat could not be written".to_string(),
                ));
                continue;
            }
            let (st, peer_epoch, _) = match proto::recv_response(&mut conn) {
                Ok(v) => v,
                Err(_) => {
                    // PARTITION: the socket is open, the frame landed, and the peer
                    // said nothing inside CONTROL_TIMEOUT. Naming it as silence and
                    // not as `e` (whose OS text for a read timeout is EAGAIN) is the
                    // whole difference between this line and the connect failure.
                    quiet = Some(peer_quiet(
                        quiet.take(),
                        &peer,
                        quiet_why_silent(),
                    ));
                    continue;
                }
            };
            // Any reply — including `E_EPOCH` — proves the peer is speaking.
            peer_back(quiet.take(), &peer);
            if st == E_AUTH {
                // The peer refused our frame as unauthenticated. Every push will be
                // refused the same way, so this is not a heartbeat: reporting it as
                // one would let a primary keep accepting writes while its standby
                // silently rejects all of them. Bounded re-notice, same shape as the
                // quiet-peer log — an operator must see it without a grep.
                if !auth_refused.is_some_and(|t| t.elapsed() < PEER_QUIET_REPEAT) {
                    eprintln!(
                        "meta HA: peer {peer} refused our control frame as unauthenticated (E_AUTH) \
                         — the two halves do not agree on --ha-peer-key, and replication is dead \
                         until they do (re-said every {PEER_QUIET_REPEAT:?})"
                    );
                    auth_refused = Some(Instant::now());
                }
                continue;
            }
            auth_refused = None;
            if st == E_EPOCH {
                // Peer is authoritative at a higher epoch: stand down to standby.
                ha.set_role(Role::Standby);
                ha.epoch.store(
                    (peer_epoch as i64).max(ha.epoch.load(Ordering::SeqCst)),
                    Ordering::SeqCst,
                );
                rt.evict(); // reopen views read-only for serving
                *ha.last_peer.lock() = Instant::now(); // don't instantly re-promote
                eprintln!("meta HA: demoted to standby (peer epoch {peer_epoch})");
                continue;
            }
            // Under --sync-repl every mutating op already pushed its own
            // snapshot; the periodic bulk push would race with it on the
            // standby's install path. Skip the M_PUSH loop but keep heartbeat
            // (M_PING) and event relay (M_FORWARD) running.
            if !rt.sync_repl {
                for view in list_users(&rt.base) {
                    let engine = match store_for(&rt, &view) {
                        Ok(e) => e,
                        Err(_) => continue,
                    };
                    let snap = match engine.backup_to_bytes() {
                        Ok(s) => s,
                        Err(_) => continue,
                    };
                    let mut body = Vec::with_capacity(view.len() + 2 + snap.len());
                    proto::put_key(&mut body, &view);
                    // v3: same rel-append as the sync path (see push_snapshot_now).
                    proto::put_key(&mut body, &crate::meta::tree_home_rel_dir(&rt.base, &view));
                    body.extend_from_slice(&snap);
                    if proto::send_request(&mut conn, M_PUSH, &peer_seal(&rt.ha_peer_key, M_PUSH, &body)).is_err() {
                        break;
                    }
                    if proto::recv_response(&mut conn).is_err() {
                        break;
                    }
                }
            }
            // Relay any invalidation events produced since the last tick so
            // standby-mounted subscribers converge too (best-effort: dropped if
            // the peer link is already broken this cycle).
            let pending: Vec<(String, Vec<Event>)> = std::mem::take(&mut *rt.forward.lock());
            for (view, events) in pending {
                let mut body = Vec::new();
                proto::put_key(&mut body, &view);
                put_events(&mut body, &events);
                if proto::send_request(&mut conn, M_FORWARD, &peer_seal(&rt.ha_peer_key, M_FORWARD, &body)).is_err() {
                    break;
                }
                if proto::recv_response(&mut conn).is_err() {
                    break;
                }
            }
        }
    });
}

/// Standby-side promotion watchdog. If the primary's heartbeats stop for longer
/// than [`PROMOTE_TIMEOUT`], presume the primary dead and promote this node:
/// bump the fencing epoch (so a recovered old primary stands down), reopen views
/// read-write, and persist the new epoch into every replicated db.
///
/// Honest limits: `RPO ~= REPL_INTERVAL` (data the primary committed after its
/// last push is lost). Without a witness, the two-node pair has a bounded
/// double-write window (up to `PROMOTE_TIMEOUT`) in which a partitioned old
/// primary can still accept writes before its own replicator learns it was
/// demoted. With `--witness` (one or more shared `data-server` arbiters) that
/// window is closed from *both* sides, fail-safe, by MAJORITY: the would-be
/// promoter advances its candidate epoch at a strict quorum (`quorum_size`) of the
/// arbiters and refuses to seize primary unless it wins there (`prev < candidate`
/// granted at a majority), and the stale primary re-claims every tick and
/// self-demotes when a quorum reports `prev > mine`. Because two majorities always
/// intersect, exactly one node can advance a quorum, so a same-value promotion race
/// yields one primary. If a configured witness set cannot form a lease quorum we do
/// NOT fall back to blind promotion — we cannot prove exclusive authority, so the
/// standby refuses to promote and a primary self-demotes after
/// [`WITNESS_FENCE_GRACE`]. This trades availability for safety: losing a quorum of
/// arbiters freezes writes instead of risking a double-primary (losing a minority
/// does not — the quorum still holds).
fn start_promotion_watchdog(rt: Arc<MetaRuntime>, ha: Arc<HaState>) {
    let witness = rt.witness.clone();
    let token = rt.token.clone();
    thread::spawn(move || loop {
        thread::sleep(WATCHDOG_INTERVAL);
        if ha.role() != Role::Standby {
            continue;
        }
        // A node with no peer to listen for is never heartbeated; only promote
        // when we do expect a primary (peer configured).
        if rt.peer.is_none() {
            continue;
        }
        if ha.last_peer.lock().elapsed() < PROMOTE_TIMEOUT {
            continue;
        }
        let candidate = ha.epoch.load(Ordering::SeqCst) + 1;
        // Third-arbiter fencing: take a LEASE on `candidate` at the witness
        // before seizing primary. The arbiter grants it only when no live lease
        // for an incumbent blocks it, so a promotion here is non-overlapping by
        // construction: `granted` with `prev < candidate` means we now exclusively
        // hold the token; a refusal (`granted = false`) means a peer still owns
        // that epoch or its lease has not yet lapsed, so we back off and retry
        // only after that lease expires — never promoting into a live lease. If
        // the witness is configured but unreachable we cannot prove the claim, so
        // we FAIL SAFE and refuse: promoting blind on peer-only evidence is
        // exactly the split-brain the witness exists to prevent.
        if let Some(w) = &witness {
            let addrs = split_addrs(w);
            let q = quorum_size(addrs.len());
            let res = witness_quorum(&addrs, &token, candidate, WITNESS_LEASE, CONTROL_TIMEOUT);
            // Won outright: we RAISED the token at a MAJORITY of arbiters
            // (`prev < candidate` AND granted). Quorum intersection means two
            // nodes cannot both advance a majority this round — their arbiter
            // sets share at least one node, and only the first claimer raises it
            // (the later sees `prev == candidate`, a renew, not an advance) — so
            // exactly ONE promoter seizes `candidate`. Fall through to promote.
            if !res.won(q) {
                // Every other arbiter verdict keeps us standby:
                //  - a majority holds `>= candidate`: a peer is ahead or a
                //    same-value tie already raised it — only ONE node can advance
                //    a majority, so the tie is fenced (no double-primary).
                //  - below a reachable/incumbent quorum: an incumbent lease is
                //    still live, or too few arbiters are reachable, so we cannot
                //    PROVE an exclusive claim and refuse to promote blind.
                ha.epoch
                    .store(res.prev_max.max(candidate), Ordering::SeqCst);
                *ha.last_peer.lock() = Instant::now(); // back off, retry next window
                if res.fenced(q) {
                    eprintln!("meta HA: promotion refused (a quorum of {q}/{} arbiters holds {} >= candidate {candidate}); fail-safe refusing to promote (a peer is provably ahead)", addrs.len(), res.prev_max);
                } else {
                    eprintln!("meta HA: promotion deferred (advanced only {}/{} arbiters, need quorum {q}); fail-safe refusing to promote (cannot prove exclusive arbiter authority), will retry after any incumbent lease expires", res.advances, addrs.len());
                }
                continue;
            }
            ha.epoch.store(candidate, Ordering::SeqCst);
            ha.lease_renew(); // we hold the granted lease: first writes take the fast path
        } else {
            ha.epoch.fetch_add(1, Ordering::SeqCst);
        }
        let new_epoch = candidate;
        ha.set_role(Role::Primary);
        rt.evict(); // reopen views read-write on next access
        for view in list_users(&rt.base) {
            if let Ok(eng) = store_for(&rt, &view) {
                let _ = eng.set_epoch(new_epoch);
            }
        }
        *ha.last_peer.lock() = Instant::now(); // avoid re-firing every tick
        eprintln!("meta HA: promoted to primary at epoch {new_epoch}");
    });
}

/// The row a `CREATE`/`SYMLINK` just wrote, serialized into the reply.
///
/// The client needs the entry attributes to fill its FUSE reply; shipping them
/// here removes one `M_GETATTR` round trip per creation (a `touch` used to cost
/// three metadata RTTs). Empty when the row is already gone (unlinked in
/// between) — the client then falls back to its own `GETATTR`, so the payload is
/// purely an optimization and the old client/server pairing keeps working.
fn node_reply(engine: &dyn MetaProvider, id: i64) -> Vec<u8> {
    let mut d = Vec::new();
    if let Some(n) = engine.getattr(id) {
        put_node(&mut d, &n);
    }
    d
}

/// Execute one metadata operation against the view's engine.
fn dispatch_meta(
    engine: &dyn MetaProvider,
    op: u8,
    body: &[u8],
) -> (i32, u64, Vec<u8>, Vec<Event>) {
    let mut i = 0usize;
    macro_rules! bail {
        ($e:expr) => {
            (err_code(&$e), 0, Vec::new(), Vec::new())
        };
    }
    match op {
        M_LOOKUP => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            match engine.lookup(parent, &name) {
                Some(n) => {
                    let mut d = Vec::new();
                    put_node(&mut d, &n);
                    (0, 0, d, Vec::new())
                }
                None => (E_NOTFOUND, 0, Vec::new(), Vec::new()),
            }
        }
        M_GETATTR => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            match engine.getattr(ino) {
                Some(n) => {
                    let mut d = Vec::new();
                    put_node(&mut d, &n);
                    (0, 0, d, Vec::new())
                }
                None => (E_NOTFOUND, 0, Vec::new(), Vec::new()),
            }
        }
        M_READDIR => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let nodes = engine.readdir(parent);
            let mut d = Vec::new();
            put_nodes(&mut d, &nodes);
            (0, 0, d, Vec::new())
        }
        M_READDIRP => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let offset = match proto::read_u64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let limit = match proto::read_u64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            // Page inside the store (LIMIT/OFFSET) rather than shipping the whole
            // directory per kernel buffer. Reached only for a server whose store
            // advertises paging (the M_READDIRP cap), so `engine` is a physical
            // MetaStore, never a non-paging derived lens.
            let nodes = engine.readdir_page(parent, offset as usize, limit as usize);
            let mut d = Vec::new();
            put_nodes(&mut d, &nodes);
            (0, 0, d, Vec::new())
        }
        M_CREATE => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let is_dir = get_u8(body, &mut i).unwrap_or(0) != 0;
            let data_ref = match get_opt(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let mode = proto::read_u32(body, &mut i).unwrap_or(0);
            let uid = proto::read_u32(body, &mut i).unwrap_or(0);
            let gid = proto::read_u32(body, &mut i).unwrap_or(0);
            let name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            match engine.create_node(parent, &name, is_dir, data_ref.as_deref(), mode, uid, gid) {
                Ok(id) => (
                    0,
                    id as u64,
                    node_reply(engine, id),
                    vec![Event::Entry { parent, name }],
                ),
                Err(e) => bail!(e),
            }
        }
        M_SYMLINK => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let target = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let uid = proto::read_u32(body, &mut i).unwrap_or(0);
            let gid = proto::read_u32(body, &mut i).unwrap_or(0);
            let name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            match engine.create_symlink(parent, &name, &target, uid, gid) {
                Ok(id) => (
                    0,
                    id as u64,
                    node_reply(engine, id),
                    vec![Event::Entry { parent, name }],
                ),
                Err(e) => bail!(e),
            }
        }
        M_LINK => {
            let src_ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let new_parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let new_name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            match engine.link_node(src_ino, new_parent, &new_name) {
                Ok(id) => (
                    0,
                    id as u64,
                    Vec::new(),
                    vec![
                        Event::Entry {
                            parent: new_parent,
                            name: new_name,
                        },
                        Event::Inode { ino: src_ino },
                    ],
                ),
                Err(e) => bail!(e),
            }
        }
        M_UNLINK => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            match engine.unlink(parent, &name) {
                Ok(gc) => {
                    let mut d = Vec::new();
                    if let Some(k) = gc {
                        proto::put_key(&mut d, &k);
                    }
                    (0, 0, d, vec![Event::Entry { parent, name }])
                }
                Err(e) => bail!(e),
            }
        }
        M_RENAME => {
            let parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let new_parent = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let new_name = match proto::get_key(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            // Trailing RENAME_NOREPLACE flag byte; absent (older client) => 0.
            let noreplace = body.get(i).copied().unwrap_or(0) != 0;
            match engine.rename(parent, &name, new_parent, &new_name, noreplace) {
                Ok(gc) => {
                    let mut d = Vec::new();
                    if let Some(k) = gc {
                        proto::put_key(&mut d, &k);
                    }
                    (
                        0,
                        0,
                        d,
                        vec![
                            Event::Entry { parent, name },
                            Event::Entry {
                                parent: new_parent,
                                name: new_name,
                            },
                        ],
                    )
                }
                Err(e) => bail!(e),
            }
        }
        M_SETMODE => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let mode = proto::read_u32(body, &mut i).unwrap_or(0);
            engine.set_mode(ino, mode);
            (0, 0, Vec::new(), inode_change_events(engine, ino))
        }
        M_SETUIDGID => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let uid = proto::read_u32(body, &mut i).unwrap_or(0);
            let gid = proto::read_u32(body, &mut i).unwrap_or(0);
            engine.set_uid_gid(ino, uid, gid);
            (0, 0, Vec::new(), inode_change_events(engine, ino))
        }
        M_SETTIMES => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let atime = get_opt_i64(body, &mut i).unwrap_or(None);
            let mtime = get_opt_i64(body, &mut i).unwrap_or(None);
            engine.set_times(ino, atime, mtime);
            (0, 0, Vec::new(), inode_change_events(engine, ino))
        }
        M_TOUCH => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            engine.touch_mtime(ino);
            (0, 0, Vec::new(), inode_change_events(engine, ino))
        }
        M_SETLK => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let owner = proto::read_u64(body, &mut i).unwrap_or(0);
            let start = proto::read_u64(body, &mut i).unwrap_or(0);
            let end = proto::read_u64(body, &mut i).unwrap_or(u64::MAX);
            let ty =
                LockType::from_u8(get_u8(body, &mut i).unwrap_or(2)).unwrap_or(LockType::Unlock);
            let pid = proto::read_u32(body, &mut i).unwrap_or(0);
            let sid = proto::read_u64(body, &mut i).unwrap_or(0);
            match engine.lock_op(ino, owner, start, end, ty, pid, sid) {
                Ok(None) => (0, 0, Vec::new(), Vec::new()),
                Ok(Some(c)) => {
                    let mut d = Vec::new();
                    encode_lock_conflict(&c, &mut d);
                    (0, 1, d, Vec::new())
                }
                Err(e) => (err_code(&e), 0, Vec::new(), Vec::new()),
            }
        }
        M_GETLK => {
            let ino = match get_i64(body, &mut i) {
                Ok(v) => v,
                Err(_) => return (E_DB, 0, Vec::new(), Vec::new()),
            };
            let owner = proto::read_u64(body, &mut i).unwrap_or(0);
            let start = proto::read_u64(body, &mut i).unwrap_or(0);
            let end = proto::read_u64(body, &mut i).unwrap_or(u64::MAX);
            let ty = LockType::from_u8(get_u8(body, &mut i).unwrap_or(0)).unwrap_or(LockType::Read);
            match engine.get_lock(ino, owner, start, end, ty) {
                None => (0, 0, Vec::new(), Vec::new()),
                Some(c) => {
                    let mut d = Vec::new();
                    encode_lock_conflict(&c, &mut d);
                    (0, 1, d, Vec::new())
                }
            }
        }
        M_RELEASE_LOCKS => {
            let owner = proto::read_u64(body, &mut i).unwrap_or(0);
            engine.release_locks_of_owner(owner);
            (0, 0, Vec::new(), Vec::new())
        }
        M_RENEW => {
            let sid = proto::read_u64(body, &mut i).unwrap_or(0);
            engine.renew_locks(sid);
            (0, 0, Vec::new(), Vec::new())
        }
        M_TREE_DUMP => {
            let entries = engine.dump_tree();
            let mut d = Vec::with_capacity(4 + entries.len() * 60);
            proto::put_u32(&mut d, entries.len() as u32);
            for (id, pid, name, is_dir, data_ref) in &entries {
                d.extend_from_slice(&id.to_be_bytes());
                d.extend_from_slice(&pid.to_be_bytes());
                proto::put_key(&mut d, name);
                d.push(if *is_dir { 1 } else { 0 });
                proto::put_key(&mut d, data_ref.as_deref().unwrap_or(""));
            }
            (0, 0, d, Vec::new())
        }
        _ => (E_DB, 0, Vec::new(), Vec::new()),
    }
}

// ===================== client: invalidation listener =======================

/// Open a dedicated event-subscription connection: run `M_OPEN` + `M_SUBSCRIBE`
/// and return a socket the caller only *reads* — the server pushes invalidation
/// frames for every mutating op another client of this view performs. Public so
/// a test can attach a raw subscriber without a FUSE session.
///
/// `addr` may be a comma-separated failover list; each address is tried in order
/// and the first successful subscription is returned (a token rejection is fatal
/// and not retried against a backup). Used by the mount's listener thread so
/// invalidation pushes keep flowing after a failover.
pub fn open_event_stream(addr: &str, view: &str, token: &str, uid: u32) -> io::Result<TcpStream> {
    open_event_stream_keyed(addr, view, token, uid, "")
}

/// Like [`open_event_stream`], but presents `api_key` on the `M_OPEN`
/// handshake — what a `meta-server --require-api-key` demands, so the mount's
/// invalidation subscription carries the same credential as its work sockets.
///
/// The walk is the sharded one: an `E_SHARD` answer names the instance that
/// serves this view, so that address goes on the FRONT of the list and the
/// subscription is established THERE, bounded by [`SHARD_FOLLOW_MAX`] and an
/// already-asked check exactly like [`RemoteMeta::connect_fresh`]. This matters
/// because the event stream is a THIRD `M_OPEN` for the same view: without the
/// follow, a mount whose work sockets had been redirected to the home instance
/// would keep its cache-coherence stream on the non-home one, so peer writes
/// never arrive and the kernel cache silently rots while every op still reads
/// the right tree — the worst possible coherence failure, because it is invisible.
pub fn open_event_stream_keyed(
    addr: &str,
    view: &str,
    token: &str,
    uid: u32,
    api_key: &str,
) -> io::Result<TcpStream> {
    let mut queue: Vec<String> = split_addrs(addr);
    let mut tried: Vec<String> = Vec::new();
    let mut follows = 0usize;
    let mut last = io::Error::new(io::ErrorKind::ConnectionRefused, "no meta addr");
    while !queue.is_empty() {
        let a = queue.remove(0);
        // Cycle guard: a placement table whose rows point at each other can name
        // an address this dial already asked, and re-asking it would spin.
        if tried.iter().any(|t| t == &a) {
            // Name the disagreement, as the work-socket walk does: a
            // redirect-only queue would otherwise report the generic
            // "no meta addr" and leave the operator hunting for a dead socket.
            if follows > 0 {
                last = io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "meta-server shard placement for view '{view}' points back at {a}, \
                         which this event stream already asked — the placement rows and the \
                         ring disagree"
                    ),
                );
            }
            continue;
        }
        tried.push(a.clone());
        match try_open_event_stream(&a, view, token, uid, api_key) {
            Ok(EventStreamDial::Live(s)) => return Ok(s),
            Ok(EventStreamDial::Home(home)) => {
                if home.is_empty() || home.len() > 255 {
                    last = io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("meta-server {a} redirected this event stream to an \
                                 unreadable address"),
                    );
                    continue;
                }
                if follows >= SHARD_FOLLOW_MAX {
                    last = io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "meta-server {a} redirected this event stream to {home}, but it had \
                             already followed {follows} redirects — the shard placement rows \
                             disagree with the ring"
                        ),
                    );
                    continue;
                }
                follows += 1;
                crate::stats::count(crate::stats::Counter::ShardRedirect, 1);
                // A ring member may be an HA PAIR (`prim+stby`), so the redirect
                // can name several roles in the operator's preferred order: splice
                // them in front, in order, without re-asking a tried address.
                let parts: Vec<String> = home
                    .split('+')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                for p in parts.iter().rev() {
                    if tried.iter().any(|t| t == p) {
                        // The row points back at a node this dial already asked.
                        // That IS the failure, so it is named as one rather than
                        // leaving the generic "no meta addr" behind when the
                        // queue happens to run empty.
                        last = io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!(
                                "meta-server shard placement for view '{view}' points back at \
                                 {p}, which this event stream already asked — the placement \
                                 rows and the ring disagree"
                            ),
                        );
                        continue;
                    }
                    if !queue.iter().any(|q| q == p) {
                        queue.insert(0, p.clone());
                    }
                }
            }
            // A rejected credential is a config error on every node; don't rotate.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// What dialing one meta-server for an invalidation stream can produce.
enum EventStreamDial {
    /// A socket already past `M_OPEN` + `M_SUBSCRIBE`, ready to be read.
    Live(TcpStream),
    /// `E_SHARD`: this instance does not serve the view, and this is the home
    /// address it told us to ask instead (an HA pair arrives as `a+b`).
    Home(String),
}

fn try_open_event_stream(
    addr: &str,
    view: &str,
    token: &str,
    uid: u32,
    api_key: &str,
) -> io::Result<EventStreamDial> {
    let mut s = TcpStream::connect(addr)?;
    s.set_read_timeout(None)?; // block waiting for pushed events
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    s.set_nodelay(true)?;
    // The blocking event wait has NO read timeout by design; keepalive is what
    // turns a vanished network (no FIN/RST) into a read error ~2 min later, so
    // the listener thread exits and its reconnect loop can restore pushes —
    // without this, a silently dead link pins the mount's invalidations forever.
    crate::remote::enable_tcp_keepalive(&s);
    let mut body = Vec::new();
    proto::put_key(&mut body, view);
    proto::put_key(&mut body, token);
    proto::put_u32(&mut body, uid);
    proto::put_key(&mut body, api_key);
    proto::send_request(&mut s, M_OPEN, &body)?;
    let (st, _, reason) = proto::recv_response(&mut s)?;
    if st == E_AUTH {
        // The server states the cause in the payload (an old one sends none).
        let why = if reason.is_empty() {
            "meta-server rejected the access token".to_string()
        } else {
            String::from_utf8_lossy(&reason).into_owned()
        };
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
    }
    if st == E_SHARD {
        // The entry point does not serve this view and said so with the address
        // that does; the caller dials it. Same code, same handling as the mount's
        // work sockets — one mechanism, three consumers of `M_OPEN`.
        return Ok(EventStreamDial::Home(
            String::from_utf8_lossy(&reason).trim().to_string(),
        ));
    }
    if st != 0 {
        // Any other refusal arrives with the reason the server's gate wrote.
        // Forwarding it beats the bare EIO that used to make a refused view and a
        // dead socket indistinguishable in the mount's log.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            subscription_refusal(addr, &reason, st),
        ));
    }
    proto::send_request(&mut s, M_SUBSCRIBE, &[])?;
    let (ack, _, reason) = proto::recv_response(&mut s)?;
    if ack != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            subscription_refusal(addr, &reason, ack),
        ));
    }
    Ok(EventStreamDial::Live(s))
}

/// The text of a refused `M_OPEN`/`M_SUBSCRIBE` for an event stream: the
/// server's own words when it had some, the errno when it was silent.
fn subscription_refusal(addr: &str, reason: &[u8], errno: i32) -> String {
    if reason.is_empty() {
        format!("meta-server {addr} refused the invalidation subscription (errno {errno})")
    } else {
        String::from_utf8_lossy(reason).into_owned()
    }
}

// Split a `--meta-server` value into a failover address list. Lives in the client
// half (`super::split_addrs`, always compiled); re-exported here via
// `use super::*;` so the meta-server failover paths keep calling it.

/// Keep this mount's kernel cache coherent with peers WITHOUT `--no-cache`: connect
/// an event stream to the meta-server and translate each pushed frame into a
/// [`Notifier`] call (`inval_entry` / `inval_inode`), so a peer's create/delete/
/// rename and even an overwrite of an already-cached file become visible right
/// away. Reconnects with a small bounded backoff across a server restart; stops
/// permanently only on a fatal token rejection. Spawned by the mount process for
/// `--meta-server` mounts; abandoned harmlessly when the process exits at unmount.
///
/// `display`: when the client wraps its provider in a local `LayoutMeta` lens
/// (`--layout FILE`), passing it here lets the listener ALSO translate
/// source-coordinate events into display coordinates (inval_entry + inval_inode
/// at the synthesized parent), narrowing the staleness window for relocated
/// entries from the attr-TTL (~2s) to sub-ms.
///
/// The reconnect shape is the observable one. This loop used to sleep 300 ms and
/// retry forever in silence, so a mount whose invalidations had died an hour ago
/// was indistinguishable from a healthy one in the log; it now backs off
/// (300 ms → 5 s), prints the cause on the first failure of a streak and every
/// 20th after that, says so out loud when a session recovers and drops again,
/// and counts every attempt in `invalidation stream reconnects`. A streak that
/// never ends is therefore visible as a rate instead of as nothing at all.
#[cfg(feature = "native")]
pub fn spawn_invalidation_listener(
    addr: &str,
    view: &str,
    token: &str,
    api_key: &str,
    uid: u32,
    notifier: Notifier,
    display: Option<Arc<dyn MetaProvider>>,
) -> thread::JoinHandle<()> {
    let addr = addr.to_string();
    let view = view.to_string();
    let token = token.to_string();
    let api_key = api_key.to_string();
    thread::spawn(move || {
        // Failures in a row since the last session that lasted long enough to
        // count as a recovery; drives both the backoff and the log cadence.
        let mut streak = 0u32;
        loop {
            let opened = std::time::Instant::now();
            let err = match run_event_stream(
                &addr,
                &view,
                &token,
                &api_key,
                uid,
                &notifier,
                display.as_ref(),
            ) {
                // A rejected credential can't be fixed by retrying. If this mount was
                // already serving, the refusal means its key was revoked (or the
                // server was reconfigured under it) — the same auth LOSS the work
                // connections report, so ask for the same clean unmount instead of
                // silently keeping a keyless mount alive with no invalidations.
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    crate::remote::signal_auth_loss(&e.to_string());
                    eprintln!("invalidation listener stopped: {e}");
                    return;
                }
                Err(e) => Some(e),
                // `run_event_stream` only returns Ok if the push read loop ends
                // cleanly, which an EOF-erroring socket never does; handled as a
                // drop anyway so a future early-return cannot stall the stream.
                Ok(()) => None,
            };
            // A session that held >= 30 s was a working stream that later died — a
            // server restart, not a failure loop — so the streak restarts and the
            // operator sees one line naming the recovery instead of a doubling
            // backoff measured against a mount that had been streaming fine.
            if opened.elapsed() >= Duration::from_secs(30) && streak > 0 {
                if let Some(e) = &err {
                    eprintln!(
                        "invalidation listener: view '{view}' streamed for {} s before dropping \
                         again ({e})",
                        opened.elapsed().as_secs()
                    );
                }
                streak = 0;
            }
            let nap = event_stream_backoff(streak);
            streak += 1;
            crate::stats::count(crate::stats::Counter::EventStreamRetry, 1);
            if streak == 1 || streak.is_multiple_of(20) {
                match &err {
                    Some(e) => eprintln!(
                        "invalidation listener: view '{view}' has no invalidation stream ({e}); \
                         reconnect #{streak} in {} ms",
                        nap.as_millis()
                    ),
                    None => eprintln!(
                        "invalidation listener: view '{view}' event stream closed; reconnect \
                         #{streak} in {} ms",
                        nap.as_millis()
                    ),
                }
            }
            thread::sleep(nap);
        }
    })
}

/// Reconnect backoff for the invalidation listener: 300 ms, doubling, capped at
/// 5 s. The floor is what keeps a meta-server RESTART (sub-second, the common
/// case) down to one reconnect; the cap is what keeps a permanently refused view
/// from burning a socket per 300 ms for the life of the mount.
#[cfg(feature = "native")]
fn event_stream_backoff(streak: u32) -> Duration {
    Duration::from_millis((300u64 << streak.min(5)).min(5_000))
}

#[cfg(feature = "native")]
fn run_event_stream(
    addr: &str,
    view: &str,
    token: &str,
    api_key: &str,
    uid: u32,
    notifier: &Notifier,
    display: Option<&Arc<dyn MetaProvider>>,
) -> io::Result<()> {
    let mut s = open_event_stream_keyed(addr, view, token, uid, api_key)?;
    loop {
        let (kind, val, data) = proto::recv_response(&mut s)?;
        match kind {
            EV_ENTRY => {
                let mut i = 0usize;
                if let Ok(name) = proto::get_key(&data, &mut i) {
                    // A missing/already-evicted entry is harmless; ignore errors.
                    let _ = notifier.inval_entry(INodeNo(val), OsStr::new(&name));
                    // Display-coordinate enrichment for local-lens mounts:
                    if let Some(prov) = display {
                        // Whoever's listing changed, the materialized rows for
                        // it are now wrong — the kernel is told, the provider
                        // must be told too (a lens caches its own shaping).
                        prov.flush_listing(val as i64);
                        for (p, dn) in prov.display_targets(val as i64, &name) {
                            let _ = notifier.inval_entry(INodeNo(p as u64), OsStr::new(&dn));
                            let _ = notifier.inval_inode(INodeNo(p as u64), 0, -1);
                            prov.flush_listing(p);
                        }
                    }
                }
            }
            EV_INODE => {
                // offset 0, len -1 => invalidate the whole inode (attrs + pages),
                // so a peer's write to a file we have open is seen on next read.
                let _ = notifier.inval_inode(INodeNo(val), 0, -1);
                // The server sends this for a display parent whose listing a
                // relocated entry just changed; a provider caching listings has
                // to drop the same rows the kernel just forgot.
                if let Some(prov) = display {
                    prov.flush_listing(val as i64);
                }
            }
            _ => {}
        }
    }
}

/// [`ha_tests::test_rt`] plus a clone of its stop handle, for the sibling module
/// that has to be able to bring a plane down.
///
/// `MetaRuntime::stop` is private to this module, so the clone can only be handed
/// out from here; naming the runtime builder itself (`ha_tests` is private) would
/// not reach [`super::epoll`] anyway. The shape is the one the in-module tests
/// use — empty tree dir, SQLite store, no HA, eviction off — so a plane test does
/// not grow a second copy of it that can drift.
#[cfg(test)]
pub(super) fn test_rt_stoppable(base: &std::path::Path) -> (MetaRuntime, ServerStop) {
    let rt = ha_tests::test_rt(base, None, None, None, false);
    let stop = rt.stop.clone();
    (rt, stop)
}

#[cfg(test)]
mod ha_tests {
    use super::*;

    #[test]
    fn forward_event_codec_roundtrips() {
        // A forwarded batch must decode to the identical events on the standby,
        // preserving Entry(parent,name) and Inode(ino) payloads.
        let events = vec![
            Event::Entry {
                parent: 1,
                name: "alpha.txt".to_string(),
            },
            Event::Inode { ino: 42 },
            Event::Entry {
                parent: 7,
                name: "dir/sub".to_string(),
            },
        ];
        let mut body = Vec::new();
        proto::put_key(&mut body, "alice");
        put_events(&mut body, &events);
        let mut i = 0usize;
        let view = proto::get_key(&body, &mut i).unwrap();
        let back = events_from(&body, &mut i).unwrap();
        assert_eq!(view, "alice");
        assert_eq!(back.len(), 3);
        match (&back[0], &back[2]) {
            (
                Event::Entry {
                    parent: p1,
                    name: n1,
                },
                Event::Entry {
                    parent: p2,
                    name: n2,
                },
            ) => {
                assert_eq!((*p1, n1.as_str()), (1, "alpha.txt"));
                assert_eq!((*p2, n2.as_str()), (7, "dir/sub"));
            }
            _ => panic!("entry events did not round-trip"),
        }
        match &back[1] {
            Event::Inode { ino } => assert_eq!(*ino, 42),
            _ => panic!("inode event did not round-trip"),
        }
    }

    /// The control channel used to take the OP CODE as an identity: whoever could
    /// dial the port was the peer, and `handle_meta_conn` says so out loud. With
    /// `--ha-peer-key` set, a frame that cannot prove the key is refused before a
    /// single field of it is read — the standby's epoch bump is exactly what an
    /// attacker would use to strand a promotion, and `M_PUSH` renames view dbs.
    #[test]
    fn an_unauthenticated_control_frame_moves_no_state() {
        let dir = tempfile::Builder::new()
            .prefix("ha_peer_mac_")
            .tempdir()
            .unwrap();
        let ha = HaState::new(Role::Standby);
        let mut rt = test_rt(
            dir.path(),
            Some(ha.clone()),
            Some("127.0.0.1:1".into()),
            None,
            false,
        );
        let key = Some(crate::crypto::hmac_sha256(b"key-a", HA_PEER_MAC_DOMAIN));
        rt.ha_peer_key = key;

        // A forged heartbeat claiming a huge epoch. On the old gate the standby
        // adopted it as its own floor (`sender_epoch > my_epoch`) and pushed its
        // promotion candidate above a real primary's.
        let mut forged = Vec::new();
        put_i64(&mut forged, 99);
        let mut sink = Vec::new();
        let keep = control_step(&mut sink, &rt, &ha, M_PING, &forged).expect("step");
        assert!(!keep, "a refused frame must end the connection");
        assert_eq!(
            ha.epoch.load(Ordering::SeqCst),
            0,
            "an unauthenticated heartbeat must not raise the epoch"
        );
        let (st, _, data) = proto::recv_response(&mut &sink[..]).expect("reply");
        assert_eq!(st, E_AUTH, "a refusal must be an auth status, got {st}");
        assert!(
            String::from_utf8_lossy(&data).contains("authentication"),
            "the refusal must say why: {data:?}"
        );

        // The same bytes, sealed by the real peer: accepted, and the epoch moves.
        let sealed = peer_seal(&key, M_PING, &forged);
        let mut sink = Vec::new();
        assert!(
            control_step(&mut sink, &rt, &ha, M_PING, &sealed).expect("sealed step"),
            "a sealed heartbeat keeps the connection"
        );
        assert_eq!(
            ha.epoch.load(Ordering::SeqCst),
            99,
            "the peer speaking is still the peer"
        );
        let (st, _, _) = proto::recv_response(&mut &sink[..]).expect("reply");
        assert_eq!(st, 0);

        // Op-bound: a tag taken out of a heartbeat must not authorize a snapshot
        // install over the same bytes.
        let mut sink = Vec::new();
        let keep = control_step(&mut sink, &rt, &ha, M_PUSH, &sealed).expect("step");
        assert!(
            !keep,
            "a M_PING tag must not authorize a M_PUSH of the same body"
        );
        assert_eq!(proto::recv_response(&mut &sink[..]).expect("reply").0, E_AUTH);
    }

    /// `--ha-peer-key` unset keeps the old shape byte-for-byte: an untagged frame
    /// is still honored. Half of this fix is not breaking a pair that upgrades one
    /// node at a time — the enforcement is opt-in on BOTH sides, and the start-up
    /// banner (`serve()`) is what tells the operator the channel is open.
    #[test]
    fn an_unconfigured_peer_key_changes_nothing() {
        let dir = tempfile::Builder::new()
            .prefix("ha_peer_off_")
            .tempdir()
            .unwrap();
        let ha = HaState::new(Role::Standby);
        let rt = test_rt(
            dir.path(),
            Some(ha.clone()),
            Some("127.0.0.1:1".into()),
            None,
            false,
        );
        assert!(rt.ha_peer_key.is_none());
        let mut hb = Vec::new();
        put_i64(&mut hb, 7);
        let mut sink = Vec::new();
        assert!(control_step(&mut sink, &rt, &ha, M_PING, &hb).expect("step"));
        assert_eq!(ha.epoch.load(Ordering::SeqCst), 7);
        assert_eq!(proto::recv_response(&mut &sink[..]).expect("reply").0, 0);
    }

    /// The tag itself: round-trips, and refuses a wrong key, a flipped body byte,
    /// a truncated frame and an empty one. `peer_verify` returning `None` is the
    /// ONLY failure channel — there is no "partially checked" body to act on.
    #[test]
    fn peer_tags_seal_verify_and_reject_tampering() {
        let a = Some(crate::crypto::hmac_sha256(b"key-a", HA_PEER_MAC_DOMAIN));
        let b = Some(crate::crypto::hmac_sha256(b"key-b", HA_PEER_MAC_DOMAIN));
        let body: Vec<u8> = vec![1, 2, 3, 4, 5];
        let sealed = peer_seal(&a, M_FORWARD, &body);
        assert_eq!(sealed.len(), body.len() + HA_PEER_MAC_LEN);
        assert_eq!(peer_verify(&a, M_FORWARD, &sealed).expect("valid"), &body[..]);
        // wrong key
        assert_eq!(peer_verify(&b, M_FORWARD, &sealed), None);
        // wrong op (the tag covers `op || body`)
        assert_eq!(peer_verify(&a, M_PUSH, &sealed), None);
        // tampered payload
        let mut cut = sealed.clone();
        cut[0] ^= 0x80;
        assert_eq!(peer_verify(&a, M_FORWARD, &cut), None);
        // tampered tag
        let mut cut = sealed.clone();
        let n = cut.len();
        cut[n - 1] ^= 0x01;
        assert_eq!(peer_verify(&a, M_FORWARD, &cut), None);
        // truncated / empty / bare-tag body: refused, never a panic on the subtract
        assert_eq!(peer_verify(&a, M_FORWARD, &sealed[..body.len()]), None);
        assert_eq!(peer_verify(&a, M_FORWARD, &[]), None);
        assert_eq!(peer_verify(&a, M_FORWARD, &[0u8; HA_PEER_MAC_LEN - 1]), None);
        // a valid tag over an EMPTY payload is still a valid frame (no body to hold)
        let nothing: [u8; 0] = [];
        let empty = peer_seal(&a, M_PING, &nothing);
        assert_eq!(
            peer_verify(&a, M_PING, &empty).expect("empty payload"),
            &nothing[..]
        );
        // off mode passes anything through, untagged
        assert_eq!(peer_verify(&None, M_PING, &body).expect("unconfigured"), &body[..]);
        assert_eq!(peer_seal(&None, M_PING, &body), body);
    }

    /// Layout v3 `M_PUSH`: the rel field rides between the view name and the
    /// image, and a receiver must survive BOTH framings — a v3 peer's rel, and
    /// an old peer whose first snapshot bytes would decode as a nonsense
    /// "key" that fails `valid_push_rel` and falls back to name-only install.
    #[test]
    fn push_frames_parse_with_and_without_a_family_rel() {
        let image: Vec<u8> = b"SQLite format 3\x00rest of a plausible snapshot".to_vec();
        // v3 nested frame: rel "team/lab"
        let mut body = Vec::new();
        proto::put_key(&mut body, "lab");
        proto::put_key(&mut body, "team/lab");
        body.extend_from_slice(&image);
        let mut i = 0usize;
        let view = proto::get_key(&body, &mut i).unwrap();
        let mut j = i;
        let rel = match proto::get_key(&body, &mut j) {
            Ok(r) if valid_push_rel(&view, &r) => {
                i = j;
                Some(r)
            }
            _ => None,
        };
        assert_eq!((view.as_str(), rel.as_deref()), ("lab", Some("team/lab")));
        assert_eq!(&body[i..], &image[..]);
        // old frame: no rel — the image's leading bytes must NOT be consumed
        let mut body = Vec::new();
        proto::put_key(&mut body, "team");
        body.extend_from_slice(&image);
        let mut i = 0usize;
        let view = proto::get_key(&body, &mut i).unwrap();
        let mut j = i;
        let rel = match proto::get_key(&body, &mut j) {
            Ok(r) if valid_push_rel(&view, &r) => {
                i = j;
                Some(r)
            }
            _ => None,
        };
        assert_eq!(rel, None);
        assert_eq!(&body[i..], &image[..], "the whole image survives untouched");
        // rel gate: escape shapes and wrong last segments die
        assert!(valid_push_rel("lab", ""));
        assert!(valid_push_rel("lab", "team/lab"));
        assert!(valid_push_rel("lab", "team/forks/lab"));
        assert!(!valid_push_rel("lab", "team"));
        assert!(!valid_push_rel("lab", "../lab"));
        assert!(!valid_push_rel("lab", "_control/lab"));
        assert!(!valid_push_rel("lab", "views/lab"));
        assert!(!valid_push_rel("lab", "team//lab"));
        assert!(!valid_push_rel("lab", "/lab"));
    }

    #[test]
    fn write_ops_are_gated_reads_are_not() {
        // The standby's read-only gate keys off exactly this classification.
        for op in [
            M_CREATE,
            M_SYMLINK,
            M_LINK,
            M_UNLINK,
            M_RENAME,
            M_SETMODE,
            M_SETUIDGID,
            M_SETTIMES,
            M_TOUCH,
        ] {
            assert!(is_write_op(op), "op {op} must be write-intent");
        }
        for op in [
            M_OPEN,
            M_LOOKUP,
            M_GETATTR,
            M_READDIR,
            M_READDIRP,
            M_SUBSCRIBE,
            M_PING,
            M_PUSH,
            M_FORWARD,
        ] {
            assert!(!is_write_op(op), "op {op} must not be write-intent");
        }
    }

    #[test]
    fn remote_client_pages_through_m_readdirp_when_the_server_supports_it() {
        // End-to-end proof of the RPC paging path: a client mounting a
        // SQLite-backed server sees the M_READDIRP capability in the M_OPEN ack
        // (`supports_paged_readdir()` -> READDIRPLUS is then offered), and its
        // paged readdir stitches back into the exact full listing.
        use crate::meta::ROOT_INO;

        let dir = tempfile::Builder::new()
            .prefix("yf_pagedir_")
            .tempdir()
            .unwrap();
        let base = dir.path().to_path_buf();
        // Views are explicit: provision the one this test mounts.
        drop(MetaStore::open_sqlite(&base, "alice", false).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || serve_on_meta_auth(listener, base, ""));

        let meta = RemoteMeta::new(&addr, "alice").expect("handshake with a live server");
        assert!(
            meta.supports_paged_readdir(),
            "a SQLite-backed server advertises store-level paging"
        );

        let n = 7;
        for i in 0..n {
            meta.create_node(ROOT_INO, &format!("f{i}"), false, None, 0o644, 0, 0)
                .expect("create through the RPC path");
        }
        let full: Vec<String> = meta.readdir(ROOT_INO).into_iter().map(|x| x.name).collect();
        assert_eq!(full.len(), n as usize, "all entries listed");

        let mut stitched = Vec::new();
        let mut off = 0usize;
        loop {
            let page = meta.readdir_page(ROOT_INO, off, 3);
            if page.is_empty() {
                break;
            }
            stitched.extend(page.into_iter().map(|x| x.name));
            off += 3;
        }
        assert_eq!(
            stitched, full,
            "M_READDIRP pages must equal the full readdir"
        );
    }

    #[test]
    fn create_and_symlink_replies_carry_the_row_in_one_round_trip() {
        // The FUSE layer needs the entry attributes immediately after a create.
        // The server now ships the row it just wrote inside the CREATE/MKDIR/
        // SYMLINK reply, so the client needs no follow-up GETATTR — a create
        // used to cost three metadata round trips, two after this (USAGE §4.1.1).
        // This pins both the payload and the client's decoding of it.
        use crate::meta::{NodeKind, ROOT_INO};

        let dir = tempfile::Builder::new()
            .prefix("yf_createattr_")
            .tempdir()
            .unwrap();
        let base = dir.path().to_path_buf();
        drop(MetaStore::open_sqlite(&base, "alice", false).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || serve_on_meta_auth(listener, base, ""));

        let meta = RemoteMeta::new(&addr, "alice").expect("handshake with a live server");

        let d = meta
            .create_node_with_attr(ROOT_INO, "d", true, None, 0o750, 12, 34)
            .expect("mkdir reply carries the row");
        assert_eq!(d.name, "d");
        assert_eq!(d.kind, NodeKind::Dir);
        assert_eq!(d.mode & 0o777, 0o750, "mode must survive the reply");
        assert_eq!((d.uid, d.gid), (12, 34));

        let f = meta
            .create_node_with_attr(d.id, "f", false, None, 0o640, 12, 34)
            .expect("create reply carries the row");
        assert_eq!(f.parent_id, d.id);
        assert_eq!(f.kind, NodeKind::Regular);
        assert_eq!(f.mode & 0o777, 0o640);

        let l = meta
            .create_symlink_with_attr(d.id, "l", "f", 12, 34)
            .expect("symlink reply carries the row");
        assert_eq!(l.kind, NodeKind::Symlink);
        assert_eq!(l.link_target.as_deref(), Some("f"));

        // What the reply claimed must be what the store holds: a reply-only
        // attribute would be worse than the extra round trip it replaced.
        let stored = meta.getattr(l.id).expect("row exists");
        assert_eq!(stored.name, "l");
        assert_eq!(stored.ctime, l.ctime);
        assert_eq!(stored.mode, l.mode);
    }

    #[test]
    fn fenced_for_write_demotes_on_higher_witness_epoch() {
        // Zero-window fencing: a primary that has been fenced at the arbiter (a
        // peer promoted past it) must refuse its very NEXT write instead of
        // serving writes until the async replicator notices (<= REPL_INTERVAL).
        use crate::backend::{self, StorageBackend};
        use crate::remote::server::{serve_on_auth, Fence};

        let dir = tempfile::Builder::new()
            .prefix("yf_fencewt_")
            .tempdir()
            .unwrap();
        let backend: Arc<dyn StorageBackend> = Arc::from(backend::open_local(dir.path()).unwrap());
        let fence = Arc::new(Fence::new_in_memory());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let waddr = listener.local_addr().unwrap().to_string();
        let f = fence.clone();
        std::thread::spawn(move || serve_on_auth(listener, backend, "", f));
        // Wait for the witness to accept (single-connect client, no retry inside).
        for _ in 0..50 {
            if TcpStream::connect(&waddr).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        let ha = HaState::new(Role::Primary);
        ha.epoch.store(5, Ordering::SeqCst);
        let rt = Arc::new(MetaRuntime {
            base: dir.path().to_path_buf(),
            stop: ServerStop::never(),
            token: String::new(),
            data_access_key: None,
            data_access_ttl: 0,
            keys: None,
            cache: Arc::new(Mutex::new(HashMap::new())),
            views: Arc::new(Mutex::new(HashMap::new())),
            bases: Arc::new(Mutex::new(HashMap::new())),
            defs: Arc::new(Mutex::new(HashMap::new())),
            control: crate::mcp::file_control_store(dir.path()),
            subs: Arc::new(Mutex::new(HashMap::new())),
            ha: Some(ha.clone()),
            peer: Some("127.0.0.1:1".to_string()),
            forward: Mutex::new(Vec::new()),
            sync_repl: false,
            standby_push: Mutex::new(()),
            witness: Some(waddr),
            ha_peer_key: None,
            store: StoreKind::Sqlite,
            engine_idle_ms: 0,
            audit_retention: Mutex::new(None),
            ctl_keys: None,
            web_auth: None,
            xfer_owner: Mutex::new(HashMap::new()),
            shard: None,
            sweep: SweepStats::default(),
        });

        // Witness holds nothing above our epoch: the first proof grants a lease
        // and we keep authority, staying Primary.
        assert!(
            !rt.fenced_for_write(),
            "a still-authoritative primary must not self-fence"
        );
        assert_eq!(ha.role(), Role::Primary);
        assert!(
            ha.lease_valid(),
            "a successful proof establishes a live lease"
        );

        // With a live lease the next write is admitted from the LOCAL fast path —
        // no arbiter round-trip, because the witness cannot have handed the lease
        // to a peer while ours is live (non-overlap is the arbiter's guarantee).
        assert!(
            !rt.fenced_for_write(),
            "a live lease admits writes without re-proving at the arbiter"
        );

        // Model a real failover: a peer can only take the token AFTER our lease
        // lapses. Expire our lease, then fold a higher epoch at the arbiter as a
        // promoted peer would on the now-vacant field.
        ha.lease_clear();
        fence.claim(9);

        // The very next write must re-prove, see the higher epoch, demote us, and
        // adopt it so our own future candidate claims stay monotonic.
        assert!(
            rt.fenced_for_write(),
            "an expired lease forces re-proof, which must fence a higher witness epoch"
        );
        assert_eq!(
            ha.role(),
            Role::Standby,
            "fence must demote to standby immediately"
        );
        assert_eq!(
            ha.epoch.load(Ordering::SeqCst),
            9,
            "must adopt the witness epoch"
        );
    }

    /// A `MetaRuntime` shaped like one half of an HA pair over an empty tree dir,
    /// for the tests that exercise the WRITE-PATH blocking surface (arbiter proof,
    /// sync-repl push slot) rather than the metadata itself. `pub(super)` because
    /// [`super::shard_report_tests`] builds the same shape to exercise a control
    /// store read.
    pub(super) fn test_rt(
        base: &std::path::Path,
        ha: Option<Arc<HaState>>,
        peer: Option<String>,
        witness: Option<String>,
        sync_repl: bool,
    ) -> MetaRuntime {
        MetaRuntime {
            base: base.to_path_buf(),
            stop: ServerStop::never(),
            token: String::new(),
            data_access_key: None,
            data_access_ttl: 0,
            keys: None,
            cache: Arc::new(Mutex::new(HashMap::new())),
            views: Arc::new(Mutex::new(HashMap::new())),
            bases: Arc::new(Mutex::new(HashMap::new())),
            defs: Arc::new(Mutex::new(HashMap::new())),
            control: crate::mcp::file_control_store(base),
            subs: Arc::new(Mutex::new(HashMap::new())),
            ha,
            peer,
            forward: Mutex::new(Vec::new()),
            sync_repl,
            standby_push: Mutex::new(()),
            witness,
            ha_peer_key: None,
            store: StoreKind::Sqlite,
            engine_idle_ms: 0,
            audit_retention: Mutex::new(None),
            ctl_keys: None,
            web_auth: None,
            xfer_owner: Mutex::new(HashMap::new()),
            shard: None,
            sweep: SweepStats::default(),
        }
    }

    #[test]
    fn witness_quorum_decides_before_the_slowest_arbiter_answers() {
        // A re-proof runs on a meta WORKER, so its wall clock is the budget that
        // matters. Joining every probe thread used to stretch the round to the full
        // timeout because of ONE blackholed arbiter, even after the majority had
        // already granted the lease.
        use crate::backend::{self, StorageBackend};
        use crate::remote::server::{serve_on_auth, Fence};

        let dir = tempfile::Builder::new()
            .prefix("yf_qearly_")
            .tempdir()
            .unwrap();
        let mut addrs = Vec::new();
        for _ in 0..2 {
            let backend: Arc<dyn StorageBackend> =
                Arc::from(backend::open_local(dir.path()).unwrap());
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            addrs.push(listener.local_addr().unwrap().to_string());
            std::thread::spawn(move || {
                serve_on_auth(listener, backend, "", Arc::new(Fence::new_in_memory()))
            });
        }
        // The third arbiter never answers: the kernel backlog completes its
        // `accept`, so `connect` succeeds and only the read times out — the exact
        // shape of a filtered or wedged witness.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        addrs.push(dead.local_addr().unwrap().to_string());

        // The straggler's own read timeout is the thing this round must beat, so
        // it is set WIDE and the assertion is written against it rather than
        // against a wall-clock constant: two local witnesses grant in milliseconds
        // even on a box running the whole suite at once, while a round that waited
        // for the dead one would spend the full budget.
        let timeout = Duration::from_secs(4);
        let started = Instant::now();
        let res = witness_quorum(&addrs, "", 5, WITNESS_LEASE, timeout);
        let elapsed = started.elapsed();
        let q = quorum_size(addrs.len());
        assert!(
            res.leased(q),
            "two granting arbiters are a quorum of three: {res:?}"
        );
        assert!(
            elapsed < timeout / 2,
            "the round must end when the majority answers, not when the straggler gives \
             up: {elapsed:?} of a {timeout:?} budget"
        );
    }

    #[test]
    fn fenced_for_write_proves_at_the_arbiter_once_per_burst() {
        // One slow arbiter plus a burst of expired-lease writes used to mean one
        // fan-out PER WRITE — each opening its own connection to the witness and
        // each parking a worker. The single-flight slot makes it ONE round-trip
        // whose verdict everybody joins.
        let dir = tempfile::Builder::new()
            .prefix("yf_proof1_")
            .tempdir()
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let waddr = listener.local_addr().unwrap().to_string();
        let accepts = Arc::new(AtomicUsize::new(0));
        let counted = accepts.clone();
        // How long the mock witness holds one proof open. The burst assertion is
        // written as a multiple of THIS, not as a wall clock: one shared round trip
        // costs about `hold`, eight sequential ones cost about `hold` × 8, and the
        // distance between those two shapes is what has to survive a loaded machine.
        let hold = Duration::from_millis(400);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                counted.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut writer = stream;
                    while let Ok((op, body)) = proto::recv_request(&mut reader) {
                        if op == proto::OP_OPEN {
                            let _ = proto::send_response(&mut writer, 0, 0, &[]);
                            continue;
                        }
                        if op == proto::OP_FENCE {
                            // Hold the proof open long enough that the whole burst
                            // arrives while it is still in flight.
                            thread::sleep(hold);
                            let mut i = 0usize;
                            let _sent = proto::read_u64(&body, &mut i).unwrap_or(0);
                            // prev = 0 < our epoch: this claim ADVANCES the token.
                            let mut d = Vec::new();
                            d.extend_from_slice(&0u64.to_be_bytes());
                            d.push(1u8); // granted
                            let _ = proto::send_response(&mut writer, 0, 0, &d);
                        }
                        break;
                    }
                });
            }
        });

        let ha = HaState::new(Role::Primary);
        ha.epoch.store(5, Ordering::SeqCst);
        let rt = Arc::new(test_rt(
            dir.path(),
            Some(ha.clone()),
            Some("127.0.0.1:1".to_string()),
            Some(waddr),
            false,
        ));

        let start = Arc::new(std::sync::Barrier::new(9));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let rt = rt.clone();
            let start = start.clone();
            handles.push(std::thread::spawn(move || {
                start.wait();
                rt.fenced_for_write()
            }));
        }
        let started = Instant::now();
        start.wait(); // release the burst together, so it really does overlap
        for h in handles {
            assert!(!h.join().unwrap(), "an advancing arbiter must not fence us");
        }
        let elapsed = started.elapsed();
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "one fan-out per burst, not one per write"
        );
        assert!(
            ha.lease_valid(),
            "the joined verdict must establish the cached lease"
        );
        assert_eq!(ha.role(), Role::Primary);
        assert!(
            elapsed < hold * 4 + Duration::from_secs(1),
            "the burst was served off one proof, not eight: {elapsed:?} against a {hold:?} hold; \
             eight of them in series would cost {:?}",
            hold * 8
        );
    }

    #[test]
    fn sync_push_degrades_instead_of_queueing_behind_a_slow_standby() {
        // The push slot is held across an entire peer round-trip. Waiting on it
        // without bound makes one slow standby a node-wide write stall — every
        // mutating op on every view queues there, each one holding a meta worker.
        // The bounded wait degrades THIS op to async, which is the same honest
        // degradation a refused peer or an ACK timeout already makes.
        let dir = tempfile::Builder::new()
            .prefix("yf_pushslot_")
            .tempdir()
            .unwrap();
        let ha = HaState::new(Role::Primary);
        let rt = Arc::new(test_rt(
            dir.path(),
            Some(ha.clone()),
            Some("127.0.0.1:1".to_string()),
            None,
            true,
        ));
        // Pretend a previous snapshot is still being shipped.
        //
        // First, though: measure what the push path spends BEFORE it touches the
        // slot — opening the view's store and `VACUUM INTO` a snapshot is real
        // disk work, and a constant of the form `slot wait + 700 ms` was this
        // case's flake source (2 of 3 runs of the whole `--lib` suite failed it
        // while 5 of 5 isolated runs passed, 2026-11-28). The thing being asserted
        // is that the slot wait is BOUNDED, so the budget is written on top of the
        // measured prelude instead of on a guess about the machine.
        let base = rt.physical_base("v1");
        let prelude_at = Instant::now();
        let prelude = store_for(&rt, &base).and_then(|s| s.backup_to_bytes().map_err(io::Error::other));
        let prelude_cost = prelude_at.elapsed();
        assert!(
            prelude.is_ok(),
            "the snapshot step the push stands behind must work: {:?}",
            prelude.err()
        );
        let busy = rt.standby_push.lock();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rt2 = rt.clone();
        std::thread::spawn(move || {
            push_snapshot_now(&rt2, "v1");
            let _ = tx.send(());
        });
        let budget = SYNC_PUSH_SLOT_WAIT + prelude_cost * 2 + Duration::from_secs(3);
        assert!(
            rx.recv_timeout(budget).is_ok(),
            "a busy push slot must degrade, not queue until the holder releases it \
             (budget {budget:?} = slot {SYNC_PUSH_SLOT_WAIT:?} + twice the measured \
             prelude {prelude_cost:?} + 3 s of scheduling; the holder is never released \
             before this line, so an unbounded wait here is a deadlock, not a slow box)"
        );
        assert_eq!(ha.role(), Role::Primary, "a degrade is not a demotion");
        drop(busy);
    }

    #[test]
    fn peer_name_resolution_is_bounded_and_capped() {
        // A hostname peer/witness could park a meta worker inside `getaddrinfo` for
        // as long as the resolver felt like: `std` gives it no deadline, and the
        // stall sits BEFORE any connect budget starts running. Two guarantees here:
        // the wait is bounded, and the number of lookups stuck at once is capped —
        // so a dead resolver costs degrades, not one thread per write.
        // (1) Numeric literals never enter the resolver: no thread, no seat.
        let v4 = resolve_bounded("127.0.0.1:50110").unwrap();
        assert_eq!(v4.to_string(), "127.0.0.1:50110");
        assert_eq!(resolve_bounded("[::1]:50110").unwrap().port(), 50110);
        assert_eq!(DNS_INFLIGHT.load(Ordering::SeqCst), 0);
        // (2) A real name goes through the bounded path and hands its seat back.
        let lh = resolve_bounded("localhost:50110").expect("`localhost` resolves from /etc/hosts");
        assert!(lh.ip().is_loopback(), "got {lh}");
        for _ in 0..200 {
            if DNS_INFLIGHT.load(Ordering::SeqCst) == 0 {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            DNS_INFLIGHT.load(Ordering::SeqCst),
            0,
            "the lookup thread owns the seat, and it released it"
        );
        // (3) Over the cap we refuse at once. This is the anti-thread-storm half, and
        // it must not queue behind a lookup that is stuck.
        let seats: Vec<DnsSlot> = (0..DNS_MAX_INFLIGHT * 4)
            .filter_map(|_| DnsSlot::try_acquire())
            .collect();
        assert_eq!(seats.len(), DNS_MAX_INFLIGHT, "the cap is the cap");
        let started = Instant::now();
        let e = resolve_bounded("stalled.invalid:50110").unwrap_err();
        let refused = started.elapsed();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{e}");
        assert!(
            refused < DNS_RESOLVE_BUDGET,
            "over the cap must not wait anything like a budget's worth: {refused:?}"
        );
        drop(seats);
        // (4) With a seat free the wait is bounded by the budget, whatever the
        // resolver decides to do. The slack is a SCHEDULING constant, not a guess
        // about the resolver: the bounded path hands the caller back at its deadline
        // from another thread, and a loaded box can be a moment late delivering it.
        let started = Instant::now();
        let _ = resolve_bounded("stalled.invalid:50110");
        assert!(
            started.elapsed() <= DNS_RESOLVE_BUDGET + Duration::from_secs(1),
            "a name cannot hold the caller past its budget: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn quorum_size_is_a_strict_majority() {
        // A single arbiter (the N=1 `--witness` shape) needs exactly 1 grant,
        // so the quorum path is a strict superset of the single-witness one.
        assert_eq!(quorum_size(1), 1);
        assert_eq!(
            quorum_size(2),
            2,
            "2 nodes need BOTH (no majority shortcut)"
        );
        assert_eq!(quorum_size(3), 2);
        assert_eq!(quorum_size(4), 3);
        assert_eq!(quorum_size(5), 3);
    }

    #[test]
    fn classify_single_arbiter_matches_single_witness_verdicts() {
        // N=1: quorum_size==1, so a single reply drives the verdict exactly as a
        // single witness does — advancing wins+leases, being ahead fences.
        let q = quorum_size(1);
        let ahead_of_us = classify(&[(7, true)], 5);
        assert!(
            ahead_of_us.fenced(q),
            "a higher token at the lone arbiter fences"
        );
        assert!(!ahead_of_us.leased(q));
        let we_lead = classify(&[(3, true)], 5);
        assert!(
            we_lead.won(q) && we_lead.leased(q),
            "raising the lone arbiter wins"
        );
        assert!(!we_lead.fenced(q));
        let unreachable = classify(&[], 5); // the probe errored: no reply
        assert_eq!(unreachable.reachable, 0);
        assert!(!unreachable.won(q) && !unreachable.leased(q) && !unreachable.fenced(q));
    }

    #[test]
    fn classify_requires_a_majority_to_lease_or_fence() {
        // 3 arbiters, quorum 2: a lone grant is not enough to lease, a lone
        // higher token is not enough to fence — losing a minority neither
        // resurrects a stale primary (C) nor freezes writes (B).
        let q = quorum_size(3);
        let one_grant = classify(&[(3, true), (3, false), (3, false)], 5);
        assert_eq!(one_grant.advances, 1);
        assert!(
            !one_grant.leased(q) && !one_grant.won(q),
            "1/3 is below quorum"
        );
        let two_grants = classify(&[(3, true), (3, true), (3, false)], 5);
        assert!(
            two_grants.won(q) && two_grants.leased(q),
            "2/3 grants win the quorum"
        );
        let one_ahead = classify(&[(7, false), (3, true), (3, true)], 5);
        assert!(!one_ahead.fenced(q), "one higher arbiter does not fence");
        let two_ahead = classify(&[(7, false), (8, false), (3, true)], 5);
        assert!(
            two_ahead.fenced(q),
            "a majority holding higher epochs fences us"
        );
        assert_eq!(
            two_ahead.prev_max, 8,
            "adopt the highest witness token we saw"
        );
    }

    #[test]
    fn same_value_tie_advances_only_a_majority_once() {
        // Quorum intersection: two nodes both claiming epoch 6 cannot each win.
        // The one that actually raised the arbiters sees `prev < 6` (advance);
        // the loser sees `prev == 6` (a renew = `held`, never `advances`), so
        // `won` (advances >= q) holds for exactly one of them — no double-primary.
        let q = quorum_size(3);
        let winner = classify(&[(4, true), (5, true), (5, true)], 6);
        assert_eq!(winner.advances, 3);
        assert!(winner.won(q));
        let loser = classify(&[(6, true), (6, true), (4, true)], 6);
        // Two arbiters already at 6 renew us (held), only one still advances:
        assert_eq!(loser.held, 2);
        assert_eq!(loser.advances, 1);
        assert!(
            !loser.won(q),
            "a same-value collision must NOT re-win the quorum"
        );
    }

    #[test]
    fn idle_engines_evict_only_without_sessions_or_traffic() {
        // A cache entry stamped older than the idle window is swept and
        // transparently re-opened afterwards; a derived name still fresh on
        // the base keeps the WHOLE group resident (the connection-relevant
        // guarantee: nothing is dropped while any live user of the tree can
        // still dispatch through it).
        let dir = tempfile::Builder::new()
            .prefix("yf_evict_")
            .tempdir()
            .unwrap();
        let mut rt = MetaRuntime {
            base: dir.path().to_path_buf(),
            stop: ServerStop::never(),
            token: String::new(),
            data_access_key: None,
            data_access_ttl: 0,
            keys: None,
            cache: Arc::new(Mutex::new(HashMap::new())),
            views: Arc::new(Mutex::new(HashMap::new())),
            bases: Arc::new(Mutex::new(HashMap::new())),
            defs: Arc::new(Mutex::new(HashMap::new())),
            control: crate::mcp::file_control_store(dir.path()),
            subs: Arc::new(Mutex::new(HashMap::new())),
            ha: None,
            peer: None,
            forward: Mutex::new(Vec::new()),
            sync_repl: false,
            standby_push: Mutex::new(()),
            witness: None,
            ha_peer_key: None,
            store: StoreKind::Sqlite,
            engine_idle_ms: 60_000,
            audit_retention: Mutex::new(None),
            ctl_keys: None,
            web_auth: None,
            xfer_owner: Mutex::new(HashMap::new()),
            shard: None,
            sweep: SweepStats::default(),
        };
        let a = store_for(&rt, "v1").unwrap();
        assert!(rt.cache.lock().contains_key("v1"));
        // Age the base stamp to epoch 0: idle under any real window.
        rt.cache
            .lock()
            .get("v1")
            .unwrap()
            .1
            .store(0, Ordering::Relaxed);
        // A fresh lens provider over the base marks the group busy → skip.
        rt.bases
            .lock()
            .insert("lens1".to_string(), "v1".to_string());
        rt.views.lock().insert(
            "lens1".to_string(),
            (
                a.clone() as Arc<dyn MetaProvider>,
                Arc::new(AtomicU64::new(now_millis())),
            ),
        );
        assert_eq!(evict_idle(&rt), 0, "a busy derived name pins its base");
        assert!(rt.cache.lock().contains_key("v1"));
        // The lens goes idle too → the whole group is swept in one pass.
        rt.views
            .lock()
            .get("lens1")
            .unwrap()
            .1
            .store(0, Ordering::Relaxed);
        assert_eq!(evict_idle(&rt), 1);
        assert!(!rt.cache.lock().contains_key("v1"));
        assert!(!rt.views.lock().contains_key("lens1"));
        assert!(!rt.bases.lock().contains_key("lens1"));
        // Re-open: a fresh engine for the same tree, old handle still usable.
        let b = store_for(&rt, "v1").unwrap();
        assert!(!Arc::ptr_eq(&a, &b), "eviction must actually replace");
        assert!(rt.cache.lock().contains_key("v1"));
        // `0` disables the sweeper outright (embedder / test-server shape).
        rt.cache
            .lock()
            .get("v1")
            .unwrap()
            .1
            .store(0, Ordering::Relaxed);
        rt.engine_idle_ms = 0;
        assert_eq!(evict_idle(&rt), 0, "idle=0 must never evict");
    }
}

/// The `store.info` shard block. `views` folds placement rows down to PHYSICAL
/// BASE trees, `rows` keeps the raw tally, and a row naming a node the ring does
/// not define belongs to nobody's count but still has to be SEEN — the three
/// verdicts the per-row counting this replaced got wrong, none of which needs a
/// PostgreSQL to settle.
#[cfg(test)]
mod shard_report_tests {
    use super::super::shard::MetaNode;
    use super::*;

    fn node(name: &str) -> MetaNode {
        MetaNode {
            name: name.to_string(),
            addr: "127.0.0.1:9500".to_string(),
        }
    }

    fn row(view: &str, meta: &str, at: &str) -> (String, String, String) {
        (view.to_string(), meta.to_string(), at.to_string())
    }

    /// Stand-in for the control plane's `get_def`: each `lens` sits under its
    /// `base`; every other name IS its own base tree.
    fn base_table<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
        move |v| {
            pairs
                .iter()
                .find(|p| p.0 == v)
                .map(|p| p.1.to_string())
                .unwrap_or_else(|| v.to_string())
        }
    }

    fn node_block(
        block: &serde_json::Map<String, serde_json::Value>,
        name: &str,
    ) -> serde_json::Value {
        block["nodes"]
            .as_array()
            .expect("nodes is an array")
            .iter()
            .find(|n| n["name"] == serde_json::json!(name))
            .cloned()
            .unwrap_or_else(|| panic!("ring reports no {name}"))
    }

    #[test]
    fn a_lens_counts_as_its_base_tree_but_stays_a_row() {
        let rows = vec![
            row("alpha", "gfs1", "2026-11-28T09:00:00+00:00"),
            row("lab", "gfs1", "2026-11-28T09:30:00+00:00"),
            row("team", "gfs2", "2026-11-28T08:00:00+00:00"),
        ];
        // `lab` is a lens on `alpha`: one physical tree, two rows.
        let block = shard_ring_report(
            &[node("gfs1"), node("gfs2")],
            "gfs1",
            &rows,
            base_table(&[("lab", "alpha")]),
        );
        let g1 = node_block(&block, "gfs1");
        assert_eq!(g1["views"], serde_json::json!(1), "a lens is not a second tree");
        assert_eq!(
            g1["rows"],
            serde_json::json!(2),
            "but the derived row is the finding, not noise to fold away"
        );
        assert_eq!(g1["here"], serde_json::json!(true));
        assert_eq!(
            g1["lastUpdatedAt"],
            serde_json::json!("2026-11-28T09:30:00+00:00")
        );
        let g2 = node_block(&block, "gfs2");
        assert_eq!(g2["views"], serde_json::json!(1));
        assert_eq!(g2["here"], serde_json::json!(false));
        assert_eq!(block["placementRows"], serde_json::json!(3));
        assert_eq!(block["orphanViews"], serde_json::json!([]));
    }

    #[test]
    fn a_row_naming_a_node_outside_the_ring_is_no_tally_but_is_shown() {
        // The `view move`/retired-node shape: a mount of that name still refuses
        // with "does not define", so the row must surface somewhere even though
        // it cannot land in any node's count.
        let rows = vec![row("old", "gfs9", "2026-11-28T07:00:00+00:00")];
        let block = shard_ring_report(
            &[node("gfs1"), node("gfs2")],
            "gfs1",
            &rows,
            |_| "old".to_string(),
        );
        assert_eq!(block["placementRows"], serde_json::json!(1));
        assert_eq!(block["orphanViews"], serde_json::json!(["old → gfs9"]));
        for n in block["nodes"].as_array().unwrap() {
            assert_eq!(n["views"], serde_json::json!(0));
            assert_eq!(n["rows"], serde_json::json!(0));
            // No rows means nothing to date, not date zero: an invented
            // timestamp would read as a sweep that ran.
            assert_eq!(n["lastUpdatedAt"], serde_json::Value::Null);
        }
    }

    #[test]
    fn last_updated_at_takes_the_newer_instant_and_ships_the_table_text() {
        // `10:00+08:00` is 02:00 UTC: the textually larger string, the factually
        // older row. A hand-edited value that will not parse sorts below both
        // and is still counted as a row of its node.
        let rows = vec![
            row("a", "gfs1", "not a timestamp"),
            row("b", "gfs1", "2026-11-28T10:00:00+08:00"),
            row("c", "gfs1", "2026-11-28T09:00:00+00:00"),
        ];
        let block = shard_ring_report(&[node("gfs1")], "gfs1", &rows, |_| "x".to_string());
        assert_eq!(
            node_block(&block, "gfs1")["lastUpdatedAt"],
            serde_json::json!("2026-11-28T09:00:00+00:00")
        );
        assert_eq!(node_block(&block, "gfs1")["rows"], serde_json::json!(3));
    }

    /// The fold rule as a unit, over every definition shape at once — the point
    /// is that `store.info`, `M_OPEN` and the engine resolver read the SAME
    /// answer, so a new `ViewDef` variant has to be added here and cannot be
    /// forgotten in one of the two call sites.
    #[test]
    fn def_routing_base_folds_lens_and_fork_and_nothing_else() {
        let lens = ViewDef::Derived("main".into(), crate::layout::LayoutRules::default());
        let fork = ViewDef::Fork("main".into());
        let alias = ViewDef::Alias("main".into());
        assert_eq!(def_routing_base(Some(&lens)), Some("main"));
        assert_eq!(def_routing_base(Some(&fork)), Some("main"));
        assert_eq!(
            def_routing_base(Some(&alias)),
            None,
            "an alias is resolved before the table is consulted"
        );
        assert_eq!(def_routing_base(None), None, "a physical view is its own key");
    }

    /// The fold `store.info` applies is the ROUTER's rule, read in bulk over a
    /// real control store: a lens and a fork land on their base, an alias stays
    /// under its own name (which is what [`shard_routing_key`] does with one), a
    /// definition that will not parse is skipped, and a physical view with no
    /// definition of its own is absent — the caller counts it under its own name.
    #[test]
    fn shard_base_fold_uses_the_routers_rule_over_a_real_control_store() {
        use super::ha_tests::test_rt;
        let dir = tempfile::Builder::new()
            .prefix("grovefs_fold_")
            .tempdir()
            .unwrap();
        let rt = test_rt(dir.path(), None, None, None, false);
        // The trees have to be REAL before the defs go in: a fork's def travels
        // with its OWN tree directory and a lens anchors inside its base's, and
        // the bulk read walks the TREE list to reach those slots. Writing defs
        // over trees that do not exist would test the walk, not the rule.
        for view in ["main", "fk"] {
            let tree = crate::meta::ensure_view_db_path(dir.path(), view).unwrap();
            std::fs::write(&tree, b"").unwrap();
        }
        for (name, text) in [
            ("lens1", "base main\nhide /x\n"),
            ("fk", "fork main\n"),
            ("al", "alias main\n"),
            ("broken", "not a definition\n"),
        ] {
            rt.control.put_def(name, text).expect("store the def");
        }
        let fold = shard_base_fold(&rt);
        assert_eq!(fold.get("lens1").map(String::as_str), Some("main"));
        assert_eq!(fold.get("fk").map(String::as_str), Some("main"));
        assert!(
            !fold.contains_key("al"),
            "an alias names the physical view and routes under its OWN name"
        );
        assert!(
            !fold.contains_key("broken"),
            "a definition that will not parse must not become a tree of its own"
        );
        assert!(!fold.contains_key("main"), "a base has nothing to fold");
    }

    /// The sweep's own tally: a total that starts at a REAL zero ("nothing has
    /// been dropped here" is an answer, not an absent field), a stamp that only
    /// moves when something was actually dropped, and the table's own text
    /// format so the two can be grepped against each other.
    #[test]
    fn sweep_stats_counts_drops_and_only_dates_drops() {
        let s = SweepStats::default();
        assert_eq!(s.total(), 0);
        assert_eq!(s.last_at(), None, "never swept is not a timestamp");
        let t1 = "2026-11-28T09:00:00+08:00";
        s.record(2, t1);
        assert_eq!(s.total(), 2);
        assert_eq!(s.last_at().as_deref(), Some(t1));
        // A second sweep accumulates and re-dates: the field is "when did this
        // instance last let a tree go", which is what an operator correlates.
        s.record(1, "2026-11-28T09:20:00+08:00");
        assert_eq!(s.total(), 3, "a total, not a gauge");
        assert_eq!(s.last_at().as_deref(), Some("2026-11-28T09:20:00+08:00"));
        // The stamp is the same RFC3339 text `Shard` writes into `updated_at`.
        s.record(1, t1);
        assert!(chrono::DateTime::parse_from_rfc3339(&s.last_at().unwrap()).is_ok());
    }

    /// The eviction line must name the views and where the table sent them —
    /// the two facts a `residentEngines` that will not fall needs — and stay
    /// bounded when a whole instance is retired onto one peer.
    #[test]
    fn the_sweep_line_names_each_tree_and_its_new_home() {
        let one = vec![("alice".to_string(), "m2".to_string())];
        assert_eq!(evicted_line_text(&one), "alice → m2");
        let few: Vec<(String, String)> = ["alice", "bob", "carol"]
            .iter()
            .map(|v| (v.to_string(), "m2".to_string()))
            .collect();
        assert_eq!(
            evicted_line_text(&few),
            "alice → m2, bob → m2, carol → m2"
        );
        // Past the cap the count is the fact and the names are noise.
        let many: Vec<(String, String)> = (0..EVICT_LINE_PAIRS + 3)
            .map(|i| (format!("v{i}"), "m2".to_string()))
            .collect();
        let line = evicted_line_text(&many);
        assert!(line.starts_with("v0 → m2"), "{line}");
        assert!(line.contains("v7 → m2"), "the cap itself must be named: {line}");
        assert!(!line.contains("v8 → m2"), "{line}");
        assert!(line.ends_with(", +3 more"), "{line}");
        assert_eq!(evicted_line_text(&[]), "");
    }
}

/// P2 dispatch surface: which backend a `--meta-store` value selects, and what
/// happens when it selects one this binary cannot provide. The point of these
/// tests is that the ADDITION of a third arm changed nothing for the two
/// existing backends — every uri that used to mean SQLite still means SQLite,
/// and the only new outcome is an explicit refusal. A silent default change
/// here would relocate live metadata without saying so.
#[cfg(test)]
mod store_dispatch_tests {
    use super::*;

    /// The refusal must arrive as a plain "bad configuration" error, never as
    /// something an operator has to reverse-engineer: every consumer of these
    /// messages (the CLI prints `e.kind()`-derived advice, the tests grep for
    /// `InvalidInput`) depends on the kind being stable.
    fn refused(s: MetaServer, expect: &str) -> String {
        let err = s
            .serve()
            .expect_err(&format!("{expect}: serve() must refuse and return"));
        assert_eq!(
            err.kind(),
            io::ErrorKind::InvalidInput,
            "{expect} must be InvalidInput, not a connect/open failure"
        );
        err.to_string()
    }

    fn server() -> MetaServer {
        let dir = tempfile::tempdir().expect("tempdir");
        MetaServer::new("127.0.0.1:0", dir.path())
    }

    #[test]
    fn store_dispatch_selects_sqlite_or_pg_and_refuses_other_schemes() {
        // The shapes that must land on SQLite, and none of them may raise a
        // refusal.
        for uri in [
            None,
            Some("sqlite".to_string()),
            Some("file.db".to_string()),
        ] {
            let s = server().with_store(uri.clone());
            assert!(
                matches!(s.store, StoreKind::Sqlite),
                "uri {uri:?} must still select SQLite, got {:?}",
                s.store
            );
            assert_eq!(s.store.backend_name(), "sqlite");
            assert!(
                s.store_unavailable.is_none(),
                "a SQLite uri must not arm the refusal path (would fail serve()): {uri:?}"
            );
        }
        // PG keeps owning both spellings of its scheme.
        for uri in [
            "postgres://u@h:5432/db",
            "postgresql://u@h:5432/db",
            "postgres://u:pw@h/db",
        ] {
            let s = server().with_store(Some(uri.to_string()));
            assert!(
                matches!(&s.store, StoreKind::Pg(u) if u == uri),
                "{uri} must select PG verbatim, got {:?}",
                s.store
            );
            assert_eq!(s.store.backend_name(), "postgres");
            assert!(s.store_unavailable.is_none());
        }
        // Any other scheme is refused rather than quietly served by SQLite.
        for uri in ["other://host/db", "mysql://user@host/db"] {
            let s = server().with_store(Some(uri.to_string()));
            assert!(
                s.store_unavailable.is_some(),
                "{uri} must arm the refusal path, got {:?}",
                s.store_unavailable
            );
            let err = refused(s.with_ha(Role::Primary, None), "unsupported scheme");
            assert!(err.contains("not a --meta-store scheme"), "{err}");
        }
    }

    #[test]
    fn ha_refusal_text_is_per_backend() {
        // One refusal site: the message has to name the remedy of the backend
        // actually in use.
        let base = tempfile::tempdir().expect("tempdir");
        let peer = || Some("127.0.0.1:1".to_string());
        let pg = refused(
            MetaServer::new("127.0.0.1:0", base.path())
                .with_store(Some("postgres://u@h/db".to_string()))
                .with_ha(Role::Primary, peer()),
            "PG + --peer",
        );
        assert!(pg.contains("postgres://…"), "{pg}");
        assert!(pg.contains("streaming"), "{pg}");
    }

    #[test]
    fn banner_names_backend_without_printing_the_uri() {
        // The banner is stdout → the journal. A PG URI routinely carries the
        // password, so the layout line must describe the backend without
        // echoing the credential-bearing string.
        let s = server().with_store(Some(
            "postgres://grovefs:s3cr3t@db.internal/grovefs".to_string(),
        ));
        let layout = s.store.backend_layout();
        assert!(layout.contains("PostgreSQL"), "{layout}");
        assert!(
            !layout.contains("s3cr3t"),
            "banner must not leak the password"
        );
        assert!(!layout.contains("grovefs:s3cr3t"), "{layout}");
    }
}

/// The shape of what this server answers with.
#[cfg(test)]
mod msg_shape_tests {
    /// Every refusal and reply built here is ONE logical line.
    ///
    /// The messages reach an operator through paths that do not reformat them:
    /// piped CLI output (soft wrapping is off when stderr is not a terminal),
    /// `store.info`, the web console's raw JSON and the audit row. Writing a
    /// `\n` plus indent where a `\` line continuation was meant therefore shows
    /// up as a break in the middle of a sentence followed by a dozen or so
    /// indent columns — measured 2026-11-28 before the cleanup, `view move` at
    /// an unsharded instance printed exactly that, and the doc examples had
    /// transcribed it. Multi-line text belongs in `--help` (`src/main.rs`),
    /// where it is laid out by two indent columns on purpose; nothing in the
    /// reply path may, and a CLI `error:` line is part of it — an option check
    /// that breaks mid-sentence lands in the same log file as a refusal.
    ///
    /// Comments are skipped: prose about this shape has to be able to name it.
    ///
    /// TWO shapes are caught, because they look different in the source and
    /// compile to the same broken text: the escape `\n` followed by an indent
    /// run (a line continuation typed as a newline), and a source line that
    /// ENDS with a space — the visible edge of a literal continued across a raw
    /// newline, which compiles the newline AND the next line's columns into the
    /// string. A deliberate case (SQL, a file template) is exempted by putting
    /// `msg-shape: keep-line-break` on the line above it.
    #[test]
    fn server_replies_are_single_line() {
        // (file, smallest indent that counts): the reply path may not fold at
        // all, so anything there is a miss; `--help` and the example blocks
        // fold by hand, so only an alignment run of a dozen or more columns —
        // the shape a line continuation accidentally takes — is flagged there.
        let mut offenders = Vec::new();
        for (rel, min_indent) in [
            ("src/remote/meta/server_ext.rs", 2),
            ("src/remote/meta/shard.rs", 2),
            ("src/main.rs", 12),
            ("src/web.rs", 12),
            ("src/apikeys.rs", 12),
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
            let src = std::fs::read_to_string(&path).expect("read the message source");
            let lines: Vec<&str> = src.lines().collect();
            for (n, line) in lines.iter().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for (i, _) in line.match_indices("\\n") {
                    let indent = line[i + 2..].chars().take_while(|c| *c == ' ').count();
                    if indent >= min_indent {
                        offenders.push(format!("{rel}:{}: {}", n + 1, line.trim()));
                    }
                }
                let exempt = n > 0 && lines[n - 1].trim().ends_with("msg-shape: keep-line-break");
                if line.ends_with(' ') && !exempt {
                    offenders.push(format!(
                        "{rel}:{}: a line ends in a space — the literal runs past a raw newline: {}",
                        n + 1,
                        line.trim()
                    ));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "a server message carries a mid-sentence newline plus indent (write a \
             line continuation instead):\n{}",
            offenders.join("\n")
        );
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use std::io::Read;

    /// Which errno means "the fd budget is spent", and which only means "no
    /// connection is waiting right now". Both accept loops branch on this, so
    /// either answer can be wrong in a way an operator pays for: treating
    /// `EAGAIN` as the wall puts a refusal line in the log once per idle tick,
    /// treating `EMFILE` as transient leaves the client in the shape this
    /// machinery exists to remove (handshaked, queued, never answered).
    #[test]
    fn only_emfile_and_enfile_are_the_fd_wall() {
        for code in [libc::EMFILE, libc::ENFILE] {
            assert!(
                over_fd_limit(&io::Error::from_raw_os_error(code)),
                "errno {code} is the fd wall"
            );
        }
        for code in [libc::EAGAIN, libc::ECONNABORTED, libc::EINTR] {
            assert!(
                !over_fd_limit(&io::Error::from_raw_os_error(code)),
                "errno {code} is not the fd wall"
            );
        }
    }

    /// The two primitives a refusal is built from, proven on their own:
    /// the reserve must be a live fd (one freed `accept` can be paid with), and
    /// the reset must actually reach the peer — a `SO_LINGER` typo otherwise
    /// degrades into a silent FIN, which is the very shape under test.
    #[test]
    fn the_reserve_is_a_live_fd_and_the_reset_reaches_the_peer() {
        let r = open_reserve();
        assert!(r >= 0, "the reserve must open");
        let mut b = [0u8; 1];
        let n = unsafe { libc::read(r, b.as_mut_ptr() as *mut libc::c_void, 1) };
        assert_eq!(n, 0, "/dev/null reads as EOF; a negative rc is not a usable fd");
        unsafe {
            let _ = libc::close(r);
        }

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (peer, _) = l.accept().unwrap();
        rst(&peer);
        drop(peer);
        let mut sink = [0u8; 1];
        let e = client
            .read(&mut sink)
            .expect_err("a reset socket must not read as a clean close");
        assert_eq!(
            e.kind(),
            io::ErrorKind::ConnectionReset,
            "the peer must see ECONNRESET, not EOF"
        );
    }

    /// One refusal, one increment, one line: the `refused #<n>` an operator
    /// greps IS the counter value, so `store.info` and the log can be reconciled
    /// by eye — the same discipline `framePanics` was held to in ADR-0009.
    ///
    /// Consecutive rather than exact: this counter is process-wide on purpose,
    /// and the cases that share the binary may each have refused something.
    #[test]
    fn each_refusal_moves_the_counter_it_is_logged_under() {
        let a = note_fd_refusal();
        let b = note_fd_refusal();
        assert_eq!(b, a + 1, "fd-ceiling ordinals are consecutive");
        assert!(
            fd_refusals() >= b,
            "the reported count never lags the last logged refusal"
        );
        let s = note_refusal(&SPAWN_REFUSALS);
        assert!(spawn_refusals() >= s, "same rule for the thread budget");
    }
}
