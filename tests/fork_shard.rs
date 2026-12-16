//! A fork whose TREE lives on a shard database while its ledger holds stay
//! with its base (see `PgEngine::fork_tree` and `ledger_home` in
//! `src/pg_store.rs`), proven against real PostgreSQL databases:
//!
//!   * `fork_tree_lands_on_the_shard_and_books_with_the_base` — `view fork
//!     --pg-instance` builds the tree on the named instance only, the placement
//!     row on the control instance routes later opens there, and every hold the
//!     fork takes or drops is booked in the BASE's instance ledger: a delete in
//!     either tree frees a byte only once the other has let go of it too;
//!   * `dropping_the_fork_releases_the_holds_it_booked_with_the_base` —
//!     `view rm` of such a fork gives its holds back where they were taken;
//!   * `refusals_change_nothing` — an unknown instance, `--empty` on another
//!     instance and a shard nobody can reach are each refused by name before
//!     any tree or routing row exists, and an unreachable CONTROL instance
//!     leaves the ledger home undecided rather than guessed;
//!   * `graft_and_move_refuse_around_an_off_instance_fork` — the two
//!     operations that would split or strand such a fork's ledger are refused;
//!   * `rebuild_ledger_counts_a_fork_kept_on_another_instance` — `refs rebuild`
//!     restores a corrupted count from both trees;
//!   * `recovering_a_fork_whose_shard_went_unreachable` — the definition is
//!     removed first (the CLI's order), so a shard that fails in between leaves
//!     the tree, its routing row and its holds behind: dropping the schema and
//!     the row, then recounting, returns the ledger to the base's own hold;
//!   * `ledger_bookings_reuse_one_session_and_survive_its_close` — the fork's
//!     bookings share one pooled session to the base's ledger, and a session
//!     the server closes under it is replaced rather than failing the write.
//!
//! Needs a reachable primary database and a second database on the same
//! server to play the shard. `GROVEFS_PG_TEST_URI` names the primary (without
//! it 127.0.0.1:5432 and :5433 are probed, the `shard_routing.rs` convention)
//! and `GROVEFS_PG_TEST_SHARD_URI` the shard (default: the primary's server,
//! database `grovefs_shard2`). No server, or no shard database, means the file
//! SELF-SKIPS. The two databases are shared: run this target on its own
//! (`cargo test --test fork_shard -- --test-threads=1`, or
//! `.build-bin/test_fork_shard.sh`), because a parallel PG target would
//! describe this one's traffic. Every view and content key carries this
//! process's id, and the counts asserted are about THOSE names only.

use grovefs::control::schema_name_for;
use grovefs::mcp::PgControlStore;
use grovefs::meta::{GraftItem, NodeKind, ROOT_INO};
use grovefs::pg_store::{self, PgEngine};
use postgres::{Client, NoTls};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The tests share one pair of databases and one ledger each, and
/// `rebuild_ledger` rewrites ledger rows from what the trees look like at that
/// moment — so they take turns instead of describing each other's traffic.
static TURN: Mutex<()> = Mutex::new(());

/// "host:port" of a URI, for the reachability probe.
fn addr_of(uri: &str) -> String {
    let after = uri.split_once('@').map_or(uri, |(_, r)| r);
    let authority = after.split('/').next().unwrap_or("127.0.0.1:5432");
    match authority.rsplit_once(':') {
        // `[::1]:5433` — the brackets are URI syntax, not part of the address.
        Some((h, p)) if h.starts_with('[') => format!("{}:{}", &h[1..], p),
        _ => authority.to_string(),
    }
}

