//! End-to-end check of the multi-meta-server VIEW SHARDING deployment
//! (ADR-0006): several `meta-server` processes, ONE PostgreSQL control plane
//! holding the view registry and `grovefs_control.meta_placement`, each process
//! serving the trees the placement table routes to it.
//!
//! What is proven here, through the real listeners and the real wire protocol:
//!   * a mount aimed at the WRONG instance is redirected and lands on the home
//!     instance — the entry point routes, it never proxies (the tree appears on
//!     one node's disk and not the other's, and only one node holds an engine);
//!   * `view create` / `view rm` refuse to act on a peer's view instead of
//!     creating a second tree behind one name;
//!   * `view move --to-meta` rewrites the placement row on the TARGET instance
//!     and the tree follows: an already-open mount keeps working and ends up
//!     talking to the new home with no remount (placement sweep + `E_SHARD`
//!     mid-op + client re-handshake);
//!   * the placement table is keyed by the PHYSICAL BASE view and is written
//!     only by a SUCCESSFUL mount — a lens follows its base, and a refused
//!     `M_OPEN` (unknown name, a lens whose base was never created) leaves no
//!     row behind (ADR-0006 §2, §5.6); the same fold is measured for the second
//!     definition spelling, a FORK, whose own tree must stay on its base's
//!     instance;
//!   * the invalidation subscription is a THIRD `M_OPEN` for the same view and
//!     follows the same redirect, so a mount whose coherence stream was dialed
//!     at the wrong instance still receives the home instance's `EV_ENTRY`
//!     frames for a peer's writes (ADR-0006 §5);
//!   * a THREE-node ring routes by the row, not by adjacency: a redirect lands
//!     on the instance the row names even when that is neither the entry point
//!     nor its neighbour, and a row naming a node the ring does not define
//!     fails the mount everywhere with that name instead of falling back to
//!     serving the tree locally;
//!   * BOTH of the router's refusal branches are reached end-to-end: the
//!     dangling row above, and a row that names this instance while its `store`
//!     column names a backend this process does not serve — refused at every
//!     entry point in the ring, with the table left exactly as found;
//!   * concurrent `view move` calls for ONE view, aimed at DIFFERENT instances,
//!     leave exactly one complete row and end with exactly one instance serving
//!     the tree (the two operators' replies each name their own destination);
//!   * `store.info` reports the ring, the physical base trees EACH node's
//!     placement rows fold to, the raw row tally next to them, the row's own
//!     `updated_at`, the configured sweep and the trees an instance still holds
//!     while the table names a peer — which is the one thing a per-node count
//!     could not say while a move was converging;
//!   * an instance can be taken DOWN: both its listeners stop answering, its
//!     `serve()` returns, and nothing it owned keeps a control-plane session
//!     open behind it (the seam the whole file used to simulate with a port
//!     nobody bound);
//!   * a home node dying MID-mount fails over down the client's own address
//!     list, refuses to substitute a second tree for the dead home's view, and
//!     heals the still-open mount when the operator moves that view onto the
//!     survivor — no remount, no data lost (ADR-0006 §2 under a real death);
//!   * the row's `store` column names the DATABASES and not the process's data
//!     directory, so restarting an instance under a different `--meta-dir`
//!     keeps it serving the rows it wrote, and a row an older binary stamped by
//!     registry PATH is honoured once and folded (ADR-0008).
//!
//! Needs a reachable PostgreSQL, because a placement table only one process can
//! read is that process's private opinion. `GROVEFS_PG_TEST_URI` names the
//! endpoint; without it 127.0.0.1:5432 and :5433 are probed. No server means the
//! file SELF-SKIPS (a suite that fails because a laptop has no PostgreSQL teaches
//! nothing). Every view and key name carries this process's id and the counts
//! asserted are about THOSE names only, so a shared database's other content
//! cannot tip a check either way.

use grovefs::apikeys::{ApiKeyStore, Scope};
use grovefs::control_remote::ControlClient;
use grovefs::meta::{MetaProvider, NodeKind, ROOT_INO};
use grovefs::remote::meta::{shard::Shard, MetaServer, RemoteMeta, ServerStop};
use grovefs::remote::proto;
use serde_json::json;
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

const UID: u32 = 1000;
const GID: u32 = 1000;

/// The SHAPE of a reply, asserted next to its content.
///
/// These strings reach an operator through paths that do not reformat them:
/// piped CLI output (soft wrapping is off once stderr is not a terminal),
/// `store.info`, the web console's raw JSON, the audit row. A refusal that
/// arrives as several lines with a dozen indent columns after the break is not
/// a cosmetic problem, it is text that cannot be pasted or grepped. The
/// source-side guard is
/// `remote::meta::server_ext::msg_shape_tests::server_replies_are_single_line`;
/// this is the same rule measured over the real wire.
fn one_line(text: &str) {
    assert!(
        !text.contains('\n'),
        "a reply arrived as several lines: {text:?}"
    );
}

/// A PostgreSQL this machine can reach, or `None` (→ self-skip).
fn pg_uri() -> Option<String> {
    if let Ok(u) = std::env::var("GROVEFS_PG_TEST_URI") {
        if !u.trim().is_empty() {
            return Some(u);
        }
    }
    for port in [5432u16, 5433] {
        let addr = format!("127.0.0.1:{port}").parse().ok()?;
        if TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok() {
            return Some(format!("postgres://grove:grovepw@127.0.0.1:{port}/grovefs"));
        }
    }
    None
}

/// Ask the kernel for a port nobody holds, then release it (the listener is
/// bound again by the server a moment later).
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .unwrap()
        .port()
}

/// One `meta-server` process's worth of state: its tree directory, the two
/// listeners it serves, and the admin credential its control port accepts.
struct Node {
    dir: tempfile::TempDir,
    meta: String,
    ctl: String,
    key: String,
    /// The shutdown handle [`start_swept`] took before moving the server into
    /// its thread; [`Node::down`] is what makes a ring member actually go away.
    stop: ServerStop,
    _srv: std::thread::JoinHandle<()>,
}

impl Node {
    fn gov(&self) -> ControlClient {
        ControlClient::new(&self.ctl, &self.key)
    }

    /// `store.info` as answered by THIS instance.
    fn info(&self) -> serde_json::Value {
        self.gov()
            .call("store.info", json!({}))
            .expect("store.info")
    }

    fn wait_up(&self) {
        for _ in 0..200 {
            let ok = |a: &str| {
                a.parse()
                    .ok()
                    .map(|ip| TcpStream::connect_timeout(&ip, Duration::from_millis(100)).is_ok())
                    .unwrap_or(false)
            };
            if ok(&self.meta) && ok(&self.ctl) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("meta-server did not come up on {}", self.meta);
    }

    /// Take this ring member DOWN — the seam the whole file could not have
    /// before: a home node dying mid-mount, rather than a port that was never
    /// bound.
    ///
    /// It waits for both ports to stop answering, because the property the
    /// sharding suite needs is not "a flag was set" but "a dial to the retired
    /// home fails". Which of the two event-loop shapes the instance runs (epoll
    /// tick, or the armed polling accept) is an implementation detail; the
    /// closed socket is what the mount plane sees either way.
    fn down(&self) {
        self.stop.stop();
        for addr in [&self.meta, &self.ctl] {
            if !closed_within(addr, Duration::from_secs(5)) {
                panic!("{addr} still accepts connections 5 s after stop()");
            }
        }
    }
}

/// A node that goes out of scope is a node that must stop holding the ports and
/// the control-plane sessions it opened.
///
/// Without this, the file's cost is the WHOLE run rather than one case: every
/// case's `meta-server` threads live until the test binary exits, so ten cases
/// pile up warm sessions against a shared PostgreSQL. Measured 2026-11-28, seven
/// of the nine cases then failed on
/// `FATAL: remaining connection slots are reserved for non-replication superuser
/// connections`, while the same cases one at a time were green.
///
/// No assertion here: a `Drop` that panics while another panic is unwinding
/// aborts the process, and the case's real failure would be replaced by a
/// message about a socket.
impl Drop for Node {
    fn drop(&mut self) {
        self.stop.stop();
        for addr in [&self.meta, &self.ctl] {
            if !closed_within(addr, Duration::from_secs(5)) {
                eprintln!("node {addr}: still listening 5 s after drop()");
            }
        }
    }
}

/// Until `addr` stops answering, or `budget` runs out; `true` = closed.
fn closed_within(addr: &str, budget: Duration) -> bool {
    let Ok(ip) = addr.parse::<std::net::SocketAddr>() else {
        return false;
    };
    let deadline = Instant::now() + budget;
    loop {
        if TcpStream::connect_timeout(&ip, Duration::from_millis(100)).is_err() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// One case at a time, process-wide.
///
/// Two fixture facts make concurrency the wrong default here: `free_port()`
/// hands a port out and gives it back (so two cases can be told the same
/// number), and every case's control-plane sessions land on ONE PostgreSQL whose
/// `max_connections` is a CLUSTER-wide number. Measured 2026-11-28 at cargo's
/// default thread count: 7 of this file's 9 cases red on
/// `FATAL: remaining connection slots are reserved for non-replication superuser
/// connections`; the same file one case at a time green. What the mutex costs is
/// wall clock (the ten cases take ~17 s serialized), and what it buys is the
/// property that a case's connection count is its OWN.
static SUITE_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The connections one case of this file may hold at its peak: two or three
/// `meta-server` processes, each with the warm shard session pair beside the
/// control-plane pools its key/definition backends keep, plus the case's own
/// reads. `take_turn` WAITS for this much room rather than assuming it, so the
/// number is what the admission check measures instead of a guess in a comment.
const CASE_BUDGET: i32 = 24;

/// `max_connections` and how many slots are taken right now, as the server
/// itself answers. Reading it is a dial like any other, so a server that cannot
/// even admit THIS read fails in the caller's words, not in `postgres`'s.
fn pg_capacity(pg: &str) -> (i32, i32) {
    let mut c = postgres::Client::connect(pg, postgres::NoTls)
        .expect("connect to read the server's capacity");
    // `SHOW` answers as TEXT whatever the GUC's unit is, so the parse is explicit
    // about which one this fixture understands.
    let max: String = c
        .query_one("SHOW max_connections", &[])
        .expect("max_connections")
        .get(0);
    let max: i32 = max.trim().parse().expect("max_connections as a number");
    let used: i32 = c
        .query_one("SELECT count(*)::int4 FROM pg_stat_activity", &[])
        .expect("pg_stat_activity")
        .get(0);
    (max, used)
}

/// Take this case's turn, and refuse to start until the shared server can admit
/// a whole case.
///
/// Fail-closed on purpose. A saturated server is an environment fact — a
/// `meta-server` leaked by an aborted run, or another tenant on the same
/// cluster — but the failures it produces look exactly like routing bugs, which
/// is how this file's red got misread once already. Naming the numbers up front
/// turns "no slots left" into a line an operator can act on.
fn take_turn(pg: &str) -> std::sync::MutexGuard<'static, ()> {
    let g = SUITE_TURN.lock().unwrap_or_else(|p| p.into_inner());
    let deadline = Instant::now() + Duration::from_secs(30);
    let (max, used) = loop {
        let cap = pg_capacity(pg);
        if cap.1 + CASE_BUDGET <= cap.0 || Instant::now() >= deadline {
            break cap;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    if used + CASE_BUDGET > max {
        let holders = pg_holders(pg);
        panic!(
            "the shared PostgreSQL has {} of its {} slots taken and a case of this suite needs {CASE_BUDGET}: refusing to start (every holder is outside this run's cases — a leaked `meta-server` from an aborted board, or another tenant on the cluster). Who holds them: {}",
            used, max, holders
        );
    }
    eprintln!("shard_routing: turn taken, {used}/{max} PG slots in use");
    g
}

/// The server's own account of its backends, for the message above: age and
/// state per backend type, so "who ate the slots" is answered without a second
/// run and without a `pg_stat_activity` query by hand.
fn pg_holders(pg: &str) -> String {
    let mut c = match postgres::Client::connect(pg, postgres::NoTls) {
        Ok(c) => c,
        Err(e) => return format!("cannot read the server: {}", e),
    };
    let rows = match c.query(
        "SELECT backend_type, state, count(*) AS n, \n             (extract(epoch from now() - min(backend_start)))::int8 AS oldest \n         FROM pg_stat_activity GROUP BY 1,2 ORDER BY 3 DESC",
        &[],
    ) {
        Ok(r) => r,
        Err(e) => return format!("cannot read pg_stat_activity: {e}"),
    };
    rows.iter()
        .map(|r| {
            let t: String = r.get(0);
            let s: Option<String> = r.get(1);
            let n: i64 = r.get(2);
            let old: i64 = r.get(3);
            format!("{t}/{}: {n} (oldest {old}s)", s.unwrap_or_else(|| "-".into()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Boot a sharded instance: `name` is its `--shard-id`, `ring` the whole
/// `--shard-ring` text (whose entry for `name` MUST be `meta` — a ring that
/// points a redirect at a port nobody holds fails the mount), `trees = None` for
/// SQLite under its own directory and `Some(uri)` for trees in shared PostgreSQL.
fn start(
    name: &str,
    ring: &str,
    control: &str,
    trees: Option<&str>,
    key: &str,
    meta: String,
    ctl: String,
) -> Node {
    start_swept(name, ring, control, trees, key, meta, ctl, None)
}

/// `sweep_secs` overrides `--shard-sweep-secs` (`None` = the built-in 5s), so a
/// test can MEASURE the window the operator is configuring instead of waiting
/// out the default on every run.
#[allow(clippy::too_many_arguments)]
fn start_swept(
    name: &str,
    ring: &str,
    control: &str,
    trees: Option<&str>,
    key: &str,
    meta: String,
    ctl: String,
    sweep_secs: Option<u64>,
) -> Node {
    let dir = tempfile::Builder::new()
        .prefix("grovefs_shard_")
        .tempdir()
        .unwrap();
    start_in(dir, name, ring, control, trees, key, meta, ctl, sweep_secs)
}

/// `start_swept` with the caller's OWN `--meta-dir`. A test that wants to
/// restart an instance under a DIFFERENT one — and so prove that whatever the
/// instance wrote into the shared placement table still describes its backend —
/// must be the party that owns both directories: `TempDir` deletes on drop, so
/// a directory a helper made is gone before the second boot could read it.
#[allow(clippy::too_many_arguments)]
fn start_in(
    dir: tempfile::TempDir,
    name: &str,
    ring: &str,
    control: &str,
    trees: Option<&str>,
    key: &str,
    meta: String,
    ctl: String,
    sweep_secs: Option<u64>,
) -> Node {
    let mut srv = MetaServer::new(&meta, dir.path())
        // `0` turns idle eviction off: the ONLY thing that may drop a tree in
        // these tests is the placement sweep, which is what is being measured.
        .with_engine_idle_secs(0)
        .with_control_listen(Some(ctl.clone()))
        .with_sharding(Some(ring.to_string()), Some(name.to_string()), None)
        .with_shard_sweep_secs(sweep_secs);
    srv = match trees {
        // A PostgreSQL tree store IS its own control plane, so it must not be
        // handed a second one (`serve()` refuses that combination outright).
        Some(uri) => srv.with_store(Some(uri.to_string())),
        None => srv.with_control_plane(Some(control.to_string())),
    };
    // The handle must be taken BEFORE `srv` moves into the serving thread.
    let stop = srv.stop_handle();
    let _srv = std::thread::spawn(move || {
        let _ = srv.serve();
    });
    let node = Node {
        dir,
        meta,
        ctl,
        key: key.to_string(),
        stop,
        _srv,
    };
    node.wait_up();
    node
}

/// Does `base`'s SQLite tree set contain `view`? (The PG store writes nothing
/// locally, so this is how a test proves WHICH instance materialized a tree.)
fn has_local_tree(base: &Path, view: &str) -> bool {
    let mut stack = vec![base.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().contains(view) {
                return true;
            }
            if p.is_dir() {
                stack.push(p);
            }
        }
    }
    false
}

/// `store.info`'s shard block, with the row a node name carries.
fn shard_of(info: &serde_json::Value, node: &str) -> serde_json::Value {
    info["shard"]["nodes"]
        .as_array()
        .expect("shard nodes")
        .iter()
        .find(|n| n["name"] == json!(node))
        .cloned()
        .unwrap_or_else(|| panic!("no shard row for '{node}' in {info}"))
}

/// Mint one admin credential in the shared control plane for this run. Returns
/// the presentation string (`create_for` hands back the full `<id>:<secret>`, not
/// a bare secret) and the id, so teardown can delete the row.
fn admin_key(control: &str, base: &Path, label: &str) -> (String, String) {
    let store = ApiKeyStore::open_for(base, Some(control)).expect("open key store");
    let (id, full) = store
        .create_for(label, Scope::Admin)
        .expect("mint admin key");
    (full, id)
}

/// The placement table as THIS run sees it: every `(view, meta)` row whose view
/// name carries this process's tag.
///
/// Read straight from the shared control plane rather than off `store.info`'s
/// counts, because the ADR-0006 §2 invariant is about which NAMES are keys — a
/// count cannot tell a base row from a derived one, and the bug this catches is
/// precisely a derived row sitting beside its base and naming another instance.
fn placement_rows(pg: &str, ring: &str, me: &str, tag: &str) -> Vec<(String, String)> {
    let s = Shard::new(
        ring,
        Some(me),
        None,
        pg.to_string(),
        "sqlite (local)".to_string(),
    )
    .expect("shard handle for the placement read");
    s.placement_rows()
        .expect("read meta_placement")
        .into_iter()
        .filter(|(v, _)| v.starts_with(tag))
        .collect()
}

/// The `store` column of ONE view's row, read straight from the shared table.
/// `store.info`'s counts fold a row into a view tally; what the router compares
/// is the PAIR `(meta, store)`, and a bug in the backend half of it is invisible
/// in every per-node number.
fn placement_store(pg: &str, view: &str) -> String {
    let mut c = postgres::Client::connect(pg, postgres::NoTls).expect("pg for the read");
    c.query(
        "SELECT store FROM grovefs_control.meta_placement WHERE view = $1",
        &[&view],
    )
    .expect("read the store column")
    .into_iter()
    .next()
    .expect("the row is still there")
    .get::<_, String>(0)
}

/// Name a backend in one row by hand, which is the only way to reach the
/// disagreement a running deployment can actually be in: `view move` and the
/// mount-time claim always write `meta` and `store` as one unit, so the shape
/// the router refuses comes from a `--meta-store` changed under the process, a
/// row restored onto another box, or an older binary's stamp.
fn write_placement_store(pg: &str, view: &str, to: &str) {
    let mut c = postgres::Client::connect(pg, postgres::NoTls).expect("pg for the edit");
    c.execute(
        "UPDATE grovefs_control.meta_placement SET store = $1 WHERE view = $2",
        &[&to, &view],
    )
    .expect("name another backend in the row");
}

/// Remove the key this run minted, so a shared database is left as it was found.
fn cleanup(control: &str, base: &Path, key_id: &str) {
    if let Ok(store) = ApiKeyStore::open_for(base, Some(control)) {
        let _ = store.delete(key_id);
    }
}

/// Sessions the server attributes to one lane, by `application_name`.
///
/// `pg_stat_activity` counts a WHOLE cluster, so any number read from it is
/// somebody else's as much as this run's — which is exactly why the shard pool
/// announces itself: this is the one connection budget whose shape the code
/// under test decides, and the one number a `max_connections` argument can
/// therefore be held to.
fn pg_lane_sessions(pg: &str, name: &str) -> i32 {
    let mut c = postgres::Client::connect(pg, postgres::NoTls).expect("pg for the lane read");
    c.query_one(
        "SELECT count(*)::int4 FROM pg_stat_activity WHERE application_name = $1",
        &[&name],
    )
    .expect("pg_stat_activity by application_name")
    .get(0)
}

/// The mount plane's answer for one view: a handle, or the refusal's text.
type Burst = Result<RemoteMeta, String>;

/// A burst of mounts ABOVE the warm-session cap is served, and the connection
/// count it costs is the cap — never the burst.
///
/// The missing case this closes: `Shard::checkout` answers a mount from one of
/// the two standing-by sessions `SHARD_POOL_MAX` allows and opens a session
/// itself when none is free, and `Shard::requeue` keeps those two and CLOSES the
/// rest. The shape of that policy is pinned in the unit tests
/// (`remote::meta::shard::tests`), where it can be enumerated exhaustively;
/// what only a real run can show is that the burst actually MOUNTS instead of
/// failing, and that the ceiling it promised holds on the server side as well as
/// in this process's own accounting.
///
/// Which of the two counters a use lands on is decided by wall-clock scheduling,
/// so NOTHING here asserts a cold/warm split — six threads that happen to
/// serialize would make any such number a lie, and ADR-0007 is the record of
/// what asserting it cost. The assertions are the three that are true under
/// every schedule: every mount succeeded, the standing-by count never passed the
/// cap, and the lane the server sees stayed at the deployment's budget instead
/// of at the traffic.
#[test]
fn a_burst_above_the_warm_cap_is_served_without_growing_the_lane() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}b", std::process::id());
    let n_a = format!("{tag}b1");
    let n_b = format!("{tag}b2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    // Six views, created one at a time: the claim is about the MOUNT burst, and
    // a `view create` that raced here would put the pin's pool use in the same
    // window for no reason.
    let names: Vec<String> = (0..6).map(|i| format!("{tag}v{i}")).collect();
    for v in &names {
        m1.gov()
            .call("view.create", json!({"view": v}))
            .unwrap_or_else(|e| panic!("create '{v}': {e}"));
    }
    let cap = m1.info()["shard"]["warmSessionCap"]
        .as_u64()
        .expect("the cap is reported") as i32;
    assert_eq!(cap, 2, "the shard pool's documented cap moved");
    // What the two instances are allowed to hold between them, and what the
    // burst is NOT allowed to turn that into.
    let budget = 2 * cap;

    // ---- the burst --------------------------------------------------------
    let mut jobs = Vec::new();
    for v in names.clone() {
        let addr = format!("127.0.0.1:{m1p}");
        jobs.push(std::thread::spawn(move || -> Burst {
            RemoteMeta::new(&addr, &v).map_err(|e| e.to_string())
        }));
    }
    let mut mounts = Vec::new();
    for (i, j) in jobs.into_iter().enumerate() {
        let r = match j.join() {
            Ok(r) => r,
            Err(_) => panic!("mount thread '{}' panicked", names[i]),
        };
        match r {
            Ok(m) => mounts.push(m),
            Err(e) => panic!(
                "mount '{name}' failed at {i} of a {}-deep burst above a {cap}-session pool: {e}",
                names.len(),
                name = names[i]
            ),
        }
    }

    // ---- this process's own accounting says the ceiling held ---------------
    let d = m1.info()["shard"].clone();
    let warm = d["warmSessions"].as_u64().expect("warmSessions");
    let cold = d["coldOpens"].as_u64().expect("coldOpens");
    let hits = d["warmHits"].as_u64().expect("warmHits");
    let shed = d["shedSessions"].as_u64().expect("shedSessions");
    eprintln!("shard_routing: burst dial warm={warm}/{cap} cold={cold} hits={hits} shed={shed}");
    assert!(
        (warm as i32) <= cap,
        "{} sessions stand by in a pool capped at {cap}",
        warm
    );
    // Every use increments exactly ONE of the two, so their sum is the traffic
    // this instance answered — six mounts plus the pins and the panel reads
    // above. It is the check that the counters measure the same thing, not a
    // second copy of a number someone else could move.
    assert!(
        hits + cold >= 6,
        "a burst of six mounts was not counted: hits={hits} cold={cold}"
    );

    // ---- and the server sees the deployment's budget, not the traffic ------
    // A shed session is dropped on return, so its backend ends; give the server
    // a bounded moment to say so, then hold it to the budget.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut seen = pg_lane_sessions(&pg, "grovefs-shard");
    while seen > budget && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        seen = pg_lane_sessions(&pg, "grovefs-shard");
    }
    assert!(
        seen <= budget,
        "a {n}-deep burst against a {cap}-session pool left {seen} sessions on the server for \
         two instances (budget {budget}); who holds what: {h}",
        n = names.len(),
        h = pg_holders(&pg),
    );

    // The mounts stay open through the check above: a burst that was SERVED must
    // not have been served by a session that then got closed under it.
    for (i, v) in names.iter().enumerate() {
        let m = &mounts[i];
        m.create_node(ROOT_INO, v, false, Some("k"), 0o0644, UID, GID)
            .unwrap_or_else(|e| panic!("mount '{v}' answered the handshake and cannot write: {e}"));
    }
    drop(mounts);
    for v in &names {
        m1.gov()
            .call("view.rm_base", json!({"view": v}))
            .expect("teardown");
    }
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "the burst left placement rows behind"
    );
    // Both ring members were live for the whole case, and neither may have kept
    // a session past its own pool.
    for n in [&m1, &m2] {
        let d = n.info()["shard"].clone();
        assert!(
            d["warmSessions"].as_u64().unwrap() <= d["warmSessionCap"].as_u64().unwrap(),
            "a pool reported more standing by than its cap"
        );
    }
    cleanup(&pg, scratch.path(), &key_id);
}

#[test]
fn sqlite_trees_shard_across_two_instances() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}a", std::process::id());
    // Node names carry the pid. `meta_placement` is one table in a shared
    // database, and a row written by an earlier run that died before its
    // teardown would be counted against a node that merely happens to share the
    // name — so a run that owns its names is the only way the counts below mean
    // what they say.
    let n_a = format!("{tag}m1");
    let n_b = format!("{tag}m2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    let va = format!("{tag}va");
    let vb = format!("{tag}vb");

    // ---- create lands on the instance that was asked, and records it --------
    m1.gov()
        .call("view.create", json!({"view": va}))
        .expect("create va on m1");
    m2.gov()
        .call("view.create", json!({"view": vb}))
        .expect("create vb on m2");

    // A peer asked to create the SAME name refuses instead of building a second
    // tree behind it, and names the node whose disk holds it (the mount address,
    // NOT a governance port — the ring stores where clients dial, and inventing
    // `mount port + 1` here would be a pasteable command that cannot be reached).
    let e = m2
        .gov()
        .call("view.create", json!({"view": va}))
        .expect_err("m2 must not create a view m1 holds");
    assert!(
        e.contains(&format!("placed on meta-server '{n_a}'")) && e.contains(&m1.meta),
        "unhelpful refusal: {e}"
    );
    one_line(&e);
    // The regression this guards: the ring stores the MOUNT address, and an
    // earlier wording pasted that one into `--control-server`, sending the
    // operator to a port that does not speak the governance protocol.
    assert!(
        !e.contains(&format!("--control-server {}", m1.meta)),
        "refusal dials the mount port as a control port: {e}"
    );

    // ---- the mount is routed, not proxied ----------------------------------
    // Two timings taken back to back on the SAME instance, so they compare: the
    // view this process owns, then the one it has to hand off.
    let t_home = Instant::now();
    let _mh = RemoteMeta::new(&m2.meta, &vb).expect("mount vb at its own home");
    let home_took = t_home.elapsed();
    // Snapshot m2's engine cache NOW, before the redirect: what changes from here
    // on is attributable to the redirect alone.
    let pre2 = m2.info();
    // Dialed at the WRONG instance, and it still opens: the redirect is answered
    // inside the connect walk.
    let t0 = Instant::now();
    let m = RemoteMeta::new(&m2.meta, &va).expect("mount va through m2");
    // Printed, not asserted: ADR-0006 quotes the real cost of a mount that has
    // to be redirected (one placement read + one extra handshake).
    eprintln!(
        "timings: mount at its own home {home_took:?}; mount dialed at the wrong instance {:?} \
         (placement read + one extra handshake)",
        t0.elapsed()
    );
    let ino = m
        .create_node(
            ROOT_INO,
            "from-elsewhere",
            false,
            Some("k"),
            0o0644,
            UID,
            GID,
        )
        .expect("write through the redirected mount");
    assert_eq!(
        m.getattr(ino).map(|n| n.kind),
        Some(NodeKind::Regular),
        "the mount that was redirected did not serve the tree"
    );
    // The tree lives on m1 alone: m2 never materialized one, and m2 holds no
    // engine for it either — routing is a per-connection decision, so the
    // steady state costs m2 nothing.
    assert!(has_local_tree(m1.dir.path(), &va), "m1 must hold va's tree");
    assert!(
        !has_local_tree(m2.dir.path(), &va),
        "m2 served a redirect it should only have ANSWERED"
    );
    let i1 = m1.info();
    let i2 = m2.info();
    assert_eq!(i1["shard"]["self"], json!(n_a));
    assert_eq!(i2["shard"]["self"], json!(n_b));
    assert_eq!(
        i1["shard"]["controlPlane"],
        json!("separate --control-plane")
    );
    assert_eq!(shard_of(&i1, &n_a)["views"], json!(1), "va on m1");
    assert_eq!(shard_of(&i1, &n_b)["views"], json!(1), "vb on m2");
    assert_eq!(shard_of(&i1, &n_a)["here"], json!(true));
    assert_eq!(i1["views"], json!(1), "m1 holds exactly va's tree");
    assert_eq!(i2["views"], json!(1), "m2 holds only its own vb");
    // The instance that only ANSWERED a redirect cached nothing: routing is a
    // per-connection decision, so a foreign view costs the peer no engine.
    assert_eq!(
        i2["residentEngines"], pre2["residentEngines"],
        "m2 cached a view it only redirected: {i2}"
    );
    assert!(
        i1["residentEngines"].as_u64().unwrap_or(0) >= 1,
        "the home instance must hold the engine the mount is using: {i1}"
    );

    // ---- destroy follows the same rule -------------------------------------
    let e = m2
        .gov()
        .call("view.rm_base", json!({"view": va}))
        .expect_err("m2 must not delete a view m1 holds");
    assert!(
        e.contains(&format!("placed on meta-server '{n_a}'")),
        "unhelpful refusal: {e}"
    );
    one_line(&e);
    m1.gov()
        .call("view.rm_base", json!({"view": va}))
        .expect("the home instance deletes its own view");
    // The row went with the tree, so the counts move too — this is what makes
    // `store.info` a live picture instead of a list of what was once created.
    assert_eq!(shard_of(&m1.info(), &n_a)["views"], json!(0));
    assert_eq!(shard_of(&m2.info(), &n_b)["views"], json!(1));

    // ---- cross-instance move is refused unless the tree is reachable -------
    // vb's tree is m2's local SQLite file: m1 cannot adopt a name whose bytes it
    // does not have, and saying so beats creating an empty schema under the name.
    let e = m1
        .gov()
        .call("view.move_meta", json!({"view": vb, "to": n_a.clone()}))
        .expect_err("a SQLite tree needs export/import first");
    assert!(
        e.contains("view export") || e.contains("--meta-store"),
        "unhelpful refusal: {e}"
    );
    one_line(&e);
    // Asking the instance that already holds it is a no-op, not an error.
    m2.gov()
        .call("view.move_meta", json!({"view": vb, "to": n_b.clone()}))
        .expect("moving to the current home is idempotent");
    // A `to` that names someone else is refused by the process that got it.
    let e = m2
        .gov()
        .call("view.move_meta", json!({"view": vb, "to": n_a.clone()}))
        .expect_err("m2 must not answer for m1");
    assert!(e.contains(&n_a), "unhelpful refusal: {e}");
    one_line(&e);

    m2.gov()
        .call("view.rm_base", json!({"view": vb}))
        .expect("teardown vb");
    cleanup(&pg, scratch.path(), &key_id);
}

#[test]
fn a_moved_view_follows_its_open_mount() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}b", std::process::id());
    // Unique node names, for the reason spelled out in the test above.
    let n_a = format!("{tag}p1");
    let n_b = format!("{tag}p2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    // Both instances put their TREES in the shared database, which is what makes
    // a move legal at all: the bytes are reachable from the target, so no export
    // step and no second copy is involved.
    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let n1 = start(
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let n2 = start(
        &n_b,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let v = format!("{tag}mv");
    n1.gov()
        .call("view.create", json!({"view": v}))
        .expect("create on n1");
    assert_eq!(shard_of(&n1.info(), &n_a)["views"], json!(1));
    assert_eq!(n1.info()["shard"]["controlPlane"], json!("tree backend"));

    // An open mount on the home instance, with a directory in it.
    let m = RemoteMeta::new(&n1.meta, &v).expect("mount on the home instance");
    m.create_node(ROOT_INO, "before", true, None, 0o0755, UID, GID)
        .expect("mkdir before the move");

    // Move it, asked at the TARGET — the only process that can promise the tree
    // is reachable where it claims to be.
    let r = n2
        .gov()
        .call("view.move_meta", json!({"view": v, "to": n_b.clone()}))
        .expect("adopt the view on n2");
    // Measured from the moment the row flipped, not from the moment the test
    // notices: this is the window a client is talking to the wrong instance in.
    let t_move = Instant::now();
    assert!(
        r.to_string().contains(&n_b),
        "the move reply should name the new home: {r}"
    );
    assert_eq!(shard_of(&n2.info(), &n_b)["views"], json!(1));
    assert_eq!(shard_of(&n2.info(), &n_a)["views"], json!(0));

    // The old instance reads the table on its sweep tick and drops the tree.
    // Until it does, ops on the open mount are STILL served locally — so "did
    // the mount follow?" is only a meaningful question once the engine cache is
    // empty, and this instance holds nothing but `v`, so its count going to zero
    // is a per-view proof. Then the mount's next op gets `E_SHARD` + hang-up,
    // re-handshakes to the new home, and lands there. Nothing re-opens it by
    // hand.
    let deadline = Instant::now() + Duration::from_secs(20);
    while n1.info()["residentEngines"].as_u64() != Some(0) {
        if Instant::now() >= deadline {
            panic!("the old instance never released the view: {}", n1.info());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let t_release = t_move.elapsed();
    let t_op = Instant::now();
    let ino = m.create_node(ROOT_INO, "after", false, Some("k2"), 0o0644, UID, GID);
    assert_ne!(ino.expect("the mount never followed the view"), 0);
    eprintln!(
        "timings: sweep released the view {:?} after the row flipped; the first op on \
         the still-open mount followed it in {:?}",
        t_release,
        t_op.elapsed()
    );
    // The new home is the one holding the engine now, and the old one holds none.
    assert!(
        n2.info()["residentEngines"].as_u64().unwrap_or(0) >= 1,
        "the target never took the tree over"
    );
    assert_eq!(
        n1.info()["residentEngines"].as_u64(),
        Some(0),
        "the old instance served the view again after releasing it"
    );
    // One tree, seen from both instances: the file created BEFORE the move is
    // still there next to the one created AFTER it migrated.
    let names: Vec<String> = m
        .readdir(ROOT_INO)
        .into_iter()
        .map(|n| n.name)
        .filter(|n| n != ".")
        .collect();
    assert!(
        names.iter().any(|n| n == "before") && names.iter().any(|n| n == "after"),
        "listing after the move lost a directory: {names:?}"
    );
    // And the home instance is now the one holding the engine.
    assert_eq!(shard_of(&n1.info(), &n_b)["views"], json!(1));

    n2.gov()
        .call("view.rm_base", json!({"view": v}))
        .expect("teardown the moved view");
    cleanup(&pg, scratch.path(), &key_id);
}

/// The sweep interval is a knob, not a constant. A deployment that would rather
/// close the window in which BOTH instances still hold a moved tree asks for a
/// shorter one (here through the same setter `--shard-sweep-secs` calls) and
/// gets a proportionally shorter window — measured against the default's ~4.7s
/// so the two cannot be confused, and with the SAME end state: the open mount
/// still follows the row.
///
/// The last section runs the same verb TWELVE times, in pairs aimed at opposite
/// instances, because a `view move` is typed by a person and nothing serializes
/// two of them: what has to survive that is a placement table holding one
/// complete row at every instant, and one instance serving the tree at the end.
#[test]
fn a_shorter_sweep_shortens_the_window_a_deposed_instance_holds_the_tree() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}sw", std::process::id());
    let n_a = format!("{tag}p1");
    let n_b = format!("{tag}p2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));
    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    // ONE SECOND, set the way the flag sets it.
    let n1 = start_swept(
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
        Some(1),
    );
    let n2 = start_swept(
        &n_b,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
        Some(1),
    );
    let v = format!("{tag}sv");
    n1.gov()
        .call("view.create", json!({"view": v}))
        .expect("create on n1");
    let m = RemoteMeta::new(&n1.meta, &v).expect("mount on the home instance");
    m.create_node(ROOT_INO, "before", true, None, 0o0755, UID, GID)
        .expect("mkdir before the move");

    let r = n2
        .gov()
        .call("view.move_meta", json!({"view": v, "to": n_b.clone()}))
        .expect("adopt the view on n2");
    let t_move = Instant::now();
    // The reply quotes the CONFIGURED window, not a hard-coded one — this is the
    // text an operator reads before deciding whether to wait.
    assert!(
        r.to_string().contains("1s"),
        "the move reply did not name the configured sweep: {r}"
    );

    let deadline = Instant::now() + Duration::from_secs(20);
    while n1.info()["residentEngines"].as_u64() != Some(0) {
        if Instant::now() >= deadline {
            panic!("the old instance never released the view: {}", n1.info());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let t_release = t_move.elapsed();
    eprintln!(
        "timings: a 1s sweep released the view {t_release:?} after the row flipped (the 5s \
         default measures ~4.7s in the test above)"
    );
    assert!(
        t_release < Duration::from_secs(3),
        "a 1s sweep only released the tree after {t_release:?}: the configured interval was ignored"
    );
    // THE SWEEP, ATTESTED: the shard block now carries how many trees THIS
    // instance dropped and when, so the `residentEngines == 0` the loop waited
    // for is backed by a reported fact instead of a log nobody kept.
    let i = n1.info();
    assert!(
        i["shard"]["evictedTotal"]
            .as_u64()
            .filter(|n| *n >= 1)
            .is_some(),
        "the sweep dropped the tree and reported nothing: {i}"
    );
    let at = i["shard"]["lastEvictedAt"]
        .as_str()
        .expect("a drop that happened must carry an instant");
    assert!(
        chrono::DateTime::parse_from_rfc3339(at).is_ok(),
        "unparsable lastEvictedAt: {at}"
    );
    // The instance that GAINED the tree dropped nothing to gain it.
    assert_eq!(n2.info()["shard"]["evictedTotal"], json!(0));
    // Same outcome as the default interval: the mount follows to the new home.
    let ino = m.create_node(ROOT_INO, "after", false, Some("k2"), 0o0644, UID, GID);
    assert_ne!(ino.expect("the mount never followed the view"), 0);
    assert_eq!(shard_of(&n1.info(), &n_b)["views"], json!(1));

    // ---- two operators, one view, one second ------------------------------
    // The verb the sections above ran once at a time is typed by a PERSON, and
    // nothing about it is single-writer: a runbook and an operator can name
    // DIFFERENT targets for the SAME view in the same second. What the ring
    // requires is not that one of them wins — it is that the table never holds
    // anything but ONE complete row, so that at every instant the name has
    // exactly one home, the `(meta, store)` pair always belongs to a single
    // process, and the instance that ends up not named gives the tree up just
    // the same. TWO calls at a time over six rounds, because every session this
    // binary opens stays open for its whole life (the closed record at the foot
    // of this file is what a wider burst costs: the server's `max_connections` —
    // measured 2026-11-28 at 96 of 100 with eight simultaneous moves — rather
    // than the behaviour under test).
    let mut landed = 0usize;
    for round in 0..6 {
        let mut jobs = Vec::new();
        for (node, ctl) in [(&n_a, n1.ctl.clone()), (&n_b, n2.ctl.clone())] {
            let (node, key, view) = (node.clone(), key.clone(), v.clone());
            jobs.push(std::thread::spawn(move || {
                let r = ControlClient::new(&ctl, &key)
                    .call("view.move_meta", json!({"view": view, "to": node.clone()}));
                (node, r)
            }));
        }
        for j in jobs {
            let (node, r) = j.join().expect("a concurrent `view move` thread panicked");
            let value = r.unwrap_or_else(|e| panic!("round {round}: a move failed: {e}"));
            let text = value
                .as_str()
                .unwrap_or_else(|| panic!("the move reply was not a message: {value}"))
                .to_string();
            let other = if node == n_a { &n_b } else { &n_a };
            assert!(text.contains(&v), "a reply did not name its view: {text}");
            one_line(&text);
            // Every reply names the instance that ANSWERED as its destination —
            // and never the other one, which is what a caller who typed the
            // wrong port would have to be told about.
            if text.starts_with("moved") {
                landed += 1;
                assert!(
                    text.contains(&format!("to '{node}'")),
                    "a move did not name its own node as the destination: {text}"
                );
                assert!(
                    !text.contains(&format!("to '{other}'")),
                    "'{node}' reported moving the view to '{other}': {text}"
                );
            } else {
                assert!(
                    text.contains(&format!("on '{node}'")),
                    "a no-op move did not name its own node: {text}"
                );
            }
        }
    }
    // The rounds must have been CONTESTS, not twelve no-ops.
    assert!(
        landed >= 2,
        "{landed} of 12 calls actually moved the view: the two writers never contended"
    );
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert_eq!(
        rows.len(),
        1,
        "concurrent moves grew a second row for one view: {rows:?}"
    );
    assert_eq!(rows[0].0, v);
    let winner = rows[0].1.clone();
    assert!(
        winner == n_a || winner == n_b,
        "the row names a node neither move nominated: {winner}"
    );
    // THE PAIR, NOT THE HALVES: `adopt` writes `meta`, `store` and `updated_at`
    // in one transaction, so no interleaving of the two operators can leave a
    // row naming one instance with the other's backend — the disagreement
    // `a_three_node_ring_routes_by_the_row_not_by_adjacency` shows a mount
    // refusing. Since ADR-0008 the two instances' `store` strings are the SAME
    // (both spell one PostgreSQL), so this equality no longer says WHICH
    // process wrote the row — `meta` does that, and the pair assertion is here
    // to catch a row assembled out of two writers' halves. The backend column
    // is measured against a changed `--meta-dir` by
    // `a_moved_meta_dir_keeps_serving_the_rows_it_wrote`.
    let mut c = postgres::Client::connect(&pg, postgres::NoTls).expect("pg for the read");
    let store = c
        .query(
            "SELECT store FROM grovefs_control.meta_placement WHERE view = $1",
            &[&v],
        )
        .expect("read the store column")
        .into_iter()
        .next()
        .expect("the row survived the race")
        .get::<_, String>(0);
    drop(c);
    let (win, lose) = if winner == n_a { (&n1, &n2) } else { (&n2, &n1) };
    let win_backend = win.info()["shard"]["backend"]
        .as_str()
        .expect("a sharded instance reports its tree backend")
        .to_string();
    assert_eq!(
        store, win_backend,
        "the winning row pairs '{winner}' with a backend it does not serve: {store}"
    );
    assert!(
        !store.contains("grovepw"),
        "the shared placement table carries a password: {store}"
    );
    // ONE HOME, END_TO_END: the instance the row does not name gives the tree up
    // on its own sweep, and a mount aimed there is served by the winner — which
    // ends up holding the only engine.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let l = lose.info();
        let idle = l["residentEngines"].as_u64() == Some(0);
        let clean = l["shard"]["homeMismatch"]
            .as_array()
            .map(|a| a.is_empty())
            == Some(true);
        if idle && clean {
            break;
        }
        if Instant::now() >= deadline {
            panic!("the deposed instance never gave the view up: {l}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let after = RemoteMeta::new(&lose.meta, &v)
        .expect("a mount at the instance that lost the race follows the row");
    after
        .create_node(ROOT_INO, "after-the-race", true, None, 0o755, UID, GID)
        .expect("the write lands on the winner");
    assert!(
        win.info()["residentEngines"]
            .as_u64()
            .filter(|n| *n >= 1)
            .is_some(),
        "the winner served the view with no engine of its own"
    );
    assert_eq!(
        lose.info()["residentEngines"],
        json!(0),
        "both instances served one view after the race"
    );

    // The row may name either instance now, so teardown asks BOTH and ignores
    // the peer's refusal — the assertion is about the table being empty after.
    for node in [&n1, &n2] {
        let _ = node
            .gov()
            .call("view.rm_base", json!({"view": v.clone()}));
    }
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "a placement row survived the tree it named"
    );
    cleanup(&pg, scratch.path(), &key_id);
}

/// The shard block's arithmetic, against a REAL placement table. `views` counts
/// physical base trees and `rows` counts the rows behind them, `lastUpdatedAt`
/// is the table's own text, `sweepMs` is the window that was configured and
/// `homeMismatch` is the split-write window made visible instead of being
/// something an operator reads out of a restarted process's log. `evictedTotal`/
/// `lastEvictedAt` are the other half of that: what the sweep has already done
/// here, including the honest answer of "nothing, yet".
#[test]
fn store_info_reports_the_placement_rows_behind_its_view_count() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}si", std::process::id());
    let n_a = format!("{tag}p1");
    let n_b = format!("{tag}p2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));
    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    // A sweep that CANNOT run inside the test: the window being described has to
    // still be open when the page is read, and `0` is refused at startup because
    // a table that is never re-read is a frozen placement.
    let n1 = start_swept(
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
        Some(600),
    );
    let n2 = start_swept(
        &n_b,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
        Some(600),
    );
    let v = format!("{tag}iv");
    n1.gov()
        .call("view.create", json!({"view": v}))
        .expect("create on n1");
    let _m = RemoteMeta::new(&n1.meta, &v).expect("mount on the home instance");

    let i = n1.info();
    assert_eq!(i["shard"]["self"], json!(n_a));
    assert_eq!(
        i["shard"]["sweepMs"],
        json!(600_000),
        "the reported window must be the configured one, not the built-in default"
    );
    let home = shard_of(&i, &n_a);
    assert_eq!(home["views"], json!(1));
    assert_eq!(home["rows"], json!(1), "one base tree, one row");
    assert!(home["here"].as_bool().unwrap());
    // The stamp travels as the table writes it, so it must parse as the RFC3339
    // text `Shard` puts there — an operator greps this against a peer's log.
    let at = home["lastUpdatedAt"]
        .as_str()
        .expect("a placed view carries an updated_at");
    assert!(
        chrono::DateTime::parse_from_rfc3339(at).is_ok(),
        "unparsable updated_at: {at}"
    );
    assert!(i["shard"]["homeMismatch"].as_array().unwrap().is_empty());
    // Nothing has been dropped HERE, and the block says so rather than omitting
    // the fields: `0` and `null` are answers, not gaps.
    assert_eq!(i["shard"]["evictedTotal"], json!(0));
    assert_eq!(i["shard"]["lastEvictedAt"], serde_json::Value::Null);

    // Move it, asked at the TARGET, and leave the row as the only message: with
    // a 600s sweep nothing else tells the old instance it was deposed.
    n2.gov()
        .call("view.move_meta", json!({"view": v, "to": n_b.clone()}))
        .expect("adopt the view on n2");
    let i = n1.info();
    assert_eq!(
        shard_of(&i, &n_a)["views"],
        json!(0),
        "the row no longer names this instance"
    );
    assert_eq!(shard_of(&i, &n_b)["views"], json!(1));
    assert_eq!(shard_of(&i, &n_b)["rows"], json!(1));
    // THE WINDOW, MADE VISIBLE: the table says `n_b`, this process still holds
    // the engine. A nonzero `residentEngines` beside a zero `views` is exactly
    // what `evict_misplaced` is waiting to close.
    assert!(
        i["shard"]["homeMismatch"]
            .as_array()
            .unwrap()
            .contains(&json!(v.clone())),
        "the deposed instance reported nothing about the tree it still holds: {i}"
    );
    assert!(
        n1.info()["residentEngines"].as_u64().unwrap_or(0) >= 1,
        "the tree was dropped although the sweep is set to 600s"
    );
    // A flipped ROW is not a drop: the sweep is asleep for another 600s, so the
    // tally must still read zero while `homeMismatch` names the tree above.
    // Conflating the two would make `evictedTotal` a re-labelled sweep counter.
    assert_eq!(i["shard"]["evictedTotal"], json!(0));
    // The NEW home never reports its own tree as misplaced.
    assert!(n2.info()["shard"]["homeMismatch"]
        .as_array()
        .unwrap()
        .iter()
        .all(|k| k != &json!(v)));

    // The table is shared with every other run against this database, so an
    // absolute total means nothing here — but the block's own arithmetic holds
    // for ANY content: one query, and every row either belongs to a ring node
    // or is named as an orphan.
    let sh = n2.info()["shard"].clone();
    let summed: u64 = sh["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["rows"].as_u64().unwrap())
        .sum();
    assert_eq!(
        sh["placementRows"].as_u64().unwrap(),
        summed + sh["orphanViews"].as_array().unwrap().len() as u64,
        "a placement row counted in no node and named in no orphan list: {sh}"
    );

    n2.gov()
        .call("view.rm_base", json!({"view": v}))
        .expect("teardown the moved view");
    cleanup(&pg, scratch.path(), &key_id);
}

/// `0` is REFUSED, not honored. `--engine-idle-secs 0` can mean "never" because
/// an idle engine costs nothing to keep; a placement table that is never
/// re-read is a deposed instance going on writing a tree whose row now names a
/// peer — a split write, which is the one thing sharding exists to prevent. The
/// check sits where every other ring mistake is caught (control plane missing,
/// `--shard-id` not in the ring): before a single client is served, so the
/// process exits instead of running with placement frozen.
#[test]
fn a_zero_sweep_fails_the_start_instead_of_freezing_placement() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}z0", std::process::id());
    let n_a = format!("{tag}p1");
    let m1p = free_port();
    let dir = tempfile::Builder::new()
        .prefix("grovefs_shard_")
        .tempdir()
        .unwrap();
    let err = MetaServer::new(&format!("127.0.0.1:{m1p}"), dir.path())
        .with_sharding(Some(format!("{n_a}=127.0.0.1:{m1p}")), Some(n_a.clone()), None)
        .with_control_plane(Some(pg))
        .with_shard_sweep_secs(Some(0))
        .serve()
        .expect_err("a 0 sweep must fail the start, not serve");
    let why = err.to_string();
    eprintln!("refused at start-up: {why}");
    assert!(why.contains("--shard-sweep-secs 0"), "wrong refusal: {why}");
    assert!(
        why.contains("split write"),
        "the refusal has to name what never sweeping costs: {why}"
    );
}

/// A derived view is a PRESENTATION over one base tree, so it lives where that
/// tree lives (ADR-0006 §2: "the placement row's key is the physical base view
/// name, after alias resolution and before lens/fork expansion"; §5.6: "derived
/// views travel with their base").
///
/// Routing the VISIBLE name instead put a second row beside the base's, and the
/// two could name different instances — after which the lens mounts nowhere:
/// the wrong instance redirected it to the base's home, which refused it over a
/// tree it had never materialized, and no governance verb could remove the row,
/// because `def.remove` keys off the definition and `view rm_base` off the base.
/// A lens whose base was never created is the worst case: the failed mount wrote
/// the row itself, then every later attempt was routed by it.
#[test]
fn a_lens_routes_by_its_base_and_owns_no_placement_row() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}c", std::process::id());
    let n_a = format!("{tag}r1");
    let n_b = format!("{tag}r2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    // A base on m1, and a lens over it whose NAME would hash to m2 if the
    // visible name were ever the sharding key.
    let base = format!("{tag}rbase");
    let lens = format!("lens_{tag}rlens");
    m1.gov()
        .call("view.create", json!({"view": base}))
        .expect("create the base on m1");
    let mb = RemoteMeta::new(&m1.meta, &base).expect("mount the base at home");
    mb.create_node(ROOT_INO, "kept", true, None, 0o0755, UID, GID)
        .expect("mkdir in the base");
    m1.gov()
        .call(
            "def.put",
            json!({"name": lens, "text": format!("base {base}\nhide /gone\n")}),
        )
        .expect("publish the lens");

    // The lens mounts at BOTH instances: at its base's home directly, at the
    // peer through the redirect the BASE's row answers (that is the whole point
    // of §5.6 — a derived name never needs a row of its own).
    let _l1 = RemoteMeta::new(&m1.meta, &lens).expect("the lens must mount at its base's home");
    let l2 = RemoteMeta::new(&m2.meta, &lens).expect("the lens must follow its base to m1");
    let names: Vec<String> = l2
        .readdir(ROOT_INO)
        .into_iter()
        .map(|n| n.name)
        .filter(|n| n != ".")
        .collect();
    assert!(
        names.iter().any(|n| n == "kept"),
        "the lens mounted through the peer did not show its base's tree: {names:?}"
    );

    // The table's shape: ONE row for this run, keyed by the base, pointing at
    // the instance that holds the tree. No derived key, no duplicate.
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert!(
        !rows.iter().any(|(v, _)| v == &lens),
        "a derived name took a placement row of its own: {rows:?}"
    );
    assert_eq!(
        rows.as_slice(),
        [(base.clone(), n_a.clone())].as_slice(),
        "the placement table must hold the base, once, on its home"
    );

    // A lens whose BASE WAS NEVER CREATED is the shape that used to poison the
    // name: the mount fails, and it must fail without leaving a row.
    let ghost = format!("{tag}rghost");
    let ghost_lens = format!("lens_{tag}rghost");
    m1.gov()
        .call(
            "def.put",
            json!({"name": ghost_lens, "text": format!("base {ghost}\nhide /gone\n")}),
        )
        .expect("publish a lens over a base that does not exist");
    for port in [m1p, m2p] {
        let e = RemoteMeta::new(&format!("127.0.0.1:{port}"), &ghost_lens)
            .err()
            .unwrap_or_else(|| panic!("a lens over a missing base mounted at {port}"));
        assert!(
            e.to_string().contains("has no physical tree"),
            "unhelpful refusal: {e}"
        );
        one_line(&e.to_string());
    }
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert!(
        !rows.iter().any(|(v, _)| v.starts_with("lens_")),
        "a failed mount wrote a placement row: {rows:?}"
    );
    assert!(
        !rows.iter().any(|(v, _)| v == &ghost),
        "the missing base was placed by a mount it never served: {rows:?}"
    );

    // Teardown, and the run's rows go with it — nothing here outlives the tree.
    m1.gov()
        .call("def.remove", json!({"name": lens}))
        .expect("drop the lens");
    m1.gov()
        .call("def.remove", json!({"name": ghost_lens}))
        .expect("drop the ghost lens");
    m1.gov()
        .call("view.rm_base", json!({"view": base}))
        .expect("teardown the base");
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "placement rows outlived the tree they named"
    );
    cleanup(&pg, scratch.path(), &key_id);
}

/// The SECOND spelling of the fold rule: a FORK, which is the definition kind
/// that owns a metadata tree of its own. The lens case above measures a name with
/// no storage behind it; a fork has storage, so the placement question is sharper
/// — "where is the tree my content refs resolve against", and the answer is its
/// base, not its own name.
///
/// The rule is now written once (`def_routing_base`, used by `M_OPEN`'s routing
/// key and by `store.info`'s bulk fold), and this case is the end-to-end half of
/// that: when the two spellings drift apart, an operator gets a fork row beside
/// the base's naming another instance, and the fork then mounts nowhere — the
/// same dead end the lens case documents, one definition kind later. Nothing here
/// exercised a fork at all before, which is exactly how a second spelling stays
/// wrong.
#[test]
fn a_fork_routes_by_its_base_and_owns_no_placement_row() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}f", std::process::id());
    let n_a = format!("{tag}f1");
    let n_b = format!("{tag}f2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    // Trees in the shared PostgreSQL, which is the only shape where a fork can
    // exist at all next to a shared control plane: `fork.create` copies a
    // PHYSICAL tree through the control backend (`pg_store`'s own verdict), so a
    // deployment whose trees live on one instance's disk and whose definitions
    // live in PostgreSQL has no fork path — the base it looks for is not in the
    // database the def was written against. The routing question this case is
    // about does not depend on which backend holds the copy.
    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    let base = format!("{tag}fb");
    let fk = format!("{tag}ff");
    m1.gov()
        .call("view.create", json!({"view": base}))
        .expect("create the base at m1");
    let mb = RemoteMeta::new(&m1.meta, &base).expect("mount the base");
    mb.create_node(ROOT_INO, "seeded", true, None, 0o0755, UID, GID)
        .expect("mkdir in the base before the fork");
    m1.gov()
        .call("fork.create", json!({"base": base, "name": fk}))
        .expect("fork the base at its home instance");
    // The definition is a SECOND call, exactly as `grovefs view fork` sequences it
    // (`fork.create` builds the tree, the CLI writes `fork <base>` and prints the
    // text it wrote). The order matters for this case's claim: the fold reads the
    // DEFINITION, so a fork tree whose def is not in the control plane yet is a
    // plain physical name to the router and claims a row under its own name — the
    // console passes `with_def` to have the server write both in one call for the
    // same reason.
    m1.gov()
        .call(
            "def.put",
            json!({"name": fk, "text": format!("fork {base}\n")}),
        )
        .expect("record the fork definition");

    // The fork mounts at BOTH instances: at its base's home directly, at the peer
    // through the redirect the BASE's row answers — the fold, seen as a route.
    let f1 = RemoteMeta::new(&m1.meta, &fk).expect("a fork must mount at its base's home");
    let f2 = RemoteMeta::new(&m2.meta, &fk).expect("a fork must follow its base to its home");
    let names: Vec<String> = f2
        .readdir(ROOT_INO)
        .into_iter()
        .map(|n| n.name)
        .filter(|n| n != ".")
        .collect();
    assert!(
        names.iter().any(|n| n == "seeded"),
        "the fork mounted through the peer does not show the tree it was seeded from: {names:?}"
    );

    // The fold measured on the TABLE, not in a message: ONE row, keyed by the
    // BASE, on the home instance. A fork name with a row of its own is the drift.
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert!(
        !rows.iter().any(|(v, _)| v == &fk),
        "a fork took a placement row of its own: {rows:?}"
    );
    assert_eq!(
        rows.as_slice(),
        [(base.clone(), n_a.clone())].as_slice(),
        "the placement table must hold the base, once, on its home"
    );

    // `store.info` obeys the same rule the router does — one VIEW for the ring,
    // while the instance holds two metadata TREES. The two numbers are allowed to
    // differ precisely because the fold is about storage identity for routing, not
    // about how many dbs are open.
    assert_eq!(
        shard_of(&m1.info(), &n_a)["views"],
        json!(1),
        "the page folded the fork and its base into a different tally than the router did"
    );
    assert_eq!(
        shard_of(&m1.info(), &n_a)["rows"],
        json!(1),
        "a fork row appeared in the raw tally the page reports beside the fold"
    );
    // Touch the BASE again before reading the tally: `def.put` runs the same
    // `evict()` every definition write runs, so the caches refill on use — and a
    // count taken between the two writes counts one tree where the instance is
    // about to hold two. This is why the page reports the resident count at all.
    let _ = mb.readdir(ROOT_INO);
    assert_eq!(
        m1.info()["residentEngines"].as_u64(),
        Some(2),
        "the base and its fork are two stores on the home instance: {}",
        m1.info()["residentEngines"]
    );
    // ... and neither of them is on the peer, which served the fork only as a
    // redirect. A resident engine for `fk` on m2 is the split-brain the fold
    // prevents: one name, two writable metadata trees.
    assert_eq!(
        m2.info()["residentEngines"].as_u64(),
        Some(0),
        "the peer materialized the fork instead of routing it"
    );

    // A fork is not a lens: its STRUCTURE is writable and its writes stay in its
    // own tree. Both are measured here next to the routing claim, because the
    // ack flag that makes the mount writable-in-structure is decided on the same
    // `M_OPEN` path the fold is.
    f1.create_node(ROOT_INO, "only-in-fork", true, None, 0o0755, UID, GID)
        .expect("structure write through the fork");
    let bnames: Vec<String> = mb
        .readdir(ROOT_INO)
        .into_iter()
        .map(|n| n.name)
        .collect();
    assert!(
        !bnames.iter().any(|n| n == "only-in-fork"),
        "a write through the fork landed in its base: {bnames:?}"
    );
    assert_eq!(
        placement_rows(&pg, &ring, &n_a, &tag).as_slice(),
        [(base.clone(), n_a.clone())].as_slice(),
        "a write through a fork changed the placement table"
    );

    // Teardown in the order the objects need, which is the order `grovefs view rm
    // --name <fork>` uses: the DEFINITION goes first (it is what makes the name
    // governed), then the fork's own tree (`fork.drop` deletes it and rebuilds the
    // cross-view ledger the seed left), then the base. `view rm_base` on the base
    // refuses while a def still names it as a base, so skipping a step is
    // reported rather than half-done.
    m1.gov()
        .call("def.remove", json!({"name": fk}))
        .expect("drop the fork definition");
    m1.gov()
        .call("fork.drop", json!({"name": fk}))
        .expect("drop the fork's own tree");
    m1.gov()
        .call("view.rm_base", json!({"view": base}))
        .expect("teardown the base");
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "placement rows outlived the tree they named"
    );
    cleanup(&pg, scratch.path(), &key_id);
}

/// An `M_OPEN` that is REFUSED must leave nothing in the shared control plane.
///
/// The gate used to bootstrap the placement row BEFORE it knew the mount would
/// work, so a single unauthenticated socket probe with a junk name was enough
/// to grow `grovefs_control.meta_placement` without bound — and worse, to give
/// a name that does not exist a home, which every later mount then obeys.
#[test]
fn refused_mounts_leave_no_placement_row() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}d", std::process::id());
    let n_a = format!("{tag}q1");
    let n_b = format!("{tag}q2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let _m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    // Nothing created, nothing mounted: every one of these is refused by the
    // explicit-creation gate, which now runs BEFORE any row can be claimed.
    // `..` is not a legal view name at all, the rest are simply absent.
    for name in [format!("{tag}never"), format!("{tag}{name}", name = "x".repeat(40))] {
        let e = RemoteMeta::new(&format!("127.0.0.1:{m1p}"), &name)
            .err()
            .unwrap_or_else(|| panic!("'{name}' mounted although it does not exist"));
        assert!(
            e.to_string().contains("does not exist"),
            "unhelpful refusal for '{name}': {e}"
        );
        one_line(&e.to_string());
    }
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "refused mounts grew the placement table"
    );

    // The flip side, so the check above cannot be satisfied by a broken claim:
    // a mount that SUCCEEDS records exactly one row, keyed by the name it was
    // claimed under, on the instance that answered.
    let v = format!("{tag}ok");
    m1.gov()
        .call("view.create", json!({"view": v}))
        .expect("create");
    let _m = RemoteMeta::new(&format!("127.0.0.1:{m2p}"), &v).expect("mount through the peer");
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert_eq!(
        rows,
        vec![(v.clone(), n_a.clone())],
        "a successful mount must leave exactly its base's row"
    );

    m1.gov()
        .call("view.rm_base", json!({"view": v}))
        .expect("teardown");
    cleanup(&pg, scratch.path(), &key_id);
}

/// The invalidation subscription is a THIRD `M_OPEN` for the same view, and it
/// must follow the same redirect as the work socket.
///
/// The defect this pins: the mount's listener used to walk a comma-separated
/// failover list and take the first socket that answered, ignoring `E_SHARD`.
/// A deployment whose entry point is not the home instance then gets a healthy
/// work mount (redirected) and a coherence stream parked on the WRONG instance,
/// which serves the subscription from a tree it does not own — so peer writes
/// never invalidate, while every read still returns the right bytes. Nothing in
/// the log says so, and the suite a sharding test can reach is the only place
/// this is observable at all: the frames below only arrive if the subscription
/// was established on the instance that holds the engine the write went through.
#[test]
fn the_invalidation_stream_of_a_redirected_mount_comes_from_the_home_instance() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}e", std::process::id());
    let n_a = format!("{tag}e1");
    let n_b = format!("{tag}e2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let v = format!("{tag}ev");
    m1.gov()
        .call("view.create", json!({"view": v}))
        .expect("create on m1");

    // The work socket, opened where the tree actually is.
    let work = RemoteMeta::new(&m1.meta, &v).expect("mount at home");

    // The subscription, dialed at the instance that does NOT serve it: the
    // address the mount's listener thread is handed by a deployment that uses
    // one bootstrap address for every client. Retried inside the budget only
    // because the two sockets race over this test's own process; the FIRST
    // successful dial is the one whose answer is asserted — once m2's row
    // points at m1, every later attempt takes the same redirect.
    let mut sub = None;
    let t_open = Instant::now();
    while t_open.elapsed() < Duration::from_secs(10) {
        match grovefs::remote::meta::open_event_stream(&m2.meta, &v, "", 0) {
            Ok(s) => {
                sub = Some(s);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                panic!("the subscription was refused on credentials: {e}")
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let mut sub = sub.expect("the event stream never followed the redirect");
    let followed = t_open.elapsed();
    // The proof that the frames can only have come from m1: this instance never
    // took the tree over (no local SQLite file, no cached engine), so a
    // subscription that had stayed here would have been accepted against a view
    // it does not serve and then had nothing to push.
    assert!(
        !has_local_tree(m2.dir.path(), &v),
        "the subscription made the peer materialize the tree it redirected"
    );
    assert_eq!(
        m2.info()["residentEngines"].as_u64(),
        Some(0),
        "m2 holds an engine for a view it only routes: {}",
        m2.info()
    );
    assert!(
        m1.info()["residentEngines"].as_u64().unwrap_or(0) >= 1,
        "m1 must be the instance holding the tree both sockets talk to"
    );

    // A missing push must surface as an assertion, not as a stalled suite —
    // the listener's socket deliberately has no read timeout in production.
    sub.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");

    // A peer write through the home instance: the subscriber must be told.
    let dir = work
        .create_node(ROOT_INO, "docs", true, None, 0o755, UID, GID)
        .expect("mkdir on the home instance");
    let (kind, val, data) = proto::recv_response(&mut sub).expect("EV_ENTRY after a peer mkdir");
    assert_eq!(kind, 0, "EV_ENTRY expected, got {kind}");
    assert_eq!(val as i64, ROOT_INO, "the event's parent is the root");
    let mut i = 0usize;
    assert_eq!(proto::get_key(&data, &mut i).unwrap(), "docs");

    // And the stream is not a one-shot: a second write on the same subscription
    // is delivered against the inode the first one created.
    work
        .create_node(dir, "a.txt", false, Some("x"), 0o0644, UID, GID)
        .expect("file under the new dir");
    let (kind2, _, data2) = proto::recv_response(&mut sub).expect("second EV_ENTRY");
    assert_eq!(kind2, 0);
    let mut i2 = 0usize;
    assert_eq!(proto::get_key(&data2, &mut i2).unwrap(), "a.txt");
    eprintln!("timings: the subscription took {followed:?} to land on the home instance");

    m1.gov()
        .call("view.rm_base", json!({"view": v}))
        .expect("teardown");
    cleanup(&pg, scratch.path(), &key_id);
}

/// A ring of THREE instances routes by the placement row, not by proximity —
/// and a row the ring cannot honour is refused instead of quietly served by
/// whoever got the mount.
///
/// Two instances can only ever answer "the row's node is the other one", so the
/// redirect target and the fallback neighbour are the same process and a bug
/// that resolved a row to "the peer" rather than "the named node" was invisible.
/// With three, the entry point m2 has to hand a mount to m1 (its row) for `va`
/// and to m3 for `vb`, and the retired-node case below is the one a real
/// deployment hits: the operator removes a host from `--shard-ring` while its
/// rows are still in the shared table.
///
/// The section after that drives `Shard::decide()`'s SECOND refusal branch, the
/// one no verb can produce: a row naming m1 with a tree backend m1 does not
/// serve. Both branches are end-to-end because both are reachable by an
/// operator — one by shrinking the ring, one by changing `--meta-store`.
#[test]
fn a_three_node_ring_routes_by_the_row_not_by_adjacency() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}f", std::process::id());
    let n_a = format!("{tag}r1");
    let n_b = format!("{tag}r2");
    let n_c = format!("{tag}r3");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let p1 = free_port();
    let p2 = free_port();
    let p3 = free_port();
    let ring = format!("{n_a}=127.0.0.1:{p1},{n_b}=127.0.0.1:{p2},{n_c}=127.0.0.1:{p3}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{p1}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{p2}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m3 = start(
        &n_c,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{p3}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let va = format!("{tag}va");
    let vb = format!("{tag}vb");
    m1.gov()
        .call("view.create", json!({"view": va}))
        .expect("va on m1");
    m3.gov()
        .call("view.create", json!({"view": vb}))
        .expect("vb on m3");

    // Neither mount is at its home, and neither home is the entry point's only
    // neighbour from the other's point of view: `va` lands on m1, `vb` on m3.
    let a = RemoteMeta::new(&m2.meta, &va).expect("va through m2");
    let b = RemoteMeta::new(&m2.meta, &vb).expect("vb through m2");
    a.create_node(ROOT_INO, "on-m1", true, None, 0o755, UID, GID)
        .expect("write follows va's row");
    b.create_node(ROOT_INO, "on-m3", true, None, 0o755, UID, GID)
        .expect("write follows vb's row");
    assert!(
        has_local_tree(m1.dir.path(), &va) && !has_local_tree(m3.dir.path(), &va),
        "va's tree must be m1's alone"
    );
    assert!(
        has_local_tree(m3.dir.path(), &vb) && !has_local_tree(m1.dir.path(), &vb),
        "vb's tree must be m3's alone"
    );
    assert!(
        !has_local_tree(m2.dir.path(), &va) && !has_local_tree(m2.dir.path(), &vb),
        "the entry point served two views it only had to redirect"
    );
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    // `placement_rows` sorts: the table read has no ORDER BY and a two-row
    // comparison on scan order would be a flake, not a finding.
    assert_eq!(
        rows,
        vec![(va.clone(), n_a.clone()), (vb.clone(), n_c.clone())],
        "one row per base, each naming the instance that created it"
    );
    // `store.info` on the entry point describes the whole ring, counting views
    // it serves itself (zero here) alongside the two it hands off.
    let i2 = m2.info();
    assert_eq!(i2["shard"]["self"], json!(n_b));
    assert_eq!(shard_of(&i2, &n_a)["views"], json!(1));
    assert_eq!(shard_of(&i2, &n_b)["views"], json!(0));
    assert_eq!(shard_of(&i2, &n_c)["views"], json!(1));
    assert_eq!(i2["views"], json!(0), "m2 materialized nothing");

    // ---- a row naming a node the ring does not define ----------------------
    // The retired-host case, spelled directly in the shared table because no
    // verb in the ring can produce it (that is the point: the ring changed
    // under the table). `drop` is the safe form — it costs no tree, only the
    // routing answer.
    let retire = |to: &str| {
        let mut c =
            postgres::Client::connect(&pg, postgres::NoTls).expect("pg for the edit");
        c.execute(
            "UPDATE grovefs_control.meta_placement SET meta = $1 WHERE view = $2",
            &[&to, &va],
        )
        .expect("retire m1 in the row");
    };
    let restore = || {
        let mut c =
            postgres::Client::connect(&pg, postgres::NoTls).expect("pg for the fix");
        let meta: &str = &n_a;
        c.execute(
            "UPDATE grovefs_control.meta_placement SET meta = $1 WHERE view = $2",
            &[&meta, &va],
        )
        .expect("put the row back");
    };
    retire(&format!("{tag}gone"));
    // Every instance now has a verdict it cannot honour. Each must REFUSE with
    // the name in the row — serving the tree locally would give two answers to
    // one name, which is the data-loss shape ADR-0006 §2 exists to prevent.
    for entry in [&m1.meta, &m2.meta, &m3.meta] {
        let e = RemoteMeta::new(entry, &va)
            .err()
            .unwrap_or_else(|| panic!("{entry} mounted a view whose row names a retired node"));
        let msg = e.to_string();
        assert!(
            msg.contains("does not define") && msg.contains(&format!("'{tag}gone")),
            "unhelpful refusal from {entry}: {msg}"
        );
        assert!(
            msg.contains(&n_c) || msg.contains(&n_a) || msg.contains(&n_b),
            "the refusal must list the ring it knows: {msg}"
        );
        one_line(&msg);
    }
    // The refusals must not have touched the table: an `M_OPEN` that is refused
    // reads the row and answers, it never re-places a name it cannot serve.
    let refused_rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert_eq!(
        refused_rows,
        vec![
            (va.clone(), format!("{tag}gone")),
            (vb.clone(), n_c.clone()),
        ],
        "refused mounts rewrote the placement table"
    );
    // `store.info` must SHOW the dangling row instead of folding it away: it
    // lands in no node's tally, so a page that only had per-node counts would
    // report a ring that simply lost a view.
    let orphan = json!(format!("{va} → {tag}gone"));
    let iret = m2.info();
    assert!(
        iret["shard"]["orphanViews"]
            .as_array()
            .unwrap()
            .contains(&orphan),
        "the shard block hid the row that names no ring node: {}",
        iret["shard"]
    );
    assert_eq!(
        shard_of(&iret, &n_a)["views"],
        json!(0),
        "an orphan row counts for nobody"
    );
    assert_eq!(shard_of(&iret, &n_a)["rows"], json!(0));
    // `vb`, whose row is still valid, is untouched by m1's retirement: a
    // dangling row is one view's problem, not the ring's.
    let _b2 = RemoteMeta::new(&m3.meta, &vb).expect("vb still routes");
    restore();
    let _a2 = RemoteMeta::new(&m2.meta, &va).expect("a restored row routes again");
    assert!(
        !m2.info()["shard"]["orphanViews"]
            .as_array()
            .unwrap()
            .contains(&orphan),
        "the orphan list still names a row that points back into the ring"
    );

    // ---- a row naming a backend the node it names does not serve -----------
    // The SECOND refusal branch of `Shard::decide()`, and the one no verb in the
    // ring can produce either: `view move` and the mount-time claim write `meta`
    // and `store` as ONE unit, so a row naming m1 with a tree backend m1 does not
    // serve is a `--meta-store` that was changed under a running deployment, or a
    // row restored onto a box now pointed at another database. The tree the name
    // refers to then lives in the FIRST database while the row sends every mount
    // to a process reading the SECOND — and the only honest answer is to refuse,
    // naming both spellings, and leave the table alone. Rewriting `store` to this
    // process's own would make the row describe whoever answered.
    // SQLite trees, so the fingerprint this instance reports is a WORD and not a
    // URI — which is what makes the two spellings in the refusal impossible to
    // confuse with each other.
    let mine = m1.info()["shard"]["backend"]
        .as_str()
        .expect("a sharded instance reports its tree backend")
        .to_string();
    assert_eq!(
        placement_store(&pg, &va),
        mine,
        "the row a successful mount claimed did not name that instance's own backend"
    );
    let foreign = "postgres://127.0.0.1:5432/grovefs_before_the_switch";
    write_placement_store(&pg, &va, foreign);
    for entry in [&m1.meta, &m2.meta, &m3.meta] {
        let e = RemoteMeta::new(entry, &va)
            .err()
            .unwrap_or_else(|| {
                panic!("{entry} served a view whose row names a backend it does not serve")
            });
        let msg = e.to_string();
        // At a peer the refusal travels back with the redirect: measured
        // 2026-11-28, the caller reads the HOME instance's own words.
        assert!(
            msg.contains(foreign) && msg.contains("--meta-store"),
            "the refusal from {entry} did not name the backend and the fix: {msg}"
        );
        one_line(&msg);
    }
    assert_eq!(
        placement_store(&pg, &va),
        foreign,
        "a refused mount rewrote the backend column to its own"
    );
    assert_eq!(
        placement_rows(&pg, &ring, &n_a, &tag),
        vec![(va.clone(), n_a.clone()), (vb.clone(), n_c.clone())],
        "a refused mount changed the placement table"
    );
    // `store.info` still counts the row for the node it names: a backend column
    // that disagrees is not a view that disappeared, and the diagnosis for it is
    // the mount's refusal text.
    assert_eq!(
        shard_of(&m1.info(), &n_a)["views"],
        json!(1),
        "a backend-disagreeing row counted for nobody"
    );
    // Put the backend back and the same row routes again: the refusal is about
    // the disagreement, not a name this instance has now disowned.
    write_placement_store(&pg, &va, &mine);
    let _a3 = RemoteMeta::new(&m1.meta, &va).expect("a row whose backend agrees mounts again");

    let mut teardown = Vec::new();
    for node in [&m1, &m3] {
        for view in [&va, &vb] {
            if let Err(e) = node.gov().call("view.rm_base", json!({"view": view})) {
                teardown.push(format!("{}/{}: {e}", node.ctl, view));
            }
        }
    }
    // The regression this line catches is the one the DIAG walk found: `view rm`
    // asked at a PEER whose tree is already gone used to answer "no physical
    // base tree" — after `Shard::route`'s bootstrap arm had pinned the name to
    // that peer. A destroy verb must read the row, never write it.
    let rows = placement_rows(&pg, &ring, &n_a, &tag);
    assert!(
        rows.is_empty(),
        "placement rows outlived the ring they named: {rows:?} (refused teardowns: {teardown:?})"
    );
    cleanup(&pg, scratch.path(), &key_id);
}

/// INFRA-1: a ring member can be made to GO AWAY, which is a different fixture
/// from a port that was never bound.
///
/// Every case above simulates "the home is unreachable" by naming a node the
/// ring does not serve, so the dial fails on a socket nobody ever listened on.
/// An operator's dead host is the other shape: it WAS answering, and its
/// listening sockets close under a running mount. Nothing in this file could
/// reach that shape until `MetaServer` grew a stop handle; this is the seam's
/// own acceptance, and the base the `HOME NODE GOING DOWN` case is built on.
#[test]
fn an_instance_can_be_taken_down_and_its_ports_go_with_it() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    // A tag of its own: this case writes the same view names the api-key case
    // below does, and neither cleans the placement row up, so a shared tag
    // would make whichever runs second collide with the first one's row.
    let tag = format!("s{}t", std::process::id());
    let n_a = format!("{tag}m1");
    let n_b = format!("{tag}m2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start(
        &n_a,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start(
        &n_b,
        &ring,
        &pg,
        None,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    let va = format!("{tag}va");
    let vb = format!("{tag}vb");
    m1.gov()
        .call("view.create", json!({"view": va}))
        .expect("create va on m1");
    m2.gov()
        .call("view.create", json!({"view": vb}))
        .expect("create vb on m2");
    // Prove m1 was really serving before calling it dead: `down()` on a node
    // that never came up would prove nothing about closing sockets.
    let _open = RemoteMeta::new(&m1.meta, &va).expect("m1 serves its own view up to the stop");

    // ---- the stop: both ports go, and the foreground service returns --------
    m1.down();
    assert!(
        m1._srv.is_finished(),
        "stop() closed the ports but `serve()` never returned — the test process would keep the threads"
    );
    // A governance dial at the retired control port must FAIL, and fail fast: a
    // half-dead node that accepts and then stalls is the failure mode an
    // operator cannot distinguish from a slow one.
    let t = Instant::now();
    let e = ControlClient::new(&m1.ctl, &m1.key)
        .call("store.info", json!({}))
        .err()
        .unwrap_or_else(|| panic!("the retired control port {} still answered", m1.ctl));
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "a dial at a dead control port took {:?} to fail: {e}",
        t.elapsed()
    );
    one_line(&e.to_string());

    // ---- the ring keeps serving around the hole ----------------------------
    let _b = RemoteMeta::new(&m2.meta, &vb).expect("the peer still serves its own view");
    // The dead node's row still names it, so a mount of `va` through the peer
    // gets a redirect to a host that is gone. This case's claim is only that
    // the answer is a FAILURE and not a locally-served second tree (ADR-0006
    // §2); which address the client dials next is the `HOME NODE GOING DOWN`
    // case below.
    let t = Instant::now();
    let e = RemoteMeta::new(&m2.meta, &va)
        .err()
        .unwrap_or_else(|| panic!("m2 served {} locally after its home went down", va));
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "mounting through a peer whose home is dead took {:?}: {e}",
        t.elapsed()
    );
    one_line(&e.to_string());
    // Taking a node down is not a move: the placement table is what it was.
    assert_eq!(
        placement_rows(&pg, &ring, &n_a, &tag),
        vec![(va.clone(), n_a.clone()), (vb.clone(), n_b.clone())],
        "a stop rewrote the placement table"
    );
    // The peer is still answerable afterwards — the stop must not have taken
    // the shared control plane with it.
    assert_eq!(m2.info()["shard"]["nodes"].as_array().unwrap().len(), 2);

    // Teardown of the surviving node goes through the same seam, so a case that
    // ends here leaves no serving thread and no open PG session behind.
    m2.down();
    assert!(m2._srv.is_finished());
    cleanup(&pg, scratch.path(), &key_id);
}

/// The incident an operator actually files: the ring member that was serving a
/// view dies WHILE mounts are open, and the surviving instance is reachable at
/// the address those mounts already know. Everything above simulates "the home
/// is unreachable" with a port nobody bound and a row nobody can dial; this case
/// reaches it through [`Node::down`], so the sockets close under a live client.
///
/// Three promises are measured, because an incident report is usually all three
/// at once:
///
///   1. a dial that STARTED at the now-dead address advances down its own
///      failover list instead of spending its life on the retired home — the
///      mount of a view the survivor serves comes up, in bounded time;
///   2. advancing is not substituting: a view whose home died must FAIL, with the
///      dead address named in the message, and the survivor must not open a
///      second tree under one name (ADR-0006 §2) — `residentEngines` on the
///      survivor is the proof, not a reading of the error text;
///   3. a pin to the retired home is a cached answer and not a commitment: after
///      the routing failure, the SAME still-open mount heals the moment the
///      operator moves the view onto the survivor, with no remount — and it
///      still shows the directory written before the death, which is what says
///      the row was the only broken thing.
///
/// Trees live in the shared database here, because the recovery step in (3) is a
/// `view move --to-meta` and a move is only legal when the target can reach the
/// bytes (a SQLite tree cannot be adopted off a dead host at all).
#[test]
fn a_home_node_dying_mid_mount_fails_over_then_heals_on_the_move() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}h", std::process::id());
    let n_a = format!("{tag}d1");
    let n_b = format!("{tag}d2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let a_addr = format!("127.0.0.1:{m1p}");
    let m1 = start_swept(
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        a_addr.clone(),
        format!("127.0.0.1:{}", free_port()),
        None,
    );
    let m2 = start_swept(
        &n_b,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
        None,
    );

    let va = format!("{tag}dva");
    let vb = format!("{tag}dvb");
    m1.gov()
        .call("view.create", json!({"view": va}))
        .expect("create va at its later home");
    m2.gov()
        .call("view.create", json!({"view": vb}))
        .expect("create vb at the survivor");

    // ---- both up: a mount whose list starts at the WRONG instance routes ----
    // `va` is dialed through `m2,m1` so the learned home is m1 — the pin that
    // must not survive m1's death as a permanent address for this mount.
    let ma = RemoteMeta::new(&format!("{},{}", m2.meta, m1.meta), &va)
        .expect("mount va through the peer (redirect to its home)");
    ma.create_node(ROOT_INO, "written-before-the-death", true, None, 0o0755, UID, GID)
        .expect("mkdir through the redirected mount");
    assert_eq!(
        shard_of(&m1.info(), &n_a)["views"],
        json!(1),
        "the redirect did not land on the home instance"
    );

    // ---- the death -----------------------------------------------------------------
    m1.down();
    assert_eq!(m2.info()["residentEngines"].as_u64(), Some(0));

    // (1) ADVANCE: a new mount of `vb` whose list still names the retired home
    // first has to burn that address and go on. `vb` never lived on m1, so the
    // only way this succeeds is the failover walk.
    let t = Instant::now();
    let mb = RemoteMeta::new(&format!("{},{}", m1.meta, m2.meta), &vb)
        .expect("a dead first address must not strand a mount whose view the survivor serves");
    assert!(
        t.elapsed() < Duration::from_secs(15),
        "failover to the next address took {:?}",
        t.elapsed()
    );
    mb.create_node(ROOT_INO, "on-the-survivor", true, None, 0o0755, UID, GID)
        .expect("write through the failed-over mount");
    assert_eq!(
        m2.info()["residentEngines"].as_u64(),
        Some(1),
        "the failed-over mount did not run on the survivor"
    );

    // (2) NO SUBSTITUTION: `va`'s home is gone. The survivor refuses it — and it
    // refuses every entry point in the list, so what reaches the operator names
    // the unreachable home rather than a bare errno.
    let t = Instant::now();
    let e = RemoteMeta::new(&format!("{},{}", m2.meta, m1.meta), &va)
        .err()
        .unwrap_or_else(|| panic!("a peer served {} locally after its home died", va));
    assert!(
        t.elapsed() < Duration::from_secs(30),
        "the refusal of a view whose home died took {:?}: {e}",
        t.elapsed()
    );
    one_line(&e.to_string());
    assert!(
        e.to_string().contains(&a_addr),
        "the failure of a view whose home died must name the dead home {a_addr}, and it said: {e}"
    );
    // The split-brain check, measured instead of read out of a message: `va` is
    // the view this case cares about and `vb` the one the survivor legitimately
    // serves, so ONE engine may be resident — and it is not `va`'s.
    assert_eq!(
        m2.info()["residentEngines"].as_u64(),
        Some(1),
        "the peer opened a second tree under the dead home's name"
    );
    // A mutating op on the mount that was OPEN when the home died fails the
    // same way (`readdir` swallows its error into an empty listing, so it cannot
    // be the probe for "the mount stopped").
    let t = Instant::now();
    let e2 = ma
        .create_node(ROOT_INO, "written-after-the-death", true, None, 0o0755, UID, GID)
        .err()
        .unwrap_or_else(|| panic!("an open mount kept serving {} after its home died", va));
    assert!(
        t.elapsed() < Duration::from_secs(30),
        "an op on a mount whose home died took {:?} to fail: {e2}",
        t.elapsed()
    );
    one_line(&e2.to_string());

    // (3) HEALING: the operator's move of the dead node's view onto the
    // survivor. Nothing about the mount changes — no remount, no new address.
    m2.gov()
        .call("view.move_meta", json!({"view": va, "to": n_b}))
        .expect("move va off the dead home");
    assert_eq!(
        placement_rows(&pg, &ring, &n_b, &tag)
            .into_iter()
            .filter(|(v, _)| *v == va)
            .collect::<Vec<_>>(),
        vec![(va.clone(), n_b.clone())],
        "the move did not rewrite va's row"
    );
    let t = Instant::now();
    let names: Vec<String> = loop {
        let n: Vec<String> = ma
            .readdir(ROOT_INO)
            .into_iter()
            .map(|x| x.name)
            .filter(|x| x != ".")
            .collect();
        if n.iter().any(|x| x == "written-before-the-death") {
            break n;
        }
        if t.elapsed() >= Duration::from_secs(20) {
            panic!(
                "the open mount never healed after the move: its listing is {n:?} after {:?}",
                t.elapsed()
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(
        names.iter().any(|n| n == "written-before-the-death"),
        "the healed mount does not show the tree the dead home held: {names:?}"
    );
    // Writing through the healed mount is the other half of "healed": the
    // replayed op runs exactly once, and the refusal never ran it at all.
    ma.create_node(ROOT_INO, "written-after-the-heal", true, None, 0o0755, UID, GID)
        .expect("mkdir through the healed mount");
    assert_eq!(
        m2.info()["residentEngines"].as_u64(),
        Some(1),
        "the healed mount should be the survivor's only resident engine: the move's `evict()` \
         drops every cached tree on the instance that ran it, so the honest claim here is that \
         the healed mount reopened ITS tree HERE — not that two engines survived the move"
    );
    // The survivor's own view is unaffected by its neighbour's death and by the
    // move it just absorbed: that mount reopens on its next op, and both trees
    // are then resident on ONE instance.
    mb.create_node(ROOT_INO, "still-on-the-survivor", true, None, 0o0755, UID, GID)
        .expect("the survivor's own view kept serving across the move");
    assert_eq!(
        m2.info()["residentEngines"].as_u64(),
        Some(2),
        "both mounts are not resident on the survivor"
    );

    m2.down();
    assert!(m2._srv.is_finished());
    cleanup(&pg, scratch.path(), &key_id);
}
/// The backend fingerprint names the DATABASES, not the process's data
/// directory (ADR-0008).
///
/// A `--meta-store postgres://…` is ADOPTED into `<--meta-dir>/instances.conf`,
/// and the fingerprint used to be that PATH. Two consequences, both measured
/// here over the real listeners:
///
///   * two instances of ONE PostgreSQL called themselves two backends, so the
///     `(meta, store)` pair a racing `view move` writes was consistent only
///     because one transaction wrote it (see
///     `a_shorter_sweep_shortens_the_window_a_deposed_instance_holds_the_tree`);
///   * an instance whose `--meta-dir` moved renamed itself and then refused the
///     rows IT had written — with `fix --meta-store`, in a deployment whose
///     `--meta-store` never changed. Nothing in the tree moved; the string in
///     the table was the only disagreement.
///
/// The second act is the one a `psql` read cannot show: the mount must OPEN and
/// must read back the directory it wrote before the move. The third proves the
/// fix did not become a wildcard — a pre-ADR-0008 stamp is honoured because the
/// databases BEHIND that registry path are this instance's, and a path naming
/// other libraries (or one this box never held) is still refused.
#[test]
fn a_moved_meta_dir_keeps_serving_the_rows_it_wrote() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}fp", std::process::id());
    let n_a = format!("{tag}a");
    let n_b = format!("{tag}b");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let base1 = tempfile::Builder::new()
        .prefix("grovefs_sharddir_first_")
        .tempdir()
        .unwrap();
    let base2 = tempfile::Builder::new()
        .prefix("grovefs_sharddir_other_")
        .tempdir()
        .unwrap();
    let n1 = start_in(
        base1,
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
        None,
    );
    let n2 = start_in(
        base2,
        &n_b,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
        None,
    );

    // The adoption really happened, which is what made the old stamp a local
    // coordinate at all: the file is inside this instance's own `--meta-dir`.
    let registry = n1.dir.path().join("instances.conf");
    assert!(
        registry.exists(),
        "a bare `--meta-store` is adopted into the instance's own registry: {registry:?}"
    );
    // ONE set of databases is ONE backend, whichever directory opened it. The
    // second half is the password check this column always had: the row is
    // readable by every instance in the ring and shows up in `store.info`.
    let mine = n1.info()["shard"]["backend"]
        .as_str()
        .expect("a sharded instance reports its tree backend")
        .to_string();
    let theirs = n2.info()["shard"]["backend"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        theirs, mine,
        "two instances of one PostgreSQL named two backends: {theirs} vs {mine}"
    );
    assert!(
        !mine.contains("instances.conf"),
        "the shared placement table carries a local data directory: {mine}"
    );
    assert!(
        !mine.contains("grovepw"),
        "the shared placement table carries a password: {mine}"
    );
    // And it says something about the databases: host, port and dbname stay.
    let want = format!(
        "postgres://{}",
        pg.rsplit('@')
            .next()
            .unwrap_or(&pg)
            .split('?')
            .next()
            .unwrap_or("")
    );
    assert_eq!(mine, want, "the fingerprint does not name the databases");
    // What a pre-ADR-0008 binary WROTE for this same backend. Keeping it next
    // to `mine` is what stops the acts below being satisfied by a fingerprint
    // that never changed shape: had the expansion failed and fallen back to the
    // path, this equality would be the failure.
    let stamped = format!("postgres registry {}", registry.display());
    assert_ne!(
        stamped, mine,
        "the registry is still being named by its path, so nothing below discriminates"
    );

    let v = format!("{tag}moved");
    n1.gov()
        .call("view.create", json!({"view": v}))
        .expect("create on n1");
    let before = RemoteMeta::new(&n1.meta, &v).expect("mount on the home instance");
    before
        .create_node(ROOT_INO, "before-the-move", true, None, 0o0755, UID, GID)
        .expect("mkdir before the move");
    assert_eq!(
        placement_store(&pg, &v),
        mine,
        "the row a successful mount claimed is not this instance's backend"
    );

    // ---- the instance is restarted under a DIFFERENT `--meta-dir` ----------
    // Same shard-id, same mount port, same `--meta-store`: the operator moved
    // the directory (a renamed disk, a new container, an added `--meta-dir` in
    // the unit file) and nothing else.
    n1.down();
    let base3 = tempfile::Builder::new()
        .prefix("grovefs_sharddir_moved_")
        .tempdir()
        .unwrap();
    let n1b = start_in(
        base3,
        &n_a,
        &ring,
        &pg,
        Some(&pg),
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
        None,
    );
    assert_eq!(
        n1b.info()["shard"]["backend"].as_str(),
        Some(mine.as_str()),
        "the moved instance renamed its own backend"
    );
    // Before this was fixed the line below failed with `fix --meta-store` on a
    // deployment whose `--meta-store` had not been touched.
    let after = RemoteMeta::new(&n1b.meta, &v)
        .unwrap_or_else(|e| panic!("the instance that moved its --meta-dir refused its own row: {e}"));
    after
        .lookup(ROOT_INO, "before-the-move")
        .expect("the moved instance serves the tree it wrote");
    after
        .create_node(ROOT_INO, "after-the-move", true, None, 0o0755, UID, GID)
        .expect("the moved instance still WRITES to its own tree");
    // Serving the row is not the same as having rewritten it to describe itself
    // — the row still names the one backend both directories open.
    assert_eq!(
        placement_store(&pg, &v),
        mine,
        "a restart under another --meta-dir restamped the table"
    );

    // ---- a row an OLDER binary stamped, by path ---------------------------
    write_placement_store(&pg, &v, &stamped);
    // Aimed at the PEER, so the instance that has to judge the stamp is the one
    // the row names and not the one the caller dialed.
    let legacy = RemoteMeta::new(&n2.meta, &v)
        .unwrap_or_else(|e| panic!("a pre-ADR-0008 row was refused instead of honoured: {e}"));
    legacy
        .lookup(ROOT_INO, "after-the-move")
        .expect("the honoured row serves the same tree");
    // Restamped ONCE, at the mount — the sweep never writes the folded stamp
    // (`route()` is the only caller that does), so the line below measures this
    // mount and not a background pass. Nothing was left for an operator to
    // clean out of `psql`.
    assert_eq!(
        placement_store(&pg, &v),
        mine,
        "the pre-ADR-0008 row was not folded to the current shape"
    );

    // ---- and it is not a wildcard -----------------------------------------
    // A path this instance was never at is still a foreign backend: the legacy
    // shape is honoured for exactly the registry it names, so a row restored
    // from another node's backup keeps refusing instead of silently claiming a
    // tree that lives somewhere else.
    write_placement_store(&pg, &v, "postgres registry /srv/some-other-node/instances.conf");
    let e = RemoteMeta::new(&n1b.meta, &v)
        .err()
        .expect("a registry path this instance does not serve was honoured");
    let msg = e.to_string();
    assert!(
        msg.contains("/srv/some-other-node/instances.conf") && msg.contains("--meta-store"),
        "the refusal did not name the stamped backend and the fix: {msg}"
    );
    one_line(&msg);
    write_placement_store(&pg, &v, &mine);
    let _ok =
        RemoteMeta::new(&n1b.meta, &v).expect("a row whose backend agrees mounts again");

    n1b
        .gov()
        .call("view.rm_base", json!({"view": v}))
        .expect("teardown");
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "the run left a placement row behind"
    );
    cleanup(&pg, scratch.path(), &key_id);
}