fn reachable(uri: &str) -> bool {
    let addr = match addr_of(uri).parse() {
        Ok(a) => a,
        Err(_) => return false,
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()
}

/// The primary (control) database, or `None`.
fn primary_uri() -> Option<String> {
    if let Ok(u) = std::env::var("GROVEFS_PG_TEST_URI") {
        if !u.trim().is_empty() {
            return Some(u.trim().to_string());
        }
    }
    [5432u16, 5433]
        .into_iter()
        .map(|port| format!("postgres://grove:grovepw@127.0.0.1:{port}/grovefs"))
        .find(|uri| reachable(uri))
}

/// The same server, another database — the shard — or `None` when it cannot be
/// reached (the file then self-skips instead of failing on a host that simply
/// has no second database).
fn shard_uri(primary: &str) -> Option<String> {
    let uri = match std::env::var("GROVEFS_PG_TEST_SHARD_URI") {
        Ok(u) if !u.trim().is_empty() => u.trim().to_string(),
        _ => {
            let (before_query, query) = primary.split_once('?').map_or((primary, ""), |(a, b)| (a, b));
            let (authority, _) = before_query.rsplit_once('/')?;
            format!("{authority}/grovefs_shard2{query}")
        }
    };
    reachable(&uri).then_some(uri)
}

/// A registry naming the primary `main` and one more instance `shard2`.
struct Lab {
    /// Kept alive for the test's lifetime: dropping it would delete the
    /// registry file every call below re-reads.
    _dir: tempfile::TempDir,
    /// The `--meta-store` spec under test.
    spec: String,
    primary: String,
    shard: String,
}

impl Lab {
    fn new(primary: &str, shard: &str) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("instances.conf");
        std::fs::write(
            &path,
            format!("# the FIRST entry carries the control plane\nmain = {primary}\nshard2 = {shard}\n"),
        )
        .expect("write registry");
        let spec = format!("file:{}", path.display());
        // A deployment's first governance command opens the control plane,
        // which owns `view_defs` — the table `define_fork` records into. Doing
        // the same here is what lets the suite run against a database nothing
        // has touched yet; the placement table is created on demand (see
        // `placement_table` in `src/pg_store.rs`).
        PgControlStore::new(&spec).expect("open the control plane");
        Self {
            _dir: dir,
            spec,
            primary: primary.to_string(),
            shard: shard.to_string(),
        }
    }

    /// Remove both trees and whatever they booked, whether or not the test
    /// above them passed.
    fn clean(&self, views: &[&str]) {
        for view in views {
            let _ = execute(&self.primary, &format!(
                "DELETE FROM grovefs_control.view_defs WHERE name = '{view}'"
            ));
            let _ = PgEngine::remove_view(&self.spec, view);
        }
    }
}

/// A base/fork name pair nobody else uses (short enough for the hex schema
/// name, which rejects views longer than 25 bytes).
fn names(tag: &str) -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0)
        % 1_000_000;
    let stem = format!("{tag}{}{nanos:06}", std::process::id());
    (format!("{stem}b"), format!("{stem}f"))
}

fn execute(uri: &str, sql: &str) -> std::result::Result<(), postgres::Error> {
    let mut c = Client::connect(uri, NoTls).expect("connect");
    c.batch_execute(sql)
}

/// Record `fork <base>` for `view` the way `view fork` does once its tree
/// exists: the definition is what tells a fork of one base from a fork of
/// another that shares its ledger's instance.
fn define_fork(primary: &str, view: &str, base: &str) {
    execute(
        primary,
        &format!(
            "INSERT INTO grovefs_control.view_defs (name, definition, updated_at) \
             VALUES ('{view}', 'fork {base}\n', 'now')"
        ),
    )
    .expect("record fork definition");
}

fn has_schema(uri: &str, view: &str) -> bool {
    let mut c = Client::connect(uri, NoTls).expect("connect");
    c.query(
        "SELECT 1 FROM information_schema.schemata WHERE schema_name = $1",
        &[&schema_name_for(view)],
    )
    .expect("probe schema")
    .len()
        == 1
}

/// How many holds `uri`'s ledger books for `key` (0 when it books none, or has
/// no ledger table at all yet).
fn holders(uri: &str, key: &str) -> i64 {
    let mut c = Client::connect(uri, NoTls).expect("connect");
    match c.query(
        "SELECT holders FROM grovefs_refs.holders WHERE data_ref = $1",
        &[&key],
    ) {
        Ok(rows) => rows.first().map_or(0, |r| r.get(0)),
        // SQLSTATE 42P01: the table was never created on this database.
        Err(e) if e.code().is_some_and(|c| c.code() == "42P01") => 0,
        Err(e) => panic!("read ledger: {e}"),
    }
}

/// Sessions to `uri`'s database tagged as ledger bookings (see
/// `ledger_session` in `src/pg_store.rs`).
fn ledger_sessions(uri: &str) -> i64 {
    let mut c = Client::connect(uri, NoTls).expect("connect");
    c.query_one(
        "SELECT COUNT(*) FROM pg_stat_activity \
         WHERE application_name = 'grovefs-ledger' AND datname = current_database()",
        &[],
    )
    .expect("count ledger sessions")
    .get(0)
}