/// `start_in` for a deployment that ALSO requires mount-plane API keys. The
/// key store is opened exactly where the CLI opens it: the control plane is a
/// PG URI here and the trees stay in local SQLite (no `--meta-store` — the
/// ring shape), so `open_for` binds `grovefs_control.api_keys`, the same
/// table `admin_key` mints into. Trees are always local in this shape, so
/// unlike `start_in` there is no `trees` arm.
fn start_keyed(name: &str, ring: &str, control: &str, key: &str, meta: String, ctl: String) -> Node {
    let dir = tempfile::Builder::new()
        .prefix("grovefs_shard_")
        .tempdir()
        .unwrap();
    let srv = MetaServer::new(&meta, dir.path())
        .with_engine_idle_secs(0)
        .with_control_listen(Some(ctl.clone()))
        .with_sharding(Some(ring.to_string()), Some(name.to_string()), None)
        .with_control_plane(Some(control.to_string()))
        .with_api_keys(
            ApiKeyStore::open_for(dir.path(), Some(control)).expect("open the control-plane key store"),
        );
    let stop = srv.stop_handle();
    let _srv = std::thread::spawn(move || {
        let _ = srv.serve();
    });
    let node = Node {
        dir,
        meta,
        ctl,
        key: key.to_string(),
        stop,
        _srv,
    };
    node.wait_up();
    node
}