/// Wait (briefly) for the tagged ledger session count to reach `want` — a
/// terminated backend can linger for a moment after `pg_terminate_backend`.
fn wait_ledger_sessions(uri: &str, want: i64) {
    for _ in 0..100 {
        if ledger_sessions(uri) == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "ledger sessions never reached {want} (saw {})",
        ledger_sessions(uri)
    );
}

/// The placement row of `view` on the control instance:
/// (home instance, ledger instance).
fn placement(primary: &str, view: &str) -> Option<(String, Option<String>)> {
    let mut c = Client::connect(primary, NoTls).expect("connect");
    c.query(
        "SELECT instance, ledger_instance FROM grovefs_control.view_placement WHERE view = $1",
        &[&view],
    )
    .expect("read placement")
    .first()
    .map(|r| (r.get(0), r.get(1)))
}

/// A base view on `main` holding ONE file whose content key is `key`, and the
/// name of its fork-to-be.
struct Pair {
    base: String,
    fork: String,
    key: String,
}

fn seeded(lab: &Lab, tag: &str) -> Pair {
    let (base, fork) = names(tag);
    let key = format!("{base}-key");
    pg_store::place_new_view(&lab.spec, &base, Some("main")).expect("place base");
    let eng = PgEngine::open(&lab.spec, &base, false).expect("open base");
    eng.create_node(ROOT_INO, "a.txt", false, Some(&key), 0o644, 1000, 1000)
        .expect("seed file");
    drop(eng);
    Pair { base, fork, key }
}

fn skip(label: &str, why: &str) {
    eprintln!("SKIP fork_shard::{label}: {why}");
}

#[test]
fn fork_tree_lands_on_the_shard_and_books_with_the_base() {
    let Some(primary) = primary_uri() else {
        return skip("fork_tree_lands_on_the_shard_and_books_with_the_base", "no PostgreSQL");
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip("fork_tree_lands_on_the_shard_and_books_with_the_base", "no shard database");
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "a");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let st = PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("shard2"))
            .expect("fork onto the shard");
        assert_eq!((st.nodes, st.blobs), (2, 1), "root + one file, one blob");

        // The TREE is on the shard and nowhere else.
        assert!(has_schema(&lab.shard, &p.fork));
        assert!(!has_schema(&lab.primary, &p.fork));
        assert!(has_schema(&lab.primary, &p.base));

        // The routing row on the control instance is what an open resolves
        // through: the fork goes to the shard, the base stays on the primary.
        assert_eq!(
            placement(&lab.primary, &p.fork),
            Some(("shard2".to_string(), Some("main".to_string())))
        );
        assert_eq!(pg_store::resolve_view_uri(&lab.spec, &p.fork).unwrap(), lab.shard);
        assert_eq!(pg_store::resolve_view_uri(&lab.spec, &p.base).unwrap(), lab.primary);
        assert_eq!(pg_store::ledger_home(&lab.spec, &p.fork).unwrap().unwrap().0, "main");
        assert_eq!(pg_store::ledger_home(&lab.spec, &p.base).unwrap(), None);

        // The LEDGER is on the primary only: the base's hold and the fork's.
        assert_eq!(holders(&lab.primary, &p.key), 2);
        assert_eq!(holders(&lab.shard, &p.key), 0);

        // An open through the multi-instance spec reads the fork's own tree
        // (the copy) and books with the base, not with the shard.
        let fk = PgEngine::open(&lab.spec, &p.fork, false).expect("open fork");
        let node = fk.lookup(ROOT_INO, "a.txt").expect("the copied name");
        assert_eq!(node.kind, NodeKind::Regular, "the copy is the file the base holds");
        assert_eq!(node.data_ref.as_deref(), Some(p.key.as_str()));
        // The fork drops its last name: the base still holds the byte, so
        // nothing is freed and the primary's count goes 2 -> 1.
        assert_eq!(fk.unlink(ROOT_INO, "a.txt").unwrap(), None);
        assert_eq!(holders(&lab.primary, &p.key), 1);
        // A new name for the same content in the fork takes a hold with the
        // base again: 1 -> 2.
        fk.create_node(ROOT_INO, "b.txt", false, Some(&p.key), 0o644, 1000, 1000)
            .expect("re-name the blob in the fork");
        assert_eq!(holders(&lab.primary, &p.key), 2);
        drop(fk);

        // Now the BASE drops its own name: the fork on the shard still names
        // the byte — the primary's ledger says so — so nothing is freed.
        let bs = PgEngine::open(&lab.spec, &p.base, false).expect("open base");
        assert_eq!(bs.unlink(ROOT_INO, "a.txt").unwrap(), None);
        assert_eq!(holders(&lab.primary, &p.key), 1);
        drop(bs);

        // The fork's last name goes: the release travels to the primary, the
        // count reaches zero there, and only now is the byte reported free.
        let fk = PgEngine::open(&lab.spec, &p.fork, false).expect("open fork");
        assert_eq!(fk.unlink(ROOT_INO, "b.txt").unwrap().as_deref(), Some(p.key.as_str()));
        assert_eq!(holders(&lab.primary, &p.key), 0);
        assert_eq!(holders(&lab.shard, &p.key), 0);
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn ledger_bookings_reuse_one_session_and_survive_its_close() {
    let Some(primary) = primary_uri() else {
        return skip("ledger_bookings_reuse_one_session_and_survive_its_close", "no PostgreSQL");
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip("ledger_bookings_reuse_one_session_and_survive_its_close", "no shard database");
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "s");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("shard2"))
            .expect("fork onto the shard");
        let fk = PgEngine::open(&lab.spec, &p.fork, false).expect("open fork");
        let mut keys = Vec::new();
        for name in ["b.txt", "c.txt"] {
            let key = format!("{}-{name}", p.base);
            fk.create_node(ROOT_INO, name, false, Some(&key), 0o644, 1000, 1000)
                .expect("name a new blob in the fork");
            keys.push(key);
        }
        // Both bookings rode the one session the pool kept: a connect per
        // blob would leave nothing here between the two writes.
        wait_ledger_sessions(&lab.primary, 1);

        // The server closes it under the fork — the shape a restart takes.
        execute(
            &lab.primary,
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE application_name = 'grovefs-ledger' AND datname = current_database()",
        )
        .expect("terminate the ledger session");
        let key = format!("{}-d.txt", p.base);
        fk.create_node(ROOT_INO, "d.txt", false, Some(&key), 0o644, 1000, 1000)
            .expect("the next booking does not inherit a corpse");
        keys.push(key);
        wait_ledger_sessions(&lab.primary, 1);
        // Every blob the fork named is booked exactly once with the base.
        for key in &keys {
            assert_eq!(holders(&lab.primary, key), 1, "{key} booked once");
        }
        drop(fk);
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn dropping_the_fork_releases_the_holds_it_booked_with_the_base() {
    let Some(primary) = primary_uri() else {
        return skip("dropping_the_fork_releases_the_holds_it_booked_with_the_base", "no PostgreSQL");
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip("dropping_the_fork_releases_the_holds_it_booked_with_the_base", "no shard database");
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "d");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("shard2"))
            .expect("fork onto the shard");
        assert_eq!(holders(&lab.primary, &p.key), 2);

        PgEngine::remove_view(&lab.spec, &p.fork).expect("drop the fork's tree");

        assert!(!has_schema(&lab.shard, &p.fork));
        assert_eq!(holders(&lab.primary, &p.key), 1, "only the base's own hold is left");
        assert_eq!(placement(&lab.primary, &p.fork), None, "the routing row is gone");
        // What remains is an ordinary base: its own delete frees the byte.
        let bs = PgEngine::open(&lab.spec, &p.base, false).expect("open base");
        assert_eq!(bs.unlink(ROOT_INO, "a.txt").unwrap().as_deref(), Some(p.key.as_str()));
        assert_eq!(holders(&lab.primary, &p.key), 0);
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn refusals_change_nothing() {
    let Some(primary) = primary_uri() else {
        return skip("refusals_change_nothing", "no PostgreSQL");
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip("refusals_change_nothing", "no shard database");
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "r");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // An instance the registry does not define.
        let e = PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("nope")).unwrap_err();
        assert!(e.contains("--pg-instance 'nope' is not an instance of"), "{e}");
        assert!(e.contains("(instances: main, shard2)"), "{e}");

        // `--empty` on another instance: `view graft` could not fill it.
        let e = PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, false, Some("shard2")).unwrap_err();
        assert!(e.contains("an EMPTY fork is filled by `view graft`"), "{e}");

        // A shard nobody can reach: port 1 on loopback refuses at once.
        let dir = tempfile::tempdir().expect("temp dir");
        let dead = dir.path().join("instances.conf");
        std::fs::write(
            &dead,
            format!("main = {primary}\nshard2 = postgres://grove:pw@127.0.0.1:1/none\n"),
        )
        .expect("write registry");
        let dead_spec = format!("file:{}", dead.display());
        let e = PgEngine::fork_tree(&dead_spec, &p.base, &p.fork, true, Some("shard2")).unwrap_err();
        assert!(
            e.contains("cannot reach instance 'shard2' for the fork's tree"),
            "{e}"
        );

        // Nothing was written on either side of any refusal: no fork tree, no
        // routing row, and the base's ledger still books one hold.
        assert!(!has_schema(&lab.primary, &p.fork));
        assert!(!has_schema(&lab.shard, &p.fork));
        assert_eq!(placement(&lab.primary, &p.fork), None);
        assert_eq!(holders(&lab.primary, &p.key), 1);

        // The CONTROL instance decides where a fork's ledger lives. When it
        // cannot be asked, the answer is an error — never a guess.
        let mut blind = dir.path().join("instances.conf");
        blind.set_file_name("blind.conf");
        std::fs::write(
            &blind,
            format!("main = postgres://grove:pw@127.0.0.1:1/none\nshard2 = {shard}\n"),
        )
        .expect("write registry");
        let blind_spec = format!("file:{}", blind.display());
        let e = pg_store::ledger_home(&blind_spec, &p.fork).unwrap_err();
        assert!(e.contains("cannot reach the control instance"), "{e}");
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn graft_and_move_refuse_around_an_off_instance_fork() {
    let Some(primary) = primary_uri() else {
        return skip("graft_and_move_refuse_around_an_off_instance_fork", "no PostgreSQL");
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip("graft_and_move_refuse_around_an_off_instance_fork", "no shard database");
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "g");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("shard2"))
            .expect("fork onto the shard");

        // A graft books what it copies beside the tree it copies FROM — a
        // ledger this fork's deletes never consult.
        let plan = [GraftItem {
            src: "a.txt".to_string(),
            dst: "c.txt".to_string(),
        }];
        let e = PgEngine::graft_tree(&lab.spec, &p.fork, &p.base, &plan, "/", false).unwrap_err();
        assert!(e.contains("is placed on another instance than its base"), "{e}");

        // Neither the fork nor its base can move while the ledger sits on a
        // third tree's instance.
        let e = pg_store::move_view(&lab.spec, &p.fork, "main", false)
            .err()
            .expect("a fork on another instance does not move");
        assert!(e.contains("it cannot be moved"), "{e}");
        let e = pg_store::move_view(&lab.spec, &p.base, "shard2", false)
            .err()
            .expect("a base with an off-instance fork does not move");
        assert!(e.contains("moving the base would leave those holds"), "{e}");

        // Same answer once the definition `view fork` records is in place:
        // the refusal names the fork, so the operator knows what to remove.
        define_fork(&lab.primary, &p.fork, &p.base);
        let e = pg_store::move_view(&lab.spec, &p.base, "shard2", false)
            .err()
            .expect("a base with a defined off-instance fork does not move");
        assert!(e.contains("moving the base would leave those holds"), "{e}");
        assert!(e.contains(&p.fork), "the refusal names the fork: {e}");

        // Both refusals left the trees and the ledger exactly as they were.
        assert!(has_schema(&lab.shard, &p.fork));
        assert!(has_schema(&lab.primary, &p.base));
        assert_eq!(placement(&lab.primary, &p.base).unwrap().0, "main");
        assert_eq!(holders(&lab.primary, &p.key), 2);
        let fk = PgEngine::open(&lab.spec, &p.fork, false).expect("open fork");
        assert!(fk.lookup(ROOT_INO, "c.txt").is_none(), "the graft copied nothing");
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn rebuild_ledger_counts_a_fork_kept_on_another_instance() {
    let Some(primary) = primary_uri() else {
        return skip("rebuild_ledger_counts_a_fork_kept_on_another_instance", "no PostgreSQL");
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip("rebuild_ledger_counts_a_fork_kept_on_another_instance", "no shard database");
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "b");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("shard2"))
            .expect("fork onto the shard");

        // A count no tree explains (a release that never landed, say).
        execute(
            &lab.primary,
            &format!("UPDATE grovefs_refs.holders SET holders = 9 WHERE data_ref = '{}'", p.key),
        )
        .expect("corrupt the count");
        // And a row on the SHARD's own ledger — nobody consults it for this
        // fork, so a count here would keep the byte alive for nobody.
        execute(
            &lab.shard,
            &format!(
                "INSERT INTO grovefs_refs.holders (data_ref, holders) VALUES ('{}', 5) \
                 ON CONFLICT (data_ref) DO UPDATE SET holders = 5",
                p.key
            ),
        )
        .expect("plant a stray shard row");
        assert_eq!(holders(&lab.shard, &p.key), 5);

        pg_store::rebuild_ledger(&lab.spec).expect("recount the ledger");

        // Recounted from BOTH trees: the base's name and the fork's, booked
        // where the base's deletes look. The fork's tree is not counted a
        // second time on the shard, and its stray row is gone.
        assert_eq!(holders(&lab.primary, &p.key), 2);
        assert_eq!(holders(&lab.shard, &p.key), 0);
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}