/// A ring deployment that REQUIRES mount-plane API keys must authenticate
/// mounts against the SAME credential system of record the control plane
/// advertises — the shared `grovefs_control.api_keys` — not against each
/// instance's own local SQLite table. This is the exact shape that used to
/// fail end-to-end: the mount plane routed its key store by `--meta-store`
/// (unset in a ring, so local), while control-plane mints went to PostgreSQL,
/// so every mount died with "unknown api key id" and the two instances' local
/// tables never agreed — not even the follow-hop re-auth on the peer was
/// satisfiable. The mount plane now mirrors `serve()`'s control-store merge
/// (`--control-plane` over `--meta-store`), so one mint covers every node,
/// and revocation is one shared-table `DELETE` away from locking all of them
/// out in the same handshake budget.
#[test]
fn a_ring_requiring_api_keys_authenticates_mounts_from_the_control_plane() {
    let Some(pg) = pg_uri() else {
        eprintln!("skipping: no PostgreSQL reachable (set GROVEFS_PG_TEST_URI)");
        return;
    };
    let _turn = take_turn(&pg);
    let tag = format!("s{}k", std::process::id());
    let n_a = format!("{tag}k1");
    let n_b = format!("{tag}k2");
    let scratch = tempfile::Builder::new()
        .prefix("grovefs_shardkeys_")
        .tempdir()
        .unwrap();
    let (key, key_id) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}"));

    let m1p = free_port();
    let m2p = free_port();
    let ring = format!("{n_a}=127.0.0.1:{m1p},{n_b}=127.0.0.1:{m2p}");
    let m1 = start_keyed(
        &n_a,
        &ring,
        &pg,
        &key,
        format!("127.0.0.1:{m1p}"),
        format!("127.0.0.1:{}", free_port()),
    );
    let m2 = start_keyed(
        &n_b,
        &ring,
        &pg,
        &key,
        format!("127.0.0.1:{m2p}"),
        format!("127.0.0.1:{}", free_port()),
    );

    let va = format!("{tag}va");
    let vb = format!("{tag}vb");
    m1.gov()
        .call("view.create", json!({"view": va}))
        .expect("create va on m1");
    m2.gov()
        .call("view.create", json!({"view": vb}))
        .expect("create vb on m2");

    // ---- the mint authenticates on BOTH instances --------------------------
    // The view lives on m1, but the credential was minted in the shared table:
    // presenting it to m2 — whose LOCAL SQLite never saw this key — must open
    // the redirected mount, because the follow-hop re-auth reads the same
    // system of record. Before the fix this failed twice over, once locally on
    // m2 with "unknown api key id" and once again on m1 during the redirect.
    let ma = RemoteMeta::new_with_creds(&m1.meta, &va, "", UID, &key)
        .expect("the mint opens its home mount");
    let _mb = RemoteMeta::new_with_creds(&m2.meta, &va, "", UID, &key).expect(
        "the same mint follows the redirect to m1 and re-authenticates there",
    );
    let ino = ma
        .create_node(
            ROOT_INO,
            "shared-key",
            false,
            Some("k"),
            0o0644,
            UID,
            GID,
        )
        .expect("write through the authenticated mount");
    assert_eq!(
        ma.getattr(ino).map(|n| n.kind),
        Some(NodeKind::Regular),
        "the authenticated mount did not serve the tree"
    );

    // ---- and no instance minted a second opinion locally -------------------
    // The mount plane never fell back to a local key table, so there is no
    // per-node table for a revocation to miss and no per-node table to drift.
    for node in [&m1, &m2] {
        let local = node.dir.path().join("meta/_control/api_keys.db");
        assert!(
            !local.exists(),
            "{} materialized a local api_keys.db beside the shared one",
            node.meta
        );
    }

    // ---- a key that exists nowhere is refused, on its own terms ------------
    let e =
        RemoteMeta::new_with_creds(&m1.meta, &va, "", UID, "0123456789abcdef:00112233445566778899aabbccddeeff")
            .err()
            .expect("an unknown key opened a mount");
    let msg = e.to_string();
    assert!(
        msg.contains("unknown api key id"),
        "the refusal did not name the unknown key: {msg}"
    );
    one_line(&msg);

    // ---- revocation, seen by both nodes at once ---------------------------
    // One UPDATE in the shared table must lock both instances out within the
    // same handshake budget — the property that made routing the mount plane
    // to the control plane mandatory rather than cosmetic. Run it LAST: the
    // same shared table backs the governance port, so a revoked admin key
    // cannot even issue the teardown verbs below.
    let store = ApiKeyStore::open_for(scratch.path(), Some(&pg)).expect("reopen the shared key store");
    store.revoke(&key_id).expect("revoke the mint");
    drop(ma);
    drop(_mb);
    let e = RemoteMeta::new_with_creds(&m2.meta, &vb, "", UID, &key)
        .err()
        .expect("a revoked key still opened m2's mount");
    let msg = e.to_string();
    assert!(
        msg.contains("has been revoked"),
        "the refusal did not say the key is revoked: {msg}"
    );
    one_line(&msg);

    // The governance port reads the SAME table and refuses the same key —
    // the mount plane and the control plane are one credential domain now.
    let e = m2
        .gov()
        .call("view.rm_base", json!({"view": vb}))
        .expect_err("a revoked admin key still issued governance verbs");
    assert!(
        e.contains("has been revoked"),
        "the governance refusal did not say the key is revoked: {e}"
    );
    one_line(&e);

    // Teardown needs a credential of its own, since the mint is now revoked:
    // re-open the store and mint a fresh admin key just for the teardown, then
    // clean up both rows — each against the instance HOLDING the tree, which
    // `rm_base` refuses to bypass (only the process holding the tree can
    // delete it).
    let (tkey, tid) = admin_key(&pg, scratch.path(), &format!("shardtest-{tag}-teardown"));
    ControlClient::new(&m1.ctl, &tkey)
        .call("view.rm_base", json!({"view": va}))
        .expect("teardown va at its home");
    ControlClient::new(&m2.ctl, &tkey)
        .call("view.rm_base", json!({"view": vb}))
        .expect("teardown vb at its home");
    assert!(
        placement_rows(&pg, &ring, &n_a, &tag).is_empty(),
        "the run left a placement row behind"
    );
    cleanup(&pg, scratch.path(), &key_id);
    cleanup(&pg, scratch.path(), &tid);
}