/// `view rm` removes the definition FIRST and the tree SECOND (the CLI's
/// order). A shard that fails in between leaves the tree, its placement row
/// and the holds it booked behind, with no definition left to retry with.
/// This proves the recovery the message names: drop the schema and the row on
/// the reachable side, then recount — the ledger returns to what the surviving
/// tree explains.
#[test]
fn recovering_a_fork_whose_shard_went_unreachable() {
    let Some(primary) = primary_uri() else {
        return skip(
            "recovering_a_fork_whose_shard_went_unreachable",
            "no PostgreSQL",
        );
    };
    let Some(shard) = shard_uri(&primary) else {
        return skip(
            "recovering_a_fork_whose_shard_went_unreachable",
            "no shard database",
        );
    };
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let lab = Lab::new(&primary, &shard);
    let p = seeded(&lab, "c");
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        PgEngine::fork_tree(&lab.spec, &p.base, &p.fork, true, Some("shard2"))
            .expect("fork onto the shard");
        define_fork(&lab.primary, &p.fork, &p.base);
        assert_eq!(holders(&lab.primary, &p.key), 2);

        // A registry whose shard address refuses connections: the shape an
        // operator has when that instance is down.
        let dead = tempfile::tempdir().expect("temp dir");
        let dead_path = dead.path().join("instances.conf");
        std::fs::write(
            &dead_path,
            format!(
                "main = {}\nshard2 = postgres://grove:grovepw@127.0.0.1:1/grovefs_shard2\n",
                lab.primary
            ),
        )
        .expect("write dead registry");
        let dead_spec = format!("file:{}", dead_path.display());

        // The definition is already gone; dropping the tree is what fails.
        execute(
            &lab.primary,
            &format!(
                "DELETE FROM grovefs_control.view_defs WHERE name = '{}'",
                p.fork
            ),
        )
        .expect("drop the definition first, like the CLI does");
        let err =
            PgEngine::remove_view(&dead_spec, &p.fork).expect_err("the dead shard refuses");
        assert!(
            err.contains("shard2") || err.contains("cannot reach"),
            "the failure must name the unreachable instance: {err}"
        );
        // Nothing moved: the tree, its routing row and both holds are intact.
        assert!(has_schema(&lab.shard, &p.fork));
        assert_eq!(
            placement(&lab.primary, &p.fork),
            Some(("shard2".to_string(), Some("main".to_string())))
        );
        assert_eq!(holders(&lab.primary, &p.key), 2);

        // The recovery: schema and row on the reachable side, then a recount.
        execute(
            &lab.shard,
            &format!("DROP SCHEMA {} CASCADE", schema_name_for(&p.fork)),
        )
        .expect("drop the fork's schema by hand");
        execute(
            &lab.primary,
            &format!(
                "DELETE FROM grovefs_control.view_placement WHERE view = '{}'",
                p.fork
            ),
        )
        .expect("forget the placement row");
        pg_store::rebuild_ledger(&lab.spec).expect("recount the ledger");
        assert_eq!(holders(&lab.primary, &p.key), 1);
        assert!(!has_schema(&lab.shard, &p.fork));
        assert_eq!(placement(&lab.primary, &p.fork), None);
    }));
    lab.clean(&[&p.fork, &p.base]);
    if let Err(panic) = run {
        std::panic::resume_unwind(panic);
    }
}