// Closed 2026-11-29: the shard path's own `Shard::connect` (SHARD_POOL_MAX warm
// sessions, opening cold for the rest) now HAS the exhaustion case —
// `a_burst_above_the_warm_cap_is_served_without_growing_the_lane`. What made it
// writable was separating the two halves of the claim: the POLICY (take warm or
// open, keep two or close) is a pure function of the pool's contents and lives
// in `remote::meta::shard::tests`, where the burst can be enumerated instead of
// raced; the COST is a number only the server can give, and it was unreadable
// until the pool's sessions started naming themselves `grovefs-shard` — a
// `pg_stat_activity` count without that filter is a whole-cluster total that
// every other tenant here moves. Measured on the real run: six concurrent mounts
// against the two-session pool, `warm=2/2 cold=4 hits=28 shed=2`, every mount
// served, the lane back at its budget.
// What landed before that, on the other two thirds: `tests/pg_conn_limit.rs`
// measures the per-view PG lanes at a real ceiling (an open mount keeps
// working, a refused one answers with the server's reason in bounded time), and
// `take_turn` here reads `max_connections` plus the live backend count from the
// server and refuses to start a case that cannot be admitted. The reason that
// fixture exists is that this file used to fail for real — nine cases leaving so
// many sessions open that the test server sat at 96 of its 100 connections and a
// case opening eight more died with `FATAL: too many connections` on its FIRST
// move; that is also why the racing-move act above runs two calls at a time
// rather than a burst. Instances are stopped by `Node::down`/`Drop`, so the leak
// that produced those numbers is closed.
// Closed 2026-11-28: the network-partition case (a peer that IS reachable at the
// TCP layer and answers nothing) lives in the HA suite, not here — see
// `.build-bin/test_ha.sh` segment 13, whose black-hole socket (`accept`, drain,
// never answer, never close) is the only fixture that can tell this failure from
// the DEAD case the stop seam covers (`Node::down`). The two are different code:
// a killed peer fails inside `connect_bounded` without sending a frame, a
// partitioned one has already sent it and can only be released by a read timeout,
// so a kill-style seam could never have exercised that path. Segment 13 pins both
// halves plus what the sharding path cannot see from here: writes return in
// bounded time against a silent peer, a standby promotes past one, and with a
// witness the demote of the partitioned primary rides on arbiter evidence alone.
